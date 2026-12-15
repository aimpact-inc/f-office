//! Streams a display list directly as PDF.
//!
//! [`write_pdf_to`] writes one PDF page for each page of a display list directly to any
//! [`std::io::Write`] sink without buffering the full PDF document in memory, and [`write_pdf`]
//! collects the same output into a `Vec<u8>`.
//!
//! Each glyph run becomes text in its subsetted CID font from the font database at the run's size
//! and color. F-Office shapes all text itself, so glyph IDs pass through unchanged without
//! reshaping or reordering. Each glyph sits at its display-list position and carries its text via
//! `/ToUnicode` (and `/ActualText` when one glyph stands for multiple text strings). Rectangles,
//! paths, axial gradients, clipped groups, and PNG/JPEG/GIF/BMP/TIFF images are emitted in
//! painting order. Images are deduplicated and flushed straight to the sink on first use without
//! retaining raw image bytes across pages.
//!
//! The PDF holds no dates and no XMP metadata, so the same display list and fonts always produce
//! identical bytes.

mod fonts;
mod images;
mod navigation;
mod outline_font;
mod page;
mod stream;
mod text;

use std::collections::HashMap;
use std::fmt;
use std::io::Write;

use f_office_fonts::{FontDb, FontId};
use f_office_paint::{self as paint, DisplayList, GlyphRun, GradientStop, ImageFault, ImageFormat};
use f_office_units::Length;
use pdf_writer::Chunk;

use crate::fonts::UsedFonts;
use crate::images::EmittedImages;
pub use crate::navigation::{
    PdfDestination, PdfLink, PdfLinkTarget, PdfNavigation, PdfOutlineItem, PdfRect,
};
use crate::page::DocState;
use crate::stream::StreamPdf;

/// Why a display list could not be written as PDF.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The display list has no page. A PDF needs at least one.
    NoPages,
    /// A page has a width or a height that is not positive.
    PageSize,
    /// A glyph run names a font that the font database does not hold.
    UnknownFont(FontId),
    /// A font from the font database cannot be parsed or embedded.
    UnreadableFont(FontId),
    /// A glyph run names a glyph that its font does not have.
    UnknownGlyph {
        /// The font of the run.
        font: FontId,
        /// The glyph ID.
        glyph: u32,
    },
    /// A glyph's text range is not a range of whole characters in the text of its run.
    TextRange,
    /// A group's clip is an empty or invalid path.
    Clip,
    /// The PDF writer could not subset a font or write to the output sink.
    Write(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPages => f.write_str("the display list has no page"),
            Self::PageSize => f.write_str("a page has a size that is not positive"),
            Self::UnknownFont(id) => write!(f, "the font database has no font {}", id.index()),
            Self::UnreadableFont(id) => write!(f, "font {} cannot be embedded", id.index()),
            Self::UnknownGlyph { font, glyph } => {
                write!(f, "font {} has no glyph {glyph}", font.index())
            }
            Self::TextRange => f.write_str("a glyph's text range is not in its run's text"),
            Self::Clip => f.write_str("a group's clip is not a path that krilla can build"),
            Self::Write(message) => write!(f, "the PDF cannot be written: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// What the PDF writer left out of a display list, and went on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Warning {
    /// An image that the PDF leaves out: its format, and why.
    ImageSkipped {
        /// The image's format.
        format: ImageFormat,
        /// Why the PDF leaves it out.
        fault: ImageFault,
    },
}

impl Warning {
    /// The warning's kind, a short name that stays the same across versions, for a caller
    /// that counts warnings.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::ImageSkipped { .. } => "pdf-image-skipped",
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ImageSkipped { format, fault } => {
                write!(
                    f,
                    "an image in {format} format is left out of the PDF: {fault}"
                )
            }
        }
    }
}

/// The warnings of a written PDF.
pub type Warnings = f_office_warnings::Warnings<Warning>;

/// A written PDF with its warnings.
pub type Warned<T> = f_office_warnings::Warned<T, Warning>;

/// Writes a display list as a PDF file into a `Vec<u8>`, returning the bytes with any warnings.
///
/// For large documents or file outputs, prefer [`write_pdf_to`] to stream objects directly to an
/// [`std::io::Write`] sink without holding the whole PDF in memory.
///
/// # Errors
///
/// Returns an error when the list has no page, when a page size is not positive, when a glyph
/// run names a font or a glyph that `fonts` does not hold, when a glyph's text range is not in
/// its run's text, or when a font cannot be subsetted or written.
pub fn write_pdf(list: &DisplayList, fonts: &FontDb) -> Result<Warned<Vec<u8>>, Error> {
    write_pdf_with_navigation(list, fonts, &PdfNavigation::default())
}

/// Writes a display list as a PDF file into a `Vec<u8>` together with clickable link annotations
/// and document outline entries, returning the bytes with any warnings.
///
/// # Errors
///
/// Returns an error when the list has no page, when a page size is not positive, when a glyph
/// run names a font or a glyph that `fonts` does not hold, when a glyph's text range is not in
/// its run's text, or when a font cannot be subsetted or written.
pub fn write_pdf_with_navigation(
    list: &DisplayList,
    fonts: &FontDb,
    navigation: &PdfNavigation,
) -> Result<Warned<Vec<u8>>, Error> {
    let mut out = Vec::new();
    let warned = write_pdf_with_navigation_to(list, fonts, navigation, &mut out)?;
    Ok(Warned::new(out, warned.warnings))
}

/// Streams a display list directly as a PDF 1.7 document into `writer`, flushing each image
/// `XObject`, page content stream, and subsetted font object immediately as it is produced.
///
/// # Errors
///
/// Returns an error when the list has no page, when a page size is not positive, when a glyph
/// run names a font or a glyph that `fonts` does not hold, when a glyph's text range is not in
/// its run's text, when a font cannot be subsetted, or when writing to `writer` fails.
pub fn write_pdf_to<W: Write>(
    list: &DisplayList,
    fonts: &FontDb,
    writer: &mut W,
) -> Result<Warned<()>, Error> {
    write_pdf_with_navigation_to(list, fonts, &PdfNavigation::default(), writer)
}

/// Streams a display list directly as a PDF 1.7 document into `writer` together with clickable
/// link annotations (`/Annots`) and a hierarchical document outline (`/Outlines`).
///
/// # Errors
///
/// Returns an error when the list has no page, when a page size is not positive, when a glyph
/// run names a font or a glyph that `fonts` does not hold, when a glyph's text range is not in
/// its run's text, when a font cannot be subsetted, or when writing to `writer` fails.
pub fn write_pdf_with_navigation_to<W: Write>(
    list: &DisplayList,
    fonts: &FontDb,
    navigation: &PdfNavigation,
    writer: &mut W,
) -> Result<Warned<()>, Error> {
    let pages = list.pages();
    if pages.is_empty() {
        return Err(Error::NoPages);
    }
    let mut pdf = StreamPdf::start(writer)?;
    let pages_ref = pdf.alloc();
    // Pre-allocate every page Ref up front so forward internal link annotations can reference
    // later pages while still streaming each page immediately.
    let page_refs: Vec<pdf_writer::Ref> = (0..pages.len()).map(|_| pdf.alloc()).collect();
    let page_heights: Vec<Length> = pages.iter().map(paint::Page::height).collect();

    let mut links_by_page: Vec<Vec<&PdfLink>> = vec![Vec::new(); pages.len()];
    for link in &navigation.links {
        if let Some(bucket) = links_by_page.get_mut(link.page) {
            bucket.push(link);
        }
    }

    let mut state = DocState {
        pdf,
        fonts: UsedFonts::new(fonts),
        images: EmittedImages::default(),
        ext_gstates: HashMap::new(),
        warnings: Warnings::new(),
    };
    for ((page, &leaf_ref), page_links) in pages.iter().zip(&page_refs).zip(links_by_page.iter()) {
        page::write_page(
            page,
            leaf_ref,
            pages_ref,
            page_links,
            &page_refs,
            &page_heights,
            &mut state,
        )?;
    }
    state.fonts.emit_all(&mut state.pdf)?;
    let outlines_ref = navigation::emit_outlines(
        &navigation.outlines,
        &page_refs,
        &page_heights,
        &mut state.pdf,
    )?;
    let mut pages_chunk = Chunk::new();
    let count = i32::try_from(page_refs.len())
        .map_err(|_| Error::Write("too many pages for PDF".into()))?;
    pages_chunk.pages(pages_ref).kids(page_refs).count(count);
    state.pdf.emit(pages_ref, &pages_chunk)?;
    state.pdf.finish(pages_ref, outlines_ref)?;
    Ok(Warned::new((), state.warnings))
}

/// The commands of a clip or filled path, where a four-corner figure gets a closing line back to
/// its first corner before `Close` so readers do not simplify near-rectangular quads to their
/// bounding boxes or elide near-identity rectangular clips.
pub(crate) fn clip_commands(commands: &[paint::PathCommand]) -> Vec<paint::PathCommand> {
    use paint::PathCommand::{Close, LineTo, MoveTo};
    match *commands {
        [MoveTo(first), LineTo(a), LineTo(b), LineTo(c), Close] if c != first => {
            vec![
                MoveTo(first),
                LineTo(a),
                LineTo(b),
                LineTo(c),
                LineTo(first),
                Close,
            ]
        }
        [MoveTo(first), LineTo(a), LineTo(b), LineTo(c), LineTo(last)] => {
            vec![
                MoveTo(first),
                LineTo(a),
                LineTo(b),
                LineTo(c),
                LineTo(last),
                Close,
            ]
        }
        _ => commands.to_vec(),
    }
}

/// The scale and local length of a picture's side so that `scale * printed(number) * stretch`
/// matches `side` within [`SIDE_ERROR`].
pub(crate) fn side_scale(side: f64, start: SideStart, stretch: f64) -> (f32, f32) {
    let written = side / stretch;
    let own = decimal(written);
    if start.error(side, stretch, own) <= SIDE_ERROR {
        return (1.0, own);
    }
    let mut scale = 2.0_f32;
    for _ in 0..SIDE_SCALES {
        let factor = printed(scale);
        let number = nearest_printed(written, factor, to_f32(written / factor));
        if start.error(side, factor * stretch, number) <= SIDE_ERROR {
            return (scale, number);
        }
        scale = scale.next_up();
    }
    (1.0, own)
}

/// Where a picture's side starts in the transform that draws it.
#[derive(Clone, Copy)]
pub(crate) enum SideStart {
    Corner,
    Centre,
}

impl SideStart {
    fn error(self, side: f64, scale: f64, number: f32) -> f64 {
        let whole = (scale * printed(number) - side).abs();
        match self {
            Self::Corner => whole,
            Self::Centre => {
                let half = printed(number / 2.0);
                let before = (scale * half - side / 2.0).abs();
                let after = (scale * (printed(number) - half) - side / 2.0).abs();
                before.max(after).max(whole)
            }
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "the number of half-EMUs to the point is exact in double precision"
)]
const SIDE_ERROR: f64 = 0.4 / Length::UNITS_PER_POINT as f64;
const SIDE_SCALES: usize = 4_096;

/// Whole-point anchor keeping local coordinates small enough for exact half-EMU single-precision
/// representation in PDF content streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    pub(crate) x: Length,
    pub(crate) foot: Length,
    pub(crate) y: Length,
}

impl Anchor {
    const REACH: i64 = 256 * Length::UNITS_PER_POINT;

    pub(crate) fn at(height: Length, x: Length, y: Length) -> Self {
        let whole = |length: Length| {
            let point = Length::UNITS_PER_POINT;
            Length::from_units(length.units().div_euclid(point) * point)
        };
        let foot = whole(height - y);
        Self {
            x: whole(x),
            foot,
            y: height - foot,
        }
    }

    pub(crate) fn middle(
        height: Length,
        (left, top): (Length, Length),
        (right, bottom): (Length, Length),
    ) -> Self {
        let half = |a: Length, b: Length| Length::from_units(a.units().midpoint(b.units()));
        Self::at(height, half(left, right), half(top, bottom))
    }

    pub(crate) fn reaches(self, x: Length, y: Length) -> bool {
        (x - self.x).units().abs() < Self::REACH && (y - self.y).units().abs() < Self::REACH
    }

    pub(crate) fn of_line(height: Length, x: Length, y: Length) -> Self {
        let anchor = Self::at(height, x, y);
        if anchor.y != y {
            return anchor;
        }
        let point = Length::from_units(Length::UNITS_PER_POINT);
        Self {
            x: anchor.x,
            foot: anchor.foot - point,
            y: anchor.y + point,
        }
    }

    pub(crate) fn matrix(self) -> [f32; 6] {
        [1.0, 0.0, 0.0, -1.0, points(self.x), points(self.foot)]
    }

    pub(crate) fn undone_matrix(self) -> [f32; 6] {
        [1.0, 0.0, 0.0, -1.0, -points(self.x), points(self.foot)]
    }

    pub(crate) fn turned_matrix(self, turn: paint::Turn) -> [f32; 6] {
        let [xx, yx, xy, yy] = turn_entries(turn);
        [xx, -yx, xy, -yy, points(self.x), points(self.foot)]
    }

    pub(crate) fn local(self, x: Length, y: Length) -> (f32, f32) {
        (
            decimal((x - self.x).points_f64()),
            decimal((y - self.y).points_f64()),
        )
    }
}

/// Whole-point anchor with optional scale for wide filled paths and rectangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FillAnchor {
    pub(crate) anchor: Anchor,
    hundredths: u32,
}

impl FillAnchor {
    const REACH: f64 = 255.0;

    pub(crate) fn middle(
        height: Length,
        (left, top): (Length, Length),
        (right, bottom): (Length, Length),
    ) -> Self {
        let anchor = Anchor::middle(height, (left, top), (right, bottom));
        let reach = [
            left - anchor.x,
            right - anchor.x,
            top - anchor.y,
            bottom - anchor.y,
        ]
        .into_iter()
        .map(|distance| distance.points_f64().abs())
        .fold(0.0, f64::max);
        let hundredths = if reach < Self::REACH {
            100
        } else {
            hundredths_above(reach / Self::REACH)
        };
        Self { anchor, hundredths }
    }

    fn scale(self) -> f64 {
        printed(to_f32(f64::from(self.hundredths) / 100.0))
    }

    pub(crate) fn matrix(self) -> [f32; 6] {
        let scale = to_f32(self.scale());
        let Anchor { x, foot, .. } = self.anchor;
        [scale, 0.0, 0.0, -scale, points(x), points(foot)]
    }

    fn number(self, value: f64) -> f32 {
        if self.hundredths == 100 {
            return decimal(value);
        }
        let scale = self.scale();
        nearest_printed(value, scale, to_f32(value / scale))
    }

    pub(crate) fn local(self, x: Length, y: Length) -> (f32, f32) {
        (
            self.number((x - self.anchor.x).points_f64()),
            self.number((y - self.anchor.y).points_f64()),
        )
    }

    /// A length, such as a radius, in the fill's own units.
    pub(crate) fn length(self, length: Length) -> f32 {
        self.number(length.points_f64())
    }

    pub(crate) fn span(self, start: Length, length: Length) -> (f32, f32) {
        let from = start.points_f64();
        let to = from + length.points_f64();
        (self.number(from.min(to)), self.number(from.max(to)))
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the ratio of a place on a page to the reach of a fill is positive and small"
)]
fn hundredths_above(ratio: f64) -> u32 {
    (ratio * 100.0).ceil() as u32
}

pub(crate) fn upright_start(
    turn: paint::Turn,
    anchor: Anchor,
    origin: &paint::Glyph,
) -> (f64, f64) {
    let [xx, yx, xy, yy] = [turn.xx, turn.yx, turn.xy, turn.yy].map(i64::from);
    let (dx, dy) = (
        (origin.x - anchor.x).points_f64(),
        (origin.y - anchor.y).points_f64(),
    );
    let determinant = xx * yy - xy * yx;
    if determinant == 0 {
        return (dx, dy);
    }
    let [xx, yx, xy, yy, determinant] = [xx, yx, xy, yy, determinant].map(exact_count);
    let scale = f64::from(paint::Turn::SCALE);
    (
        (yy * dx - xy * dy) * scale / determinant,
        (xx * dy - yx * dx) * scale / determinant,
    )
}

#[expect(
    clippy::cast_precision_loss,
    reason = "the entries of a turn and their products stay far below 2^53"
)]
fn exact_count(count: i64) -> f64 {
    count as f64
}

pub(crate) fn turn_entries(turn: paint::Turn) -> [f32; 4] {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a turn's entries are millionths of at most a few units, which f32 holds to about 1e-7"
    )]
    [turn.xx, turn.yx, turn.xy, turn.yy].map(|entry| entry as f32 / paint::Turn::SCALE as f32)
}

pub(crate) fn upright_run(run: &GlyphRun, turn: paint::Turn) -> GlyphRun {
    let mut upright = run.clone();
    upright.turn = None;
    let [xx, yx, xy, yy] = [turn.xx, turn.yx, turn.xy, turn.yy].map(i128::from);
    let determinant = xx * yy - xy * yx;
    if let (Some(first), true) = (run.glyphs.first(), determinant != 0) {
        let (x0, y0) = (first.x.units(), first.y.units());
        let scale = i128::from(paint::Turn::SCALE);
        let back = |value: i128| i64::try_from(value * scale / determinant).unwrap_or(0);
        for glyph in &mut upright.glyphs {
            let dx = i128::from(glyph.x.units() - x0);
            let dy = i128::from(glyph.y.units() - y0);
            glyph.x = Length::from_units(x0 + back(yy * dx - xy * dy));
            glyph.y = Length::from_units(y0 + back(xx * dy - yx * dx));
        }
    }
    upright
}

pub(crate) fn stop_offset(place: u32) -> f32 {
    to_f32(f64::from(place.min(GradientStop::END)) / f64::from(GradientStop::END))
}

pub(crate) fn clip_anchor(
    width: Length,
    height: Length,
    commands: &[paint::PathCommand],
) -> Anchor {
    let Some((low, high)) = path_bounds(commands) else {
        return Anchor::at(height, Length::ZERO, Length::ZERO);
    };
    let (low_x, high_x) = if (high.x - low.x).units() < 2 * Anchor::REACH {
        (low.x, high.x)
    } else {
        (
            low.x.clamp(Length::ZERO, width),
            high.x.clamp(Length::ZERO, width),
        )
    };
    let (low_y, high_y) = if (high.y - low.y).units() < 2 * Anchor::REACH {
        (low.y, high.y)
    } else {
        (
            low.y.clamp(Length::ZERO, height),
            high.y.clamp(Length::ZERO, height),
        )
    };
    Anchor::middle(height, (low_x, low_y), (high_x, high_y))
}

pub(crate) fn path_bounds(commands: &[paint::PathCommand]) -> Option<(paint::Point, paint::Point)> {
    use paint::PathCommand::{Close, CubicTo, LineTo, MoveTo, QuadTo};
    let points = commands.iter().flat_map(|command| match *command {
        MoveTo(p) | LineTo(p) => vec![p],
        QuadTo(c, p) => vec![c, p],
        CubicTo(c0, c1, p) => vec![c0, c1, p],
        Close => Vec::new(),
    });
    points.fold(None, |bounds: Option<(paint::Point, paint::Point)>, p| {
        Some(bounds.map_or((p, p), |(low, high)| {
            (
                paint::Point {
                    x: low.x.min(p.x),
                    y: low.y.min(p.y),
                },
                paint::Point {
                    x: high.x.max(p.x),
                    y: high.y.max(p.y),
                },
            )
        }))
    })
}

pub(crate) fn points(length: Length) -> f32 {
    to_f32(length.points_f64())
}

pub(crate) fn decimal(value: f64) -> f32 {
    let nearest = to_f32(value);
    if value.abs() < 256.0 {
        return nearest;
    }
    nearest_printed(value, 1.0, nearest)
}

fn nearest_printed(value: f64, scale: f64, nearest: f32) -> f32 {
    let error = |number: f32| (scale * printed(number) - value).abs();
    let (mut best, mut best_error) = (nearest, error(nearest));
    let (mut above, mut below) = (nearest, nearest);
    for _ in 0..DECIMAL_NEIGHBORS {
        above = above.next_up();
        below = below.next_down();
        for number in [above, below] {
            let found = error(number);
            if found < best_error {
                (best, best_error) = (number, found);
            }
        }
    }
    best
}

const DECIMAL_NEIGHBORS: usize = 2;

pub(crate) fn printed(number: f32) -> f64 {
    let magnitude = number.abs();
    let text = if number == 0.0 || (magnitude > 1e-6 && magnitude < 1e12) {
        ryu::Buffer::new().format(number).to_owned()
    } else {
        number.to_string()
    };
    text.parse().unwrap_or(f64::from(number))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "PDF content streams use f32, keeping page coordinates well below 0.001 points"
)]
pub(crate) fn to_f32(value: f64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests;
