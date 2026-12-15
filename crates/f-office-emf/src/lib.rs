//! EMF images (MS-EMF) and WMF images (MS-WMF), drawn as display list items.
//!
//! An Enhanced Metafile is a list of GDI records: objects such as pens, brushes and fonts, and
//! drawing records that use them, such as lines, polygons, paths, bitmaps and text. [`play`]
//! plays the records of a file into a frame on the page and returns what they draw, in order.
//! [`play_wmf`] does the same for a Windows Metafile, the older form with 16-bit records.
//! Lines and the outlines of shapes become filled paths, a bitmap becomes an image item in the
//! BMP format, and text comes back as [`Text`], because which font a face name finds and how
//! its glyphs are placed belong to the format crate.
//!
//! The file's frame (`rclFrame` of its header) fills the frame on the page. When an EMF file
//! carries an `EMF+` stream in `EMR_COMMENT` records with at least one vector drawing record and
//! every EMF+ object and record is supported, the EMF+ player draws it; otherwise, EMF+ comments
//! are skipped and the GDI player draws the GDI records beside them. The clip of an EMF file's records cuts
//! what they draw ([`Drawing::Clipped`]): clip rectangles, clip paths and regions that replace
//! the clip or cut it, the meta region, the clip that a saved state keeps, and the rectangle of
//! a clipped text record. The other ways to combine a clip and the clips of a WMF file are
//! left out. Each record
//! that would change the drawing and is left out or not
//! honoured gives a [`Warning`] beside the drawing; a record that sets a mode to what the
//! players already draw with, or that changes nothing that they draw, gives none.
//!
//! The coordinates of an EMF file are integers, but its world transform holds floats, so this
//! crate works in floats and rounds once when an item reaches the display list.

mod character_set;
mod codes;
mod command;
mod dib;
mod emf;
mod emfplus;
mod geometry;
mod map;
mod player;
mod read;
mod stroke;
mod warning;
mod wmf;

use f_office_paint::{GroupClip, Item, Rgb, Turn};
use f_office_units::Length;

pub use emf::{FrameSpan, frame_size, play, play_with_span};
pub use warning::{RecordType, Warned, Warning, Warnings};
pub use wmf::{
    PlaceableSize, WindowShare, creates_palette, placeable_size, play_wmf, play_wmf_with_span,
};

/// The place of a picture on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The left edge.
    pub x: Length,
    /// The top edge.
    pub y: Length,
    /// The width.
    pub width: Length,
    /// The height.
    pub height: Length,
}

/// One thing that a metafile draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drawing {
    /// A display list item.
    Item(Item),
    /// A line of text, for the format crate to draw with its fonts.
    Text(Text),
    /// Drawings that show only inside a clip of the records.
    Clipped(Clipped),
}

/// Drawings in painting order that show only inside a clip of an EMF file's records (MS-EMF
/// 2.3.2), such as a clip rectangle, a clip path or the rectangle of a clipped text record.
/// The outermost clip holds the others, one inside another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clipped {
    /// The outline outside which the drawings show nothing, in display list units.
    pub clip: GroupClip,
    /// The drawings, in painting order.
    pub drawings: Vec<Drawing>,
}

/// A line of text that a metafile draws (`EMR_EXTTEXTOUTW`), in display list units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    /// The text.
    pub text: String,
    /// The face name of the font (`lfFaceName`).
    pub face: String,
    /// The size of the font, at the scale of the line before its turn.
    pub height: FontHeight,
    /// The size of the font in logical units, as the record writes it without its sign
    /// (`|lfHeight|`). The size of a logical unit at the scale of the line is `height` over
    /// it. `None` for a line of EMF+ text, whose font has no size in GDI's logical units.
    pub logical_height: Option<u32>,
    /// The weight of the font, such as 400 for regular and 700 for bold.
    pub weight: i32,
    /// Whether the font is italic.
    pub italic: bool,
    /// Whether the text is underlined.
    pub underline: bool,
    /// Whether the text is struck through (`lfStrikeOut`).
    pub strikeout: bool,
    /// The character set of the font (`lfCharSet`), as the record writes it.
    pub charset: u8,
    /// The pitch and family of the font (`lfPitchAndFamily`): the pitch in its low two bits
    /// and the family in its high four.
    pub pitch_and_family: u8,
    /// The color of the text.
    pub color: Rgb,
    /// The background color to fill behind the text when `SetBkMode(OPAQUE)` is active.
    pub background: Option<Rgb>,
    /// The reference point of the text.
    pub x: i64,
    /// The reference point of the text.
    pub y: i64,
    /// How the text lies around its reference point.
    pub align: TextAlign,
    /// How the glyphs step along the line.
    pub spacing: Spacing,
    /// How the line turns and stretches about its reference point: by the font's escapement
    /// (`lfEscapement`, counterclockwise on the device), then by the stretch of the picture's
    /// frame on the page. It gives where a step along the baseline and a step down a glyph go,
    /// and each glyph turns and stretches by it too; `None` for a level line that the frame
    /// stretches alike both ways.
    pub turn: Option<Turn>,
}

/// How the glyphs of a line of metafile text step along it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Spacing {
    /// Each glyph by its own advance at the line's em, unkerned: GDI text whose record gives no
    /// advances.
    Own,
    /// Each character by the advance that the record gives, at the scale of the line before its
    /// turn.
    Given(Vec<i64>),
    /// EMF+ text: the line is shaped with the face's standard ligatures and the kerning pairs of
    /// the `kern` feature of its `GPOS` table, never those of its `kern` table,
    /// and each glyph steps by its kerned advance at the em `step_em`, at the scale of the line
    /// before its turn, which is larger than the em that the glyphs are drawn at.
    Shaped {
        /// The em at which the glyphs' kerned advances are taken.
        step_em: i64,
    },
    /// Each character's target advance in thousandths of the em, for a line that the picture
    /// holds as a PDF text array: each glyph advances by its width in thousandths of the em,
    /// rounded to the nearest, less the array's whole adjustment after it, which is its
    /// unrounded width less the target plus one half, cut toward zero.
    Thousandths(Vec<i64>),
}

/// The size of a metafile font: the height of its em, or of its character cell, which is the
/// ascent and the descent of the font together (`lfHeight` below or above 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontHeight {
    /// The height of the em.
    Em(i64),
    /// The height of the character cell.
    Cell(i64),
}

/// How a line of text lies around its reference point (`SetTextAlign`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextAlign {
    /// Where the reference point lies across the text.
    pub horizontal: Horizontal,
    /// Where the reference point lies up and down.
    pub vertical: Vertical,
}

/// Where the reference point of a line of text lies across it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Horizontal {
    /// At the start of the text.
    #[default]
    Left,
    /// In the middle of the text.
    Center,
    /// At the end of the text.
    Right,
}

/// Where the reference point of a line of text lies up and down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vertical {
    /// At the top of the character cell.
    #[default]
    Top,
    /// On the baseline.
    Baseline,
    /// At the bottom of the character cell.
    Bottom,
    /// The face's win top above the baseline at the em, unrounded: where a line of EMF+ text
    /// hangs from the top of its layout rectangle.
    WinTop,
}

#[cfg(test)]
mod tests;
