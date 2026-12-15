//! Pictures in the EMF and WMF formats, drawn from their records.
//!
//! `f-office-emf` plays the records of an EMF or WMF picture into the picture's box. Its lines,
//! shapes and bitmaps are display list items, and its text comes back with a face name and a
//! size, which the shaper turns into glyphs here. A face that the target has draws its own
//! text. The text of a face that the target lacks takes the face that the target's font mapper
//! gives the font's character set and pitch and family, when the target's font environment
//! knows it, and otherwise the faces that Word's own text would find for that name. What an
//! EMF picture draws shows only inside the box of the picture, inside its crop, and inside the
//! clips of its records.

use f_office_drawingml::color::on_white;
use f_office_drawingml::shape::{Geometry, outside_ring, picture_clip_path, picture_outside_ring};
use f_office_drawingml::{Feature as DrawingMlFeature, Warning as DrawingMlWarning};
use f_office_effects::{MaskFormat, MaskSource};
use f_office_emf::{Drawing, FontHeight, Frame, Horizontal, Spacing, Text, Vertical};
use f_office_paint::{
    Clip, FillRule, Glyph as PaintGlyph, GlyphRun, Group, GroupClip, GroupPlaces, ImageFormat,
    Item, Opacity, PathCommand, PathItem, Point, Rect, Rgb, Turn,
};
use f_office_units::scale::THOUSANDTHS;
use f_office_units::{Edges, Length};

use super::{Layout, decisions};
use crate::FamilyName;
use crate::picture::Picture;
use crate::props::{FontRef, RunProps};
use crate::text::FaceIndex;

use crate::params::METAFILE_BOLD_WEIGHT as BOLD_WEIGHT;

/// The painted items of a picture together with the sub-range of its own image/group items and
/// its drawn bounds (needed when a multi-column gutter clip is applied after the block ends).
pub(super) struct DrawnPicture {
    pub(super) items: Vec<Item>,
    pub(super) image: std::ops::Range<usize>,
    pub(super) bounds: Option<Edges<Length>>,
}

impl Layout<'_> {
    /// The items of a picture when the drawing's box has its top left corner at `x` and
    /// `top`: its outer shadow ([`Self::picture_shadow`]), the picture's own items
    /// ([`Self::picture_image`]), then its line.
    pub(super) fn picture_items(&mut self, picture: &Picture, x: Length, top: Length) -> Vec<Item> {
        self.picture_items_in(picture, x, top, None).items
    }

    /// The items of a picture as [`Self::picture_items`] gives them, with its own items cut to
    /// `cut` where it has one and the picture reaches past it ([`clipped_to`]).
    pub(super) fn picture_items_in(
        &mut self,
        picture: &Picture,
        x: Length,
        top: Length,
        cut: Option<PictureCut>,
    ) -> DrawnPicture {
        let is_vml_metafile = picture.from_vml
            && picture
                .image
                .as_ref()
                .is_some_and(|image| matches!(image.format, ImageFormat::Emf | ImageFormat::Wmf));
        let shift = if is_vml_metafile {
            decisions::vml_metafile_shift(
                &self.context.quirks,
                self.device.dots(1).div_toward_zero(2),
            )
        } else {
            Length::ZERO
        };
        let (x, top) = (x + shift, top + shift);
        let line = self.picture_line(picture, x, top);
        let mut items = self.picture_shadow(picture, (x, top), line.as_ref());
        items.extend(self.picture_glow(picture, (x, top), line.as_ref()));
        items.extend(self.picture_reflection(picture, (x, top)));
        let (image, baked_line) = if let Some(soft_edge) = picture.soft_edge.as_deref() {
            if let Some(feathered) = self.picture_soft_edge(picture, (x, top), soft_edge.radius) {
                (vec![feathered], true)
            } else {
                self.output.warnings.push(crate::Warning::DrawingMl {
                    part: soft_edge.part.clone(),
                    warning: DrawingMlWarning::FeatureNotSupported {
                        feature: DrawingMlFeature::SoftEdge,
                    },
                });
                (self.picture_image(picture, x, top), false)
            }
        } else {
            (self.picture_image(picture, x, top), false)
        };
        let image = if !baked_line
            && !image.is_empty()
            && let Some((commands, fill_rule)) = picture.clip_path(x, top)
        {
            vec![Item::Group(Group {
                items: image,
                clip: Some(GroupClip {
                    commands,
                    fill_rule,
                }),
                places: GroupPlaces::Own,
                opacity: f_office_paint::Opacity::FULL,
            })]
        } else {
            image
        };
        let bounds = picture.drawn_bounds(x, top);
        let mut body = self.picture_fill(picture, x, top);
        body.extend(image);
        body.extend(self.picture_inner_shadow(picture, (x, top)));
        let start = items.len();
        match cut.zip(bounds) {
            Some((cut, bounds)) => items.extend(clipped_to(body, bounds, cut)),
            None => items.extend(body),
        }
        let image_range = start..items.len();
        if !baked_line {
            items.extend(line);
        }
        DrawnPicture {
            items,
            image: image_range,
            bounds,
        }
    }

    /// Background shape fill (`a:solidFill`, `a:gradFill`, or inherited `a:grpFill`) on
    /// `pic:spPr` drawn behind the picture image inside `picture.shown(x, top)`.
    fn picture_fill(&self, picture: &Picture, x: Length, top: Length) -> Vec<Item> {
        let Some(look) = picture.fill.as_deref() else {
            return Vec::new();
        };
        let Some(frame) = picture.shown(x, top) else {
            return Vec::new();
        };
        let theme = &self.shaper.theme().shapes;
        let paint = look
            .fill(theme)
            .map(|color| decisions::translucent_paint(&self.context.quirks, color));
        let items = look
            .items_with_theme(theme, frame, paint.map(|paint| paint.color), None, &[1])
            .unwrap_or_default();
        match paint {
            Some(paint) => paint.layered(items),
            None => items,
        }
    }

    /// The effect-picture item of a raster picture with `a:softEdge`, baking any picture border
    /// into the feathered image. Returns `None` for metafiles or pictures outside effect limits.
    fn picture_soft_edge(
        &self,
        picture: &Picture,
        (x, top): (Length, Length),
        radius: Length,
    ) -> Option<Item> {
        let image = picture.image.as_ref()?;
        let format = mask_format(image.format)?;
        let shown = picture.shown(x, top)?;
        let border = decisions::picture_line(&self.context.quirks, || {
            let (rgb, alpha, width) = picture
                .line
                .as_ref()?
                .resolve(&self.shaper.theme().shapes)?;
            Some((on_white(rgb, alpha), width))
        });
        let clip = picture_clip_path(&picture.geometry, shown);
        let bytes = image.load_bytes()?;
        super::shadow::soft_edge_picture(super::shadow::SoftEdgePlacement {
            format,
            data: &bytes,
            shown,
            crop: picture.crop,
            border,
            clip,
            opacity: picture.opacity,
            color: picture.color.clone(),
            turn: picture.turn,
            radius,
        })
    }

    /// The items of a picture's own outer shadow where the target draws it
    /// ([`decisions::picture_shadow`]): an opaque, uncropped, upright-or-quarter-turned picture
    /// ([`opaque_picture`]) casts its whole covered box filled together with its `line`, as a
    /// shape's ([`super::shadow::items`]). Any other raster picture (PNG with alpha, GIF, BMP,
    /// TIFF, `a:alphaModFix`, negative crop, or non-quarter turn) casts its alpha channel masked
    /// by its crop and scaled by its opacity, composited beneath its `line`
    /// ([`super::shadow::masked_picture`]). Metafile pictures and shadows that cast nothing are
    /// left out with a warning.
    fn picture_shadow(
        &mut self,
        picture: &Picture,
        (x, top): (Length, Length),
        line: Option<&Item>,
    ) -> Vec<Item> {
        let Some(shadow) = picture.shadow.as_deref() else {
            return Vec::new();
        };
        let glow_radius = picture
            .glow
            .as_deref()
            .map_or(Length::ZERO, |glow| glow.glow.radius);
        let theme = &self.shaper.theme().shapes;
        let cast = decisions::picture_shadow(&self.context.quirks, || {
            let color = shadow.shadow.color(theme)?;
            if opaque_picture(picture) {
                let frame = opaque_picture_frame(picture, (x, top), line)?;
                return super::shadow::items_with_glow(
                    shadow.shadow.blur,
                    shadow.shadow.offset(),
                    color,
                    glow_radius,
                    &frame,
                );
            }
            let (covered, placement) = picture_mask_placement(picture, (x, top))?;
            super::shadow::masked_picture_with_glow(
                covered,
                line,
                placement,
                shadow.shadow.offset(),
                shadow.shadow.blur,
                glow_radius,
                color,
            )
            .map(|item| vec![item])
        })
        .flatten();
        cast.unwrap_or_else(|| {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: shadow.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported {
                    feature: DrawingMlFeature::Shadow,
                },
            });
            Vec::new()
        })
    }

    /// The effect picture of a picture's own inner shadow (`a:innerShdw`) drawn over the picture
    /// and under its border line, or `None` with a warning when it cannot be drawn.
    fn picture_inner_shadow(
        &mut self,
        picture: &Picture,
        (x, top): (Length, Length),
    ) -> Option<Item> {
        let inner = picture.inner_shadow.as_deref()?;
        let theme = &self.shaper.theme().shapes;
        let cast = decisions::picture_shadow(&self.context.quirks, || {
            picture.image.as_ref()?;
            let (offset, color) = inner.shadow.resolve(theme)?;
            let frame = picture_inner_frame(picture, (x, top))?;
            super::shadow::inner_shadow_item(inner.shadow.blur, offset, color, &[frame])
        })
        .flatten();
        if cast.is_none() {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: inner.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported {
                    feature: DrawingMlFeature::Shadow,
                },
            });
        }
        cast
    }

    /// The items of a picture's own glow (`a:glow`) where the target draws picture shadows
    /// ([`decisions::picture_shadow`]). Metafile pictures and glows that cast nothing are left
    /// out with a warning.
    fn picture_glow(
        &mut self,
        picture: &Picture,
        (x, top): (Length, Length),
        line: Option<&Item>,
    ) -> Vec<Item> {
        let Some(glow) = picture.glow.as_deref() else {
            return Vec::new();
        };
        let theme = &self.shaper.theme().shapes;
        let cast = decisions::picture_shadow(&self.context.quirks, || {
            let color = glow.glow.color(theme)?;
            if opaque_picture(picture) {
                let frame = opaque_picture_frame(picture, (x, top), line)?;
                return super::shadow::glow_items(glow.glow.radius, color, &frame);
            }
            let (covered, placement) = picture_mask_placement(picture, (x, top))?;
            super::shadow::masked_picture_glow(covered, line, placement, glow.glow.radius, color)
                .map(|item| vec![item])
        })
        .flatten();
        cast.unwrap_or_else(|| {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: glow.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported {
                    feature: DrawingMlFeature::Glow,
                },
            });
            Vec::new()
        })
    }

    /// The effect picture of a picture's own reflection (`a:reflection`) where the target draws
    /// picture effects ([`decisions::picture_shadow`]). Metafile, turned, or out-of-range pictures
    /// are left out with a warning.
    fn picture_reflection(
        &mut self,
        picture: &Picture,
        (x, top): (Length, Length),
    ) -> Option<Item> {
        let reflection = picture.reflection.as_deref()?;
        let cast = decisions::picture_shadow(&self.context.quirks, || {
            let image = picture.image.as_ref()?;
            let format = mask_format(image.format)?;
            let shown = picture.shown(x, top)?;
            let border = decisions::picture_line(&self.context.quirks, || {
                let (rgb, alpha, width) = picture
                    .line
                    .as_ref()?
                    .resolve(&self.shaper.theme().shapes)?;
                Some((on_white(rgb, alpha), width))
            });
            let clip = picture_clip_path(&picture.geometry, shown);
            let bytes = image.load_bytes()?;
            super::shadow::picture_reflection_item(super::shadow::PictureReflectionPlacement {
                format,
                data: &bytes,
                shown,
                crop: picture.crop,
                border,
                clip,
                opacity: picture.opacity,
                color: picture.color.clone(),
                turn: picture.turn,
                reflection: reflection.reflection,
            })
        })
        .flatten();
        if cast.is_none() {
            self.output.warnings.push(crate::Warning::DrawingMl {
                part: reflection.part.clone(),
                warning: DrawingMlWarning::FeatureNotSupported {
                    feature: DrawingMlFeature::Reflection,
                },
            });
        }
        cast
    }

    /// The line around a picture where the target draws it, turned with the picture
    /// ([`Picture::turned_line`]). Like a shape's line, a white line is drawn as any other
    /// color, and a color with an opacity takes the target's paint of it
    /// ([`decisions::translucent_paint`]).
    fn picture_line(&self, picture: &Picture, x: Length, top: Length) -> Option<Item> {
        decisions::picture_line(&self.context.quirks, || {
            let (rgb, alpha, width) = picture
                .line
                .as_ref()?
                .resolve(&self.shaper.theme().shapes)?;
            let paint = decisions::translucent_paint(&self.context.quirks, (rgb, alpha));
            let color = paint.color;
            if picture.geometry == Geometry::Rect {
                let ring = outside_ring(picture.covered(x, top)?, width, color);
                return picture
                    .turned_line(x, top, ring)
                    .map(|ring| paint.layered_item(ring));
            }
            let mut ring =
                picture_outside_ring(&picture.geometry, picture.shown(x, top)?, width, color)?;
            if let Item::Path(path) = &mut ring {
                picture.turn_commands(x, top, &mut path.commands)?;
            }
            Some(paint.layered_item(ring))
        })
    }

    /// The drawing of an EMF or WMF picture, in one group, or the image item of any other
    /// picture, when the drawing's box has its top left corner at `x` and `top`. A target's
    /// PDF writer draws a metafile in its own space, where the writer's stretch and digits do
    /// not reach. The group shows nothing outside the box that the picture shows, inside its
    /// crop.
    fn picture_image(&mut self, picture: &Picture, x: Length, top: Length) -> Vec<Item> {
        if let Some(svg_items) = self.svg_picture_items(picture, x, top) {
            return svg_items;
        }
        let metafile = picture
            .image
            .as_ref()
            .filter(|image| matches!(image.format, ImageFormat::Emf | ImageFormat::Wmf));
        let drawings = metafile
            .zip(picture.whole(x, top))
            .and_then(|(image, whole)| {
                let frame = Frame {
                    x: whole.left,
                    y: whole.top,
                    width: whole.width(),
                    height: whole.height(),
                };
                // The reader keeps the warnings of each picture's records once
                // (`warnings::of_metafile`), so each placement drops its own.
                let bytes = image.load_bytes()?;
                let played = if image.format == ImageFormat::Wmf {
                    decisions::play_wmf(
                        &self.context.quirks,
                        self.context.screen,
                        picture.from_vml,
                        &bytes,
                        frame,
                    )
                } else {
                    decisions::play_emf(&self.context.quirks, picture.from_vml, &bytes, frame)
                };
                played.map(|played| played.value)
            });
        let Some(drawings) = drawings else {
            return picture.item(x, top).into_iter().collect();
        };
        let clip = picture
            .shown(x, top)
            .map(|shown| GroupClip::rect(shown.left, shown.top, shown.width(), shown.height()));
        vec![Item::Group(Group {
            items: self.metafile_items(drawings),
            clip,
            places: GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        })]
    }

    /// The items of a metafile's drawings, a clip of its records as a group with that clip.
    fn metafile_items(&mut self, drawings: Vec<Drawing>) -> Vec<Item> {
        let mut items = Vec::with_capacity(drawings.len());
        for drawing in drawings {
            match drawing {
                Drawing::Item(item) => items.push(item),
                Drawing::Text(text) => items.extend(self.metafile_text(&text)),
                Drawing::Clipped(clipped) => items.push(Item::Group(Group {
                    items: self.metafile_items(clipped.drawings),
                    clip: Some(clipped.clip),
                    places: GroupPlaces::Own,
                    opacity: f_office_paint::Opacity::FULL,
                })),
            }
        }
        items
    }

    /// The items of a line of metafile text: optional opaque background box, glyph run, and
    /// optional strikeout line; empty when no face has its glyphs.
    fn metafile_text(&mut self, text: &Text) -> Vec<Item> {
        let props = metafile_props(self.shaper.fonts(), text);
        let Some(face) = self.shaper.line_face(&props) else {
            return Vec::new();
        };
        let Some(&found) = self.shaper.faces().get(face) else {
            return Vec::new();
        };
        let metrics = found.metrics;
        let per_em = i64::from(metrics.units_per_em.max(1));
        let (ascent, descent) = (i64::from(metrics.hhea_ascender), i64::from(metrics.descent));
        let em = match text.height {
            FontHeight::Em(em) => em,
            FontHeight::Cell(cell) => {
                f_office_units::div_round(cell * per_em, (ascent + descent).max(1))
            }
        };
        let scaled = |font_units: i64| f_office_units::div_round(font_units * em, per_em);
        let baseline = match text.align.vertical {
            Vertical::Baseline => text.y,
            Vertical::Top => {
                text.y
                    + decisions::metafile_top_ascent(
                        &self.context.quirks,
                        || scaled(ascent),
                        || self.logical_pixel_ascent(text, face),
                    )
            }
            Vertical::Bottom => text.y - scaled(descent),
            Vertical::WinTop => text.y + scaled(i64::from(metrics.script_top)),
        };
        let (start, total, placed) =
            self.place_metafile_glyphs(text, (face, found.font), baseline, (em, per_em));
        let Some(placed) = placed else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let origin = (text.x, text.y);
        if let Some(bg) = text.background
            && total > 0
        {
            out.push(turned_box(
                text.turn,
                origin,
                (start, baseline - scaled(ascent)),
                (start + total, baseline + scaled(descent)),
                bg,
            ));
        }
        out.push(Item::Glyphs(GlyphRun {
            font: found.font,
            size: Length::from_units(em),
            color: text.color,
            text: text.text.clone(),
            glyphs: placed,
            outline: None,
            filled: true,
            effect: false,
            turn: text.turn,
        }));
        if text.strikeout && total > 0 {
            let top = baseline - scaled(i64::from(metrics.strikeout_position));
            let thick = scaled(i64::from(metrics.strikeout_thickness)).max(1);
            out.push(turned_box(
                text.turn,
                origin,
                (start, top),
                (start + total, top + thick),
                text.color,
            ));
        }
        out
    }

    /// Places the glyphs of a metafile text line of the em `em` in display list units, in a
    /// font of `per_em` units to the em, returning `(start_x, total_width, glyphs)`. The glyph
    /// of each character steps by its own advance at the line's em or by the advance that the
    /// record gives; a shaped line's glyphs take the face's standard ligatures and step by their
    /// advances and kerning pairs at the line's step em, the pairs coming from the `kern`
    /// feature of the face's `GPOS` table alone; and a line in thousandths of the em steps as
    /// [`thousandths_offsets`] says.
    fn place_metafile_glyphs(
        &mut self,
        text: &Text,
        (face, font): (FaceIndex, f_office_fonts::FontId),
        baseline: i64,
        (em, per_em): (i64, i64),
    ) -> (i64, i64, Option<Vec<PaintGlyph>>) {
        let chars: Vec<(usize, char)> = text.text.char_indices().collect();
        let ids: Vec<u32> = chars
            .iter()
            .map(|(_, ch)| self.shaper.glyph(face, *ch).map_or(0, |g| g.id))
            .collect();
        let own = |id: u32, at: i64| {
            self.shaper.font_advance(font, id).map_or(0, |advance| {
                f_office_units::div_round(i64::from(advance) * at, per_em)
            })
        };
        let clusters: Vec<(u32, std::ops::Range<usize>, i64)> = match &text.spacing {
            Spacing::Shaped { step_em } => {
                let fonts = self.shaper.fonts();
                let shaped = shaped_clusters(&ids, &fonts.ligatures(font, &ids));
                let mut out = Vec::with_capacity(shaped.len());
                for (k, (id, range)) in shaped.iter().enumerate() {
                    let pair = shaped.get(k + 1).map_or(0, |(next, _)| {
                        fonts.kerning(font, *id, *next, crate::KerningTable::KernFeature)
                    });
                    let units = self.shaper.font_advance(font, *id).map_or(0, i64::from);
                    let advance =
                        f_office_units::div_round((units + i64::from(pair)) * step_em, per_em);
                    out.push((*id, range.clone(), advance));
                }
                out
            }
            Spacing::Given(list) => ids
                .iter()
                .enumerate()
                .map(|(index, &id)| {
                    let advance = list.get(index).copied().unwrap_or_else(|| own(id, em));
                    (id, index..index + 1, advance)
                })
                .collect(),
            Spacing::Thousandths(targets) => {
                let widths: Vec<i64> = ids
                    .iter()
                    .map(|&id| self.shaper.font_advance(font, id).map_or(0, i64::from))
                    .collect();
                let offsets = thousandths_offsets(targets, &widths, (em, per_em));
                ids.iter()
                    .zip(offsets.iter().zip(offsets.iter().skip(1)))
                    .enumerate()
                    .map(|(index, (&id, (from, to)))| (id, index..index + 1, to - from))
                    .collect()
            }
            _ => ids
                .iter()
                .enumerate()
                .map(|(index, &id)| (id, index..index + 1, own(id, em)))
                .collect(),
        };
        let total: i64 = clusters.iter().map(|(_, _, advance)| advance).sum();
        let start = match text.align.horizontal {
            Horizontal::Left => text.x,
            Horizontal::Center => text.x - total / 2,
            Horizontal::Right => text.x - total,
        };
        let mut x = start;
        let mut placed = Vec::with_capacity(clusters.len());
        for (id, range, advance) in &clusters {
            let first = chars.get(range.start).map(|(index, _)| *index);
            let last = chars
                .get(range.end - 1)
                .map(|(index, ch)| index + ch.len_utf8());
            let (x_turned, y_turned) = turned(text.turn, (text.x, text.y), (x, baseline));
            let (Some(Ok(text_start)), Some(Ok(text_end))) =
                (first.map(u32::try_from), last.map(u32::try_from))
            else {
                return (start, total, None);
            };
            placed.push(PaintGlyph {
                id: *id,
                x: Length::from_units(x_turned),
                y: Length::from_units(y_turned),
                text_start,
                text_end,
            });
            x += advance;
        }
        (start, total, Some(placed))
    }

    /// The pixel ascent of the face `face` at the size of a line's font in whole logical units,
    /// times the size of a logical unit at the scale of the line; `None` for a font of a cell
    /// height, of no size in logical units or of a size beyond the pixel sizes of a font.
    fn logical_pixel_ascent(&self, text: &Text, face: FaceIndex) -> Option<i64> {
        let FontHeight::Em(em) = text.height else {
            return None;
        };
        let pels = u16::try_from(text.logical_height?).ok()?;
        let (ascent, _) = self.shaper.whole_pixel_heights(face, pels)?;
        Some(f_office_units::div_round(
            ascent * em,
            i64::from(pels.max(1)),
        ))
    }
}

/// The run properties with which a line of metafile text takes its face from `fonts`: the
/// font's own face when the caller has it in the line's style, else the family that the
/// target's font mapper gives the font's character set and pitch and family, when the target's
/// font environment knows it, else the font's own name, for the faces that a run's text would
/// take; bold from the font's weight, the font's italic, at a size of one (the line gives its
/// own size). The characters that the face lacks draw as its missing glyph.
pub(crate) fn metafile_props(fonts: &dyn crate::Fonts, text: &Text) -> RunProps {
    let bold = text.weight >= BOLD_WEIGHT;
    let own = FamilyName::new(text.face.as_str());
    let family = if fonts.face(&own, bold, text.italic).is_some() {
        text.face.clone()
    } else {
        fonts
            .metafile_face(&own, text.charset, text.pitch_and_family)
            .map_or_else(|| text.face.clone(), |mapped| mapped.as_str().to_owned())
    };
    RunProps {
        font_ascii: Some(FontRef::Name(family.clone())),
        font_hansi: Some(FontRef::Name(family)),
        bold: Some(bold),
        italic: Some(text.italic),
        size: Some(1),
        ..RunProps::default()
    }
}

/// Adds to `out` the lines of text of `drawings`, those inside clips too, in painting order.
pub(crate) fn metafile_texts<'d>(drawings: &'d [Drawing], out: &mut Vec<&'d Text>) {
    for drawing in drawings {
        match drawing {
            Drawing::Text(text) => out.push(text),
            Drawing::Clipped(clipped) => metafile_texts(&clipped.drawings, out),
            Drawing::Item(_) => {}
        }
    }
}

/// The glyphs of a shaped line of the glyphs `ids`, one for each character, with the standard
/// ligatures `ligatures` of the face, in order and without overlaps: each glyph with the range of
/// the characters that it draws.
fn shaped_clusters(
    ids: &[u32],
    ligatures: &[f_office_fonts::Ligature],
) -> Vec<(u32, std::ops::Range<usize>)> {
    let mut out = Vec::with_capacity(ids.len());
    let mut ligatures = ligatures.iter().peekable();
    let mut index = 0;
    while let Some(&id) = ids.get(index) {
        while ligatures
            .next_if(|ligature| ligature.start < index)
            .is_some()
        {}
        if let Some(ligature) = ligatures.next_if(|ligature| ligature.start == index) {
            let end = (index + ligature.len.max(1)).min(ids.len());
            out.push((ligature.glyph, index..end));
            index = end;
        } else {
            out.push((id, index..index + 1));
            index += 1;
        }
    }
    out
}

/// The offset of each glyph of a metafile line in thousandths of the em from the line's start,
/// and after them the line's width, in display list units, for glyphs of the widths `widths` in
/// font units toward the target advances `targets` in thousandths of the em, at the em `em` in a
/// font of `per_em` units to the em. The glyphs lie as a PDF text array places them: each glyph
/// advances by its width in thousandths of the em, rounded to the nearest, less the array's
/// adjustment, its unrounded width less the target plus one half, cut toward zero, so that a
/// glyph narrower than its target by more than half a thousandth advances one thousandth short
/// of it. A glyph without a target advances by its rounded width.
fn thousandths_offsets(targets: &[i64], widths: &[i64], (em, per_em): (i64, i64)) -> Vec<i64> {
    let per_em = per_em.max(1);
    let mut offsets = Vec::with_capacity(widths.len() + 1);
    offsets.push(0);
    let mut thousandths = 0;
    for (index, &width) in widths.iter().enumerate() {
        let rounded = f_office_units::div_round(width * THOUSANDTHS, per_em);
        let written = targets.get(index).map_or(rounded, |&target| {
            let adjustment =
                (2 * THOUSANDTHS * width - 2 * target * per_em + per_em) / (2 * per_em);
            rounded - adjustment
        });
        thousandths += written;
        offsets.push(f_office_units::div_round(thousandths * em, THOUSANDTHS));
    }
    offsets
}

/// A filled axis-aligned or turned box in `color` with level corners `(left, top)` and
/// `(right, bottom)` rotated about `origin` by `turn`.
fn turned_box(
    turn: Option<Turn>,
    origin: (i64, i64),
    (left, top): (i64, i64),
    (right, bottom): (i64, i64),
    color: Rgb,
) -> Item {
    let pt = |x: i64, y: i64| {
        let (tx, ty) = turned(turn, origin, (x, y));
        Point {
            x: Length::from_units(tx),
            y: Length::from_units(ty),
        }
    };
    Item::Path(PathItem {
        commands: vec![
            PathCommand::MoveTo(pt(left, top)),
            PathCommand::LineTo(pt(right, top)),
            PathCommand::LineTo(pt(right, bottom)),
            PathCommand::LineTo(pt(left, bottom)),
            PathCommand::Close,
        ],
        color,
        fill_rule: FillRule::NonZero,
    })
}

/// The point `(x, y)` of a level line, turned by `turn` about the line's reference point
/// `origin`.
fn turned(turn: Option<Turn>, origin: (i64, i64), (x, y): (i64, i64)) -> (i64, i64) {
    let Some(turn) = turn else {
        return (x, y);
    };
    let (along, down) = (x - origin.0, y - origin.1);
    let step = |across: i32, downward: i32| {
        f_office_units::div_round(
            along * i64::from(across) + down * i64::from(downward),
            i64::from(Turn::SCALE),
        )
    };
    (
        origin.0 + step(turn.xx, turn.xy),
        origin.1 + step(turn.yx, turn.yy),
    )
}

#[cfg(test)]
mod tests;

/// Whether `picture` covers its whole upright-or-quarter-turned box: its file is a JPEG file or
/// a PNG file that cannot make a pixel clear, it keeps the file's alpha, its crop adds no space
/// around the file, and its turn is at most whole quarter turns.
fn opaque_picture(picture: &Picture) -> bool {
    let Some(image) = picture.image.as_ref() else {
        return false;
    };
    let crop = picture.crop;
    opaque_image_file(image)
        && picture.opacity == Opacity::FULL
        && [crop.left, crop.top, crop.right, crop.bottom]
            .iter()
            .all(|share| *share >= 0)
        && picture.turn.is_none_or(|turn| turn.xx == 0 || turn.xy == 0)
}

/// Whether `image` is a raster file that cannot contain any transparent pixel.
fn opaque_image_file(image: &f_office_paint::Image) -> bool {
    match image.format {
        ImageFormat::Jpeg => true,
        ImageFormat::Png => {
            if let Some(prefix) = image.load_prefix(crate::params::IMAGE_HEADER_PREFIX_BYTES)
                && (f_office_paint::image_header::png_header_complete(&prefix)
                    || prefix.len() < crate::params::IMAGE_HEADER_PREFIX_BYTES)
                && let Some(clear) = f_office_paint::image_header::png_can_be_clear(&prefix)
            {
                return !clear;
            }
            image.load_bytes().is_some_and(|bytes| {
                f_office_paint::image_header::png_can_be_clear(&bytes) == Some(false)
            })
        }
        _ => false,
    }
}

/// Maps a raster [`ImageFormat`] to its [`MaskFormat`], or `None` for metafiles and other formats.
fn mask_format(format: ImageFormat) -> Option<MaskFormat> {
    match format {
        ImageFormat::Png => Some(MaskFormat::Png),
        ImageFormat::Jpeg => Some(MaskFormat::Jpeg),
        ImageFormat::Gif => Some(MaskFormat::Gif),
        ImageFormat::Bmp => Some(MaskFormat::Bmp),
        ImageFormat::Tiff => Some(MaskFormat::Tiff),
        ImageFormat::Emf
        | ImageFormat::Wmf
        | ImageFormat::Svg
        | ImageFormat::EffectPicture
        | ImageFormat::Unknown => None,
    }
}

/// The shadow mask source of a raster `picture`, or `None` for a metafile or unsupported format.
fn picture_mask_source(picture: &Picture) -> Option<MaskSource> {
    let image = picture.image.as_ref()?;
    if opaque_image_file(image) {
        return Some(MaskSource::Opaque);
    }
    let format = mask_format(image.format)?;
    let bytes = image.load_bytes()?;
    Some(MaskSource::Image {
        format,
        data: bytes.to_vec(),
    })
}

/// What an inline picture shows nothing outside of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PictureCut {
    /// The box of the picture's line, from the top of its space before to the bottom of its
    /// space after, as a top and a bottom down the page, together with optional horizontal
    /// neighbor-gutter midpoints in a multi-column body section.
    Line {
        top: Length,
        bottom: Length,
        left: Option<Length>,
        right: Option<Length>,
    },
    /// The text area of the text box or the frame that holds the picture's line, on all four
    /// sides.
    Box(Edges<Length>),
}

impl PictureCut {
    /// The top and the bottom of the cut down the page.
    pub(super) const fn down(self) -> (Length, Length) {
        match self {
            Self::Line { top, bottom, .. } => (top, bottom),
            Self::Box(edges) => (edges.top, edges.bottom),
        }
    }

    /// The part of the edges `from` and `to` across that the cut leaves.
    fn across(self, from: Length, to: Length) -> (Length, Length) {
        match self {
            Self::Line { left, right, .. } => (
                left.map_or(from, |bound| from.max(bound)),
                right.map_or(to, |bound| to.min(bound)),
            ),
            Self::Box(edges) => (from.max(edges.left), to.min(edges.right)),
        }
    }

    /// Snaps the clip edges of the cut to the layout device's dots.
    pub(super) fn snapped(self, device: &crate::grid::Device) -> Self {
        match self {
            Self::Line {
                top,
                bottom,
                left,
                right,
            } => Self::Line {
                top: device.snap(top),
                bottom: device.snap(bottom),
                left: left.map(|edge| device.snap(edge)),
                right: right.map(|edge| device.snap(edge)),
            },
            Self::Box(edges) => Self::Box(Edges {
                left: device.snap(edges.left),
                top: device.snap(edges.top),
                right: device.snap(edges.right),
                bottom: device.snap(edges.bottom),
            }),
        }
    }

    /// The cut for a picture whose top moves by `top` and whose bottom moves by `bottom` onto
    /// the device's dots: a line's box moves with the picture vertically, keeping its horizontal
    /// column gutter midpoints fixed; a box stays where it is.
    pub(super) fn moved(self, (top, bottom): (Length, Length)) -> Self {
        match self {
            Self::Line {
                top: above,
                bottom: below,
                left,
                right,
            } => Self::Line {
                top: above + top,
                bottom: below + bottom,
                left,
                right,
            },
            Self::Box(_) => self,
        }
    }
}

/// Builds a non-negative rectangle clip from edges.
fn clip_rect(left: Length, top: Length, right: Length, bottom: Length) -> GroupClip {
    GroupClip::rect(
        left,
        top,
        (right - left).max(Length::ZERO),
        (bottom - top).max(Length::ZERO),
    )
}

/// Applies `cut` to one picture item whose drawing covers `bounds`.
fn clip_one_item(item: Item, bounds: Edges<Length>, cut: PictureCut) -> Item {
    let (top, bottom) = cut.down();
    let (left, right) = cut.across(bounds.left, bounds.right);
    match item {
        Item::Image(image) if image.turn.is_none() => {
            let shown = clip_rect(left, top.max(bounds.top), right, bottom.min(bounds.bottom));
            Item::Group(Group::of_page(vec![Item::Image(image)], shown))
        }
        Item::Group(mut group) if group.places == GroupPlaces::Page => {
            group.clip = Some(clip_rect(
                left,
                top.max(bounds.top),
                right,
                bottom.min(bounds.bottom),
            ));
            Item::Group(group)
        }
        Item::Image(mut image) => {
            let (clip_left, clip_right, clip_top, clip_bottom) = match image.clip {
                Some(clip) => {
                    let (clip_left, clip_right) = cut.across(clip.x, clip.x + clip.width);
                    (
                        clip_left,
                        clip_right,
                        clip.y.max(top),
                        (clip.y + clip.height).min(bottom),
                    )
                }
                None => (left, right, top, bottom),
            };
            image.clip = Some(Clip {
                x: clip_left,
                y: clip_top,
                width: (clip_right - clip_left).max(Length::ZERO),
                height: (clip_bottom - clip_top).max(Length::ZERO),
            });
            Item::Image(image)
        }
        Item::Group(_) => Item::Group(Group {
            items: vec![item],
            clip: Some(clip_rect(left, top, right, bottom)),
            places: GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        }),
        other => other,
    }
}

/// The items `items` of a picture whose drawing covers `bounds`, cut to `cut` where the drawing
/// reaches past it. An upright image item goes into a group of the page's items under a clip of
/// what the cut leaves of the bounds, which the writer writes as the page's: the whole image with
/// its own clip, as Word writes a cut picture's file whole under a clip path of that part. A
/// turned image item, which the writer always writes whole, takes the cut as its own clip, or the
/// part of its own clip inside the cut. A metafile's group goes into a group of its own under the
/// cut. A band down the page keeps the bounds, or the image's own clip, across. Items of a picture
/// inside the cut stay as they are.
fn clipped_to(items: Vec<Item>, bounds: Edges<Length>, cut: PictureCut) -> Vec<Item> {
    let (top, bottom) = cut.down();
    let (left, right) = cut.across(bounds.left, bounds.right);
    let inside = bounds.top >= top && bounds.bottom <= bottom;
    if inside && (left, right) == (bounds.left, bounds.right) {
        return items;
    }
    items
        .into_iter()
        .map(|item| clip_one_item(item, bounds, cut))
        .collect()
}

/// Clips `item` in place to `cut` when `bounds` reaches past it vertically or horizontally.
pub(super) fn clip_item_to(item: &mut Item, bounds: Edges<Length>, cut: PictureCut) {
    let (top, bottom) = cut.down();
    let (left, right) = cut.across(bounds.left, bounds.right);
    if bounds.top >= top && bounds.bottom <= bottom && (left, right) == (bounds.left, bounds.right)
    {
        return;
    }
    let placeholder = Item::Rect(Rect {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::ZERO,
        height: Length::ZERO,
        color: Rgb::BLACK,
    });
    let taken = std::mem::replace(item, placeholder);
    *item = clip_one_item(taken, bounds, cut);
}

/// The closed turned outline of a picture (its clip path or turned shown rectangle) used as
/// the interior boundary of an inner shadow (`a:innerShdw`).
fn picture_inner_frame(picture: &Picture, (x, top): (Length, Length)) -> Option<Item> {
    if let Some((commands, fill_rule)) = picture.clip_path(x, top) {
        return Some(Item::Path(PathItem {
            commands,
            fill_rule,
            color: Rgb::default(),
        }));
    }
    let shown = picture.shown(x, top)?;
    let mut commands = vec![
        PathCommand::MoveTo(Point {
            x: shown.left,
            y: shown.top,
        }),
        PathCommand::LineTo(Point {
            x: shown.right,
            y: shown.top,
        }),
        PathCommand::LineTo(Point {
            x: shown.right,
            y: shown.bottom,
        }),
        PathCommand::LineTo(Point {
            x: shown.left,
            y: shown.bottom,
        }),
        PathCommand::Close,
    ];
    picture.turn_commands(x, top, &mut commands)?;
    Some(Item::Path(PathItem {
        commands,
        fill_rule: FillRule::NonZero,
        color: Rgb::default(),
    }))
}

/// The opaque outline item(s) of a picture (its clip path or covered rectangle) plus its
/// optional border line, used to cast shadows and glows.
fn opaque_picture_frame(
    picture: &Picture,
    (x, top): (Length, Length),
    line: Option<&Item>,
) -> Option<Vec<Item>> {
    let frame = if let Some((commands, fill_rule)) = picture.clip_path(x, top) {
        Item::Path(PathItem {
            commands,
            fill_rule,
            color: Rgb::default(),
        })
    } else {
        let covered = picture.covered(x, top)?;
        Item::Rect(Rect {
            x: covered.left,
            y: covered.top,
            width: covered.width(),
            height: covered.height(),
            color: Rgb::default(),
        })
    };
    Some(std::iter::once(frame).chain(line.cloned()).collect())
}

/// The covered bounds and alpha mask placement of a raster picture for masked shadows and glows.
fn picture_mask_placement(
    picture: &Picture,
    (x, top): (Length, Length),
) -> Option<(Edges<Length>, super::shadow::MaskPlacement)> {
    let source = picture_mask_source(picture)?;
    let covered = picture.drawn_bounds(x, top)?;
    let corners = picture.turned_whole_corners(x, top)?;
    let placement = super::shadow::MaskPlacement {
        source,
        opacity: picture.opacity,
        corners,
        crop: picture.crop,
    };
    Some((covered, placement))
}
