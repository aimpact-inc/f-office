//! Upright text-run extraction from a laid-out [`Page`] for text layers and parity checks.

use std::ops::Range;

use f_office_fonts::FontDb;

use crate::{GlyphRun, Page, Painted};

/// One glyph of a [`TextRun`]: the left edge and the advance of its cell, and the bytes of the
/// run's text that it shows.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RunGlyph {
    /// The left edge of the glyph's cell, its origin, in points from the page's left edge.
    pub left: f64,
    /// The glyph's advance in points.
    pub width: f64,
    /// The byte range of the run's text that the glyph shows.
    pub text: Range<usize>,
}

/// A run of upright text on a page, for a text layer: its text, its font size, the box of its
/// glyphs' cells from the ascender to the descender of its font, and its glyphs.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextRun {
    /// The text that the glyphs show.
    pub text: String,
    /// The font size in points.
    pub size: f64,
    /// The left edge of the box, in points from the page's left edge.
    pub left: f64,
    /// The top edge of the box, in points from the page's top edge.
    pub top: f64,
    /// The width of the box in points.
    pub width: f64,
    /// The height of the box in points.
    pub height: f64,
    /// The baseline, in points from the page's top edge.
    pub baseline: f64,
    /// The glyphs in the order of the text.
    pub glyphs: Vec<RunGlyph>,
}

impl TextRun {
    /// The end of each glyph's text, counted in UTF-16 code units from the start of the run's
    /// text, as JavaScript counts the characters of a string.
    #[must_use]
    pub fn utf16_ends(&self) -> Vec<u32> {
        let units = |end: usize| {
            let head = self.text.get(..end).unwrap_or(&self.text);
            u32::try_from(head.encode_utf16().count()).unwrap_or(u32::MAX)
        };
        self.glyphs
            .iter()
            .map(|glyph| units(glyph.text.end))
            .collect()
    }
}

/// The upright text runs of `page` in painting order. A turned run, a run without glyphs, and a
/// run whose font `fonts` does not have are left out.
#[must_use]
pub fn text_runs(page: &Page, fonts: &FontDb) -> Vec<TextRun> {
    page.painted()
        .into_iter()
        .filter_map(|item| match item {
            Painted::Glyphs(run) => text_run(run, fonts),
            _ => None,
        })
        .collect()
}

/// Converts one upright [`GlyphRun`] into a [`TextRun`].
#[expect(
    clippy::float_arithmetic,
    reason = "extracts f64 point boxes and glyph advances for output text layers"
)]
fn text_run(run: &GlyphRun, fonts: &FontDb) -> Option<TextRun> {
    if run.turn.is_some() {
        return None;
    }
    let metrics = fonts.metrics(run.font)?;
    let size = run.size.points_f64();
    let scale = size / f64::from(metrics.units_per_em);
    let glyphs: Vec<RunGlyph> = run
        .glyphs
        .iter()
        .map(|glyph| RunGlyph {
            left: glyph.x.points_f64(),
            width: f64::from(fonts.advance(run.font, glyph.id).unwrap_or(0)) * scale,
            text: run.glyph_range(glyph).unwrap_or(0..0),
        })
        .collect();
    let baseline = run.glyphs.first()?.y.points_f64();
    let left = glyphs
        .iter()
        .map(|glyph| glyph.left)
        .fold(f64::INFINITY, f64::min);
    let right = glyphs
        .iter()
        .map(|glyph| glyph.left + glyph.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let top = baseline - f64::from(metrics.hhea.ascender) * scale;
    let bottom = baseline - f64::from(metrics.hhea.descender) * scale;
    Some(TextRun {
        text: run.text.clone(),
        size,
        left,
        top,
        width: right - left,
        height: bottom - top,
        baseline,
        glyphs,
    })
}

#[cfg(test)]
mod tests;
