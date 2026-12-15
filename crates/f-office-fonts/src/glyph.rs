//! Glyph lookup, advances and outlines.

use std::fmt;

use skrifa::raw::TableProvider;
use skrifa::{DrawMemory, GlyphId, PathSink};

use crate::face::Face;
use crate::{FontDb, FontId};

/// A point in font units, with y growing upwards from the baseline.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Horizontal position from the glyph origin.
    pub x: f32,
    /// Vertical position from the baseline, growing upwards.
    pub y: f32,
}

/// One command of a glyph outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    /// Starts a contour at the point.
    MoveTo(Point),
    /// Draws a line to the point.
    LineTo(Point),
    /// Draws a quadratic curve through the control point to the end point.
    QuadTo(Point, Point),
    /// Draws a cubic curve through two control points to the end point.
    CubicTo(Point, Point, Point),
    /// Closes the contour.
    Close,
}

/// The box of every point of a glyph's outline, on and off the curve, in font units, as the
/// header of a TrueType glyph gives it. Each part of the outline lies within it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct GlyphBox {
    /// The lowest x and the lowest y of the points.
    pub min: Point,
    /// The highest x and the highest y of the points.
    pub max: Point,
}

impl GlyphBox {
    /// The box of the points of `outline`, or `None` when it has none.
    fn of(outline: &[PathCommand]) -> Option<Self> {
        let mut found: Option<Self> = None;
        let mut take = |point: Point| {
            let grown = found.map_or(
                Self {
                    min: point,
                    max: point,
                },
                |held| Self {
                    min: Point {
                        x: held.min.x.min(point.x),
                        y: held.min.y.min(point.y),
                    },
                    max: Point {
                        x: held.max.x.max(point.x),
                        y: held.max.y.max(point.y),
                    },
                },
            );
            found = Some(grown);
        };
        for command in outline {
            match *command {
                PathCommand::MoveTo(point) | PathCommand::LineTo(point) => take(point),
                PathCommand::QuadTo(control, point) => {
                    take(control);
                    take(point);
                }
                PathCommand::CubicTo(first, second, point) => {
                    take(first);
                    take(second);
                    take(point);
                }
                PathCommand::Close => {}
            }
        }
        found
    }
}

/// What [`FontDb::glyph_box`] gives for one glyph that a face has: the glyph box, `None` for a
/// glyph without contours, or why the glyph's outline does not read.
pub(crate) type GlyphBoxRead = Result<Option<GlyphBox>, OutlineError>;

/// Why [`FontDb::outline`] gives no outline of a glyph. It is ordered, so that a set of the
/// causes, such as the notes of a layout, keeps one order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum OutlineError {
    /// The font database holds no face with the ID.
    UnknownFont,
    /// The font has no glyph with the ID.
    UnknownGlyph,
    /// The font has the glyph but no table of outlines (`glyf`, `CFF ` or `CFF2`), as a font
    /// of bitmaps only has.
    NoOutlines,
    /// The font has the glyph and a table of outlines, but the glyph's outline does not read.
    Unreadable,
}

impl fmt::Display for OutlineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnknownFont => "the font database has no such font",
            Self::UnknownGlyph => "the font has no such glyph",
            Self::NoOutlines => "the font has no glyph outlines",
            Self::Unreadable => "the glyph's outline does not read",
        })
    }
}

impl std::error::Error for OutlineError {}

impl FontDb {
    /// Returns the glyph that the font's character map gives for `ch`.
    ///
    /// The map comes from one `cmap` subtable. A Windows symbol subtable comes first, then full
    /// Unicode, then the Unicode basic plane, then Mac Roman. With a symbol subtable, a
    /// character from U+0000 to U+00FF that the subtable lacks is looked up again at U+F000 to
    /// U+F0FF. Returns `None` for an unknown face or an unmapped character.
    #[must_use]
    pub fn glyph_id(&self, id: FontId, ch: char) -> Option<u32> {
        let glyph = self.face(id)?.font()?.charmap().map_unicode(ch)?;
        Some(glyph.to_u32())
    }

    /// Returns whether the character map of the face `id` gives a glyph for `ch`, as
    /// [`FontDb::glyph_id`] reads it. A face of a font file of a folder whose bytes have not
    /// loaded answers from its `cmap` table alone, which is read once, so that the question
    /// loads no file. Returns `false` for an unknown face.
    #[must_use]
    pub fn maps_character(&self, id: FontId, ch: char) -> bool {
        self.face(id)
            .and_then(|face| face.source.charmap_font(face.index))
            .and_then(|font| font.charmap().map_unicode(ch))
            .is_some()
    }

    /// Returns the advance width of a glyph from `hmtx`, in font units and without hinting.
    ///
    /// Returns `None` for an unknown face or a glyph that the font does not have.
    #[must_use]
    pub fn advance(&self, id: FontId, glyph: u32) -> Option<u16> {
        let font = self.face(id)?.font()?;
        if glyph >= font.num_glyphs() {
            return None;
        }
        font.tables().hmtx().ok()?.advance(GlyphId::new(glyph))
    }

    /// Returns the vertical origin Y coordinate of `glyph` in font units above the horizontal
    /// baseline, from `VORG` (for CFF fonts) or `glyf` `yMax + vmtx` `topSideBearing` (for
    /// TrueType fonts). Returns `None` when the face lacks vertical metrics or outline bounds.
    #[must_use]
    pub fn vertical_origin_y(&self, id: FontId, glyph: u32) -> Option<i16> {
        let font = self.face(id)?.font()?;
        if glyph >= font.num_glyphs() {
            return None;
        }
        let gid = GlyphId::new(glyph);
        let tables = font.tables();
        if let Ok(vorg) = tables.vorg() {
            return Some(vorg.vertical_origin_y(gid));
        }
        let vmtx = tables.vmtx().ok()?;
        let tsb = vmtx.side_bearing(gid)?;
        let loca = tables.loca(None).ok()?;
        let glyf = tables.glyf().ok()?;
        let outline = loca.get_glyf(gid, &glyf).ok()??;
        outline.y_max().checked_add(tsb)
    }

    /// Returns the outline of a glyph in font units, without hinting.
    ///
    /// A glyph without contours, such as a space, has an empty outline.
    ///
    /// # Errors
    ///
    /// Returns an [`OutlineError`] that names the cause for an unknown face, a glyph that the
    /// font does not have (the test of [`FontDb::advance`]), a font without a table of
    /// outlines, or an outline that does not read.
    pub fn outline(&self, id: FontId, glyph: u32) -> Result<Vec<PathCommand>, OutlineError> {
        let scaler = self
            .face(id)
            .and_then(Face::scaler)
            .ok_or(OutlineError::UnknownFont)?;
        if glyph >= scaler.font().num_glyphs() {
            return Err(OutlineError::UnknownGlyph);
        }
        let Some(outline) = scaler.outline(GlyphId::new(glyph)) else {
            let outlines = scaler.font().outline_glyphs();
            return Err(if outlines.source().is_none() {
                OutlineError::NoOutlines
            } else {
                OutlineError::Unreadable
            });
        };
        let mut sink = Recorder::default();
        outline
            .draw(DrawMemory::Scratch, &mut sink)
            .map_err(|_| OutlineError::Unreadable)?;
        Ok(sink.commands)
    }

    /// Returns the glyph box of the outline that [`FontDb::outline`] gives of a glyph, or `None`
    /// for a glyph without contours, such as a space.
    ///
    /// The face keeps the answer for each of its glyphs, and the clones of the database share
    /// it, so a later call for the same glyph reads no outline.
    ///
    /// # Errors
    ///
    /// As [`FontDb::outline`].
    pub fn glyph_box(&self, id: FontId, glyph: u32) -> Result<Option<GlyphBox>, OutlineError> {
        let boxes = self
            .face(id)
            .and_then(Face::glyph_boxes)
            .ok_or(OutlineError::UnknownFont)?;
        let slot = usize::try_from(glyph)
            .ok()
            .and_then(|index| boxes.get(index))
            .ok_or(OutlineError::UnknownGlyph)?;
        *slot.get_or_init(|| {
            self.outline(id, glyph)
                .map(|outline| GlyphBox::of(&outline))
        })
    }
}

/// Records the commands that skrifa draws.
#[derive(Default)]
struct Recorder {
    commands: Vec<PathCommand>,
}

impl PathSink for Recorder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.commands.push(PathCommand::MoveTo(Point { x, y }));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.commands.push(PathCommand::LineTo(Point { x, y }));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let control = Point { x: cx0, y: cy0 };
        self.commands
            .push(PathCommand::QuadTo(control, Point { x, y }));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let first = Point { x: cx0, y: cy0 };
        let second = Point { x: cx1, y: cy1 };
        self.commands
            .push(PathCommand::CubicTo(first, second, Point { x, y }));
    }

    fn close(&mut self) {
        self.commands.push(PathCommand::Close);
    }
}

#[cfg(test)]
mod tests {
    use skrifa::PathSink;

    use super::{PathCommand, Point, Recorder};

    #[test]
    fn records_every_command() {
        let mut sink = Recorder::default();
        sink.move_to(1.0, 2.0);
        sink.line_to(3.0, 4.0);
        sink.quad_to(5.0, 6.0, 7.0, 8.0);
        sink.curve_to(9.0, 10.0, 11.0, 12.0, 13.0, 14.0);
        sink.close();
        let p = |x, y| Point { x, y };
        assert_eq!(
            sink.commands,
            [
                PathCommand::MoveTo(p(1.0, 2.0)),
                PathCommand::LineTo(p(3.0, 4.0)),
                PathCommand::QuadTo(p(5.0, 6.0), p(7.0, 8.0)),
                PathCommand::CubicTo(p(9.0, 10.0), p(11.0, 12.0), p(13.0, 14.0)),
                PathCommand::Close,
            ]
        );
    }
}
