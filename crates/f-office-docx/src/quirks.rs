//! The quirk registry: the behaviors of Word that are not numbers. A quirk is one point where
//! Word's behavior can vary, written as an enum whose variants are the behaviors seen there,
//! each named after what it does. A target's profile names the variant of every quirk, and
//! the profile module is the only code that builds [`Quirks`].
//!
//! The doc comment of each variant ends with lines that give its class and its status, as the
//! parameter registry (`params.rs`) does:
//!
//! ```text
//! /// - class: undocumented
//! /// - status: unknown
//! ```
//!
//! The classes are `specification` (the behavior follows a specification), `compatibility
//! option` (a documented compatibility option selects it), `undocumented` (undocumented
//! behavior of the product) and `regression` (a regression in some builds). F-Office reproduces
//! the target's behavior in every class. The statuses are those of the parameter registry, and
//! an unknown variant counts with the unknown parameters.
//!
//! A quirk starts with the behavior of the base target. A target with another behavior adds a
//! variant, its profile names it, and the code at the quirk's place reads the profile's
//! [`Quirks`] from then on. Until then, each place
//! cites its quirk in a comment.

use std::fmt;

use crate::props::{Strike, Underline};

/// A quirk: an enum of the behaviors seen at one point.
pub trait Quirk: Copy + Sized + 'static {
    /// The quirk's name in a profile: the name of its enum.
    const NAME: &'static str;
    /// The variants, by their names in a profile.
    const VARIANTS: &'static [(&'static str, Self)];

    /// The variant that a profile names `name`.
    #[must_use]
    fn named(name: &str) -> Option<Self> {
        Self::VARIANTS
            .iter()
            .find(|(own, _)| *own == name)
            .map(|(_, variant)| *variant)
    }
}

macro_rules! quirk {
    ($quirk:ident: $($variant:ident),+ $(,)?) => {
        impl Quirk for $quirk {
            const NAME: &'static str = stringify!($quirk);
            const VARIANTS: &'static [(&'static str, Self)] =
                &[$((stringify!($variant), Self::$variant)),+];
        }
    };
}

/// How a document prints its comments and tracked changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Markup {
    /// A document whose body has comments prints with the markup area, and tracked changes
    /// print inline with their marks. Word prints some
    /// documents with comments without the markup area, and why is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    PrintsMarkupArea,
    /// A document prints as it reads with every tracked change accepted, and without its
    /// comments: no markup area, no deleted or moved-away text, no marks and no change bars
    /// (`revisions::accept`).
    ///
    /// - class: undocumented
    /// - status: unknown
    PrintsNoMarkup,
}
quirk!(Markup: PrintsMarkupArea, PrintsNoMarkup);

/// Which color an author's markup takes: its tracked changes, its balloons and the highlights
/// of the words that its comments mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorColors {
    /// An author's tracked changes take one of five colors, picked by a hash of the author's
    /// name, and every balloon and highlight takes one blue line and one pale blue fill. These
    /// are F-Office's colors before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    ByName,
    /// The target numbers a document's authors in the order in which it meets them: each
    /// author that the people part names, in its order, also one without a change; then the
    /// authors of the body's tracked changes, of the headers' and footers', of the comments
    /// part and of the notes, each in its order. The author numbered n draws its tracked
    /// changes and the lines of its balloons in the color n of `ORDERED_AUTHOR_COLORS`, and
    /// fills its balloons and its highlights with the fill n of `ORDERED_AUTHOR_FILLS`, from
    /// the first again after the last.
    ///
    /// - class: undocumented
    /// - status: measured
    InOrderMet,
}
quirk!(AuthorColors: ByName, InOrderMet);

/// How a tracked move marks its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveMarks {
    /// A move marks its text as an insertion or a deletion does: in its author's color, struck
    /// through once where the text left and underlined once where it arrived. This is
    /// F-Office's marking before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AsChanges,
    /// A move marks its text in `MOVE_COLOR`, whoever moved it: struck through twice where the
    /// text left and underlined twice where it arrived.
    ///
    /// - class: undocumented
    /// - status: measured
    DoubleLinesInGreen,
}
quirk!(MoveMarks: AsChanges, DoubleLinesInGreen);

/// How a print with markup fits a page and its markup area on the paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkupPaper {
    /// The paper is the page. The page and the markup area, up to `MARKUP_REACH` right of the
    /// text column, fit the page's width less `MARKUP_PAPER_MARGIN` at a scale in whole steps of
    /// 1/`MARKUP_SCALE_STEPS`; the page starts `MARKUP_X_PIVOT` from the paper's left edge, less
    /// the scale's share of it, and lies `MARKUP_TOP_OFFSET` below the place that centers it on
    /// the page's height. These are F-Office's fit before the rule of the other variant, and
    /// its numbers are those parameters.
    ///
    /// - class: undocumented
    /// - status: derived
    PageInSteps,
    /// The paper is the page's paper form by `PAPER_FORM_CLASS_RULE`. The page and the markup
    /// area, up to `MARKUP_REACH` right of the text column, fill the form's width at the exact
    /// scale; the page starts at the paper's left edge and is centered on the form's height,
    /// and the page keeps its own size, so that it shows the form from its top left corner.
    ///
    /// - class: undocumented
    /// - status: measured
    FormWidth,
}
quirk!(MarkupPaper: PageInSteps, FormWidth);

/// Whether a print with all markup shows a tracked change of formatting in a balloon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatBalloons {
    /// No balloon: a change of formatting shows only in the text's formatting after it.
    ///
    /// - class: undocumented
    /// - status: derived
    Hidden,
    /// A balloon in the markup area for each change of a run's, a paragraph mark's or a
    /// paragraph's properties that changes what the text shows: the label "Formatted:" in the
    /// bold face of the balloon font and Word's words for the change in its regular face, or
    /// the bare label "Formatted" where Word has no words for it. Adjacent runs with the same
    /// change share one balloon; the change of removed text has none. The paragraph's balloon
    /// stands at its first line, before the runs' balloons of that line, a run's at the line of
    /// its first character, and the paragraph mark's at the paragraph's last line.
    ///
    /// - class: undocumented
    /// - status: measured
    Shown,
}
quirk!(FormatBalloons: Hidden, Shown);

/// How a print with markup draws its markup area, its balloons and the lines from their anchors
/// in the text to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BalloonShape {
    /// The gray markup area from `MARKUP_GRAY_START` right of the text column; each balloon a
    /// box from `BALLOON_START` right of the text column, `BALLOON_WIDTH` wide, outlined by
    /// lines one device dot wide inside its edges; a solid line one dot thick from the text
    /// column's right edge at the anchor line, stepping down at the gray area's edge to a
    /// balloon that stands lower. These are F-Office's shapes before the rule of the other
    /// variant, and their numbers are those parameters.
    ///
    /// - class: undocumented
    /// - status: derived
    Square,
    /// The gray markup area from `ROUND_MARKUP_GRAY_START` right of the text column; each
    /// balloon a box whose line, `ROUND_BALLOON_LINE` steps of `ROUND_BALLOON_LINE_STEPS_PER_INCH`
    /// wide on the page and a whole number of them on the paper, runs from
    /// `ROUND_BALLOON_LEFT` right of the text column, `ROUND_BALLOON_WIDTH` wide, from the
    /// top of its anchor's line, with corners of radius `ROUND_BALLOON_RADIUS` at the middle of
    /// the line; a balloon below another starts `ROUND_BALLOON_GAP` below its line. A dotted
    /// line of squares `CONNECTOR_DOT` wide every `CONNECTOR_STEP` on the paper, in the
    /// author's color, runs from the balloon's left edge `CONNECTOR_DROP` below its top to
    /// `CONNECTOR_ELBOW` right of the text column, at the bottom of the anchor line's fill
    /// ([`CommentFill`]), and on along that bottom to the anchor; for a change of a paragraph's
    /// properties, which has no place on the line, it ends at the middle of the line's box. A
    /// change mark, a triangle
    /// `CHANGE_MARK_BASE` wide and `CHANGE_MARK_HEIGHT` high, filled and with a line
    /// `CHANGE_MARK_LINE` wide on the paper about it, its base's middle `CHANGE_MARK_DROP` on
    /// the paper below the level line, marks the anchor of a change of formatting and of a
    /// deleted cell: pointing up with its tip at the anchor's place, the left edge of a deleted
    /// cell's text; for a change of a paragraph's properties, pointing left with its tip
    /// `PARAGRAPH_CHANGE_MARK_TIP` right of the text column, where a short level line from the
    /// connector's elbow ends at its base. A deleted cell's balloon, its connector and its
    /// change mark take the color `DELETED_CELL_COLOR`.
    ///
    /// - class: undocumented
    /// - status: measured
    Round,
}
quirk!(BalloonShape: Square, Round);

/// Where a print with all markup fills a comment's range on each body line that holds a part of
/// it (**Comment fill**): across, from the left edge of the part's first glyph to the right
/// edge of its last, and down, as the variant says. A line's fill's bottom is also where the
/// round balloons' connectors meet the line ([`BalloonShape::Round`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentFill {
    /// The line's box, from its top to its bottom, over the spaces at the line's end too. This
    /// keeps F-Office's existing fills rather than asserting a behavior of the targets that
    /// choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    LineBox,
    /// The box of the line's text, from the ascent of its tallest run above the baseline that
    /// the line draws on to the descent of its deepest below it, whatever runs the range
    /// holds; a line of exact spacing fills its whole box. The extra room of a line of a
    /// multiple or of at-least spacing lies outside the fill, and so do the spaces at the
    /// line's end.
    ///
    /// - class: undocumented
    /// - status: measured
    TextBox,
}
quirk!(CommentFill: LineBox, TextBox);

/// The label at the start of a comment's balloon in a print with markup, "Commented \[K1\]: ",
/// which the balloon of a deleted cell shows alone as "Deleted Cells": its face where the
/// document has no "Balloon Text" style, in bold, and how it sizes the line that holds it.
/// Where the document has that style, the label takes the style's face in bold, at the style's
/// size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentLabel {
    /// Times New Roman, and a run of the comment's first paragraph, whose ascent and descent
    /// size its line as any text's do. This keeps F-Office's existing labels rather than
    /// asserting how the targets that choose it size the line.
    ///
    /// - class: undocumented
    /// - status: derived
    TimesText,
    /// Segoe UI, and a label of the comment's first paragraph, as a list label is: its ascent
    /// sizes its line, and its descent stays out of the line where the line holds text
    /// ([`ListLabelDescent`]).
    ///
    /// - class: undocumented
    /// - status: measured
    SegoeLabel,
}
quirk!(CommentLabel: TimesText, SegoeLabel);

/// The brackets at the ends of a comment's range in a print with all markup: an opening one at
/// the left of the range's first line and a closing one at the right of its last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentBracket {
    /// A bar one device dot wide over the whole box of the line, inside the edges of the
    /// range's fill. This keeps F-Office's existing brackets rather than asserting how the
    /// targets that choose it draw them.
    ///
    /// - class: undocumented
    /// - status: derived
    LineBoxDot,
    /// A bar outside the range's glyphs on the line, the closing one also outside the spaces at
    /// the line's end that the fill leaves out, from a little below the line's top in whole
    /// pixels of the layout device to a little above its bottom in whole pixels, the largest
    /// over the line's runs, with a short serif at each end that slants into the range at 45
    /// degrees. The bar and the serifs are as wide as a line of the paper, and the PDF writer
    /// moves their points as it moves a filled rectangle's edges.
    ///
    /// - class: undocumented
    /// - status: measured
    PixelBar,
}
quirk!(CommentBracket: LineBoxDot, PixelBar);

/// The color of the line along a run's glyphs (`w14:textOutline`) whose solid fill names a color
/// of the theme (`w14:schemeClr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOutlineColor {
    /// Yellow, `OUTLINE_THEME_COLOR`, whatever the color, as Word for Mac draws it.
    ///
    /// - class: undocumented
    /// - status: derived
    Yellow,
    /// That color of the document's theme with its modifiers, as a text fill (`w14:textFill`)
    /// of the same color takes it; the run's text color where F-Office's reading of colors gives
    /// none.
    ///
    /// - class: undocumented
    /// - status: measured
    Theme,
}
quirk!(TextOutlineColor: Yellow, Theme);

/// The color that a highlight of each of its 16 names (`w:highlight`, `ST_HighlightColor`) fills
/// a run with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightColors {
    /// The color of each name in the table of ECMA-376 Part 1, 17.18.40, `HIGHLIGHT_COLORS`.
    ///
    /// - class: specification
    /// - status: specified
    Specified,
    /// In a document of a compatibility mode from `WEB_HIGHLIGHT_MODE`, the table's color for
    /// 10 names, and for the other 6, `darkBlue`, `darkCyan`, `darkGreen`, `darkRed`,
    /// `darkGray` and `lightGray`, the color of the same name in the web's list of named
    /// colors, as `SIX_WEB_HIGHLIGHT_COLORS` gives all 16. `darkMagenta` and `green` keep the
    /// table's color, though the web's colors of those names differ. In the modes before it,
    /// and without a mode, the table's colors.
    ///
    /// - class: undocumented
    /// - status: measured
    SixWebColors,
}
quirk!(HighlightColors: Specified, SixWebColors);

/// How a glyph advance at a size on the device grid is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridAdvances {
    /// The advance rounds to the PDF writer's advance steps. At a size off the device grid,
    /// each text object takes a character spacing and corrections in whole thousandths of an
    /// em that do not carry from one glyph to the next (`layout::line::draw::drawn_x`). Word's PDF
    /// writer also writes some runs on the grid with character spacing, and when is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    RoundToPdfSteps,
    /// Each glyph of a line goes one step after the glyph before, where the step is the
    /// distance between the two plus a bias, rounded to a dot, and it moves one dot when its
    /// right edge would end too far from its exact right edge. The steps start again at each
    /// segment of the line. The profile gives the bias, the limit and the segment's length
    /// (`layout.glyph_step_bias_half_emus`, `layout.glyph_edge_limit_half_emus`,
    /// `layout.glyph_segment_length_half_emus`); see `grid::EdgeSteps`. The glyphs are drawn
    /// where the PDF writer draws these places, in text objects (`grid::TextObject`).
    ///
    /// - class: undocumented
    /// - status: measured
    RightEdgeSteps,
}
quirk!(GridAdvances: RoundToPdfSteps, RightEdgeSteps);

/// Where a segment of a line ends under `GridAdvances::RightEdgeSteps`, after which the glyph
/// whose exact right edge first ends past it starts the device steps again (`grid::EdgeSteps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphSegments {
    /// A whole number of segments after the exact place of the line's first glyph, or of the
    /// first glyph after a tab or a list label's gap; another gap with a width, such as an inline object, keeps the
    /// segment.
    ///
    /// - class: undocumented
    /// - status: measured
    FromLineStart,
    /// One segment after the exact place of the glyph that started the current segment, so
    /// that each segment counts from its own first glyph; the glyph that starts a segment
    /// counts its exact place from the dot of the segment before.
    ///
    /// - class: undocumented
    /// - status: measured
    FromRestart,
}
quirk!(GlyphSegments: FromLineStart, FromRestart);

/// How the device steps a glyph under `GridAdvances::RightEdgeSteps`: at which drawn size the
/// step from a glyph to the next counts where the two glyphs' sizes differ
/// (`grid::EdgeSteps::at_size`), whether a run's character spacing and the kerning of a face
/// that stands in for a missing name step as extras of their own beside the glyph's device
/// width (`text::ShaperSettings`), how such an extra rounds to whole dots (`grid::EdgeSteps`),
/// and where a line number's digits lie (`grid::Device::line_number_start`). One quirk holds
/// them, because one step explains each on Word for Windows: the glyph's device width plus each
/// extra that the line gives it, rounded to whole dots on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceAdvance {
    /// The device steps a glyph's exact advance with its extras in it, without a model of how
    /// a device steps them:
    ///
    /// - the step from a glyph to the next counts at the drawn size of the next glyph, the one
    ///   that the step places;
    /// - a run's character spacing is part of each glyph's advance, which the PDF writer writes
    ///   as the glyph's width and the device steps as one length. F-Office's writer takes a
    ///   character spacing (`Tc`) only when
    ///   `params::WRITER_SPACING_SHARE` of the exact steps share it;
    /// - a character spacing that steps alone rounds to the nearest dot with a half dot up, as a
    ///   position rounds, and a justified space's share and the space's spacing round summed,
    ///   once, as a share rounds;
    /// - a kerned run of a face that stands in for a name that no installed font carries steps as
    ///   the face does under its own name (`KernedDeviceWidths::in_run`);
    /// - a line number starts the distance and its digits' exact widths left of the dot of its
    ///   column's left edge, to the nearest dot with a half up, and its digits step as any line's
    ///   glyphs do, with the edge check.
    ///
    /// The target that chooses it does not step glyphs by whole dots, so it changes nothing
    /// there but the line numbers.
    ///
    /// - class: undocumented
    /// - status: derived
    ExactAdvances,
    /// Each step is the glyph's device width plus each extra that the line gives the glyph,
    /// rounded to whole dots on its own:
    ///
    /// - the step from a glyph to the next counts at the drawn size of the glyph before, whose
    ///   advance the distance holds, and the next glyph's own step keeps its own size;
    /// - the PDF writer writes a spaced glyph with its own width and puts the spacing into the
    ///   adjustment after it, as it does with kerning, and the spacing steps on its own, as a
    ///   justified space's extra does;
    /// - a character spacing alone rounds to the nearest dot with a half dot away from zero, so
    ///   that a spacing of -2.5 dots steps as -3 dots, and a justified space's share and the
    ///   space's spacing round each on its own, the share with a half dot up, and add: a share
    ///   of 5.34 dots with a spacing of -0.83 dot steps 4 dots, not 5;
    /// - each glyph of a kerned run of a face that stands in for a missing name steps by its own
    ///   device width and the bias plus the pair's kerning in whole dots on its own
    ///   (`KernedDeviceWidths::OwnWithKerningOnItsOwn`), in every mode;
    /// - a line number ends on the dot of its column's left edge, as a line's start takes it,
    ///   less the distance to its nearest dot with a half up; each digit lies one device width
    ///   in whole dots after the one before, and no edge check moves one.
    ///
    /// - class: undocumented
    /// - status: measured
    ExtrasOnTheirOwn,
}
quirk!(DeviceAdvance: ExactAdvances, ExtrasOnTheirOwn);

impl DeviceAdvance {
    /// The steps of a kerned run whose face steps by `steps` under its own name, when the face
    /// stands in for the run's font (`stands_in`) or not.
    #[must_use]
    pub fn stand_in_steps(self, steps: KernedDeviceWidths, stands_in: bool) -> KernedDeviceWidths {
        match self {
            Self::ExtrasOnTheirOwn if stands_in => KernedDeviceWidths::OwnWithKerningOnItsOwn,
            _ => steps,
        }
    }
}

/// Which run gives a page number, page count, style reference or file name that Word computes
/// its faces, sizes, bold, italic, color and character style, when the field's code has no
/// `\* MERGEFORMAT`, and the box of a check box form field its face and size. A page reference
/// keeps the format of its own run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputedFieldFormat {
    /// The run that shows the value, the run of the stored result, as the file writes it; for
    /// a check box, the run of the field's start. This keeps F-Office's existing reading rather
    /// than asserting a behavior of the targets that choose it. On Word for Windows it holds for
    /// a code with `\* MERGEFORMAT`.
    ///
    /// - class: undocumented
    /// - status: derived
    ResultRun,
    /// The first run of the field's code, as it sets these properties directly, and its
    /// character style; with `\* MERGEFORMAT` the run of the stored result. A simple field has
    /// no code run: its value takes none of them. A check box takes the face and size of the
    /// first run of its code too, whatever its code says.
    ///
    /// - class: undocumented
    /// - status: measured
    CodeRun,
}
quirk!(ComputedFieldFormat: ResultRun, CodeRun);

/// Whether a page number or page count that Word computes keeps the direct underline,
/// strikethrough and highlight of the run that shows it, whatever its code's switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputedFieldDecorations {
    /// It keeps them, as the run sets them. This keeps F-Office's existing reading rather than
    /// asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Drawn,
    /// It draws none of them, neither those of the run of its stored result nor those of the
    /// first run of its code, with or without `\* MERGEFORMAT` and `\* CHARFORMAT`.
    ///
    /// - class: undocumented
    /// - status: measured
    Dropped,
}
quirk!(ComputedFieldDecorations: Drawn, Dropped);

/// Which paragraphs Word's built-in list numbers: decimal labels such as "1." and a tab at each
/// level, for the paragraphs whose list no list definition of the package gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltInList {
    /// The paragraphs of a package without a numbering part, without an indent, each list ID
    /// counting on its own. With a numbering part, a list that it does not define numbers no
    /// paragraph. This keeps F-Office's existing reading rather than asserting a behavior of
    /// the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    WithoutPart,
    /// Every paragraph whose list the numbering part does not define, or whose list instance's
    /// abstract list it lacks, and every listed paragraph of a package without a numbering
    /// part. Each level hangs its label by an indent step left of its text, which lies one
    /// step further right for each level. The list IDs are instances of the one built-in list
    /// that override the start of every level: the first paragraph of a list ID starts the
    /// counters again, and a later one continues the counters that the lists share.
    ///
    /// - class: undocumented
    /// - status: measured
    ForUndefined,
}
quirk!(BuiltInList: WithoutPart, ForUndefined);

/// How the edge check of `GridAdvances::RightEdgeSteps` counts a glyph's exact right edge,
/// which it compares with the limit (`grid::EdgeSteps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphEdgeCheck {
    /// The exact places count from the advances as F-Office keeps them, in whole half-EMUs,
    /// and an edge within `params::GLYPH_EDGE_TIE` of the limit counts as on it. The tie
    /// stands in for the exact arithmetic of the target.
    ///
    /// - class: undocumented
    /// - status: limit
    RoundedWithTie,
    /// The exact places count from each glyph's exact advance, the font's advance at the size
    /// cut down to whole parts of `params::ADVANCE_PARTS_PER_POINT`, with what rounding to
    /// half-EMUs took from it, and the edge compares with the limit exactly, with no tie.
    ///
    /// - class: undocumented
    /// - status: fitted
    Exact,
}
quirk!(GlyphEdgeCheck: RoundedWithTie, Exact);

/// The unit in which line breaking compares the room of a line with the text that it tests:
/// whether the next word fits (`lines::Fit`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineFitUnit {
    /// F-Office's half-EMUs: each glyph's advance as F-Office keeps it, rounded to whole
    /// half-EMUs, and the line's width, compared exactly.
    ///
    /// - class: undocumented
    /// - status: derived
    HalfEmus,
    /// Whole parts of `params::ADVANCE_PARTS_PER_POINT` of a point: each glyph's own advance,
    /// the font's advance at the size, or a balanced space's width, cut down to whole parts,
    /// and the line's width, a length of whole twips, to the nearest whole part, a half up, as
    /// `TwipLengthUnit::Nearest4096ths` enters a length of whole twips down the page. A run's
    /// character spacing of whole twips enters at its nearest whole part too, once for each
    /// cell that takes it, so twice, each at its nearest part, for a full-width character under
    /// `FullWidthSpacing::Twice`; the line's last glyph counts its spacing. A word that ends at
    /// the width so counted fits. A tab's stop enters at its nearest part as the width does,
    /// and the text after it counts from there; text that a tab aligns at a right, center or
    /// decimal stop, or at its limit, ends there in these parts too, and a line that a tab lets
    /// run on to the end of its text may run on to that end in these parts. Another length,
    /// condensed spacing that a glyph's advance cannot take whole, and the parts of an advance
    /// that kerning, a synthetic bold, a scaled face or a character grid add count as F-Office
    /// keeps them.
    ///
    /// - class: undocumented
    /// - status: measured
    Whole4096ths,
}
quirk!(LineFitUnit: HalfEmus, Whole4096ths);

/// Where the device draws the last visible glyph of a filled justified line when stretched
/// spaces, not a glyph, come right before it, such as a word of one character at the line's
/// end, with a space after it (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacedLastGlyph {
    /// At the place that the device's steps give it, as at every other glyph.
    ///
    /// - class: undocumented
    /// - status: derived
    StepsPlace,
    /// Left of its steps' place by whole dots until that place, with the edge check's move,
    /// lies no more than the edge check's limit right of the glyph's exact place, and never
    /// right of it.
    ///
    /// - class: undocumented
    /// - status: unknown
    EdgeLimit,
}
quirk!(SpacedLastGlyph: StepsPlace, EdgeLimit);

/// How a filled justified line shares the free space that its stretched spaces take among them,
/// where the spaces stretch (`layout::line`), from `WIDTH_SHARE_MODE`; in an earlier mode, each
/// stretched space takes the same share whatever the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StretchedSpaceShare {
    /// Each stretched space takes the same share.
    ///
    /// - class: undocumented
    /// - status: derived
    Equal,
    /// Each stretched space first takes a share in proportion to its own width, up to the part
    /// `STRETCH_BY_WIDTH` of that width, and the spaces take what is left of the free space in
    /// equal parts, both where the spaces stretch and where they shrink. Spaces of one width
    /// take equal shares, as with `Equal`.
    ///
    /// - class: undocumented
    /// - status: measured
    WidthFirst,
}
quirk!(StretchedSpaceShare: Equal, WidthFirst);

/// Whether a justified line stretches and shrinks a no-break space as it does a plain space,
/// below `NO_BREAK_SHARE_MODE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoBreakSpaceShare {
    /// A no-break space keeps its width in a justified line. This is F-Office's layout before
    /// the rule.
    ///
    /// - class: undocumented
    /// - status: derived
    None,
    /// A no-break space takes the share of a plain space where the styles part has no
    /// `w:rPrDefault`, or the East Asian font of its run defaults is one made for East Asian text,
    /// as for the East Asian spacing of letters and digits; elsewhere it keeps its width. A line
    /// still never breaks at it.
    ///
    /// - class: undocumented
    /// - status: measured
    EastAsianDefaults,
}
quirk!(NoBreakSpaceShare: None, EastAsianDefaults);

/// Which neutral characters between the letters of an Arabic text of a run stay in that text,
/// where the face that draws the letters also draws them: a neutral that stays takes its glyph
/// from the font's layout tables with the letters, so that their kerning pairs apply across it,
/// and one that leaves takes the glyph of the font's character map, with no pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArabicStretchNeutrals {
    /// Every neutral stays: the space, the no-break space, the full stop, the colon, the
    /// exclamation mark, the slash and the Arabic comma, semicolon and question mark. This is
    /// F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    SameFace,
    /// A no-break space never stays. A space, a full stop, a colon, an exclamation mark or a
    /// slash of a run without complex script formatting (`w:rtl`, `w:cs`) leaves where the run's
    /// East Asian font slot resolves to a family other than Word's default `Times New Roman`, or
    /// where the styles part has no `w:rPrDefault` and the compatibility mode is below
    /// `ARABIC_NEUTRAL_MODE`; elsewhere it stays, and when neutrals leave, complex-script
    /// characters and adjacent spaces split across `FontSide::ComplexScript` / `FontSide::Other`.
    /// The Arabic punctuation marks always stay.
    ///
    /// - class: undocumented
    /// - status: measured
    UnnamedEastAsianSlot,
}
quirk!(ArabicStretchNeutrals: SameFace, UnnamedEastAsianSlot);

/// Whether the PDF writer starts a text object where the font side of the glyphs changes
/// inside one face: between a character that the run's East Asian font draws and one that its
/// other fonts draw, when both name the same face (`grid::TextObjects`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontSideChange {
    /// The writer keeps one text object across the change. This keeps F-Office's existing
    /// objects rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Joins,
    /// The writer starts a text object at a glyph whose font side, East Asian or other,
    /// differs from the side of the last glyph before it that has one. A space keeps the side
    /// before it, and an open character leaves no side.
    ///
    /// - class: undocumented
    /// - status: derived
    StartsObject,
}
quirk!(FontSideChange: Joins, StartsObject);

/// Whether the PDF writer starts a text object at a format character that the shaper leaves
/// out (U+200B to U+200F, U+202A to U+202E, U+FEFF), which draws nothing and takes no room
/// (`grid::TextObjects`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatCharacterObjects {
    /// The writer keeps one text object across the character. This keeps F-Office's existing
    /// objects rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Joins,
    /// The writer starts a text object at the first glyph after each such character in
    /// reading order, so that the glyphs on its two sides lie in different objects. In
    /// right-to-left text that glyph lies left of the character, and the object starts, from
    /// the left, at the glyph right of it.
    ///
    /// - class: undocumented
    /// - status: derived
    StartsObject,
}
quirk!(FormatCharacterObjects: Joins, StartsObject);

/// Whether the PDF writer starts a text object inside a run of an equation where the kind of its
/// characters changes (`grid::EquationKind`, `grid::TextObjects`): the mathematical alphanumeric
/// symbols, Latin letters, Greek letters and the letters of other scripts, with digits,
/// ordinary signs, such as the percent and infinity signs, and the letters of the letterlike
/// symbols, such as the script l, that keep the kind of the object before them, and each
/// character that is not ordinary, such as an operator, and the partial differential an object
/// of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquationObjects {
    /// The writer keeps a run of an equation in one text object, as a run of other text. This
    /// keeps F-Office's existing objects rather than asserting a behavior of the targets that
    /// choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Joins,
    /// The writer starts a text object at a glyph of a math run (`m:r` outside normal text)
    /// that is a letter of another kind than the letters of the object before it, where a digit,
    /// a sign or a letter of the letterlike symbols leaves the object's kind as it was, between a
    /// character of the mathematical alphanumeric symbols and any other character, and at each
    /// character that is not ordinary and the glyph after it.
    ///
    /// - class: undocumented
    /// - status: derived
    ByKind,
}
quirk!(EquationObjects: Joins, ByKind);

/// How the bar of a radical or of a bar structure takes whole dots of its thickness, a rule
/// thickness of the math font (`grid::LineRounding`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathBarDots {
    /// To the nearest dot, a half up, as a line of the text layout. This keeps F-Office's
    /// earlier rounding rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Nearest,
    /// To the nearest 1/64 of a dot and then to the nearest dot, each a half up, as a font
    /// scaler keeps a scaled value in fixed point with `params::MATH_BAR_FRACTION_BITS` bits of
    /// fraction: a thickness 0.4922 dots or more past a whole dot takes the dot above.
    ///
    /// - class: undocumented
    /// - status: measured
    SixtyFourths,
}
quirk!(MathBarDots: Nearest, SixtyFourths);

/// Where the device puts the first glyph of an equation's math text after one or more spaces of
/// the equation, such as the spaces around an operator (`grid::EdgeSteps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquationSpaceStarts {
    /// The glyph steps from the glyph before, as a glyph after spaces in other text does. This
    /// keeps F-Office's existing places rather than asserting a behavior of the targets that
    /// choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Stepped,
    /// The steps start again at the glyph, as at the first glyph of a line: it goes to the dot
    /// nearest to its exact place, and the glyphs after it count their exact places from it.
    ///
    /// - class: undocumented
    /// - status: derived
    Restarted,
}
quirk!(EquationSpaceStarts: Stepped, Restarted);

/// How the device steps a glyph of an equation's math text that the steps place from another
/// glyph of the equation's run, such as the second letter of an italic `ab` or the second digit
/// of `12`; a run starts at a glyph of the equation after other text, after a space of the
/// equation or at the line's first glyph (`grid::EdgeSteps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquationRunSteps {
    /// The glyph steps from the glyph before as a glyph of other text does: its distance with
    /// the bias rounded to the nearest dot, and the edge check's move. This keeps F-Office's
    /// existing places rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Checked,
    /// The glyph steps from the glyph before by their exact distance at the drawn size rounded
    /// to the nearest dot without the bias (or, after a base-height `m:d` delimiter character, by
    /// that delimiter glyph's hinted device width) and without the segment rule's start of the
    /// steps, then takes the run's own 1.5-dot edge check against its exact place moved by the
    /// whole dots, a half up, by which the run's first glyph lies from its exact place. Trailing
    /// `MATH` italic correction steps separately under the same check, and entering an opening
    /// delimiter or leaving a closing delimiter clamps forward from the previous glyph's own
    /// endpoint to the nearest exact dot in the run's frame.
    ///
    /// - class: undocumented
    /// - status: derived
    RunChecked,
}
quirk!(EquationRunSteps: Checked, RunChecked);

/// Where a centered or a right-aligned line of a paragraph that holds display equations alone
/// (`m:oMathPara`) starts (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayStarts {
    /// As a centered or a right-aligned line of text, by the quirk `AlignedEnds`. This keeps
    /// F-Office's existing places rather than asserting a behavior of the targets that choose
    /// it.
    ///
    /// - class: undocumented
    /// - status: derived
    AsText,
    /// At its exact place: its start at its indent plus the free space of its exact width, or
    /// half of it, without whole dots. Its first glyph goes to the dot nearest to that place, as
    /// the first glyph of a line does, and the exact places of its glyphs count from it.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
}
quirk!(DisplayStarts: AsText, Exact);

/// Whether the last glyph of an equation that ends its paragraph takes its italic correction from
/// the `MATH` table of its font into its advance, as the last glyph of an equation does before
/// the text after it (`layout::measure`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquationEndItalic {
    /// Only when a glyph follows it: the last glyph of an equation that ends its paragraph keeps
    /// its advance. This keeps F-Office's existing places rather than asserting a behavior of
    /// the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Followed,
    /// Always: the last glyph of an equation that ends its paragraph, such as the last glyph of
    /// a display, adds its italic correction to its advance, so that the width of the
    /// paragraph's last line holds it.
    ///
    /// - class: undocumented
    /// - status: derived
    Always,
}
quirk!(EquationEndItalic: Followed, Always);

/// Where the device puts the first glyph of an equation's math text after a glyph of other text
/// on its line, and how its steps go on after the equation (`grid::EdgeSteps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquationTextStarts {
    /// It steps from the glyph before, as a glyph of other text, and the text after the equation
    /// steps from the equation's last glyph. This keeps F-Office's existing places rather than
    /// asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Stepped,
    /// The equation is one piece of whole dots on the steps of its line. Its first glyph goes
    /// to the dot nearest to its exact place as the edge check counts it, from the dot of the
    /// glyph that started the steps last (the line's first glyph or a later one where they
    /// started again). The glyph after the equation steps from that dot by the equation's exact
    /// width to the nearest dot, and the place that the edge check and the segment rule count
    /// from moves by the exact width and by that whole-dot width, so that the equation's width
    /// neither scales nor counts toward the segment: the text after it and a later equation on
    /// the line count their exact places so. The glyphs inside the equation take their places as
    /// before.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeDots,
}
quirk!(EquationTextStarts: Stepped, WholeDots);

/// The order in which the PDF writer counts the glyphs and leading spaces of right-to-left
/// text when starting text objects (`grid::TextObjects`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftObjectCount {
    /// From the line's left end, as the glyphs of left-to-right text. This keeps F-Office's
    /// existing objects rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    FromTheLeft,
    /// In reading order, from the right end of each stretch of right-to-left text and from
    /// each glyph that starts a run, a text piece, or another face. The object that the
    /// writer starts after the most glyphs holds the glyphs that come next in reading order,
    /// left of the full one on the line; reading-order leading spaces form their own
    /// space-only object on the right of the following letters, while reading-order trailing
    /// spaces stay inside the object of the glyphs before them.
    ///
    /// - class: undocumented
    /// - status: derived
    ReadingOrder,
}
quirk!(RightToLeftObjectCount: FromTheLeft, ReadingOrder);

/// Whether the PDF writer starts a text object at the edges of a hyperlink (`w:hyperlink`): at
/// the first drawn glyph of its content and at the first drawn glyph after its end, also where
/// the runs on both sides have the same properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HyperlinkObjects {
    /// The writer keeps one text object across a hyperlink's edges where the runs on both
    /// sides would share one. This keeps F-Office's existing objects rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Joins,
    /// The writer takes a hyperlink as a field whose result is its content: it starts a text
    /// object at the first drawn glyph of the content and at the first drawn glyph after the
    /// hyperlink's end, as at a field result and after a field's end.
    ///
    /// - class: undocumented
    /// - status: derived
    StartsObject,
}
quirk!(HyperlinkObjects: Joins, StartsObject);

/// What a field, a hyperlink (`w:hyperlink`), deleted text and a content control take in the
/// text buffers beside the content that a page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldBuffer {
    /// A field takes only its result, a hyperlink only its text, and deleted text and content
    /// controls nothing. This keeps F-Office's count before the rule rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    ResultOnly,
    /// A field takes its three marks, its code and its result, and a `HYPERLINK` field one
    /// character more. A hyperlink takes what the `HYPERLINK` field that Word makes of it takes:
    /// the marks, the one character more, and a code of `HYPERLINK`, the address or the anchor,
    /// the tooltip and the target frame, and a switch when it does not record history. Deleted
    /// text that the target accepts takes its characters and a deleted paragraph mark one, and
    /// a content control takes a start and an end mark.
    ///
    /// - class: undocumented
    /// - status: derived
    MarksAndCode,
}
quirk!(FieldBuffer: ResultOnly, MarksAndCode);

/// What a comment's reference (`w:commentReference`) takes in the text buffers. The marks of a
/// comment's range take nothing on every target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentBuffer {
    /// The reference takes nothing. This keeps F-Office's count before the rule rather than
    /// asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Nothing,
    /// The reference takes a mark of one character, as a footnote's reference does.
    ///
    /// - class: undocumented
    /// - status: measured
    ReferenceMark,
}
quirk!(CommentBuffer: Nothing, ReferenceMark);

/// Whether a named bookmark's start (`w:bookmarkStart`) ends the text of runs with the same
/// properties that layout measures as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookmarkText {
    /// The text before a bookmark's start ends there: the text after it is measured alone, its
    /// first glyph counts as the first glyph of a run, and the places of its characters in their
    /// run count from it. This keeps F-Office's layout before the rule rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Splits,
    /// A bookmark's start leaves the runs on both sides one measured text, as if the bookmark were
    /// not there.
    ///
    /// - class: undocumented
    /// - status: derived
    Joins,
}
quirk!(BookmarkText: Splits, Joins);

/// How the writer reads a revision ID of zero (`w:rsidR`, `w:rsidRPr`, or `w:rsidDel` of
/// `00000000`) when it decides whether a run continues the text object of the run before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZeroRevision {
    /// An ID of zero is an ID like any other: a run with it beside a run without that ID starts
    /// a text object. This keeps F-Office's reading before the rule rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    AnId,
    /// An ID of zero is no ID: a run with it beside a run without that ID continues the text
    /// object, as two runs without it do.
    ///
    /// - class: undocumented
    /// - status: measured
    NoId,
}
quirk!(ZeroRevision: AnId, NoId);

impl ZeroRevision {
    /// The revision IDs of a run, the session that added it, the one that last formatted it, the
    /// one that deleted it, and the accepted insertion that held it, as the writer compares them
    /// with those of the run before.
    #[must_use]
    pub fn read(
        self,
        [added, formatted, deleted, insertion]: [Option<u32>; 4],
    ) -> [Option<u32>; 4] {
        match self {
            Self::AnId => [added, formatted, deleted, insertion],
            Self::NoId => {
                let id = |revision: Option<u32>| revision.filter(|&value| value != 0);
                [id(added), id(formatted), id(deleted), insertion]
            }
        }
    }
}

/// Whether the PDF writer starts a text object at the first drawn glyph after tracked deleted
/// or moved-away text (`w:del`, `w:moveFrom`) that the target accepts, also where the runs on
/// both sides have the same properties and revision IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovedTextObjects {
    /// The runs on both sides of the removed text are one text object where they would be one
    /// without it. This keeps F-Office's objects before the rule rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Joins,
    /// The first drawn glyph after removed text starts a text object, as after a field's end.
    ///
    /// - class: undocumented
    /// - status: measured
    StartsObject,
}
quirk!(RemovedTextObjects: Joins, StartsObject);

/// Whether the PDF writer starts a text object at the edges of a content control in a
/// paragraph (`w:sdt`): at the first drawn glyph of its content and at the first drawn glyph
/// after its end, also where the runs on both sides have the same properties and revision IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlObjects {
    /// The runs on both sides of a content control's edge are one text object where they would
    /// be one without it. This keeps F-Office's objects before the rule rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Joins,
    /// The writer starts a text object at the first drawn glyph of a content control's content
    /// and at the first drawn glyph after its end; the runs inside one control join.
    ///
    /// - class: undocumented
    /// - status: measured
    StartsObject,
}
quirk!(ControlObjects: Joins, StartsObject);

/// Which tracked insertions (`w:ins`, `w:moveTo`) that the target accepts are one revision, so
/// that their runs can join into one text object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertionRevision {
    /// The insertions of one author are one revision, whatever their dates. This keeps
    /// F-Office's numbering before the rule rather than asserting a behavior of the targets that
    /// choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Author,
    /// The insertions of one author whose dates (`w:date`) lie in the same minute, or that have
    /// no date, are one revision; another minute is another revision.
    ///
    /// - class: undocumented
    /// - status: measured
    AuthorAndMinute,
}
quirk!(InsertionRevision: Author, AuthorAndMinute);

impl InsertionRevision {
    /// What makes the insertion of `author` at `date` one revision with another: its author,
    /// and its date to the minute where the variant says so.
    #[must_use]
    pub fn key<'a>(self, author: &'a str, date: Option<&'a str>) -> (&'a str, Option<&'a str>) {
        match self {
            Self::Author => (author, None),
            Self::AuthorAndMinute => (author, date.map(to_minute)),
        }
    }
}

/// `date`, an ISO 8601 date and time such as `2026-01-05T10:00:30Z`, cut before the colon of
/// its seconds, or whole when it has no seconds.
fn to_minute(date: &str) -> &str {
    let seconds = date.split_once('T').and_then(|(day, time)| {
        let (at, _) = time.match_indices(':').nth(1)?;
        Some(day.len() + 'T'.len_utf8() + at)
    });
    seconds.and_then(|end| date.get(..end)).unwrap_or(date)
}

/// How a non-breaking hyphen (`w:noBreakHyphen`) is drawn: its glyph, its width and the text
/// objects of the PDF writer around it. It never breaks the line under any variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NonBreakingHyphen {
    /// With the face's glyph for U+2011, or else its hyphen-minus, inside the text object of
    /// the glyphs around it. This keeps F-Office's existing drawing rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    OwnGlyph,
    /// As a hyphen-minus at the same place: the face's glyph for the hyphen-minus with its
    /// width, as a text object of its own, with another one starting at the glyph after it. It
    /// keeps the kerning pairs of the glyph that `OwnGlyph` draws.
    ///
    /// - class: undocumented
    /// - status: measured
    AsHyphenMinus,
}
quirk!(NonBreakingHyphen: OwnGlyph, AsHyphenMinus);

/// Which languages a document's automatic hyphenation (`w:autoHyphenation`) hyphenates: the
/// language of a word's run decides whether the word may break at its hyphenation points at
/// the end of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomaticHyphenation {
    /// None: every word stays whole at the end of a line. This keeps F-Office's existing layout
    /// rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Off,
    /// English, French and Spanish, of every region; the words of every other language, and of
    /// a run without a language, stay whole.
    ///
    /// - class: undocumented
    /// - status: measured
    EnglishFrenchSpanish,
}
quirk!(AutomaticHyphenation: Off, EnglishFrenchSpanish);

/// How the target draws the kinds of underline (`w:u`) other than a single one, and a double
/// line through the text (`w:dstrike`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnderlineForms {
    /// Every kind of underline but none as a single underline, and a double line through the
    /// text as a single one. This keeps F-Office's existing drawing rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    AllSingle,
    /// Each kind in its own form, from the single underline of the run (its top `p` dots below
    /// the baseline and `s` dots thick): a `words` underline as the single line under each word
    /// and none under the spaces; the dotted and dashed kinds as rows of dots and dashes of
    /// fixed lengths from the run's start (`params::UNDERLINE_DOT` and its neighbors), at the
    /// single line's place or, for a heavy kind, in the thick band; a `double` underline as two
    /// lines `ceil(s / 2)` dots thick, the upper one's top `ceil(p / 2)` dots below the
    /// baseline and the lower one's bottom at the single line's bottom or, where that leaves
    /// less than `params::UNDERLINE_DOUBLE_GAP` between them, that gap below the upper line;
    /// a `thick` underline as the band from the double's upper top to its lower top; and a
    /// double line through the text as two lines as thick as the single one, one its thickness
    /// above it and one its thickness below. A wave runs along its line in steps of fixed length
    /// from the page's left edge (`params::UNDERLINE_WAVE_STEP`), as thick as its kind gives,
    /// in the upper half of the double underline's box, and the two of `wavyDouble` share that
    /// half; in an East Asian face, the box starts at the single line's place.
    ///
    /// - class: undocumented
    /// - status: measured
    ByKind,
}
quirk!(UnderlineForms: AllSingle, ByKind);

impl UnderlineForms {
    /// The underline that the target draws for a run whose underline is `kind`: none for none,
    /// and for each other kind a single underline, or the kind itself under `ByKind`.
    pub(crate) const fn under(self, kind: Underline) -> Underline {
        match kind {
            Underline::None => Underline::None,
            _ => match self {
                Self::AllSingle => Underline::Single,
                // quirk: UnderlineForms::ByKind (src/quirks.rs)
                Self::ByKind => kind,
            },
        }
    }

    /// The line through the text that the target draws for a run whose line is `kind`: none
    /// for none, and for a double line a single one, or the double line itself under `ByKind`.
    pub(crate) const fn through(self, kind: Strike) -> Strike {
        match kind {
            Strike::None => Strike::None,
            _ => match self {
                Self::AllSingle => Strike::Single,
                Self::ByKind => kind,
            },
        }
    }
}

/// Which gaps a distributed line (`w:jc="distribute"`) widens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistributedGaps {
    /// The gap before every piece of the line, also a mark without width and the parts of an
    /// equation. A line of several pieces without any such gap stays at the left edge. This keeps
    /// F-Office's existing layout rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    EveryPiece,
    /// The gaps between characters, where a footnote or endnote mark and an equation each stay
    /// together: one gap before it and one after it. A line on which no gap widens, such as one
    /// that ends in a tab, is centered, unless it holds a `w:fitText` region below the mode
    /// [`crate::params::WIDTH_SHARE_MODE`].
    ///
    /// From that mode, and without `w:balanceSingleByteDoubleByteWidth`, the text of a run with
    /// pair kerning (`w:kern`) stays together too: a gap widens after a space, at an East Asian
    /// automatic space (`w:autoSpaceDE`, `w:autoSpaceDN`), beside a picture, a note mark or an
    /// equation, and between two East Asian characters, full-width punctuation and kana too, but
    /// not inside a Latin word or a number, nor beside its brackets and its other punctuation.
    /// Characters of a run that names no East Asian font, or `Times New Roman` as that font, stay
    /// together too. A gap between a kerned and an unkerned run widens where the kerned side
    /// allows it.
    ///
    /// - class: undocumented
    /// - status: measured
    KernedTextJoined,
}
quirk!(DistributedGaps: EveryPiece, KernedTextJoined);

/// Whether the target draws the emphasis marks of a run's text (`w:em`) and makes room for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmphasisMarks {
    /// It draws none, and the lines keep their height. This keeps F-Office's existing layout
    /// rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Undrawn,
    /// Each character but a space takes a mark over or under its middle, in the text's color and
    /// upright, whose character, font and place depend on the kind and on the run's East Asian
    /// language (`text::emphasis`).
    ///
    /// A line that holds such text, also only a space of it, a line break or the paragraph's
    /// mark, is a share of its single line higher, objects included
    /// (`params::EMPHASIS_ROOM`): below its text for `underDot` and for the marks of
    /// Simplified Chinese, above it for the others, and on both sides where it holds both.
    /// Spacing below single spacing scales that room. Spacing, an at-least minimum or a line grid
    /// that already makes the line higher than its single line by at least that room adds
    /// nothing; the text then only moves as far as the mark needs. An exact line keeps its height
    /// and its baseline.
    ///
    /// - class: undocumented
    /// - status: measured
    ByLanguage,
}
quirk!(EmphasisMarks: Undrawn, ByLanguage);

/// Where the target draws the line of a picture (`a:ln` of `pic:spPr`) that is single, solid
/// and of one color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureLinePlace {
    /// No line. This keeps F-Office's drawing before the rule, without a warning, rather than
    /// asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Undrawn,
    /// Wholly outside the picture's box, whatever the line's alignment (`algn`) and the
    /// drawing's effect extent: the ring between the box and the box grown by the line's width,
    /// its outer corners round by half the width, as a stroke with round joins along the box
    /// grown by half the width draws it.
    ///
    /// - class: undocumented
    /// - status: measured
    Outside,
}
quirk!(PictureLinePlace: Undrawn, Outside);

/// How far below its reference point the target puts the baseline of a line of metafile text
/// that a font of an em height (`lfHeight` below 0) draws aligned at its top (`TA_TOP`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetafileTopAscent {
    /// The ascent of the face that draws the line, in font units at the em on the page. This
    /// keeps F-Office's drawing before the rule, rather than asserting a behavior of the
    /// targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    FontUnits,
    /// The face's pixel ascent at the font's size in whole logical units (`|lfHeight|` pixels
    /// per em), times the size of a logical unit on the page: the face's `VDMX` height above
    /// the baseline where its table lists that size, or else `usWinAscent` at that size,
    /// rounded to the nearest pixel. The pixels are those of the picture's logical units, not
    /// of its reference device.
    ///
    /// - class: undocumented
    /// - status: measured
    LogicalPixels,
}
quirk!(MetafileTopAscent: FontUnits, LogicalPixels);

/// Which span of reference-device pixels of an EMF header's `rclFrame` fills the picture's box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmfFrameSpan {
    /// The header frame's span alone (`right - left`, `bottom - top` in device pixels). This
    /// keeps F-Office's drawing before the rule, rather than asserting a behavior of the
    /// targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Frame,
    /// The header frame's span plus one device pixel on both axes for a DrawingML EMF picture
    /// holding plain GDI records without text, palette creation or realization, or an `EMF+`
    /// dual comment. Every other EMF picture (VML pictures, among them OLE objects, and
    /// DrawingML pictures with text, a palette or an `EMF+` dual) has on each axis a box of the
    /// frame's span f and one device pixel, in which the span fills its nearest whole number of
    /// pixels, a half rounded down, and one: the span alone when f is a whole number of pixels.
    /// The GDI records of an `EMF+` dual whose `EMF+` records draw, outside the sections of its
    /// `EMF+` `GetDC` records, stand in for the `EMF+` records, which the target draws in their
    /// place; when F-Office plays them, they keep the span alone.
    ///
    /// - class: undocumented
    /// - status: measured
    InclusivePlainDrawingMl,
}
quirk!(EmfFrameSpan: Frame, InclusivePlainDrawingMl);

/// Where the target draws the single underline of a run whose glyphs come from a face made
/// for East Asian text, as the face's `OS/2` code pages say, and how thick. The other kinds of
/// underline take their forms from this single one ([`UnderlineForms`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EastAsianUnderline {
    /// At the face's `post` underline position and with its thickness, as for every other
    /// face. This keeps F-Office's drawing before the rule, rather than asserting a behavior
    /// of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    PostTable,
    /// From the face's depth below the baseline in whole pixels of the device, whatever its
    /// `post` table says. The size in pixels per em is the size on the device rounded to the
    /// nearest pixel, and the depth there is the face's `VDMX` depth where its table lists
    /// that size, or else `usWinDescent` at that size rounded to the nearest pixel. The
    /// line's top lies `params::EAST_ASIAN_UNDERLINE_DESCENT_SHARE` of that depth below the
    /// baseline, rounded to the nearest pixel, and `params::EAST_ASIAN_UNDERLINE_DROP` pixels
    /// further down. The line is one `params::EAST_ASIAN_UNDERLINE_SIZE_PARTS`th of the size
    /// thick, rounded to the nearest twip and then to the nearest dot.
    ///
    /// - class: undocumented
    /// - status: measured
    PixelDescent,
}
quirk!(EastAsianUnderline: PostTable, PixelDescent);

impl AutomaticHyphenation {
    /// The hyphenation language of a run's language tag (`w:lang w:val`), using configured
    /// `proofing` languages when present instead of the target's default language set, or
    /// `None` where the target keeps the words of that language whole.
    #[must_use]
    pub(crate) fn language_with_proofing(
        self,
        proofing: Option<&[f_office_hyphenate::Language]>,
        tag: &str,
    ) -> Option<f_office_hyphenate::Language> {
        f_office_hyphenate::Language::of_tag(tag)
            .filter(|language| self.languages(proofing).contains(language))
    }

    /// The languages whose words the target hyphenates: none under `Off`, and under
    /// `EnglishFrenchSpanish` the configured `proofing` languages when present, and else
    /// English, French and Spanish.
    #[must_use]
    pub(crate) fn languages(
        self,
        proofing: Option<&[f_office_hyphenate::Language]>,
    ) -> &[f_office_hyphenate::Language] {
        use f_office_hyphenate::Language;
        const DEFAULT: &[Language] = &[Language::English, Language::French, Language::Spanish];
        match self {
            Self::Off => &[],
            Self::EnglishFrenchSpanish => proofing.unwrap_or(DEFAULT),
        }
    }
}

/// Which face the complex script characters of a run with complex script italic (`w:iCs`)
/// take when the italic face of the run's family holds letters of a complex script, Hebrew or
/// Arabic, but not those of the script of the run's bidi language (`w:lang w:bidi` of the run
/// or of the document defaults; Arabic when neither names one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComplexItalicFace {
    /// The italic face, as every other italic run. This keeps F-Office's existing choice
    /// rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Italic,
    /// The upright face of the same family and weight, when it holds the letters of that
    /// script; else the italic face.
    ///
    /// - class: undocumented
    /// - status: measured
    UprightForLanguage,
}
quirk!(ComplexItalicFace: Italic, UprightForLanguage);

/// Which font side the PDF writer gives, in a run with the East Asian hint, a character of
/// Latin-1 but the section sign and the middle dot, a Latin letter of Latin Extended-A and -B,
/// the IPA Extensions or Latin Extended Additional, or a character of Greek Extended
/// (`FontSideChange`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintedFontSide {
    /// Such a character is open: it keeps the side before it. This keeps F-Office's existing
    /// sides rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Open,
    /// Such a character takes the side of the table of the East Asian hint in ECMA-376 Part 1,
    /// 17.3.2.26, by the run's East Asian language and the character set of its East Asian
    /// font, and stays open where the face of that side has no glyph for it: the target then
    /// draws it in another face.
    ///
    /// - class: specification
    /// - status: derived
    ByLanguage,
}
quirk!(HintedFontSide: Open, ByLanguage);

/// Which characters a run with the East Asian hint (`w:rFonts w:hint="eastAsia"`) draws with its
/// East Asian face, besides the characters of East Asian scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintedSlot {
    /// The middle dot, and the dashes, quotes, bullets, ellipsis, primes and reference marks of
    /// General Punctuation. This keeps F-Office's existing choice rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Punctuation,
    /// Those, the Latin-1 signs `§`, `°`, `±`, `×`, `÷`, the spacing modifier letters, Greek and
    /// Cyrillic, and every character from the superscripts to the dingbats (U+2070 to U+27BF),
    /// unless the run's East Asian face is Times New Roman: then the hint moves no character.
    ///
    /// - class: undocumented
    /// - status: measured
    Symbols,
}
quirk!(HintedSlot: Punctuation, Symbols);

/// Which East Asian language picks the script whose font the theme gives a run's East Asian
/// theme font (`w:eastAsiaTheme`) when the theme leaves that font's typeface empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeEastAsian {
    /// The run's own East Asian language (`w:lang w:eastAsia`), with its defaults; a run with
    /// none, or with a language of no East Asian script, names no family. This keeps
    /// F-Office's existing choice rather than asserting a behavior of the targets that choose
    /// it.
    ///
    /// - class: undocumented
    /// - status: derived
    RunLanguage,
    /// The settings' East Asian language (`w:themeFontLang w:eastAsia`), whatever the run's;
    /// with none in the settings, the font is MS Mincho.
    ///
    /// - class: undocumented
    /// - status: measured
    SettingsLanguage,
}
quirk!(ThemeEastAsian: RunLanguage, SettingsLanguage);

/// Which count the PDF writer rounds to a whole-thousandth adjustment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriterAdjustments {
    /// The exact carried ideal: a step shorter than its width takes the ideal rounded to the
    /// nearest whole thousandth, and a longer step the ideal plus
    /// `params::WRITER_LONGER_EXTRA`, so that an ideal that ends in exactly a half thousandth
    /// goes to the whole number farther from zero, as Word for the web writes it. The writer's
    /// count in single precision since its last written adjustment (`params::WRITER_COUNT_BITS`)
    /// decides a step whose ideal is exactly `params::WRITER_DEAD_ZONE` thousandths either way,
    /// a dead-zone tie, which the writer writes or carries.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    ExactIdeal,
    /// The accumulated width sum less the place sum, subtracted and multiplied by 1000 in
    /// binary single precision. The same count decides a dead-zone tie, as under `ExactIdeal`.
    ///
    /// - class: undocumented
    /// - status: measured
    SingleCount,
    /// The two-sum count decides every step and gives its number: the sum of
    /// the widths with their spacing and the sum of the device steps, each step taken to
    /// inches, points and ems of the drawn size, every operation in single precision. A step
    /// writes when the two sums differ by the dead zone or more, the number of their difference
    /// in thousandths plus a half, toward zero, and both sums start again at zero after a write
    /// and at each text object. The halves and the ties of the other variants decide nothing
    /// then.
    ///
    /// - class: undocumented
    /// - status: measured
    TwoSums,
}
quirk!(WriterAdjustments: ExactIdeal, SingleCount, TwoSums);

/// Which image a picture draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureImage {
    /// A picture draws the image file of the document. Word resamples some images to 220
    /// pixels per inch, and when and how is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    DrawsStoredImage,
}
quirk!(PictureImage: DrawsStoredImage);

/// How the inks of a JPEG picture of four components (CMYK or YCCK) turn into the colors that
/// it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FourComponentInks {
    /// Through the CMYK profile that the file embeds, with the perceptual intent, and by the
    /// plain conversion for a file without one. Nearer to the target's pictures than the plain
    /// conversion alone, but not the target's own conversion.
    ///
    /// - class: undocumented
    /// - status: derived
    ThroughEmbeddedProfile,
    /// Through the ink table, the target's measured colors of six amounts of each ink,
    /// interpolated multilinear between them, for every such file, with or without a profile,
    /// whatever intent the profile's header names.
    ///
    /// - class: undocumented
    /// - status: derived
    ThroughInkTable,
}
quirk!(FourComponentInks: ThroughEmbeddedProfile, ThroughInkTable);

/// How the most that a superscript rises rounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuperscriptRise {
    /// The rise from the font's superscript offset rounds to the nearest unit. Word's Cambria
    /// superscripts rise one device dot more than the offset gives at larger sizes, and
    /// whether that is rounding or another value is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    RoundsToNearest,
}
quirk!(SuperscriptRise: RoundsToNearest);

/// How far a superscript rises and a subscript drops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptPlacement {
    /// A superscript rises by the size that it loses, no higher than its font raises
    /// superscripts ([`SuperscriptRise`]), and a subscript drops by a quarter of that size: the
    /// variant follows from the fitted parameters `params::SCRIPT_SIZE` and
    /// `params::SUBSCRIPT_DROP_PARTS`.
    ///
    /// - class: undocumented
    /// - status: derived
    LostSize,
    /// A superscript's top meets the top of its line at the full size, and a subscript's
    /// bottom meets the line's bottom: each edge rounds to the nearest dot of the layout device
    /// and then to the nearest half-point, and each move goes no farther than the font's
    /// superscript or subscript offset at the full size, to the nearest half-point. A
    /// superscript or subscript whose font's own script values are not used
    /// ([`ScriptSize::FaceValues`]) has no such cap, and a superscript's font's top then counts
    /// no higher than its em; that variant says how its font's values move a subscript.
    ///
    /// - class: undocumented
    /// - status: measured
    AlignsLineEdges,
}
quirk!(ScriptPlacement: LostSize, AlignsLineEdges);

/// How large superscript and subscript text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptSize {
    /// Two thirds of the run's size, rounded down to whole half-points, in every font: the
    /// variant follows from the fitted parameter `params::SCRIPT_SIZE`.
    ///
    /// - class: undocumented
    /// - status: derived
    TwoThirds,
    /// The run's size times the font's own `OS/2` y size of that kind of script
    /// (`ySuperscriptYSize` or `ySubscriptYSize`) over its units per em, to the nearest
    /// half-point. A font whose superscript y size lies above `params::SCRIPT_KEPT_SIZE_MAX`,
    /// or whose superscript y offset is 0 or above `params::SCRIPT_KEPT_OFFSET_MAX`, takes
    /// `params::SCRIPT_FALLBACK_SIZE` of the run's size instead, to the nearest half-point, for
    /// both kinds of script; those limits are the edges of the values seen, not exact bounds. So
    /// does a script whose own size comes to at most `params::SCRIPT_FALLBACK_LINE_SHARE` of the
    /// run's size or whose superscript y offset, to the nearest half-point, lies below
    /// `params::SCRIPT_FALLBACK_OFFSET_MIN` of the run's size (cut toward zero to whole
    /// half-points), line by line. Under [`ScriptPlacement::AlignsLineEdges`], a superscript that
    /// takes that size meets the top of its line with no cap by the font's offset, the font's top
    /// no higher than its em; in a font made for East Asian text it rises by the size it loses.
    /// A subscript that takes that size meets the bottom of its line with no cap by its font's
    /// offset, but drops no more than `params::SCRIPT_FALLBACK_DROP_MAX` of the run's size, to
    /// the nearest half-point; a subscript that takes its font's own size does not move when
    /// its font's subscript y offset is 0; and the bottom of a font made for East Asian text
    /// lies below its descent by the room that its line gets there.
    ///
    /// - class: undocumented
    /// - status: measured
    FaceValues,
}
quirk!(ScriptSize: TwoThirds, FaceValues);

/// Which of a font's lines gives its single line height.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(
    not(feature = "development"),
    expect(
        clippy::enum_variant_names,
        reason = "the variants keep the names that the profiles give them"
    )
)]
pub enum LineHeight {
    /// The single line height is the `hhea` line: the ascender minus the descender plus the
    /// line gap. The variant follows from the rule of the line height.
    ///
    /// - class: undocumented
    /// - status: derived
    TakesHheaLine,
    /// The single line height is the taller of the `hhea` line and the win line
    /// (`usWinAscent` plus `usWinDescent`), or the typographic line (the typo ascender minus
    /// the typo descender plus the typo line gap) when the font sets `USE_TYPO_METRICS`.
    ///
    /// - class: undocumented
    /// - status: measured
    TakesTallerLine,
    /// The single line height is that of [`Self::TakesTallerLine`], except that a font made
    /// for East Asian text takes its win line where its `hhea` line without the gap is taller.
    ///
    /// - class: undocumented
    /// - status: measured
    TakesTallerLineEastAsianWin,
}
quirk!(LineHeight: TakesHheaLine, TakesTallerLine, TakesTallerLineEastAsianWin);

/// Where the baseline of a text line goes whose multiple spacing is above single spacing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultipleBaseline {
    /// The baseline sits the ascent, rounded to the device, below the top of the line. The
    /// variant follows from the rule of the line height.
    ///
    /// - class: undocumented
    /// - status: derived
    RoundedAscent,
    /// The text keeps the line's rounded height less the rounded part of the spacing above
    /// single spacing, which goes below it, and the baseline sits the rounded descent above
    /// the bottom of that text, but no higher than the rounded ascent below the top of the
    /// line. On the first line of a paragraph with space before, the line's box holds that
    /// space, which the rule adds to the ascent and to the height. On the last line of a
    /// paragraph whose space after follows it, at single spacing as well as above it, the box
    /// holds the space after too, below the extra spacing, and the rule adds it to the height
    /// and to the extra. The variant follows from the font's ascent and descent, the device
    /// and the rule of the multiple baseline.
    ///
    /// - class: undocumented
    /// - status: derived
    DescentAboveExtra,
    /// As `DescentAboveExtra`, but the baseline lies at most one device dot below the ascent
    /// part, also where the rounded parts of a box that holds its spaces leave the descent part
    /// two dots below it.
    ///
    /// - class: undocumented
    /// - status: measured
    DescentAboveExtraOneDot,
}
quirk!(MultipleBaseline: RoundedAscent, DescentAboveExtra, DescentAboveExtraOneDot);

/// How the ascent part rounds in the baseline of a first line whose box holds its paragraph's
/// own space before under `MultipleBaseline::DescentAboveExtra`: the baseline lies the larger of
/// the ascent part and the descent part below the box's rounded top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceBeforeAscent {
    /// The space before and the ascent round together. The variant follows from the rule of
    /// the multiple baseline.
    ///
    /// - class: undocumented
    /// - status: derived
    RoundedTogether,
    /// The space before and the ascent round each on their own, as below the space before of a
    /// first line of multiple spacing whose box does not hold it, so the variant follows from
    /// that rule.
    ///
    /// - class: undocumented
    /// - status: derived
    RoundedApart,
}
quirk!(SpaceBeforeAscent: RoundedTogether, RoundedApart);

/// What the box of a paragraph's first line holds, for the rounding of its baseline, at the top
/// of a page that a natural break starts because the line did not fit at the foot of the page
/// before, where the break drops the paragraph's own space before, or at the top of a page that a
/// page break in a paragraph without text starts, which drops the part of the next paragraph's
/// space before that is larger than that paragraph's space after. A space that a page break at
/// the end of a paragraph with text, a kept paragraph or a page break before leaves out is no
/// dropped space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DroppedSpaceBox {
    /// Nothing: the line rounds as the first line of a paragraph whose space before the page
    /// left out.
    ///
    /// - class: undocumented
    /// - status: derived
    LeftOut,
    /// The dropped space, above the page's top: the box's top is the body's top less the space,
    /// and the line rounds as a first line whose box holds its space before, at the body's top
    /// on its page. The line's top stays the body's top. The rule follows from the box that
    /// holds a paragraph's space before.
    ///
    /// - class: undocumented
    /// - status: measured
    HeldAbove,
}
quirk!(DroppedSpaceBox: LeftOut, HeldAbove);

/// Where the baseline of a text line of single spacing goes whose height, or the height of its
/// box with the space before, rounds down to the device grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SingleBaseline {
    /// The bottom of the line is its rounded top plus its rounded height, and the baseline sits
    /// the descent above it, cut to whole twips and rounded. The variant follows from the rule
    /// of the line height.
    ///
    /// - class: undocumented
    /// - status: derived
    CutDescent,
    /// The exact line sits in the middle of its rounded height: the baseline sits the ascent,
    /// less half of what the height loses as it rounds, below the line's rounded top, rounded
    /// to the device grid.
    ///
    /// - class: undocumented
    /// - status: measured
    Centered,
    /// On the first line of a paragraph that sets its own space before, even where a new page
    /// leaves that space out, the bottom of the line is its rounded top plus its rounded
    /// height, and the baseline sits the exact descent, rounded, above it. Every other line
    /// takes the form of `Centered`.
    ///
    /// - class: undocumented
    /// - status: measured
    RoundedDescentBelowSpace,
}
quirk!(SingleBaseline: CutDescent, Centered, RoundedDescentBelowSpace);

/// Where the baseline of a text line of exact spacing goes whose box, the line with its
/// paragraph's own space before on the first line, rounds down to the device grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExactBaseline {
    /// The page rounds the line's exact bottom, and the baseline sits the rounded part of the
    /// line below the baseline above it, as on every other exact line. The variant follows
    /// from the rule of the line height.
    ///
    /// - class: undocumented
    /// - status: derived
    RoundedBottom,
    /// The line takes the forms of a single line whose box rounds down below the box's rounded
    /// top, as the device's variant of `SingleBaseline` gives them, with the baseline four
    /// fifths down the line.
    ///
    /// - class: undocumented
    /// - status: measured
    BoxForms,
}
quirk!(ExactBaseline: RoundedBottom, BoxForms);

/// Where the baseline goes of a text line of automatic spacing below single spacing whose
/// baseline lies off the dot grid below the line's top, with no space before above it in its
/// box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LowMultipleBaseline {
    /// The page rounds the line's exact top plus its exact baseline once.
    ///
    /// - class: undocumented
    /// - status: derived
    RoundedOnce,
    /// The line's height decides. Where its exact height lies less than half a dot past a whole
    /// dot, the page rounds the line's exact top, and the baseline sits its exact offset less
    /// half that part of a dot, rounded, below it: the line loses the part of a dot half above
    /// and half below its baseline. Otherwise the page rounds the line's exact bottom, and the
    /// baseline sits the part of the line below it, rounded, above that bottom.
    ///
    /// - class: undocumented
    /// - status: measured
    HeightFraction,
}
quirk!(LowMultipleBaseline: RoundedOnce, HeightFraction);

/// Where the bottom goes of a line of exact spacing whose baseline the page places up from its
/// bottom, when the line is the last line of its paragraph outside table cells and the
/// paragraph's space after follows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExactSpacedBottom {
    /// The page rounds the line's exact top plus its exact height once, as on every other line
    /// of exact spacing.
    ///
    /// - class: undocumented
    /// - status: derived
    SumRounded,
    /// The page rounds the line's exact top and its exact height each on their own, and the
    /// line's bottom lies at their sum.
    ///
    /// - class: undocumented
    /// - status: measured
    PartsRounded,
}
quirk!(ExactSpacedBottom: SumRounded, PartsRounded);

/// How wide Word draws a table's single lines on the device, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableLines {
    /// A line is its width rounded to the nearest dot, at least one. A vertical line at the
    /// table's left edge, or in a centered or right-aligned table, starts at its exact start
    /// rounded; inside a left-aligned table, it is centered on its grid line taken from the
    /// text column's edge rounded to the device. The last row's bottom line starts at the
    /// row's bottom rounded. The variant follows from the rules of table borders.
    ///
    /// - class: undocumented
    /// - status: derived
    RoundsStarts,
    /// A line is its width rounded down to whole dots, at least one. Each vertical line is
    /// centered on its grid line, and the center is rounded to the nearest dot. A left-aligned
    /// table takes its grid lines from the text column's edge rounded to the nearest dot, a
    /// half down, and with the half border by which its grid lies right of its indent rounded
    /// up to whole twips. The last row's bottom line ends at the nearest dot of the row's
    /// bottom plus its exact width, and an end on exactly half a dot takes the dot on the side
    /// of the row's twips rest there, the dot below without one. Of a vertical line an odd
    /// number of dots wide, the extra dot lies on the left.
    ///
    /// - class: undocumented
    /// - status: measured
    RoundsCenters,
}
quirk!(TableLines: RoundsStarts, RoundsCenters);

/// Where a table's border of more than one line lands on the device, such as `double`, `triple`
/// and the gap styles: its vertical lines and the lines of its rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompoundTableLines {
    /// Each line is placed on the device as a single line of its width is, at its own place,
    /// so that a gap can come out one dot wider or narrower than the lines.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    EachLine,
    /// The border is placed as one line as wide as all its parts on the device, each part, a
    /// line or a gap, as thick as a line of its size, where a single line of that width lies;
    /// its lines then lie in it one after the other with their gaps between them, so that a
    /// gap as wide as the lines comes out as wide as they do. The parts of a 3-D style, whose
    /// lines touch, are placed each at its own place.
    ///
    /// - class: undocumented
    /// - status: measured
    WholeBorder,
}
quirk!(CompoundTableLines: EachLine, WholeBorder);

/// Where Word draws the vertical lines of a centered table whose outer edge sits at its place
/// (from mode 15) and whose cells run from left to right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CenteredTableLines {
    /// Each line from its exact grid line, as [`TableLines`] draws the lines of a table that
    /// takes no rounded edge.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// From the outer edge of the table's left border rounded to the nearest dot: each line's
    /// center lies as far right of that dot as its grid line lies right of the table's first
    /// grid line, plus half the left border rounded up to whole twips, and is then rounded to
    /// the nearest dot, as [`TableLines::RoundsCenters`] rounds it. A table whose outer edge
    /// lies on exactly half a dot takes the dot of its place under
    /// [`CenteredTablePlace::FixedPointHalf`], and keeps its exact grid lines without it.
    ///
    /// - class: undocumented
    /// - status: measured
    FromOuterEdge,
}
quirk!(CenteredTableLines: Exact, FromOuterEdge);

/// Where a centered table whose outer edge sits at its place (from mode 15) and whose cells
/// run from left to right keeps that edge, on a target that takes the start of a line through
/// fixed-point points ([`LineStartHalves::FixedPoint`]). It decides the dot of the edge, and of
/// the text edges of its cells, where the exact place lies on exactly half a dot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CenteredTablePlace {
    /// At its exact place, half the free width right of the text column's left edge less half
    /// its left border; a cell's text edge counts its parts from the page column's edge as in
    /// any other table.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// In fixed-point points: the text column's left edge, plus half of the column's width
    /// less the table's grid width less its left border, each of the three in fixed-point
    /// points on its own and the half taken toward zero. The edge's dot, a half up, is the dot
    /// of [`CenteredTableLines::FromOuterEdge`] also on exactly half a dot, and a cell's text
    /// edge is the sum there of that edge, the text edge's distance from it less the cell's
    /// left margin, and the margin, each part in fixed-point points.
    ///
    /// - class: undocumented
    /// - status: measured
    FixedPointHalf,
}
quirk!(CenteredTablePlace: Exact, FixedPointHalf);

/// Where Word draws the vertical lines of a centered table before mode 15, where the text of
/// its first cell and not the outer edge of its left border sits at its place, and whose cells
/// run from left to right. A nested table takes the rules of mode 15 and
/// [`CenteredTableLines`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CenteredTableLinesBefore15 {
    /// Each line from its exact grid line, as [`TableLines`] draws the lines of a table that
    /// takes no rounded edge.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// From the left edge of the text column rounded to the nearest dot: each line's center
    /// lies as far right of that dot as its grid line lies right of the column edge, with the
    /// half twip of an odd free width dropped toward the left, and is then rounded to the
    /// nearest dot, an exact half away from the column edge's dot. A column edge on exactly
    /// half a dot takes the dot that [`TableEdgeHalves`] says.
    ///
    /// - class: undocumented
    /// - status: measured
    FromColumnEdge,
}
quirk!(CenteredTableLinesBefore15: Exact, FromColumnEdge);

/// Which dot the left edge of the page's text column takes when it lies exactly half a dot past
/// a whole dot, for the lines that a table in that column draws from that edge's dot: those of
/// a left-aligned table under [`TableLines::RoundsCenters`] and those of a centered table before
/// mode 15 under [`CenteredTableLinesBefore15::FromColumnEdge`] (`grid::Device::table_line_edge`
/// and `grid::Device::column_edge_dot`), and for the place of a floating table placed at an
/// offset across (`w:tblpX`), which is its column's edge. A floating table aligned across, such
/// as a centered one, and a nested table, whose column's edge is a cell's text edge, take the
/// dot of `BelowOrExact` under both variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableEdgeHalves {
    /// The dot below for a left-aligned table, and no dot for a centered table before mode 15,
    /// which keeps its exact grid lines.
    ///
    /// - class: undocumented
    /// - status: derived
    BelowOrExact,
    /// The dot that the fixed-point arithmetic of a line's start gives
    /// ([`LineStartHalves::FixedPoint`]): the edge goes to the nearest 1/65,536 pt and that to
    /// the nearest dot, each with a half up, so an edge half a dot past a whole dot goes the way
    /// that the first step rounded it, and an edge that the first step leaves on the half takes
    /// the dot above. For a left-aligned table and for a centered table before mode 15 alike,
    /// and for a floating table at an offset, in modes 15 and 14.
    ///
    /// - class: undocumented
    /// - status: measured
    FixedPoint,
}
quirk!(TableEdgeHalves: BelowOrExact, FixedPoint);

/// Where the text of a centered table's cells starts before mode 15, where the text of its
/// first cell and not the outer edge of its left border sits at its place, in a table whose
/// cells run from left to right. A nested table takes the rules of mode 15.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CenteredTableTextBefore15 {
    /// From the table's exact place, half its free width right of the text column's left
    /// edge, which lies on half a twip when the free width is an odd number of twips.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// From the table's place on a whole twip: the half twip of an odd free width is dropped
    /// toward the left. The text and the edge of its space then round to the device as in any
    /// cell. The table's lines keep their own rule, [`CenteredTableLinesBefore15`], and turned
    /// text keeps the exact place.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeTwip,
}
quirk!(CenteredTableTextBefore15: Exact, WholeTwip);

/// Where the upright text of a table's cells starts from mode 15, where the outer edge of the
/// table's left border sits at its place, in a left-aligned or a centered table whose cells run
/// from left to right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EdgeTableText {
    /// From the exact grid lines: the first lies half the left border right of the outer edge.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// From grid lines whose first lies half the left border, rounded up to whole twips, right
    /// of the outer edge, as the table's lines take it under [`TableLines::RoundsCenters`] and
    /// [`CenteredTableLines::FromOuterEdge`]. The text and the edge of its space then round to
    /// the device as in any cell. Turned text keeps the exact place, and so does the text of a
    /// cell whose left margin is less than half its left line, which starts half the line right
    /// of the exact grid line under [`CellTextRoom::CombinedBorderMinimum`].
    ///
    /// - class: undocumented
    /// - status: derived
    WholeTwipBorder,
}
quirk!(EdgeTableText: Exact, WholeTwipBorder);

/// How tall a line of a turned frame's text is (`layout::line::height`): the text of a cell
/// whose text direction is `btLr` or `tbRl`, or of a text box whose body turns its text, is laid
/// out upright in a frame that is then turned onto the cell or the box, and its lines stack
/// across it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnedLineRoom {
    /// As tall as an upright line of the same text, as the frame's layout gives it. This keeps
    /// F-Office's existing line height rather than asserting a behavior of the targets that
    /// choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Upright,
    /// Taller by a share of the line's largest font size (`params::TURNED_LINE_ROOM`), half
    /// above the text and half below it, before the line spacing rule applies: a multiple of
    /// single spacing stacks the lines at that multiple of the taller line, an at-least value
    /// is compared with the taller line, and an exact value keeps its height and its baseline.
    ///
    /// - class: undocumented
    /// - status: measured
    SizeShare,
}
quirk!(TurnedLineRoom: Upright, SizeShare);

/// Where a turned cell's lines lie across the cell (`layout::table::turned`): the text of a
/// cell whose text direction is `btLr` or `tbRl` is laid out upright in a frame, whose lines
/// round to whole dots down the frame, and the frame is then turned onto the cell, so that
/// those dots run across the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnedAcrossDots {
    /// The frame starts at the top of the row on the page, so that its lines round to the
    /// page's dots down the page. Turned, a line's place across moves with the fraction of a
    /// dot at which the row's top lies, by up to a dot from row to row. Under `PageDots`, the
    /// cells that it leaves out keep these places.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    FrameDots,
    /// For text that reads up (`btLr`) in a cell aligned to the top, the frame starts at a top
    /// that lies as far into a dot as the cell's text start lies across the page, and its
    /// ties go down the frame with no rule of whole twips, so that every such line lies on a
    /// whole dot across the page: one rounding of the cell's side and the line's place in the
    /// cell, whatever the row's place down the page. Such a line's place across is then
    /// written as the target's PDF writer writes a text object's start at that dot, with the
    /// page's offset across. Every other turned cell keeps the places of `FrameDots`.
    ///
    /// - class: undocumented
    /// - status: derived
    PageDots,
}
quirk!(TurnedAcrossDots: FrameDots, PageDots);

/// Where an inline picture of a turned cell's text is drawn (`layout::table::turned`): the
/// text of a cell whose text direction is `btLr` or `tbRl` is laid out upright in a frame that
/// is then turned onto the cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnedPicture {
    /// Upright where the frame drew it, with the room of an upright picture on its line: the
    /// frame's turn moves its text but not the picture. This keeps F-Office's existing drawing
    /// rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    InFrame,
    /// Upright on the page, so that on its turned line it takes its height along the line and
    /// its width across. Its box keeps its size, and its centre moves with the frame from the
    /// centre of its room; for text that reads up (`btLr`) the room lies at its mirror place
    /// along the frame, as far from the frame's end as the line puts it from the start.
    ///
    /// - class: undocumented
    /// - status: measured
    Upright,
}
quirk!(TurnedPicture: InFrame, Upright);

/// How Word draws a table's lines of the dash styles `dotted`, `dashed`, `dotDash` and
/// `dotDotDash`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderDashes {
    /// Each line is drawn solid, as a line of the style `single`. This is F-Office's own layout;
    /// the PDFs of a target can draw the dots of a dotted line as filled shapes of their own.
    ///
    /// - class: undocumented
    /// - status: derived
    DrawsSolid,
    /// Each piece of a line, between the junctions where it meets the lines across it, is
    /// drawn as the dashes of its style: from a dash at the piece's left or top end, with the
    /// dashes and the gaps in widths of the line as drawn, and the last dash cut at the
    /// piece's end. A junction square, as long as the line is wide, is drawn whole. A line
    /// across is also cut where it passes from one cell to the next with no line down between
    /// them, also where the two cells' lines leave a gap shorter than the line is wide: the
    /// piece over the next cell starts as far right of that cell's start as the line is wide,
    /// so that the dashes start again in each cell, and the room between the two pieces is
    /// drawn once, a square as long as the line is wide. The lines of a table with cell spacing
    /// stay solid.
    ///
    /// - class: undocumented
    /// - status: measured
    DashesCellPieces,
}
quirk!(BorderDashes: DrawsSolid, DashesCellPieces);

/// How Word draws a side of the 3-D border styles `threeDEmboss` and `threeDEngrave`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreeDBorders {
    /// Each side is drawn as one line of its width in its color, as a line of the style
    /// `single`. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    OneLine,
    /// Each side of a page or a paragraph border is drawn as three bands that touch: an outer
    /// band, the line as wide as a `single` line of its width, and an inner band. The light,
    /// middle and dark shades of the line's color take the bands in an order that is fixed on
    /// the page: read left to right or top to bottom, `threeDEmboss` is light, middle and dark
    /// on every side, and `threeDEngrave` dark, middle and light. At the corners of a page
    /// border, the bands of two 3-D sides nest: each band of the top or the bottom ends at the
    /// outer edge of the side's band of the same depth, and covers it. The lines of a table and
    /// its cells are drawn so too, and nest where they meet ([`TableJoints::Nested`]).
    ///
    /// - class: undocumented
    /// - status: measured
    Bands,
}
quirk!(ThreeDBorders: OneLine, Bands);

/// How Word draws a side of the large gap border styles `thinThickLargeGap`,
/// `thickThinLargeGap` and `thinThickThinLargeGap`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LargeGapBorders {
    /// Each side is drawn as one line of its width, as a line of the style `single`. This is
    /// F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    OneLine,
    /// Each side is drawn as lines of fixed widths with gaps of the side's width between them,
    /// and is as wide as all of them: from the top or the left, `thinThickLargeGap` is a 1.5 pt
    /// line, a gap and a 0.75 pt line, `thickThinLargeGap` a 0.75 pt line, a gap and a 1.5 pt
    /// line, and `thinThickThinLargeGap` a 0.75 pt line, a gap, a 1.5 pt line, a gap and a
    /// 0.75 pt line, in paragraph, table, cell and page borders alike.
    ///
    /// - class: undocumented
    /// - status: measured
    Parts,
}
quirk!(LargeGapBorders: OneLine, Parts);

/// How Word draws a page border's side of an art style, such as `apples`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArtPageBorders {
    /// The side is not drawn, with a warning that its style is not supported. This is
    /// F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    NotDrawn,
    /// The side is drawn with the target's own pictures of the style, which the caller gives
    /// beside the fonts: a corner square of the size in whole device dots at each end, and
    /// between them as many pictures as fit at one dot longer than the square each, all of one
    /// length in whole dots, with the dots left over given one each to the last pictures. Each
    /// picture is stretched along the side, and its black takes the side's color.
    ///
    /// - class: undocumented
    /// - status: measured
    Pictures,
}
quirk!(ArtPageBorders: NotDrawn, Pictures);

/// How Word draws a line of the style `wave`, `doubleWave` or `dashDotStroked` of a table, a cell
/// or a paragraph, and a page border's side of such a style whose masks the caller does not give
/// (`PicturePageBorders::Pieces`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WaveBorders {
    /// The line is one line of its width, with a warning that its style is not supported. This
    /// is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    OneLine,
    /// The line takes a band of a width that its style gives, whatever its `w:sz`, but for
    /// `wave` at 1.5 pt, which has a wider one. The band lies, meets other lines and holds room as
    /// a `single` line as wide as it, and shows the waves or the strokes of the style. This is
    /// what Word shows on the screen; the PDF that it writes shows only parts of the pattern,
    /// which differ from place to place.
    ///
    /// - class: undocumented
    /// - status: measured
    Waves,
}
quirk!(WaveBorders: OneLine, Waves);

/// How far the side lines of a paragraph's box reach where the paragraph draws no top or no
/// bottom line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoxSideReach {
    /// From the top of the paragraph's first line to the bottom of its last line, and through the
    /// space between two paragraphs that share a box. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Lines,
    /// Also through the paragraph's own space: without a top line from the end of the space after
    /// of the paragraph before, and without a bottom line down to the end of the paragraph's space
    /// after. A shaded paragraph takes that space only on the side of a paragraph that shares its
    /// box.
    ///
    /// - class: undocumented
    /// - status: measured
    Spacing,
}
quirk!(BoxSideReach: Lines, Spacing);

/// Whether the clip of a table cell cuts the border lines of the cell's paragraphs, where the
/// target clips what a cell draws ([`CellClip`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellParagraphBorders {
    /// The cell's clip cuts them, as it cuts the text and the shading. This is F-Office's own
    /// layout.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Clipped,
    /// They are drawn whole, over the cell's margins and beyond its edges, also below a row of an
    /// exact height. The shading stays cut.
    ///
    /// - class: undocumented
    /// - status: measured
    Whole,
}
quirk!(CellParagraphBorders: Clipped, Whole);

/// How far to the left the shading of a paragraph with a left border and no right border reaches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeftBorderFill {
    /// To the border, as with both side borders. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    ToBorder,
    /// As far as in a body paragraph without side borders, whatever the border's width and space,
    /// so that a gap of the border's space can lie between them. In a table cell, the shading
    /// reaches as far past both indents. With a right border alone, it still reaches the border.
    ///
    /// - class: undocumented
    /// - status: measured
    PastIndent,
}
quirk!(LeftBorderFill: ToBorder, PastIndent);

/// How Word draws a page border's side of `wave`, `doubleWave` or `dashDotStroked`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PicturePageBorders {
    /// The side is one line of its width, with a warning that its style is not supported. This
    /// is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    OneLine,
    /// The side is a row of pieces, each a small picture of the side's color with a mask of one
    /// bit a pixel, in a band of a fixed width whatever the side's `w:sz`: a corner square of the
    /// band where two sides of the style meet, owned by the left or the right side at the top and
    /// by the bottom side at the bottom, and between the ends tiles of a fixed length from the
    /// start, the last one cut to what is left. A side across that meets a side of another style
    /// starts at that side's outer edge, and ends at its inner edge with one more piece over its
    /// width; a side down starts and ends at the inner edges of the sides across. Each piece
    /// takes the mask that the target's own pieces give for its style, band, direction, start
    /// modulo the tile and length, which the caller gives beside the fonts.
    ///
    /// - class: undocumented
    /// - status: measured
    Pieces,
}
quirk!(PicturePageBorders: OneLine, Pieces);

/// How Word puts the lines of a page border on the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageBorderLines {
    /// Each line's thickness is rounded to the nearest dot, at least one.
    ///
    /// - class: undocumented
    /// - status: derived
    Nearest,
    /// Each part, a line or a gap, is rounded down to whole dots, at least one, as a paragraph
    /// border's parts are, and the parts lie one after the other from the side's outer edge.
    ///
    /// - class: undocumented
    /// - status: measured
    Down,
}
quirk!(PageBorderLines: Nearest, Down);

/// How Word joins the lines of two sides of a page border where they meet at a corner, when one
/// of them has more than one line. Two sides of 3-D styles nest their bands on every target, and
/// two single lines cross.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageBorderCorners {
    /// Each line of a side runs through the whole corner square, across the lines and the gaps
    /// of the other side.
    ///
    /// - class: undocumented
    /// - status: derived
    Crossed,
    /// Two sides that draw the same lines (one width and one style, a thick and thin style
    /// counting as its thin and thick turn) nest: their parts, lines and gaps counted from each
    /// side's outer edge, meet so that a point of the corner square takes the part whose number
    /// is the smaller of its two numbers, and each line turns the corner. Two sides that differ
    /// meet with the top or the bottom side over: its lines run to the outer edge of the side
    /// that it meets, whose lines stop at its inner edge.
    ///
    /// - class: undocumented
    /// - status: measured
    Nested,
}
quirk!(PageBorderCorners: Crossed, Nested);

/// How Word paints the gaps between the lines of a page border's side of more than one line.
/// A paragraph border's gaps stay empty on every target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageBorderGaps {
    /// The gaps stay empty, so the page, its color or what lies under the border shows through
    /// them, and a side's lines are drawn in any order.
    ///
    /// - class: undocumented
    /// - status: derived
    Empty,
    /// Each gap is painted white, a band of the gap's place that reaches as far at the corners
    /// as a line of its part number would, whatever the color of the lines and of the page, and
    /// each side's parts are drawn from its outer edge in, so that a gap paints over the inner
    /// edge of the line outside it.
    ///
    /// - class: undocumented
    /// - status: derived
    White,
}
quirk!(PageBorderGaps: Empty, White);

/// How Word draws a page border's side of the dash styles `dotted`, `dashed`, `dotDash` and
/// `dotDotDash`, and of `dashSmallGap` where it draws that style as dashes ([`SmallGapBorders`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageBorderDashes {
    /// Each side is drawn solid, as a side of the style `single`.
    ///
    /// - class: undocumented
    /// - status: derived
    DrawsSolid,
    /// Each side is drawn in pieces. Each corner with such a side joins with the top or the
    /// bottom side over, and the sides down run between the bands of the top and the bottom.
    /// The top and the bottom side is cut at the inner edge of the side that it meets at its
    /// right end, and at that of the side at its left end only where that side has the same
    /// dashes and draws like it; each piece is drawn as its dashes in widths of the line as
    /// drawn, from a dash at the piece's left or top end, the last dash cut at the piece's end.
    ///
    /// - class: undocumented
    /// - status: measured
    CornerPieces,
}
quirk!(PageBorderDashes: DrawsSolid, CornerPieces);

/// How Word draws a paragraph border's lines of the dash styles `dotted`, `dashed`, `dotDash`
/// and `dotDotDash`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParagraphBorderDashes {
    /// Each line is drawn solid, as a line of the style `single`.
    ///
    /// - class: undocumented
    /// - status: derived
    DrawsSolid,
    /// Each line is drawn as the dashes of its style, with the dashes and the gaps in widths of
    /// the line as drawn and the last dash cut at the line's end: a top, bottom or between line
    /// from a dash at its left end; a side line in pieces, a corner piece at each end where the
    /// paragraph draws its top or its bottom line on the page, as high as that line and drawn
    /// whole, and between them the side's dashes from a dash at their top.
    ///
    /// - class: undocumented
    /// - status: derived
    BoxPieces,
}
quirk!(ParagraphBorderDashes: DrawsSolid, BoxPieces);

/// On which parts of a paragraph that runs from one page or column onto the next Word draws the
/// paragraph's side lines and shading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParagraphPartFrames {
    /// On its last part only, from the top of that part's column.
    ///
    /// - class: undocumented
    /// - status: derived
    LastPart,
    /// On each part: a part before the last from its top, the top of the paragraph's top line
    /// or of its first line on its first page and the top of the column on a later one, down to
    /// the bottom of its last line of text; the last part as on [`Self::LastPart`]. The parts of
    /// a paragraph in a cell of a row that splits are framed the same way, from the top of the
    /// cell's part.
    ///
    /// - class: undocumented
    /// - status: derived
    EachPart,
}
quirk!(ParagraphPartFrames: LastPart, EachPart);

/// How the first cell sets a table's grid place before the edge-aligned mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableIndent {
    /// The first grid line lies one specified left margin left of the indent, including
    /// an absent indent treated as zero.
    ///
    /// - class: undocumented
    /// - status: derived
    FirstMargin,
    /// An explicit indent fixes the first cell's text start after its border minimum.
    /// Without an explicit indent, the first grid line stays at the column edge.
    ///
    /// - class: undocumented
    /// - status: measured
    ExplicitTextStart,
    /// As [`TableIndent::ExplicitTextStart`], and so also in a table with cell spacing, also
    /// of zero: there an explicit indent puts the first grid line the cell's left margin, the
    /// spacing before the cell's box and the box's whole left line left of the indent, so that
    /// the text starts at the indent when it starts after the whole line ([`SpacedCellText`]).
    /// Without an explicit indent, the first grid line stays at the column edge.
    ///
    /// - class: undocumented
    /// - status: derived
    SpacedTextStart,
}
quirk!(TableIndent: FirstMargin, ExplicitTextStart, SpacedTextStart);

impl TableIndent {
    /// Whether an explicit indent fixes the first cell's place, in a table with cell spacing
    /// (`spaced`) or without.
    #[must_use]
    pub const fn fixes_text_start(self, spaced: bool) -> bool {
        match self {
            Self::FirstMargin => false,
            Self::ExplicitTextStart => !spaced,
            Self::SpacedTextStart => true,
        }
    }
}

/// How much room half the first cell's left line takes left of the indent, where an explicit
/// indent fixes the first cell's text start before the edge-aligned mode and that half is wider
/// than the cell's left margin ([`TableIndent`], `layout/table/shape.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentLineRoom {
    /// Exactly half the line: the first grid line can lie between two twips.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// Half the line rounded up to a whole twip, so that the first grid line lies on a whole
    /// twip, left of the exact place.
    ///
    /// - class: undocumented
    /// - status: measured
    UpToTwip,
}
quirk!(IndentLineRoom: Exact, UpToTwip);

/// How a table of automatic layout that has percent cells (`w:tcW` of type `pct`) and other
/// columns rounds the widths of its percent columns to whole twips, from their shares of the
/// table's width (`layout/table/columns.rs`). A table whose every column is a percent rounds
/// each share alone, and its fit fills it to its width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PercentCellRounding {
    /// Each share rounded to the nearest twip, a half up.
    ///
    /// - class: undocumented
    /// - status: derived
    EachCell,
    /// Each share rounded to the nearest twip, a half up, and the rounded total of the shares
    /// less the sum of the rounded shares given out one twip per percent column from the first.
    ///
    /// - class: undocumented
    /// - status: measured
    SpreadFromFirst,
}
quirk!(PercentCellRounding: EachCell, SpreadFromFirst);

/// How far right of its left grid line the upright text of a cell without cell spacing starts
/// before the edge-aligned mode, where the cell's left margin is less than half its left line
/// ([`CellTextRoom::CombinedBorderMinimum`], `layout/decisions.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HalfLineText {
    /// Exactly half the line, which can end in half a twip.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// Half the line rounded down to a whole twip, or the margin where it is wider: one twip
    /// less than half a line of an odd number of whole twips.
    ///
    /// - class: undocumented
    /// - status: measured
    DownToTwip,
}
quirk!(HalfLineText: Exact, DownToTwip);

/// How far a right-to-left table (`w:bidiVisual`) at its leading edge, or floating at an offset,
/// lies from its place before the edge-aligned mode, from that mode on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RightToLeftEdge {
    /// Half the line between its first two cells, the first cell's own where it is wider: the
    /// rule of a table from the left, read on the mirrored first cell.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    BetweenCells,
    /// Half the first cell's line at the leading edge, its own or else the table's, plus half
    /// the last cell's line that the file calls left, its own or else the table's vertical line
    /// between cells (`w:insideV`), whatever the lines between the other cells; in a row of one
    /// cell, that is the line at the leading edge again. A floating table placed at an offset
    /// from its anchor lies left of its place before that mode by half the last cell's line
    /// alone. A floating table aligned to its anchor keeps the default placement.
    ///
    /// - class: undocumented
    /// - status: measured
    LeadingAndInside,
}
quirk!(RightToLeftEdge: BetweenCells, LeadingAndInside);

/// How side borders constrain a cell's explicitly set horizontal margins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellTextRoom {
    /// Explicit margins set both the text start and the line width.
    ///
    /// - class: undocumented
    /// - status: derived
    Margins,
    /// The left start leaves at least half the left border, while the width leaves the
    /// larger of the margin sum and half the sum of the side borders.
    ///
    /// - class: undocumented
    /// - status: measured
    CombinedBorderMinimum,
}
quirk!(CellTextRoom: Margins, CombinedBorderMinimum);

/// How Word reads a left or right cell margin that no cell, row, table or table style sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnsetCellMargins {
    /// The cell has no margin on that side: its text starts right after the whole of its left
    /// line, and its lines end at its right grid line.
    ///
    /// - class: undocumented
    /// - status: derived
    AfterLeftLine,
    /// The side's margin is 10 twips, 0.5 pt, and the cell places its text as a cell whose
    /// margins are set, with or without lines on its sides.
    ///
    /// - class: undocumented
    /// - status: measured
    DefaultSides,
}
quirk!(UnsetCellMargins: AfterLeftLine, DefaultSides);

/// Which line the row below the header rows (`w:tblHeader`) that repeat at the top of a page
/// meets there: that of the row before it in the table, or that of the last header row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowBelowHeaders {
    /// The row meets the row before it in the table, whose bottom line stands at the foot of
    /// the page before: it takes the wider of its own top line and that line, as it does on
    /// one page with the row before it, for its room and for the line drawn above it. The
    /// variant follows from the rules of table rows.
    ///
    /// - class: undocumented
    /// - status: derived
    RowBefore,
    /// The row meets the last header row as it meets the row before it on one page: the line
    /// drawn above it is the wider of its own top line and that header row's bottom line, from
    /// the header row's bottom down, in every mode. Below `HEADER_LINE_ROOM_MODE`, the row's
    /// content starts below that line or below its own top line and its top margin, whichever
    /// is lower; from that mode on, it keeps the room of the line between it and the row before
    /// it in the table.
    ///
    /// - class: undocumented
    /// - status: measured
    LastHeader,
}
quirk!(RowBelowHeaders: RowBefore, LastHeader);

/// Which line's room the part of a split row on a later page keeps below the header rows that
/// repeat there, where the row keeps the room of the line between it and the row before it in
/// the table (from `HEADER_LINE_ROOM_MODE` on). The line drawn above the part stays the wider of
/// its own top line and the last header row's bottom line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitPartBelowHeaders {
    /// The part keeps the room of the wider of its own top line, the table's inside horizontal
    /// line where its cells set none, and the bottom line of the row before it, as a row that
    /// moves whole below the header rows does. The variant follows from the rule of those rows.
    ///
    /// - class: undocumented
    /// - status: derived
    RowBefore,
    /// The part keeps the room of the line that a row that starts a page takes: the top line that
    /// its cells set, else the table's top line; none for the inside horizontal line or the row
    /// before's bottom line.
    ///
    /// - class: undocumented
    /// - status: measured
    PageTop,
}
quirk!(SplitPartBelowHeaders: RowBefore, PageTop);

/// Which cells of the row above give the room of the line between two rows over a cell of the
/// lower row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowLineRoom {
    /// The cell of the row above that covers the cell's first grid column: the line between
    /// the rows over the cell is the wider of the cell's own top line and that cell's bottom
    /// line. The variant follows from the rules of table rows.
    ///
    /// - class: undocumented
    /// - status: derived
    FirstColumn,
    /// Every cell of the row above that covers one of the cell's grid columns: each of them draws
    /// its own bottom line along its width, the heavier of it and the cell's own top line, and
    /// the cell's own top line stands alone over the grid columns that no cell above covers. The
    /// room of the line between the rows over the cell is that of the widest of those lines.
    ///
    /// - class: undocumented
    /// - status: measured
    CellsAbove,
}
quirk!(RowLineRoom: FirstColumn, CellsAbove);

/// The room that a cell takes for the line between its row and the row above when it goes on
/// with the merged cell above it (`w:vMerge`), where no line is drawn
/// (`layout/table/shape.rs`, the slot's top room).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergedTopRoom {
    /// No room: the row takes the room of the line from its other cells only. The variant
    /// follows from the rules of table rows.
    ///
    /// - class: undocumented
    /// - status: derived
    NoRoom,
    /// The room of the heavier of the cell's own top line and the bottom line of the cell
    /// above it, as a cell that merges nothing takes, although no line is drawn there.
    ///
    /// - class: undocumented
    /// - status: derived
    UndrawnLine,
}
quirk!(MergedTopRoom: NoRoom, UndrawnLine);

/// Which fill a merged cell (`w:vMerge`) draws in its rows after the first
/// (`layout/table/rows.rs`, the fills of a row's cells).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MergedCellFill {
    /// Each row's part takes the shading of the cell of that row, as a cell that merges
    /// nothing does. This keeps F-Office's existing fills rather than asserting a behavior of
    /// the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    EachRow,
    /// The whole merged cell takes the shading of its first cell, its own or the one that its
    /// table style gives it, and the shadings of the cells that go on with it draw nothing.
    ///
    /// - class: undocumented
    /// - status: measured
    FirstCell,
}
quirk!(MergedCellFill: EachRow, FirstCell);

/// Whether a filled table cell is filled once more over each of its text lines
/// (`layout/table/rows.rs`, the fills of a row's cells).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellLineFills {
    /// The cell is filled once, from grid line to grid line and down its row. This keeps
    /// F-Office's existing fills rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    CellOnly,
    /// After the cell's own fill, each text line of the cell's own paragraphs is filled again
    /// in the cell's color: down from the top of the space before that the line holds to the
    /// bottom of the space after below it, each on the nearest device dot, and across from the
    /// place on the device grid from which the cell's left side line is centered plus its left
    /// margin in whole dots to the same place on the right less its right margin in whole dots.
    /// Where such a fill shares an edge with the cell's fill, the two coats darken the pixels
    /// that the edge covers in part.
    ///
    /// - class: undocumented
    /// - status: derived
    EachLine,
}
quirk!(CellLineFills: CellOnly, EachLine);

/// Which shading of a table cell's own replaces the fill that its table style gives it
/// (`layout/table/shape.rs`, the fill of a cell).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellShadingOverride {
    /// Only a shading that gives a fill replaces the style's fill; one with an automatic
    /// background and no share of its foreground leaves it. This keeps F-Office's existing fills
    /// rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    FillOnly,
    /// Each shading of the cell's own whose pattern is not `nil` replaces the style's fill. One
    /// with an automatic background and no share of its foreground leaves the cell without a
    /// fill when its foreground is automatic too, and fills it white when its foreground is a
    /// color of its own.
    ///
    /// - class: undocumented
    /// - status: derived
    AnyShading,
}
quirk!(CellShadingOverride: FillOnly, AnyShading);

/// Which border of the table a row's first and last cell take on their outer sides, the left
/// side of the first and the right side of the last, where the cell and the regions of the
/// table style set none of their own (`layout/table/shape.rs`, the borders of a cell).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowEndBorders {
    /// The table's outer left and right borders only at the grid's first and last column; a
    /// row that starts after `w:gridBefore` or ends before the grid's last column takes the
    /// inside border (`w:insideV`) there.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    GridEdges,
    /// The table's outer left border on the row's first cell and its outer right border on the
    /// row's last cell, wherever the row starts or ends in the grid.
    ///
    /// - class: undocumented
    /// - status: measured
    RowEnds,
}
quirk!(RowEndBorders: GridEdges, RowEnds);

/// Where a merged cell (`w:vMerge`) whose content is centered or at the bottom places that
/// content on the page where it starts, when a page break comes between its rows and its
/// content stays on that page (`layout/table/rows.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitMergeAlign {
    /// In the whole merged cell, as if the rows that move to the next page stood below the
    /// page's end: the row that does not fit is laid out there first, ends the merged cell and
    /// aligns its content, and only then moves.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeCell,
    /// In the merged cell's part on the page: its rows there, from its first row's top down to
    /// the page's last row.
    ///
    /// - class: undocumented
    /// - status: derived
    PagePart,
}
quirk!(SplitMergeAlign: WholeCell, PagePart);

/// How the content that a merged cell (`w:vMerge`) carries to the next page moves to the top of
/// the merged cell's part there (`layout/table/merges.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarriedMergeMove {
    /// By the exact distance from where the content was laid out to that top: its lines keep the
    /// parts of a dot that the distance gives.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// Its lines by that distance rounded to the nearest dot of the device, so that each of
    /// them keeps a whole dot of the page; the bottom of the merged cell's content, which sets
    /// the height of its rows, by the exact distance.
    ///
    /// - class: undocumented
    /// - status: derived
    ToDot,
}
quirk!(CarriedMergeMove: Exact, ToDot);

/// What a row of a table in the cell of a row that splits does when its minimum height
/// (`w:trHeight` without `w:hRule="exact"`) does not fit in the cell's part on the page
/// (`layout/table/nested.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedRowMinimum {
    /// It splits between its lines, whatever its minimum height.
    ///
    /// - class: undocumented
    /// - status: derived
    Splits,
    /// It moves whole to the cell's part on the next page, as a row of the body does; a row at
    /// the top of a new part splits.
    ///
    /// - class: undocumented
    /// - status: derived
    MovesWhole,
}
quirk!(NestedRowMinimum: Splits, MovesWhole);

/// Where the part of a table cell on a page ends when a table in the cell goes on to the cell's
/// part on the next page between two of its rows (`layout/table/nested.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedPartFoot {
    /// The inner table's last row on the page draws its cells' bottom lines below it, and the
    /// cell's part ends at their top, so that the outer table's line below the part lies on
    /// them. This keeps F-Office's existing layout rather than asserting a behavior of the
    /// targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    OnLine,
    /// The inner table's part ends with the line that a table of the body draws below the last
    /// row of a page, and the cell's part ends below that line: the outer table's line below the
    /// part and the vertical lines of the outer row lie below it.
    ///
    /// - class: undocumented
    /// - status: derived
    BelowLine,
}
quirk!(NestedPartFoot: OnLine, BelowLine);

/// Which line a row of a table in a cell takes above it when it starts the cell's part on a
/// later page, whole or as a later part of a row that splits (`layout/table/nested.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedPartTop {
    /// It meets the row before it, on the page before, and takes the line between them with
    /// its room, unless nothing stands on the page above it. This keeps F-Office's existing
    /// layout rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    RowBefore,
    /// It takes the lines of a row that starts a page: the table's top line, or a cell's own
    /// top line, with their room, also below the outer table's line at the top of the page.
    ///
    /// - class: undocumented
    /// - status: derived
    TableTop,
}
quirk!(NestedPartTop: RowBefore, TableTop);

/// Whether a floating table of the body (`w:tblpPr`, outside the flow) that is taller than the
/// room below its top breaks across pages (`layout/table/floating.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingTableBreaks {
    /// It stays whole at its place and runs past the page's foot.
    ///
    /// - class: undocumented
    /// - status: derived
    Whole,
    /// Its rows break at the body's end as the rows of a table in the flow do, and its rest
    /// starts at the top of the body of the next page, at its own place across. The paragraphs
    /// after it go on on its last page, from the top of the body, around its part there.
    ///
    /// - class: undocumented
    /// - status: derived
    AcrossPages,
}
quirk!(FloatingTableBreaks: Whole, AcrossPages);

/// Where a floating table of the body placed from the page or from the margin at an offset
/// down starts on its page, where its rows break across pages
/// (`FloatingTableBreaks::AcrossPages`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingBreakTop {
    /// At the place that its offset gives.
    ///
    /// - class: undocumented
    /// - status: derived
    AtOffset,
    /// At that place or higher: no lower than where the part of the table that its page holds,
    /// when its rows are laid out from its place in the flow as those of a table in the flow,
    /// ends at the page's bottom edge.
    ///
    /// - class: undocumented
    /// - status: measured
    FlowPartOnPage,
}
quirk!(FloatingBreakTop: AtOffset, FlowPartOnPage);

/// Whether widow and orphan control applies to the paragraphs of a cell in the parts of a row
/// that splits on the pages after its first, where it applies in the part on the first page
/// (`layout/table/split.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaterPartWidows {
    /// It does not: a line of a later part stays alone at its foot or top.
    ///
    /// - class: undocumented
    /// - status: derived
    Ignored,
    /// It does, as in the first part: a paragraph leaves neither its first line alone at the
    /// foot of a later part nor its last line alone at the top of the next.
    ///
    /// - class: undocumented
    /// - status: derived
    Applied,
}
quirk!(LaterPartWidows: Ignored, Applied);

/// Whether the filled cells (`w:shd`) of a row that splits between pages are filled in the
/// parts of the row (`layout/table/split.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitRowFills {
    /// They are not: the parts of the row draw their cells' lines and no fill.
    ///
    /// - class: undocumented
    /// - status: derived
    Unfilled,
    /// Each part fills its filled cells as a whole row does, from below the part's top line
    /// down to the part's end, also a cell whose content ended on an earlier page.
    ///
    /// - class: undocumented
    /// - status: derived
    EachPart,
}
quirk!(SplitRowFills: Unfilled, EachPart);

/// In which order the cells of a table row paint their fills (`w:shd`) and their content
/// (`layout/table/rows.rs`, `layout/table/split.rs`), which decides whether a later cell's fill
/// lies over what an earlier cell draws past its side, such as a VML picture in line, which no
/// cell clip cuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellPaintOrder {
    /// The fills of all the cells of a row, or of a part of a row that splits, come first, then
    /// the content of each cell in turn, so that every cell's content lies over every fill of
    /// its row.
    ///
    /// - class: undocumented
    /// - status: derived
    RowFillsFirst,
    /// Each cell paints its fill and its second fills over its text lines, then its content, and
    /// then the next cell does, so that a later cell's fill lies over what an earlier cell draws
    /// past its side, and an earlier cell's fill lies under what a later cell draws over it. A
    /// merged region's fill lies with the region's first cell.
    ///
    /// - class: undocumented
    /// - status: derived
    EachCellInTurn,
}
quirk!(CellPaintOrder: RowFillsFirst, EachCellInTurn);

/// How a table without cell spacing draws the line below the last row of a page, where the
/// table goes on to the next page, and the lines of each part of a row that splits between
/// pages (`layout/table/rows.rs`, `layout/table/split.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagePartJunctions {
    /// The line below the page's last row is drawn whole, one piece for each cell from the
    /// outer edge of its left line to the outer edge of its right line, so that the pieces lie
    /// on each other where they meet, and the lines of a part of a row that splits are drawn
    /// whole too.
    ///
    /// - class: undocumented
    /// - status: derived
    Whole,
    /// They are cut where they meet the vertical lines, as the lines of a whole row are: each
    /// line runs between the junction squares, and each junction square is drawn once for
    /// each line that ends there. The vertical lines of the page's last row run on through
    /// the line below it, as those of the table's last row run through its bottom line.
    ///
    /// - class: undocumented
    /// - status: derived
    Cut,
}
quirk!(PagePartJunctions: Whole, Cut);

/// Where the side lines of each cell's own box lie in a table whose cell spacing is zero
/// (`w:tblCellSpacing w:w="0"`), where the boxes of neighbor cells touch
/// (`layout/table/borders.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellBoxLines {
    /// Each edge of the box goes to the device's grid toward the inside of the box, and each
    /// line lies inside its edge.
    ///
    /// - class: undocumented
    /// - status: derived
    Inward,
    /// Each single line keeps its dot width and puts the edge toward the cell's content, its
    /// inner edge, the cell's margin on that side, rounded to whole dots, outside the edge of
    /// the content on the dots, but never so far out that the line passes the nearest dot of
    /// the box's edge. Across, the box's edge goes to whole twips, a half up, and the content's
    /// edge to the nearest dot, a half up. Down, the row's edge goes to its nearest dot, a half
    /// up, and the content's edge to the nearest dot, a half toward the content.
    ///
    /// - class: undocumented
    /// - status: measured
    InnerEdges,
}
quirk!(CellBoxLines: Inward, InnerEdges);

/// When a table with cell spacing (`w:tblCellSpacing`) paints its own lines beside each row, or
/// each part of a row on a page, against the lines of the row's cells (`layout/table/rows.rs`):
/// the order decides the pixels where the two kinds of lines share them and differ in color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacedOutlineOrder {
    /// All of the table's own lines after the lines of the row's cells.
    ///
    /// - class: undocumented
    /// - status: derived
    AfterCells,
    /// The line above the table or its part, and the left and right lines from the row's top
    /// down to its text top on the nearest dot, before the lines of the row's cells; the rest
    /// of the side lines and the line below the table after them.
    ///
    /// - class: undocumented
    /// - status: measured
    RowTopFirst,
}
quirk!(SpacedOutlineOrder: AfterCells, RowTopFirst);

/// How the own box of a cell in a table with cell spacing (`w:tblCellSpacing`) is painted where
/// its single solid lines meet (`layout/table/borders.rs`): the pieces decide which line's color
/// shows at each corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacedBoxPieces {
    /// The top and the bottom line across the box, then the left and the right line down it,
    /// each whole, so that the side lines' color shows at the corners.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeLines,
    /// The top and then the bottom line with a square at each corner where a side line meets it:
    /// with lines of one width painted in the side line's color and then the horizontal line's,
    /// with lines of two widths the left square part of the horizontal line and the right one
    /// painted once in the horizontal line's color; then the side lines between the horizontal
    /// lines, so that the horizontal lines' color shows at the corners.
    ///
    /// - class: undocumented
    /// - status: measured
    CornerSquares,
}
quirk!(SpacedBoxPieces: WholeLines, CornerSquares);

/// In which colors a table with cell spacing (`w:tblCellSpacing`, of zero too) draws the sides of
/// a line of the style `inset` or `outset` (`layout/table/borders.rs`): its own outline and the
/// own box of each cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthShades {
    /// Every side in the line's color, as a `single` line.
    ///
    /// - class: undocumented
    /// - status: derived
    OneColor,
    /// Two shades of the line's color: the line's color, or two grays for the automatic color,
    /// and a dark shade with each channel halved. The table's outline draws an `outset` line in
    /// the light shade on its top and left sides and in the dark shade on its bottom and right
    /// sides, and an `inset` line the reverse; each cell's own box draws its lines the reverse of
    /// their style. A table without the element draws every side in the line's color.
    ///
    /// - class: undocumented
    /// - status: measured
    SpacedTables,
}
quirk!(DepthShades: OneColor, SpacedTables);

/// Which line a cell of a table with cell spacing (`w:tblCellSpacing`) draws on a side of its own
/// box that the cell does not set (`layout/table/shape.rs` and `layout/table/borders.rs`). Each
/// side keeps the room of the line that the table gives it, its outer line at the table's edges
/// and its inside line between the cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacedBoxSides {
    /// The line whose room the side keeps: at the table's edges the table's line of that side.
    ///
    /// - class: undocumented
    /// - status: derived
    TableLines,
    /// The table's inside line of the side's direction, the inside horizontal line on top and at
    /// the bottom and the inside vertical line on the left and right, at the table's edges as
    /// well, and no line where the table has none. The line's edge toward the cell lies at the
    /// inner edge of the room, and the line reaches out from there by its own thickness; the top
    /// line's inner edge lies on the nearest dot of the row's top on its dot, the gap above the
    /// box and the room.
    ///
    /// - class: undocumented
    /// - status: measured
    InsideLines,
}
quirk!(SpacedBoxSides: TableLines, InsideLines);

/// How a table with cell spacing (`w:tblCellSpacing`) paints its own lines where they meet at
/// the corners of its outline (`layout/table/borders.rs`), when the row's lines are painted
/// around its cells' lines: the pieces decide which line's color shows at each corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacedOutlinePieces {
    /// The line above and the line below across the table and the side lines down it, each
    /// whole, so that the side lines' color shows at the right corners and the bottom corners.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeLines,
    /// Each side line's head from the row's top, or from the line above's bottom where the two
    /// differ in thickness; the line above up to the right line, and after the right line's head
    /// a square of the corner in the line above's color; the side lines' rests down to the line
    /// below, whose corners are squares painted as a cell's box paints them. The line above's or
    /// below's color shows at every corner.
    ///
    /// - class: undocumented
    /// - status: measured
    CornerSquares,
}
quirk!(SpacedOutlinePieces: WholeLines, CornerSquares);

/// Where the lines of a merged cell (`w:vMerge`) whose content is centered or at the bottom
/// take their dots, once the merged cell ends in a row of the page where it starts
/// (`layout/table/rows.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergedCellLines {
    /// Where they lie when the content is laid out at the merged cell's top, moved down as one
    /// block by the shift of the alignment rounded to the nearest dot.
    ///
    /// - class: undocumented
    /// - status: derived
    MovedAsBlock,
    /// Where they lie when the content is laid out from the merged cell's exact aligned top,
    /// as the content of a cell of one row is: each line takes its own dot, so two lines can
    /// lie a dot nearer or further apart than at the merged cell's top.
    ///
    /// - class: undocumented
    /// - status: derived
    FromAlignedTop,
}
quirk!(MergedCellLines: MovedAsBlock, FromAlignedTop);

/// Whether a hidden paragraph mark hides the last empty paragraph of a cell or the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenLastMark {
    /// A hidden paragraph mark hides an empty paragraph also when it is the last of the
    /// document, and the last paragraph of a table cell keeps its line, because its mark ends
    /// the cell. Whether every target does so is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    HidesEmptyParagraph,
}
quirk!(HiddenLastMark: HidesEmptyParagraph);

/// Whether the last paragraph of a header or a footer keeps its space after when it shows
/// something and its paragraph mark is hidden, where no paragraph comes after it to join
/// (`layout/paragraph.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenHeaderFooterEnd {
    /// It keeps it, as with a mark that shows: the header ends, and the footer starts, its
    /// space after further from the body.
    ///
    /// - class: undocumented
    /// - status: derived
    KeepsSpaceAfter,
    /// It drops it, as when it joins an empty paragraph without space after: the header ends,
    /// and the footer starts, at its last line.
    ///
    /// - class: undocumented
    /// - status: derived
    DropsSpaceAfter,
}
quirk!(HiddenHeaderFooterEnd: KeepsSpaceAfter, DropsSpaceAfter);

/// Which cell margin a row of exact height adds to its height (`layout/table.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExactRowMargin {
    /// The largest top margin of its cells: the row is its exact height plus that margin, and
    /// the bottom margins lie inside it.
    ///
    /// - class: undocumented
    /// - status: derived
    AddsTopMargin,
    /// The largest bottom margin of its cells: the row is its exact height plus that margin,
    /// and the top margins lie inside it.
    ///
    /// - class: undocumented
    /// - status: measured
    AddsBottomMargin,
}
quirk!(ExactRowMargin: AddsTopMargin, AddsBottomMargin);

/// Whether a paragraph in a table cell with a `w:framePr` that makes a frame, other than a drop
/// cap, lies in a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellFrames {
    /// It lies in a frame, as a framed paragraph of the body does. This is F-Office's own
    /// layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Framed,
    /// It makes no frame and stays in the cell's flow at the cell's width, with its other
    /// properties: alone, between plain paragraphs, two of one frame, empty, and a frame that
    /// holds a table, in the modes 14 and 15.
    ///
    /// - class: undocumented
    /// - status: measured
    InFlow,
}
quirk!(CellFrames: Framed, InFlow);

/// The room that the line of a display equation gives a run in a part of a stacked fraction in a
/// font with a `MATH` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayFractionRoom {
    /// The room of the run's font lines, above and below. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    FontLines,
    /// The room of the ink of the run's glyphs as drawn, raised with their baseline, with the
    /// math font's `MathLeading` at the equation's size above it, as the parts of an inline
    /// fraction and a display's n-ary operator take.
    ///
    /// - class: undocumented
    /// - status: measured
    Ink,
}
quirk!(DisplayFractionRoom: FontLines, Ink);

/// Where the line of an equation takes the ink of a run that has the room of its ink
/// (`MathRoom::Ink` and `MathRoom::LinesAndInk`): the parts of a stacked fraction, the scripts of
/// an equation, a display's n-ary operator and its limits.
/// A grown delimiter and a radical's sign stand at their own place in whole dots and take the
/// room of their ink as drawn under both variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InkRoomShift {
    /// At the run's drawn baseline: the sum of the shifts of the parts that hold it, rounded to
    /// the nearest dot. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Drawn,
    /// At the run's exact shift: that sum before the rounding to the nearest dot, which places
    /// only the glyphs.
    ///
    /// - class: undocumented
    /// - status: measured
    Exact,
}
quirk!(InkRoomShift: Drawn, Exact);

/// The shift rest (the exact shift less the drawn one, [`InkRoomShift`]) of a script of an
/// equation that a gap rule of scripts moves by whole dots: the rule that keeps a subscript and a
/// superscript of one base apart (`SubSuperscriptGapMin`), the one that raises a superscript
/// (`SuperscriptBottomMin`) and the one that lowers a subscript (`SubscriptTopMax`). It changes
/// only the room that the script's line takes under `InkRoomShift::Exact`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptMoveRest {
    /// The script keeps the rest of its shift: its exact place moves by the same whole dots as
    /// its glyphs.
    ///
    /// - class: undocumented
    /// - status: derived
    Kept,
    /// The rule measures the script's ink and the base's baseline at their exact places as
    /// well, and moves the script's exact place by the shortfall that it finds there: the
    /// script's rest is its exact place less its drawn one.
    ///
    /// - class: undocumented
    /// - status: measured
    Exact,
}
quirk!(ScriptMoveRest: Kept, Exact);

/// The glyph that a delimiter of an equation (`m:d`) that grows around content that is not line
/// high draws, and the room that its line gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrownDelimiters {
    /// The base glyph at the size of the paragraph's runs, on the content's baseline, in the
    /// room of its font's lines. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    BaseGlyph,
    /// The first vertical variant of the glyph in the math font's `MATH` table whose height
    /// reaches twice the larger of the content's ink above and below the math axis, less
    /// `params::MATH_DELIMITER_SHORTFALL`, or the parts of the glyph's assembly stacked for that
    /// height when no variant reaches it, with the middle of its ink on the axis; the line gives
    /// it the room of its ink, with the math font's `MathLeading` above it.
    ///
    /// - class: undocumented
    /// - status: measured
    Variant,
}
quirk!(GrownDelimiters: BaseGlyph, Variant);

/// The vertical variant of its glyph that an n-ary operator of an equation (`m:nary`) with
/// `m:grow` on draws for its element (`m:e`), from the variant that a display draws without
/// growth on in a display. The element's need is twice the larger of its ink above and below
/// the math axis at the operator's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NaryGrowth {
    /// The first variant whose ink on the operator's baseline covers the element's ink, within
    /// the font's `LowerLimitGapMin` below it and `UpperLimitGapMin` above it. This is
    /// F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Cover,
    /// The first variant whose height reaches `params::MATH_NARY_GROWTH_SHARE` of the element's
    /// need.
    ///
    /// - class: undocumented
    /// - status: measured
    AxisShare,
}
quirk!(NaryGrowth: Cover, AxisShare);

/// The room that the line of an inline equation or a display gives a run in a superscript or a
/// subscript (`m:sup`, `m:sub`) outside a stacked fraction, in a font with a `MATH` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptRoom {
    /// The room of the run's font lines on the line's baseline: the rise or drop of the script
    /// does not size the line. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    FontLines,
    /// The room of the run's font lines on the line's baseline, and also the room of the ink of
    /// its glyphs as drawn, raised or lowered with the script, with the math font's
    /// `MathLeading` at the equation's size above it, as the parts of an inline fraction take.
    ///
    /// - class: undocumented
    /// - status: measured
    Ink,
}
quirk!(ScriptRoom: FontLines, Ink);

/// The size of an inline VML object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(feature = "development"),
    expect(
        clippy::enum_variant_names,
        reason = "the variants keep the names that the profiles give them"
    )
)]
pub enum VmlObjectSize {
    /// An inline VML object takes the size of its CSS style. How Word fits an object that is
    /// too large for its page is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    TakesStyleSize,
    /// An outlined inline VML rectangle with an anchor lock takes room in 96 dpi steps on
    /// a line without text, and its box is placed from that room's bottom.
    ///
    /// - class: undocumented
    /// - status: measured
    TakesAnchorStrokeRoom,
    /// Each outlined inline VML rectangle, oval and rounded rectangle without a text box, with
    /// or without an anchor lock, takes the room of its outline in 96 dpi steps across and down,
    /// on lines with or without text, and its box stands that room's half outline right of and
    /// below the room's top left corner; on a line without text it is placed from the room's
    /// bottom as under `TakesAnchorStrokeRoom`.
    ///
    /// - class: undocumented
    /// - status: measured
    TakesStrokeRoom,
}
quirk!(VmlObjectSize: TakesStyleSize, TakesAnchorStrokeRoom, TakesStrokeRoom);

/// Where a single line on a section's line grid lies in the steps that it fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridSingleLine {
    /// The line's exact ascent and descent give its height, and its text lies in the middle of
    /// the steps that hold that height.
    ///
    /// - class: undocumented
    /// - status: fitted
    Middle,
    /// The line fills the steps that hold its height. The top of its steps and their height
    /// each take the nearest dot, from a pitch held in binary fixed-point points cut toward
    /// zero: a half goes down the page where those points hold the pitch exactly, else up. Its
    /// ascent and descent each round to the device's dots on their own, and its baseline lies
    /// the rounded ascent plus half of what the rounded height adds to them, a half away from
    /// zero, below the top's dot.
    ///
    /// - class: undocumented
    /// - status: fitted
    PartsRounded,
}
quirk!(GridSingleLine: Middle, PartsRounded);

/// Where a line of automatic spacing other than single spacing on a section's line grid lies in
/// the steps that it fills, the multiple of the pitch or the steps that its single line needs,
/// whichever are more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridMultipleLine {
    /// Its single line lies in the middle of its steps: the baseline lies its ascent, rounded to
    /// the device, plus half of what the steps add to its exact ascent and descent, below its
    /// exact top, and the page rounds that place once. The variant follows from the rule of a
    /// line in the middle of its steps on a line grid.
    ///
    /// - class: undocumented
    /// - status: derived
    Middle,
    /// On a line that its paragraph's space after does not follow, as a single line of
    /// `GridSingleLine::PartsRounded`: the top of its steps and their height each take the
    /// nearest dot, its ascent and descent each round to the device's dots on their own, and
    /// its baseline lies the rounded ascent plus half of what the rounded height adds to them, a
    /// half away from zero, below the top's dot. A line that the space after follows lies as in
    /// `Middle`.
    ///
    /// - class: undocumented
    /// - status: measured
    PartsRounded,
}
quirk!(GridMultipleLine: Middle, PartsRounded);

/// Which dot the top of the steps of a line on a section's line grid takes, for a line that
/// lies in its steps with its ascent and descent rounded apart (`GridSingleLine::PartsRounded`
/// and `GridMultipleLine::PartsRounded`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridStepsTop {
    /// The nearest dot of its exact place, from a pitch held in binary fixed-point points cut
    /// toward zero: a half goes down the page where those points hold the pitch exactly, else
    /// up, whatever rests the cursor carries. The variant follows from the rule of a single line
    /// in its steps.
    ///
    /// - class: undocumented
    /// - status: derived
    PitchTies,
    /// Where the cursor has a twips rest, the top of the line's box, above its paragraph's own
    /// space before, takes the dot nearest to the sum that the device adds down the page in
    /// whole parts of a point: the top margin and each length of whole twips and each line of
    /// whole steps above, with the cursor's height rest, and in a table cell the move of the
    /// cell's text for its vertical alignment; a sum that lies exactly half a dot past a whole
    /// dot goes down the page. Below that dot, a single line's baseline lies at the nearest dot
    /// of the space before, as the nearest whole part of a point, plus the line's exact place in
    /// its steps, a half down the page. That place is the line's place in whole dots plus a part
    /// of a dot: the line's single height centered in the steps, entered in whole parts of a
    /// point rounded down, gives a top and a bottom, and where the line's whole dots, from the
    /// nearest dot of that top, end an even number of dots from the first whole dot at or below
    /// that bottom, the part by which the centered place lies past its nearest dot, and where an
    /// odd number, the part by which the steps lie past their whole dots. Another line's steps
    /// start the space before below that dot, in whole dots, a half up the page. Where the
    /// cursor has none, as `PitchTies`. A single line lies no lower than its place from the
    /// bottom of its steps, their exact height less its whole dots below its baseline: at the
    /// nearest dot of its exact place plus the part by which that bottom place lies past its
    /// place in whole dots from the top, a half down the page, and below a space before at the
    /// dot of its box top plus the nearest dot of the space and the lower of the two parts.
    ///
    /// - class: undocumented
    /// - status: measured
    FixedPointSum,
}
quirk!(GridStepsTop: PitchTies, FixedPointSum);

/// What the part of an inline object above the baseline counts against in its line, for an
/// object of a run that is not raised: its height, less the lowering of a lowered run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectAscent {
    /// The single line of the line's text: the line grows only where the part is taller than
    /// the single line. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    SingleLine,
    /// The ascent of the line's text: where the part is taller than the ascent, the baseline
    /// lies that part below the line's top, and the line grows by the difference above it,
    /// unscaled in automatic multiple spacing above single spacing.
    ///
    /// - class: undocumented
    /// - status: derived
    Ascent,
}
quirk!(ObjectAscent: SingleLine, Ascent);

/// How far below its line's top the baseline of a line of automatic spacing lies whose tallest
/// item is an inline picture of a lowered run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoweredPictureAscent {
    /// The picture's height less the lowering, the exact distance from the picture's top to the
    /// baseline, rounded with the line's top. This keeps F-Office's reading rather than
    /// asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// The picture's height rounded up to whole dots of the device, less the lowering rounded
    /// to the nearest dot, a half to the deeper one, below the dot of the line's top.
    ///
    /// - class: undocumented
    /// - status: measured
    WholeDots,
}
quirk!(LoweredPictureAscent: Exact, WholeDots);

/// Whether an inline object alone on its line and taller than its font line, whose run draws an
/// underline below it, keeps room below the baseline for that underline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnderlinedObjectRoom {
    /// None: the object's bottom sits on the baseline and the line ends there, whatever the
    /// underline. This is F-Office's layout before the rule.
    ///
    /// - class: undocumented
    /// - status: derived
    None,
    /// The object run's font descent, below the baseline, so that the line and the body below it
    /// stand that much lower, whatever the kind of underline. An object with no underline, a
    /// short object and a line that holds text keep their room.
    ///
    /// - class: undocumented
    /// - status: measured
    FontDescent,
}
quirk!(UnderlinedObjectRoom: None, FontDescent);

/// Which single line sizes an inline object's line and scales automatic multiple spacing above
/// single spacing on a line with inline objects: the paragraph mark's (or text's alone), or the
/// inline objects' own runs. They differ when an inline object's run is in another font or size
/// than the paragraph mark or surrounding text — as a logo run in a styled title, a wrapped
/// inline rule under a larger heading mark, or a short object in a larger run beside smaller text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectLineMultiple {
    /// The paragraph mark's single line sizes object-alone lines and scales multiple spacing
    /// below tall objects alone; an inline object's run does not expand a text line. This is
    /// F-Office's layout before the rule and matches Word in compatibility modes 14 and below.
    ///
    /// - class: undocumented
    /// - status: derived
    Mark,
    /// From compatibility mode 15, the inline objects' own run faces size object-alone lines
    /// (replacing the paragraph mark or line break), scale multiple spacing above single spacing
    /// below tall objects alone, and expand a text line's single line when an object run's single
    /// line exceeds the text's while keeping the text's descent below the baseline. Where the
    /// object run matches the mark or is no taller than the text, nothing changes.
    ///
    /// - class: undocumented
    /// - status: measured
    ObjectRun,
}
quirk!(ObjectLineMultiple: Mark, ObjectRun);

/// How a horizontal rule, an inline VML rectangle with `o:hr`, is laid out and drawn: as the
/// inline shape that its style writes, or on a line of its own at its share of the width
/// between its paragraph's indents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HorizontalRuleRoom {
    /// The rule is an inline shape of the size that its style writes, at its place in its line,
    /// with its fill and line. This is F-Office's layout before the rule.
    ///
    /// - class: undocumented
    /// - status: derived
    AsWritten,
    /// The rule takes its share (`o:hrpct`, the whole without it) of the width between its
    /// paragraph's indents in the page's column, or its written width with `o:hrpct="0"`, in
    /// whole dots, placed by `o:hralign` in its room on a line of its own, with its height and
    /// a margin above and below it on its line and its bottom the margin above the line's
    /// bottom; a standard rule paints an engraved edge, and no cell clip cuts the rule. Below
    /// compatibility mode 15 the paragraph mark sizes the rule's line only when it stands on it.
    ///
    /// - class: undocumented
    /// - status: measured
    OwnLine,
}
quirk!(HorizontalRuleRoom: AsWritten, OwnLine);

/// What automatic multiple spacing above single spacing does with the room that runs raised or
/// lowered by `w:position` add to a line's single line: how much taller the line's single line
/// is with the runs' shifts than without them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaisedRunSpacing {
    /// The spacing scales the room with the single line. This is F-Office's layout before the
    /// rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Scaled,
    /// The spacing scales the single line without the shifts, and the room comes once,
    /// unscaled, as a list label's rise does: a raised run's above the text, a lowered run's
    /// below it, with the baseline at the line's ascent.
    ///
    /// - class: undocumented
    /// - status: derived
    Once,
}
quirk!(RaisedRunSpacing: Scaled, Once);

/// What automatic multiple spacing above single spacing does with a line's face room: how much
/// taller the box of the largest ascent and the largest descent of the line's text is than the
/// largest single line of one of its faces, as where one font has the larger ascent and another
/// the larger descent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceRoomSpacing {
    /// The spacing scales the whole box. This is F-Office's layout before the rule of the
    /// other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Scaled,
    /// The spacing scales the largest single line of one face, and the room comes once,
    /// unscaled, as a list label's rise does, with the baseline at the line's ascent.
    ///
    /// - class: undocumented
    /// - status: measured
    Once,
}
quirk!(FaceRoomSpacing: Scaled, Once);

/// Which face of a paragraph mark sizes the lines that the mark sizes: the line of an empty
/// paragraph, and a last line of only spaces and tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkFace {
    /// The mark's ASCII face, at `w:sz`, whatever the mark sets. This is F-Office's layout
    /// before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Ascii,
    /// The mark's or manual line break's complex script face, at `w:szCs`, when its properties
    /// have complex formatting (`w:rtl` or `w:cs`); else, in a right-to-left (`w:bidi`)
    /// paragraph, the ASCII font at `w:szCs` (defaulting to the default font size when `w:szCs`
    /// is absent); else the ASCII face at `w:sz`.
    ///
    /// - class: undocumented
    /// - status: measured
    ComplexFormatting,
}
quirk!(MarkFace: Ascii, ComplexFormatting);

/// Where a line goes that has no room beside a tight or through wrap (`wp:wrapTight`,
/// `wp:wrapThrough`, and a VML `w10:wrap` of those types). Beside a square wrap the line goes
/// to the bottom of the box with its distance below on every target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockedLines {
    /// To the bottom of the drawing's box with the wrap's distance below it, or of the
    /// polygon's bounds when they reach lower, as beside a square wrap. This is F-Office's
    /// layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    BelowBox,
    /// Down from the line's own top, one step at a time, until the line no longer meets the
    /// bounds of the wrap's polygon with the wrap distances. The step is the line's single line
    /// under multiple spacing, and its height under single, exact and at-least spacing.
    ///
    /// - class: undocumented
    /// - status: derived
    LineSteps,
}
quirk!(BlockedLines: BelowBox, LineSteps);

/// The height of a drawing that the band of its wrap takes below the drawing's top: the band of
/// top and bottom wrap, and the box of square wrap that a line without room beside it goes
/// below. The drawing itself keeps its exact height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandHeight {
    /// The drawing's exact height. This is F-Office's layout before the rule of the other
    /// variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// The drawing's height cut toward zero to whole twips, as the offset of its place is.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeTwips,
}
quirk!(BandHeight: Exact, WholeTwips);

/// Where a floating table placed from the page or from the margin (`w:tblpPr` with
/// `w:vertAnchor` page or margin, and no alignment down) lies: its top below its anchor. A table
/// placed from the text keeps its offset on every variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingTableTop {
    /// At its offset (`w:tblpY`) below its anchor. This is F-Office's layout before the rule of
    /// the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AtOffset,
    /// One twip above its offset below its anchor.
    ///
    /// - class: undocumented
    /// - status: derived
    TwipHigher,
}
quirk!(FloatingTableTop: AtOffset, TwipHigher);

/// Where a floating table with an offset across (`w:tblpPr` with `w:tblpX` and no alignment
/// across) lies: its cells right of its anchor. A table aligned across, or placed without an
/// offset across, keeps its place on every variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingTableLeft {
    /// At its offset (`w:tblpX`) right of its anchor. This is F-Office's layout before the rule
    /// of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AtOffset,
    /// One twip left of its offset right of its anchor.
    ///
    /// - class: undocumented
    /// - status: derived
    TwipLeft,
}
quirk!(FloatingTableLeft: AtOffset, TwipLeft);

/// Where a frame with an offset across (`w:framePr` with `w:x` and no `w:xAlign`) lies: its
/// text right of its anchor. A frame aligned across, or placed without an offset across, keeps
/// its place on every variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameLeft {
    /// At its offset (`w:x`) right of its anchor. This is F-Office's layout before the rule of
    /// the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AtOffset,
    /// One twip left of its offset right of its anchor.
    ///
    /// - class: undocumented
    /// - status: derived
    TwipLeft,
}
quirk!(FrameLeft: AtOffset, TwipLeft);

/// How far down the box of the last paragraph of a frame (`w:framePr`) with a height, exact or
/// at least, reaches when the frame's paragraphs end above the frame's bottom: the box's bottom
/// line, its side lines and its fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameLastBox {
    /// To the paragraph's end below its last line, as a paragraph's box anywhere else. This is
    /// F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    ToLastLine,
    /// Down to the frame's bottom: the bottom line lies inside the frame on its bottom, and the
    /// side lines and the fill reach down to it. Word also keeps the shadow of the bottom line
    /// (`w:shadow`) inside the frame and lets the fill meet that of a shaded paragraph above over
    /// the space after it, as in a text box ([`TextBoxLastBox`]); F-Office draws neither in a
    /// frame.
    ///
    /// - class: undocumented
    /// - status: measured
    ToFrameBottom,
}
quirk!(FrameLastBox: ToLastLine, ToFrameBottom);

/// How far down the box of the last paragraph of a text box reaches when the text ends above the
/// bottom of the box's text area: the paragraph's bottom line, its side lines and its fill. A
/// text box whose last block is a table, and the text of a SmartArt shape, have no such box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextBoxLastBox {
    /// To the paragraph's end below its last line, as a paragraph's box anywhere else. Not yet
    /// measured on the targets that take it.
    ///
    /// - class: undocumented
    /// - status: unknown
    Unknown,
    /// Down to the bottom of the text area, inside the bottom inset, where the bottom line lies.
    /// The text anchor moves the box down with the text, so that in a box whose text lies at its
    /// middle or its bottom the bottom line goes past the text area, which cuts the box. Where the
    /// text area does not hold the space after the paragraph, and in a box that fits its text
    /// (`a:spAutoFit`) before compatibility mode 15, the box ends below the last line; in such a
    /// box from mode 15 it covers the space after. The measured boxes are DrawingML and VML boxes, alone, in groups, turned, and
    /// with text turned in them.
    ///
    /// - class: undocumented
    /// - status: measured
    ToAreaBottom,
}
quirk!(TextBoxLastBox: Unknown, ToAreaBottom);

/// Where a frame placed from the page or from the margin (`w:framePr` with `w:vAnchor` page or
/// margin, and no `w:yAlign`) lies down the page: its top below its anchor. A frame placed from
/// the text, or aligned down, keeps its place on every variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameTop {
    /// At its offset (`w:y`) below its anchor. This is F-Office's layout before the rule of the
    /// other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AtOffset,
    /// One twip above its offset below its anchor.
    ///
    /// - class: undocumented
    /// - status: measured
    TwipHigher,
}
quirk!(FrameTop: AtOffset, TwipHigher);

/// Where the last line of a frame with a height (`w:framePr` with `w:h`, exactly or at least as
/// tall) sits, when the frame's lines all lie outside tables in single spacing, or in at-least
/// spacing whose minimum is at most their single height, without space before or after, and room
/// lies between the last line's exact bottom and the frame's top plus
/// `w:h`. A frame as tall as its content, and a frame whose lines are taller than `w:h`, keep
/// every line at the place of its spacing on every variant, and so do the lines above the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameLastLine {
    /// The place of its spacing, as every other line. This is F-Office's layout before the rule
    /// of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Spaced,
    /// As the last line of a DrawingML text box under [`BoxLastLine::RoomBelow`], with the room
    /// running to the frame's top plus `w:h`: below its rounded top by the larger of
    /// its exact ascent, rounded, and its bottom less its rounded descent, where its bottom lies
    /// the rounded sum of its exact height and the room below it, less that room rounded, below
    /// its top. A line that this puts lower than its spacing does moves only where the frame's
    /// top plus `w:h`, rounded to the nearest dot, lies at least a dot below the line's bottom on
    /// the dots: its rounded top plus its rounded height where that height rounds down, else its
    /// exact bottom rounded. With less room it keeps the place of its spacing. A line that this
    /// puts higher moves.
    ///
    /// - class: undocumented
    /// - status: derived
    RoomOnDots,
}
quirk!(FrameLastLine: Spaced, RoomOnDots);

/// Whether the top of a frame (`w:framePr`) starts the cursor's twips rest, the part by which
/// the target adds lengths of whole twips past their exact sum (`TwipLengthUnit`), so that a
/// line of the frame whose place lies exactly on half a dot takes the dot on the side of the
/// rest of the frame's top. A frame whose top lies at no whole twips from the page's top starts
/// none on every variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameTwips {
    /// Starts none: a line of the frame on half a dot takes the dot that a place without a rest
    /// takes. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Unstarted,
    /// Starts the rest of the top's length from the page's top, as the body's top at the top
    /// margin does; lines whose heights are whole 1/4,096 pt keep it.
    ///
    /// - class: undocumented
    /// - status: measured
    FromTop,
}
quirk!(FrameTwips: Unstarted, FromTop);

/// Whether the header distance starts the cursor's twips rest in a header, the part by which the
/// target adds lengths of whole twips past their exact sum (`TwipLengthUnit`), and whether the
/// body below a header that reaches past the top margin goes on with the rest at the header's
/// end, so that a line exactly on half a dot, in the header or below it, takes the dot on the
/// side of that rest. A body at the top margin starts the rest of the margin on every variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderTwips {
    /// Starts none: a line of a header, and a line of the body below a header that reaches past
    /// the top margin, on half a dot take the dot that a place without a rest takes. This is
    /// F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Unstarted,
    /// Starts the rest of the header distance, a length of whole twips from the page's top, at
    /// the header's top, as the body's top at the top margin does; lines whose heights are whole
    /// twips or whole 1/4,096 pt keep it, and the body below a header that reaches past the top
    /// margin starts with the rest at the header's end and the rest of the space after the
    /// header's last paragraph.
    ///
    /// - class: undocumented
    /// - status: derived
    FromDistance,
}
quirk!(HeaderTwips: Unstarted, FromDistance);

/// How far inside the horizontal edges of a DrawingML text box's outline its text keeps its left
/// and right insets: half the outline's width. The bottom inset keeps the exact half on every
/// variant, the top inset takes the half that [`BoxTextTop`] says, and a VML text box keeps its
/// insets as [`VmlBoxOutline`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxOutlineLeft {
    /// The exact half of the outline's width. This is F-Office's layout before the rule of the
    /// other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    ExactHalf,
    /// Half the outline's width rounded to the nearest whole twip, an exact half twip down, on
    /// both horizontal edges: a line of 15 twips keeps the text 7 twips inside both the left and
    /// right edges, and one of 9.6 twips 5 twips.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeTwipsHalf,
}
quirk!(BoxOutlineLeft: ExactHalf, WholeTwipsHalf);

/// Where the text of a DrawingML text box starts below the box's top: below the top inset and
/// half the outline's width, counted from the box's top. The box's outline and fill stay at its
/// exact top on every variant, and a VML text box and a SmartArt box keep the exact top and
/// half outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxTextTop {
    /// The box's exact top and the exact half of the outline's width. This is F-Office's layout
    /// before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    ExactTop,
    /// The box's top rounded to the nearest whole twip, and half the outline's width rounded to
    /// the nearest whole twip, an exact half twip down, as at the left edge
    /// ([`BoxOutlineLeft::WholeTwipsHalf`]): a box whose top lies 0.6 of a twip past a whole
    /// twip starts its text from the next whole twip, an outline of 0.48 pt, 9.6 twips, keeps
    /// the text 5 twips below the top edge, and one of 15 twips 7 twips.
    ///
    /// - class: undocumented
    /// - status: derived
    NearestTwipTop,
}
quirk!(BoxTextTop: ExactTop, NearestTwipTop);

/// Where the last line of a DrawingML text box's text sits, when the box lies outside drawing
/// groups, its text starts at the box's top, does not fit the box to it, holds no table and only
/// lines of single spacing, or of at-least spacing whose minimum is at most their single height,
/// without space before or after, and ends in a line with room below it. The other lines, and the last line of a VML text box, a SmartArt
/// box or a box whose text moves for its anchor, keep the place of their spacing on every
/// variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxLastLine {
    /// The place of its spacing, as every other line. This is F-Office's layout before the rule
    /// of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Spaced,
    /// Below its rounded top by the larger of its exact ascent, rounded, and its bottom less its
    /// rounded descent. Its bottom lies below its top by the rounded sum of its exact height
    /// and the room below it, less that room rounded, and the room runs to the box's text top
    /// with the box's height cut to whole twips, less the bottom inset: a line of Calibri 14 pt
    /// whose room below it ends a third of a dot past a whole dot sits one dot lower than its
    /// spacing puts it. This holds for a line whose height rounds up to whole dots too, which
    /// its spacing puts from its rounded exact bottom.
    ///
    /// - class: undocumented
    /// - status: derived
    RoomBelow,
}
quirk!(BoxLastLine: Spaced, RoomBelow);

/// How a drawing's place or size that a share of an area of the page gives
/// (`wp14:pctPosHOffset`, `wp14:pctPosVOffset`, `wp14:pctWidth` or `wp14:pctHeight`) takes that
/// share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AreaShare {
    /// The share as written. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AsWritten,
    /// The share cut toward zero to whole tenths of a percent: a share of 12.628% takes 12.6%
    /// of its area, and one of -10.257% takes -10.2%.
    ///
    /// - class: undocumented
    /// - status: measured
    WholeTenths,
}
quirk!(AreaShare: AsWritten, WholeTenths);

/// Which floating drawings, in compatibility modes below 15, lie the top of their effect extent
/// (`wp:effectExtent`, or a VML shadow's room) below the place that an offset down gives them,
/// when they are aligned across (`wp:align`, or `mso-position-horizontal`) and not aligned down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignedEffectTop {
    /// Only a VML shape with an active shadow (`v:shadow`). This is F-Office's layout before the
    /// rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    VmlShadows,
    /// Every floating drawing, DrawingML shapes and pictures with the file's own effect extent
    /// among them.
    ///
    /// - class: undocumented
    /// - status: measured
    AllDrawings,
}
quirk!(AlignedEffectTop: VmlShadows, AllDrawings);

/// The box that an alignment of a floating VML drawing (`mso-position-horizontal` or
/// `mso-position-vertical` of a `v:shape`, a `v:rect` or another VML shape, with or without a
/// picture) aligns on each axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmlAlignedBox {
    /// The drawing's box with its effect extents: a picture by its width and height, and a shape
    /// by its effect extents. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Side,
    /// On each axis, its pixel box: the drawing's width or height in the nearest whole pixel of
    /// 96 dpi, a half up, when that is larger than the width or height, and at least the effect
    /// extents. The drawing lies at the box's left and top, at its own size: a centered drawing
    /// gives the room around the box to both sides, and an end-aligned one ends its box at the
    /// end of its area.
    ///
    /// - class: undocumented
    /// - status: measured
    PixelBox,
}
quirk!(VmlAlignedBox: Side, PixelBox);

/// The width or the height of a drawing that a share of an area of the page gives
/// (`wp14:pctWidth` or `wp14:pctHeight`), from the share's part of the area, as [`AreaShare`]
/// takes the share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareSize {
    /// The share's part of the area. This is F-Office's layout before the rule of the other
    /// variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// The share's part of the area rounded to the nearest whole twip: 10.7% of a page 12,240
    /// twips wide, 1,309.68 twips, is 1,310 twips wide.
    ///
    /// - class: undocumented
    /// - status: measured
    NearestTwip,
}
quirk!(ShareSize: Exact, NearestTwip);

/// Where the baseline of a line of automatic spacing below single spacing sits in the text of a
/// SmartArt graphic's shape (its saved drawing's `dsp:txBody`), such as the 90% line spacing of
/// most SmartArt text. The line's height is the spacing's share of its single line on every
/// variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmartArtLowSpacing {
    /// As in Word's own text: the spacing scales the line's ascent as it scales the line, so
    /// that the line loses height above and below its baseline in the ratio of its ascent and
    /// descent. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    ScaledAscent,
    /// The line keeps its text's full descent below its baseline, and loses all of its height
    /// above it: a line of Calibri 10 pt at 90% has its baseline a tenth of its descent, 0.27
    /// pt, higher than the spacing of Word's own text puts it.
    ///
    /// - class: undocumented
    /// - status: derived
    FullDescent,
}
quirk!(SmartArtLowSpacing: ScaledAscent, FullDescent);

/// Where a VML text box with an outline keeps its insets: from the outline's middle, or inside
/// the outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmlBoxOutline {
    /// From the outline's middle. This is F-Office's layout before the rule of the other
    /// variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Middle,
    /// Inside the outline: the left and top insets move in by half the outline's width rounded
    /// up to whole twips, and the right and bottom insets by the rest of its width, so that the
    /// text area loses the whole outline. A line of 15 twips moves the text 8 twips right and
    /// down and narrows it by 15 twips.
    ///
    /// - class: undocumented
    /// - status: derived
    InsideRoundedHalf,
}
quirk!(VmlBoxOutline: Middle, InsideRoundedHalf);

/// How wide a frame without a width (`w:framePr` without `w:w`) of one line is: the frame that
/// fits its line. A frame with a width, and a frame of more than one line, which is as wide as
/// its area, keep their widths on every variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameFittedWidth {
    /// As wide as its line. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Line,
    /// About half a twip wider than its line at its nominal size, by `FRAME_FITTED_ROOM`, so
    /// that a frame aligned right lies that much further left and a centered frame half of it.
    ///
    /// - class: undocumented
    /// - status: derived
    HalfTwipWider,
}
quirk!(FrameFittedWidth: Line, HalfTwipWider);

/// Whether the descent of a list label counts in its line's descent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListLabelDescent {
    /// The descent of a list label stays out of its line's descent, unless the line holds
    /// nothing else. Why the label's descent does not count is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    LeftOutOfLine,
    /// The descent of a list label counts in its line's descent as the text's does, and on a
    /// line that holds nothing else, with the paragraph mark's, as the rule of the line height
    /// for the other pieces of a line gives. No target chooses it.
    ///
    /// - class: undocumented
    /// - status: derived
    Counted,
}
quirk!(ListLabelDescent: LeftOutOfLine, Counted);

/// How multiple line spacing treats the part by which a list label rises above the paragraph
/// mark's ascent on a line that holds nothing but the label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelAloneRise {
    /// It comes on top of the line unscaled, as a list label's rise above the text does on a
    /// line with text. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Unscaled,
    /// The spacing scales it with the rest of the line, as if the label were the line's text.
    ///
    /// - class: undocumented
    /// - status: measured
    Scaled,
}
quirk!(LabelAloneRise: Unscaled, Scaled);

/// Whether a page of a section with vertical alignment is aligned when it holds footnotes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignmentWithNotes {
    /// Every page of a section with vertical alignment is aligned, also one that holds
    /// footnotes: its body moves down into the room above the footnotes (ECMA-376 Part 1,
    /// 17.6.23).
    ///
    /// - class: specification
    /// - status: specified
    AlignsPage,
    /// A page that holds footnotes keeps its body at the top margin; the other pages of the
    /// section are aligned.
    ///
    /// - class: undocumented
    /// - status: measured
    TopWithNotes,
}
quirk!(AlignmentWithNotes: AlignsPage, TopWithNotes);

/// What the characters that F-Office takes as invisible do: the zero width space, joiners and
/// marks, the bidirectional controls, the word joiner and the invisible operators, the
/// variation selectors and the byte order mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvisibleCharacters {
    /// Every one of them takes no room, draws nothing and does not size its line.
    ///
    /// - class: undocumented
    /// - status: unknown
    TakeNoRoom,
    /// The format characters (U+200B to U+200F, U+202A to U+202E and U+FEFF) take no room,
    /// draw nothing and do not size their line. The word joiner and the invisible operators
    /// (U+2060 to U+2064) are drawn as any character: their font's glyph with its advance. A
    /// variation selector (U+FE00 to U+FE0F) joins the character before it in its paragraph,
    /// takes no room and draws nothing, while its run sizes the line; as the first character
    /// of its paragraph it is drawn as its font's missing glyph with that glyph's advance.
    /// Text of an equation leaves every one of them out, under both variants.
    ///
    /// - class: undocumented
    /// - status: measured
    OperatorsDrawnSelectorsJoined,
}
quirk!(InvisibleCharacters: TakeNoRoom, OperatorsDrawnSelectorsJoined);

/// How far a bold that Word makes itself, for a font family without a bold face, widens each
/// glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntheticBoldWidth {
    /// Each glyph except a space widens by a fiftieth of the font size: the variant follows
    /// from the fitted parameter `params::SYNTHETIC_BOLD_PARTS`.
    ///
    /// - class: undocumented
    /// - status: derived
    WidensByFiftieth,
    /// Each glyph keeps the width of the regular face.
    ///
    /// - class: undocumented
    /// - status: measured
    KeepsWidths,
    /// Each glyph keeps the regular face's advance, and line breaking, the edge check and the
    /// segment rule count one font unit of the face more in the exact advance of each glyph,
    /// spaces too: the font size divided by the face's units per em. The edge check moves such
    /// a glyph one dot right when its right edge ends one dot less than the limit short of its
    /// exact edge, or more.
    ///
    /// - class: undocumented
    /// - status: unknown
    CountsAFontUnit,
}
quirk!(SyntheticBoldWidth: WidensByFiftieth, KeepsWidths, CountsAFontUnit);

/// Which width in whole thousandths of an em the PDF writer writes for a glyph, from which its
/// steps inside a text object start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrittenWidths {
    /// The writer writes the font's advance in thousandths of an em, a half rounded up. The
    /// variant follows from the rule of the written widths.
    ///
    /// - class: undocumented
    /// - status: derived
    RoundsAdvance,
    /// The writer writes the glyph's advance at 1000 pixels per em, one pixel to the thousandth
    /// of an em, as bi-level rendering with the font's TrueType instructions gives it: the
    /// linear advance where the font says that the advance scales linearly, else the hinted
    /// one. A font that F-Office cannot hint keeps the rounding of its advance. The variant
    /// follows from the font's instructions and the rule of the written widths.
    ///
    /// - class: undocumented
    /// - status: derived
    HintedAdvanceAt1000,
}
quirk!(WrittenWidths: RoundsAdvance, HintedAdvanceAt1000);

/// The line that a document's own Helvetica lays out with, where the document names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelveticaLine {
    /// A line of 1.2 em, 0.970 em above the baseline and 0.230 em below it, also over the
    /// caller's own file of Helvetica. The variant follows from Word's line of Helvetica in
    /// the target's font environment.
    ///
    /// - class: undocumented
    /// - status: derived
    TwelveTenthsEm,
    /// The line of the face that draws Helvetica, as for any font. The target draws Helvetica
    /// with Arial, and its faces of Helvetica carry Arial's metrics. The variant follows from
    /// those faces and the line height rule.
    ///
    /// - class: undocumented
    /// - status: derived
    TakesFaceLine,
}
quirk!(HelveticaLine: TwelveTenthsEm, TakesFaceLine);

/// What the target draws of an object that lies wholly outside its page: a floating drawing,
/// such as a text box, or a table cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffPageObjects {
    /// The object is drawn where the layout puts it, off the page, and its text is in the
    /// PDF, as for any object.
    ///
    /// - class: specification
    /// - status: specified
    Drawn,
    /// The object is left out: the page shows nothing of it, and its text is not in the PDF.
    /// The layout still counts it, so a cell left out keeps its row's height. An object that
    /// reaches into the page is drawn, also its text that lies beyond the page's sides, but
    /// of a text box, the lines that start at or below the page's bottom are left out, and all
    /// its lines when its text area, the box inside its insets, ends at or above the page's
    /// top.
    ///
    /// - class: undocumented
    /// - status: measured
    LeftOut,
}
quirk!(OffPageObjects: Drawn, LeftOut);

/// The page of a document whose body has no section properties at all: no `w:sectPr` in the
/// body or in a paragraph. The target then takes the page of its own default template. A
/// `w:sectPr` that gives no page size, even an empty one, gets the page of a section that says
/// nothing on every target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageWithoutSection {
    /// The page of a section that says nothing: US Letter (`DEFAULT_PAGE_SIZE`) with margins
    /// of one inch (`DEFAULT_MARGIN`).
    ///
    /// - class: undocumented
    /// - status: derived
    Letter,
    /// An A4 page (`A4_PAGE_SIZE`) with margins of one inch (`DEFAULT_MARGIN`).
    ///
    /// - class: undocumented
    /// - status: measured
    A4,
}
quirk!(PageWithoutSection: Letter, A4);

/// The page that the target prints for a section whose page width or height is below its
/// smallest page side, such as a side of 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmallPageSides {
    /// Each page side as the section gives it. A side of 0 or less leaves the page with no size,
    /// and the PDF has no such page. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    AsWritten,
    /// A page side below `SMALLEST_PAGE_SIDE` (0.1 in) is printed and laid out at that side, also
    /// a side of 0; a side at or above it stays as the section gives it. The margins stay as
    /// they are, also where they leave the text no room.
    ///
    /// - class: undocumented
    /// - status: measured
    Raised,
}
quirk!(SmallPageSides: AsWritten, Raised);

/// The theme of the target's own default template. A document without a theme part takes its
/// Latin fonts for its theme font references, among them the minor font that the template's run
/// defaults name when the document has no `w:rPrDefault`, and its color scheme for its theme
/// colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateTheme {
    /// The Office theme since 2023: Aptos for the minor (body) font, Aptos Display for the major
    /// (heading) font, and the colors of `OFFICE_2023_THEME_COLORS`, the fonts and colors of that
    /// theme's own theme part.
    ///
    /// - class: undocumented
    /// - status: derived
    Office2023,
    /// The Office theme of 2013 to 2022: Calibri for the minor (body) font, Calibri Light for
    /// the major (heading) font, and the colors of `OFFICE_2013_THEME_COLORS`.
    ///
    /// - class: undocumented
    /// - status: measured
    Office2013,
}
quirk!(TemplateTheme: Office2023, Office2013);

/// What the target does with a document whose settings ask it to update the styles from the
/// template (`w:linkStyles`) and name no attached template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkedStyles {
    /// The default paragraph style is that of the target's own template, with each of the
    /// template's defaults that differs from the document's default. The document defaults
    /// and the other styles stay the document's.
    ///
    /// - class: undocumented
    /// - status: measured
    Template,
    /// The styles stay the document's.
    ///
    /// - class: undocumented
    /// - status: measured
    Document,
}
quirk!(LinkedStyles: Template, Document);

/// Which style a paragraph takes whose `w:pStyle` names a style ID that is not a paragraph
/// style of the styles part: a character, table or numbering style, or an ID that the part
/// does not define.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParagraphStyleReference {
    /// The paragraph takes the chain of the style that the ID names, whatever its kind; an ID
    /// that the part does not define adds nothing, so the paragraph has the document defaults.
    /// This keeps F-Office's reading rather than asserting a behavior of the targets that
    /// choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    AnyStyle,
    /// The paragraph takes the default paragraph style, as a paragraph without `w:pStyle`
    /// does.
    ///
    /// - class: undocumented
    /// - status: measured
    ParagraphStyle,
}
quirk!(ParagraphStyleReference: AnyStyle, ParagraphStyle);

/// Which properties a run, or a paragraph mark, takes from a `w:rStyle` that names a style ID
/// that is not a character style of the styles part: a paragraph, table or numbering style, or
/// an ID that the part does not define.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStyleReference {
    /// The run takes the run properties of the chain of the style that the ID names, whatever
    /// its kind; an ID that the part does not define adds nothing. This keeps F-Office's reading
    /// rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    AnyStyle,
    /// The run takes nothing from the reference, as a run without `w:rStyle` does.
    ///
    /// - class: undocumented
    /// - status: measured
    CharacterStyle,
}
quirk!(RunStyleReference: AnyStyle, CharacterStyle);

/// The size at which an inline VML shape without a picture, a line or a horizontal rule, with or
/// without an anchor lock, is drawn, and the room that it takes on its line, across and down,
/// from the width and height of its CSS style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineVmlSize {
    /// The shape is drawn at its CSS size and takes that size as its room. This keeps F-Office's
    /// reading rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    AsWritten,
    /// The shape is drawn at its CSS size in the nearest twip, a half up, and takes as its room
    /// the larger of that and its CSS size in the nearest whole pixel of 96 dots an inch
    /// (0.75 pt), a half up. The drawing keeps the room's top left corner.
    ///
    /// - class: undocumented
    /// - status: measured
    PixelRoom,
}
quirk!(InlineVmlSize: AsWritten, PixelRoom);

/// The size at which an inline VML picture is drawn, and the room that it takes on its line,
/// across and down, from the width and height of its CSS style and the natural size of its
/// image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VmlPictureRoom {
    /// The picture is drawn at its CSS size and takes that size as its room. This keeps
    /// F-Office's reading rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    AsWritten,
    /// An axis-aligned picture (upright, half-turned, or flipped; uncropped or cropped) of a PNG,
    /// JPEG, GIF, BMP, or EMF image in a `w:pict`, or in a `w:object` without an `o:OLEObject`,
    /// takes as its room its image's uncropped natural size times a scale in whole thousandths, a
    /// half up, of its CSS size in the nearest twip, across and down, and its PNG, JPEG, GIF, or
    /// BMP image is drawn at that size on the device's dots, each edge then in the nearest twip.
    /// The natural size is the image's pixels at its own density, or at 96 dots an inch when it
    /// has none, or an EMF image's frame, each in the nearest twip, a half up. A picture of
    /// another image, a quarter-turned or tilted picture, and the preview of an embedded object
    /// keep their CSS size.
    ///
    /// - class: undocumented
    /// - status: measured
    NaturalScale,
}
quirk!(VmlPictureRoom: AsWritten, NaturalScale);

/// Where the window of the WMF file of a picture is drawn in the picture's box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WmfForm {
    /// The window fills the picture's box. This keeps F-Office's reading rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    WholeBox,
    /// The file is drawn on whole pixels of the screen of Word's machine. On each side, the
    /// file's own size is its placeable header's bounding box over its units an inch. The file
    /// of a VML picture, inline or floating, or of the preview of an embedded object, holds that
    /// size in whole steps of `WMF_SIZE_STEPS_PER_MILLIMETER`, rounded down, and its window
    /// fills the held size in pixels of the screen rounded to the nearest whole pixel while the
    /// held size fills the box. The file of a DrawingML picture, inline or floating, takes its
    /// own size in pixels as it is, and its window fills that size rounded to the nearest whole
    /// pixel while the size fills the box; the box starts at the bounding box's origin held in
    /// whole steps of `WMF_SIZE_STEPS_PER_MILLIMETER`, rounded to the nearest, a half down, and
    /// the window at the origin's exact place rounded to the nearest whole pixel, unless the file
    /// creates a palette, whose window starts at the box's corner. A file without
    /// a placeable header and one that carries an EMF file fill the box, and so does the file of
    /// a VML picture whose only drawing is one bitmap over its whole window.
    ///
    /// - class: undocumented
    /// - status: measured
    ScreenForm,
}
quirk!(WmfForm: WholeBox, ScreenForm);

/// The size at which the preview of an embedded object, the picture of a `w:object` with an
/// `o:OLEObject` in its line, is drawn, and the room that it takes on its line, across and down,
/// from the width and height of its CSS style and the object's original size (`w:dxaOrig`,
/// `w:dyaOrig`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VmlPreviewRoom {
    /// The preview is drawn at its CSS size and takes that size as its room. This keeps
    /// F-Office's reading rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    AsWritten,
    /// An axis-aligned preview (upright, half-turned, or flipped; uncropped or cropped) whose
    /// object gives its original size takes as its room that size times a scale in whole
    /// thousandths, a half up, of its CSS size in the nearest twip, across and down, and its PNG,
    /// JPEG, GIF, or BMP image is drawn at that size on the device's dots, each edge then in the
    /// nearest twip. A preview without an original size, and one that is quarter-turned or tilted,
    /// keep their CSS size.
    ///
    /// - class: undocumented
    /// - status: measured
    OriginalScale,
}
quirk!(VmlPreviewRoom: AsWritten, OriginalScale);

/// What a floating VML shape of the type 136 with a `v:textpath` (plain text that fills its
/// shape, as Word writes a watermark) draws, and how an alignment of it places it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VmlTextPath {
    /// The reader reads no text path: the shape draws its own look, and an alignment aligns its
    /// box as any shape's. This keeps F-Office's reading rather than asserting a behavior of the
    /// targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    ShapeLook,
    /// The shape draws its string in place of a look: one filled path for each letter, at the
    /// letters' advances without kerning stretched across the box's width, with the em as tall
    /// as the box and the baseline the face's descent above the box's bottom, turned clockwise
    /// about the box's center by the shape's rotation, in the shape's fill color mixed with
    /// white by its opacity in whole steps of `VML_TEXT_PATH_ALPHA_STEPS`. An alignment aligns
    /// the box that holds both the turned letters' box and the shape's box turned by the
    /// nearest whole quarter turn, which swaps its width and height from 45 to 135 and from 225
    /// to 315 degrees; a shape placed by offsets keeps its own box. The letters' box is the box
    /// of their outlines' points, each quadratic curve raised to a cubic one, grown outward to
    /// whole pixels of `VML_TEXT_PATH_PIXELS_PER_INCH` counted from the corner of the shape's
    /// box before its turn.
    ///
    /// - class: undocumented
    /// - status: fitted
    InkAligned,
}
quirk!(VmlTextPath: ShapeLook, InkAligned);

/// The area between the margins from which a floating drawing counts its vertical place, its
/// alignment and its size, when it counts from the margins: a drawing of a header or a footer,
/// or one of the body outside a table cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StoryMarginArea {
    /// The section's own top and bottom margins, whatever the header and the footer reach.
    /// This keeps F-Office's reading rather than asserting a behavior of the targets that
    /// choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    SectionMargins,
    /// The area of the page's body: from below a header that reaches past the top margin, and
    /// up to above a footer that reaches past the bottom margin. A drawing of a header or a
    /// footer without wrapping also ends the area above the footnotes of the page, and one
    /// that wraps the text does not; a drawing of the body ends it above them in both cases.
    ///
    /// - class: undocumented
    /// - status: fitted
    BodyArea,
}
quirk!(StoryMarginArea: SectionMargins, BodyArea);

/// The device width of a glyph in a kerned run (`w:kern` at or below the run's size), in a
/// target that steps glyphs by whole dots (`GridAdvances::RightEdgeSteps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KernedDeviceWidths {
    /// The device width that the glyph has in a run without kerning.
    ///
    /// - class: undocumented
    /// - status: measured
    Own,
    /// The device width that the glyph has in a run without kerning, with the bias, plus the
    /// pair's kerning with the next glyph in whole dots on its own, as character spacing steps
    /// (`DeviceAdvance::ExtrasOnTheirOwn`): the glyph's own step in the edge check, and the step
    /// to the glyph after it.
    ///
    /// - class: undocumented
    /// - status: measured
    OwnWithKerningOnItsOwn,
    /// The advance rounded, for every glyph: a kerned run reads neither the face's
    /// instructions nor the measured table.
    ///
    /// - class: undocumented
    /// - status: measured
    Rounded,
    /// No device width, and no bias, in a GPOS-kerned face (or any face with an active OpenType
    /// run feature under `LigatureSteps::AsKernedRun`) in a document of `KERNED_STEP_MODE` or a
    /// later mode, or of an earlier mode with the OpenType features setting: the glyph steps by
    /// its exact distance to the next glyph, its advance with its kerning, at the nearest dot, a
    /// half up, and its own step in the edge check is its advance so rounded. In an earlier mode
    /// without the setting, and in a legacy-kern face without active OpenType run features in
    /// every mode, a kerned run steps as with `OwnWithKerningOnItsOwn` ([`Self::in_run`]). A
    /// glyph of a run without kerning keeps its device width and the bias.
    ///
    /// - class: undocumented
    /// - status: measured
    Nearest,
    /// As `Nearest` in a document of `KERNED_STEP_MODE` or a later mode and in a GPOS-kerned
    /// face. In an earlier mode, and in a legacy-kern face in every mode, a kerned run steps as
    /// with `Own`: its device widths and the bias ([`Self::in_run`]).
    ///
    /// - class: undocumented
    /// - status: measured
    NearestOrOwn,
}
quirk!(KernedDeviceWidths: Own, OwnWithKerningOnItsOwn, Rounded, Nearest, NearestOrOwn);

/// How the glyphs of a run step whose standard ligatures are on, in a document of a mode that
/// joins them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LigatureSteps {
    /// As the run's kerning and face say: by device widths without kerning, and as a kerned run
    /// of its face with it. This keeps F-Office's existing steps rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    AsTheirRun,
    /// As a kerned run of a face under its own name ([`KernedDeviceWidths::in_run`]), whether
    /// the run kerns or not and whether its face stands in for the run's font or not. Its pairs
    /// kern only where the run kerns.
    ///
    /// - class: undocumented
    /// - status: measured
    AsKernedRun,
}
quirk!(LigatureSteps: AsTheirRun, AsKernedRun);

impl KernedDeviceWidths {
    /// The variant by which a kerned run in a face whose pair kerning comes from `source`
    /// steps in a document whose mode rules are `rules`: `Nearest` and `NearestOrOwn` step as
    /// `Nearest` only where the mode rules say so for each of them and in a GPOS-kerned face.
    /// Elsewhere `Nearest` steps as `OwnWithKerningOnItsOwn` and `NearestOrOwn` steps as `Own`;
    /// the other variants step as themselves in every document and face.
    #[must_use]
    pub fn in_run(
        self,
        rules: crate::mode::ModeRules,
        source: f_office_fonts::KerningSource,
        ch: char,
    ) -> Self {
        let in_document = match self {
            Self::Nearest => rules.steps_kerned_runs_at_nearest_dot_with_open_type_features(ch),
            _ => rules.steps_kerned_runs_at_nearest_dot(),
        };
        let nearest = in_document && source == f_office_fonts::KerningSource::Gpos;
        match self {
            Self::Nearest | Self::NearestOrOwn if nearest => Self::Nearest,
            Self::Nearest => Self::OwnWithKerningOnItsOwn,
            Self::NearestOrOwn => Self::Own,
            other => other,
        }
    }
}

/// Which table gives a pair of a kerned run its value in a document of a compatibility mode
/// before `KERNED_KERN_FEATURE_MODE`.
/// It decides only in a face whose `kern` feature of `GPOS` and `kern` table give a pair other
/// values, such as Aptos and Segoe UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KerningTableRead {
    /// The face's kerning source in every mode: the `kern` feature of `GPOS` where the face has
    /// one, and its `kern` table otherwise. It follows from the face's own tables.
    ///
    /// - class: undocumented
    /// - status: derived
    FaceSource,
    /// The `kern` table alone where the document does not kern by the `kern` feature, before
    /// `KERNED_KERN_FEATURE_MODE` and without the OpenType features setting (`OpenTypeKerning::Legacy`),
    /// and the face's kerning source otherwise ([`Self::for_pair`],
    /// `ModeRules::open_type_kerning`): a face without a `kern` table kerns no pair in the legacy
    /// regime, pairs touching a no-break space do not kern in either OpenType regime, pairs
    /// touching a hyphen or dash (`-`, `–`, `—`) also do not kern before `KERNED_KERN_FEATURE_MODE`
    /// with `enableOpenTypeFeatures` (`OpenTypeKerning::PreMode15`), a run with OpenType
    /// shaping features (`w14:ligatures` or non-default figure forms) does not fall back to a
    /// legacy `kern` table in either OpenType regime, and cross-run kerning stops at shaping-run
    /// boundaries (`w:lang` primary subtag, `w14:*` OpenType features, `w:spacing`, `w:w`) in
    /// OpenType regimes or at legacy decoration/proofing boundaries (`w:u`, `w:strike`/`w:dstrike`,
    /// `w:noProof`) in the legacy regime.
    ///
    /// - class: undocumented
    /// - status: measured
    KernTableBeforeMode,
}
quirk!(KerningTableRead: FaceSource, KernTableBeforeMode);

impl KerningTableRead {
    /// The table that a pair of shown characters `(left, right)` in a kerned run reads in a
    /// document of the mode rules `rules`, or `None` when the target suppresses pair kerning
    /// across either character, skips legacy `kern`-table fallback (`open_type_legacy_face`) in
    /// an OpenType regime, or rejects the pair's size match (`same_drawn` under `FaceSource` and
    /// OpenType regimes; `same_nominal` — equal nominal size and baseline shift — in
    /// `OpenTypeKerning::Legacy`, so `w:smallCaps` full-size and 4/5-size glyphs kern with each
    /// other while superscripts, subscripts, shifted runs, and mismatched nominal sizes do not).
    #[must_use]
    pub fn for_pair(
        self,
        rules: crate::mode::ModeRules,
        (left, right): (char, char),
        (same_drawn, same_nominal): (bool, bool),
        (same_open_type_run, same_legacy_run): (bool, bool),
        open_type_legacy_face: bool,
    ) -> Option<crate::KerningTable> {
        use crate::mode::OpenTypeKerning;
        match self {
            Self::FaceSource => same_drawn.then_some(crate::KerningTable::FaceSource),
            Self::KernTableBeforeMode => match rules.open_type_kerning() {
                OpenTypeKerning::Legacy => {
                    (same_nominal && same_legacy_run).then_some(crate::KerningTable::KernTable)
                }
                regime => (same_drawn
                    && same_open_type_run
                    && !open_type_legacy_face
                    && !regime.is_legacy_object(left)
                    && !regime.is_legacy_object(right))
                .then_some(crate::KerningTable::FaceSource),
            },
        }
    }
}

/// Which dot a line's start past its column's edge takes when it ends exactly half a dot past
/// a whole dot (`grid::Device::line_start`), and so the text after a tab to a left stop, whose
/// stop's distance from the column's edge goes to its dot as a line's start does
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStartHalves {
    /// The higher dot, as every other half. On the device of 288 dots per inch, no whole number
    /// of twips ends in half a dot.
    ///
    /// - class: undocumented
    /// - status: derived
    Up,
    /// The dot that the fixed-point arithmetic of `params::LINE_START_FRACTION_BITS` gives:
    /// the length goes to the nearest 1/65536 pt and that to the nearest dot, each with a half
    /// up, so a half goes the way of the first rounding. A start left of the column's edge,
    /// below zero, takes the mirror of the dot of its size: each rounding takes a half away from
    /// zero, so a start that lies exactly half a dot left of a whole dot past the edge takes the
    /// dot to its left.
    ///
    /// - class: undocumented
    /// - status: measured
    FixedPoint,
}
quirk!(LineStartHalves: Up, FixedPoint);

/// How the fixed-point arithmetic of `LineStartHalves::FixedPoint` counts the start of a
/// paragraph's first line past its column's edge when the line has an indent of its own (a
/// first-line indent, a hanging indent or a label's shift) on top of the left indent
/// (`grid::Device::first_line_start`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstLineIndentHalves {
    /// As one length, the left indent and the first line's own indent summed.
    ///
    /// - class: undocumented
    /// - status: derived
    Summed,
    /// As two parts: the left indent and the first line's own indent each go to fixed-point
    /// points on their own, a half up, and their sum to the nearest dot, a half up, so that a
    /// start that lies exactly half a dot past a whole dot goes the way that the two roundings
    /// leave it.
    ///
    /// - class: undocumented
    /// - status: measured
    Parts,
}
quirk!(FirstLineIndentHalves: Summed, Parts);

/// The width of each column of a section of equal columns (`w:cols` without its own column
/// widths): the text area's width less the spaces between the columns, divided by the number
/// of columns. A later column's left edge is the left margin plus the widths and spaces of the
/// columns before it, so the width moves the edges of the later columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnWidths {
    /// The exact quotient, in half-EMUs. This keeps F-Office's existing columns rather than
    /// asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// The quotient rounded down to a whole number of twips.
    ///
    /// - class: undocumented
    /// - status: measured
    WholeTwips,
}
quirk!(ColumnWidths: Exact, WholeTwips);

/// Where the columns of a right-to-left section (`w:sectPr/w:bidi`) of more than one column lie
/// on the page (`layout::columns`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RightToLeftSectionColumns {
    /// From the left margin, as in a left-to-right section. This keeps F-Office's existing
    /// columns rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    FromLeft,
    /// From the right margin: each column lies at the mirror of its left-to-right place across
    /// the text area and keeps its width, so the first column is the rightmost and the space
    /// after a column lies to its left.
    ///
    /// - class: undocumented
    /// - status: measured
    FromRight,
}
quirk!(RightToLeftSectionColumns: FromLeft, FromRight);

/// Which dot the left edge of a later column of the page takes when it lies exactly half a dot
/// past a whole dot: the edge is the left margin plus each earlier column's width and the space
/// after it, and the lines of the column, left-aligned or not, start from its dot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnEdgeHalves {
    /// The dot of the whole edge as one length, as a line's start past the page's edge takes
    /// it (`LineStartHalves`).
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    WholeEdge,
    /// In a document of a mode before `COLUMN_EDGE_WHOLE_MODE`, the dot of the parts of the
    /// edge, as `grid::Device::parts_dot` sums them: the left margin, and each earlier column's
    /// width with the space after it as one length. From that mode on, as `WholeEdge`.
    ///
    /// - class: undocumented
    /// - status: measured
    ColumnParts,
}
quirk!(ColumnEdgeHalves: WholeEdge, ColumnParts);

/// Whether and where a target draws the line that a section's `w:sep` asks for between its text
/// columns (`layout::columns`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnSeparator {
    /// No line. This keeps F-Office's existing pages rather than asserting a behavior of the
    /// targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    NotDrawn,
    /// On each page, in each space between two neighboring columns that both hold a line of the
    /// body outside tables on the page, a black filled rectangle `COLUMN_SEPARATOR_WIDTH` wide
    /// whose left edge lies on the dot nearest to half that width left of the space's middle,
    /// from the dot nearest to the columns' top to the dot nearest to the bottom of the lowest
    /// such line of the page's columns. The lines of the paragraph that ends the section do not
    /// count when they draw nothing.
    ///
    /// - class: undocumented
    /// - status: measured
    SpaceMiddle,
}
quirk!(ColumnSeparator: NotDrawn, SpaceMiddle);

/// What the paragraph borders of a run of paragraphs that show nothing and whose marks are
/// hidden become, before the paragraph that shows something after them, which the run joins
/// (`layout::paragraph`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HiddenMarkBorders {
    /// They go with the paragraphs, which take no room. This keeps F-Office's existing pages
    /// rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Dropped,
    /// From compatibility mode 15 (`HIDDEN_MARK_BORDERS_MODE`), when the paragraph after the
    /// run has a border or a fill of its own, its border lines are those of the run's first
    /// paragraph, in place of its own, and its fill stays its own; before that mode, or before
    /// a paragraph without a border or a fill, they go.
    ///
    /// - class: undocumented
    /// - status: measured
    ByMode,
}
quirk!(HiddenMarkBorders: Dropped, ByMode);

/// Which dot a line of a column of the page takes when a drawing on its left moves its start to
/// the drawing's wrap edge, the drawing's edge with its distance from the text (`layout::line`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WrapEdgeDot {
    /// The dot of the column's left edge plus the dot of the line's start past it, the wrap
    /// edge's distance from that edge with the line's indent, as every other line takes it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    ColumnAndDistance,
    /// The dot of the wrap edge as one length from the page's left edge, and the line's indent
    /// past it as a line's start past its column's edge, on a line that starts left to right.
    ///
    /// - class: undocumented
    /// - status: measured
    WrapEdge,
}
quirk!(WrapEdgeDot: ColumnAndDistance, WrapEdge);
/// How a number of a run without `w:rtl` that also holds a right-to-left letter enters the
/// order of its line (`layout::bidi`): the number with the separators, terminators and neutral
/// characters beside it, a numeric token.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MixedRunNumbers {
    /// Left to right, as a numeric token of every run without `w:rtl`: its characters stand in
    /// their own order after the letters, in a paragraph of either direction.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    LeftToRight,
    /// In a left-to-right unit: the runs without `w:rtl` side by side that hold a right-to-left
    /// letter are one left-to-right unit of the line, in a paragraph of either direction, whose
    /// characters keep the classes of the Unicode Bidirectional Algorithm, but that a European
    /// number in brackets after no Arabic letter is left to right. A bracket of the unit that
    /// resolves right to left takes the mirrored glyph when its run's text holds a right-to-left
    /// letter and the run's East Asian font is Times New Roman, by name or because no level
    /// names one, and keeps its own glyph with any other East Asian font.
    ///
    /// - class: undocumented
    /// - status: measured
    UnitOrder,
}
quirk!(MixedRunNumbers: LeftToRight, UnitOrder);
/// Where the device's right-edge steps put the first glyph of a footnote's reference mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoteMarkPlace {
    /// Stepped from the glyph before and checked at its right edge, as every other glyph.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Stepped,
    /// At the dot nearest to its exact place, as the edge check counts that place from the
    /// glyph that started the steps; the glyphs after it step from it.
    ///
    /// - class: undocumented
    /// - status: measured
    NearestExact,
}
quirk!(NoteMarkPlace: Stepped, NearestExact);
/// How the device's right-edge steps go on after a footnote's own mark at the start of the
/// footnote's text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoteStartSteps {
    /// Stepped on from the mark's last glyph, as after any glyph.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Continued,
    /// Started again at the mark's device end: the next glyph takes its step from the mark's
    /// last glyph without the edge check's move and starts a new segment of the steps, and the
    /// edge check counts the exact places after it from that dot.
    ///
    /// - class: undocumented
    /// - status: measured
    SteppedAfterMark,
}
quirk!(NoteStartSteps: Continued, SteppedAfterMark);

/// Which dot the rounded top of a line takes when it lies exactly half a dot past a whole dot:
/// of a line of single spacing whose height rounds down so that the page rounds its top on its
/// own, and of a line of multiple spacing whose box's top is the body's top on its page
/// (`grid::Device::top_dot`). The part of an exact line below its baseline, which the page
/// takes from the line's rounded bottom, rounds the same way. A line's top in a header keeps
/// its own rule, a half up the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopHalves {
    /// The dot farther from the page's top, as every other half down the page. On the device of
    /// 288 dots per inch no whole number of twips lies on half a dot; on the device of 300 dots
    /// per inch a top of 12 twips past a multiple of 24 does.
    ///
    /// - class: undocumented
    /// - status: derived
    AwayFromTop,
    /// For a top that is a whole number of twips, the dot that the fixed-point arithmetic of a
    /// line's start gives (`LineStartHalves::FixedPoint`): the top goes to the nearest 1/65536 pt
    /// and that to the nearest dot, each with a half up, so a top half a dot past a whole dot
    /// goes the way that the first step rounded it. Another top keeps the dot farther from the
    /// page's top.
    ///
    /// - class: undocumented
    /// - status: measured
    FixedPoint,
}
quirk!(TopHalves: AwayFromTop, FixedPoint);

/// To which dot the length of a run's shift goes where its glyphs are drawn: the run's rise or
/// drop from `w:position` with that of its script, when it lies exactly half a dot past a whole
/// dot (`grid::Device::shift_dots`). The height of the run's line does not read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftDots {
    /// The nearest dot, a half up the page: a raising half a dot past a whole dot goes to the
    /// dot above it, and a lowering so to the dot above it too. This is F-Office's layout
    /// before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    HalfUp,
    /// The nearest dot, a half away from the baseline: a raising half a dot past a whole dot
    /// goes to the dot above it, and a lowering so to the dot below it.
    ///
    /// - class: undocumented
    /// - status: measured
    HalfAwayFromBaseline,
}
quirk!(ShiftDots: HalfUp, HalfAwayFromBaseline);

/// In which unit the target holds the height of a line of automatic spacing at or above single
/// spacing, and so the tops that it adds down the page (`layout::line::height`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineHeightUnit {
    /// F-Office's half-EMUs: the line's ascent and descent each rounded to the nearest
    /// half-EMU, and their sum times the spacing too.
    ///
    /// - class: undocumented
    /// - status: derived
    HalfEmus,
    /// Whole 1/4096 pt (`params::HEIGHT_PARTS_PER_POINT`) for a line whose ascent and descent
    /// come from faces whose units per em divide `params::WHOLE_HEIGHT_UNITS_PER_EM`, such as
    /// 256, 1,024 and 2,048: the exact single
    /// line times the spacing in 240ths, rounded to a whole part, a half up, with the tops
    /// added exactly, so that a top rounds to its dot as the exact sum does. The rows of a
    /// table carry that sum from row to row, where their twips rest goes on: a row whose
    /// content sets its end ends at the exact bottom of that content. A line of at-least
    /// spacing whose minimum is at most its single line takes single spacing's height so. Every
    /// other line keeps F-Office's half-EMUs.
    ///
    /// - class: undocumented
    /// - status: measured
    Whole4096ths,
}
quirk!(LineHeightUnit: HalfEmus, Whole4096ths);

/// In which unit the target adds a length of whole twips to a place down the page whose
/// lengths from the body's top are all whole twips: the top margin, the spaces between the
/// paragraphs, and the heights of lines of exact spacing or of at-least spacing whose minimum
/// sets them (`layout::line::height::twips_rest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TwipLengthUnit {
    /// F-Office's half-EMUs, in which every length of whole twips is exact.
    ///
    /// - class: undocumented
    /// - status: derived
    HalfEmus,
    /// The nearest whole 1/4096 pt (`params::HEIGHT_PARTS_PER_POINT`), a half up. A length of
    /// n twips is n × 204.8 parts, so unless 5 divides n it lies 0.2 or 0.4 of a part past or
    /// short of its exact value, and the cursor carries that part down the page in its twips
    /// rest. A place on half a dot then takes the dot on the side of the rest, and a long sum
    /// can carry a place across half a dot. A line whose height is whole 1/4096 pt
    /// (`LineHeightUnit::Whole4096ths`) adds no error, and the rest goes on below it. Below a
    /// length of another kind, such as a line of a face whose height is not in those parts or
    /// a header that reaches below the top margin, a place keeps its exact sum.
    ///
    /// - class: undocumented
    /// - status: measured
    Nearest4096ths,
}
quirk!(TwipLengthUnit: HalfEmus, Nearest4096ths);

/// The unit in which a target enters the pitch of a section's line grid down the page, for the
/// twips rest of a line whose height fills whole steps of that pitch or is that pitch times the
/// line's automatic spacing (`layout::line::height::grid_twips`). Only a place that lies exactly
/// on half a dot below such lines can take another dot by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridPitchUnit {
    /// As any other length of whole twips (`TwipLengthUnit`): a line of whole steps adds the
    /// rest of its whole height. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AsTwips,
    /// Whole 1/4096 pt (`params::HEIGHT_PARTS_PER_POINT`) rounded down: a pitch of n twips, n ×
    /// 204.8 parts, enters 0.2, 0.4, 0.6 or 0.8 of a part short of its exact length unless 5
    /// divides n, and a line of whole steps adds that shortfall once for each step to the twips
    /// rest below it, so a place on half a dot below such lines takes the dot toward the page's
    /// top unless the lengths above it make up for it. A line of multiple spacing that its
    /// spacing sets enters as that pitch in whole parts times the spacing, rounded down to whole
    /// parts, on every pitch.
    ///
    /// - class: undocumented
    /// - status: measured
    RoundedDown4096ths,
}
quirk!(GridPitchUnit: AsTwips, RoundedDown4096ths);

/// The length on which the target decides whether the box of an exact line, with the space
/// before that it holds, rounds down to the device grid, so that the box forms of
/// `ExactBaseline::BoxForms` place its baseline (`layout::line::height::exact_box_rounds_down`).
/// Only a box that lies exactly on half a dot can round one way on one length and the other way
/// on another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExactBoxLength {
    /// The box's exact length in F-Office's half-EMUs: a box on half a dot rounds up, and its
    /// bottom decides.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// The box's length as the target enters its lengths of whole twips (`TwipLengthUnit`): a
    /// box of whole twips on half a dot rounds down when the twips rests of its space before
    /// and its height sum below 0, so that its entered length lies below the half, and up
    /// otherwise. Every other box rounds as its exact length does. On the first line of a
    /// paragraph that sets its own space before, a box that rounds down takes its shorter dot,
    /// and the baseline sits the part below the baseline of `ExactFifthHalves` above that
    /// rounded bottom.
    ///
    /// - class: undocumented
    /// - status: measured
    Entered,
}
quirk!(ExactBoxLength: Exact, Entered);

/// Which dot the part of an exact line below its baseline, a fifth of the line, takes when it
/// lies exactly half a dot past a whole dot, where the line's bottom decides its baseline, and
/// under `ExactBoxLength::Entered` in a box that rounds down below space before
/// (`layout::line::height::exact_below`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExactFifthHalves {
    /// The dot of a top on half a dot (`TopHalves`).
    ///
    /// - class: undocumented
    /// - status: derived
    AsTops,
    /// The dot of a fifth of the line's height as the target enters it (`TwipLengthUnit`),
    /// in whole parts of a point, rounded down: the shorter of its two dots when that fifth
    /// lies below the half, so that the baseline lies the lower of its two places below the
    /// bottom's dot, and the longer one when it lies on or past the half.
    ///
    /// - class: undocumented
    /// - status: measured
    Entered,
}
quirk!(ExactFifthHalves: AsTops, Entered);

/// Which dot the exact bottom of a footer line takes when it lies exactly half a dot past a
/// whole dot, for a line of single spacing whose baseline the page rounds from its bottom (its
/// height rounds up): the line's baseline is that dot less the rounded descent
/// (`grid::Device::footer_bottom_dot`). A footer's last line ends at the page height less the
/// footer distance, a whole number of twips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FooterHalves {
    /// The dot farther from the page's top, as every other half in the body and in a footer.
    ///
    /// - class: undocumented
    /// - status: derived
    AwayFromTop,
    /// For a bottom that is a whole number of twips, the dot of the fixed-point arithmetic of
    /// `TopHalves::FixedPoint`: the bottom goes to the nearest 1/65536 pt and that to the nearest
    /// dot, each with a half up, so a bottom half a dot past a whole dot goes the way that the
    /// first step rounded it: up the page at x.7 and x.9 pt, down at x.1, x.3 and x.5 pt.
    /// Derived from the measured arithmetic of `TopHalves::FixedPoint`, applied to a footer's
    /// bottom.
    ///
    /// - class: undocumented
    /// - status: derived
    FixedPoint,
}
quirk!(FooterHalves: AwayFromTop, FixedPoint);

/// Which dot a place of a header line that the page rounds takes when it lies exactly half a dot
/// past a whole dot: the top of a line of single spacing whose height rounds down, the exact
/// bottom of one whose height rounds up, the top of a box that holds its paragraph's space after,
/// and the places that round lines of other spacing (`grid::Device::header_dot`). A header's
/// first line without space before has its top at the header distance, a whole number of twips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderHalves {
    /// The dot nearer the page's top, as every half in a header (`Ties::TowardTop`).
    ///
    /// - class: undocumented
    /// - status: derived
    TowardTop,
    /// For a place that is a whole number of twips, the dot of the fixed-point arithmetic of
    /// `TopHalves::FixedPoint`, as a body line's top: the place goes to the nearest 1/65536 pt
    /// and that to the nearest dot, each with a half up, so a place half a dot past a whole dot
    /// goes the way that the first step rounded it: up the page at x.7 and x.9 pt, down at x.1,
    /// x.3 and x.5 pt.
    /// Another place keeps the dot nearer the page's top.
    /// Derived from the measured arithmetic of `TopHalves::FixedPoint`, applied to a header
    /// line's places.
    ///
    /// - class: undocumented
    /// - status: derived
    FixedPoint,
}
quirk!(HeaderHalves: TowardTop, FixedPoint);

/// Where an aligned line's ends lie: where a centered or a right-aligned line starts
/// (`layout::line`), and where the device draws the last visible glyph of a filled justified line
/// of left-to-right text under `GridAdvances::RightEdgeSteps`, when a space trails the glyph and
/// the glyph comes right after the glyph before it, stepped from it or starting a segment of the
/// steps (`layout::line::draw`). One quirk holds the two, because one rule explains both on Word
/// for Windows: the line's ends lie on the dots that its free space leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignedEnds {
    /// At their exact places: a centered or a right-aligned line starts at its start at its
    /// indent plus the free space of the line, or half of it, from the exact width of the line,
    /// and the last glyph of a justified line lies at the place that the device's steps give it,
    /// as every other glyph does. This keeps F-Office's existing places rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// On the dots of the free space:
    ///
    /// - a centered or a right-aligned line's glyphs take their places from a start on the dot
    ///   of the line's start at its indent, the line's width is the dot where its written text
    ///   ends, and the line moves right by the free whole dots, or by half of them, rounded down.
    ///   The text after a tab to a right or a center stop starts so too, from the stop's dot;
    /// - the device's steps place the space that trails a justified line's last visible glyph
    ///   from the glyph, with the space's own edge check and segment start. When that place
    ///   lies more than one dot past the nearest dot of the space's exact place, the lower dot
    ///   at an exact half, the glyph is drawn one dot left of its steps' place; when it lies
    ///   more than one dot short of it, one dot right. The space keeps its place. A glyph at
    ///   which a segment starts, which goes to the nearest dot of its counted place plus the
    ///   carry, moves so too, but by the dot of the line's own right edge, which lies past the
    ///   space's exact place by the part of the free space that the equal shares of the spaces
    ///   leave. That edge takes its dot as a line's start does, by its length from the edge that
    ///   the line counts its start from: the nearest dot, and at an exact half the dot of
    ///   `LineStartHalves`, so that with `LineStartHalves::FixedPoint` an edge 0.7 or 0.9 pt past
    ///   a whole point takes the lower dot.
    ///
    /// - class: undocumented
    /// - status: measured
    OnDots,
}
quirk!(AlignedEnds: Exact, OnDots);

/// Where the glyph places of a centered or right-aligned line count from under
/// `AlignedEnds::OnDots`, which matters for the text after a tab or a list label's gap:
/// that text starts a segment at the nearest dot of its exact place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignedLineSegments {
    /// From the dot of the line's start at its indent, so that a tab's stop counts from that
    /// dot. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    FromStartDot,
    /// From the line's exact start at its indent, as a start-aligned line's places count: its
    /// first glyph still lands on the dot of that start, and the text after a tab lands on the
    /// dot of the stop's exact place, the dot of the column's edge plus the stop's distance
    /// from it. The line then moves right by the free whole dots, or half of them.
    ///
    /// - class: undocumented
    /// - status: derived
    FromExactStart,
}
quirk!(AlignedLineSegments: FromStartDot, FromExactStart);

/// Where the written text of a centered or right-aligned line ends under
/// `AlignedEnds::OnDots` when it ends with a tab or a list label's gap that no glyph
/// follows, such as the tab after the label of an empty list paragraph (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignedTabEnd {
    /// Nowhere: the device's steps give such a line no written end, and the line keeps its
    /// exact start. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Unended,
    /// At the dot where a glyph after the tab would lie: the nearest dot of the tab's exact
    /// end, moved by the stop's nudge. The line then moves by the free whole dots between that
    /// dot and the space's right edge, or by half of them, as other such lines do.
    ///
    /// - class: undocumented
    /// - status: derived
    StopDot,
}
quirk!(AlignedTabEnd: Unended, StopDot);

/// Where a start-aligned line of a right-to-left paragraph (`w:bidi`) starts when it does not
/// end the paragraph, on a target with `AlignedEnds::OnDots` (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftLineStart {
    /// At its exact start, as other lines of such a paragraph: its glyphs take their places
    /// from the exact start that the line's free space gives, and lie
    /// `RIGHT_TO_LEFT_LINE_DOTS` dots right of their steps, moved with the column's right edge
    /// on the device grid.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// As a right-aligned line under `AlignedEnds::OnDots`: its glyphs take their
    /// places from the dot of the line's start at its indent, and the line moves right by the
    /// free whole dots between the dot where its written text then ends and the dot of the
    /// space's right edge. Its glyphs then lie `RIGHT_TO_LEFT_LINE_DOTS` dots right of those
    /// places.
    ///
    /// - class: undocumented
    /// - status: unknown
    WholeDots,
}
quirk!(RightToLeftLineStart: Exact, WholeDots);

/// The dot of the right edge of a line's space, up to which a start-aligned line of a
/// right-to-left paragraph moves where the quirk `RightToLeftLineStart::WholeDots` places it
/// (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftLineEdge {
    /// The edge of a right-aligned line, as the quirk `AlignedLineEdge` gives it.
    ///
    /// - class: undocumented
    /// - status: derived
    AsAligned,
    /// The dot of the column's right edge less the dot of the space's distance from that edge,
    /// each taken to a dot as a line's start. The indent at the line's end does not enter the
    /// edge. A space in a table cell takes the edge of a right-aligned line.
    ///
    /// - class: undocumented
    /// - status: derived
    FromColumnRight,
}
quirk!(RightToLeftLineEdge: AsAligned, FromColumnRight);

/// How the device draws a line of a right-to-left paragraph (`w:bidi`) whose spaces a justified
/// paragraph stretches or shrinks (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftJustifiedLine {
    /// As other lines of such a paragraph: its glyphs lie `RIGHT_TO_LEFT_LINE_DOTS` dots right
    /// of their steps, moved with the column's right edge on the device grid, and each
    /// stretched space spans its stretched width on the side of the glyph after it in reading
    /// order.
    ///
    /// - class: undocumented
    /// - status: derived
    Mirrored,
    /// Each stretched space spans its own step on the side of the glyph before it in reading
    /// order, with the stretch on its other side. The line is drawn from the dot of its start
    /// and moves by the dots between the dot where its steps end and the dot of the right edge
    /// of `RightToLeftLineEdge`, left when they end past it, and its glyphs lie
    /// `RIGHT_TO_LEFT_LINE_DOTS` dots right of their steps.
    ///
    /// - class: undocumented
    /// - status: derived
    EndsAtEdge,
}
quirk!(RightToLeftJustifiedLine: Mirrored, EndsAtEdge);

/// How the device's steps take each glyph of a stretch of right-to-left text to the next one in
/// reading order (`layout::line`), and how the edge check counts the glyph's right edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftSteps {
    /// As a glyph of left-to-right text: by its device width, rounded with the bias.
    ///
    /// - class: undocumented
    /// - status: derived
    DeviceWidths,
    /// By its advance at the drawn size rounded to the nearest dot, without its device width
    /// and without the bias; the step into the stretch's first glyph and the step out of its
    /// last glyph round so too. The glyph is still drawn at its device width from the right
    /// end of its place, so that a glyph whose device width is one dot above its advance
    /// rounded reaches one dot into the place of the glyph after it.
    ///
    /// - class: undocumented
    /// - status: derived
    Nearest,
}
quirk!(RightToLeftSteps: DeviceWidths, Nearest);

/// Where the device draws a glyph of right-to-left text that the font's layout tables place to
/// the right or left of its step, such as a mark or a letter that a font draws off its place
/// (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftPlacements {
    /// Its exact placement off its step. This keeps F-Office's existing places rather than
    /// asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// A mark, a glyph that takes no room in its line, lies at its placement in whole dots off
    /// its step, so that it lies on a dot as its step does: the placement without the advance
    /// that its font gives it, counted at the device's em, the size in whole dots, and rounded
    /// toward zero, less that advance rounded to the nearest dot. Another glyph lies at its
    /// exact distance from the right end of its step, its advance less its placement to the
    /// right, as one span in whole dots, the span that its step's own width counts, and its
    /// placement is not rounded apart: a letter that a pair kerning makes narrower and moves
    /// right by as much keeps the span of its own advance from the right end of its step.
    ///
    /// - class: undocumented
    /// - status: derived
    OwnSpan,
}
quirk!(RightToLeftPlacements: Exact, OwnSpan);

/// Where the device draws a glyph that the font's layout tables place up or down from the
/// baseline, such as a mark over or under its letter, and how the PDF writer writes the text
/// object that holds it (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalPlacements {
    /// At its exact placement, in its text object with the glyphs around it. This keeps
    /// F-Office's existing places rather than asserting a behavior of the targets that choose
    /// it.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// At its placement in whole dots, counted at the device's em, the size in whole dots, and
    /// rounded toward zero; and in right-to-left text the writer writes each glyph of a text
    /// object as an object of its own when one of its glyphs lies one dot or more off the
    /// baseline.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeDots,
}
quirk!(VerticalPlacements: Exact, WholeDots);

/// Where the device's steps count the exact places of a stretch of right-to-left text from, in
/// reading order, when the stretch starts the steps of its line (`layout::line`). The steps take
/// the stretch's glyphs from its right end, and each glyph that starts the steps again goes to
/// the nearest dot of its exact place as they count it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftCount {
    /// From the stretch's exact left edge, so that the exact places of the text after the
    /// stretch go on from its exact right edge.
    ///
    /// - class: undocumented
    /// - status: derived
    LeftEdge,
    /// From a dot: each glyph's exact distance from the stretch's right end, in reading order,
    /// goes to whole dots.
    ///
    /// - class: undocumented
    /// - status: derived
    RightEnd,
}
quirk!(RightToLeftCount: LeftEdge, RightEnd);

/// Where a centered line that ends its right-to-left paragraph lies on a target whose device
/// steps glyphs by whole dots (`layout::line`). The other lines of a centered right-to-left
/// paragraph keep their exact places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftCenteredLine {
    /// At its exact place, the middle of its space.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// As a centered line under `AlignedEnds::OnDots` from the other side: its right end lies
    /// on the dot of its space's right edge, moved left by half the free whole dots, rounded
    /// down, between the dot where its text then ends, its exact width counted from that dot,
    /// and the dot of its space's left edge.
    ///
    /// - class: undocumented
    /// - status: derived
    OnDots,
}
quirk!(RightToLeftCenteredLine: Exact, OnDots);

/// Where the spaces at the end of a line of a left-to-right paragraph lie that belong to runs
/// with `w:rtl` right after the line's written text (`layout::bidi`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftEndSpace {
    /// At the line's visual end, with the paragraph's direction, as the other spaces at the end
    /// of a line (rule L1 of the Unicode Bidirectional Algorithm).
    ///
    /// - class: specification
    /// - status: specified
    ParagraphLevel,
    /// At the right-to-left level of their runs on a line that also holds text of a run without
    /// `w:rtl`: in visual order they lie at the left of the run's last word on the line, and
    /// count as the line's written text, which an aligned line measures and a justified line
    /// stretches with them. On a line whose text all belongs to runs with `w:rtl`, at the line's
    /// visual end, as with `ParagraphLevel`. A word of a run with `w:rtl` then fits on a line
    /// that already holds text of a run without `w:rtl` only with the spaces of runs with
    /// `w:rtl` at its end: the line breaks before the word when the word's end with those spaces
    /// passes the line's width. On a line that already holds a left-to-right letter, such as a
    /// Latin one, the spaces between right-to-left letters count in the fit in the same way,
    /// whether or not their runs have `w:rtl`: a word that ends with a right-to-left letter fits
    /// only with the spaces at its end when the next word starts with one, though those of runs
    /// without `w:rtl` lie at the line's visual end. In the fit of a justified line, all these
    /// spaces are spaces of the line: those at the word's end shrink as its other spaces, and
    /// those right before the word stay written text of the line without the word, so that they
    /// leave it no room to stretch and are among its gaps.
    ///
    /// - class: undocumented
    /// - status: derived
    RunLevelBesideLeftToRight,
}
quirk!(RightToLeftEndSpace: ParagraphLevel, RunLevelBesideLeftToRight);

/// Where the right-to-left text of a line that is not centered ends, at its visual right, when
/// a space at the end of its paragraph follows it in reading order, on a target whose device
/// steps glyphs by whole dots (`layout::line`). A line whose spaces take the steps of a
/// paragraph justified with kashidas or in the Thai way ends on the nearest dot under both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftTrailingSpaceEnd {
    /// Where the device's steps put the space, from the text's last glyph in reading order.
    ///
    /// - class: undocumented
    /// - status: derived
    StepsPlace,
    /// On the nearest dot of the text's exact end, as when the paragraph mark follows it.
    ///
    /// - class: undocumented
    /// - status: derived
    NearestDot,
}
quirk!(RightToLeftTrailingSpaceEnd: StepsPlace, NearestDot);

/// Where the PDF writer of a target whose device steps glyphs by whole dots writes the spaces at
/// the end of a line of a right-to-left paragraph, when the line's leftmost glyph is
/// right-to-left text and the last of its text in reading order, and the spaces follow it in its
/// face (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftEndSpaceObject {
    /// At the line's right, after its other pieces in visual order, each where the device's
    /// steps put it.
    ///
    /// - class: undocumented
    /// - status: derived
    AfterLine,
    /// At the line's left, first in the text object of its leftmost glyph: they step on in
    /// reading order after that glyph, the first one's slot from where its own step starts, and
    /// each lies its own width left of the right end of its slot. The face's space goes first in
    /// that object, with an adjustment that takes its width back, at the left end of the last
    /// slot of the line's steps, where that place is not the place of the glyph or space on its
    /// right; also on a line with no such spaces.
    ///
    /// - class: undocumented
    /// - status: derived
    LeftmostObject,
}
quirk!(RightToLeftEndSpaceObject: AfterLine, LeftmostObject);

/// The dot of the right edge of a line's space, up to which a centered or a right-aligned line
/// moves where the quirk `AlignedEnds::OnDots` starts it on a dot (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignedLineEdge {
    /// The dot of the line's start at its indent plus the space's width, which goes to a dot
    /// with the halves of a line's start.
    ///
    /// - class: undocumented
    /// - status: derived
    FromLineStart,
    /// The dot of the column's left edge plus the distance from that edge to the space's right
    /// edge, the column's width less the space's distance from the column's right edge. Where
    /// a line's start goes to a dot through fixed-point points, each of the two lengths goes
    /// to fixed-point points on its own and their difference to the nearest dot, a half up.
    /// The left indent does not enter the edge. A space in an upright table cell counts from
    /// the edges of the cell's text area, its left edge on the dot of the cell's text edge; a
    /// cell whose text runs down or up the page keeps the edge from the line's start.
    ///
    /// - class: undocumented
    /// - status: derived
    FromColumnEdge,
}
quirk!(AlignedLineEdge: FromLineStart, FromColumnEdge);

impl TemplateTheme {
    /// The minor (body) Latin font, the major (heading) Latin font and the color scheme, from
    /// `a:dk1` to `a:folHlink`.
    const fn parts(self) -> (&'static str, &'static str, [[u8; 3]; 12]) {
        match self {
            Self::Office2023 => (
                "Aptos",
                "Aptos Display",
                crate::params::OFFICE_2023_THEME_COLORS,
            ),
            Self::Office2013 => (
                "Calibri",
                "Calibri Light",
                crate::params::OFFICE_2013_THEME_COLORS,
            ),
        }
    }

    /// The minor (body) Latin font.
    #[must_use]
    pub const fn minor(self) -> &'static str {
        self.parts().0
    }

    /// The major (heading) Latin font.
    #[must_use]
    pub const fn major(self) -> &'static str {
        self.parts().1
    }

    /// The color scheme.
    #[must_use]
    pub fn colors(self) -> f_office_drawingml::color::SchemeColors {
        let colors = self.parts().2;
        f_office_drawingml::color::SchemeColors::new(colors.map(|[r, g, b]| f_office_paint::Rgb {
            r,
            g,
            b,
        }))
    }
}

/// How the text of a text box is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextBoxContent {
    /// The text of a text box is laid out as text. Word draws some text boxes as pictures, and
    /// when is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    LaidOutAsText,
}
quirk!(TextBoxContent: LaidOutAsText);

/// Where the target cuts the text of a text box: the lines of a text box whose box is too small
/// for them, or the part of a line that runs past it (`layout::floating`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextBoxClip {
    /// The text runs past the box, as the default `overflow` of `vertOverflow` and
    /// `horzOverflow` of `bodyPr` gives it (ECMA-376 Part 1, 21.1.2.1.1).
    ///
    /// - class: specification
    /// - status: specified
    Overflow,
    /// The text shows only inside a rectangle: across, between the inner edges of the box's
    /// outline (half the outline's width inside the box's sides); down, between the top and
    /// the bottom of its text area, inside the insets. It is cut there whatever the overflow
    /// attributes say. Derived from the box, its outline and its insets.
    ///
    /// - class: undocumented
    /// - status: derived
    InsideOutline,
}
quirk!(TextBoxClip: Overflow, InsideOutline);

/// Which columns the text of a text box takes when the section that holds the box's anchor has
/// more than one (`layout::floating`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextBoxColumns {
    /// The section's columns: the box's text area splits into them, and its text fills the
    /// first, since a text box's text never ends a column.
    ///
    /// - class: undocumented
    /// - status: derived
    SectionColumns,
    /// One column across the box's whole text area, as a header's, whatever the section's
    /// columns.
    ///
    /// - class: undocumented
    /// - status: measured
    OneColumn,
}
quirk!(TextBoxColumns: SectionColumns, OneColumn);

/// Where a floating drawing placed down from its line (`relativeFrom="line"` of
/// `wp:positionV`) counts from (`layout::floating`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FromLine {
    /// From the top of its anchor paragraph, as a drawing placed from the paragraph.
    ///
    /// - class: undocumented
    /// - status: derived
    ParagraphTop,
    /// From the top of the line that holds its anchor, as ECMA-376 says (Part 1,
    /// `ST_RelFromV`); on the paragraph's first line, from the paragraph's top, above its own
    /// space before.
    ///
    /// - class: specification
    /// - status: derived
    LineTop,
}
quirk!(FromLine: ParagraphTop, LineTop);

/// Where the target cuts what a table cell draws, such as the text of a cell that is taller
/// than its row of exact height, or a line that runs past the cell's side
/// (`layout::table::clips`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellClip {
    /// What a cell draws shows everywhere.
    ///
    /// - class: undocumented
    /// - status: derived
    Unclipped,
    /// What a cell draws shows only inside one rectangle: its text, its fills, its
    /// paragraphs' shading and boxes, its DrawingML pictures in line and its nested tables, but
    /// not a VML picture or the picture of an OLE object in line. The sides
    /// lie on the inner edges of the cell's lines, or on the cell's grid line where a side has
    /// no line, and the top at the top of the cell's text area when the cell has a top margin.
    /// The rectangle spans every row of a merged cell and every column of a spanned cell.
    ///
    /// - class: undocumented
    /// - status: derived
    InsideLines,
}
quirk!(CellClip: Unclipped, InsideLines);

/// Where a floating drawing anchored in a table cell lies when its place reaches past the cell,
/// or when it is aligned down from the margins (`layout::floating`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellDrawingBounds {
    /// Where its place puts it: across from its offset or alignment, past the cell's sides too,
    /// and down from the area of the margins when it is aligned there. This is F-Office's
    /// layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Unbounded,
    /// A drawing that wraps text lies inside its cell: across between the inner edges of the
    /// cell's side lines, as their exact places give them, its left side first when it is
    /// wider than the cell; down, not above the cell's text top. A drawing aligned down from
    /// the margins, to their top, center or bottom, lies at the cell's text top. Neither
    /// depends on `layoutInCell`.
    ///
    /// - class: undocumented
    /// - status: derived
    InsideCell,
}
quirk!(CellDrawingBounds: Unbounded, InsideCell);

/// Where the fill of a table cell starts and ends across, next to the cell's left and right
/// lines, in a table without cell spacing (`layout/table/rows.rs`, the fills of a row's cells).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellFillSides {
    /// From the cell's grid line to its grid line, under half of each side line.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    GridLines,
    /// Between the side lines that the cell has as its own borders, on whole dots: on each
    /// side, the place from which a line on that grid line is centered, measured from the
    /// column edge rounded to the device grid with the table's half border rounded up to
    /// whole twips, moved toward the cell's inside by half the width of the cell's own border
    /// there rounded down to whole twips, and rounded to the device grid as that line's center
    /// is. A side without a border of its own keeps the place itself, also under a line that
    /// the cell beside it draws there.
    ///
    /// - class: undocumented
    /// - status: derived
    InsideLines,
}
quirk!(CellFillSides: GridLines, InsideLines);

/// Where the fill of a table cell starts and ends down, next to the lines above and below it
/// (`layout/table/rows.rs`, the fills of a row's cells).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellFillRows {
    /// From the row's top plus the width of its top line, or from the row's top for a cell
    /// that continues a merged region, to the row's end, at those exact places.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// From and to the same places, each moved to the nearest device dot, a half up, so that
    /// each edge lies on the drawn edge of the line beside it or a whole number of dots from it.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeDots,
}
quirk!(CellFillRows: Exact, WholeDots);

/// Where the band of a filled table cell's top margin, which the target paints again after the
/// row's borders, lies down (`layout/table/borders.rs`, the top bands of a row).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellTopBand {
    /// From the content's top, the row's top plus its top line's width, on the nearest dot,
    /// down by the cell's top margin to the nearest dot; no band for a top margin of 0.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    BelowMargin,
    /// From the drawn lower edge of the cell's top line down to the nearest dot of the line's
    /// drawn top plus the line's width plus the cell's top margin, a half up, whenever that has
    /// a height: for a top margin of 0, the one dot that a line loses when the device rounds its
    /// width down. A cell that continues a merged region at the top of a page, and so has a top
    /// line of its own, has one too; a cell without a top line keeps the band below its margin.
    ///
    /// - class: undocumented
    /// - status: derived
    FromLineEdge,
}
quirk!(CellTopBand: BelowMargin, FromLineEdge);

/// Where the text of a cell of a table with cell spacing starts and ends across, next to the
/// left and right lines of the cell's own box (`layout/table.rs`, the text column of a slot).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpacedCellText {
    /// Between the middles of the box's left and right lines, inside the cell margins, as the
    /// text of a cell without spacing runs between its grid lines.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    LineMiddles,
    /// Inside the box's whole left and right lines, inside the cell margins: the text starts
    /// the whole width of the box's left line right of the box's outer edge, and ends the whole
    /// width of its right line left of the box's other outer edge.
    ///
    /// - class: undocumented
    /// - status: derived
    InsideLines,
}
quirk!(SpacedCellText: LineMiddles, InsideLines);

impl SpacedCellText {
    /// The left offset from a box's outer left edge and the total side-line width taken out of its
    /// text width, for side lines `(left, right)` and left cell margin `left_margin` in a table
    /// whose cell spacing is `spacing`.
    ///
    /// Under `InsideLines`, the cell's text width always excludes the whole width of both side
    /// lines (`left + right`), while the text starts inside the whole left line for positive
    /// spacing and at `left.max(half_left + left_margin)` when spacing is zero (starting at the
    /// middle of the left line plus `left_margin` once `left_margin >= half_left`, and never inside
    /// the left line when `left_margin < half_left`). Under `LineMiddles`, both start and width
    /// leave half of each line.
    #[must_use]
    pub fn side_rooms(
        self,
        (left, right): (f_office_units::Length, f_office_units::Length),
        left_margin: f_office_units::Length,
        spacing: f_office_units::Length,
    ) -> (f_office_units::Length, f_office_units::Length) {
        let half_left = left.div_toward_zero(2);
        match self {
            Self::InsideLines => {
                let left_room = if spacing > f_office_units::Length::ZERO {
                    left
                } else {
                    left.max(half_left + left_margin) - left_margin
                };
                (left_room, left + right)
            }
            Self::LineMiddles => (half_left, half_left + right.div_toward_zero(2)),
        }
    }
}

/// How wide the columns of a table with cell spacing are (`layout/table/shape.rs`, the column
/// widths of a table).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpacedColumns {
    /// The table's grid columns, as in a table without cell spacing.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Grid,
    /// In a table of fixed layout (`w:tblLayout` `fixed`), a column that a cell of one column
    /// gives a width in twips is that width plus twice the spacing, and the first and the last
    /// column one spacing more: each cell's box is as wide as the cell, and the boxes stand
    /// twice the spacing apart and from the table's edges, also with a spacing of zero. A
    /// column that no such cell gives a width keeps its grid column, and so does every column
    /// of a table whose layout fits its columns to their content. Where the table has a width
    /// of its own (`w:tblW`) and such cells give every column a width, the columns fit it: the
    /// cells widen in proportion to their widths, or give up width in proportion to what they
    /// have beyond their margins and borders, and the spacing stays.
    ///
    /// - class: undocumented
    /// - status: measured
    CellWidths,
}
quirk!(SpacedColumns: Grid, CellWidths);

/// Where a table with cell spacing that goes on to a later page draws its own outline
/// (`layout/table`, the rows at a page's top and foot).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacedTableBreaks {
    /// Only around the whole table: the table's top line above its first row and its bottom
    /// line below its last row. A part of the table at the top of a later page puts its boxes
    /// one spacing below the page's top, a part at a page's foot ends with its boxes, and the
    /// part of a row that splits ends on the next page with its content. This is F-Office's
    /// layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AroundTable,
    /// Around each page's part of the table, as around a table of its own: at a page's top
    /// the part draws the table's top line and puts its boxes one spacing below it, and at a
    /// page's foot it draws the table's bottom line one spacing below its last boxes' bottom
    /// lines, with the table's side lines down to it. The lines of a row that splits stay on
    /// the page only where its boxes' bottom lines, the spacing and the table's bottom line fit
    /// below them, and the row's part on the next page ends, as a whole row does, with its
    /// boxes' bottom lines and the spacing below them.
    ///
    /// - class: undocumented
    /// - status: derived
    AroundPagePart,
}
quirk!(SpacedTableBreaks: AroundTable, AroundPagePart);

/// Whether `w:adjustRightInd` adds the column's character-grid remainder to a body paragraph's
/// right indent under `w:docGrid w:type="linesAndChars"` (`layout/measure.rs`, the paragraph's
/// frame).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CharGridRightIndent {
    /// Leaves the paragraph's right indent as written and warns of `Feature::GridRightIndent`.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Kept,
    /// Before compatibility mode 15 (`GRID_RIGHT_INDENT_STOP_MODE`), adds `column % grid_step`
    /// to the right indent of top-level body paragraphs where `w:adjustRightInd` is on (by
    /// default) under `w:docGrid w:type="linesAndChars"`, where `grid_step` is the resolved
    /// `Normal` font size plus `w:charSpace`. Independent of `w:snapToGrid` and `w:useFELayout`;
    /// headers, footers, frames, and table cells keep their written right indent.
    ///
    /// - class: undocumented
    /// - status: measured
    SnapColumn,
}
quirk!(CharGridRightIndent: Kept, SnapColumn);

/// Which side lines a style region of a table style (`w:tblStylePr`) gives the cells that it
/// formats (`layout/table/shape.rs`, the borders of a cell).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StyleRegionBorders {
    /// Each cell of the region takes the region's top, left, bottom and right lines as its
    /// own, and the region's lines between rows and columns give it nothing.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    EachCell,
    /// The region's cells form blocks: a cell takes the region's line of a side only where the
    /// cell across that side is outside the region or there is none, and else the region's line
    /// between rows (`w:insideH`) or between columns (`w:insideV`), when the region sets it.
    ///
    /// - class: undocumented
    /// - status: measured
    Blocks,
}
quirk!(StyleRegionBorders: EachCell, Blocks);

/// The room and the spaces of an empty paragraph that ends a section before a continuous
/// section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContinuousSectionEnd {
    /// An empty paragraph that is the only block of its section keeps its line before a
    /// continuous section. Why it does is not known. Another one that holds nothing takes no
    /// room and has no part in the spacing, and one that holds bookmarks keeps its line.
    ///
    /// - class: undocumented
    /// - status: unknown
    OnlyBlockKeepsLine,
    /// As `OnlyBlockKeepsLine` for the only block of its section and in a section of more
    /// than one column. In a section of one column, the empty paragraph that holds nothing or
    /// only bookmarks after a paragraph of its section shows nothing, with a list label or a
    /// paragraph border too, and is in no group of borders, but keeps its part in the
    /// spacing: the space after of the paragraph before it stays, and the next paragraph has
    /// only the part of its space before beyond the empty paragraph's space after, also at the
    /// top of the next page when it has no room or its keep chain moves it there, and in the
    /// room test of that chain. After a table, it keeps its line from the mode of
    /// `SECTION_END_AFTER_TABLE_LINE_MODE`, and before that mode it shows nothing.
    ///
    /// - class: undocumented
    /// - status: derived
    KeepsSpacesWithoutLine,
}
quirk!(ContinuousSectionEnd: OnlyBlockKeepsLine, KeepsSpacesWithoutLine);

/// Where the empty paragraph that ends a section before a continuous section on the same page,
/// and keeps its line there, goes when its line has no room at the foot of its page: a
/// section's only block, and one after a table where `ContinuousSectionEnd` keeps that line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionEndFoot {
    /// It moves to the next page with its line, as any line without room. This is F-Office's
    /// layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Moves,
    /// It stays on its page, as the empty paragraph that ends a section before a new page does:
    /// its line needs no room there, and the text of the continuous section after it starts
    /// the next page at its top.
    ///
    /// - class: undocumented
    /// - status: measured
    Stays,
}
quirk!(SectionEndFoot: Moves, Stays);

/// How much of its space before a paragraph with `w:pageBreakBefore` keeps at the top of the
/// page that it starts, in the compatibility modes before Word 2013, which keep any of it
/// (`mode::ModeRules::drops_space_after_page_break`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageBreakBeforeSpace {
    /// All of it. The variant follows from the rule of page breaks.
    ///
    /// - class: undocumented
    /// - status: derived
    KeepsSpaceBefore,
    /// The part of it that is larger than the space after of the paragraph before the break,
    /// which stays on the page before, as at the top of a section that starts a new page, so
    /// the variant follows from that rule.
    ///
    /// - class: undocumented
    /// - status: derived
    AboveSpaceAfter,
}
quirk!(PageBreakBeforeSpace: KeepsSpaceBefore, AboveSpaceAfter);

/// How much of its space before a paragraph whose text follows the page breaks that start it
/// keeps above its first line, at the top of the page where that line starts, in the
/// compatibility modes before Word 2013, which keep any of it
/// (`mode::ModeRules::drops_space_after_page_break`). The first line comes after the last of
/// those breaks there ([`LeadingPageBreak::AfterBreak`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadingBreakSpace {
    /// None of it: the space stays above the line of the first break, on the page before. This
    /// is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    AboveBreak,
    /// The part of it that is larger than the space after of the paragraph before the breaks,
    /// as a paragraph with `w:pageBreakBefore` keeps ([`PageBreakBeforeSpace::AboveSpaceAfter`]),
    /// also after two breaks.
    ///
    /// - class: undocumented
    /// - status: measured
    AboveSpaceAfter,
}
quirk!(LeadingBreakSpace: AboveBreak, AboveSpaceAfter);

/// The size at which a run or a paragraph mark whose font size reads as 0 (`w:sz`, `w:szCs`)
/// is laid out and drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZeroFontSize {
    /// The size of 0 stays, and the run takes the default size of 10 pt, as a run without a
    /// size in any style does. This keeps F-Office's reading rather than asserting a behavior of
    /// the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    DefaultSize,
    /// The smallest size, half a point (`params::SMALLEST_FONT_SIZE`): the line of a paragraph
    /// that only such a run or mark holds is as high as at half a point, and its glyphs are
    /// drawn at that size.
    ///
    /// - class: undocumented
    /// - status: measured
    SmallestSize,
}
quirk!(ZeroFontSize: DefaultSize, SmallestSize);

/// What a `SAVEDATE` or `PRINTDATE` field without a date picture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedDateWithoutPicture {
    /// The field keeps its stored result, the last result that the file holds, because the
    /// form that the target gives it then is not known.
    ///
    /// - class: undocumented
    /// - status: unknown
    KeepsStoredResult,
    /// The field shows the date and time of the save or print: month, day and year without
    /// leading zeros, the hour of 12 without one, minutes and seconds of two digits and AM or
    /// PM, such as `11/25/2026 9:18:00 PM`. The time has whole minutes, so its seconds show
    /// `00`.
    ///
    /// - class: undocumented
    /// - status: measured
    DateAndTime,
}
quirk!(SavedDateWithoutPicture: KeepsStoredResult, DateAndTime);

/// The text that the target writes in its PDFs for a character of a symbol font, at U+F020 to
/// U+F0FF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolText {
    /// The character of the low byte, such as "§" for U+F0A7, but "•" for the Symbol bullet
    /// and the replacement character for a character that the font lacks. The variant follows
    /// from the parameters `params::SYMBOL_AREA` and `params::SYMBOL_BULLET`.
    ///
    /// - class: undocumented
    /// - status: derived
    LowByte,
    /// The Unicode character that a table of 12 Symbol and 14 Wingdings codes gives for the
    /// font and the code, such as "▪" for Wingdings A7, and otherwise the character of the
    /// symbol area itself, even where the font lacks it. A character of one byte in the
    /// Symbol or Wingdings font takes the table's text for its symbol, and otherwise reads
    /// as with `LowByte`.
    ///
    /// - class: undocumented
    /// - status: measured
    TableOrSymbol,
}
quirk!(SymbolText: LowByte, TableOrSymbol);

/// Which character Word writes in its PDFs for a paired bracket of a run that reads from right
/// to left (`w:rtl`). Word draws such a bracket with the mirrored glyph on every target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MirroredBracketText {
    /// The mirrored character, whose glyph Word draws: "(" for a ")" of the file.
    ///
    /// - class: undocumented
    /// - status: derived
    Mirrored,
    /// The character of the file: ")" for a ")" of the file, though the glyph drawn is "(".
    ///
    /// - class: undocumented
    /// - status: measured
    AsInFile,
}
quirk!(MirroredBracketText: Mirrored, AsInFile);

/// Which characters Word writes in its PDFs for a glyph of Arabic text that the font's layout
/// tables shaped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapedGlyphText {
    /// The lowest code point of the Arabic blocks that the font maps to the glyph, such as a
    /// presentation form for a letter in a joined form, or a ligature's own presentation form
    /// for the whole group; the letters of the group when the font maps none to it.
    ///
    /// - class: undocumented
    /// - status: derived
    LowestMappedCharacter,
    /// The characters of the document that the glyph stands for: its letter, and both letters
    /// of a lam with an alef that the font draws as one glyph.
    ///
    /// - class: undocumented
    /// - status: derived
    ClusterLetters,
}
quirk!(ShapedGlyphText: LowestMappedCharacter, ClusterLetters);

/// What a field of the body shows when Word prints the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyFieldResults {
    /// Compute the existing fields and unlocked REF paragraph-number results.
    ///
    /// - class: undocumented
    /// - status: measured
    ComputesFieldsAndReferences,
    /// Word computes a field of the body when it prints: `PAGE`, `NUMPAGES`, `PAGEREF`, the
    /// date fields, `DOCPROPERTY` and `STYLEREF` show the values of their rules, and an `IF`
    /// field and the other fields show their stored results.
    ///
    /// - class: undocumented
    /// - status: derived
    ComputesFields,
    /// Word computes no field of the body when it prints: a field with a stored result shows
    /// that result. A field without one shows its value, as with the other variant.
    ///
    /// - class: undocumented
    /// - status: measured
    ShowsStoredResults,
}
quirk!(BodyFieldResults: ComputesFields, ComputesFieldsAndReferences, ShowsStoredResults);

/// How a TOC-result hyperlink uses its selected character style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TocLinkStyle {
    /// Omit a directly selected built-in link style and equal direct color, underline
    /// and bold values, while preserving differing direct values.
    ///
    /// - class: undocumented
    /// - status: measured
    OmitsSelectedStyle,
    /// Keep the selected character style and every direct value, as every other run keeps
    /// them: the run's character style applies, and its direct properties apply above it
    /// (ECMA-376 Part 1, 17.7.2).
    ///
    /// - class: specification
    /// - status: specified
    KeepsSelectedStyle,
}
quirk!(TocLinkStyle: OmitsSelectedStyle, KeepsSelectedStyle);

/// What a field of a header or footer shows when Word prints the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(feature = "development"),
    expect(
        clippy::enum_variant_names,
        reason = "the variants keep the names that the profiles give them"
    )
)]
pub enum HeaderFieldResults {
    /// Word computes a field of a header or footer when it prints, as in the body with
    /// `BodyFieldResults::ComputesFields`, and an `IF` field also when it has a stored result.
    ///
    /// - class: undocumented
    /// - status: derived
    ComputesFields,
    /// Word computes a field of a header or footer as with `ComputesFields`, and the paragraph
    /// number of a `STYLEREF` field with `\n` too, as the paragraph number of a `REF` field
    /// with `\n`: 0 when the paragraph that the field finds has no list number, and else the
    /// rendered pattern of the paragraph's level without trailing periods.
    ///
    /// - class: undocumented
    /// - status: derived
    ComputesFieldsAndNumbers,
    /// Word computes the fields of a header or footer whose value comes from the pages, `PAGE`,
    /// `NUMPAGES`, `PAGEREF` and `STYLEREF`, and evaluates `IF` fields. Every other field with a
    /// stored result shows that result, such as a date field or `DOCPROPERTY`. A field without
    /// one shows its value, as with the other variant.
    ///
    /// - class: undocumented
    /// - status: measured
    ComputesPageFields,
}
quirk!(HeaderFieldResults: ComputesFields, ComputesFieldsAndNumbers, ComputesPageFields);

/// The time zone in which a date property is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyDateZone {
    /// A date property is written in UTC, as the file stores it, and a field without a date
    /// picture keeps its stored result.
    ///
    /// - class: undocumented
    /// - status: unknown
    Utc,
    /// A date property is written as its date in the time zone of the machine, at midnight: the
    /// time of day drops, and the date is the day before or after when the zone moves the time
    /// past midnight. A field without a date picture writes it as `d/M/yyyy`, such as
    /// `15/1/2026`.
    ///
    /// - class: undocumented
    /// - status: measured
    LocalDate,
}
quirk!(PropertyDateZone: Utc, LocalDate);

/// Which steps the page form of the writer's offset (`writer.offset` `"page_steps"`, with
/// `writer.offset_page_steps_hundred_thousandths`) takes on a page, by the page's size and its
/// section's orientation (`profile::writer_offsets`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageOffsetSizes {
    /// The profile's steps on every page, whatever its size: also the behavior of a
    /// writer that writes no place in steps of the page form, where a page's size moves no
    /// place.
    ///
    /// - class: undocumented
    /// - status: derived
    OneFactor,
    /// The steps that the page's paper form gives. A page of one of the sizes of
    /// `params::PAGE_4961_7016_STEPS` and the others, in that size's orientation, takes that
    /// size's steps across and down. A Letter page of
    /// 5,100 by 6,600 dots takes the steps across of `params::PAGE_5100_6600_ACROSS_STEPS`
    /// and the profile's steps, Letter's factor, down;
    /// a page of 6,600 by 5,100 dots takes Letter's factor across and down. Every other page
    /// takes, on each axis, the page entry of the paper form that the class rule gives it
    /// (`params::PAPER_FORM_CLASS_RULE`, `f_office_paint::paper_forms`).
    ///
    /// - class: undocumented
    /// - status: fitted
    PaperForms,
}
quirk!(PageOffsetSizes: OneFactor, PaperForms);

/// How the PDF writer takes the product of a place and its page's steps in the page form of its
/// offset (`writer.offset = "PageSteps"`), before it rounds the product to parts of a step
/// (`f_office_paint::OffsetProduct`, `profile::writer_offsets`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageOffsetProduct {
    /// The exact product of the place and the steps over the page's side.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// The product of the place's whole written dot and the page entry, `parts (s + c / D)`
    /// with `s` steps to the dot and `D` the page's side in whole dots, each held as the
    /// nearest binary32 number, so that a product near a rounding boundary of the parts takes
    /// the side that its binary32 number lies on. The written dots per inch are the profile's
    /// `writer.page_steps_per_inch`.
    ///
    /// - class: undocumented
    /// - status: derived
    Binary32,
}
quirk!(PageOffsetProduct: Exact, Binary32);

/// How the edge check of right-edge steps and the restarts of their segments count a glyph's
/// character spacing (`w:spacing w:val`) in its exact advance (`grid::EdgeSteps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharacterSpacingCount {
    /// As the length that the document gives.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// As the nearest whole number of units of `params::CHARACTER_SPACING_UNITS_PER_POINT` to
    /// it, half away from zero, so that a spaced glyph's exact advance is a little longer or
    /// shorter than its advance and its spacing. The device's steps keep the spacing as the
    /// document gives it.
    ///
    /// - class: undocumented
    /// - status: unknown
    NearestUnit,
}
quirk!(CharacterSpacingCount: Exact, NearestUnit);

/// How a glyph that starts a segment of right-edge steps (`GlyphSegments::FromRestart`)
/// counts its exact place from the segment's first glyph (`grid::EdgeSteps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartCount {
    /// With the advances of the glyphs before it in the segment as their sum in whole
    /// half-EMUs.
    ///
    /// - class: undocumented
    /// - status: derived
    RoundedAdvances,
    /// At the exact place that the edge check counts: with what rounding to whole half-EMUs took
    /// from each of those advances added and, on a justified line, the excess of each
    /// stretched space's exact share that the edge check counted in the segment
    /// (`EdgeShares::ExactFree`).
    ///
    /// - class: undocumented
    /// - status: unknown
    EdgeCheckPlaces,
}
quirk!(RestartCount: RoundedAdvances, EdgeCheckPlaces);

/// Which shares of a justified line's free space the edge check of right-edge steps counts in
/// the exact places of the glyphs after its stretched spaces (`grid::EdgeSteps`). The device's
/// steps and the drawn places keep the shares that the line spreads under both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeShares {
    /// The shares that the line spreads: each stretched space takes the free space over the
    /// stretched spaces, toward zero to a whole half-EMU.
    ///
    /// - class: undocumented
    /// - status: derived
    Spread,
    /// In the steps' first count, from the line's first glyph until they start again after a
    /// stretched space, the shares of the free space that the exact advances of the line's
    /// glyphs leave, rounded to whole parts of `params::SHARE_PARTS_PER_POINT` as the
    /// compatibility mode says (`ModeRules::share_rounding`). From that start on, the shares
    /// that the line spreads. Where the mode rounds the sum of the shares over the line, the
    /// restart of a segment does not end that count, and only a tab or another gap does.
    ///
    /// - class: undocumented
    /// - status: unknown
    ExactFree,
}
quirk!(EdgeShares: Spread, ExactFree);

/// Which length the PDF writer of a target that steps glyphs by whole dots
/// (`GridAdvances::RightEdgeSteps`) gives a text object as its character spacing (`Tc`), so
/// that the steps near it need no adjustment (`grid::TextObject`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriterSpacing {
    /// The excess of the steps over their widths that at least 20 of each 23 steps share
    /// exactly (`params::WRITER_SPACING_SHARE`), unrounded, and else 0. This keeps the
    /// arithmetic that F-Office had before the quirk.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    SharedStep,
    /// The excess of the object's first step over its first glyph's written width, written
    /// to a thousandth of a point (`params::WRITER_SPACING_STEPS`), when each of its first 7
    /// steps (`params::WRITER_SPACING_LOOKAHEAD`) lies less than a hundredth of a point from it
    /// (`params::WRITER_SPACING_BAND`), and else 0.
    ///
    /// - class: undocumented
    /// - status: measured
    FirstStep,
}
quirk!(WriterSpacing: SharedStep, FirstStep);

/// Which character spacing the PDF writer of a target that steps glyphs by whole dots
/// (`GridAdvances::RightEdgeSteps`) draws a text object's glyphs with, where `WriterSpacing`
/// gives the object the length that it decides its adjustments with (`grid::TextObject`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WrittenSpacing {
    /// The length that the writer decides its adjustments with. This keeps the arithmetic
    /// that F-Office had before the quirk.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    AsCounted,
    /// The spacing as the writer counts it, before `WriterSpacing::FirstStep` rounds it to a
    /// thousandth of a point, printed in points with `params::WRITER_SPACING_DIGITS`
    /// significant digits and at least `params::WRITER_SPACING_LEAST_DECIMALS` decimals, a
    /// dropped half away from zero: an excess of -1.512 pt draws as -1.51 pt, one of 0.01784 pt
    /// as 0.0178 pt. The writer decides each adjustment with that unrounded counted spacing
    /// rather than the thousandth-rounded value or the printed value, so it neither accumulates
    /// thousandth-rounding drift nor makes up what the printing drops.
    ///
    /// - class: undocumented
    /// - status: measured
    PrintedDigits,
}
quirk!(WrittenSpacing: AsCounted, PrintedDigits);

/// How much space `w:autoSpaceDE` and `w:autoSpaceDN` add between an East Asian character and an
/// adjacent Latin letter or digit, and whether the layout device steps that space in whole dots on
/// its own (`layout::measure::auto_space`, `layout::line::draw::steps_extra`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EastAsianAutoSpace {
    /// A quarter em of the first glyph's face for every face, summed into the glyph's advance.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    QuarterEm,
    /// A quarter em for an East Asian face or when `w:balanceSingleByteDoubleByteWidth` is set,
    /// and half of `OS/2` `xAvgCharWidth` scaled to the font size for an unbalanced non-East-Asian
    /// face, stepped in whole dots on its own by the layout device.
    ///
    /// - class: undocumented
    /// - status: measured
    AverageWidthHalf,
}
quirk!(EastAsianAutoSpace: QuarterEm, AverageWidthHalf);

/// How a target draws the glyphs of a run with a character scale (`w:w`), which it lays out
/// with advances of the scale (`text::look::scale`) on every target (`grid::Device::glyph_turn`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScaledGlyphs {
    /// At their normal width, upright.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Upright,
    /// Narrowed or widened by the factor N/A: A is the face's average width (`OS/2`
    /// `xAvgCharWidth`) at the drawn size in whole dots of the layout device, a half up, and N
    /// is A times the scale, rounded down, about each glyph's origin.
    ///
    /// - class: undocumented
    /// - status: derived
    AverageWidthDots,
}
quirk!(ScaledGlyphs: Upright, AverageWidthDots);

/// The size at which the device counts the steps of a glyph in a run with a character scale
/// (`w:w`), whose advances the layout scales at the run's nominal size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScaledSteps {
    /// At the size that the device draws, the nominal size at whole dots per em, as the steps
    /// of every other glyph.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    DrawnSize,
    /// At the run's nominal size: the run's first glyph takes its place from the edge check,
    /// and each later glyph lies as many whole dots further as its exact distance from the
    /// first glyph at the nominal size holds, rounded down, with no change for the drawn size.
    ///
    /// - class: undocumented
    /// - status: derived
    NominalSum,
}
quirk!(ScaledSteps: DrawnSize, NominalSum);

/// What a paragraph's top or bottom border of `w:val="none"` with a space does: a **none
/// border**, which draws no line (`props::Border::none`). A border of `nil` is no border on
/// every target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoneBorders {
    /// The paragraph has no such border: the side takes no space and splits no group of
    /// bordered paragraphs.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Dropped,
    /// The side keeps its space, as a border that draws a line of no width: below the group
    /// for a bottom border, above it for a top border.
    ///
    /// - class: undocumented
    /// - status: derived
    KeepSpace,
}
quirk!(NoneBorders: Dropped, KeepSpace);

/// The unit in which a target holds the width of the line of a paragraph's, a table's or a
/// cell's border, `w:sz`, before it takes the thin lines and the gaps of a compound style from
/// it and rounds each line down to whole dots. A table border's cut width is also the room that
/// it takes in the rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderWidthUnit {
    /// Eighths of a point, as `w:sz` gives the width.
    ///
    /// - class: specification
    /// - status: derived
    #[default]
    EighthPoints,
    /// Whole twips, cut toward zero: a line of 3 eighths, 7.5 twips, is 7 twips and draws 2
    /// dots on a device of 600 dots an inch, where its exact width would round down to 3. An
    /// odd number of eighths loses half a twip, and the line draws one dot less wherever its
    /// exact width lies less than 5/24 of a dot above a whole dot, such as 25, 27, 49 and 51
    /// eighths. The thin lines and the gaps of a medium gap style come from the cut line.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeTwips,
}
quirk!(BorderWidthUnit: EighthPoints, WholeTwips);

/// What a target draws of the border of the empty paragraph that ends a section before a section
/// that starts on a new page, which stays on its page also when it does not fit there: the
/// **section end border**.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SectionEndBorders {
    /// The border, as for any paragraph.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Drawn,
    /// No line of it: the paragraph has no border, with a bottom line or four sides, where the
    /// paragraph and its border fit, where only its line fits and where its line does not fit.
    /// A paragraph with text that ends the section, and an empty paragraph that ends none, draw
    /// theirs.
    ///
    /// - class: undocumented
    /// - status: measured
    Dropped,
}
quirk!(SectionEndBorders: Drawn, Dropped);

/// The font that Word draws a missing font with when nothing stands for it: no font table
/// alternate, no first font of a list, no font of an East Asian character set, no family
/// substitute of the target and no base family of a suffixed font name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MissingFontFallback {
    /// Calibri in a document with a theme, and Cambria without one.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    ByTheme,
    /// Cambria when the font table has no entry for the font or its entry's font class
    /// (`w:family`) is `roman`, and Calibri for an entry of another class or of none, with or
    /// without a theme.
    ///
    /// - class: undocumented
    /// - status: derived
    ByFontTable,
}
quirk!(MissingFontFallback: ByTheme, ByFontTable);

/// The font that Word draws the complex script text of a run with, such as Arabic and Hebrew
/// letters, when the run's complex script font is missing and neither a font table alternate
/// nor the first font of a list stands for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingComplexFont {
    /// Arial. This keeps F-Office's existing choice rather than asserting a behavior of the
    /// targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Arial,
    /// By the font's font table entry, which counts only for a name of at most 31 UTF-16 code
    /// units: Times New Roman without an entry; for an entry of the class `roman`, Sakkal
    /// Majalla when it names the Arabic script and Times New Roman otherwise; for an entry of
    /// another class or of none, Arial when it names a complex script and Calibri otherwise.
    /// The entry names a script by its character set or by the code pages of its font
    /// signature.
    ///
    /// - class: undocumented
    /// - status: measured
    ByFontTable,
}
quirk!(MissingComplexFont: Arial, ByFontTable);

/// The face that Word draws the other characters of a run's complex script text with, those
/// that are not letters of a complex script (such as spaces, punctuation and digits), when the
/// run's complex script font is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingComplexOthers {
    /// The face of the run's complex script letters. This keeps F-Office's existing choice
    /// rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    LettersFace,
    /// The face of the missing font's Latin text: its font table alternate, the font of an East
    /// Asian character set that its font table entry names, or the fallback of a missing font
    /// ([`MissingFontFallback`]), with the target's substitute of the family first. For a name
    /// too long for its font table entry to count, the fallback of a missing font without an
    /// entry; in a list label whose font's font table entry has a font signature without the
    /// code page 1252, Times New Roman; else where the entry's font signature names the code page
    /// of the script of the run's bidi language, the face of the letters.
    ///
    /// - class: undocumented
    /// - status: measured
    LatinFallback,
}
quirk!(MissingComplexOthers: LettersFace, LatinFallback);

/// Whether a paragraph takes room below its last line for the faces that the line's fit measures
/// its lines' characters with where they are not the faces that draw them: the face of the
/// missing font's Latin text for the other characters of a missing complex script font that
/// keep the letters' face (`MissingComplexOthers::LatinFallback`), and the face that a
/// direction mark (U+200E, U+200F), which draws nothing, takes as a character of its run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitRoomPlace {
    /// It takes none: its lines take the height that the faces that draw them give. This keeps
    /// F-Office's existing layout rather than asserting a behavior of the targets that choose
    /// it.
    ///
    /// - class: undocumented
    /// - status: derived
    Ignored,
    /// Below its last line on each page, the content after the paragraph lies lower, without
    /// moving a line of it, by the sum over its lines on that page of the room by which those
    /// faces, beside the line's own faces, make the line's box of its spacing taller, as the
    /// line's multiple scales it. A space does not count, as it does not size a line that holds
    /// anything else.
    ///
    /// - class: undocumented
    /// - status: measured
    BelowParagraph,
}
quirk!(FitRoomPlace: Ignored, BelowParagraph);

/// The face that Word draws a character with when the face of the character's slot lacks it
/// (its substitute face).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubstituteFaces {
    /// Only an East Asian character of the East Asian slot changes face: it takes the first
    /// face of the East Asian list that has it, and every other character keeps the slot's
    /// face. This keeps F-Office's existing choice rather than asserting a
    /// behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    EastAsianList,
    /// A character of a block of the target's table takes the table's face: by the block and
    /// the slot face's family for Hangul (Batang under Times New Roman and four East Asian
    /// faces) and the parenthesized numbers (Yu Gothic under Times New Roman and two East Asian
    /// faces), and otherwise by the
    /// block and the face's PANOSE class (monospaced, sans or roman). A character outside the
    /// table's blocks, of a Latin slot or of the East Asian slot but not of an East Asian
    /// script, takes the first face of its group that has it, by the class of its slot's face: a shape
    /// (an arrow, box drawing, a block element, a geometric shape or a spacing modifier letter)
    /// the class face, then Cambria Math, then Segoe UI Symbol; a symbol (general punctuation,
    /// a letterlike symbol, a number form, a mathematical operator or a technical symbol)
    /// Cambria Math, then MS Gothic under a sans face or MS Mincho under the others, then Segoe
    /// UI Symbol. Spaces, control and format characters, private use and pictorial faces stay
    /// out. Other characters take
    /// the East Asian list. A character of the East Asian slot whose face has no East Asian
    /// code page and is not Times New Roman takes MS Mincho when MS Mincho has it, whether
    /// the slot's face has it or not.
    ///
    /// - class: undocumented
    /// - status: measured
    ByBlock,
}
quirk!(SubstituteFaces: EastAsianList, ByBlock);

/// What Word draws a missing **suffixed font name** with: a family that the target has, a space
/// and the suffix of a Windows character set (`CE`, `CYR`, `Greek`, `Baltic` or `TUR`), such as
/// `Times New Roman CYR`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SuffixedFontNames {
    /// Nothing stands for the name: it is a missing font like any other.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Missing,
    /// The family before the suffix stands for the name, after the target's family
    /// substitute. When the name's font table entry gives the suffix's character set
    /// (`w:charset`), the run's characters outside Windows code page 1252 take other faces:
    /// letters Calibri, the marks of General Punctuation Arial, and the numero sign Cambria
    /// Math.
    ///
    /// - class: undocumented
    /// - status: derived
    DrawBase,
}
quirk!(SuffixedFontNames: Missing, DrawBase);

/// Which clustered column charts a target draws, and where it puts the **plot area** of each
/// in its frame (`chart::Columns`, `layout/chart.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartPlotArea {
    /// Only Word's default chart: a title, a legend at the bottom, the automatic layout and
    /// the automatic scale with no value below zero; its plot area from the numbers of that
    /// chart in Calibri (`CHART_PLOT_RIGHT` to `CHART_BOTTOM_PER_SIZE`).
    ///
    /// - class: undocumented
    /// - status: measured
    #[default]
    DefaultChart,
    /// Each drawn case of the chart model: the legend at the bottom, the top, the left or the
    /// right or none, a title or none, the automatic or a manual layout, and a scale that the
    /// axis sets or that goes below zero; its plot area from the lines and the ascent of the
    /// labels' font (`CHART_LINES_*`). A chart with an
    /// axis title or with value labels in a number format other than General, and any other
    /// chart outside that scope that `DefaultChart` draws, keeps the plot area of
    /// `DefaultChart`. It also draws a line chart without a legend in the plot area of the
    /// clustered column chart with the same data, with the lines and markers that its series
    /// set or that the chart's style gives them, each marker on the device's dots.
    ///
    /// - class: undocumented
    /// - status: measured
    FontLines,
}
quirk!(ChartPlotArea: DefaultChart, FontLines);

/// How many major units the automatic scale of a clustered column chart's value axis may take
/// (`chart::Columns`, `layout/chart.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartAxisRoom {
    /// At most `CHART_AXIS_STEPS`, whatever the room of the plot area and the size of the
    /// labels. This is F-Office's earlier layout, which no measurement on these targets has
    /// checked against large labels or short plot areas.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Values,
    /// At most as many as the labels' single lines that fit the plot area's height less
    /// `CHART_AXIS_LABEL_ROOM`, at least one, and at most `CHART_AXIS_STEPS`, for a chart whose
    /// plot area comes from the lines of its labels' font (`ChartPlotArea::FontLines`): larger
    /// labels and a shorter plot area take fewer and larger units. The height is that of the
    /// plot area whose category labels below take one upright line, before they are wrapped or
    /// turned. A deleted value axis (`c:delete val="1"`), which has no labels, takes at most as
    /// many as leave room for `CHART_DELETED_AXIS_LINES` more single lines of the chart text in
    /// the height of the automatic plot area without category labels below it, also where the
    /// plot area has a manual inner box.
    ///
    /// - class: undocumented
    /// - status: measured
    LabelLines,
}
quirk!(ChartAxisRoom: Values, LabelLines);

/// Whether a drawn clustered column chart draws the data labels that show its series' values
/// (`chart::SeriesLabels::Values`: the values alone at the default position or the outer end,
/// in General).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartDataLabels {
    /// None: the chart is drawn without its data labels, with a warning.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    LeftOut,
    /// Each label in a text box with the insets of its labels' `a:bodyPr`, centered on its bar
    /// and a fixed gap from the bar's end: the baseline lies the gap, the box's top inset and the
    /// face's win descent above the end of a bar at or above the axis' crossing, and the gap, the
    /// top inset and the ascent of the face's single line below the end of a bar under it. The
    /// bottom inset does not move a label.
    ///
    /// - class: undocumented
    /// - status: unknown
    OuterEnd,
}
quirk!(ChartDataLabels: LeftOut, OuterEnd);

/// Which **automatic title** a chart shows that has no title of its own (`c:title`) and does
/// not delete its automatic title (`c:autoTitleDeleted` missing or `0`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartAutomaticTitle {
    /// Not known: F-Office does not draw such a chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// At most the name of the chart's only series: a chart of more than one series, in all of
    /// its groups, of one series without a name (`c:tx`), or without `c:autoTitleDeleted`
    /// shows no title. A chart of one named series that writes `c:autoTitleDeleted` with the
    /// value `0` shows the series' name, which F-Office does not draw.
    ///
    /// - class: undocumented
    /// - status: measured
    OnlySeriesName,
}
quirk!(ChartAutomaticTitle: Unknown, OnlySeriesName);

/// The **style look** of a chart that names no chart style or style 2: what its elements
/// without properties of their own draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartStyleLook {
    /// Not known: a bar series without a fill gives no chart, and a gridline, an axis or the
    /// chart area without properties draws no line.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The look of chart style 2: a bar series without a fill takes the style's color of its
    /// place, as a line series does; the major gridlines, both axis lines and the chart area's
    /// outline without properties are the theme's first line style, in the text color tinted
    /// to 75 % and then the style's own modifiers of its placeholder color; the chart area
    /// without properties is filled with the background color; and the tick marks outside an
    /// axis are a third of the label face's win ascent at the label size long, from the axis
    /// line's middle, in the axis line's look.
    ///
    /// - class: undocumented
    /// - status: measured
    StyleTwo,
}
quirk!(ChartStyleLook: Unknown, StyleTwo);

/// The **title text** of a chart: how a chart draws the text of its own title (`c:title`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartTitleText {
    /// Not known: a title of its own keeps its room above the plot area and its text is not
    /// drawn, and a title whose size is neither in its first run nor in its own text properties
    /// gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Each paragraph of the title's rich text, or the cached text of its reference, is one
    /// line, centered on the frame by the sum of its advances. The first line's baseline lies
    /// the title's single line less its win descent below 7.50 pt under the frame's top, and
    /// each further line one single line lower. The face, the bold and the size are those of
    /// the title's first run, else of its rich text's paragraph default, else of its own text
    /// properties, else of the chart's text; a title that writes none of them is bold at 10 pt.
    ///
    /// - class: undocumented
    /// - status: measured
    Drawn,
}
quirk!(ChartTitleText: Unknown, Drawn);

/// The **title placeholder** of a chart: the text of a title of its own (`c:title`) that has
/// no text (`c:tx`), which depends on the language of Word's interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartTitlePlaceholder {
    /// Not known: the title keeps its room above the plot area and has no text.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The English interface: the cached name of the chart's series when it has one named
    /// series (`c:tx`) in all of its groups, and else "Chart Title". A chart of one named series
    /// whose name caches no text keeps the title's room and draws no text.
    ///
    /// - class: undocumented
    /// - status: measured
    English,
}
quirk!(ChartTitlePlaceholder: Unknown, English);

/// The **scatter charts**: whether a chart whose plot area holds a scatter group
/// (`c:scatterChart`) is drawn, and how its x axis takes its units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartScatter {
    /// Not known: a chart with a scatter group gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A scatter group of straight lines and markers (`c:scatterStyle val="lineMarker"`) is
    /// drawn as the line chart of its y values, with its x values on a value axis across the
    /// bottom. The x axis takes the automatic scale of the y axis over the x values, with at
    /// most as many units as the frame's width less 22 pt holds at 7.5 advances of the
    /// labels' zero each, and at least one and at most ten. The plot area ends half the width of
    /// the last x label left of the line chart's, each x label is centered on its value's
    /// place, and each point lies at its x value's share across the plot area.
    ///
    /// - class: undocumented
    /// - status: measured
    Drawn,
}
quirk!(ChartScatter: Unknown, Drawn);

/// The **data labels** of a scatter chart's points (`c:dLbls`): whether they are drawn, and
/// where.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartScatterLabels {
    /// Not known: a scatter chart is drawn without its data labels.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// They stand beside their points as a line chart's: right of them without a position. The
    /// category name of a label is the x value of its point. Without a number format of the
    /// label's own, each value is written in the format of its own cache; a label's own format
    /// writes both. A point outside the plot area keeps its label, and each label's text box
    /// moves the least way that keeps it inside the chart.
    ///
    /// - class: undocumented
    /// - status: measured
    BesidePoints,
}
quirk!(ChartScatterLabels: Unknown, BesidePoints);

/// The **horizontal bar charts**: whether a chart whose plot area holds a bar group of
/// horizontal bars (`c:barChart` with `c:barDir val="bar"`) is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartHorizontalBars {
    /// Not known: a chart of horizontal bars gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A clustered group of horizontal bars is drawn as its column chart twin turned: the
    /// plot area keeps the twin's top and bottom, its left edge lies after the widest category
    /// label as the twin's lies after the widest value label, and it ends half the width of the
    /// last value label left of the twin's right edge. The value axis across the bottom takes
    /// its units as a scatter chart's x axis does, from the frame's width and the labels' zero.
    /// The categories' bands run up from the bottom, the series' bars stand in each band from
    /// the bottom up with the bars, gaps and overlaps of a column, and the legend stands beside
    /// the twin's plot area and names the series in the reverse order. A data label at the outer end starts the data label gap and
    /// its box's left inset beyond its bar's end, or ends them before the end of a bar below the
    /// crossing, and its box is centered on the bar up and down with the face's single line.
    ///
    /// - class: undocumented
    /// - status: derived
    Turned,
}
quirk!(ChartHorizontalBars: Unknown, Turned);

/// The **pie charts**: whether a chart whose plot area holds a pie group (`c:pieChart`) is
/// drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartPies {
    /// Not known: a pie chart gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A pie of automatic layout is drawn as the largest circle centered in its plot area: the
    /// frame less 11 pt on each side, a title's lines in its own face and 20 pt at the top, and
    /// the legend's room on its side, with no label's line on any edge. Each point of the first
    /// series is a slice that starts where the one before it ends, the first at the group's
    /// first slice angle clockwise from the top, and spans its share of the series' sum
    /// clockwise, in the point's own fill or the series'. The legend names the points. When
    /// the data labels may stand outside the circle (at the outer end, the best fit or the
    /// default position), the circle's radius with 11 pt is 7/8 of the largest circle's with
    /// it; labels at the center stand with their text box's center at half the radius on the
    /// slice's bisector.
    ///
    /// - class: undocumented
    /// - status: measured
    Inscribed,
}
quirk!(ChartPies: Unknown, Inscribed);

/// The **3-D pie charts**: whether a chart whose plot area holds a 3-D pie group
/// (`c:pie3DChart`) is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartPies3D {
    /// Not known: a 3-D pie chart gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The plot area of a 3-D pie of automatic layout, which is a pie's, is one picture of
    /// pixels at 200 per inch with eight samples a pixel: the pie of thickness 0.24 of its
    /// radius in perspective, at the view's tilt with an angle of view of half its
    /// perspective down the picture, looked at in the center of its bottom face from as near
    /// as the figure fits the picture with 1.39% of its width and height at each side. Its
    /// slices are cut as a pie's with the view's turn as the first slice angle.
    ///
    /// - class: undocumented
    /// - status: measured
    Picture,
}
quirk!(ChartPies3D: Unknown, Picture);

/// The **3-D column charts**: whether a chart whose plot area holds a 3-D bar group
/// (`c:bar3DChart`) of clustered columns of box shape, seen with right-angle axes, is drawn, and
/// how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartColumns3D {
    /// Not known: a 3-D column chart gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The floor, the walls' gridlines and the columns are one picture of pixels at 200 per
    /// inch with eight samples a pixel, in an oblique projection: each unit of depth goes the
    /// sine of the turn to the right and the sine of the tilt up. The front of the floor and
    /// the walls has the shape of a 2-D column chart's plot area, its columns those of a 2-D
    /// clustered chart; a column is its front's width times the depth percentage deep and
    /// stands in the middle of the floor, which is the column's depth and the gap depth deep.
    /// The value axis ends at the largest value rounded up to its unit. The figure with a margin
    /// at each side and a room beyond the depth is scaled to the largest box that fits the plot
    /// area; the picture has that box's pixels rounded up and one more, which the figure fills.
    ///
    /// - class: undocumented
    /// - status: measured
    Picture,
}
quirk!(ChartColumns3D: Unknown, Picture);

/// The **outer shadows of shapes**: whether a shape's own outer shadow (`a:outerShdw`) of the
/// shape's size and not skewed is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeShadows {
    /// Not known: the shadow is not drawn, with a warning.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A shadow with a blur or an alpha below 100% is one picture of pixels before the shape:
    /// the shape's fill and line moved by the shadow's distance in its direction, blurred by a
    /// Gaussian of a third of the blur radius, in the shadow's color, its alpha the shadow's.
    /// The picture has 200 pixels per inch over the least whole number that lets the radius
    /// span at most 8 pixels, and its box is the moved outline, each edge rounded to 0.12 pt,
    /// grown by the radius rounded up to 0.12 pt and 0.12 pt more. An opaque shadow without a
    /// blur is the shape's fill and line moved, in the shadow's color.
    ///
    /// - class: undocumented
    /// - status: measured
    Picture,
}
quirk!(ShapeShadows: Unknown, Picture);

/// The **pattern fills of shapes** (`a:pattFill`): whether the area of a shape and its line
/// with a pattern fill are drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PatternFills {
    /// The area has no fill, and a line with a pattern fill is drawn in its foreground color,
    /// each with a warning. This is F-Office's own layout.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    LeftOut,
    /// The area, and a line with a pattern fill, are filled with copies of one picture of the
    /// preset's eight by eight cells, two by two pixels each, one copy on each square of eight
    /// cells from the page's top left corner, upright whatever the shape's turn. Three presets
    /// mix a third color beside their diagonals, and a translucent color keeps its opacity as
    /// the pixels' alpha and its channels as Word writes them after round trips through the
    /// opacity.
    ///
    /// - class: undocumented
    /// - status: measured
    Tiled,
}
quirk!(PatternFills: LeftOut, Tiled);

/// The **outer shadows of a chart's shapes**: whether the outer shadows (`a:outerShdw`) that a
/// chart's series give their columns and bars, and its points give their slices, are drawn, and
/// how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartShadows {
    /// Not known: the shadows are left out.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Each shape that the chart draws as one path casts one shadow: all the columns or bars of
    /// a series, or one slice. All shadows of a chart group come before all its shapes, inside
    /// the plot area's clip of the lines for columns and bars and inside the chart's frame for
    /// slices. A shadow with a blur or an alpha below 100% is one picture by the rule of a
    /// shape's shadow, of the outline's exact bounds scaled about its alignment point, each
    /// rounded edge held one step inside the clip, and drawn with its right and bottom edges
    /// half a pixel in; an opaque one without a blur is the paths moved.
    ///
    /// - class: undocumented
    /// - status: measured
    Picture,
}
quirk!(ChartShadows: Unknown, Picture);

/// The **translucent paint**: how a solid color with an opacity below a whole (an `a:alpha` of
/// a DrawingML color, the `opacity` of a VML fill) paints, in a shape's fill and line, a
/// picture's fill and line, a chart's fills, lines and markers, the fill of a text's letters
/// and the letters of a VML text path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslucentPaint {
    /// F-Office's earlier reading: the color mixed with white at its opacity, drawn opaque, as
    /// it shows over a white page; it hides what lies under it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    OnWhite,
    /// The color laid over what lies under it at its opacity, each item of the paint in a
    /// layer of its own, as each letter of a VML text path is one fill. Word's PDF writes the
    /// color as it is and the opacity in whole 255ths (`ca` for a fill, `CA` for a stroke), and
    /// a page shows the paint under it through it.
    ///
    /// - class: undocumented
    /// - status: derived
    Layered,
}
quirk!(TranslucentPaint: OnWhite, Layered);

/// The **outer shadows of pictures**: whether a picture's own outer shadow (`a:outerShdw` of
/// `pic:spPr`) of the picture's size and not skewed is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PictureShadows {
    /// Not known: the shadow is not drawn, with a warning.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The shadow is that of the picture's frame, drawn as a shape's shadow is
    /// ([`ShapeShadows::Picture`]): the picture's box filled and its line, whole, whatever
    /// the picture's pixels show.
    ///
    /// - class: undocumented
    /// - status: derived
    Frame,
}
quirk!(PictureShadows: Unknown, Frame);

/// The **aspect ratio of pictures**: whether a picture of a drawing (`wp:inline` or `wp:anchor`)
/// keeps its frame's aspect (`wp:extent`) or fits its drawn size's aspect (`pic:spPr/a:xfrm/a:ext`)
/// inside the frame cut to whole twips from its top left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PictureAspect {
    /// Keeps the frame's aspect (`wp:extent`), scaled to fit inside whole twips.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    FrameExtent,
    /// Fits the aspect of `pic:spPr/a:xfrm/a:ext` (when positive on both axes) inside the frame
    /// (`wp:extent`) cut to whole twips, from the frame's top left corner; its line, shadow,
    /// and rotation follow that fitted box.
    ///
    /// - class: undocumented
    /// - status: measured
    DrawnExtent,
}
quirk!(PictureAspect: FrameExtent, DrawnExtent);

/// The **shadows of text**: whether the shadow of a run's text (`w14:shadow`) takes room in its
/// line, and how much.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextShadows {
    /// Not known: the shadow takes no room.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The shadow takes the share (size / 72 pt)^0.7 of its blur radius and its distance, at
    /// the run's line size (the full size of a superscript), whatever its face. Its line's
    /// ascent grows by the scaled blur less the scaled offset down and its descent by the
    /// scaled blur plus that offset, neither by less than 0, for a sharp shadow as for a blurred
    /// one, and a multiple spacing scales that room with the line.
    ///
    /// - class: undocumented
    /// - status: measured
    Scaled,
}
quirk!(TextShadows: Unknown, Scaled);

/// The **turns of pictures**: how a picture whose shape is rotated (`a:xfrm rot` of its
/// `pic:spPr`) is drawn, and the box that it takes on its line and in the text around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PictureTurns {
    /// Not known: a picture rotated by whole quarter turns is drawn turned in the room of its
    /// unturned frame, and one rotated by another angle is left out, with a warning. A cropped
    /// picture that a group or a VML shape rotates by another angle is drawn upright, with a
    /// warning.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A picture is drawn rotated by its angle about the centre of its box, and the part of it
    /// inside its crop with it, also where the rotation is that of a group. The box is the
    /// frame turned by the nearest whole quarter turn, a half to the next one: the frame, or
    /// the frame with its width and height swapped about its centre when that quarter turn is
    /// odd (from 45° to below 135° after a half turn). An inline picture takes the box with its
    /// effect extent around it as its room on the line, and a floating picture with square or
    /// top and bottom wrapping keeps the text out of the box with its effect extent and wrap
    /// distances around it.
    ///
    /// - class: undocumented
    /// - status: derived
    SwappedBox,
}
quirk!(PictureTurns: Unknown, SwappedBox);

/// The **clip of an inline picture**: what of a picture in a line shows where the picture,
/// turned or in a line lower than it, reaches past its line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlinePictureClip {
    /// Not known: the picture shows whole.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The picture shows nothing above or below its line's box: from the top of the line's
    /// space before, on a paragraph's first line, to the bottom of its space after, on its last
    /// line, where the next line's box starts. A picture in a text box or a frame is not cut to
    /// its line but to the box, on all four sides: a text box's text area, inside its insets and
    /// its line, and a frame's box. This cuts a DrawingML picture only: a VML picture and the
    /// picture of an OLE object show whole, past their line, their box and their table cell.
    ///
    /// - class: undocumented
    /// - status: derived
    LineBox,
}
quirk!(InlinePictureClip: Unknown, LineBox);

/// The **line of a chart's area**: when the line of a chart's area (`c:spPr` of
/// `c:chartSpace`) is painted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartAreaLine {
    /// F-Office's earlier reading: right after the area's fill, before the rest of the chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    WithFill,
    /// After the rest of the chart: its plot area, gridlines, series, axes, texts and legend.
    ///
    /// - class: undocumented
    /// - status: derived
    Last,
}
quirk!(ChartAreaLine: WithFill, Last);

/// The **clip of an inline chart**: what of a chart in a line shows where the chart, or the
/// line of its area, reaches past its line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineChartClip {
    /// F-Office's earlier reading: the chart shows whole.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Whole,
    /// An inline chart outside a text box, a frame and a table cell shows nothing above or
    /// below the box of its line, the box that cuts an inline picture: from the top of the
    /// line's space before, on a paragraph's first line, to the bottom of its space after, on
    /// its last line, each on the nearest device dot, a half up. Across, it shows whole.
    ///
    /// - class: undocumented
    /// - status: derived
    LineBox,
}
quirk!(InlineChartClip: Whole, LineBox);

/// The **order of the axis line across**: when a chart of lines or of scatter points paints the
/// line of its axis across the bottom against its series' lines and markers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartAxisOrder {
    /// Not known: after the series' lines and markers, as after a column chart's bars.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Before the series' lines and markers of a line chart or a scatter chart, so that a line
    /// at the axis' lowest value covers the axis line; after a column chart's bars.
    ///
    /// - class: undocumented
    /// - status: measured
    BeforeLines,
}
quirk!(ChartAxisOrder: Unknown, BeforeLines);

/// The **slice outline**: whether a pie's slice is drawn with the line that its point's shape
/// properties write (`a:ln` of the `c:spPr` of its `c:dPt`), or its series' when the point
/// writes none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartSliceOutline {
    /// Not known: a slice is drawn without an outline.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Each slice of a flat pie is stroked after its fill along its own edge, with its line's
    /// width and color and round joins where the line writes no join or `a:round`; a point whose
    /// shape properties write no line has no outline, even when its series writes one.
    ///
    /// - class: undocumented
    /// - status: measured
    RoundJoins,
}
quirk!(ChartSliceOutline: Unknown, RoundJoins);

/// The **display units** of a chart's value axis (`c:dispUnits`): whether the values of the
/// series on the axis show divided by its unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartDisplayUnits {
    /// Not known: the chart shows its whole values.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The chart is laid out as the same chart with the values of each series divided by the
    /// unit of the value axis that it stands on: its scale, gridlines, bars, axis labels and
    /// data labels are those of the divided values.
    ///
    /// - class: undocumented
    /// - status: measured
    Divided,
}
quirk!(ChartDisplayUnits: Unknown, Divided);

/// The **unit label** of a chart's value axis (`c:dispUnitsLbl` of its `c:dispUnits`): whether it
/// is drawn, and where.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartUnitLabel {
    /// Not known: the label and its room are left out.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The label of a value axis at the plot area's left, read upward, takes the room of an
    /// automatic value axis title. With an automatic layout it stands as that title across, and
    /// its text ends a fixed distance below the plot area's top; placed by hand, it stands at
    /// the corner of its manual layout as a value axis title placed by hand.
    ///
    /// - class: undocumented
    /// - status: measured
    TopOfAxis,
}
quirk!(ChartUnitLabel: Unknown, TopOfAxis);

/// The **smooth lines** of a line chart's or a scatter chart's series (`c:smooth` true): whether
/// they are drawn, and the curves that they take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartSmoothLines {
    /// Not known: a chart with a smoothed series gives no chart, and so does a scatter group of
    /// smooth lines and markers (`c:scatterStyle val="smoothMarker"`).
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A smoothed series is drawn through its points by a cubic Bézier curve between each two
    /// points, in page space. The curve leaves each point along its tangent: at an inner point
    /// the difference of its two neighbors over `CHART_SMOOTH_INNER_PARTS`, at the series' first
    /// and last point the difference of it and its neighbor over `CHART_SMOOTH_END_PARTS`. Each
    /// curve's control points lie its two tangents away from its ends, scaled down together so
    /// that the longer one reaches no farther than its chord over `CHART_SMOOTH_REACH_PARTS`.
    /// The series' own `c:smooth` decides, and a scatter group of smooth lines and markers is
    /// drawn as one of straight lines and markers.
    ///
    /// - class: undocumented
    /// - status: measured
    Curves,
}
quirk!(ChartSmoothLines: Unknown, Curves);

/// The **boxes** of a chart's title, its axis titles and its unit labels (`c:spPr`): whether their
/// fill and their outline are drawn, and where.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartTitleBoxes {
    /// Not known: a title is drawn without its fill and its outline.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The box stands around the lines of the title, `CHART_TITLE_CORNER_LEFT` past the ends of
    /// the widest one and `CHART_TITLE_CORNER_TOP` past the first and the last one, and turns
    /// with them. Its outline is centered on its edges, in its dash. The box takes no room: the
    /// title and the plot area stand as without it.
    ///
    /// - class: undocumented
    /// - status: measured
    AroundText,
}
quirk!(ChartTitleBoxes: Unknown, AroundText);

/// The **trendlines** of a chart's series (`c:trendline`): whether they are drawn, and where.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartTrendlines {
    /// Not known: a scatter chart with a trendline gives no chart, and another chart is drawn
    /// without its trendlines, with a warning.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The trendlines of a series of columns, bars, lines or scatter points are drawn over all
    /// series, each by the least squares of the points that are not blank, stacked ones at their
    /// sums. A series on a category axis counts its categories 1, 2, 3 and on, and on a date axis
    /// its days. The line runs from the first x value less `c:backward` to the last one and
    /// `c:forward`, to which the axes grow, and shows only inside the plot area. A curve is cut
    /// into pieces of `CHART_TRENDLINE_PIECE`. An exponential curve and a power count the
    /// logarithms of the values, a power and a logarithm those of x, and a point without one
    /// leaves no line. A moving average stands on the bars of its series. The label stands
    /// `CHART_TRENDLINE_LABEL_GAP` left of the line's end, and its legend entry after those of all
    /// series.
    ///
    /// - class: undocumented
    /// - status: measured
    LeastSquares,
}
quirk!(ChartTrendlines: Unknown, LeastSquares);

/// The **strokes of a line chart's series lines**: which caps, joins, widths and dashes of a
/// series' line (`a:ln` of its `c:spPr`) are drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartLineStrokes {
    /// Not known: only a line with its width, round caps, round joins and no dash is drawn,
    /// and another gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A cap or a join that the line leaves out is round, and a width that it leaves out is
    /// the chart style's, as a series without properties takes them. A preset dash
    /// (`a:prstDash`) is drawn from a dash at the line's start, with the preset's dashes and
    /// gaps in widths of the line: each dash one width shorter and each gap one width longer,
    /// so that with its round caps a dash covers its length; a dot is a dash of length 0, a disc.
    /// The dashes run on along the line through its points.
    ///
    /// - class: undocumented
    /// - status: derived
    StyleRound,
}
quirk!(ChartLineStrokes: Unknown, StyleRound);

/// The **compound chart lines**: how a series line of a line chart whose line (`a:ln` of its
/// `c:spPr`) has a compound type (`cmpd` other than `sng`) is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartCompoundLines {
    /// Not known: a compound series line is drawn as one line of its width.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A compound series line is drawn as the bands of its compound type, with the parts of a
    /// straight compound line across its width, from the side of the normal `(dy, -dx)` of its
    /// direction from its first point to its last, in page coordinates from the top, to the
    /// other. Each edge of a band follows the line at its distance from it: on the outer side of
    /// a bend it goes round the bend's point on an arc of radius that distance, and on the inner
    /// side it stops where its two moved pieces cross. One half disc of the line's full width
    /// lies beyond each end. Each dash of a dashed line is such a line with its own half discs,
    /// and the series' legend key is a straight piece of it.
    ///
    /// - class: undocumented
    /// - status: measured
    Bands,
}
quirk!(ChartCompoundLines: Unknown, Bands);

/// The **looks of a line chart's markers**: which forms of a series' marker (`c:marker`) are
/// drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartMarkerLooks {
    /// Not known: only a marker that writes its symbol and its whole look (a solid fill, and an
    /// outline of a solid fill with its width), or a marker of a series without properties that
    /// writes no look, is drawn, and another gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A part that the marker leaves out is the chart style's: no symbol is the style's symbol
    /// of the series' place, no fill or no outline is the series' color, and an outline without
    /// a width is as wide as the theme's first line style. An outline of `a:noFill` is not
    /// painted, and an outline's `a:prstDash val="solid"` is a solid outline.
    ///
    /// - class: undocumented
    /// - status: derived
    StyleParts,
}
quirk!(ChartMarkerLooks: Unknown, StyleParts);

/// The **deleted value axis** of a drawn chart (`c:delete val="1"` of `c:valAx`): whether a
/// chart of clustered columns, clustered horizontal bars or lines whose value axis is deleted is
/// drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartDeletedAxis {
    /// Not known: a chart whose value axis is deleted gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The deleted axis draws no labels, no line and no tick marks, and gridlines only where
    /// its `c:majorGridlines` is written. The value scale and the plot area's top and bottom
    /// stay those of the chart with the axis shown, and the plot area takes the value labels'
    /// room: a chart of columns or lines starts its plot area as far inside the frame's left
    /// edge as it ends inside the right edge, and a chart of horizontal bars ends its plot area
    /// there at the right and has the bottom of a plot area without a band of labels below it.
    ///
    /// - class: undocumented
    /// - status: derived
    PlotRoom,
}
quirk!(ChartDeletedAxis: Unknown, PlotRoom);

/// The **low category labels** of a drawn chart (`c:tickLblPos val="low"` of `c:catAx`):
/// whether a chart of clustered columns or lines whose category labels stand at the value axis'
/// lowest value is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartLowLabels {
    /// Not known: a chart whose category labels stand low gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The category labels stand below the plot area wherever the category axis crosses, as
    /// the labels next to an axis that crosses at the value axis' lowest value stand, and the
    /// plot area keeps their band below it.
    ///
    /// - class: undocumented
    /// - status: derived
    BelowPlot,
}
quirk!(ChartLowLabels: Unknown, BelowPlot);

/// The **axis titles** of a drawn chart (`c:title` of `c:catAx` or `c:valAx`): whether a chart
/// of clustered columns or lines with a title on an axis is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartAxisTitles {
    /// Not known: a chart with an axis title gives no chart, or Word's default chart without
    /// the title where the target's plot area draws it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A title of one line at the automatic place takes its face's single line, its win line
    /// and its external leading, and a gap from its side of the plot area. The value axis' title reads upward near the frame's left edge,
    /// centered on the plot area's height; the category axis' title stands upright near the
    /// frame's bottom, above a legend there, centered on the plot area's width.
    ///
    /// - class: undocumented
    /// - status: measured
    BesidePlot,
}
quirk!(ChartAxisTitles: Unknown, BesidePlot);

/// The **blank points** of a drawn chart: whether a chart whose series' cache leaves out a value
/// or a category's text (no `c:pt` at an index below `c:ptCount`) is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartBlankPoints {
    /// Not known: a chart with a blank point gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A blank value of a chart of columns, horizontal bars, lines or a pie is drawn as the
    /// chart's `c:dispBlanksAs` says: as a gap, where the other bars, slices and points keep
    /// their places and a line stops at the blank and starts again after it, or as the value
    /// zero, which the chart also takes without the element. A category without a text has an
    /// empty label.
    ///
    /// - class: undocumented
    /// - status: measured
    AsDisplayed,
}
quirk!(ChartBlankPoints: Unknown, AsDisplayed);

/// The **stacked bars** of a drawn chart: whether a bar or column chart whose grouping is
/// `stacked` or `percentStacked` is drawn, and how its segments, value axis and centered data
/// labels are placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartStackedBars {
    /// Not known: a bar or column chart whose grouping is not `clustered` gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Stacked and 100%-stacked bar and column charts are drawn: positive series values stack
    /// away from zero and negative values stack on the negative side, using the cluster width
    /// and overlap of `c:gapWidth` and `c:overlap`; 100%-stacked charts divide each category's
    /// values by the sum of their magnitudes and cap the automatic value axis at 100% and
    /// -100%; horizontal stacked bars keep the forward series order in the legend; and default
    /// or `ctr` value data labels are centered in each bar segment.
    ///
    /// - class: undocumented
    /// - status: measured
    Stacked,
}
quirk!(ChartStackedBars: Unknown, Stacked);

/// The **pulled-out pie slices** of a drawn chart: whether a 2-D or 3-D pie whose series or
/// points set `c:explosion` above zero is drawn, and how its radius and slice shifts are placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartPieExplosion {
    /// Not known: a pie with `c:explosion` above zero gives no chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Pulled-out slices of 2-D and 3-D pies are drawn: per-point `c:explosion` overrides
    /// series-level `c:explosion` (including `0`); 2-D pies shrink radius by the series
    /// explosion `R / (1 + e_series / 100)` and shift each slice and its data label by
    /// `r * (e_i / 100)` along its bisector; 3-D pies scale slice radius and thickness by
    /// `1 / (1 + e_max / 100)` about their vertical midplane, shift each slice by `r * (e_i / 100)`,
    /// and place `ctr` labels at the shifted slice midpoint.
    ///
    /// - class: undocumented
    /// - status: measured
    PulledOut,
}
quirk!(ChartPieExplosion: Unknown, PulledOut);

/// The **text of a point label**: what a data point's own label (`c:dLbl`) shows where it
/// writes no separator (`c:separator`) or no number format (`c:numFmt`) of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartPointLabels {
    /// Not known: a point label that writes no separator takes its labels' separator, else
    /// joins its parts with ", "; one that writes no number format writes its percent whole.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A point label that writes no separator takes its labels' separator, else their default
    /// (a new line where it shows the percent, else ", "); one that writes no number format
    /// writes its percent in its labels' format.
    ///
    /// - class: undocumented
    /// - status: derived
    FromLabels,
}
quirk!(ChartPointLabels: Unknown, FromLabels);

/// The **wrap of a data label**: whether the text of a chart's data label breaks into lines
/// where it is wider than its room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartLabelWrap {
    /// Not known: a data label breaks only where its text holds a line break.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A data label's text breaks at the last space before which its line fits in a fifth of
    /// the width of the chart's frame less the label's left and right insets.
    ///
    /// - class: undocumented
    /// - status: measured
    FifthOfFrame,
}
quirk!(ChartLabelWrap: Unknown, FifthOfFrame);

/// The **legend key of a data label** (`c:showLegendKey`), and the parts that a point's own
/// label shows where it writes no flag and its chart does not have (`c:showBubbleSize` in every
/// drawn chart, `c:showPercent` outside a pie or a doughnut): whether the labels that show them
/// are drawn, and their key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartLabelKeys {
    /// Not known: every label of a series whose labels show the key, or whose point's own label
    /// shows a part that its chart does not have, is left out.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The labels of a bar or column series and of a pie or doughnut show a square key in the
    /// point's fill, of the legend's key side, left of their text, and the key, its lead and
    /// its gap stand where the label without a key stands; the labels of a line series that
    /// show the key are left out. A point's own label that shows a part that its chart does
    /// not have is drawn without it.
    ///
    /// - class: undocumented
    /// - status: measured
    Squares,
}
quirk!(ChartLabelKeys: Unknown, Squares);

/// How a chart part reads a **chart flag** that it does not write, such as a data label's
/// `c:showCatName`, a series' `c:smooth` or an axis' `c:delete`, by the **saving application**
/// of its document. A data label's `c:delete`, which a label writes in place of its flags, is
/// not one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartMissingFlags {
    /// Not known: a missing flag reads as off, but a point's own label shows the parts whose
    /// flags it does not write, a point's own label that does not write its legend key flag
    /// leaves its series' labels out, and a bar group's missing `c:varyColors` reads as on.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A missing flag reads as off in a document that Word 2007 or an earlier Word saved, and
    /// as on in every other document.
    ///
    /// - class: undocumented
    /// - status: measured
    BySavingApplication,
}
quirk!(ChartMissingFlags: Unknown, BySavingApplication);

/// How a 3-D column chart reads a **tilt** (`c:rotX`) or a **turn** (`c:rotY`) that its
/// `c:view3D` does not write, or writes without a value, by the **saving application** of its
/// document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartViewAngles {
    /// Not known: such a tilt or turn reads as 0.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Such a tilt or turn reads as Word's default view, the tilt 15 and the turn 20, in a
    /// document that Word 2007 or an earlier Word saved, and as 0 in every other document.
    ///
    /// - class: undocumented
    /// - status: measured
    BySavingApplication,
}
quirk!(ChartViewAngles: Unknown, BySavingApplication);

/// How a bar or column chart assigns style colors when `c:varyColors` is not explicitly off
/// (`0` or `false`): whether omitted or on `c:varyColors` still colors multi-series charts by
/// series and single-series charts by category (with category legend entries).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartBarVaryColors {
    /// Not known: only bar or column charts that write `c:varyColors` off take style colors;
    /// bare series without `c:varyColors` off give no chart (`ChartReason::SeriesFill`).
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Multi-series bar and column charts ignore `c:varyColors` (omitted or on) and assign each
    /// bare series the style color of its series index; single-series bar and column charts with
    /// `c:varyColors` omitted or on color each bar by its point fill or category style color and
    /// list the categories in forward order in the legend.
    ///
    /// - class: undocumented
    /// - status: measured
    Varied,
}
quirk!(ChartBarVaryColors: Unknown, Varied);

/// The **doughnut charts**: whether a chart whose plot area holds a doughnut group
/// (`c:doughnutChart`) is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartDoughnuts {
    /// Not known: a doughnut chart gives no chart (`ChartReason::OtherGroup`).
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A doughnut inscribes its outer circle in its plot area (automatic pie plot, or the manual
    /// layout's edge box while the legend stays beside the automatic plot), shrinks the automatic
    /// outer radius by `CHART_PIE_OUTSIDE_LABEL_SHARE` when data labels are shown, cuts a hole of
    /// `holeSize` percent of the outer radius (`0` when `c:holeSize` is omitted), splits the
    /// remaining band into equal concentric rings from the first series innermost to the last
    /// outermost, and centers each data label on its ring's midpoint along the slice's bisector.
    ///
    /// - class: undocumented
    /// - status: measured
    Annulus,
}
quirk!(ChartDoughnuts: Unknown, Annulus);

/// The **combination charts**: whether a chart whose plot area holds both a vertical column group
/// (`c:barChart` with `c:barDir val="col"`) and a standard line group (`c:lineChart`) sharing one
/// category axis and one value axis is drawn, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartComboCharts {
    /// Not known: a chart with more than one chart group gives no chart
    /// (`ChartReason::NotOneGroup`).
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Columns and lines sharing one category and value axis are drawn together: the value axis
    /// spans both groups (including stacked bar sums), bars paint before the category axis line
    /// and lines/markers paint over them, bare style-2 colors index by `c:idx` across the total
    /// series count, and the legend lists bar series before line series using the line-key area
    /// with wide bar keys (`CHART_LINE_KEY_STROKE` × square side).
    ///
    /// - class: undocumented
    /// - status: measured
    SharedAxes,
}
quirk!(ChartComboCharts: Unknown, SharedAxes);

/// Explicit **axis crossings** (`c:crosses` and `c:crossesAt`) of a drawn chart: whether and how
/// a chart whose category or value axis writes a crossing other than `autoZero` is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartAxisCrossings {
    /// Not known: a chart whose category or value axis writes a crossing other than `autoZero`
    /// gives no chart (`ChartReason::SetCrossing`).
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// The category axis' `c:crosses` (`autoZero`, `min`) or `c:crossesAt` places the category
    /// axis (and bar baseline) along the value axis clamped to `[low, high]`, and a value axis
    /// crossing of `autoZero`, `min`, or `c:crossesAt <= 1` keeps the value axis at category 1
    /// (the plot area's start edge).
    ///
    /// - class: undocumented
    /// - status: measured
    Set,
}
quirk!(ChartAxisCrossings: Unknown, Set);

/// The **number formats of chart labels**: how a drawn chart writes the values of its value
/// labels and data labels under their number format (`c:numFmt` of the axis or the data labels,
/// else the `c:formatCode` of the series' cache).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartLabelFormats {
    /// Not known: only General is written, with every digit of the cached value; data labels
    /// in another format are not drawn, and a chart whose value labels are in another format
    /// takes no rule of its plot area but that of Word's default chart.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Each label writes its value as its format code says: its sections, digit placeholders,
    /// decimal point, digit groups, percent signs, literal text, blanks and colors, with the
    /// value rounded half away from zero after its first 15 significant digits, and the
    /// decimal and group separators of the machine whatever the chart's language. General
    /// writes a value in at most 11 characters. A code with a part that F-Office does not
    /// write leaves its labels out.
    ///
    /// - class: undocumented
    /// - status: derived
    Codes,
}
quirk!(ChartLabelFormats: Unknown, Codes);

/// The **clip of a line chart's lines**: whether the series lines of a line chart show only
/// inside the clip of a scatter chart's series lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartLineClip {
    /// Not known: a line chart's series lines are not clipped.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// A line chart's series lines, and not its markers, show only inside the clip of a scatter
    /// chart's series lines: on the layout device's dots, from the plot area's left edge and
    /// top to its right edge and bottom each `CHART_SCATTER_CLIP_ROOM` further out, so that a
    /// line on the plot area's top loses the half of its width above it.
    ///
    /// - class: undocumented
    /// - status: measured
    PlotArea,
}
quirk!(ChartLineClip: Unknown, PlotArea);

/// The height that an inline DrawingML drawing (`wp:inline`) takes on its line: its extent's
/// height plus its effect extent above and below it (`layout::measure`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineRoom {
    /// The height as the markup gives it, in EMU.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// The extent's height cut to whole twips, toward zero, as Word cuts a picture's drawn size
    /// and a floating drawing's offset, plus the effect extent above and below it as it is. A
    /// VML object keeps its height.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeTwips,
}
quirk!(InlineRoom: Exact, WholeTwips);

/// Where a paragraph's top and bottom border lines and their spaces lie for the rounding of the
/// baselines of the lines next to them (`layout::line::height`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderSpace {
    /// Outside the boxes of the lines: the border's width and space move the cursor, and the
    /// first and last lines round their baselines as without a border.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Outside,
    /// In the boxes of the lines, as space: on a paragraph outside table cells, the box of its
    /// first line holds its top border's width and space as space before, and the box of its
    /// last line holds its bottom border's space and width as space after, which the rules of a
    /// line's held spaces then round. Below single spacing of automatic spacing, the last line's
    /// box holds the bottom room without the paragraph's space after. The cursor moves as with
    /// `Outside`.
    ///
    /// - class: undocumented
    /// - status: measured
    Held,
}
quirk!(BorderSpace: Outside, Held);

/// Where the baseline lies below the rounded top of the box of a line below single spacing of
/// automatic spacing whose box holds its paragraph's bottom border room ([`BorderSpace::Held`]):
/// from its ascent part, the rounded space before, with the top border's room, plus the rounded
/// offset of the baseline below the line's top, and its descent part, the rounded box less the
/// rounded room below the line and the rounded part of the line below the baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderRoomBaseline {
    /// At the larger of the two parts, with the box ending the bottom border's room below the
    /// line. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Larger,
    /// At the larger of the two parts, but at most one dot below the smaller. On the last line of
    /// the last paragraph of a frame whose box reaches down to the frame's bottom
    /// ([`FrameLastBox::ToFrameBottom`]), the box ends at that bottom.
    ///
    /// - class: undocumented
    /// - status: measured
    WithinOneDot,
}
quirk!(BorderRoomBaseline: Larger, WithinOneDot);

/// Where the top border line of a paragraph lies down the page, in every story, on a paragraph
/// whose first line has no extra room from an at-least minimum and whose line
/// [`BorderTextEdge::Rounded`] does not place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TopBorderPlace {
    /// At the place before the border, rounded to the nearest dot, and each further line of a
    /// compound border at its own offset, rounded the same way.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Nearest,
    /// With the place before the paragraph and the border's room rounded apart: the place
    /// before the paragraph's own space before, rounded to the nearest dot, plus that space
    /// before and the border's width and space rounded together to the nearest dot, less the
    /// border's space and each of its lines and gaps rounded down to whole dots, a line or a gap
    /// at least one dot. A half dot rounds up. In the body, the side lines of a box start at the
    /// top line's top.
    ///
    /// - class: undocumented
    /// - status: measured
    RoundedApart,
}
quirk!(TopBorderPlace: Nearest, RoundedApart);

/// Where the top and bottom border lines of a paragraph of single or at-least spacing lie down
/// the page, in every story.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderTextEdge {
    /// From the exact places: a top line by [`TopBorderPlace`], or above a first line with extra
    /// room from an at-least minimum on the text's single line, the line's baseline as the page
    /// places it less the line's ascent and the border's width and space rounded to the nearest
    /// dot together; a bottom line at the nearest dot below the border's space, its further lines
    /// by [`BottomBorderParts`].
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Exact,
    /// From the rounded text edge: the paragraph's outer edge, the place before a top line or
    /// below a bottom line, rounded to the nearest dot, and the text edge whole dots inside it.
    /// Below the top edge, they are the border's width and space with the first line's extra
    /// room from an at-least minimum, rounded to the nearest dot, but no more than the line's
    /// height with the border's width and space, rounded to the nearest dot, less the line's
    /// ascent and descent, each rounded to the nearest dot. Above the bottom edge, they are the
    /// border's width and space rounded to the nearest dot, but no more than the last line's
    /// height with the border's width and space, rounded to the nearest dot, less its extra room,
    /// ascent and descent, each rounded to the nearest dot. The border's space and each of its
    /// lines and gaps, rounded down to whole dots, a line or a gap at least one dot, stack out
    /// from the text edge. The text's lines stay where they are.
    ///
    /// - class: undocumented
    /// - status: derived
    Rounded,
}
quirk!(BorderTextEdge: Exact, Rounded);

/// Where the top border line of a paragraph of automatic multiple spacing, other than single,
/// lies down the page, in every story (`layout::paragraph`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MultipleTopBorder {
    /// As [`TopBorderPlace`] places it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    ByTopBorderPlace,
    /// From the rounded text edge with the first term of [`BorderTextEdge::Rounded`] alone: the
    /// place before the line rounded to the nearest dot, and the text edge the border's width and
    /// space, rounded to the nearest dot, below it, from where the border's space and each of
    /// its lines and gaps, rounded down to whole dots, a line or a gap at least one dot, stack
    /// up. The text's lines stay where they are.
    ///
    /// - class: undocumented
    /// - status: measured
    FromTextEdge,
}
quirk!(MultipleTopBorder: ByTopBorderPlace, FromTextEdge);

/// Where the bottom border line of a paragraph of automatic multiple spacing above single
/// spacing lies down the page, below a last line whose baseline the multiple spacing places, in
/// every story (`layout::paragraph`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MultipleBottomBorder {
    /// At the nearest dot below the border's space, its further lines by
    /// [`BottomBorderParts`].
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Nearest,
    /// From the rounded text edge of [`BorderTextEdge::Rounded`] with the part that the spacing
    /// adds to the last line, below its text, in both terms of the room, and the space after
    /// that follows the paragraph joined to the border's width and space: the place below the
    /// border's space and width and that space after rounded to the nearest dot, and the text
    /// edge whole dots above it, the three with the part that the spacing adds, rounded to the
    /// nearest dot, less that part rounded to the nearest dot, but no more than the line's
    /// height with the three, rounded to the nearest dot, less that part, the line's ascent and
    /// its descent, each rounded to the nearest dot. The border's space and each of its lines and
    /// gaps, rounded down to whole dots, a line or a gap at least one dot, stack down from the
    /// text edge. The text's lines stay where they are.
    ///
    /// - class: undocumented
    /// - status: derived
    FromTextEdge,
}
quirk!(MultipleBottomBorder: Nearest, FromTextEdge);

/// Whether the space after that follows a paragraph of single or at-least spacing takes part in
/// the place of its bottom border line from the rounded text edge of
/// [`BorderTextEdge::Rounded`] (`layout::paragraph`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BottomBorderSpaceAfter {
    /// It takes no part: the outer edge lies below the border's space and width.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Apart,
    /// It joins the border's space and width: the outer edge lies below the three, rounded to
    /// the nearest dot, and the room up to the text edge takes the three in place of the
    /// border's space and width in both of its terms.
    ///
    /// - class: undocumented
    /// - status: derived
    Joined,
}
quirk!(BottomBorderSpaceAfter: Apart, Joined);

/// Where a paragraph takes each side of its border from, when its own `w:pBdr`, its paragraph
/// style's and the styles that one is based on each name some of the sides (`props::NamedSides`,
/// `layout::decisions`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderSides {
    /// All four sides from the nearest level that has a `w:pBdr`, as that element names them;
    /// `w:start` and `w:end` stand for a left and a right side without a line.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    WholeElement,
    /// Each side on its own, from the nearest level that names it with `w:top`, `w:bottom`,
    /// `w:left` or `w:right`; a side named without a line, such as one of `nil` or `none`, draws
    /// none and hides the side of every level below it, an empty `w:pBdr` names no side, and
    /// `w:start` and `w:end` name none.
    ///
    /// - class: undocumented
    /// - status: measured
    EachSide,
}
quirk!(BorderSides: WholeElement, EachSide);

/// Whether the target draws the side between the paragraphs of a group with equal borders
/// (`w:between` of `w:pBdr`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BetweenBorders {
    /// The side between the paragraphs is dropped: it draws no line and takes no room, and two
    /// paragraphs whose borders differ only in it join.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Dropped,
    /// Between each two paragraphs of a group whose borders have the side, its line lies one
    /// space below the upper paragraph and one space above the lower one: the step between
    /// their lines grows by the line's width and twice its space, on top of the spacing that
    /// the group keeps. The line runs between the ends of a top or bottom line.
    ///
    /// - class: undocumented
    /// - status: measured
    Drawn,
}
quirk!(BetweenBorders: Dropped, Drawn);

/// Where the further lines of a paragraph's bottom border lie below its first line, on a border
/// of a style that draws more than one line, such as `double`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BottomBorderParts {
    /// Each line at its own offset from the place below the border's space, rounded to the
    /// nearest dot.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Nearest,
    /// Stacked from the first line's top: each line and each gap rounded down to whole dots, a
    /// line or a gap at least one dot.
    ///
    /// - class: undocumented
    /// - status: measured
    Stacked,
}
quirk!(BottomBorderParts: Nearest, Stacked);

/// Where the fill of a shaded paragraph starts and ends next to the paragraph's own top and
/// bottom border lines, in the body, in the other stories and in table cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillAtLines {
    /// Under the lines: the fill starts above the top line and ends below the bottom line.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Under,
    /// Inside the lines: the fill starts at the bottom edge of the top line as drawn, or of the
    /// line between the paragraph and the one before it, and ends at the top edge of the
    /// bottom line as drawn, and fills the borders' spaces. A side without its own line keeps
    /// the place of `Under`.
    ///
    /// - class: undocumented
    /// - status: measured
    Inside,
}
quirk!(FillAtLines: Under, Inside);

/// Whether the fills of two shaded paragraphs, one right after the other, cover the space
/// between them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpaceAfterFill {
    /// Never: each fill ends at its paragraph's last line and starts below its space before,
    /// whatever lies next to it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unfilled,
    /// Up to the next fill: when the next block is a shaded paragraph on the same page and in
    /// the same column, with equal borders or none on both and equal outer side indents, the
    /// two fills meet where the upper paragraph's space after ends. The upper fill reaches
    /// down over that space after, and the lower fill reaches up over the part of its space
    /// before that is larger than it, each in its own color. Where the lower paragraph draws a
    /// line between them and its fill starts below that line (`FillAtLines::Inside`), the
    /// upper fill reaches down to the line's top edge instead, and in a table cell, a frame or
    /// a text box only to where its space after ends, the line's space above it unfilled.
    /// Before a paragraph of other borders or indents, a paragraph without a fill, a table or
    /// the end, a fill ends at its last line.
    ///
    /// - class: undocumented
    /// - status: measured
    ToNextFill,
}
quirk!(SpaceAfterFill: Unfilled, ToNextFill);

/// Where the space after that follows a line in a table cell lies for the rounding of the
/// line's baseline (`layout::line::height`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellSpaceAfter {
    /// Outside the line's box, which rounds its baseline as without it; outside table cells the
    /// box holds the space after as `MultipleBaseline` says.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Outside,
    /// In the line's box, as outside table cells: the box of the last line of a paragraph in a
    /// table cell holds the paragraph's space after that follows it, inner paragraph or the
    /// cell's last, under the rules of a line's held spaces.
    ///
    /// - class: undocumented
    /// - status: measured
    Held,
}
quirk!(CellSpaceAfter: Outside, Held);

/// Where the space after that follows a line of at-least spacing lies for the rounding of the
/// line's baseline (`layout::line::height`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AtLeastSpaceAfter {
    /// Outside the line's box, which rounds its baseline as without it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Outside,
    /// In the line's box, as on a line of automatic spacing at or above single spacing: the box
    /// of the last line of a paragraph holds the paragraph's space after that follows it, under
    /// the same conditions, and the baseline lies the larger of the ascent part and the
    /// descent part below the box's rounded top. Where the minimum sets the line's height, its
    /// extra lies above the text, and the ascent part rounds that extra and the text's ascent
    /// each on its own, below the space before taken as the rounded space and line less the
    /// rounded line. Where the minimum is at most the single line, the line takes the box
    /// of single spacing, and holds the space after as a line of single spacing does. The
    /// variant follows from the rule of a line's held spaces.
    ///
    /// - class: undocumented
    /// - status: measured
    Held,
}
quirk!(AtLeastSpaceAfter: Outside, Held);

/// Where the space after that follows a line of automatic spacing below single spacing lies
/// for the rounding of the line's baseline (`layout::line::height`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LowSpaceAfter {
    /// Outside the line's box, which places its baseline as without it.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Outside,
    /// In the line's box, as on a line of automatic spacing at or above single spacing: the box
    /// of the last line of a paragraph holds the paragraph's space after that follows it, under
    /// the same conditions, and it holds the room of a bottom border as before. The box's top
    /// rounds, and the baseline lies below it the larger of the rounded offset of the baseline
    /// below the line's top and the box's rounded length less the rounded space after and the
    /// rounded part of the line below the baseline, whatever part of a dot the line's height
    /// lies past a whole dot.
    ///
    /// - class: undocumented
    /// - status: measured
    Held,
}
quirk!(LowSpaceAfter: Outside, Held);

/// Where the pieces of a line go whose paragraph's text alignment is `center`
/// (`w:textAlignment`, ECMA-376 Part 1, 17.3.1.39), in `layout::line::centered`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CenteredLine {
    /// On one baseline, as without a text alignment.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    OnBaseline,
    /// With the middles of their win lines on one line, on a line of automatic single spacing
    /// whose pieces are glyphs of faces not made for East Asian text, neither raised, lowered,
    /// scripts nor math: the highest win top of the pieces, a list label's included, lies where
    /// the line's highest win top lies without the alignment, and the line ends at the lowest
    /// win bottom of its text, as a list label's descent stays out of a line
    /// (`ListLabelDescent`).
    ///
    /// - class: undocumented
    /// - status: derived
    MiddlesShared,
}
quirk!(CenteredLine: OnBaseline, MiddlesShared);

/// Where the baseline of a line of automatic multiple spacing above single spacing goes whose
/// paragraph's text alignment is `center` (`w:textAlignment`, ECMA-376 Part 1, 17.3.1.39) and
/// whose pieces are glyphs of one face's line and pixel heights, in `layout::line::height`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CenteredMultiple {
    /// Where the line's box puts it without the alignment.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    OnBaseline,
    /// The page puts the middle of the face's win line where the box would put the baseline
    /// with the line's ascent less half the win line's ascent less its descent, or, where that
    /// is lower, with half the win line in place of the descent; each part rounds to the device
    /// as the box's parts round. The baseline lies below that middle by half the face's pixel
    /// ascent less its pixel descent at the device's pel height, rounded up to whole dots. On
    /// the device of 600 dpi only: a device of 1,200 dpi puts some lines one dot apart.
    ///
    /// - class: undocumented
    /// - status: derived
    MiddleRounded,
}
quirk!(CenteredMultiple: OnBaseline, MiddleRounded);

/// What the target does with the compatibility option `w:doNotExpandShiftReturn` (ECMA-376
/// Part 1, 17.15.3.5), which keeps a justified paragraph's lines that end in a soft line break
/// from being justified (`layout::line::shift`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoftBreakLine {
    /// Such a line is justified whatever the option says.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Justified,
    /// Where the option is set, such a line is aligned as the paragraph's last line, as
    /// ECMA-376 says: its spaces keep their width, and it starts at the paragraph's start edge.
    ///
    /// - class: compatibility option
    /// - status: specified
    OptionFollowed,
}
quirk!(SoftBreakLine: Justified, OptionFollowed);

/// Where an **overfull line** of a right-to-left paragraph lies: a line whose content is wider
/// than its room, such as a line that holds only an inline drawing wider than the line, and
/// whose spaces take none of the excess (`layout::line::shift`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverfullLineSide {
    /// The line starts at its room's left edge and runs past its right edge, as a
    /// left-to-right line does, whatever its alignment.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    LeftEdge,
    /// The line starts at its paragraph's start side: it ends at its room's right edge and
    /// runs past its left edge, whatever its alignment.
    ///
    /// - class: undocumented
    /// - status: measured
    StartSide,
}
quirk!(OverfullLineSide: LeftEdge, StartSide);

/// What the target does with the compatibility option `w:doNotUseHTMLParagraphAutoSpacing`
/// (ECMA-376 Part 4, 14.8.3.15), which turns automatic paragraph spacing into fixed values
/// (`props::HtmlAutoSpacing`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixedAutoSpacing {
    /// Automatic spacing is 14 pt above and below whatever the option says.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Ignored,
    /// Where the option is set, automatic spacing is 5 pt above and below (ECMA-376 says 5 pt
    /// above and 10 pt below), the space after a paragraph and the space before the next add,
    /// written or automatic, and no automatic space is left out: not above the first paragraph
    /// of the document, not at the top or end of a table cell, not between two paragraphs of
    /// one list.
    ///
    /// - class: compatibility option
    /// - status: derived
    OptionFollowed,
}
quirk!(FixedAutoSpacing: Ignored, OptionFollowed);

/// What the automatic space after of a list paragraph does at the end of a table cell, where
/// automatic spacing is read as HTML user agents space paragraphs (`props::HtmlAutoSpacing`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellEndListSpace {
    /// It adds nothing to the cell, as the automatic space after of every last paragraph.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Dropped,
    /// It stays below the paragraph and makes the cell taller, whatever the next row holds
    /// and also in the last row; the automatic space after of a paragraph outside a list
    /// still adds nothing.
    ///
    /// - class: undocumented
    /// - status: derived
    Kept,
}
quirk!(CellEndListSpace: Dropped, Kept);

/// The side of the square of a check box form field, between the middles of its strokes, in a
/// cell as wide and as high as the single line of its face: it follows from the cell, the
/// stroke (`params::CHECK_BOX_STROKE`) and the device dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckBoxSide {
    /// The cell less three strokes: the square's outer edge lies one stroke inside the cell.
    ///
    /// - class: undocumented
    /// - status: derived
    ThreeStrokes,
    /// The cell less three strokes and one device dot.
    ///
    /// - class: undocumented
    /// - status: derived
    ThreeStrokesAndDot,
}
quirk!(CheckBoxSide: ThreeStrokes, ThreeStrokesAndDot);

/// Where a line of a right-to-left paragraph (`w:bidi`) draws the square of a check box form
/// field: in the room that the line keeps for it, or from the room's right end rightward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightToLeftCheckBoxPlace {
    /// In its room, as in a left-to-right paragraph.
    ///
    /// - class: undocumented
    /// - status: derived
    InRoom,
    /// From the right end of its room rightward, one room right of it: over the indent or the
    /// margin at the start of a line, and over the text that follows the field in the middle of
    /// one. The line keeps its room as before, and its text stays where it was.
    ///
    /// - class: undocumented
    /// - status: measured
    PastRoom,
}
quirk!(RightToLeftCheckBoxPlace: InRoom, PastRoom);

/// How a paragraph's list level (`w:ilvl` of `w:numPr`, `ST_DecimalNumber`) reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListLevelReading {
    /// The value is the level: a value of 0 or more names that level, and a negative value is
    /// missing. This is F-Office's own reading.
    ///
    /// - class: undocumented
    /// - status: derived
    AsWritten,
    /// The value modulo 256, one octet, reads through a table: 0 to 8 name that level, 9 to 12
    /// give the paragraph no number and no level, 13 and 14 name level 8, 15 names level 0, and
    /// 16 to 255 name level 8.
    ///
    /// - class: undocumented
    /// - status: measured
    ByOctet,
}
quirk!(ListLevelReading: AsWritten, ByOctet);

/// How a list label, a page number and a note's number are written in the formats of
/// `ST_NumberFormat` that write other signs than decimal digits, Latin letters, roman numerals
/// and English words, such as East Asian numerals, other scripts' digits and letters, and
/// ordinals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberForms {
    /// In decimal digits, but a number in dashes, `- 1 -`. This keeps F-Office's existing
    /// labels rather than asserting a behavior of the targets that choose it.
    ///
    /// - class: undocumented
    /// - status: derived
    Digits,
    /// In each format's own signs: digit by digit, counting with signs of units, a list of
    /// signs then decimal digits, a cycle of signs, signs repeated after each round, Hebrew
    /// numerals, or ordinals, with the format's limits and cycles.
    ///
    /// - class: undocumented
    /// - status: measured
    Signs,
}
quirk!(NumberForms: Digits, Signs);

/// Which of two normal notes of one number in a part a reference of that number finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatedNoteId {
    /// The later note replaces the earlier one. This is F-Office's own reading.
    ///
    /// - class: undocumented
    /// - status: derived
    LaterReplaces,
    /// The first note stays, and the later one is not kept: of the footnotes `2` and then
    /// `02`, the reference `2` finds the first.
    ///
    /// - class: undocumented
    /// - status: measured
    FirstStays,
}
quirk!(RepeatedNoteId: LaterReplaces, FirstStays);

/// Whether the space after the last paragraph of a footnote separator takes room at the foot
/// of the page, above the footnotes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeparatorSpaceAfter {
    /// The separator's room ends at its last line. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Dropped,
    /// The written separator, which the settings list, keeps the space after its last
    /// paragraph below its last line, so its rule stands that much higher; the separator that
    /// Word draws itself when the settings list none keeps none.
    ///
    /// - class: undocumented
    /// - status: measured
    Kept,
}
quirk!(SeparatorSpaceAfter: Dropped, Kept);

/// With different headers of odd and even pages, where the first page of a section that starts
/// its page numbers again lies: on a right-hand page when its first number is odd and on a
/// left-hand page when it is even, with a blank page before it when the next page has the other
/// side. The quirk says what gives the next page its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartSide {
    /// The page's place in the document: the first, third and every odd page is a right-hand
    /// page. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Place,
    /// The number of the page before it: after a page of an even number the next page is a
    /// right-hand page, and after one of an odd number a left-hand page, wherever the pages
    /// lie in the document.
    ///
    /// - class: undocumented
    /// - status: measured
    PreviousNumber,
}
quirk!(RestartSide: Place, PreviousNumber);

/// What a line meets beside a tight or through wrap (`wp:wrapTight`, `wp:wrapThrough`) whose
/// polygon is not a rectangle along the axes: where it goes beside the drawing, and where the
/// steps of a line without room end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolygonWrap {
    /// The bounds of the polygon with the wrap distances, on every line. This is F-Office's
    /// earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Bounds,
    /// The polygon's outline on the line's band from its top to its bottom: the line keeps out
    /// of the outline's leftmost and rightmost points on that band, with the wrap distances,
    /// and a line without a free piece there steps down until it has one.
    ///
    /// - class: undocumented
    /// - status: measured
    Outline,
}
quirk!(PolygonWrap: Bounds, Outline);

/// Where the steps of a line without room beside a tight or through wrap end
/// (`BlockedLines::LineSteps`): the step that brings the line's top to the wrap's bottom or
/// past it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepEnd {
    /// The first step whose top lies at the wrap's bottom or below it. This is F-Office's
    /// earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    AtBottom,
    /// The first step whose top lies below the wrap's bottom: a step that brings the top
    /// exactly to the bottom still meets the wrap, and the line takes one step more.
    ///
    /// - class: undocumented
    /// - status: measured
    PastBottom,
}
quirk!(StepEnd: AtBottom, PastBottom);

/// Over which band from a line's top it meets the wraps beside which text flows (their bounds,
/// the outline of a tight or through wrap under `PolygonWrap::Outline`, and whether a step of a
/// blocked line has room).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineWrapBand {
    /// The whole line, from its top to its bottom, under every line spacing. This is
    /// F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeLine,
    /// Under automatic multiple spacing above single spacing, the line's single line from its
    /// top, without the extra below its text; the whole line under other spacing.
    ///
    /// - class: undocumented
    /// - status: measured
    SingleLine,
}
quirk!(LineWrapBand: WholeLine, SingleLine);

/// Where the corners of a tight or through wrap's polygon lie on the drawing, for the outline
/// that a line meets (`PolygonWrap::Outline`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolygonPlace {
    /// Each corner lies at its exact share of the drawing's width and height. This is
    /// F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Exact,
    /// The drawing's width and height are cut toward zero to whole twips, and each corner lies
    /// on the whole twip toward zero from its share of them, from the drawing's top left corner. A
    /// line meets the outline of these corners exactly over its band with the wrap distances.
    ///
    /// - class: undocumented
    /// - status: measured
    TwipCorners,
}
quirk!(PolygonPlace: Exact, TwipCorners);

/// How the punctuation marks of a line shrink under `compressPunctuation` before compatibility
/// mode 15, so that the line takes one more word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkShrinkBefore15 {
    /// As from mode 15: only a justified line shrinks its marks, each blank half by at most half
    /// its mark's em. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    JustifiedLines,
    /// A line of every alignment shrinks its marks, by at most their whole blank halves and with
    /// no ratio to the stretch of the line without the word; but it runs past its width by more
    /// than half the last word's em only when the word starts at least its lead before the
    /// width: half the em of its first character when that is full-width, the whole advance of
    /// another first character, and nothing for a mark that its run's script lets hang. A
    /// closing mark that ends the line without giving up its blank right half there adds no
    /// half, except a Traditional Chinese mark that stands in the middle of its em and ends the
    /// paragraph, and an opening mark that starts or ends the line adds none. When it is placed,
    /// the blank part after the ink of the mark that ends it lies past its width, and its inner
    /// marks shrink by the rest.
    ///
    /// - class: undocumented
    /// - status: measured
    EveryLine,
}
quirk!(MarkShrinkBefore15: JustifiedLines, EveryLine);

/// Which spacing the footnote separator that Word draws itself, when the settings list no
/// separators, takes from the style `Normal` and the document defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnSeparatorSpacing {
    /// The separator is a paragraph without properties, so it takes all of `Normal` and the
    /// defaults. This is F-Office's earlier reading.
    ///
    /// - class: undocumented
    /// - status: derived
    Inherited,
    /// The separator has no space before or after and single lines, whatever `Normal` and the
    /// defaults give; it takes their other properties, such as a left indent and a run size.
    /// Whether it takes their other paragraph properties, such as automatic spacing, is not
    /// measured.
    ///
    /// - class: undocumented
    /// - status: measured
    Plain,
}
quirk!(OwnSeparatorSpacing: Inherited, Plain);

/// Which lines a paragraph's widow control (`w:widowControl`) counts when a drawing beside the
/// paragraph breaks its lines again, narrower or wider than at the column's whole width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidowForecast {
    /// The lines at the column's whole width, as the paragraph's start forecasts them: a last
    /// line that the drawing's narrower lines push to the next page stays alone there. This is
    /// F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    WholeWidth,
    /// The lines as the drawings break them: from the line where a drawing breaks the rest of
    /// the lines again, the paragraph forecasts its widow break again, and when only its last
    /// line would go to the next page, the line before it goes too, once. The moved text breaks
    /// again at the next page's width, and is not forecast again there for widow control.
    ///
    /// - class: undocumented
    /// - status: measured
    AsWrapped,
}
quirk!(WidowForecast: WholeWidth, AsWrapped);

/// Whether the columns of a section that starts on an earlier page and ends at a continuous
/// section break are balanced on the section's last page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastPageBalance {
    /// Only a section that starts and ends on one page is balanced; the last page of a longer
    /// one fills its first column before the next. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    OnePage,
    /// The last page of a longer section is balanced alone, by the rule of a section on one
    /// page, with the page's top as the top of its columns; the pages before stay as they fill.
    ///
    /// - class: undocumented
    /// - status: derived
    LastPage,
}
quirk!(LastPageBalance: OnePage, LastPage);

/// How the columns of a section share its lines where they are balanced, in a document of a
/// compatibility mode before 15 or one that names no mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnBalanceBefore15 {
    /// As from mode 15: the limit grows by the smallest height of the section, a line or a
    /// space before, rounded up to whole points, and the last column holds the space after
    /// of its last paragraph below the limit. This is F-Office's layout before the rule of the
    /// other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    SmallestStep,
    /// The limit grows by the mean height of a line: the height of the section's lines with
    /// their spaces before and of the line of the empty paragraph that ends the section,
    /// divided by their number. The first column takes its first line even when that is
    /// taller than the limit; a later column takes no line that ends below the limit, so that
    /// a trial in which it cannot take its first line fails. The last column need not hold
    /// the space after of its last paragraph below the limit, and that space takes the next
    /// section no lower than the limit.
    ///
    /// - class: undocumented
    /// - status: derived
    MeanLine,
}
quirk!(ColumnBalanceBefore15: SmallestStep, MeanLine);

/// What the own space before of a paragraph that goes on at the top of the next column does
/// there, when the top of that column is the top of its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnTopSpace {
    /// It stays above the line at the top of every next column. This is F-Office's earlier
    /// layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Stays,
    /// It goes at the top of a column whose top is the top of the page, as at the top of a
    /// page; it stays at the top of a column that starts below other text of its page.
    ///
    /// - class: undocumented
    /// - status: measured
    GoesAtPageTop,
}
quirk!(ColumnTopSpace: Stays, GoesAtPageTop);

/// What a table in the flow of the body whose rows all go, as the target prints the changes
/// accepted, does at the top of a page to the space before of the paragraph after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletedTableTop {
    /// It is a table without height, after which the paragraph keeps its space before, as after
    /// any table. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    AsTable,
    /// Before compatibility mode 15, the paragraph after it has no space before there, as after
    /// a page break; from mode 15, the table is not there for it, and the paragraph has the space
    /// before that it would have without the table (`DELETED_TABLE_TOP_MODE`).
    ///
    /// - class: undocumented
    /// - status: measured
    ByMode,
}
quirk!(DeletedTableTop: AsTable, ByMode);

/// Whether the last line of a paragraph with a bottom border needs room for the border's space
/// and width at the foot of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FootBorderRoom {
    /// The line stays on the page when its text fits, and the border may reach below the end of
    /// the body. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Hangs,
    /// The line stays on the page only when its text and the border's space and width below it
    /// fit above the end of the body; else it starts the next page with the border. The part of
    /// multiple spacing above single spacing still hangs below the end, as for any line.
    ///
    /// - class: undocumented
    /// - status: measured
    Fits,
}
quirk!(FootBorderRoom: Hangs, Fits);

/// How much of a line of automatic spacing below single spacing must fit above the end of the
/// body for the line to stay at the foot of a page, and in the checks of widow control and of
/// keeping lines and paragraphs together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LowMultipleFoot {
    /// Its whole single line, the text's ascent and descent from the line's top, as for a line
    /// of automatic spacing at or above single spacing. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    SingleLine,
    /// Its box: the line's height, the single line scaled by the spacing, so that the text may
    /// reach below the end of the body by the part of its descent that the spacing takes away.
    /// A line on a document grid keeps its single line.
    ///
    /// - class: undocumented
    /// - status: measured
    Box,
}
quirk!(LowMultipleFoot: SingleLine, Box);

/// On which page a paragraph whose last line ends with a page break (`w:br w:type="page"`)
/// closes: where its bottom border, the end of its side lines and the end of its shading stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageBreakEnd {
    /// The paragraph closes on the page that the break starts: its bottom border stands at the
    /// top of that page and takes its room there, and its side lines and shading reach it. This
    /// is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    NextPage,
    /// The paragraph closes on the page of the break, under its last line, as a paragraph does
    /// that no break ends; the page that the break starts holds nothing of it.
    ///
    /// - class: undocumented
    /// - status: measured
    BreakPage,
}
quirk!(PageBreakEnd: NextPage, BreakPage);

/// Where the top border of a paragraph stands when widow control or keep lines together moves
/// the whole paragraph from the foot of a page to the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovedBoxTop {
    /// The top border stays at the foot of the page that the paragraph leaves, and the
    /// paragraph's lines start at the top of the next page without its room. This is
    /// F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Foot,
    /// The paragraph takes its top border with it: the page that it leaves holds nothing of
    /// it, and the border stands above its first line on the next page, as when the first line
    /// has no room on the page.
    ///
    /// - class: undocumented
    /// - status: measured
    WithParagraph,
}
quirk!(MovedBoxTop: Foot, WithParagraph);

/// What a paragraph of the body that holds a page break and nothing else that shows, a lone
/// page break, draws of its borders, and how the paragraphs next to it join its border group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LonePageBreakBorders {
    /// The paragraph draws its borders around its line, as any paragraph does, and joins the
    /// group of the paragraphs next to it that have the same borders. This is F-Office's
    /// earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Drawn,
    /// The paragraph draws none of its border lines, and its shading fills its line as the
    /// shading of a paragraph without borders does. The paragraph before it ends its group
    /// there, with its bottom line, as before a paragraph without borders; the paragraph after
    /// it goes on with the group of its borders, as after a paragraph with them.
    ///
    /// - class: undocumented
    /// - status: measured
    Dropped,
}
quirk!(LonePageBreakBorders: Drawn, Dropped);

/// What a paragraph of the body whose first line holds a page break alone, and that goes on
/// after it, draws of its borders on that line, and where its box starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadingBreakBorders {
    /// The box starts on the line of the page break, as on any paragraph: its top line and
    /// side lines stand around that line, and the box goes on at the top of the next page
    /// without a top line. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    FromBreakLine,
    /// The line of the page break draws none of the border lines, and the shading fills it as
    /// the shading of a paragraph without borders does; the paragraph before ends its group
    /// there, with its bottom line. The box starts on the next line, at the top of the next
    /// page, and its top line stands above the paragraph's first line as [`LeadingPageBreak`]
    /// places it. When further page breaks come before that line, their lines draw the side
    /// lines and the shading without a top line, and the box starts again above the first
    /// line, at the top of its page. A paragraph of page breaks alone without a first line
    /// after them draws no top line.
    ///
    /// - class: undocumented
    /// - status: measured
    AfterBreakLine,
}
quirk!(LeadingBreakBorders: FromBreakLine, AfterBreakLine);

/// How the side lines of a paragraph's box lie on the device and meet its top and bottom lines
/// at the box's corners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxCorners {
    /// Each line of a side lies at its own offset from the side's inner edge, as thick as its
    /// width rounded down to whole dots, and runs through the corner squares from the box's top
    /// to the paragraph's end. This is F-Office's earlier drawing.
    ///
    /// - class: undocumented
    /// - status: derived
    Crossed,
    /// The lines and gaps of a side, each rounded down to whole dots, at least one, stack out
    /// from the side's inner edge, as those of the top and the bottom line stack. Where a side
    /// meets the top or the bottom line, the two join as two sides of a page border join under
    /// [`PageBorderCorners::Nested`]: two sides that draw the same lines nest, two that differ,
    /// one of them with more than one line, meet with the top or the bottom line over, and two
    /// single lines cross; two single lines that differ in width, in their dash style or, for
    /// solid lines, in color, and two 3-D lines of different widths, meet with the top or the
    /// bottom line over. Each corner of a top or bottom line is drawn with that line, piece by
    /// piece from the outer edge in, the side's piece and then the top's or the bottom's piece at
    /// each depth, in colors that depend on the two lines, and the side lines are drawn last,
    /// between the inner edges of the top and the bottom line. A dashed top or bottom line that
    /// runs over the sides is dashed from the left side's outer edge, and its piece over the
    /// right side from that piece's left end.
    ///
    /// - class: undocumented
    /// - status: measured
    Nested,
}
quirk!(BoxCorners: Crossed, Nested);

/// How the lines of a table's sides meet in the box where the lines across cross the vertical
/// lines of the cells (`layout/table/borders/crossings.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableJoints {
    /// Each line of a side runs through the joint, across the lines and the gaps of the other
    /// side. This is F-Office's earlier drawing.
    ///
    /// - class: undocumented
    /// - status: derived
    Crossed,
    /// One side covers the box where a vertical side and the sides across meet, and the other
    /// sides stop at the box. Of two sides, the heavier one is the one that a cell draws where
    /// two cells meet (`CellLineTies::Weight`). Two sides draw the same lines where they have
    /// one width and one style, a thick and thin style counting as its thin and thick turn.
    ///
    /// Where the vertical side and the side across both go on past the box as the same lines,
    /// the heavier one covers it, the side across of two as heavy. Where only the vertical side
    /// does, it covers the box, unless an arm across is as heavy and darker. Else an arm across
    /// covers it: the left arm where it looks as the heavier vertical arm does, for that line
    /// turns there, and else the heavier one. On the table's top and bottom line, that is the
    /// right arm unless the left one turns down or up there, and of two arms as heavy the darker.
    ///
    /// Where the side that covers the box has several lines and an arm of the other direction
    /// draws the same lines, the lines nest: each quarter of the box between an arm across and an
    /// arm down claims the lines that lie nearer to it, the middle line of an odd number to both,
    /// and there the two lines of the same depth from the quarter's corner meet, each running to
    /// the far edge of the other; a line that meets none runs through the box. Every other side
    /// runs through the box. A thick side from the left between two rows ends as far right of the
    /// vertical line's left edge as it is high, under a thinner line on its right.
    ///
    /// - class: undocumented
    /// - status: derived
    Nested,
}
quirk!(TableJoints: Crossed, Nested);

/// Whether two directly adjacent tables with matching style, layout, direction, and placement
/// join into one table during layout (`layout/table/join.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdjacentTables {
    /// Each table lays out separately with its own outer top and bottom borders. This is
    /// F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Separate,
    /// Adjacent tables share the first table's alignment, indent, and repeating header rows,
    /// continue row numbering for table-style conditional formatting, and collapse the seam
    /// borders between them while keeping separate blocks in the model and text map.
    ///
    /// - class: undocumented
    /// - status: measured
    Joined,
}
quirk!(AdjacentTables: Separate, Joined);

/// Which of two lines a table draws where two cells meet, each cell giving the line a side of
/// its own or of the table's inside line (`layout/table.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellLineTies {
    /// The wider side, and of two of one width, that of the cell that lays out the line: the lower cell's side on a line
    /// between two rows and the right cell's side, drawn over the left cell's, on a line
    /// between two cells. This is F-Office's earlier drawing.
    ///
    /// - class: undocumented
    /// - status: derived
    OwnSide,
    /// The heavier side: that with the greater product of its `w:sz` and the number of its style
    /// in the order of `ST_Border`, from 1 for `single` to 25 for `inset`, where `dotted` and
    /// `dashed` weigh 1 at every width. Of two products alike, the style of the greater number,
    /// so a thin solid side over a wide dotted one. Of two sides of one style as heavy, the
    /// darker color: the smaller red plus blue plus twice green, then the smaller blue plus
    /// twice green, then the smaller green, the automatic color as black. Whatever cell gives
    /// it, and whether it is the cell's own side or the table's inside line, the same side is
    /// drawn.
    ///
    /// - class: undocumented
    /// - status: measured
    Weight,
}
quirk!(CellLineTies: OwnSide, Weight);

/// Whether the endnotes' separator stays alone at the foot of a page when the first lines of
/// the first endnote do not fit below it (`layout/endnotes.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndnoteSeparatorKeep {
    /// The separator stays on the page whenever it fits, and the first endnote starts the next
    /// page below the continuation separator. This is F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Alone,
    /// The separator goes to the next page with the first endnote when the lines of its first
    /// paragraph that may stand at the foot of a page do not fit below it: its first line, or
    /// the lines that widow control or `w:keepLines` keeps together. The next page then starts
    /// with the separator, and no continuation separator.
    ///
    /// - class: undocumented
    /// - status: measured
    WithFirstLines,
}
quirk!(EndnoteSeparatorKeep: Alone, WithFirstLines);

/// Where the pieces of a dashed line that closes a table start, a line below the table's last
/// row (`layout/table/borders.rs`), on a target that draws the lines of a table's dash styles as
/// their dashes (`BorderDashes::DashesCellPieces`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosingDashStart {
    /// The pieces start where they start on the lines between rows: at the line's own end, after
    /// a junction square, or after the square at a pass from one cell to the next. This is
    /// F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    AtLine,
    /// A piece that starts at the line's own end with no line down there, or after the square
    /// at a pass, starts `CLOSING_DASH_LEAD` further left, and the square at each pass lies as
    /// far further left; a piece after a junction square starts where it starts on the other
    /// lines, and every piece ends where it ends on them.
    ///
    /// - class: undocumented
    /// - status: measured
    Early,
}
quirk!(ClosingDashStart: AtLine, Early);

/// How Word draws a table's or a paragraph border's lines of the dash style `dashSmallGap`, on a
/// target that draws the lines of the dash styles as their dashes (`BorderDashes::DashesCellPieces`,
/// `ParagraphBorderDashes::BoxPieces`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmallGapBorders {
    /// Each line is drawn solid, as a line of the style `single`. This is F-Office's earlier
    /// drawing.
    ///
    /// - class: undocumented
    /// - status: derived
    DrawsSolid,
    /// Each piece of a line is drawn as dashes four times as long as the line is wide, with gaps
    /// as long as it is wide (`SMALL_GAP_BORDER_DASHES`), fixed to the page: a gap lies wherever
    /// the place along the line, from the page's left edge for a line across and from its top
    /// edge for a line down, is between four and five widths in a repeat of five widths. A
    /// paragraph border's line across has a square at each end, as long as the line is wide,
    /// drawn whole. Where two sides of a page border draw alike, the corner takes the dashes of
    /// the side down at the top and those of the bottom side at the bottom, and is drawn whole
    /// where the two sides have different colors.
    ///
    /// - class: undocumented
    /// - status: measured
    PageDashes,
}
quirk!(SmallGapBorders: DrawsSolid, PageDashes);

/// The order of the lines of the bottom and the right side of a box of borders, around a
/// paragraph, around text or on a page, where the side has a shadow (`w:shadow`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowedBorderSides {
    /// The side draws its lines in the order of its style, as without the shadow. This is
    /// F-Office's own drawing.
    ///
    /// - class: undocumented
    /// - status: derived
    AsWritten,
    /// The side draws its lines in the reverse order, so that a box of one style on its four
    /// sides has the same line on its outside all around: a `thinThickSmallGap` bottom has its
    /// thick line below its thin one, and the light band of a `threeDEmboss` right side lies at
    /// its right. Each side goes by its own shadow. The line between two paragraphs keeps its
    /// order. In text that a cell or a text box turns, the sides of a paragraph's box that do so
    /// are those at the bottom and the right of the page.
    ///
    /// - class: undocumented
    /// - status: measured
    Mirrored,
}
quirk!(ShadowedBorderSides: AsWritten, Mirrored);

/// The shadow of a side of a page border (`w:shadow`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageBorderShadows {
    /// Not known: a side has no shadow.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Unknown,
    /// Each side with a shadow of a line style or of `wave`, `doubleWave` or `dashDotStroked`
    /// takes its width once more on its outside. A black bar fills that room at the bottom and
    /// the right, and at the top and the left it stays empty, so that a border measured from the
    /// page's edge moves in by its width on each of its four sides. The bars start at the inner
    /// edges of the top and the left side and meet in the corner between them. Where two sides
    /// of other styles, widths or shadows meet, the line across runs over the room of the line
    /// down, and at the right end of a top or a bottom side with a shadow, a black bar lies above
    /// its lines. A side of an art style has no shadow.
    ///
    /// - class: undocumented
    /// - status: measured
    Bars,
}
quirk!(PageBorderShadows: Unknown, Bars);

/// Where Word puts the outer edges of a page border's sides on its device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageBorderEdges {
    /// Each outer edge goes to its nearest dot: the space from the page's edge, or, measured
    /// from the text, the margin less or plus the space and the side's width. This is
    /// F-Office's earlier layout.
    ///
    /// - class: undocumented
    /// - status: derived
    Nearest,
    /// Measured from the page, the space goes to whole dots rounded down, and the right and the
    /// bottom side lie on the nearest dot of the page's size less those dots. Measured from the
    /// text, the length from the page's top or left edge to the margin and the space each go to
    /// points in binary fixed point, a half up, as the start of a line does
    /// (`LineStartHalves::FixedPoint`); their difference at the top and the left, or their sum at
    /// the right and the bottom, goes to the nearest dot, a half up, and the side's width lies
    /// outside that dot.
    ///
    /// - class: undocumented
    /// - status: measured
    FloorAndFixedPoint,
}
quirk!(PageBorderEdges: Nearest, FloorAndFixedPoint);

/// Where the text after a tab to a right, center or decimal stop goes when the text, placed at
/// the stop, would end past the line's end, whether the stop lies before, at or past that end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignedTabOverrun {
    /// It stays at the stop, and its word that ends past the line's end goes to the next line
    /// with the tab, as the line breaking of other text does. This is F-Office's earlier
    /// layout, which no measurement has checked.
    ///
    /// - class: undocumented
    /// - status: derived
    RunsPast,
    /// It keeps its place at the stop when it ends inside its limit, and otherwise moves left
    /// until it ends at the limit, never left of the tab's start; it stays on the line either
    /// way. The limit is the end of the text area of the column or cell when the stop lies past
    /// the line's end and inside the area, which a right indent leaves between the two, and
    /// the line's end otherwise.
    ///
    /// - class: undocumented
    /// - status: measured
    EndsAtAreaEnd,
}
quirk!(AlignedTabOverrun: RunsPast, EndsAtAreaEnd);

/// Whether a line may break right after a footnote reference, between its mark and the text
/// that follows it without a space, such as a closing parenthesis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteReferenceBreak {
    /// A line may break after the reference: its mark ends its word. This is F-Office's
    /// layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    After,
    /// The reference's mark is text of its word: a line breaks around it only where its text
    /// allows a break, as around the same digit written as a superscript run.
    ///
    /// - class: undocumented
    /// - status: derived
    AsText,
}
quirk!(NoteReferenceBreak: After, AsText);

/// Whether a line may break at a plain space right before or right after a non-breaking hyphen
/// (`w:noBreakHyphen`), in a paragraph where joined space runs keep their words together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NonBreakingHyphenSpaces {
    /// A line may break at the spaces beside the hyphen, as at other plain spaces. This is
    /// F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Break,
    /// The hyphen joins the plain spaces beside it as a no-break space does: a space run right
    /// before or right after it is a joined space run, and the words on its two sides stay on
    /// one line. U+2011 in the text of a run does not join its spaces.
    ///
    /// - class: undocumented
    /// - status: measured
    Join,
}
quirk!(NonBreakingHyphenSpaces: Break, Join);

/// What a page or column break (`w:br` of the type `page` or `column`) does in the text of a
/// table cell, where no page or column starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellBreak {
    /// The break ends its line, and the text after it starts the next line of the cell. This is
    /// F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    EndsLine,
    /// The break does nothing: the text on its two sides stays on one line, and a paragraph that
    /// holds only breaks has the one empty line of a paragraph without text.
    ///
    /// - class: undocumented
    /// - status: measured
    Ignored,
}
quirk!(CellBreak: EndsLine, Ignored);

/// What a page or column break (`w:br` of the type `page` or `column`) does in the text of a
/// header or footer outside table cells, where Word starts no page or column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderFooterBreak {
    /// The break starts a new page or column of the story, and the lines before it are not
    /// drawn. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Paginates,
    /// The break ends its line as a text-wrapping break of its run does: the text after it
    /// starts the next line of the paragraph, and a paragraph that starts or ends with it has
    /// one more line.
    ///
    /// - class: undocumented
    /// - status: measured
    EndsLine,
}
quirk!(HeaderFooterBreak: Paginates, EndsLine);

/// Which baseline of its line an inline drawing that is not a picture stands on: a DrawingML
/// shape, group or text box (`wp:inline`), or an inline VML shape, the bottom of its room on
/// that baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineShapeBaseline {
    /// The baseline that the page rounds to a device dot for the line's text. This keeps
    /// F-Office's drawing before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Rounded,
    /// The line's exact baseline, its exact top plus its baseline offset, before the page rounds
    /// it for the text, as an inline picture stands.
    ///
    /// - class: undocumented
    /// - status: measured
    Exact,
}
quirk!(InlineShapeBaseline: Rounded, Exact);

/// Where the page puts the text of a line of single automatic spacing, without a line grid,
/// whose height an inline object taller than the line's single line of text sets: an object of
/// a run that is not lowered, beside text on its line, on a line that the paragraph's space
/// after does not follow. The object stands on the line's exact baseline either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TallObjectBaseline {
    /// The line's exact baseline, its exact top plus the object's height, rounded once to a
    /// device dot. This keeps F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Rounded,
    /// Where the rules of a single line's box put the baseline of a line whose ascent is the
    /// object's height and whose descent is the text's: where the box's height rounds up, the
    /// rounded descent above the rounded exact bottom, and otherwise the form of the target's
    /// `SingleBaseline` below the box's rounded top, below the paragraph's space before on its
    /// first line.
    ///
    /// - class: undocumented
    /// - status: measured
    SingleBox,
}
quirk!(TallObjectBaseline: Rounded, SingleBox);

/// How far below the rounded top of its box the page puts the text of a line of automatic
/// spacing, without a line grid, whose height an inline object taller than the line's single
/// line of text sets, which the rules of a single line's box do not place
/// (`TallObjectBaseline`): a line that the paragraph's space after follows, or a line of
/// automatic spacing above single spacing. The object is of a run that is not lowered, beside
/// text on its line, and stands on the line's exact baseline either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TallObjectAscent {
    /// The line's exact baseline, its exact top plus the object's height, rounded once to a
    /// device dot, or the object's height below the rounded top where it is whole dots. This
    /// keeps F-Office's layout before the rules of the other variants.
    ///
    /// - class: undocumented
    /// - status: derived
    Rounded,
    /// The line's box holds its spaces as the box of a line of text does under the target's
    /// `MultipleBaseline`, with the object's height as its ascent: below the rounded top of the
    /// box, which holds the space before, the larger of the ascent part, the rounded space
    /// before plus the object's height taken in the nearest whole 1/4096 pt, a half up, then
    /// rounded to the nearest whole dot, a half dot up, and the descent part, the box's rounded
    /// height, which holds the space before, the object, the text's descent, the part of the
    /// spacing above single spacing and the space after that follows the line, less the
    /// rounded part below the descent and the rounded descent; under
    /// `MultipleBaseline::DescentAboveExtraOneDot`, at most one dot below the ascent part.
    ///
    /// - class: undocumented
    /// - status: measured
    HeldSpaces,
}
quirk!(TallObjectAscent: Rounded, HeldSpaces);

/// The font that a missing font whose font table entry names an East Asian character set gives
/// way to, for its Latin and its East Asian text, by the entry's font class (`w:family`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharsetClassFaces {
    /// Every class takes the one font of the set: `Yu Gothic` for Shift JIS, `Malgun Gothic`
    /// for Hangul, `Microsoft YaHei` for GB 2312 and `Microsoft JhengHei` for Big5. This is
    /// F-Office's choice before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    OneFace,
    /// The class `roman` takes the set's serif font, `Batang` for Hangul, `SimSun` for GB 2312
    /// and `PMingLiU` for Big5; Shift JIS has none and keeps `Yu Gothic`, and every other class,
    /// and an entry without a class, keeps the one font of the set.
    ///
    /// - class: undocumented
    /// - status: measured
    RomanSerif,
}
quirk!(CharsetClassFaces: OneFace, RomanSerif);

/// Whether the font table's alternate name (`w:altName`) of a missing font whose entry names an
/// East Asian character set draws the font's text when the alternate is a font that is not made
/// for East Asian text, and what draws the text otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LatinAlternate {
    /// The alternate draws the text where the caller has it, whatever it is made for. This is
    /// F-Office's choice before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Drawn,
    /// An alternate whose face states no East Asian code page draws no text, and the missing
    /// font gives way, for its Latin and its East Asian text, to a face of the set by the entry's
    /// font class: for Shift JIS, `BIZ UDMincho Medium`, `Yu Gothic`, `MS Mincho`,
    /// `HGGyoshotai` and `HGSoeiKakupoptai` for `roman`, `swiss`, `modern`, `script` and
    /// `decorative`, and `Klee One` for `auto` and no class; for Hangul, `Batang`, `Dotum` and
    /// `BatangChe` for `roman`, `swiss` and `modern`, `Batang` for `script` and `decorative`, and
    /// `Nanum Brush Script` for `auto` and no class; for GB 2312 and Big5, `Microsoft YaHei` and
    /// `Microsoft JhengHei` for `swiss`, `SimHei` and `MingLiU` for `modern`, and `SimSun` and
    /// `PMingLiU` for every other class. An alternate that the caller lacks counts as none, and
    /// one made for East Asian text draws the text.
    ///
    /// - class: undocumented
    /// - status: measured
    ClassFace,
}
quirk!(LatinAlternate: Drawn, ClassFace);

/// Which parts of a missing font's font table entry, and whether its name, give it an East Asian
/// set, whose font then draws its Latin and its East Asian text, and what the East Asian text of
/// a missing font without a set takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingFontSets {
    /// Only the entry's character set (`w:charset`) names a set; the East Asian text of a
    /// missing font without one takes `Microsoft YaHei`, as Word for Mac draws it.
    ///
    /// - class: undocumented
    /// - status: derived
    Charset,
    /// The character set names a set, or else, for a name that the target has no substitute of
    /// its own for, the first code page of the entry's font signature of Shift JIS, Wansung,
    /// Big5 and GB 2312, in that order, or else its Unicode range of Bopomofo, which names Big5;
    /// the class `roman` takes the serif font of the set as with the character set, and
    /// `MingLiU` for Big5 of the range. A name without an entry, for which the target has no
    /// substitute of its own, gives what Word knows of it: some names of Chinese fonts give the
    /// set and the class of their font, or stand for a font of the machine, and any other name
    /// with a character of the East Asian font gives Shift JIS. The East Asian text of a missing
    /// font without a set, with or without an entry, takes the faces of East Asian text in a
    /// Latin font: the target's substitute or the Latin fallback, which have no East Asian
    /// glyphs, and the fonts that Word tries for missing glyphs.
    ///
    /// - class: undocumented
    /// - status: measured
    CharsetSignatureOrName,
}
quirk!(MissingFontSets: Charset, CharsetSignatureOrName);

/// What a run's text element (`w:t`) does with the elements that it holds, which some
/// generators write between pieces of its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ElementsInText {
    /// The text element's text is the text of all its descendants, and the elements themselves
    /// do nothing. This is F-Office's choice before the rule of the other variant, and the
    /// reading of a part read without a target.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    Descendants,
    /// Each element acts as the run content that it names, in its place between the pieces of
    /// text: a break, a carriage return, a non-breaking hyphen, a symbol and a position tab do
    /// what they do in a run, a nested text element gives its text, and a tab is left out.
    /// Without `xml:space="preserve"`, line ends in the pieces are spaces, and only the two ends
    /// of the whole element are trimmed.
    ///
    /// - class: undocumented
    /// - status: measured
    RunContent,
}
quirk!(ElementsInText: Descendants, RunContent);

/// What a paragraph (`w:p`) inside a run's text element (`w:t`) does, which some generators
/// write in place of paragraphs of their own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParagraphsInText {
    /// The paragraph's text is part of the text element's text, in the run's properties, and the
    /// paragraph itself does nothing. This is F-Office's choice before the rule of the other
    /// variant, and the reading of a part read without a target.
    ///
    /// - class: undocumented
    /// - status: derived
    #[default]
    InText,
    /// The paragraph ends a paragraph in its place: the outer paragraph's content before it, in
    /// its own properties, and the nested paragraph's runs form a paragraph whose properties are
    /// the nested paragraph's properties applied over the outer paragraph's. The outer paragraph
    /// keeps the content after it, and its own mark.
    ///
    /// - class: undocumented
    /// - status: measured
    EndsParagraph,
}
quirk!(ParagraphsInText: InText, EndsParagraph);

/// What a `STYLEREF` field in a header or footer shows of a no-break space in the text that it
/// takes from the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleRefNoBreakSpace {
    /// The no-break space, which keeps the words on its two sides on one line. This is
    /// F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Kept,
    /// A plain space, where a line may break.
    ///
    /// - class: undocumented
    /// - status: derived
    Plain,
}
quirk!(StyleRefNoBreakSpace: Kept, Plain);

/// What a `STYLEREF` field in a header or footer shows of the spaces at the end of the text of
/// the paragraph that it finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleRefTrailingSpaces {
    /// The spaces, so a centered or right-aligned line of the field ends where they start.
    /// This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Kept,
    /// None of them: the field's text ends at the paragraph's last character that is not a
    /// space.
    ///
    /// - class: undocumented
    /// - status: derived
    Dropped,
}
quirk!(StyleRefTrailingSpaces: Kept, Dropped);

/// Where a tab goes whose next stop is a custom left stop past the line's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftStopPastEnd {
    /// To the stop, and the line runs on past its end. This is F-Office's layout before the
    /// rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    ToStop,
    /// To the line's end: on a line that holds something, the tab starts the next line, and
    /// there it ends at the line's end, its leader with it, so that the text after it starts
    /// the line after that.
    ///
    /// - class: undocumented
    /// - status: derived
    ToLineEnd,
}
quirk!(LeftStopPastEnd: ToStop, ToLineEnd);

/// What a line does, in a document of a compatibility mode before 15 or one that names no mode,
/// after a tab to a stop past the line's end, and where a tab after aligned text goes whose next
/// stop lies past the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabPastEndBefore15 {
    /// The line runs on only up to the stop: a word after it that ends past the stop starts the
    /// next line with the tab, and a tab to a default stop past the end starts the next line
    /// wherever it stands. This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    EndsAtStop,
    /// The line runs on past its end with all the text after the tab, up to a line break or
    /// the paragraph's end, as far as `PAST_END_LINE_LIMIT` from the column edge, where a word
    /// that would end past it starts the next line. A tab right after text that a right or a
    /// decimal stop places goes to its next stop on its line also when that is a default stop
    /// past the end.
    ///
    /// - class: undocumented
    /// - status: measured
    RunsOn,
}
quirk!(TabPastEndBefore15: EndsAtStop, RunsOn);

/// What a line does, from compatibility mode 15, with the text after a tab to a right, center or
/// decimal stop at or past the line's end that would end past the line's end, when a tab follows
/// the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignedTextPastEnd {
    /// F-Office's layout before the rule of the other variant: nothing breaks in such text.
    ///
    /// - class: undocumented
    /// - status: derived
    StaysWhole,
    /// Word for Windows ends the line at the last space of such text and moves the text's last
    /// word, with the tab after it, to the next line; one word moves there whole, with the tab
    /// before it. Header, footer and footnote paragraphs outside tables count text that ends
    /// exactly at the line's end as past it.
    ///
    /// - class: undocumented
    /// - status: measured
    Breaks,
}
quirk!(AlignedTextPastEnd: StaysWhole, Breaks);

/// The step of a tab leader's grid: what the device takes of the leader's character
/// (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaderSteps {
    /// The character's advance at its size, rounded to the target's leader step
    /// (`layout.leader_steps_per_inch`), or exact where the target has none. This is
    /// F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Advance,
    /// The character's device width in whole dots at its size in whole dots per em, a half up,
    /// where the face is the target's own and the target steps glyphs by whole dots
    /// (`GridAdvances::RightEdgeSteps`), as the device steps a glyph of text of a run without
    /// kerning; the advance as with `Advance` for another face.
    ///
    /// - class: undocumented
    /// - status: measured
    DeviceWidths,
}
quirk!(LeaderSteps: Advance, DeviceWidths);

/// The **leader's ends**: which cells of a tab leader's grid the leader fills between the text
/// before the tab and the text after it (`layout::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaderEnds {
    /// The cells that lie fully inside the tab's exact span. This is F-Office's layout before
    /// the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    ExactSpan,
    /// Where the target steps glyphs by whole dots (`GridAdvances::RightEdgeSteps`), the cells
    /// that lie fully between the tab's dot and the dot of the first glyph after the tab: the
    /// tab's dot is the one that the device gives a glyph whose exact place and advance are the
    /// tab's, after the glyphs before it and with the edge check. A tab with no text after it
    /// ends at its stop's dot, which the device takes from the stop's distance from the
    /// column's edge as it takes a line's start, for a stop of any kind.
    ///
    /// - class: undocumented
    /// - status: measured
    DrawnText,
}
quirk!(LeaderEnds: ExactSpan, DrawnText);

/// The **leading page break**: which line of a paragraph that starts with a page break, and
/// holds text after it, takes the paragraph's first-line start (its first-line indent or its
/// hanging start) and its list label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadingPageBreak {
    /// The break's own line, as on any paragraph: the text after the break starts where the
    /// other lines start, and the list label stays on the break's line on the page before.
    /// This is F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    OnBreakLine,
    /// The line after the leading page breaks: after all of them in a compatibility mode
    /// below 15, after the first of them from mode 15 (`LEADING_BREAK_MODE`). It starts at the
    /// first-line start and draws the list label, and the first break's line holds nothing.
    ///
    /// - class: undocumented
    /// - status: measured
    AfterBreak,
}
quirk!(LeadingPageBreak: OnBreakLine, AfterBreak);

/// The **fixed space widths**: how wide an en space (U+2002) and an em space (U+2003) are, in
/// the layout and in the device's steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixedSpaceWidths {
    /// The advance of the space's own glyph in its font. This is F-Office's layout before the
    /// rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    OwnGlyphs,
    /// The advance of the font's dash of the same name: the en dash (U+2013) for an en space
    /// and the em dash (U+2014) for an em space, where the font has the dash, and else the
    /// space's own.
    ///
    /// - class: undocumented
    /// - status: measured
    DashWidths,
}
quirk!(FixedSpaceWidths: OwnGlyphs, DashWidths);

/// The **missing white space glyph**: what a white space character draws where the face that
/// draws it has no glyph for it, such as an en space of a text form field's blank result, which
/// stays in its own face. Its width and its line's height do not change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingWhiteSpaceGlyph {
    /// The face's missing glyph, glyph 0, which most faces draw as a box. This is F-Office's
    /// drawing before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    MissingGlyph,
    /// The face's space glyph, the glyph of U+0020, which draws no ink, where the face has one.
    ///
    /// - class: undocumented
    /// - status: measured
    SpaceGlyph,
}
quirk!(MissingWhiteSpaceGlyph: MissingGlyph, SpaceGlyph);

/// What a justified line does where the settings ask for the justification of `WordPerfect`
/// (`w:wpJustification`) and the compatibility mode does not shrink the spaces of justified
/// lines: from the mode of Word 2013 the mode's own shrink holds, and the option changes
/// nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordPerfectJustification {
    /// The option changes nothing: the line takes a word only at its natural width. This is
    /// F-Office's layout before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    Ignored,
    /// The line takes a word while its natural width up to the word's end runs past its width
    /// by at most `WORDPERFECT_LINE_SHRINK` of that natural width, and narrows its characters to
    /// fit: where its letters and spaces all have one advance, every character by the same
    /// length; else first every space by up to a quarter of its width, then every character by
    /// the same length.
    ///
    /// - class: undocumented
    /// - status: measured
    ShrinksLine,
}
quirk!(WordPerfectJustification: Ignored, ShrinksLine);

/// What a justified line of a paragraph aligned with kashidas (`w:jc` `lowKashida`) does with
/// its free space in a compatibility mode below `KASHIDA_WORDS_MODE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KashidaJustification {
    /// The line widens its spaces only, as a line aligned `both` does. This is F-Office's layout
    /// before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    SpacesOnly,
    /// The line lengthens one joint of each of its last words that can take a kashida, with
    /// tatweel glyphs: as many words as their tatweels' advances on the device fit into the
    /// line's room on the device, strictly. The room is the line's width less the advances of
    /// its glyphs on the device, in whole dots. Each kashida is one tatweel's advance wide, and
    /// the spaces take the rest of the free space; where every such word takes one, the
    /// kashidas share the free space and the spaces keep their width. A word lengthens its last
    /// joint after a seen, sheen, sad or dad, or else the joint before the letter that ends one
    /// of its joined groups, by the class of that letter.
    ///
    /// - class: undocumented
    /// - status: measured
    LastWords,
}
quirk!(KashidaJustification: SpacesOnly, LastWords);

/// What a justified line of a paragraph aligned with kashidas (`w:jc` `lowKashida`) does with
/// its free space from the compatibility mode `KASHIDA_WORDS_MODE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeenKashidas {
    /// The line widens its spaces only, as a line aligned `both` does. This is F-Office's layout
    /// before the rule of the other variant.
    ///
    /// - class: undocumented
    /// - status: derived
    SpacesOnly,
    /// The line lengthens every letter joint after a seen, sheen, sad or dad with tatweel glyphs,
    /// all by one width in whole dots: the line's room on the device shared among them, the last
    /// in reading order taking what the equal shares leave, but at most `SEEN_KASHIDA_SPACES`
    /// widths of a space of the joint's face. The room is the line's width less the advances of
    /// its glyphs on the device, in whole dots. What those kashidas leave of the room, or all of
    /// it on a line without such a joint, goes to the letter joints before the last letter of a
    /// joined group that ends as an alef or a heh (alef and its forms, beh, teh, theh, peh, kaf,
    /// keheh, gaf, lam; teh marbuta, heh, heh with yeh, dal, thal) and is no ligature, and to the
    /// line's stretched spaces together: each such joint takes `FINAL_KASHIDA_SHARE` times what
    /// each space takes, not rounded to whole dots. The spaces take the rest of the free space.
    /// The line breaks with its spaces at their natural width: it takes no word by shrinking
    /// them.
    ///
    /// - class: undocumented
    /// - status: measured
    SeenAndFinalJoints,
}
quirk!(SeenKashidas: SpacesOnly, SeenAndFinalJoints);

/// The variant of every quirk for one target, as its profile names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quirks {
    /// See [`Markup`].
    pub(crate) markup: Markup,
    /// See [`GridAdvances`].
    pub(crate) grid_advances: GridAdvances,
    /// See [`PictureImage`].
    pub(crate) picture_image: PictureImage,
    /// See [`SuperscriptRise`].
    pub(crate) superscript_rise: SuperscriptRise,
    /// See [`ScriptPlacement`].
    pub(crate) script_placement: ScriptPlacement,
    /// See [`ScriptSize`].
    pub(crate) script_size: ScriptSize,
    /// See [`LineHeight`].
    pub(crate) line_height: LineHeight,
    /// See [`MultipleBaseline`].
    pub(crate) multiple_baseline: MultipleBaseline,
    /// See [`SpaceBeforeAscent`].
    pub(crate) space_before_ascent: SpaceBeforeAscent,
    /// See [`DroppedSpaceBox`].
    pub(crate) dropped_space_box: DroppedSpaceBox,
    /// See [`SingleBaseline`].
    pub(crate) single_baseline: SingleBaseline,
    /// See [`ExactBaseline`].
    pub(crate) exact_baseline: ExactBaseline,
    /// See [`LowMultipleBaseline`].
    pub(crate) low_multiple_baseline: LowMultipleBaseline,
    /// See [`ExactSpacedBottom`].
    pub(crate) exact_spaced_bottom: ExactSpacedBottom,
    /// See [`TableLines`].
    pub(crate) table_lines: TableLines,
    /// See [`CompoundTableLines`].
    pub(crate) compound_table_lines: CompoundTableLines,
    /// See [`CenteredTableLines`].
    pub(crate) centered_table_lines: CenteredTableLines,
    /// See [`CenteredTablePlace`].
    pub(crate) centered_table_place: CenteredTablePlace,
    /// See [`CenteredTableLinesBefore15`].
    pub(crate) centered_table_lines_before_15: CenteredTableLinesBefore15,
    /// See [`TableEdgeHalves`].
    pub(crate) table_edge_halves: TableEdgeHalves,
    /// See [`CenteredTableTextBefore15`].
    pub(crate) centered_table_text_before_15: CenteredTableTextBefore15,
    /// See [`EdgeTableText`].
    pub(crate) edge_table_text: EdgeTableText,
    /// See [`TurnedLineRoom`].
    pub(crate) turned_line_room: TurnedLineRoom,
    /// See [`TurnedAcrossDots`].
    pub(crate) turned_across_dots: TurnedAcrossDots,
    /// See [`TurnedPicture`].
    pub(crate) turned_picture: TurnedPicture,
    /// See [`BorderDashes`].
    pub(crate) border_dashes: BorderDashes,
    /// See [`ThreeDBorders`].
    pub(crate) three_d_borders: ThreeDBorders,
    /// See [`LargeGapBorders`].
    pub(crate) large_gap_borders: LargeGapBorders,
    /// See [`ArtPageBorders`].
    pub(crate) art_page_borders: ArtPageBorders,
    /// See [`WaveBorders`].
    pub(crate) wave_borders: WaveBorders,
    /// See [`BoxSideReach`].
    pub(crate) box_side_reach: BoxSideReach,
    /// See [`CellParagraphBorders`].
    pub(crate) cell_paragraph_borders: CellParagraphBorders,
    /// See [`LeftBorderFill`].
    pub(crate) left_border_fill: LeftBorderFill,
    /// See [`PicturePageBorders`].
    pub(crate) picture_page_borders: PicturePageBorders,
    /// See [`PageBorderLines`].
    pub(crate) page_border_lines: PageBorderLines,
    /// See [`TableIndent`].
    pub(crate) table_indent: TableIndent,
    /// See [`IndentLineRoom`].
    pub(crate) indent_line_room: IndentLineRoom,
    /// See [`PercentCellRounding`].
    pub(crate) percent_cell_rounding: PercentCellRounding,
    /// See [`HalfLineText`].
    pub(crate) half_line_text: HalfLineText,
    /// See [`RightToLeftEdge`].
    pub(crate) right_to_left_edge: RightToLeftEdge,
    /// See [`CellTextRoom`].
    pub(crate) cell_text_room: CellTextRoom,
    /// See [`UnsetCellMargins`].
    pub(crate) unset_cell_margins: UnsetCellMargins,
    /// See [`RowBelowHeaders`].
    pub(crate) row_below_headers: RowBelowHeaders,
    /// See [`SplitPartBelowHeaders`].
    pub(crate) split_part_below_headers: SplitPartBelowHeaders,
    /// See [`RowLineRoom`].
    pub(crate) row_line_room: RowLineRoom,
    /// See [`MergedTopRoom`].
    pub(crate) merged_top_room: MergedTopRoom,
    /// See [`MergedCellFill`].
    pub(crate) merged_cell_fill: MergedCellFill,
    /// See [`CellLineFills`].
    pub(crate) cell_line_fills: CellLineFills,
    /// See [`CellShadingOverride`].
    pub(crate) cell_shading_override: CellShadingOverride,
    /// See [`RowEndBorders`].
    pub(crate) row_end_borders: RowEndBorders,
    /// See [`SplitMergeAlign`].
    pub(crate) split_merge_align: SplitMergeAlign,
    /// See [`CarriedMergeMove`].
    pub(crate) carried_merge_move: CarriedMergeMove,
    /// See [`NestedRowMinimum`].
    pub(crate) nested_row_minimum: NestedRowMinimum,
    /// See [`NestedPartFoot`].
    pub(crate) nested_part_foot: NestedPartFoot,
    /// See [`NestedPartTop`].
    pub(crate) nested_part_top: NestedPartTop,
    /// See [`FloatingTableBreaks`].
    pub(crate) floating_table_breaks: FloatingTableBreaks,
    /// See [`LaterPartWidows`].
    pub(crate) later_part_widows: LaterPartWidows,
    /// See [`SplitRowFills`].
    pub(crate) split_row_fills: SplitRowFills,
    /// See [`CellPaintOrder`].
    pub(crate) cell_paint_order: CellPaintOrder,
    /// See [`PagePartJunctions`].
    pub(crate) page_part_junctions: PagePartJunctions,
    /// See [`CellBoxLines`].
    pub(crate) cell_box_lines: CellBoxLines,
    /// See [`SpacedOutlineOrder`].
    pub(crate) spaced_outline_order: SpacedOutlineOrder,
    /// See [`SpacedBoxPieces`].
    pub(crate) spaced_box_pieces: SpacedBoxPieces,
    /// See [`DepthShades`].
    pub(crate) depth_shades: DepthShades,
    /// See [`SpacedBoxSides`].
    pub(crate) spaced_box_sides: SpacedBoxSides,
    /// See [`SpacedOutlinePieces`].
    pub(crate) spaced_outline_pieces: SpacedOutlinePieces,
    /// See [`MergedCellLines`].
    pub(crate) merged_cell_lines: MergedCellLines,
    /// See [`HiddenLastMark`].
    pub(crate) hidden_last_mark: HiddenLastMark,
    /// See [`HiddenHeaderFooterEnd`].
    pub(crate) hidden_header_footer_end: HiddenHeaderFooterEnd,
    /// See [`ExactRowMargin`].
    pub(crate) exact_row_margin: ExactRowMargin,
    /// See [`CellFrames`].
    pub(crate) cell_frames: CellFrames,
    /// See [`DisplayFractionRoom`].
    pub(crate) display_fraction_room: DisplayFractionRoom,
    /// See [`InkRoomShift`].
    pub(crate) ink_room_shift: InkRoomShift,
    /// See [`ScriptMoveRest`].
    pub(crate) script_move_rest: ScriptMoveRest,
    /// See [`GrownDelimiters`].
    pub(crate) grown_delimiters: GrownDelimiters,
    /// See [`NaryGrowth`].
    pub(crate) nary_growth: NaryGrowth,
    /// See [`ScriptRoom`].
    pub(crate) script_room: ScriptRoom,
    /// See [`VmlObjectSize`].
    pub(crate) vml_object_size: VmlObjectSize,
    /// See [`GridSingleLine`].
    pub(crate) grid_single_line: GridSingleLine,
    /// See [`GridMultipleLine`].
    pub(crate) grid_multiple_line: GridMultipleLine,
    /// See [`GridStepsTop`].
    pub(crate) grid_steps_top: GridStepsTop,
    /// See [`ObjectAscent`].
    pub(crate) object_ascent: ObjectAscent,
    /// See [`LoweredPictureAscent`].
    pub(crate) lowered_picture_ascent: LoweredPictureAscent,
    /// See [`UnderlinedObjectRoom`].
    pub(crate) underlined_object_room: UnderlinedObjectRoom,
    /// See [`ObjectLineMultiple`].
    pub(crate) object_line_multiple: ObjectLineMultiple,
    /// See [`HorizontalRuleRoom`].
    pub(crate) horizontal_rule_room: HorizontalRuleRoom,
    /// See [`RaisedRunSpacing`].
    pub(crate) raised_run_spacing: RaisedRunSpacing,
    /// See [`FaceRoomSpacing`].
    pub(crate) face_room_spacing: FaceRoomSpacing,
    /// See [`MarkFace`].
    pub(crate) mark_face: MarkFace,
    /// See [`BlockedLines`].
    pub(crate) blocked_lines: BlockedLines,
    /// See [`BandHeight`].
    pub(crate) band_height: BandHeight,
    /// See [`FloatingTableTop`].
    pub(crate) floating_table_top: FloatingTableTop,
    /// See [`FloatingTableLeft`].
    pub(crate) floating_table_left: FloatingTableLeft,
    /// See [`FrameLeft`].
    pub(crate) frame_left: FrameLeft,
    /// See [`FrameLastBox`].
    pub(crate) frame_last_box: FrameLastBox,
    /// See [`TextBoxLastBox`].
    pub(crate) text_box_last_box: TextBoxLastBox,
    /// See [`FrameTop`].
    pub(crate) frame_top: FrameTop,
    /// See [`FrameLastLine`].
    pub(crate) frame_last_line: FrameLastLine,
    /// See [`FrameTwips`].
    pub(crate) frame_twips: FrameTwips,
    /// See [`HeaderTwips`].
    pub(crate) header_twips_rest: HeaderTwips,
    /// See [`BoxOutlineLeft`].
    pub(crate) box_outline_left: BoxOutlineLeft,
    /// See [`BoxTextTop`].
    pub(crate) box_text_top: BoxTextTop,
    /// See [`BoxLastLine`].
    pub(crate) box_last_line: BoxLastLine,
    /// See [`AreaShare`].
    pub(crate) area_share: AreaShare,
    /// See [`AlignedEffectTop`].
    pub(crate) aligned_effect_top: AlignedEffectTop,
    /// See [`VmlAlignedBox`].
    pub(crate) vml_aligned_box: VmlAlignedBox,
    /// See [`ShareSize`].
    pub(crate) share_size: ShareSize,
    /// See [`SmartArtLowSpacing`].
    pub(crate) smartart_low_spacing: SmartArtLowSpacing,
    /// See [`VmlBoxOutline`].
    pub(crate) vml_box_outline: VmlBoxOutline,
    /// See [`FrameFittedWidth`].
    pub(crate) frame_fitted_width: FrameFittedWidth,
    /// See [`ListLabelDescent`].
    pub(crate) list_label_descent: ListLabelDescent,
    /// See [`LabelAloneRise`].
    pub(crate) label_alone_rise: LabelAloneRise,
    /// See [`AlignmentWithNotes`].
    pub(crate) alignment_with_notes: AlignmentWithNotes,
    /// See [`InvisibleCharacters`].
    pub(crate) invisible_characters: InvisibleCharacters,
    /// See [`TextBoxContent`].
    pub(crate) text_box_content: TextBoxContent,
    /// See [`TextBoxClip`].
    pub(crate) text_box_clip: TextBoxClip,
    /// See [`TextBoxColumns`].
    pub(crate) text_box_columns: TextBoxColumns,
    /// See [`FromLine`].
    pub(crate) from_line: FromLine,
    /// See [`CellClip`].
    pub(crate) cell_clip: CellClip,
    /// See [`CellDrawingBounds`].
    pub(crate) cell_drawing_bounds: CellDrawingBounds,
    /// See [`CellFillSides`].
    pub(crate) cell_fill_sides: CellFillSides,
    /// See [`CellFillRows`].
    pub(crate) cell_fill_rows: CellFillRows,
    /// See [`CellTopBand`].
    pub(crate) cell_top_band: CellTopBand,
    /// See [`SpacedCellText`].
    pub(crate) spaced_cell_text: SpacedCellText,
    /// See [`SpacedColumns`].
    pub(crate) spaced_columns: SpacedColumns,
    /// See [`SpacedTableBreaks`].
    pub(crate) spaced_table_breaks: SpacedTableBreaks,
    /// See [`CharGridRightIndent`].
    pub(crate) char_grid_right_indent: CharGridRightIndent,
    /// See [`StyleRegionBorders`].
    pub(crate) style_region_borders: StyleRegionBorders,
    /// See [`ContinuousSectionEnd`].
    pub(crate) continuous_section_end: ContinuousSectionEnd,
    /// See [`SectionEndFoot`].
    pub(crate) section_end_foot: SectionEndFoot,
    /// See [`PageBreakBeforeSpace`].
    pub(crate) page_break_before_space: PageBreakBeforeSpace,
    /// See [`LeadingBreakSpace`].
    pub(crate) leading_break_space: LeadingBreakSpace,
    /// See [`ZeroFontSize`].
    pub(crate) zero_font_size: ZeroFontSize,
    /// See [`SavedDateWithoutPicture`].
    pub(crate) saved_date_without_picture: SavedDateWithoutPicture,
    /// See [`SymbolText`].
    pub(crate) symbol_text: SymbolText,
    /// See [`MirroredBracketText`].
    pub(crate) mirrored_bracket_text: MirroredBracketText,
    /// See [`ShapedGlyphText`].
    pub(crate) shaped_glyph_text: ShapedGlyphText,
    /// See [`BodyFieldResults`].
    pub(crate) body_field_results: BodyFieldResults,
    /// See [`TocLinkStyle`].
    pub(crate) toc_link_style: TocLinkStyle,
    /// See [`HeaderFieldResults`].
    pub(crate) header_field_results: HeaderFieldResults,
    /// See [`PropertyDateZone`].
    pub(crate) property_date_zone: PropertyDateZone,
    /// See [`SyntheticBoldWidth`].
    pub(crate) synthetic_bold_width: SyntheticBoldWidth,
    /// See [`WrittenWidths`].
    pub(crate) written_widths: WrittenWidths,
    /// See [`HelveticaLine`].
    pub(crate) helvetica_line: HelveticaLine,
    /// See [`OffPageObjects`].
    pub(crate) off_page_objects: OffPageObjects,
    /// See [`GlyphSegments`].
    pub(crate) glyph_segments: GlyphSegments,
    /// See [`DeviceAdvance`].
    pub(crate) device_advance: DeviceAdvance,
    /// See [`ComputedFieldFormat`].
    pub(crate) computed_field_format: ComputedFieldFormat,
    /// See [`ComputedFieldDecorations`].
    pub(crate) computed_field_decorations: ComputedFieldDecorations,
    /// See [`BuiltInList`].
    pub(crate) built_in_list: BuiltInList,
    /// See [`GlyphEdgeCheck`].
    pub(crate) glyph_edge_check: GlyphEdgeCheck,
    /// See [`SpacedLastGlyph`].
    pub(crate) spaced_last_glyph: SpacedLastGlyph,
    /// See [`StretchedSpaceShare`].
    pub(crate) stretched_space_share: StretchedSpaceShare,
    /// See [`NoBreakSpaceShare`].
    pub(crate) no_break_space_share: NoBreakSpaceShare,
    /// See [`FontSideChange`].
    pub(crate) font_side_change: FontSideChange,
    /// See [`FormatCharacterObjects`].
    pub(crate) format_character_objects: FormatCharacterObjects,
    /// See [`EquationObjects`].
    pub(crate) equation_objects: EquationObjects,
    /// See [`MathBarDots`].
    pub(crate) math_bar_dots: MathBarDots,
    /// See [`EquationSpaceStarts`].
    pub(crate) equation_space_starts: EquationSpaceStarts,
    /// See [`EquationRunSteps`].
    pub(crate) equation_run_steps: EquationRunSteps,
    /// See [`DisplayStarts`].
    pub(crate) display_starts: DisplayStarts,
    /// See [`EquationEndItalic`].
    pub(crate) equation_end_italic: EquationEndItalic,
    /// See [`EquationTextStarts`].
    pub(crate) equation_text_starts: EquationTextStarts,
    /// See [`RightToLeftObjectCount`].
    pub(crate) right_to_left_object_count: RightToLeftObjectCount,
    /// See [`HyperlinkObjects`].
    pub(crate) hyperlink_objects: HyperlinkObjects,
    /// See [`FieldBuffer`].
    pub(crate) field_buffer: FieldBuffer,
    /// See [`CommentBuffer`].
    pub(crate) comment_buffer: CommentBuffer,
    /// See [`BookmarkText`].
    pub(crate) bookmark_text: BookmarkText,
    /// See [`ZeroRevision`].
    pub(crate) zero_revision: ZeroRevision,
    /// See [`RemovedTextObjects`].
    pub(crate) removed_text_objects: RemovedTextObjects,
    /// See [`ControlObjects`].
    pub(crate) control_objects: ControlObjects,
    /// See [`InsertionRevision`].
    pub(crate) insertion_revision: InsertionRevision,
    /// See [`NonBreakingHyphen`].
    pub(crate) non_breaking_hyphen: NonBreakingHyphen,
    /// See [`HintedFontSide`].
    pub(crate) hinted_font_side: HintedFontSide,
    /// See [`HintedSlot`].
    pub(crate) hinted_slot: HintedSlot,
    /// See [`ThemeEastAsian`].
    pub(crate) theme_east_asian: ThemeEastAsian,
    /// See [`WriterAdjustments`].
    pub(crate) writer_adjustments: WriterAdjustments,
    /// See [`PageWithoutSection`].
    pub(crate) page_without_section: PageWithoutSection,
    /// See [`SmallPageSides`].
    pub(crate) small_page_sides: SmallPageSides,
    /// See [`TemplateTheme`].
    pub(crate) template_theme: TemplateTheme,
    /// See [`LinkedStyles`].
    pub(crate) linked_styles: LinkedStyles,
    /// See [`ParagraphStyleReference`].
    pub(crate) paragraph_style_reference: ParagraphStyleReference,
    /// See [`RunStyleReference`].
    pub(crate) run_style_reference: RunStyleReference,
    /// See [`InlineVmlSize`].
    pub(crate) inline_vml_size: InlineVmlSize,
    /// See [`VmlPictureRoom`].
    pub(crate) vml_picture_room: VmlPictureRoom,
    /// See [`WmfForm`].
    pub(crate) wmf_form: WmfForm,
    /// See [`VmlPreviewRoom`].
    pub(crate) vml_preview_room: VmlPreviewRoom,
    /// See [`VmlTextPath`].
    pub(crate) vml_text_path: VmlTextPath,
    /// See [`StoryMarginArea`].
    pub(crate) story_margin_area: StoryMarginArea,
    /// See [`KernedDeviceWidths`].
    pub(crate) kerned_device_widths: KernedDeviceWidths,
    /// See [`LigatureSteps`].
    pub(crate) ligature_steps: LigatureSteps,
    /// See [`KerningTableRead`].
    pub(crate) kerning_table_read: KerningTableRead,
    /// See [`LineStartHalves`].
    pub(crate) line_start_halves: LineStartHalves,
    /// See [`FirstLineIndentHalves`].
    pub(crate) first_line_indent_halves: FirstLineIndentHalves,
    /// See [`ColumnWidths`].
    pub(crate) column_widths: ColumnWidths,
    /// See [`RightToLeftSectionColumns`].
    pub(crate) right_to_left_section_columns: RightToLeftSectionColumns,
    /// See [`ColumnEdgeHalves`].
    pub(crate) column_edge_halves: ColumnEdgeHalves,
    /// See [`ColumnSeparator`].
    pub(crate) column_separator: ColumnSeparator,
    /// See [`HiddenMarkBorders`].
    pub(crate) hidden_mark_borders: HiddenMarkBorders,
    /// See [`WrapEdgeDot`].
    pub(crate) wrap_edge_dot: WrapEdgeDot,
    /// See [`MixedRunNumbers`].
    pub(crate) mixed_run_numbers: MixedRunNumbers,
    /// See [`NoteMarkPlace`].
    pub(crate) note_mark_place: NoteMarkPlace,
    /// See [`NoteStartSteps`].
    pub(crate) note_start_steps: NoteStartSteps,
    /// See [`TopHalves`].
    pub(crate) top_halves: TopHalves,
    /// See [`ShiftDots`].
    pub(crate) shift_dots: ShiftDots,
    /// See [`LineHeightUnit`].
    pub(crate) line_height_unit: LineHeightUnit,
    /// See [`TwipLengthUnit`].
    pub(crate) twip_length_unit: TwipLengthUnit,
    /// See [`GridPitchUnit`].
    pub(crate) grid_pitch_unit: GridPitchUnit,
    /// See [`ExactBoxLength`].
    pub(crate) exact_box_length: ExactBoxLength,
    /// See [`ExactFifthHalves`].
    pub(crate) exact_fifth_halves: ExactFifthHalves,
    /// See [`FooterHalves`].
    pub(crate) footer_halves: FooterHalves,
    /// See [`HeaderHalves`].
    pub(crate) header_halves: HeaderHalves,
    /// See [`AlignedEnds`].
    pub(crate) aligned_ends: AlignedEnds,
    /// See [`AlignedLineSegments`].
    pub(crate) aligned_line_segments: AlignedLineSegments,
    /// See [`AlignedTabEnd`].
    pub(crate) aligned_tab_end: AlignedTabEnd,
    /// See [`RightToLeftLineStart`].
    pub(crate) right_to_left_line_start: RightToLeftLineStart,
    /// See [`RightToLeftLineEdge`].
    pub(crate) right_to_left_line_edge: RightToLeftLineEdge,
    /// See [`RightToLeftJustifiedLine`].
    pub(crate) right_to_left_justified_line: RightToLeftJustifiedLine,
    /// See [`RightToLeftSteps`].
    pub(crate) right_to_left_steps: RightToLeftSteps,
    /// See [`RightToLeftPlacements`].
    pub(crate) right_to_left_placements: RightToLeftPlacements,
    /// See [`VerticalPlacements`].
    pub(crate) vertical_placements: VerticalPlacements,
    /// See [`RightToLeftCount`].
    pub(crate) right_to_left_count: RightToLeftCount,
    /// See [`RightToLeftCenteredLine`].
    pub(crate) right_to_left_centered_line: RightToLeftCenteredLine,
    /// See [`RightToLeftEndSpace`].
    pub(crate) right_to_left_end_space: RightToLeftEndSpace,
    /// See [`RightToLeftTrailingSpaceEnd`].
    pub(crate) right_to_left_trailing_space_end: RightToLeftTrailingSpaceEnd,
    /// See [`RightToLeftEndSpaceObject`].
    pub(crate) right_to_left_end_space_object: RightToLeftEndSpaceObject,
    /// See [`AlignedLineEdge`].
    pub(crate) aligned_line_edge: AlignedLineEdge,
    /// See [`PageOffsetSizes`].
    pub(crate) page_offset_sizes: PageOffsetSizes,
    /// See [`PageOffsetProduct`].
    pub(crate) page_offset_product: PageOffsetProduct,
    /// See [`CharacterSpacingCount`].
    pub(crate) character_spacing_count: CharacterSpacingCount,
    /// See [`RestartCount`].
    pub(crate) restart_count: RestartCount,
    /// See [`EdgeShares`].
    pub(crate) edge_shares: EdgeShares,
    /// See [`WriterSpacing`].
    pub(crate) writer_spacing: WriterSpacing,
    /// See [`WrittenSpacing`].
    pub(crate) written_spacing: WrittenSpacing,
    /// See [`ScaledGlyphs`].
    pub(crate) scaled_glyphs: ScaledGlyphs,
    /// See [`EastAsianAutoSpace`].
    pub(crate) east_asian_auto_space: EastAsianAutoSpace,
    /// See [`NoneBorders`].
    pub(crate) none_borders: NoneBorders,
    /// See [`BorderWidthUnit`].
    pub(crate) border_width_unit: BorderWidthUnit,
    /// See [`SectionEndBorders`].
    pub(crate) section_end_borders: SectionEndBorders,
    /// See [`MissingFontFallback`].
    pub(crate) missing_font_fallback: MissingFontFallback,
    /// See [`SuffixedFontNames`].
    pub(crate) suffixed_font_names: SuffixedFontNames,
    /// See [`ChartPlotArea`].
    pub(crate) chart_plot_area: ChartPlotArea,
    /// See [`InlineRoom`].
    pub(crate) inline_room: InlineRoom,
    /// See [`BorderSpace`].
    pub(crate) border_space: BorderSpace,
    /// See [`BorderRoomBaseline`].
    pub(crate) border_room_baseline: BorderRoomBaseline,
    /// See [`TopBorderPlace`].
    pub(crate) top_border_place: TopBorderPlace,
    /// See [`BorderTextEdge`].
    pub(crate) border_text_edge: BorderTextEdge,
    /// See [`MultipleTopBorder`].
    pub(crate) multiple_top_border: MultipleTopBorder,
    /// See [`MultipleBottomBorder`].
    pub(crate) multiple_bottom_border: MultipleBottomBorder,
    /// See [`BottomBorderSpaceAfter`].
    pub(crate) bottom_border_space_after: BottomBorderSpaceAfter,
    /// See [`BorderSides`].
    pub(crate) border_sides: BorderSides,
    /// See [`BetweenBorders`].
    pub(crate) between_borders: BetweenBorders,
    /// See [`BottomBorderParts`].
    pub(crate) bottom_border_parts: BottomBorderParts,
    /// See [`FillAtLines`].
    pub(crate) fill_at_lines: FillAtLines,
    /// See [`SpaceAfterFill`].
    pub(crate) space_after_fill: SpaceAfterFill,
    /// See [`CellSpaceAfter`].
    pub(crate) cell_space_after: CellSpaceAfter,
    /// See [`AtLeastSpaceAfter`].
    pub(crate) at_least_space_after: AtLeastSpaceAfter,
    /// See [`LowSpaceAfter`].
    pub(crate) low_space_after: LowSpaceAfter,
    /// See [`CenteredLine`].
    pub(crate) centered_line: CenteredLine,
    /// See [`CenteredMultiple`].
    pub(crate) centered_multiple: CenteredMultiple,
    /// See [`SoftBreakLine`].
    pub(crate) soft_break_line: SoftBreakLine,
    /// See [`OverfullLineSide`].
    pub(crate) overfull_line_side: OverfullLineSide,
    /// See [`FixedAutoSpacing`].
    pub(crate) fixed_auto_spacing: FixedAutoSpacing,
    /// See [`CellEndListSpace`].
    pub(crate) cell_end_list_space: CellEndListSpace,
    /// See [`CheckBoxSide`].
    pub(crate) check_box_side: CheckBoxSide,
    /// See [`RightToLeftCheckBoxPlace`].
    pub(crate) right_to_left_check_box_place: RightToLeftCheckBoxPlace,
    /// See [`ListLevelReading`].
    pub(crate) list_level_reading: ListLevelReading,
    /// See [`RepeatedNoteId`].
    pub(crate) repeated_note_id: RepeatedNoteId,
    /// See [`SeparatorSpaceAfter`].
    pub(crate) separator_space_after: SeparatorSpaceAfter,
    /// See [`RestartSide`].
    pub(crate) restart_side: RestartSide,
    /// See [`PolygonWrap`].
    pub(crate) polygon_wrap: PolygonWrap,
    /// See [`StepEnd`].
    pub(crate) step_end: StepEnd,
    /// See [`LineWrapBand`].
    pub(crate) line_wrap_band: LineWrapBand,
    /// See [`PolygonPlace`].
    pub(crate) polygon_place: PolygonPlace,
    /// See [`MarkShrinkBefore15`].
    pub(crate) mark_shrink_before_15: MarkShrinkBefore15,
    /// See [`OwnSeparatorSpacing`].
    pub(crate) own_separator_spacing: OwnSeparatorSpacing,
    /// See [`WidowForecast`].
    pub(crate) widow_forecast: WidowForecast,
    /// See [`LastPageBalance`].
    pub(crate) last_page_balance: LastPageBalance,
    /// See [`ColumnBalanceBefore15`].
    pub(crate) column_balance_before_15: ColumnBalanceBefore15,
    /// See [`ColumnTopSpace`].
    pub(crate) column_top_space: ColumnTopSpace,
    /// See [`DeletedTableTop`].
    pub(crate) deleted_table_top: DeletedTableTop,
    /// See [`FootBorderRoom`].
    pub(crate) foot_border_room: FootBorderRoom,
    /// See [`LowMultipleFoot`].
    pub(crate) low_multiple_foot: LowMultipleFoot,
    /// See [`PageBreakEnd`].
    pub(crate) page_break_end: PageBreakEnd,
    /// See [`MovedBoxTop`].
    pub(crate) moved_box_top: MovedBoxTop,
    /// See [`LonePageBreakBorders`].
    pub(crate) lone_page_break_borders: LonePageBreakBorders,
    /// See [`LeadingBreakBorders`].
    pub(crate) leading_break_borders: LeadingBreakBorders,
    /// See [`BoxCorners`].
    pub(crate) box_corners: BoxCorners,
    /// See [`TableJoints`].
    pub(crate) table_joints: TableJoints,
    /// See [`AdjacentTables`].
    pub(crate) adjacent_tables: AdjacentTables,
    /// See [`CellLineTies`].
    pub(crate) cell_line_ties: CellLineTies,
    /// See [`EndnoteSeparatorKeep`].
    pub(crate) endnote_separator_keep: EndnoteSeparatorKeep,
    /// See [`ClosingDashStart`].
    pub(crate) closing_dash_start: ClosingDashStart,
    /// See [`SmallGapBorders`].
    pub(crate) small_gap_borders: SmallGapBorders,
    /// See [`ShadowedBorderSides`].
    pub(crate) shadowed_border_sides: ShadowedBorderSides,
    /// See [`PageBorderShadows`].
    pub(crate) page_border_shadows: PageBorderShadows,
    /// See [`PageBorderEdges`].
    pub(crate) page_border_edges: PageBorderEdges,
    /// See [`FourComponentInks`].
    pub(crate) four_component_inks: FourComponentInks,
    /// See [`ComplexItalicFace`].
    pub(crate) complex_italic_face: ComplexItalicFace,
    /// See [`MissingComplexFont`].
    pub(crate) missing_complex_font: MissingComplexFont,
    /// See [`MissingComplexOthers`].
    pub(crate) missing_complex_others: MissingComplexOthers,
    /// See [`SubstituteFaces`].
    pub(crate) substitute_faces: SubstituteFaces,
    /// See [`ChartAxisRoom`].
    pub(crate) chart_axis_room: ChartAxisRoom,
    /// See [`ChartDataLabels`].
    pub(crate) chart_data_labels: ChartDataLabels,
    /// See [`ChartAutomaticTitle`].
    pub(crate) chart_automatic_title: ChartAutomaticTitle,
    /// See [`ChartStyleLook`].
    pub(crate) chart_style_look: ChartStyleLook,
    /// See [`ChartTitleText`].
    pub(crate) chart_title_text: ChartTitleText,
    /// See [`ChartTitlePlaceholder`].
    pub(crate) chart_title_placeholder: ChartTitlePlaceholder,
    /// See [`ChartScatter`].
    pub(crate) chart_scatter: ChartScatter,
    /// See [`ChartHorizontalBars`].
    pub(crate) chart_horizontal_bars: ChartHorizontalBars,
    /// See [`ChartPies`].
    pub(crate) chart_pies: ChartPies,
    /// See [`ChartPies3D`].
    pub(crate) chart_pies_3d: ChartPies3D,
    /// See [`ChartColumns3D`].
    pub(crate) chart_columns_3d: ChartColumns3D,
    /// See [`ShapeShadows`].
    pub(crate) shape_shadows: ShapeShadows,
    /// See [`PatternFills`].
    pub(crate) pattern_fills: PatternFills,
    /// See [`ChartShadows`].
    pub(crate) chart_shadows: ChartShadows,
    /// See [`TranslucentPaint`].
    pub(crate) translucent_paint: TranslucentPaint,
    /// See [`PictureShadows`].
    pub(crate) picture_shadows: PictureShadows,
    /// See [`PictureAspect`].
    pub(crate) picture_aspect: PictureAspect,
    /// See [`TextShadows`].
    pub(crate) text_shadows: TextShadows,
    /// See [`PictureTurns`].
    pub(crate) picture_turns: PictureTurns,
    /// See [`InlinePictureClip`].
    pub(crate) inline_picture_clip: InlinePictureClip,
    /// See [`ChartAreaLine`].
    pub(crate) chart_area_line: ChartAreaLine,
    /// See [`InlineChartClip`].
    pub(crate) inline_chart_clip: InlineChartClip,
    /// See [`ChartLineStrokes`].
    pub(crate) chart_line_strokes: ChartLineStrokes,
    /// See [`ChartCompoundLines`].
    pub(crate) chart_compound_lines: ChartCompoundLines,
    /// See [`ChartMarkerLooks`].
    pub(crate) chart_marker_looks: ChartMarkerLooks,
    /// See [`ChartDeletedAxis`].
    pub(crate) chart_deleted_axis: ChartDeletedAxis,
    /// See [`ChartLowLabels`].
    pub(crate) chart_low_labels: ChartLowLabels,
    /// See [`ChartAxisTitles`].
    pub(crate) chart_axis_titles: ChartAxisTitles,
    /// See [`ChartBlankPoints`].
    pub(crate) chart_blank_points: ChartBlankPoints,
    /// See [`ChartStackedBars`].
    pub(crate) chart_stacked_bars: ChartStackedBars,
    /// See [`ChartPieExplosion`].
    pub(crate) chart_pie_explosion: ChartPieExplosion,
    /// See [`ChartPointLabels`].
    pub(crate) chart_point_labels: ChartPointLabels,
    /// See [`ChartLabelWrap`].
    pub(crate) chart_label_wrap: ChartLabelWrap,
    /// See [`ChartLabelKeys`].
    pub(crate) chart_label_keys: ChartLabelKeys,
    /// See [`ChartMissingFlags`].
    pub(crate) chart_missing_flags: ChartMissingFlags,
    /// See [`ChartViewAngles`].
    pub(crate) chart_view_angles: ChartViewAngles,
    /// See [`ChartBarVaryColors`].
    pub(crate) chart_bar_vary_colors: ChartBarVaryColors,
    /// See [`ChartDoughnuts`].
    pub(crate) chart_doughnuts: ChartDoughnuts,
    /// See [`ChartComboCharts`].
    pub(crate) chart_combo_charts: ChartComboCharts,
    /// See [`ChartAxisCrossings`].
    pub(crate) chart_axis_crossings: ChartAxisCrossings,
    /// See [`ChartLabelFormats`].
    pub(crate) chart_label_formats: ChartLabelFormats,
    /// See [`ChartAxisOrder`].
    pub(crate) chart_axis_order: ChartAxisOrder,
    /// See [`ChartSliceOutline`].
    pub(crate) chart_slice_outline: ChartSliceOutline,
    /// See [`ChartDisplayUnits`].
    pub(crate) chart_display_units: ChartDisplayUnits,
    /// See [`ChartUnitLabel`].
    pub(crate) chart_unit_label: ChartUnitLabel,
    /// See [`ChartSmoothLines`].
    pub(crate) chart_smooth_lines: ChartSmoothLines,
    /// See [`ChartScatterLabels`].
    pub(crate) chart_scatter_labels: ChartScatterLabels,
    /// See [`ChartTitleBoxes`].
    pub(crate) chart_title_boxes: ChartTitleBoxes,
    /// See [`ChartTrendlines`].
    pub(crate) chart_trendlines: ChartTrendlines,
    /// See [`ChartLineClip`].
    pub(crate) chart_line_clip: ChartLineClip,
    /// See [`AlignedTabOverrun`].
    pub(crate) aligned_tab_overrun: AlignedTabOverrun,
    /// See [`NoteReferenceBreak`].
    pub(crate) note_reference_break: NoteReferenceBreak,
    /// See [`NonBreakingHyphenSpaces`].
    pub(crate) non_breaking_hyphen_spaces: NonBreakingHyphenSpaces,
    /// See [`CellBreak`].
    pub(crate) cell_break: CellBreak,
    /// See [`HeaderFooterBreak`].
    pub(crate) header_footer_break: HeaderFooterBreak,
    /// See [`InlineShapeBaseline`].
    pub(crate) inline_shape_baseline: InlineShapeBaseline,
    /// See [`TallObjectBaseline`].
    pub(crate) tall_object_baseline: TallObjectBaseline,
    /// See [`TallObjectAscent`].
    pub(crate) tall_object_ascent: TallObjectAscent,
    /// See [`CharsetClassFaces`].
    pub(crate) charset_class_faces: CharsetClassFaces,
    /// See [`LatinAlternate`].
    pub(crate) latin_alternate: LatinAlternate,
    /// See [`MissingFontSets`].
    pub(crate) missing_font_sets: MissingFontSets,
    /// See [`ElementsInText`].
    pub(crate) elements_in_text: ElementsInText,
    /// See [`ParagraphsInText`].
    pub(crate) paragraphs_in_text: ParagraphsInText,
    /// See [`StyleRefNoBreakSpace`].
    pub(crate) style_ref_no_break_space: StyleRefNoBreakSpace,
    /// See [`StyleRefTrailingSpaces`].
    pub(crate) style_ref_trailing_spaces: StyleRefTrailingSpaces,
    /// See [`LeftStopPastEnd`].
    pub(crate) left_stop_past_end: LeftStopPastEnd,
    /// See [`TabPastEndBefore15`].
    pub(crate) tab_past_end_before_15: TabPastEndBefore15,
    /// See [`AlignedTextPastEnd`].
    pub(crate) aligned_text_past_end: AlignedTextPastEnd,
    /// See [`LeaderSteps`].
    pub(crate) leader_steps: LeaderSteps,
    /// See [`LeaderEnds`].
    pub(crate) leader_ends: LeaderEnds,
    /// See [`LeadingPageBreak`].
    pub(crate) leading_page_break: LeadingPageBreak,
    /// See [`FixedSpaceWidths`].
    pub(crate) fixed_space_widths: FixedSpaceWidths,
    /// See [`MissingWhiteSpaceGlyph`].
    pub(crate) missing_white_space_glyph: MissingWhiteSpaceGlyph,
    /// See [`WordPerfectJustification`].
    pub(crate) word_perfect_justification: WordPerfectJustification,
    /// See [`KashidaJustification`].
    pub(crate) kashida_justification: KashidaJustification,
    /// See [`SeenKashidas`].
    pub(crate) seen_kashidas: SeenKashidas,
    /// See [`AutomaticHyphenation`].
    pub(crate) automatic_hyphenation: AutomaticHyphenation,
    /// See [`ScaledSteps`].
    pub(crate) scaled_steps: ScaledSteps,
    /// See [`UnderlineForms`].
    pub(crate) underline_forms: UnderlineForms,
    /// See [`DistributedGaps`].
    pub(crate) distributed_gaps: DistributedGaps,
    /// See [`EmphasisMarks`].
    pub(crate) emphasis_marks: EmphasisMarks,
    /// See [`PictureLinePlace`].
    pub(crate) picture_line_place: PictureLinePlace,
    /// See [`MetafileTopAscent`].
    pub(crate) metafile_top_ascent: MetafileTopAscent,
    /// See [`EmfFrameSpan`].
    pub(crate) emf_frame_span: EmfFrameSpan,
    /// See [`EastAsianUnderline`].
    pub(crate) east_asian_underline: EastAsianUnderline,
    /// See [`NumberForms`].
    pub(crate) number_forms: NumberForms,
    /// See [`PageBorderCorners`].
    pub(crate) page_border_corners: PageBorderCorners,
    /// See [`PageBorderGaps`].
    pub(crate) page_border_gaps: PageBorderGaps,
    /// See [`PageBorderDashes`].
    pub(crate) page_border_dashes: PageBorderDashes,
    /// See [`ParagraphBorderDashes`].
    pub(crate) paragraph_border_dashes: ParagraphBorderDashes,
    /// See [`ParagraphPartFrames`].
    pub(crate) paragraph_part_frames: ParagraphPartFrames,
    /// See [`AuthorColors`].
    pub(crate) author_colors: AuthorColors,
    /// See [`MoveMarks`].
    pub(crate) move_marks: MoveMarks,
    /// See [`MarkupPaper`].
    pub(crate) markup_paper: MarkupPaper,
    /// See [`FormatBalloons`].
    pub(crate) format_balloons: FormatBalloons,
    /// See [`BalloonShape`].
    pub(crate) balloon_shape: BalloonShape,
    /// See [`TextOutlineColor`].
    pub(crate) text_outline_color: TextOutlineColor,
    /// See [`FloatingBreakTop`].
    pub(crate) floating_break_top: FloatingBreakTop,
    /// See [`FitRoomPlace`].
    pub(crate) fit_room_place: FitRoomPlace,
    /// See [`CommentFill`].
    pub(crate) comment_fill: CommentFill,
    /// See [`CommentLabel`].
    pub(crate) comment_label: CommentLabel,
    /// See [`CommentBracket`].
    pub(crate) comment_bracket: CommentBracket,
    /// See [`HighlightColors`].
    pub(crate) highlight_colors: HighlightColors,
    /// See [`LineFitUnit`].
    pub(crate) line_fit_unit: LineFitUnit,
    /// See [`ArabicStretchNeutrals`].
    pub(crate) arabic_stretch_neutrals: ArabicStretchNeutrals,
}

/// The names of all quirks, as profiles name them. The list keeps no count of its own, so that
/// two changes that each add a quirk change no common line.
pub const NAMES: &[&str] = &[
    Markup::NAME,
    GridAdvances::NAME,
    PictureImage::NAME,
    SuperscriptRise::NAME,
    ScriptPlacement::NAME,
    ScriptSize::NAME,
    LineHeight::NAME,
    MultipleBaseline::NAME,
    SpaceBeforeAscent::NAME,
    DroppedSpaceBox::NAME,
    SingleBaseline::NAME,
    ExactBaseline::NAME,
    LowMultipleBaseline::NAME,
    ExactSpacedBottom::NAME,
    TableLines::NAME,
    CompoundTableLines::NAME,
    CenteredTableLines::NAME,
    CenteredTablePlace::NAME,
    CenteredTableLinesBefore15::NAME,
    TableEdgeHalves::NAME,
    CenteredTableTextBefore15::NAME,
    EdgeTableText::NAME,
    TurnedLineRoom::NAME,
    TurnedAcrossDots::NAME,
    TurnedPicture::NAME,
    BorderDashes::NAME,
    ThreeDBorders::NAME,
    LargeGapBorders::NAME,
    ArtPageBorders::NAME,
    WaveBorders::NAME,
    BoxSideReach::NAME,
    CellParagraphBorders::NAME,
    LeftBorderFill::NAME,
    PicturePageBorders::NAME,
    PageBorderLines::NAME,
    CellTextRoom::NAME,
    UnsetCellMargins::NAME,
    RowBelowHeaders::NAME,
    SplitPartBelowHeaders::NAME,
    RowLineRoom::NAME,
    MergedTopRoom::NAME,
    MergedCellFill::NAME,
    CellLineFills::NAME,
    CellShadingOverride::NAME,
    RowEndBorders::NAME,
    SplitMergeAlign::NAME,
    CarriedMergeMove::NAME,
    NestedRowMinimum::NAME,
    NestedPartFoot::NAME,
    NestedPartTop::NAME,
    FloatingTableBreaks::NAME,
    LaterPartWidows::NAME,
    SplitRowFills::NAME,
    CellPaintOrder::NAME,
    PagePartJunctions::NAME,
    CellBoxLines::NAME,
    SpacedOutlineOrder::NAME,
    SpacedBoxPieces::NAME,
    DepthShades::NAME,
    SpacedBoxSides::NAME,
    SpacedOutlinePieces::NAME,
    MergedCellLines::NAME,
    TableIndent::NAME,
    IndentLineRoom::NAME,
    PercentCellRounding::NAME,
    HalfLineText::NAME,
    RightToLeftEdge::NAME,
    HiddenLastMark::NAME,
    HiddenHeaderFooterEnd::NAME,
    ExactRowMargin::NAME,
    CellFrames::NAME,
    DisplayFractionRoom::NAME,
    InkRoomShift::NAME,
    ScriptMoveRest::NAME,
    GrownDelimiters::NAME,
    NaryGrowth::NAME,
    ScriptRoom::NAME,
    VmlObjectSize::NAME,
    GridSingleLine::NAME,
    GridMultipleLine::NAME,
    GridStepsTop::NAME,
    ObjectAscent::NAME,
    LoweredPictureAscent::NAME,
    UnderlinedObjectRoom::NAME,
    ObjectLineMultiple::NAME,
    HorizontalRuleRoom::NAME,
    RaisedRunSpacing::NAME,
    FaceRoomSpacing::NAME,
    MarkFace::NAME,
    BlockedLines::NAME,
    BandHeight::NAME,
    FloatingTableTop::NAME,
    FloatingTableLeft::NAME,
    FrameLeft::NAME,
    FrameLastBox::NAME,
    TextBoxLastBox::NAME,
    FrameTop::NAME,
    FrameLastLine::NAME,
    FrameTwips::NAME,
    HeaderTwips::NAME,
    BoxOutlineLeft::NAME,
    BoxTextTop::NAME,
    BoxLastLine::NAME,
    AreaShare::NAME,
    AlignedEffectTop::NAME,
    VmlAlignedBox::NAME,
    ShareSize::NAME,
    SmartArtLowSpacing::NAME,
    VmlBoxOutline::NAME,
    FrameFittedWidth::NAME,
    ListLabelDescent::NAME,
    LabelAloneRise::NAME,
    AlignmentWithNotes::NAME,
    InvisibleCharacters::NAME,
    TextBoxContent::NAME,
    TextBoxClip::NAME,
    TextBoxColumns::NAME,
    FromLine::NAME,
    CellClip::NAME,
    CellDrawingBounds::NAME,
    CellFillSides::NAME,
    CellFillRows::NAME,
    CellTopBand::NAME,
    SpacedCellText::NAME,
    SpacedColumns::NAME,
    SpacedTableBreaks::NAME,
    CharGridRightIndent::NAME,
    StyleRegionBorders::NAME,
    ContinuousSectionEnd::NAME,
    SectionEndFoot::NAME,
    PageBreakBeforeSpace::NAME,
    LeadingBreakSpace::NAME,
    ZeroFontSize::NAME,
    SavedDateWithoutPicture::NAME,
    SymbolText::NAME,
    MirroredBracketText::NAME,
    ShapedGlyphText::NAME,
    BodyFieldResults::NAME,
    TocLinkStyle::NAME,
    HeaderFieldResults::NAME,
    PropertyDateZone::NAME,
    SyntheticBoldWidth::NAME,
    WrittenWidths::NAME,
    HelveticaLine::NAME,
    OffPageObjects::NAME,
    PageWithoutSection::NAME,
    SmallPageSides::NAME,
    GlyphSegments::NAME,
    DeviceAdvance::NAME,
    ComputedFieldFormat::NAME,
    ComputedFieldDecorations::NAME,
    BuiltInList::NAME,
    GlyphEdgeCheck::NAME,
    SpacedLastGlyph::NAME,
    StretchedSpaceShare::NAME,
    NoBreakSpaceShare::NAME,
    FontSideChange::NAME,
    FormatCharacterObjects::NAME,
    EquationObjects::NAME,
    MathBarDots::NAME,
    EquationSpaceStarts::NAME,
    EquationRunSteps::NAME,
    DisplayStarts::NAME,
    EquationEndItalic::NAME,
    EquationTextStarts::NAME,
    RightToLeftObjectCount::NAME,
    HyperlinkObjects::NAME,
    FieldBuffer::NAME,
    CommentBuffer::NAME,
    BookmarkText::NAME,
    ZeroRevision::NAME,
    RemovedTextObjects::NAME,
    ControlObjects::NAME,
    InsertionRevision::NAME,
    NonBreakingHyphen::NAME,
    HintedFontSide::NAME,
    HintedSlot::NAME,
    ThemeEastAsian::NAME,
    WriterAdjustments::NAME,
    TemplateTheme::NAME,
    LinkedStyles::NAME,
    ParagraphStyleReference::NAME,
    RunStyleReference::NAME,
    InlineVmlSize::NAME,
    VmlPictureRoom::NAME,
    WmfForm::NAME,
    VmlPreviewRoom::NAME,
    VmlTextPath::NAME,
    StoryMarginArea::NAME,
    KernedDeviceWidths::NAME,
    LigatureSteps::NAME,
    KerningTableRead::NAME,
    LineStartHalves::NAME,
    FirstLineIndentHalves::NAME,
    ColumnWidths::NAME,
    RightToLeftSectionColumns::NAME,
    ColumnEdgeHalves::NAME,
    ColumnSeparator::NAME,
    HiddenMarkBorders::NAME,
    WrapEdgeDot::NAME,
    MixedRunNumbers::NAME,
    NoteMarkPlace::NAME,
    NoteStartSteps::NAME,
    TopHalves::NAME,
    ShiftDots::NAME,
    LineHeightUnit::NAME,
    TwipLengthUnit::NAME,
    GridPitchUnit::NAME,
    ExactBoxLength::NAME,
    ExactFifthHalves::NAME,
    FooterHalves::NAME,
    HeaderHalves::NAME,
    AlignedEnds::NAME,
    AlignedLineSegments::NAME,
    AlignedTabEnd::NAME,
    RightToLeftLineStart::NAME,
    RightToLeftLineEdge::NAME,
    RightToLeftJustifiedLine::NAME,
    RightToLeftSteps::NAME,
    RightToLeftPlacements::NAME,
    VerticalPlacements::NAME,
    RightToLeftCount::NAME,
    RightToLeftCenteredLine::NAME,
    RightToLeftEndSpace::NAME,
    RightToLeftTrailingSpaceEnd::NAME,
    RightToLeftEndSpaceObject::NAME,
    AlignedLineEdge::NAME,
    PageOffsetSizes::NAME,
    PageOffsetProduct::NAME,
    CharacterSpacingCount::NAME,
    RestartCount::NAME,
    EdgeShares::NAME,
    WriterSpacing::NAME,
    WrittenSpacing::NAME,
    ScaledGlyphs::NAME,
    EastAsianAutoSpace::NAME,
    NoneBorders::NAME,
    BorderWidthUnit::NAME,
    SectionEndBorders::NAME,
    MissingFontFallback::NAME,
    SuffixedFontNames::NAME,
    ChartPlotArea::NAME,
    InlineRoom::NAME,
    BorderSpace::NAME,
    BorderRoomBaseline::NAME,
    TopBorderPlace::NAME,
    BorderTextEdge::NAME,
    MultipleTopBorder::NAME,
    MultipleBottomBorder::NAME,
    BottomBorderSpaceAfter::NAME,
    BorderSides::NAME,
    BetweenBorders::NAME,
    BottomBorderParts::NAME,
    FillAtLines::NAME,
    SpaceAfterFill::NAME,
    CellSpaceAfter::NAME,
    AtLeastSpaceAfter::NAME,
    LowSpaceAfter::NAME,
    CenteredLine::NAME,
    CenteredMultiple::NAME,
    SoftBreakLine::NAME,
    OverfullLineSide::NAME,
    FixedAutoSpacing::NAME,
    CellEndListSpace::NAME,
    CheckBoxSide::NAME,
    RightToLeftCheckBoxPlace::NAME,
    ListLevelReading::NAME,
    RepeatedNoteId::NAME,
    SeparatorSpaceAfter::NAME,
    RestartSide::NAME,
    PolygonWrap::NAME,
    StepEnd::NAME,
    LineWrapBand::NAME,
    PolygonPlace::NAME,
    MarkShrinkBefore15::NAME,
    OwnSeparatorSpacing::NAME,
    WidowForecast::NAME,
    LastPageBalance::NAME,
    ColumnBalanceBefore15::NAME,
    ColumnTopSpace::NAME,
    DeletedTableTop::NAME,
    FootBorderRoom::NAME,
    LowMultipleFoot::NAME,
    PageBreakEnd::NAME,
    MovedBoxTop::NAME,
    LonePageBreakBorders::NAME,
    LeadingBreakBorders::NAME,
    BoxCorners::NAME,
    TableJoints::NAME,
    AdjacentTables::NAME,
    CellLineTies::NAME,
    EndnoteSeparatorKeep::NAME,
    ClosingDashStart::NAME,
    SmallGapBorders::NAME,
    ShadowedBorderSides::NAME,
    PageBorderShadows::NAME,
    PageBorderEdges::NAME,
    FourComponentInks::NAME,
    ComplexItalicFace::NAME,
    ChartAxisRoom::NAME,
    ChartDataLabels::NAME,
    ChartAutomaticTitle::NAME,
    ChartStyleLook::NAME,
    ChartTitleText::NAME,
    ChartTitlePlaceholder::NAME,
    ChartScatter::NAME,
    ChartHorizontalBars::NAME,
    ChartPies::NAME,
    ChartPies3D::NAME,
    ChartColumns3D::NAME,
    ShapeShadows::NAME,
    PatternFills::NAME,
    ChartShadows::NAME,
    TranslucentPaint::NAME,
    PictureShadows::NAME,
    PictureAspect::NAME,
    TextShadows::NAME,
    PictureTurns::NAME,
    InlinePictureClip::NAME,
    ChartAreaLine::NAME,
    InlineChartClip::NAME,
    ChartLineStrokes::NAME,
    ChartCompoundLines::NAME,
    ChartMarkerLooks::NAME,
    ChartDeletedAxis::NAME,
    ChartLowLabels::NAME,
    ChartAxisTitles::NAME,
    ChartBlankPoints::NAME,
    ChartStackedBars::NAME,
    ChartPieExplosion::NAME,
    ChartPointLabels::NAME,
    ChartLabelWrap::NAME,
    ChartLabelKeys::NAME,
    ChartMissingFlags::NAME,
    ChartViewAngles::NAME,
    ChartBarVaryColors::NAME,
    ChartDoughnuts::NAME,
    ChartComboCharts::NAME,
    ChartAxisCrossings::NAME,
    ChartLabelFormats::NAME,
    ChartAxisOrder::NAME,
    ChartSliceOutline::NAME,
    ChartDisplayUnits::NAME,
    ChartUnitLabel::NAME,
    ChartSmoothLines::NAME,
    ChartScatterLabels::NAME,
    ChartTitleBoxes::NAME,
    ChartTrendlines::NAME,
    ChartLineClip::NAME,
    AlignedTabOverrun::NAME,
    NoteReferenceBreak::NAME,
    NonBreakingHyphenSpaces::NAME,
    CellBreak::NAME,
    HeaderFooterBreak::NAME,
    InlineShapeBaseline::NAME,
    TallObjectBaseline::NAME,
    TallObjectAscent::NAME,
    CharsetClassFaces::NAME,
    LatinAlternate::NAME,
    MissingFontSets::NAME,
    ElementsInText::NAME,
    ParagraphsInText::NAME,
    StyleRefNoBreakSpace::NAME,
    StyleRefTrailingSpaces::NAME,
    LeftStopPastEnd::NAME,
    TabPastEndBefore15::NAME,
    AlignedTextPastEnd::NAME,
    LeaderSteps::NAME,
    LeaderEnds::NAME,
    LeadingPageBreak::NAME,
    FixedSpaceWidths::NAME,
    MissingWhiteSpaceGlyph::NAME,
    WordPerfectJustification::NAME,
    KashidaJustification::NAME,
    SeenKashidas::NAME,
    MissingComplexFont::NAME,
    MissingComplexOthers::NAME,
    SubstituteFaces::NAME,
    AutomaticHyphenation::NAME,
    ScaledSteps::NAME,
    UnderlineForms::NAME,
    DistributedGaps::NAME,
    EmphasisMarks::NAME,
    PictureLinePlace::NAME,
    MetafileTopAscent::NAME,
    EmfFrameSpan::NAME,
    EastAsianUnderline::NAME,
    NumberForms::NAME,
    PageBorderCorners::NAME,
    PageBorderGaps::NAME,
    PageBorderDashes::NAME,
    ParagraphBorderDashes::NAME,
    ParagraphPartFrames::NAME,
    AuthorColors::NAME,
    MoveMarks::NAME,
    MarkupPaper::NAME,
    FormatBalloons::NAME,
    BalloonShape::NAME,
    TextOutlineColor::NAME,
    FloatingBreakTop::NAME,
    FitRoomPlace::NAME,
    CommentFill::NAME,
    CommentLabel::NAME,
    CommentBracket::NAME,
    HighlightColors::NAME,
    LineFitUnit::NAME,
    ArabicStretchNeutrals::NAME,
];

/// A quirk that a profile does not name, or names with a variant that the registry lacks. It
/// is not public, so that only quirks are public enums here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuirkError {
    /// The profile names no variant of the quirk.
    Missing(&'static str),
    /// The profile names a variant that the quirk does not have.
    Variant(&'static str),
}

impl fmt::Display for QuirkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(quirk) => write!(f, "a profile names no variant of the quirk {quirk}"),
            Self::Variant(quirk) => {
                write!(f, "a profile names a variant that the quirk {quirk} lacks")
            }
        }
    }
}

impl std::error::Error for QuirkError {}

/// The variant of the quirk `Q` that `variant` gives by the quirk's name.
fn one<'a, Q: Quirk>(variant: &dyn Fn(&'static str) -> Option<&'a str>) -> Result<Q, QuirkError> {
    let name = variant(Q::NAME).ok_or(QuirkError::Missing(Q::NAME))?;
    Q::named(name).ok_or(QuirkError::Variant(Q::NAME))
}

impl Quirks {
    /// The quirks whose variants `variant` gives by quirk name.
    ///
    /// # Errors
    ///
    /// Returns an error when a quirk has no variant, or one that the registry lacks.
    #[expect(
        clippy::too_many_lines,
        reason = "one line for each quirk of the registry, which reads its variant by name"
    )]
    pub(crate) fn read<'a>(
        variant: &dyn Fn(&'static str) -> Option<&'a str>,
    ) -> Result<Self, QuirkError> {
        Ok(Self {
            markup: one(variant)?,
            grid_advances: one(variant)?,
            picture_image: one(variant)?,
            superscript_rise: one(variant)?,
            script_placement: one(variant)?,
            script_size: one(variant)?,
            line_height: one(variant)?,
            multiple_baseline: one(variant)?,
            space_before_ascent: one(variant)?,
            dropped_space_box: one(variant)?,
            single_baseline: one(variant)?,
            exact_baseline: one(variant)?,
            low_multiple_baseline: one(variant)?,
            exact_spaced_bottom: one(variant)?,
            table_lines: one(variant)?,
            compound_table_lines: one(variant)?,
            centered_table_lines: one(variant)?,
            centered_table_place: one(variant)?,
            centered_table_lines_before_15: one(variant)?,
            table_edge_halves: one(variant)?,
            centered_table_text_before_15: one(variant)?,
            edge_table_text: one(variant)?,
            turned_line_room: one(variant)?,
            turned_across_dots: one(variant)?,
            turned_picture: one(variant)?,
            border_dashes: one(variant)?,
            three_d_borders: one(variant)?,
            large_gap_borders: one(variant)?,
            art_page_borders: one(variant)?,
            wave_borders: one(variant)?,
            box_side_reach: one(variant)?,
            cell_paragraph_borders: one(variant)?,
            left_border_fill: one(variant)?,
            picture_page_borders: one(variant)?,
            page_border_lines: one(variant)?,
            cell_text_room: one(variant)?,
            unset_cell_margins: one(variant)?,
            row_below_headers: one(variant)?,
            split_part_below_headers: one(variant)?,
            row_line_room: one(variant)?,
            merged_top_room: one(variant)?,
            merged_cell_fill: one(variant)?,
            cell_line_fills: one(variant)?,
            cell_shading_override: one(variant)?,
            row_end_borders: one(variant)?,
            split_merge_align: one(variant)?,
            carried_merge_move: one(variant)?,
            nested_row_minimum: one(variant)?,
            nested_part_foot: one(variant)?,
            nested_part_top: one(variant)?,
            floating_table_breaks: one(variant)?,
            later_part_widows: one(variant)?,
            split_row_fills: one(variant)?,
            cell_paint_order: one(variant)?,
            page_part_junctions: one(variant)?,
            cell_box_lines: one(variant)?,
            spaced_outline_order: one(variant)?,
            spaced_box_pieces: one(variant)?,
            depth_shades: one(variant)?,
            spaced_box_sides: one(variant)?,
            spaced_outline_pieces: one(variant)?,
            merged_cell_lines: one(variant)?,
            table_indent: one(variant)?,
            indent_line_room: one(variant)?,
            percent_cell_rounding: one(variant)?,
            half_line_text: one(variant)?,
            right_to_left_edge: one(variant)?,
            hidden_last_mark: one(variant)?,
            hidden_header_footer_end: one(variant)?,
            exact_row_margin: one(variant)?,
            cell_frames: one(variant)?,
            display_fraction_room: one(variant)?,
            ink_room_shift: one(variant)?,
            script_move_rest: one(variant)?,
            grown_delimiters: one(variant)?,
            nary_growth: one(variant)?,
            script_room: one(variant)?,
            vml_object_size: one(variant)?,
            grid_single_line: one(variant)?,
            grid_multiple_line: one(variant)?,
            grid_steps_top: one(variant)?,
            object_ascent: one(variant)?,
            lowered_picture_ascent: one(variant)?,
            underlined_object_room: one(variant)?,
            object_line_multiple: one(variant)?,
            horizontal_rule_room: one(variant)?,
            raised_run_spacing: one(variant)?,
            face_room_spacing: one(variant)?,
            mark_face: one(variant)?,
            blocked_lines: one(variant)?,
            band_height: one(variant)?,
            floating_table_top: one(variant)?,
            floating_table_left: one(variant)?,
            frame_left: one(variant)?,
            frame_last_box: one(variant)?,
            text_box_last_box: one(variant)?,
            frame_top: one(variant)?,
            frame_last_line: one(variant)?,
            frame_twips: one(variant)?,
            header_twips_rest: one(variant)?,
            box_outline_left: one(variant)?,
            box_text_top: one(variant)?,
            box_last_line: one(variant)?,
            area_share: one(variant)?,
            aligned_effect_top: one(variant)?,
            vml_aligned_box: one(variant)?,
            share_size: one(variant)?,
            smartart_low_spacing: one(variant)?,
            vml_box_outline: one(variant)?,
            frame_fitted_width: one(variant)?,
            list_label_descent: one(variant)?,
            label_alone_rise: one(variant)?,
            alignment_with_notes: one(variant)?,
            invisible_characters: one(variant)?,
            text_box_content: one(variant)?,
            text_box_clip: one(variant)?,
            text_box_columns: one(variant)?,
            from_line: one(variant)?,
            cell_clip: one(variant)?,
            cell_drawing_bounds: one(variant)?,
            cell_fill_sides: one(variant)?,
            cell_fill_rows: one(variant)?,
            cell_top_band: one(variant)?,
            spaced_cell_text: one(variant)?,
            spaced_columns: one(variant)?,
            spaced_table_breaks: one(variant)?,
            char_grid_right_indent: one(variant)?,
            style_region_borders: one(variant)?,
            continuous_section_end: one(variant)?,
            section_end_foot: one(variant)?,
            page_break_before_space: one(variant)?,
            leading_break_space: one(variant)?,
            zero_font_size: one(variant)?,
            saved_date_without_picture: one(variant)?,
            symbol_text: one(variant)?,
            mirrored_bracket_text: one(variant)?,
            shaped_glyph_text: one(variant)?,
            body_field_results: one(variant)?,
            toc_link_style: one(variant)?,
            header_field_results: one(variant)?,
            property_date_zone: one(variant)?,
            synthetic_bold_width: one(variant)?,
            written_widths: one(variant)?,
            helvetica_line: one(variant)?,
            off_page_objects: one(variant)?,
            page_without_section: one(variant)?,
            small_page_sides: one(variant)?,
            glyph_segments: one(variant)?,
            device_advance: one(variant)?,
            computed_field_format: one(variant)?,
            computed_field_decorations: one(variant)?,
            built_in_list: one(variant)?,
            glyph_edge_check: one(variant)?,
            spaced_last_glyph: one(variant)?,
            stretched_space_share: one(variant)?,
            no_break_space_share: one(variant)?,
            font_side_change: one(variant)?,
            format_character_objects: one(variant)?,
            equation_objects: one(variant)?,
            math_bar_dots: one(variant)?,
            equation_space_starts: one(variant)?,
            equation_run_steps: one(variant)?,
            display_starts: one(variant)?,
            equation_end_italic: one(variant)?,
            equation_text_starts: one(variant)?,
            right_to_left_object_count: one(variant)?,
            hyperlink_objects: one(variant)?,
            field_buffer: one(variant)?,
            comment_buffer: one(variant)?,
            bookmark_text: one(variant)?,
            zero_revision: one(variant)?,
            removed_text_objects: one(variant)?,
            control_objects: one(variant)?,
            insertion_revision: one(variant)?,
            non_breaking_hyphen: one(variant)?,
            hinted_font_side: one(variant)?,
            hinted_slot: one(variant)?,
            theme_east_asian: one(variant)?,
            writer_adjustments: one(variant)?,
            template_theme: one(variant)?,
            linked_styles: one(variant)?,
            paragraph_style_reference: one(variant)?,
            run_style_reference: one(variant)?,
            inline_vml_size: one(variant)?,
            vml_picture_room: one(variant)?,
            wmf_form: one(variant)?,
            vml_preview_room: one(variant)?,
            vml_text_path: one(variant)?,
            story_margin_area: one(variant)?,
            kerned_device_widths: one(variant)?,
            ligature_steps: one(variant)?,
            kerning_table_read: one(variant)?,
            line_start_halves: one(variant)?,
            first_line_indent_halves: one(variant)?,
            column_widths: one(variant)?,
            right_to_left_section_columns: one(variant)?,
            column_edge_halves: one(variant)?,
            column_separator: one(variant)?,
            hidden_mark_borders: one(variant)?,
            wrap_edge_dot: one(variant)?,
            mixed_run_numbers: one(variant)?,
            note_mark_place: one(variant)?,
            note_start_steps: one(variant)?,
            top_halves: one(variant)?,
            shift_dots: one(variant)?,
            line_height_unit: one(variant)?,
            twip_length_unit: one(variant)?,
            grid_pitch_unit: one(variant)?,
            exact_box_length: one(variant)?,
            exact_fifth_halves: one(variant)?,
            footer_halves: one(variant)?,
            header_halves: one(variant)?,
            aligned_ends: one(variant)?,
            aligned_line_segments: one(variant)?,
            aligned_tab_end: one(variant)?,
            right_to_left_line_start: one(variant)?,
            right_to_left_line_edge: one(variant)?,
            right_to_left_justified_line: one(variant)?,
            right_to_left_steps: one(variant)?,
            right_to_left_placements: one(variant)?,
            vertical_placements: one(variant)?,
            right_to_left_count: one(variant)?,
            right_to_left_centered_line: one(variant)?,
            right_to_left_end_space: one(variant)?,
            right_to_left_trailing_space_end: one(variant)?,
            right_to_left_end_space_object: one(variant)?,
            aligned_line_edge: one(variant)?,
            page_offset_sizes: one(variant)?,
            page_offset_product: one(variant)?,
            character_spacing_count: one(variant)?,
            restart_count: one(variant)?,
            edge_shares: one(variant)?,
            writer_spacing: one(variant)?,
            written_spacing: one(variant)?,
            scaled_glyphs: one(variant)?,
            east_asian_auto_space: one(variant)?,
            none_borders: one(variant)?,
            border_width_unit: one(variant)?,
            section_end_borders: one(variant)?,
            missing_font_fallback: one(variant)?,
            suffixed_font_names: one(variant)?,
            chart_plot_area: one(variant)?,
            inline_room: one(variant)?,
            border_space: one(variant)?,
            border_room_baseline: one(variant)?,
            top_border_place: one(variant)?,
            border_text_edge: one(variant)?,
            multiple_top_border: one(variant)?,
            multiple_bottom_border: one(variant)?,
            bottom_border_space_after: one(variant)?,
            border_sides: one(variant)?,
            between_borders: one(variant)?,
            bottom_border_parts: one(variant)?,
            fill_at_lines: one(variant)?,
            space_after_fill: one(variant)?,
            cell_space_after: one(variant)?,
            at_least_space_after: one(variant)?,
            low_space_after: one(variant)?,
            centered_line: one(variant)?,
            centered_multiple: one(variant)?,
            soft_break_line: one(variant)?,
            overfull_line_side: one(variant)?,
            fixed_auto_spacing: one(variant)?,
            cell_end_list_space: one(variant)?,
            check_box_side: one(variant)?,
            right_to_left_check_box_place: one(variant)?,
            list_level_reading: one(variant)?,
            repeated_note_id: one(variant)?,
            separator_space_after: one(variant)?,
            restart_side: one(variant)?,
            polygon_wrap: one(variant)?,
            step_end: one(variant)?,
            line_wrap_band: one(variant)?,
            polygon_place: one(variant)?,
            mark_shrink_before_15: one(variant)?,
            own_separator_spacing: one(variant)?,
            widow_forecast: one(variant)?,
            last_page_balance: one(variant)?,
            column_balance_before_15: one(variant)?,
            column_top_space: one(variant)?,
            deleted_table_top: one(variant)?,
            foot_border_room: one(variant)?,
            low_multiple_foot: one(variant)?,
            page_break_end: one(variant)?,
            moved_box_top: one(variant)?,
            lone_page_break_borders: one(variant)?,
            leading_break_borders: one(variant)?,
            box_corners: one(variant)?,
            table_joints: one(variant)?,
            adjacent_tables: one(variant)?,
            cell_line_ties: one(variant)?,
            endnote_separator_keep: one(variant)?,
            closing_dash_start: one(variant)?,
            small_gap_borders: one(variant)?,
            shadowed_border_sides: one(variant)?,
            page_border_shadows: one(variant)?,
            page_border_edges: one(variant)?,
            four_component_inks: one(variant)?,
            complex_italic_face: one(variant)?,
            chart_axis_room: one(variant)?,
            chart_data_labels: one(variant)?,
            chart_automatic_title: one(variant)?,
            chart_style_look: one(variant)?,
            chart_title_text: one(variant)?,
            chart_title_placeholder: one(variant)?,
            chart_scatter: one(variant)?,
            chart_horizontal_bars: one(variant)?,
            chart_pies: one(variant)?,
            chart_pies_3d: one(variant)?,
            chart_columns_3d: one(variant)?,
            shape_shadows: one(variant)?,
            pattern_fills: one(variant)?,
            chart_shadows: one(variant)?,
            translucent_paint: one(variant)?,
            picture_shadows: one(variant)?,
            picture_aspect: one(variant)?,
            text_shadows: one(variant)?,
            picture_turns: one(variant)?,
            inline_picture_clip: one(variant)?,
            chart_area_line: one(variant)?,
            inline_chart_clip: one(variant)?,
            chart_line_strokes: one(variant)?,
            chart_compound_lines: one(variant)?,
            chart_marker_looks: one(variant)?,
            chart_deleted_axis: one(variant)?,
            chart_low_labels: one(variant)?,
            chart_axis_titles: one(variant)?,
            chart_blank_points: one(variant)?,
            chart_stacked_bars: one(variant)?,
            chart_pie_explosion: one(variant)?,
            chart_point_labels: one(variant)?,
            chart_label_wrap: one(variant)?,
            chart_label_keys: one(variant)?,
            chart_missing_flags: one(variant)?,
            chart_view_angles: one(variant)?,
            chart_bar_vary_colors: one(variant)?,
            chart_doughnuts: one(variant)?,
            chart_combo_charts: one(variant)?,
            chart_axis_crossings: one(variant)?,
            chart_label_formats: one(variant)?,
            chart_axis_order: one(variant)?,
            chart_slice_outline: one(variant)?,
            chart_display_units: one(variant)?,
            chart_unit_label: one(variant)?,
            chart_smooth_lines: one(variant)?,
            chart_scatter_labels: one(variant)?,
            chart_title_boxes: one(variant)?,
            chart_trendlines: one(variant)?,
            chart_line_clip: one(variant)?,
            aligned_tab_overrun: one(variant)?,
            note_reference_break: one(variant)?,
            non_breaking_hyphen_spaces: one(variant)?,
            cell_break: one(variant)?,
            header_footer_break: one(variant)?,
            inline_shape_baseline: one(variant)?,
            tall_object_baseline: one(variant)?,
            tall_object_ascent: one(variant)?,
            charset_class_faces: one(variant)?,
            latin_alternate: one(variant)?,
            missing_font_sets: one(variant)?,
            elements_in_text: one(variant)?,
            paragraphs_in_text: one(variant)?,
            style_ref_no_break_space: one(variant)?,
            style_ref_trailing_spaces: one(variant)?,
            left_stop_past_end: one(variant)?,
            tab_past_end_before_15: one(variant)?,
            aligned_text_past_end: one(variant)?,
            leader_steps: one(variant)?,
            leader_ends: one(variant)?,
            leading_page_break: one(variant)?,
            fixed_space_widths: one(variant)?,
            missing_white_space_glyph: one(variant)?,
            word_perfect_justification: one(variant)?,
            kashida_justification: one(variant)?,
            seen_kashidas: one(variant)?,
            missing_complex_font: one(variant)?,
            missing_complex_others: one(variant)?,
            substitute_faces: one(variant)?,
            automatic_hyphenation: one(variant)?,
            scaled_steps: one(variant)?,
            underline_forms: one(variant)?,
            distributed_gaps: one(variant)?,
            emphasis_marks: one(variant)?,
            picture_line_place: one(variant)?,
            metafile_top_ascent: one(variant)?,
            emf_frame_span: one(variant)?,
            east_asian_underline: one(variant)?,
            number_forms: one(variant)?,
            page_border_corners: one(variant)?,
            page_border_gaps: one(variant)?,
            page_border_dashes: one(variant)?,
            paragraph_border_dashes: one(variant)?,
            paragraph_part_frames: one(variant)?,
            author_colors: one(variant)?,
            move_marks: one(variant)?,
            markup_paper: one(variant)?,
            format_balloons: one(variant)?,
            balloon_shape: one(variant)?,
            text_outline_color: one(variant)?,
            floating_break_top: one(variant)?,
            fit_room_place: one(variant)?,
            comment_fill: one(variant)?,
            comment_label: one(variant)?,
            comment_bracket: one(variant)?,
            highlight_colors: one(variant)?,
            line_fit_unit: one(variant)?,
            arabic_stretch_neutrals: one(variant)?,
        })
    }
}

impl Quirks {
    /// The variant of each quirk, by its names in a profile, in the order of the registry.
    #[cfg(any(test, feature = "development"))]
    #[expect(
        clippy::too_many_lines,
        reason = "one line for each quirk of the registry, which names its variant"
    )]
    pub(crate) fn variants(&self) -> [Chosen; NAMES.len()] {
        [
            chosen(self.markup),
            chosen(self.grid_advances),
            chosen(self.picture_image),
            chosen(self.superscript_rise),
            chosen(self.script_placement),
            chosen(self.script_size),
            chosen(self.line_height),
            chosen(self.multiple_baseline),
            chosen(self.space_before_ascent),
            chosen(self.dropped_space_box),
            chosen(self.single_baseline),
            chosen(self.exact_baseline),
            chosen(self.low_multiple_baseline),
            chosen(self.exact_spaced_bottom),
            chosen(self.table_lines),
            chosen(self.compound_table_lines),
            chosen(self.centered_table_lines),
            chosen(self.centered_table_place),
            chosen(self.centered_table_lines_before_15),
            chosen(self.table_edge_halves),
            chosen(self.centered_table_text_before_15),
            chosen(self.edge_table_text),
            chosen(self.turned_line_room),
            chosen(self.turned_across_dots),
            chosen(self.turned_picture),
            chosen(self.border_dashes),
            chosen(self.three_d_borders),
            chosen(self.large_gap_borders),
            chosen(self.art_page_borders),
            chosen(self.wave_borders),
            chosen(self.box_side_reach),
            chosen(self.cell_paragraph_borders),
            chosen(self.left_border_fill),
            chosen(self.picture_page_borders),
            chosen(self.page_border_lines),
            chosen(self.cell_text_room),
            chosen(self.unset_cell_margins),
            chosen(self.row_below_headers),
            chosen(self.split_part_below_headers),
            chosen(self.row_line_room),
            chosen(self.merged_top_room),
            chosen(self.merged_cell_fill),
            chosen(self.cell_line_fills),
            chosen(self.cell_shading_override),
            chosen(self.row_end_borders),
            chosen(self.split_merge_align),
            chosen(self.carried_merge_move),
            chosen(self.nested_row_minimum),
            chosen(self.nested_part_foot),
            chosen(self.nested_part_top),
            chosen(self.floating_table_breaks),
            chosen(self.later_part_widows),
            chosen(self.split_row_fills),
            chosen(self.cell_paint_order),
            chosen(self.page_part_junctions),
            chosen(self.cell_box_lines),
            chosen(self.spaced_outline_order),
            chosen(self.spaced_box_pieces),
            chosen(self.depth_shades),
            chosen(self.spaced_box_sides),
            chosen(self.spaced_outline_pieces),
            chosen(self.merged_cell_lines),
            chosen(self.table_indent),
            chosen(self.indent_line_room),
            chosen(self.percent_cell_rounding),
            chosen(self.half_line_text),
            chosen(self.right_to_left_edge),
            chosen(self.hidden_last_mark),
            chosen(self.hidden_header_footer_end),
            chosen(self.exact_row_margin),
            chosen(self.cell_frames),
            chosen(self.display_fraction_room),
            chosen(self.ink_room_shift),
            chosen(self.script_move_rest),
            chosen(self.grown_delimiters),
            chosen(self.nary_growth),
            chosen(self.script_room),
            chosen(self.vml_object_size),
            chosen(self.grid_single_line),
            chosen(self.grid_multiple_line),
            chosen(self.grid_steps_top),
            chosen(self.object_ascent),
            chosen(self.lowered_picture_ascent),
            chosen(self.underlined_object_room),
            chosen(self.object_line_multiple),
            chosen(self.horizontal_rule_room),
            chosen(self.raised_run_spacing),
            chosen(self.face_room_spacing),
            chosen(self.mark_face),
            chosen(self.blocked_lines),
            chosen(self.band_height),
            chosen(self.floating_table_top),
            chosen(self.floating_table_left),
            chosen(self.frame_left),
            chosen(self.frame_last_box),
            chosen(self.text_box_last_box),
            chosen(self.frame_top),
            chosen(self.frame_last_line),
            chosen(self.frame_twips),
            chosen(self.header_twips_rest),
            chosen(self.box_outline_left),
            chosen(self.box_text_top),
            chosen(self.box_last_line),
            chosen(self.area_share),
            chosen(self.aligned_effect_top),
            chosen(self.vml_aligned_box),
            chosen(self.share_size),
            chosen(self.smartart_low_spacing),
            chosen(self.vml_box_outline),
            chosen(self.frame_fitted_width),
            chosen(self.list_label_descent),
            chosen(self.label_alone_rise),
            chosen(self.alignment_with_notes),
            chosen(self.invisible_characters),
            chosen(self.text_box_content),
            chosen(self.text_box_clip),
            chosen(self.text_box_columns),
            chosen(self.from_line),
            chosen(self.cell_clip),
            chosen(self.cell_drawing_bounds),
            chosen(self.cell_fill_sides),
            chosen(self.cell_fill_rows),
            chosen(self.cell_top_band),
            chosen(self.spaced_cell_text),
            chosen(self.spaced_columns),
            chosen(self.spaced_table_breaks),
            chosen(self.char_grid_right_indent),
            chosen(self.style_region_borders),
            chosen(self.continuous_section_end),
            chosen(self.section_end_foot),
            chosen(self.page_break_before_space),
            chosen(self.leading_break_space),
            chosen(self.zero_font_size),
            chosen(self.saved_date_without_picture),
            chosen(self.symbol_text),
            chosen(self.mirrored_bracket_text),
            chosen(self.shaped_glyph_text),
            chosen(self.body_field_results),
            chosen(self.toc_link_style),
            chosen(self.header_field_results),
            chosen(self.property_date_zone),
            chosen(self.synthetic_bold_width),
            chosen(self.written_widths),
            chosen(self.helvetica_line),
            chosen(self.off_page_objects),
            chosen(self.page_without_section),
            chosen(self.small_page_sides),
            chosen(self.glyph_segments),
            chosen(self.device_advance),
            chosen(self.computed_field_format),
            chosen(self.computed_field_decorations),
            chosen(self.built_in_list),
            chosen(self.glyph_edge_check),
            chosen(self.spaced_last_glyph),
            chosen(self.stretched_space_share),
            chosen(self.no_break_space_share),
            chosen(self.font_side_change),
            chosen(self.format_character_objects),
            chosen(self.equation_objects),
            chosen(self.math_bar_dots),
            chosen(self.equation_space_starts),
            chosen(self.equation_run_steps),
            chosen(self.display_starts),
            chosen(self.equation_end_italic),
            chosen(self.equation_text_starts),
            chosen(self.right_to_left_object_count),
            chosen(self.hyperlink_objects),
            chosen(self.field_buffer),
            chosen(self.comment_buffer),
            chosen(self.bookmark_text),
            chosen(self.zero_revision),
            chosen(self.removed_text_objects),
            chosen(self.control_objects),
            chosen(self.insertion_revision),
            chosen(self.non_breaking_hyphen),
            chosen(self.hinted_font_side),
            chosen(self.hinted_slot),
            chosen(self.theme_east_asian),
            chosen(self.writer_adjustments),
            chosen(self.template_theme),
            chosen(self.linked_styles),
            chosen(self.paragraph_style_reference),
            chosen(self.run_style_reference),
            chosen(self.inline_vml_size),
            chosen(self.vml_picture_room),
            chosen(self.wmf_form),
            chosen(self.vml_preview_room),
            chosen(self.vml_text_path),
            chosen(self.story_margin_area),
            chosen(self.kerned_device_widths),
            chosen(self.ligature_steps),
            chosen(self.kerning_table_read),
            chosen(self.line_start_halves),
            chosen(self.first_line_indent_halves),
            chosen(self.column_widths),
            chosen(self.right_to_left_section_columns),
            chosen(self.column_edge_halves),
            chosen(self.column_separator),
            chosen(self.hidden_mark_borders),
            chosen(self.wrap_edge_dot),
            chosen(self.mixed_run_numbers),
            chosen(self.note_mark_place),
            chosen(self.note_start_steps),
            chosen(self.top_halves),
            chosen(self.shift_dots),
            chosen(self.line_height_unit),
            chosen(self.twip_length_unit),
            chosen(self.grid_pitch_unit),
            chosen(self.exact_box_length),
            chosen(self.exact_fifth_halves),
            chosen(self.footer_halves),
            chosen(self.header_halves),
            chosen(self.aligned_ends),
            chosen(self.aligned_line_segments),
            chosen(self.aligned_tab_end),
            chosen(self.right_to_left_line_start),
            chosen(self.right_to_left_line_edge),
            chosen(self.right_to_left_justified_line),
            chosen(self.right_to_left_steps),
            chosen(self.right_to_left_placements),
            chosen(self.vertical_placements),
            chosen(self.right_to_left_count),
            chosen(self.right_to_left_centered_line),
            chosen(self.right_to_left_end_space),
            chosen(self.right_to_left_trailing_space_end),
            chosen(self.right_to_left_end_space_object),
            chosen(self.aligned_line_edge),
            chosen(self.page_offset_sizes),
            chosen(self.page_offset_product),
            chosen(self.character_spacing_count),
            chosen(self.restart_count),
            chosen(self.edge_shares),
            chosen(self.writer_spacing),
            chosen(self.written_spacing),
            chosen(self.scaled_glyphs),
            chosen(self.east_asian_auto_space),
            chosen(self.none_borders),
            chosen(self.border_width_unit),
            chosen(self.section_end_borders),
            chosen(self.missing_font_fallback),
            chosen(self.suffixed_font_names),
            chosen(self.chart_plot_area),
            chosen(self.inline_room),
            chosen(self.border_space),
            chosen(self.border_room_baseline),
            chosen(self.top_border_place),
            chosen(self.border_text_edge),
            chosen(self.multiple_top_border),
            chosen(self.multiple_bottom_border),
            chosen(self.bottom_border_space_after),
            chosen(self.border_sides),
            chosen(self.between_borders),
            chosen(self.bottom_border_parts),
            chosen(self.fill_at_lines),
            chosen(self.space_after_fill),
            chosen(self.cell_space_after),
            chosen(self.at_least_space_after),
            chosen(self.low_space_after),
            chosen(self.centered_line),
            chosen(self.centered_multiple),
            chosen(self.soft_break_line),
            chosen(self.overfull_line_side),
            chosen(self.fixed_auto_spacing),
            chosen(self.cell_end_list_space),
            chosen(self.check_box_side),
            chosen(self.right_to_left_check_box_place),
            chosen(self.list_level_reading),
            chosen(self.repeated_note_id),
            chosen(self.separator_space_after),
            chosen(self.restart_side),
            chosen(self.polygon_wrap),
            chosen(self.step_end),
            chosen(self.line_wrap_band),
            chosen(self.polygon_place),
            chosen(self.mark_shrink_before_15),
            chosen(self.own_separator_spacing),
            chosen(self.widow_forecast),
            chosen(self.last_page_balance),
            chosen(self.column_balance_before_15),
            chosen(self.column_top_space),
            chosen(self.deleted_table_top),
            chosen(self.foot_border_room),
            chosen(self.low_multiple_foot),
            chosen(self.page_break_end),
            chosen(self.moved_box_top),
            chosen(self.lone_page_break_borders),
            chosen(self.leading_break_borders),
            chosen(self.box_corners),
            chosen(self.table_joints),
            chosen(self.adjacent_tables),
            chosen(self.cell_line_ties),
            chosen(self.endnote_separator_keep),
            chosen(self.closing_dash_start),
            chosen(self.small_gap_borders),
            chosen(self.shadowed_border_sides),
            chosen(self.page_border_shadows),
            chosen(self.page_border_edges),
            chosen(self.four_component_inks),
            chosen(self.complex_italic_face),
            chosen(self.chart_axis_room),
            chosen(self.chart_data_labels),
            chosen(self.chart_automatic_title),
            chosen(self.chart_style_look),
            chosen(self.chart_title_text),
            chosen(self.chart_title_placeholder),
            chosen(self.chart_scatter),
            chosen(self.chart_horizontal_bars),
            chosen(self.chart_pies),
            chosen(self.chart_pies_3d),
            chosen(self.chart_columns_3d),
            chosen(self.shape_shadows),
            chosen(self.pattern_fills),
            chosen(self.chart_shadows),
            chosen(self.translucent_paint),
            chosen(self.picture_shadows),
            chosen(self.picture_aspect),
            chosen(self.text_shadows),
            chosen(self.picture_turns),
            chosen(self.inline_picture_clip),
            chosen(self.chart_area_line),
            chosen(self.inline_chart_clip),
            chosen(self.chart_line_strokes),
            chosen(self.chart_compound_lines),
            chosen(self.chart_marker_looks),
            chosen(self.chart_deleted_axis),
            chosen(self.chart_low_labels),
            chosen(self.chart_axis_titles),
            chosen(self.chart_blank_points),
            chosen(self.chart_stacked_bars),
            chosen(self.chart_pie_explosion),
            chosen(self.chart_point_labels),
            chosen(self.chart_label_wrap),
            chosen(self.chart_label_keys),
            chosen(self.chart_missing_flags),
            chosen(self.chart_view_angles),
            chosen(self.chart_bar_vary_colors),
            chosen(self.chart_doughnuts),
            chosen(self.chart_combo_charts),
            chosen(self.chart_axis_crossings),
            chosen(self.chart_label_formats),
            chosen(self.chart_axis_order),
            chosen(self.chart_slice_outline),
            chosen(self.chart_display_units),
            chosen(self.chart_unit_label),
            chosen(self.chart_smooth_lines),
            chosen(self.chart_scatter_labels),
            chosen(self.chart_title_boxes),
            chosen(self.chart_trendlines),
            chosen(self.chart_line_clip),
            chosen(self.aligned_tab_overrun),
            chosen(self.note_reference_break),
            chosen(self.non_breaking_hyphen_spaces),
            chosen(self.cell_break),
            chosen(self.header_footer_break),
            chosen(self.inline_shape_baseline),
            chosen(self.tall_object_baseline),
            chosen(self.tall_object_ascent),
            chosen(self.charset_class_faces),
            chosen(self.latin_alternate),
            chosen(self.missing_font_sets),
            chosen(self.elements_in_text),
            chosen(self.paragraphs_in_text),
            chosen(self.style_ref_no_break_space),
            chosen(self.style_ref_trailing_spaces),
            chosen(self.left_stop_past_end),
            chosen(self.tab_past_end_before_15),
            chosen(self.aligned_text_past_end),
            chosen(self.leader_steps),
            chosen(self.leader_ends),
            chosen(self.leading_page_break),
            chosen(self.fixed_space_widths),
            chosen(self.missing_white_space_glyph),
            chosen(self.word_perfect_justification),
            chosen(self.kashida_justification),
            chosen(self.seen_kashidas),
            chosen(self.missing_complex_font),
            chosen(self.missing_complex_others),
            chosen(self.substitute_faces),
            chosen(self.automatic_hyphenation),
            chosen(self.scaled_steps),
            chosen(self.underline_forms),
            chosen(self.distributed_gaps),
            chosen(self.emphasis_marks),
            chosen(self.picture_line_place),
            chosen(self.metafile_top_ascent),
            chosen(self.emf_frame_span),
            chosen(self.east_asian_underline),
            chosen(self.number_forms),
            chosen(self.page_border_corners),
            chosen(self.page_border_gaps),
            chosen(self.page_border_dashes),
            chosen(self.paragraph_border_dashes),
            chosen(self.paragraph_part_frames),
            chosen(self.author_colors),
            chosen(self.move_marks),
            chosen(self.markup_paper),
            chosen(self.format_balloons),
            chosen(self.balloon_shape),
            chosen(self.text_outline_color),
            chosen(self.floating_break_top),
            chosen(self.fit_room_place),
            chosen(self.comment_fill),
            chosen(self.comment_label),
            chosen(self.comment_bracket),
            chosen(self.highlight_colors),
            chosen(self.line_fit_unit),
            chosen(self.arabic_stretch_neutrals),
        ]
    }
}

/// The variant that a profile takes of one quirk, by the names in a profile.
#[cfg(any(test, feature = "development"))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Chosen {
    /// The quirk's name.
    pub(crate) quirk: &'static str,
    /// The name of the variant taken.
    pub(crate) variant: &'static str,
    /// Whether a name is one of the quirk's variants.
    names: fn(&str) -> bool,
}

#[cfg(any(test, feature = "development"))]
impl Chosen {
    /// Whether the quirk has a variant of the name `name`.
    pub(crate) fn has(&self, name: &str) -> bool {
        (self.names)(name)
    }
}

/// The quirk and its variant `variant` by their names in a profile.
#[cfg(any(test, feature = "development"))]
fn chosen<Q: Quirk + PartialEq>(variant: Q) -> Chosen {
    Chosen {
        quirk: Q::NAME,
        variant: Q::VARIANTS
            .iter()
            .find(|(_, own)| *own == variant)
            .map_or("", |(name, _)| *name),
        names: |name| Q::named(name).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Markup, Quirk, QuirkError, Quirks};

    #[test]
    fn finds_variants_by_name_and_refuses_missing_or_unknown_ones() {
        assert_eq!(
            Markup::named("PrintsMarkupArea"),
            Some(Markup::PrintsMarkupArea)
        );
        assert_eq!(
            Markup::named("PrintsNoMarkup"),
            Some(Markup::PrintsNoMarkup)
        );
        assert_eq!(Markup::named("Never"), None);
        assert_eq!(Quirks::read(&|_| None), Err(QuirkError::Missing("Markup")));
        assert_eq!(
            Quirks::read(&|_| Some("Nothing")),
            Err(QuirkError::Variant("Markup"))
        );
        assert!(QuirkError::Variant("X").to_string().contains("lacks"));
        assert!(QuirkError::Missing("X").to_string().contains("no variant"));
    }

    #[test]
    fn steps_a_kerned_run_at_the_nearest_dot_with_the_open_type_features_setting_on_nearest() {
        use super::KernedDeviceWidths::{Nearest, NearestOrOwn, Own, OwnWithKerningOnItsOwn};
        use crate::mode::{CompatibilityMode, ModeRules};
        use f_office_fonts::KerningSource;
        let mode_14 = ModeRules::of(CompatibilityMode::Mode14);
        let with_setting = mode_14.with_open_type_features(true);
        // Before mode 15, `Nearest` steps a GPOS-kerned run at the nearest dot with the
        // setting only; `NearestOrOwn` asks the mode alone.
        assert_eq!(
            Nearest.in_run(mode_14, KerningSource::Gpos, 'a'),
            OwnWithKerningOnItsOwn
        );
        assert_eq!(
            Nearest.in_run(with_setting, KerningSource::Gpos, 'a'),
            Nearest
        );
        assert_eq!(
            NearestOrOwn.in_run(with_setting, KerningSource::Gpos, 'a'),
            Own
        );
        // A legacy-kern face without active OpenType run features steps by its device widths
        // with the kerning on its own in every mode.
        assert_eq!(
            Nearest.in_run(with_setting, KerningSource::KernTable, 'a'),
            OwnWithKerningOnItsOwn
        );
        assert_eq!(
            Nearest.in_run(mode_14, KerningSource::KernTable, 'a'),
            OwnWithKerningOnItsOwn
        );
        let mode_15 = ModeRules::of(CompatibilityMode::Mode15);
        assert_eq!(
            Nearest.in_run(mode_15, KerningSource::KernTable, 'a'),
            OwnWithKerningOnItsOwn
        );
        assert_eq!(
            NearestOrOwn.in_run(mode_15, KerningSource::Gpos, 'a'),
            Nearest
        );
    }

    #[test]
    fn legacy_objects_step_by_device_width_on_nearest() {
        use super::KernedDeviceWidths::{Nearest, OwnWithKerningOnItsOwn};
        use crate::mode::{CompatibilityMode, ModeRules};
        use f_office_fonts::KerningSource::Gpos;
        let m14_otf = ModeRules::of(CompatibilityMode::Mode14).with_open_type_features(true);
        for ch in ['-', '\u{2013}', '\u{2014}', '\u{00A0}'] {
            assert_eq!(Nearest.in_run(m14_otf, Gpos, ch), OwnWithKerningOnItsOwn);
        }
        let m15 = ModeRules::of(CompatibilityMode::Mode15);
        for ch in ['-', '\u{2013}', '\u{2014}'] {
            assert_eq!(Nearest.in_run(m15, Gpos, ch), Nearest);
        }
        assert_eq!(
            Nearest.in_run(m15, Gpos, '\u{00A0}'),
            OwnWithKerningOnItsOwn
        );
    }
}
