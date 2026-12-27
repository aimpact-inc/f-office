//! Vector SVG pictures (`asvg:svgBlip` dual form and bare `.svg` blips).
//!
//! Lowers SVG pictures via `f-office-svg` into display-list vector items (`Path`, `Gradient`,
//! `Image`, `Group`) and shapes SVG `<text>` runs through the layout's own `Shaper`. When a
//! dual-blip SVG fails to parse or uses an unsupported feature (such as filters, masks, or
//! patterns), layout falls back cleanly to the paired raster image in `a:blip`.

use f_office_fonts::FamilyName;
use f_office_paint::{
    FillRule, Glyph as PaintGlyph, GlyphRun, Group, GroupClip, GroupPlaces, ImageFormat, Item,
    PathCommand, Point,
};
use f_office_svg::{Drawing, Frame, PlayOptions, SvgSpan, SvgText, TextAnchor};
use f_office_units::{Length, div_round};

use super::Layout;
use crate::picture::Picture;
use crate::props::{FontRef, RunProps};
use crate::text::is_east_asian_text;

impl Layout<'_> {
    /// Plays an SVG picture (`asvg:svgBlip` or bare `.svg`) into a display-list group, or returns
    /// `None` when the picture is not an SVG or when a dual-blip SVG falls back to its paired
    /// raster image.
    pub(super) fn svg_picture_items(
        &mut self,
        picture: &Picture,
        x: Length,
        top: Length,
    ) -> Option<Vec<Item>> {
        let (svg_image, has_raster_fallback) = if let Some(svg) = picture.svg_image.as_ref() {
            let has_raster = picture
                .image
                .as_ref()
                .is_some_and(|img| img.format != ImageFormat::Svg);
            (svg, has_raster)
        } else {
            let svg = picture
                .image
                .as_ref()
                .filter(|img| img.format == ImageFormat::Svg)?;
            (svg, false)
        };

        if has_raster_fallback
            && matches!(
                self.story.as_ref().map(|story| &story.kind),
                Some(super::StoryKind::TextBox { in_group: true, .. })
            )
        {
            return None;
        }
        let whole = picture.whole(x, top)?;
        let shown = picture.shown(x, top)?;
        let frame = Frame {
            x: whole.left,
            y: whole.top,
            width: whole.width(),
            height: whole.height(),
        };
        let mut opts = PlayOptions::new()
            .with_opacity(picture.opacity)
            .with_color(picture.color.clone())
            .with_allow_opaque_blend(!has_raster_fallback)
            .with_allow_gradients(!has_raster_fallback);
        if let Some(turn) = picture.turn {
            let pivot = (
                shown.left + shown.width().div_round(2),
                shown.top + shown.height().div_round(2),
            );
            opts = opts.with_turn(turn, pivot);
        }
        let Some(bytes) = svg_image.load_bytes() else {
            return (!has_raster_fallback).then(Vec::new);
        };
        let Ok(played) = f_office_svg::play(&bytes, frame, &opts) else {
            return (!has_raster_fallback).then(Vec::new);
        };
        self.output
            .warnings
            .extend(played.warnings, |warning| crate::Warning::Svg {
                part: picture.part.clone(),
                warning,
            });
        let items = self.svg_drawings(played.value);
        let clip = svg_shown_clip(picture, (x, top), shown);
        Some(vec![Item::Group(Group {
            items,
            clip,
            places: GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        })])
    }

    /// Lowers a list of [`Drawing`] values from `f-office-svg` into display-list items.
    fn svg_drawings(&mut self, drawings: Vec<Drawing>) -> Vec<Item> {
        let mut items = Vec::with_capacity(drawings.len());
        for drawing in drawings {
            match drawing {
                Drawing::Item(item) => items.push(item),
                Drawing::Text(text) => items.extend(self.svg_text(&text)),
                Drawing::Clipped(clipped) => {
                    let inner = self.svg_drawings(clipped.drawings);
                    if !inner.is_empty() {
                        items.push(Item::Group(Group {
                            items: inner,
                            clip: Some(clipped.clip),
                            places: GroupPlaces::Own,
                            opacity: f_office_paint::Opacity::FULL,
                        }));
                    }
                }
                _ => {}
            }
        }
        items
    }

    /// Shapes one [`SvgText`] chunk with the document's fonts: one item for each face that its
    /// spans take.
    fn svg_text(&mut self, text: &SvgText) -> Vec<Item> {
        let mut runs: Vec<GlyphRun> = Vec::new();
        let mut pen = (Length::ZERO, text.y);
        for span in &text.spans {
            pen = (pen.0 + span.dx, pen.1 + span.dy);
            self.svg_span(span, text, &mut pen, &mut runs);
        }
        let start = text.x
            + match text.anchor {
                TextAnchor::Middle => -pen.0.div_round(2),
                TextAnchor::End => -pen.0,
                _ => Length::ZERO,
            };
        for glyph in runs.iter_mut().flat_map(|run| &mut run.glyphs) {
            glyph.x += start;
        }
        runs.into_iter().map(Item::Glyphs).collect()
    }

    /// Appends the glyph runs of one span from `pen`, which moves to the span's end. A character
    /// that the span's font lacks takes the face that it takes in a run of the document.
    fn svg_span(
        &mut self,
        span: &SvgSpan,
        text: &SvgText,
        pen: &mut (Length, Length),
        runs: &mut Vec<GlyphRun>,
    ) {
        let props = self.svg_span_props(span);
        let mut measured = Vec::new();
        self.shaper.measure(&props, &span.text, &mut measured);
        let fonts = self.shaper.fonts();
        let em = span.size.units();
        let first = runs.len();
        for glyph in &measured {
            let Some(face) = self.shaper.faces().get(glyph.face).copied() else {
                continue;
            };
            let per_em = i64::from(face.metrics.units_per_em.max(1));
            let advance = i64::from(fonts.advance(face.font, glyph.id).unwrap_or(0));
            let placed = PaintGlyph {
                id: glyph.id,
                x: pen.0,
                y: pen.1,
                text_start: 0,
                text_end: 0,
            };
            pen.0 += Length::from_units(div_round(advance * em, per_em));
            if let Some(run) = runs.get_mut(first..).and_then(<[_]>::last_mut)
                && run.font == face.font
            {
                run.glyphs.push(placed);
                continue;
            }
            // Word converts SVG <text> through its metafile path with space-only ToUnicode
            // entries, keeping the glyphs graphic-only rather than adding document text lines.
            runs.push(GlyphRun {
                font: face.font,
                size: span.size,
                color: span.color,
                text: String::new(),
                glyphs: vec![placed],
                outline: None,
                filled: true,
                effect: false,
                turn: text.turn,
            });
        }
    }

    /// The run properties that give a span its faces: the first listed family that the fonts
    /// have, and for East Asian text the first one that also has its characters. A list that
    /// the fonts have nothing of keeps its first name, for which the run's rules find a stand-in.
    fn svg_span_props(&self, span: &SvgSpan) -> RunProps {
        let fonts = self.shaper.fonts();
        let face = |family: &str| fonts.face(&FamilyName::new(family), span.bold, span.italic);
        let first = span.families.first().cloned().unwrap_or_default();
        let latin = span
            .families
            .iter()
            .find(|family| face(family).is_some())
            .unwrap_or(&first);
        let east_asian = span
            .text
            .chars()
            .find(|ch| is_east_asian_text(*ch))
            .and_then(|ch| {
                span.families.iter().find(|family| {
                    face(family).is_some_and(|chosen| fonts.glyph(chosen.font, ch).is_some())
                })
            })
            .unwrap_or(latin);
        let named = |family: &String| FontRef::Name(family.clone());
        RunProps {
            font_ascii: Some(named(latin)),
            font_hansi: Some(named(latin)),
            font_east_asia: Some(Box::new(named(east_asian))),
            bold: Some(span.bold),
            italic: Some(span.italic),
            size: Some(1),
            ..RunProps::default()
        }
    }
}

/// Builds the picture's shown clip rectangle rotated by `picture.turn` when present.
fn svg_shown_clip(
    picture: &Picture,
    (x, top): (Length, Length),
    shown: f_office_units::Edges<Length>,
) -> Option<GroupClip> {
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
    if picture.turn.is_some() {
        picture.turn_commands(x, top, &mut commands)?;
    }
    Some(GroupClip {
        commands,
        fill_rule: FillRule::NonZero,
    })
}
