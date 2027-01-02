//! The layout's target decisions. Each function takes the parts of one question of the layout
//! and the resolved quirks, and gives the whole answer, so that the rest of the layout reads no
//! quirk.

use f_office_drawingml::color::on_white;
use f_office_drawingml::shape::CompoundLine;
use f_office_drawingml::theme::ShapeTheme;
use f_office_paint::{Group, GroupPlaces, Item, Opacity, Rgb};
use f_office_units::{Edges, Length, div_round};

use std::borrow::Cow;

use crate::body::{Content, PageBorders, PageSide, Run};
use crate::chart::{Columns, LineJoin, PlotRule, SliceOutline};
use crate::dates::{DateTime, PROPERTY_DATE_PICTURE};
use crate::grid::{Device, LineRounding, Rounding, in_fixed_points};
use crate::lines::{EndSpaceFit, JoinedSpaces, LeadingBreaks, LineBreaking, Piece, VinculumOf};
use crate::mode::ModeRules;
use crate::params;
use crate::props::{
    Anchor, Border, CellShading, Color, DashStyle, HtmlAutoSpacing, Kashidas, LineSpacing,
    ParaProps, RunProps, WHITE,
};
use crate::quirks::CellShadingOverride;
use crate::quirks::ChartTitleBoxes;
use crate::quirks::ClosingDashStart;
use crate::quirks::EndnoteSeparatorKeep;
use crate::quirks::EquationEndItalic;
use crate::quirks::GridMultipleLine;
use crate::quirks::GridSingleLine;
use crate::quirks::GridStepsTop;
use crate::quirks::MarkupPaper;
use crate::quirks::NestedPartFoot;
use crate::quirks::NestedPartTop;
use crate::quirks::PageBorderShadows;
use crate::quirks::PropertyDateZone;
use crate::quirks::ShadowedBorderSides;
use crate::quirks::SmallGapBorders;
use crate::quirks::StoryMarginArea;
use crate::quirks::ThreeDBorders;
use crate::quirks::{
    BalloonShape, BoxSideReach, CellParagraphBorders, CommentBracket, CommentLabel,
    DistributedGaps, FormatBalloons, LeftBorderFill, WaveBorders,
};
use crate::text_map::{BreakText, BreakTexts};

use super::Within;
use super::line::height::WholeDots;
use super::line::shift::GapSpreadMode;
use super::output::BodyArea;
use super::table::UP;
use crate::quirks::CellBoxLines;
use crate::quirks::ChartAreaLine;
use crate::quirks::DepthShades;
use crate::quirks::InlineChartClip;
use crate::quirks::InlinePictureClip;
use crate::quirks::MarkShrinkBefore15;
use crate::quirks::OverfullLineSide;
use crate::quirks::PercentCellRounding;
use crate::quirks::RightToLeftCheckBoxPlace;
use crate::quirks::SpacedBoxPieces;
use crate::quirks::SpacedBoxSides;
use crate::quirks::SpacedOutlineOrder;
use crate::quirks::SpacedOutlinePieces;
use crate::quirks::{
    AlignedEffectTop, AlignedTextPastEnd, AreaShare, BandHeight, BetweenBorders, BlockedLines,
    BorderSides, BottomBorderSpaceAfter, BoxCorners, BoxLastLine, BoxOutlineLeft, BoxTextTop,
    CellLineTies, ColumnBalanceBefore15, ColumnSeparator, ColumnTopSpace, ColumnWidths,
    ContinuousSectionEnd, DeletedTableTop, FootBorderRoom, FrameFittedWidth, FrameLastBox,
    FrameLastLine, FrameLeft, FrameTop, FrameTwips, FromLine, HeaderTwips, HiddenHeaderFooterEnd,
    HiddenMarkBorders, KashidaJustification, LastPageBalance, LeadingBreakBorders,
    LeadingBreakSpace, LineWrapBand, LonePageBreakBorders, LowMultipleFoot, MovedBoxTop,
    MultipleBottomBorder, MultipleTopBorder, PageBreakBeforeSpace, PageBreakEnd, PolygonPlace,
    PolygonWrap, RestartSide, RightToLeftEdge, RightToLeftEndSpace, RightToLeftSectionColumns,
    SeenKashidas, SeparatorSpaceAfter, ShareSize, SmartArtLowSpacing, SpaceAfterFill, StepEnd,
    StyleRefNoBreakSpace, StyleRefTrailingSpaces, TabPastEndBefore15, TableJoints, TextBoxClip,
    TextBoxColumns, TextBoxLastBox, TurnedAcrossDots, UnsetCellMargins, VmlAlignedBox,
    VmlBoxOutline, WidowForecast, WordPerfectJustification,
};
use crate::quirks::{
    AlignedTabOverrun, AlignmentWithNotes, AutomaticHyphenation, BookmarkText, BorderDashes,
    BorderWidthUnit, CarriedMergeMove, CellBreak, CellClip, CellDrawingBounds, CellEndListSpace,
    CellFillRows, CellFillSides, CellFrames, CellLineFills, CellPaintOrder, CellTextRoom,
    CellTopBand, CenteredLine, CenteredMultiple, ChartAxisOrder, ChartAxisRoom, ChartDataLabels,
    ChartDisplayUnits, ChartLabelWrap, ChartLineClip, ChartShadows, ChartSliceOutline,
    ChartUnitLabel, CheckBoxSide, ColumnEdgeHalves, CommentFill, ComputedFieldDecorations,
    ComputedFieldFormat, ControlObjects, EastAsianUnderline, EdgeShares, EmfFrameSpan,
    ExactRowMargin, FaceRoomSpacing, FitRoomPlace, FixedAutoSpacing, FloatingBreakTop,
    FloatingTableBreaks, FloatingTableLeft, FloatingTableTop, GrownDelimiters, HalfLineText,
    HeaderFooterBreak, HorizontalRuleRoom, HyperlinkObjects, IndentLineRoom, InlineShapeBaseline,
    LabelAloneRise, LaterPartWidows, LeaderEnds, LeaderSteps, LeadingPageBreak, LeftStopPastEnd,
    LineFitUnit, ListLabelDescent, LoweredPictureAscent, MarkFace, MathBarDots, MergedCellFill,
    MergedCellLines, MergedTopRoom, MetafileTopAscent, MixedRunNumbers, NestedRowMinimum,
    NoBreakSpaceShare, NonBreakingHyphenSpaces, NoteReferenceBreak, ObjectAscent,
    ObjectLineMultiple, PageBorderCorners, PageBorderDashes, PageBorderGaps, PagePartJunctions,
    ParagraphBorderDashes, ParagraphPartFrames, PatternFills, PictureLinePlace, PictureShadows,
    Quirks, RaisedRunSpacing, RemovedTextObjects, RowBelowHeaders, RowEndBorders, RowLineRoom,
    ShapeShadows, SoftBreakLine, SpacedColumns, SpacedTableBreaks, SplitMergeAlign,
    SplitPartBelowHeaders, SplitRowFills, StretchedSpaceShare, StyleRegionBorders,
    TallObjectAscent, TallObjectBaseline, TranslucentPaint, TurnedLineRoom, TurnedPicture,
    UnderlinedObjectRoom, VmlObjectSize, VmlPictureRoom, WmfForm, WrapEdgeDot, ZeroRevision,
};
use crate::reader::settings::PlotRules;
use crate::styles::{Justification, Settings, SoftBreakLines};

#[cfg(test)]
mod tests;

/// The parts of a table cell that place its text column.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct CellParts {
    /// The x of the grid line on the cell's left.
    pub(in crate::layout) left: Length,
    /// The x of the grid line on the cell's right.
    pub(in crate::layout) right: Length,
    /// The cell's left and right margins.
    pub(in crate::layout) margins: (Length, Length),
    /// Whether the cell, the table or its style sets the left margin, or the target gives a left
    /// margin that none of them sets its default.
    pub(in crate::layout) left_margin_set: bool,
    /// The widths of the lines drawn on the cell's left and right.
    pub(in crate::layout) lines: (Length, Length),
    /// The width of the cell's own left border before neighbor border collapse.
    pub(in crate::layout) own_left_line: Length,
    /// In a table with cell spacing, where the cell's own box lies.
    pub(in crate::layout) gaps: Option<CellGaps>,
    /// Whether the cell's text is upright, without a text direction.
    pub(in crate::layout) upright: bool,
    /// What the cell's upright text start loses to the half twip of the table's place.
    pub(in crate::layout) text_rest: Length,
    /// Whether the cell's table lays out in the edge-aligned mode, from mode 15.
    pub(in crate::layout) edge_aligned: bool,
}

/// In a table with cell spacing, the gaps from the grid lines on the left and the right of a
/// cell to the outer edges of its own box, and the table's cell spacing.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct CellGaps {
    pub(in crate::layout) left: Length,
    pub(in crate::layout) right: Length,
    pub(in crate::layout) spacing: Length,
}

/// The room of a cell's text: where its lines start, what lies between the cell's left edge and
/// that start, and how wide the lines are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct CellRoom {
    /// The x where the cell's lines start.
    pub(in crate::layout) left: Length,
    /// The cell's left margin, or what stands for it.
    pub(in crate::layout) inner: Length,
    /// The width of the cell's lines.
    pub(in crate::layout) width: Length,
}

/// The room of a cell's text: between the grid lines, inside the cell margins. With cell
/// spacing, the edges of the cell are the middles of its box's lines, or as the quirk
/// `SpacedCellText` says. Without any left margin, the text starts after the left line, unless
/// the target gives an unset side margin its default (`UnsetCellMargins::DefaultSides`). Under
/// `CellTextRoom::CombinedBorderMinimum`, a collapsed cell whose left margin is set has separate
/// border minima for its left start and its line width, and a margin less than half the left
/// line leaves the text half the line right of the exact grid line; before the edge-aligned mode,
/// upright text takes that half rounded down to a whole twip under `HalfLineText::DownToTwip`.
/// Only upright text starts from the table's place on a whole twip; turned text keeps the exact
/// place, and so does the text that starts half the left line right of it.
pub(in crate::layout) fn cell_text_room(quirks: &Quirks, cell: &CellParts) -> CellRoom {
    let (left_margin, right_margin) = cell.margins;
    let (left_line, right_line) = cell.lines;
    let (left, right, gap) = match cell.gaps {
        Some(gaps) => {
            // quirk: SpacedCellText::InsideLines (src/quirks.rs)
            let (left_room, total_lines) = quirks.spaced_cell_text.side_rooms(
                (left_line, right_line),
                left_margin,
                gaps.spacing,
            );
            (
                cell.left + gaps.left + left_room,
                cell.right - gaps.right - (total_lines - left_room),
                left_margin,
            )
        }
        None if cell.left_margin_set => (cell.left, cell.right, left_margin),
        None => (cell.left, cell.right, left_line),
    };
    let minimum = cell.gaps.is_none()
        && cell.left_margin_set
        && quirks.cell_text_room == CellTextRoom::CombinedBorderMinimum;
    let half_left = cell.own_left_line.div_toward_zero(2);
    let half_room = match quirks.half_line_text {
        // quirk: HalfLineText::DownToTwip (src/quirks.rs)
        HalfLineText::DownToTwip if cell.upright && !cell.edge_aligned => {
            half_left.toward_zero_whole(Length::UNITS_PER_TWIP)
        }
        HalfLineText::Exact | HalfLineText::DownToTwip => half_left,
    };
    let gap = if minimum { gap.max(half_room) } else { gap };
    let on_half_line = minimum && left_margin < half_left;
    let width = if minimum {
        let margins = left_margin + right_margin;
        let lines = Length::from_units(i64::midpoint(left_line.units(), right_line.units()));
        right - left - margins.max(lines)
    } else {
        right - right_margin - left - gap
    };
    let inner = gap;
    let rest = if cell.upright && !on_half_line {
        cell.text_rest
    } else {
        Length::ZERO
    };
    CellRoom {
        left: left + inner + rest,
        inner,
        width,
    }
}

/// How the paragraphs of a document with the settings `settings` read automatic spacing on a
/// target with the quirks `quirks`: as fixed values where the settings ask for them and the
/// target follows the compatibility option, else as HTML user agents space paragraphs.
pub(in crate::layout) fn html_auto_spacing(
    settings: &crate::styles::Settings,
    quirks: &Quirks,
) -> HtmlAutoSpacing {
    // quirk: FixedAutoSpacing::OptionFollowed (src/quirks.rs)
    if settings.html_auto_spacing == HtmlAutoSpacing::Fixed
        && quirks.fixed_auto_spacing == FixedAutoSpacing::OptionFollowed
    {
        HtmlAutoSpacing::Fixed
    } else {
        HtmlAutoSpacing::Html
    }
}

/// Puts a framed paragraph of a table cell (`in_cell`), with the resolved properties `props`,
/// in the cell's flow on a target whose table cells hold no frames (`CellFrames::InFlow`).
pub(in crate::layout) fn cell_frame(quirks: &Quirks, in_cell: bool, props: &mut ParaProps) {
    // quirk: CellFrames::InFlow (src/quirks.rs)
    if in_cell && quirks.cell_frames == CellFrames::InFlow {
        props.plain_cell_frame();
    }
}

/// Which face a paragraph mark or manual line break takes under [`mark_face`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum MarkFaceKind {
    /// The ASCII font at `w:sz`.
    Ascii,
    /// The ASCII font at `w:szCs` (or the default size when `w:szCs` is absent), for a mark or
    /// manual line break in a right-to-left (`w:bidi`) paragraph without `w:rtl` or `w:cs`.
    ComplexSize,
    /// The complex script font at `w:szCs`, for properties with `w:rtl` or `w:cs`.
    Complex,
}

/// The face of a paragraph mark or manual line break whose properties use complex formatting
/// (`complex_formatting`) or lie in a right-to-left (`w:bidi`) paragraph (`bidi`), passed to
/// `face` as a [`MarkFaceKind`]: under `MarkFace::ComplexFormatting`, the complex script face when
/// `w:rtl` or `w:cs` is set, the ASCII font at `w:szCs` when `w:bidi` is set without `w:rtl` or
/// `w:cs`, and the ASCII face otherwise; always the ASCII face under `MarkFace::Ascii`.
pub(in crate::layout) fn mark_face<T>(
    quirks: &Quirks,
    complex_formatting: bool,
    bidi: bool,
    face: impl FnOnce(MarkFaceKind) -> T,
) -> T {
    // quirk: MarkFace::ComplexFormatting (src/quirks.rs)
    let enabled = quirks.mark_face == MarkFace::ComplexFormatting;
    let kind = match (enabled && complex_formatting, enabled && bidi) {
        (true, _) => MarkFaceKind::Complex,
        (false, true) => MarkFaceKind::ComplexSize,
        (false, false) => MarkFaceKind::Ascii,
    };
    face(kind)
}

/// Whether the content `content` between joined texts starts a text object of the writer at
/// the text after it, which is still measured with the text before it: a field mark always,
/// and the edge of a hyperlink, of a content control or of removed text on a target whose
/// writer starts a text object there.
pub(in crate::layout) fn starts_text_object(quirks: &Quirks, content: &Content) -> bool {
    match content {
        Content::FieldMark => true,
        // quirk: HyperlinkObjects (src/quirks.rs)
        Content::HyperlinkEdge => quirks.hyperlink_objects == HyperlinkObjects::StartsObject,
        // quirk: ControlObjects (src/quirks.rs)
        Content::ControlEdge => quirks.control_objects == ControlObjects::StartsObject,
        // quirk: RemovedTextObjects (src/quirks.rs)
        Content::RemovedEdge => quirks.removed_text_objects == RemovedTextObjects::StartsObject,
        _ => false,
    }
}

/// Whether a content `content` that is not text ends the text that waits for the next run:
/// every content but a bookmark's start on a target that measures the text on both sides of it
/// as one (`BookmarkText::Joins`).
pub(in crate::layout) fn ends_text(quirks: &Quirks, content: &Content) -> bool {
    // quirk: BookmarkText (src/quirks.rs)
    !(matches!(content, Content::Bookmark(_)) && quirks.bookmark_text == BookmarkText::Joins)
}

/// Whether a delimiter of an equation that grows around content that is not line high draws
/// the glyph variants that reach the content (`GrownDelimiters::Variant`); on the other targets
/// it draws its base glyphs, and the marks around it place nothing.
pub(in crate::layout) fn grows_delimiters(quirks: &Quirks) -> bool {
    // quirk: GrownDelimiters::Variant (src/quirks.rs)
    quirks.grown_delimiters == GrownDelimiters::Variant
}

/// The rules of the automatic hyphenation of a paragraph, which `rules` gives, on a target
/// that hyphenates a language; `None` where it hyphenates none (`AutomaticHyphenation::Off`).
pub(in crate::layout) fn hyphenation<T>(
    quirks: &Quirks,
    rules: impl FnOnce() -> Option<T>,
) -> Option<T> {
    // quirk: AutomaticHyphenation::Off (src/quirks.rs)
    match quirks.automatic_hyphenation {
        AutomaticHyphenation::Off => None,
        AutomaticHyphenation::EnglishFrenchSpanish => rules(),
    }
}

/// The language by which the target hyphenates the words of a run of the language tag `tag`,
/// or `None` where it hyphenates no word of that language.
pub(in crate::layout) fn hyphenation_language(
    quirks: &Quirks,
    proofing_languages: Option<&[f_office_hyphenate::Language]>,
    tag: &str,
) -> Option<f_office_hyphenate::Language> {
    // quirk: AutomaticHyphenation::EnglishFrenchSpanish (src/quirks.rs)
    quirks
        .automatic_hyphenation
        .language_with_proofing(proofing_languages, tag)
}

/// How the writer reads the revision IDs of runs, when it compares those of a run with those
/// of the run before ([`Self::read`]).
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct RevisionReading(ZeroRevision);

impl RevisionReading {
    /// The reading of the IDs as they are written, for text that no other text joins.
    pub(in crate::layout) const AS_WRITTEN: Self = Self(ZeroRevision::AnId);

    /// The target's reading.
    pub(in crate::layout) const fn of(quirks: &Quirks) -> Self {
        Self(quirks.zero_revision)
    }

    /// The reading of a variant of the quirk, for tests.
    #[cfg(test)]
    pub(in crate::layout) const fn with(zero: ZeroRevision) -> Self {
        Self(zero)
    }

    /// The revision IDs of a run, the session that added it, the one that last formatted it, the
    /// one that deleted it, and the accepted insertion that held it, as the writer reads them:
    /// with an ID of zero as an ID, or as none (`ZeroRevision::NoId`).
    pub(in crate::layout) fn read(self, revisions: [Option<u32>; 4]) -> [Option<u32>; 4] {
        // quirk: ZeroRevision (src/quirks.rs)
        self.0.read(revisions)
    }
}

/// The share of a turned cell's font size by which the target grows each of the cell's lines,
/// `part` over `whole` (`TurnedLineRoom::SizeShare`). `None` where its lines keep their size.
pub(in crate::layout) fn turned_line_room(quirks: &Quirks) -> Option<(i64, i64)> {
    match quirks.turned_line_room {
        TurnedLineRoom::Upright => None,
        // quirk: TurnedLineRoom::SizeShare (src/quirks.rs)
        TurnedLineRoom::SizeShare => Some(params::TURNED_LINE_ROOM),
    }
}

/// The faces of a line's list labels, which `labels` gives, that size the line's descent as
/// the faces of its text do on a target that counts them (`ListLabelDescent::Counted`). `None`
/// where a label's descent stays out of a line that holds text
/// (`ListLabelDescent::LeftOutOfLine`).
pub(in crate::layout) fn counted_labels<T>(
    quirks: &Quirks,
    labels: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.list_label_descent {
        // quirk: ListLabelDescent::LeftOutOfLine (src/quirks.rs)
        ListLabelDescent::LeftOutOfLine => None,
        ListLabelDescent::Counted => Some(labels()),
    }
}

/// The rise of a list label above the paragraph mark's ascent on a line that holds nothing
/// but the label, which `scaled` gives, on a target whose multiple spacing scales it with the
/// rest of the line (`LabelAloneRise::Scaled`). `None` where it comes on top of the line
/// unscaled (`LabelAloneRise::Unscaled`).
pub(in crate::layout) fn scaled_label_rise<T>(
    quirks: &Quirks,
    scaled: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.label_alone_rise {
        LabelAloneRise::Unscaled => None,
        // quirk: LabelAloneRise::Scaled (src/quirks.rs)
        LabelAloneRise::Scaled => Some(scaled()),
    }
}

/// The baseline below its line's top of a line whose tallest item is an inline picture of a
/// lowered run, which `whole_dots` gives, on a target where it lies whole dots below the dot of
/// the line's top (`LoweredPictureAscent::WholeDots`). `None` where the line keeps the exact one.
pub(in crate::layout) fn lowered_picture_ascent<T>(
    quirks: &Quirks,
    whole_dots: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.lowered_picture_ascent {
        LoweredPictureAscent::Exact => None,
        // quirk: LoweredPictureAscent::WholeDots (src/quirks.rs)
        LoweredPictureAscent::WholeDots => Some(whole_dots()),
    }
}

/// The ascent of a line of automatic spacing that the objects of its runs that are not raised
/// give, which `ascent` gives, on a target where such an object's part above the baseline can
/// become the line's ascent (`ObjectAscent::Ascent`). `None` where the line keeps its own.
pub(in crate::layout) fn object_ascent<T>(
    quirks: &Quirks,
    ascent: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.object_ascent {
        ObjectAscent::SingleLine => None,
        // quirk: ObjectAscent::Ascent (src/quirks.rs)
        ObjectAscent::Ascent => ascent(),
    }
}

/// Whether an underlined inline object alone on its line and taller than its font line keeps room
/// below the baseline for its underline (`UnderlinedObjectRoom::FontDescent`).
pub(in crate::layout) fn underlined_object_room(quirks: &Quirks) -> bool {
    match quirks.underlined_object_room {
        UnderlinedObjectRoom::None => false,
        // quirk: UnderlinedObjectRoom::FontDescent (src/quirks.rs)
        UnderlinedObjectRoom::FontDescent => true,
    }
}

/// Evaluates `value`, a horizontal rule's drawing on a line of its own, where the rule takes
/// its share of its room on a line of its own (`HorizontalRuleRoom::OwnLine`), and returns
/// `None` where it is the inline shape that its style writes (`HorizontalRuleRoom::AsWritten`).
pub(in crate::layout) fn rule_on_own_line<T>(
    quirks: &Quirks,
    value: impl FnOnce() -> T,
) -> Option<T> {
    // quirk: HorizontalRuleRoom::OwnLine (src/quirks.rs)
    matches!(quirks.horizontal_rule_room, HorizontalRuleRoom::OwnLine).then(value)
}

/// Evaluates `value` where the quirk sizes inline object lines and their multiple spacing by
/// the objects' runs (`ObjectLineMultiple::ObjectRun`), and returns `None` where the paragraph
/// mark sizes the line (`ObjectLineMultiple::Mark`).
pub(in crate::layout) fn object_line_multiple<T>(
    quirks: &Quirks,
    value: impl FnOnce() -> Option<T>,
) -> Option<T> {
    // quirk: ObjectLineMultiple::ObjectRun (src/quirks.rs)
    matches!(quirks.object_line_multiple, ObjectLineMultiple::ObjectRun)
        .then(value)
        .flatten()
}

/// The face room `room` of a line of automatic multiple spacing above single spacing, which
/// comes on top of the line unscaled on a target that spaces it once
/// (`FaceRoomSpacing::Once`). `None` where the spacing scales it.
pub(in crate::layout) fn face_room_once<T>(quirks: &Quirks, room: T) -> Option<T> {
    match quirks.face_room_spacing {
        FaceRoomSpacing::Scaled => None,
        // quirk: FaceRoomSpacing::Once (src/quirks.rs)
        FaceRoomSpacing::Once => Some(room),
    }
}

/// The shift room `room` of the raised and lowered runs of a line of automatic multiple spacing
/// above single spacing, which comes on top of the line unscaled on a target that spaces it
/// once (`RaisedRunSpacing::Once`). `None` where the spacing scales it.
pub(in crate::layout) fn raised_room_once<T>(quirks: &Quirks, room: T) -> Option<T> {
    match quirks.raised_run_spacing {
        RaisedRunSpacing::Scaled => None,
        // quirk: RaisedRunSpacing::Once (src/quirks.rs)
        RaisedRunSpacing::Once => Some(room),
    }
}

/// How a document under `compressPunctuation` shrinks punctuation marks and handles a trailing
/// mark's blank right part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum PunctuationShrink {
    /// Lines of every alignment shrink their marks and let a trailing mark's blank right part
    /// hang (before `TRAILING_PUNCTUATION_TRIM_MODE` under `MarkShrinkBefore15::EveryLine`).
    EveryLine,
    /// Only justified lines shrink, and a trailing mark's blank right part hangs (from
    /// `TRAILING_PUNCTUATION_TRIM_MODE`).
    JustifiedWithEndBlank,
    /// Only justified lines shrink, without hanging a trailing mark's blank right part (before
    /// `TRAILING_PUNCTUATION_TRIM_MODE` under `MarkShrinkBefore15::JustifiedLines`).
    JustifiedOnly,
}

/// How `quirks` and `rules` handle `compressPunctuation` mark shrinking and trailing blank parts.
pub(in crate::layout) fn punctuation_shrink(
    quirks: &Quirks,
    rules: ModeRules,
) -> PunctuationShrink {
    if !rules.trims_trailing_closing_punctuation() {
        return PunctuationShrink::JustifiedWithEndBlank;
    }
    // quirk: MarkShrinkBefore15::EveryLine (src/quirks.rs)
    match quirks.mark_shrink_before_15 {
        MarkShrinkBefore15::JustifiedLines => PunctuationShrink::JustifiedOnly,
        MarkShrinkBefore15::EveryLine => PunctuationShrink::EveryLine,
    }
}

/// Whether a line of every alignment shrinks its punctuation marks under `compressPunctuation`,
/// by at most half an em in all, in a document of the compatibility mode whose `rules` are given:
/// before mode 15 under `MarkShrinkBefore15::EveryLine`, and never from mode 15, where only a
/// justified line shrinks them.
pub(in crate::layout) fn shrinks_marks_of_every_line(quirks: &Quirks, rules: ModeRules) -> bool {
    punctuation_shrink(quirks, rules) == PunctuationShrink::EveryLine
}

/// What the target's line breaking does with tabs and footnote references, in a document of the
/// compatibility mode whose `rules` are given: the text after an aligned tab that would end past
/// its limit ends there (`AlignedTabOverrun::EndsAtAreaEnd`), a footnote reference's mark is
/// text of its word (`NoteReferenceBreak::AsText`), and a tab to a custom left stop past the
/// line's end goes to that end (`LeftStopPastEnd::ToLineEnd`) from the mode of Word 2013 only,
/// and to its stop in an older mode on every target. In an older mode, a line runs on past its
/// end after a tab to a stop past it, and a tab after text at a right or decimal stop keeps its
/// next stop past the end (`TabPastEndBefore15::RunsOn`). A paragraph that starts with page breaks
/// and holds text after them starts its first line after them (`LeadingPageBreak::AfterBreak`):
/// after the first of them from the mode of Word 2013, after all of them in an older mode.
pub(in crate::layout) fn line_breaking(
    quirks: &Quirks,
    rules: ModeRules,
    wrap_trail_spaces: crate::styles::CompatFlag,
) -> LineBreaking {
    let past_end_mode = rules.moves_tab_to_left_stop_past_end();
    LineBreaking {
        // quirk: AlignedTabOverrun::EndsAtAreaEnd (src/quirks.rs)
        ends_aligned_text: match quirks.aligned_tab_overrun {
            AlignedTabOverrun::RunsPast => false,
            AlignedTabOverrun::EndsAtAreaEnd => true,
        },
        // quirk: NoteReferenceBreak::AsText (src/quirks.rs)
        note_reference_in_word: match quirks.note_reference_break {
            NoteReferenceBreak::After => false,
            NoteReferenceBreak::AsText => true,
        },
        // quirk: LeftStopPastEnd::ToLineEnd (src/quirks.rs)
        left_stops_to_line_end: past_end_mode
            && match quirks.left_stop_past_end {
                LeftStopPastEnd::ToStop => false,
                LeftStopPastEnd::ToLineEnd => true,
            },
        // quirk: LeadingPageBreak::AfterBreak (src/quirks.rs)
        leading_breaks: match quirks.leading_page_break {
            LeadingPageBreak::OnBreakLine => LeadingBreaks::None,
            LeadingPageBreak::AfterBreak if rules.starts_after_first_leading_break() => {
                LeadingBreaks::First
            }
            LeadingPageBreak::AfterBreak => LeadingBreaks::All,
        },
        page_break_mark: crate::lines::PageBreakMark::Dropped,
        dash_break: crate::lines::DashBreak::All,
        overflow_object_spaces: overflow_object_spaces(past_end_mode),
        trail_spaces: trail_spaces(past_end_mode, wrap_trail_spaces),
        // quirk: TabPastEndBefore15::RunsOn (src/quirks.rs)
        past_end_tabs: match quirks.tab_past_end_before_15 {
            TabPastEndBefore15::RunsOn if !past_end_mode => crate::lines::PastEndTabs::RunOn,
            TabPastEndBefore15::RunsOn | TabPastEndBefore15::EndsAtStop => {
                crate::lines::PastEndTabs::EndAtStop
            }
        },
        past_end_text: past_end_text(quirks, past_end_mode),
        fit_width: fit_width(quirks),
    }
}

/// How a line's fit takes its width and its tabs' stops: lengths of whole twips at their nearest
/// whole parts of a point where the target's fit counts in those parts
/// (`LineFitUnit::Whole4096ths`), and as they are otherwise.
fn fit_width(quirks: &Quirks) -> crate::lines::FitWidth {
    match quirks.line_fit_unit {
        LineFitUnit::HalfEmus => crate::lines::FitWidth::Exact,
        // quirk: LineFitUnit::Whole4096ths (src/quirks.rs)
        LineFitUnit::Whole4096ths => crate::lines::FitWidth::NearestPart,
    }
}

/// Which characters make a run of white space beside them a joined space run, in a paragraph
/// where such runs `hold` (from `JOINED_SPACE_MODE`, or with East Asian line breaking): a
/// no-break space on every target, and a non-breaking hyphen too where the target's quirk says
/// so (`NonBreakingHyphenSpaces::Join`).
pub(in crate::layout) fn joined_spaces(quirks: &Quirks, hold: bool) -> JoinedSpaces {
    if !hold {
        return JoinedSpaces::None;
    }
    // quirk: NonBreakingHyphenSpaces::Join (src/quirks.rs)
    match quirks.non_breaking_hyphen_spaces {
        NonBreakingHyphenSpaces::Break => JoinedSpaces::NoBreakSpace,
        NonBreakingHyphenSpaces::Join => JoinedSpaces::NoBreakSpaceAndHyphen,
    }
}

/// What a line does with text at an aligned stop at or past its end that would end past it,
/// when a tab follows the text: from mode 15, the line breaks in the text where the target's
/// quirk says so.
fn past_end_text(quirks: &Quirks, past_end_mode: bool) -> crate::lines::PastEndText {
    // quirk: AlignedTextPastEnd::Breaks (src/quirks.rs)
    match quirks.aligned_text_past_end {
        AlignedTextPastEnd::Breaks if past_end_mode => crate::lines::PastEndText::Breaks,
        AlignedTextPastEnd::Breaks | AlignedTextPastEnd::StaysWhole => {
            crate::lines::PastEndText::StaysWhole
        }
    }
}

/// What a line does with the spaces after an object that overflows it: from the mode of Word 2013
/// (`past_end_mode`) they stay on the line, and in an older mode they wrap.
fn overflow_object_spaces(past_end_mode: bool) -> crate::lines::OverflowObjectSpaces {
    if past_end_mode {
        crate::lines::OverflowObjectSpaces::Keep
    } else {
        crate::lines::OverflowObjectSpaces::Wrap
    }
}

/// What a line does with its trailing spaces: they wrap in an older mode when the document's
/// compatibility flag `wrap_trail_spaces` is on, and hang past the line's end otherwise.
fn trail_spaces(
    past_end_mode: bool,
    wrap_trail_spaces: crate::styles::CompatFlag,
) -> crate::lines::TrailSpaces {
    if !past_end_mode && wrap_trail_spaces == crate::styles::CompatFlag::On {
        crate::lines::TrailSpaces::Wrap
    } else {
        crate::lines::TrailSpaces::Hang
    }
}

/// The letter joints that a justified line lengthens with tatweels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum KashidaJoints {
    /// One joint of each of its last words that can take a kashida.
    LastWords,
    /// Every joint after a seen, sheen, sad or dad first, then the joints before an alef or a
    /// heh that ends a joined group.
    SeensThenFinals,
}

/// The letter joints that a justified line of a paragraph with the kashidas `kashidas`
/// lengthens with tatweels, where the paragraph is aligned `lowKashida`: below
/// `KASHIDA_WORDS_MODE`, one of each of its last words where the target does so
/// (`KashidaJustification::LastWords`); from it, those after a seen, sheen, sad or dad where the
/// target does so, then those before an alef or a heh that ends a joined group
/// (`SeenKashidas::SeenAndFinalJoints`). `None` where the line widens its spaces only.
pub(in crate::layout) fn kashida_joints(
    quirks: &Quirks,
    settings: &Settings,
    kashidas: Option<Kashidas>,
) -> Option<KashidaJoints> {
    if kashidas != Some(Kashidas::Low) {
        return None;
    }
    if settings.mode_rules.lengthens_last_words() {
        return match quirks.kashida_justification {
            KashidaJustification::SpacesOnly => None,
            // quirk: KashidaJustification::LastWords (src/quirks.rs)
            KashidaJustification::LastWords => Some(KashidaJoints::LastWords),
        };
    }
    match quirks.seen_kashidas {
        SeenKashidas::SpacesOnly => None,
        // quirk: SeenKashidas::SeenAndFinalJoints (src/quirks.rs)
        SeenKashidas::SeenAndFinalJoints => Some(KashidaJoints::SeensThenFinals),
    }
}

/// The justification that the justified lines of a document take: that of `WordPerfect` where
/// the settings ask for it, the compatibility mode does not shrink the spaces of justified
/// lines, and the target follows the option (`WordPerfectJustification::ShrinksLine`); else
/// Word's own.
pub(in crate::layout) fn justification(quirks: &Quirks, settings: &Settings) -> Justification {
    // quirk: WordPerfectJustification::ShrinksLine (src/quirks.rs)
    let follows = match quirks.word_perfect_justification {
        WordPerfectJustification::Ignored => false,
        WordPerfectJustification::ShrinksLine => true,
    };
    if follows
        && settings.justification == Justification::WordPerfect
        && !settings.mode_rules.shrinks_justified_spaces()
    {
        Justification::WordPerfect
    } else {
        Justification::Word
    }
}

/// The piece that a page or column break of a header or footer outside table cells becomes: a
/// text-wrapping break of the face `face` of its run, where the target starts no page or column
/// at it (`HeaderFooterBreak::EndsLine`); `None` where it starts a page or column of the story,
/// as in the body.
pub(in crate::layout) fn header_footer_break(
    quirks: &Quirks,
    face: impl FnOnce() -> Option<crate::text::FaceIndex>,
) -> Option<Piece> {
    match quirks.header_footer_break {
        HeaderFooterBreak::Paginates => None,
        // quirk: HeaderFooterBreak::EndsLine (src/quirks.rs)
        HeaderFooterBreak::EndsLine => Some(Piece::LineBreak(face())),
    }
}

/// The baseline that an inline drawing that is not a picture stands on, of a line whose page
/// rounds its baseline to `rounded` for the text from the exact baseline `exact`: the exact one
/// where the target stands such a drawing there as it does a picture
/// (`InlineShapeBaseline::Exact`), else the rounded one.
pub(in crate::layout) fn inline_shape_baseline(
    quirks: &Quirks,
    rounded: Length,
    exact: Length,
) -> Length {
    match quirks.inline_shape_baseline {
        InlineShapeBaseline::Rounded => rounded,
        // quirk: InlineShapeBaseline::Exact (src/quirks.rs)
        InlineShapeBaseline::Exact => exact,
    }
}

/// The ascent and the descent of the box whose rules of single spacing place the text of a line
/// of single spacing whose height a taller inline object sets, which `parts` gives, on a target
/// where such a line takes those rules with the object's height as its ascent
/// (`TallObjectBaseline::SingleBox`). `None` where the line's exact baseline rounds once.
pub(in crate::layout) fn tall_object_box(
    quirks: &Quirks,
    parts: impl FnOnce() -> Option<(Length, Length)>,
) -> Option<(Length, Length)> {
    match quirks.tall_object_baseline {
        TallObjectBaseline::Rounded => None,
        // quirk: TallObjectBaseline::SingleBox (src/quirks.rs)
        TallObjectBaseline::SingleBox => parts(),
    }
}

/// How the page puts the text of a line beside an inline object of the height `height` taller
/// than its text, which the rules of a single line's box do not place, where `applies` says
/// that the line is such a line: whole dots below the rounded top of its box, from the object's
/// height in whole dots of its nearest whole part of `params::HEIGHT_PARTS_PER_POINT`, as the
/// target's `TallObjectAscent` says. `None` where the line's exact baseline rounds once
/// (`TallObjectAscent::Rounded`), the line is not such a line, or the dots do not fit in an
/// `i64`.
pub(in crate::layout) fn tall_object_ascent(
    quirks: &Quirks,
    device: &Device,
    height: Length,
    applies: impl FnOnce() -> bool,
) -> Option<WholeDots> {
    match quirks.tall_object_ascent {
        TallObjectAscent::Rounded => return None,
        // quirk: TallObjectAscent::HeldSpaces (src/quirks.rs)
        TallObjectAscent::HeldSpaces => {}
    }
    if !applies() {
        return None;
    }
    // The height in parts, as the fraction `exact / point`, to the nearest whole part, a half up.
    let exact = i128::from(height.units()) * i128::from(params::HEIGHT_PARTS_PER_POINT);
    let point = i128::from(Length::UNITS_PER_POINT);
    let parts = (exact * 2 + point).div_euclid(point * 2);
    let dots = device.dots(device.count_exact(
        parts * i128::from(Length::UNITS_PER_POINT),
        i128::from(params::HEIGHT_PARTS_PER_POINT),
    )?);
    Some(WholeDots::Held(dots))
}

/// How the text of a story shows page and column breaks in a table cell and in a header or a
/// footer outside table cells: in a cell, no text where such a break does nothing
/// (`CellBreak::Ignored`, as [`cell_breaks`] takes it out); in a header or a footer, a line end
/// where it ends its line as a text-wrapping break does (`HeaderFooterBreak::EndsLine`, as
/// [`header_footer_break`] makes it); else as in the body's flow.
pub(crate) const fn break_texts(quirks: &Quirks) -> BreakTexts {
    let cell = match quirks.cell_break {
        CellBreak::EndsLine => BreakText::Flow,
        // quirk: CellBreak::Ignored (src/quirks.rs)
        CellBreak::Ignored => BreakText::Nothing,
    };
    let header_footer = match quirks.header_footer_break {
        HeaderFooterBreak::Paginates => BreakText::Flow,
        // quirk: HeaderFooterBreak::EndsLine (src/quirks.rs)
        HeaderFooterBreak::EndsLine => BreakText::LineEnd,
    };
    BreakTexts {
        cell,
        header_footer,
    }
}

/// Takes the page and column breaks out of the pieces of a paragraph in a table cell, on a
/// target where such a break does nothing (`CellBreak::Ignored`). When a leading page or column
/// break precedes the paragraph's content (at `offset`) and `on_leading` is `Some`, drops the
/// paragraph's list label (`..offset`) and runs `on_leading` so the caller clears leading
/// `space_before` and first-line/hanging indent. Where it ends its line, the pieces stay as they
/// are.
pub(in crate::layout) fn cell_breaks(
    quirks: &Quirks,
    pieces: &mut Vec<Piece>,
    offset: usize,
    on_leading: Option<impl FnOnce()>,
) {
    match quirks.cell_break {
        CellBreak::EndsLine => {}
        // quirk: CellBreak::Ignored (src/quirks.rs)
        CellBreak::Ignored => {
            let leading = pieces
                .get(offset..)
                .unwrap_or_default()
                .iter()
                .find(|piece| {
                    !matches!(
                        piece,
                        Piece::Anchor(_) | Piece::DisplayLine(_) | Piece::Strut(_)
                    )
                })
                .is_some_and(|piece| matches!(piece, Piece::PageBreak | Piece::ColumnBreak));
            if leading && let Some(action) = on_leading {
                pieces.drain(..offset);
                action();
            }
            pieces.retain(|piece| !matches!(piece, Piece::PageBreak | Piece::ColumnBreak));
        }
    }
}

/// The items `shadow` of a shape's outer shadow, where the target draws such shadows
/// (`ShapeShadows::Picture`); `None` where it does not, and the layout warns of the shadow.
pub(in crate::layout) fn shape_shadow<T>(quirks: &Quirks, shadow: impl FnOnce() -> T) -> Option<T> {
    match quirks.shape_shadows {
        ShapeShadows::Unknown => None,
        // quirk: ShapeShadows::Picture (src/quirks.rs)
        ShapeShadows::Picture => Some(shadow()),
    }
}

/// The pictures `pictures` of a shape's pattern fills, where the target draws them
/// (`PatternFills::Tiled`); `None` where it does not, and the layout warns of an area's pattern
/// fill and leaves the area without a fill.
pub(in crate::layout) fn pattern_fills<T>(
    quirks: &Quirks,
    pictures: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.pattern_fills {
        PatternFills::LeftOut => None,
        // quirk: PatternFills::Tiled (src/quirks.rs)
        PatternFills::Tiled => Some(pictures()),
    }
}

/// Whether the target draws the outer shadows of a chart's columns, bars and slices
/// (`ChartShadows::Picture`); where it does not, they are left out.
pub(in crate::layout) const fn chart_shadows(quirks: &Quirks) -> bool {
    match quirks.chart_shadows {
        ChartShadows::Unknown => false,
        // quirk: ChartShadows::Picture (src/quirks.rs)
        ChartShadows::Picture => true,
    }
}

/// Whether the target draws the fill and the outline of a chart's titles
/// (`ChartTitleBoxes::AroundText`); where it does not, they are left out.
pub(in crate::layout) const fn chart_title_boxes(quirks: &Quirks) -> bool {
    match quirks.chart_title_boxes {
        ChartTitleBoxes::Unknown => false,
        // quirk: ChartTitleBoxes::AroundText (src/quirks.rs)
        ChartTitleBoxes::AroundText => true,
    }
}

/// A solid paint as the target draws it: the color that its items take, and the opacity at
/// which they lie over what is under them ([`translucent_paint`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct SolidPaint {
    /// The color of the paint's items.
    pub(in crate::layout) color: Rgb,
    /// The opacity at which the paint's items lie over what is under them, as one layer: a
    /// whole where they hide it.
    pub(in crate::layout) opacity: Opacity,
}

impl SolidPaint {
    /// An opaque paint of `color`.
    pub(in crate::layout) const fn opaque(color: Rgb) -> Self {
        Self {
            color,
            opacity: Opacity::FULL,
        }
    }

    /// The color that the paint shows over white, for a drawing that mixes its colors itself,
    /// such as the picture of a 3-D chart.
    pub(in crate::layout) fn over_white(self) -> Rgb {
        on_white(self.color, self.opacity)
    }

    /// `items`, which take this paint's color, each laid over what is under it at the paint's
    /// opacity ([`Self::layered_item`]): each item is one paint, as each letter of a text path
    /// is one fill of Word's PDF.
    pub(in crate::layout) fn layered(self, items: Vec<Item>) -> Vec<Item> {
        items
            .into_iter()
            .map(|item| self.layered_item(item))
            .collect()
    }

    /// One item that takes this paint's color, laid over what is under it at the paint's
    /// opacity: as it is at a whole, and below it in a group of the page's items, without a
    /// clip, at the opacity. A group of opacity none shows nothing.
    pub(in crate::layout) fn layered_item(self, item: Item) -> Item {
        if self.opacity >= Opacity::FULL {
            return item;
        }
        Item::Group(Group {
            items: vec![item],
            clip: None,
            places: GroupPlaces::Page,
            opacity: self.opacity,
        })
    }
}

/// How the target paints the solid color `rgb` at the opacity `alpha`, such as a shape's fill
/// with an `a:alpha`: under `TranslucentPaint::Layered` in its own color, laid over what is under
/// it at its opacity; under `OnWhite` in its mix with white at that opacity, opaque.
pub(in crate::layout) fn translucent_paint(
    quirks: &Quirks,
    (rgb, alpha): (Rgb, Opacity),
) -> SolidPaint {
    match quirks.translucent_paint {
        TranslucentPaint::OnWhite => SolidPaint::opaque(on_white(rgb, alpha)),
        // quirk: TranslucentPaint::Layered (src/quirks.rs)
        TranslucentPaint::Layered => SolidPaint {
            color: rgb,
            opacity: alpha,
        },
    }
}

/// The items `shadow` of a picture's outer shadow, the shadow of its frame, where the target
/// draws such shadows (`PictureShadows::Frame`); `None` where it does not, and the layout
/// warns of the shadow.
pub(in crate::layout) fn picture_shadow<T>(
    quirks: &Quirks,
    shadow: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.picture_shadows {
        PictureShadows::Unknown => None,
        // quirk: PictureShadows::Frame (src/quirks.rs)
        PictureShadows::Frame => Some(shadow()),
    }
}

/// The picture `picture` of a turned cell's text, where it stays upright on the page
/// (`TurnedPicture::Upright`). `None` where it turns with the cell's frame.
pub(in crate::layout) fn upright_picture<T>(quirks: &Quirks, picture: T) -> Option<T> {
    match quirks.turned_picture {
        TurnedPicture::InFrame => None,
        // quirk: TurnedPicture::Upright (src/quirks.rs)
        TurnedPicture::Upright => Some(picture),
    }
}

/// The shares of a line's free space that the edge check of right-edge steps counts, which
/// `counted` gives, on a target whose edge check counts Word's shares (`EdgeShares::ExactFree`).
/// `None` where it counts the spread steps alone.
pub(in crate::layout) fn counted_edge_shares<T>(
    quirks: &Quirks,
    counted: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.edge_shares {
        EdgeShares::Spread => None,
        // quirk: EdgeShares::ExactFree (src/quirks.rs)
        EdgeShares::ExactFree => counted(),
    }
}

/// The wrap edge `edge` from which a line beside a drawing on its left counts its start, on a
/// target that counts it from the wrap edge's own dot (`WrapEdgeDot::WrapEdge`). `None` where
/// the line counts from its column's dot and the distance.
pub(in crate::layout) fn wrap_edge<T>(quirks: &Quirks, edge: Option<T>) -> Option<T> {
    match quirks.wrap_edge_dot {
        WrapEdgeDot::ColumnAndDistance => None,
        // quirk: WrapEdgeDot::WrapEdge (src/quirks.rs)
        WrapEdgeDot::WrapEdge => edge,
    }
}

/// The centered line that `centered` gives, on a target that shares the middles of the pieces
/// of a centered line (`CenteredLine::MiddlesShared`). `None` where they stay on one baseline.
pub(in crate::layout) fn shared_middles<T>(
    quirks: &Quirks,
    centered: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.centered_line {
        CenteredLine::OnBaseline => None,
        // quirk: CenteredLine::MiddlesShared (src/quirks.rs)
        CenteredLine::MiddlesShared => centered(),
    }
}

/// The face of a centered line of multiple spacing that `face` gives, on a target that rounds
/// the middle of such a line (`CenteredMultiple::MiddleRounded`). `None` where the line keeps
/// the baseline of its box.
pub(in crate::layout) fn rounded_middle<T>(
    quirks: &Quirks,
    face: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.centered_multiple {
        CenteredMultiple::OnBaseline => None,
        // quirk: CenteredMultiple::MiddleRounded (src/quirks.rs)
        CenteredMultiple::MiddleRounded => face(),
    }
}

/// The step of a tab leader's grid in whole dots, the leader character's device width that
/// `width` gives, on a target that steps a leader so (`LeaderSteps::DeviceWidths`). `None` where
/// the leader steps by its character's advance rounded to the target's leader step.
pub(in crate::layout) fn leader_device_width<T>(
    quirks: &Quirks,
    width: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.leader_steps {
        LeaderSteps::Advance => None,
        // quirk: LeaderSteps::DeviceWidths (src/quirks.rs)
        LeaderSteps::DeviceWidths => width(),
    }
}

/// The drawn places between which a tab leader fills its grid's cells, which `ends` gives, on
/// a target whose leaders follow the drawn text around the tab (`LeaderEnds::DrawnText`).
/// `None` where a leader fills the cells inside the tab's exact span.
pub(in crate::layout) fn drawn_leader_ends<T>(
    quirks: &Quirks,
    ends: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.leader_ends {
        LeaderEnds::ExactSpan => None,
        // quirk: LeaderEnds::DrawnText (src/quirks.rs)
        LeaderEnds::DrawnText => ends(),
    }
}

/// The departures from the equal share of a justified line's stretched spaces that
/// `departures` gives, where the target shares the free space by the spaces' widths first
/// (`StretchedSpaceShare::WidthFirst`). `None` where each space takes the same share.
pub(in crate::layout) fn width_first_share<T>(
    quirks: &Quirks,
    departures: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.stretched_space_share {
        StretchedSpaceShare::Equal => None,
        // quirk: StretchedSpaceShare::WidthFirst (src/quirks.rs)
        StretchedSpaceShare::WidthFirst => Some(departures()),
    }
}

/// Whether a justified line stretches and shrinks the no-break spaces of a document as plain
/// spaces, in a compatibility mode that `rules` give, where `east_asian_defaults` says that the
/// run defaults are the template's or name a font made for East Asian text
/// (`NoBreakSpaceShare::EastAsianDefaults`).
pub(in crate::layout) fn no_break_spaces_stretch(
    quirks: &Quirks,
    rules: ModeRules,
    east_asian_defaults: bool,
) -> bool {
    match quirks.no_break_space_share {
        NoBreakSpaceShare::None => false,
        // quirk: NoBreakSpaceShare::EastAsianDefaults (src/quirks.rs)
        NoBreakSpaceShare::EastAsianDefaults => {
            rules.may_stretch_no_break_spaces() && east_asian_defaults
        }
    }
}

/// The parts of the left edge of a later column of the page that `parts` gives, on a target
/// that takes the edge by its parts (`ColumnEdgeHalves::ColumnParts`). `None` where it takes
/// the whole edge.
pub(in crate::layout) fn column_edge_parts<T>(
    quirks: &Quirks,
    parts: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.column_edge_halves {
        ColumnEdgeHalves::WholeEdge => None,
        // quirk: ColumnEdgeHalves::ColumnParts (src/quirks.rs)
        ColumnEdgeHalves::ColumnParts => parts(),
    }
}

/// The side of a drawn check box between the middles of its strokes, from the side
/// `three_strokes` that leaves three strokes of room in its cell: one `dot` less on a target of
/// `CheckBoxSide::ThreeStrokesAndDot`.
pub(in crate::layout) fn check_box_side(
    quirks: &Quirks,
    three_strokes: Length,
    dot: Length,
) -> Length {
    match quirks.check_box_side {
        CheckBoxSide::ThreeStrokes => three_strokes,
        // quirk: CheckBoxSide::ThreeStrokesAndDot (src/quirks.rs)
        CheckBoxSide::ThreeStrokesAndDot => three_strokes - dot,
    }
}

/// How a vinculum takes whole dots of its thickness: a border box's line the nearest dot, and
/// the bar of a radical or of a bar structure as its target's `MathBarDots` says, the nearest
/// dot or the nearest 1/64 of a dot and then the nearest dot.
pub(in crate::layout) const fn vinculum_rounding(quirks: &Quirks, of: VinculumOf) -> LineRounding {
    match (of, quirks.math_bar_dots) {
        (VinculumOf::BorderBox, _)
        | (VinculumOf::Radical | VinculumOf::Bar, MathBarDots::Nearest) => LineRounding::Nearest,
        // quirk: MathBarDots::SixtyFourths (src/quirks.rs)
        (VinculumOf::Radical | VinculumOf::Bar, MathBarDots::SixtyFourths) => {
            LineRounding::SixtyFourths
        }
    }
}

/// Where a line of a right-to-left paragraph draws the square of a check box whose room starts
/// at `x` and is `width` wide: from the room's right end on a target of
/// `RightToLeftCheckBoxPlace::PastRoom`, and else from its left end, as in a left-to-right
/// paragraph.
pub(in crate::layout) fn right_to_left_check_box_x(
    quirks: &Quirks,
    x: Length,
    width: Length,
) -> Length {
    match quirks.right_to_left_check_box_place {
        RightToLeftCheckBoxPlace::InRoom => x,
        // quirk: RightToLeftCheckBoxPlace::PastRoom (src/quirks.rs)
        RightToLeftCheckBoxPlace::PastRoom => x + width,
    }
}

/// The document's setting `lines` for the lines that end in a soft line break, where the target
/// follows it (`SoftBreakLine::OptionFollowed`). `None` where it justifies such lines.
pub(in crate::layout) fn followed_soft_break_lines(
    quirks: &Quirks,
    lines: SoftBreakLines,
) -> Option<SoftBreakLines> {
    match quirks.soft_break_line {
        SoftBreakLine::Justified => None,
        // quirk: SoftBreakLine::OptionFollowed (src/quirks.rs)
        SoftBreakLine::OptionFollowed => Some(lines),
    }
}

/// How far an overfull line of a right-to-left paragraph moves across its room from the room's
/// left edge, when its spaces take none of its free space `free` (below zero): not at all
/// (`OverfullLineSide::LeftEdge`), or by `free`, so that it ends at the room's right edge
/// (`OverfullLineSide::StartSide`).
pub(in crate::layout) fn overfull_right_to_left_offset(quirks: &Quirks, free: Length) -> Length {
    match quirks.overfull_line_side {
        OverfullLineSide::LeftEdge => Length::ZERO,
        // quirk: OverfullLineSide::StartSide (src/quirks.rs)
        OverfullLineSide::StartSide => free,
    }
}

/// The VML rectangle `shape` with an anchor lock, on a target where such a rectangle takes the
/// room of its outline on its line (`VmlObjectSize::TakesAnchorStrokeRoom`, and
/// `TakesStrokeRoom`, under which every outlined shape does). `None` where it takes the room of
/// its style's size.
pub(in crate::layout) fn anchor_stroke_room<T>(quirks: &Quirks, shape: T) -> Option<T> {
    match quirks.vml_object_size {
        VmlObjectSize::TakesStyleSize => None,
        // quirk: VmlObjectSize::TakesAnchorStrokeRoom (src/quirks.rs)
        VmlObjectSize::TakesAnchorStrokeRoom | VmlObjectSize::TakesStrokeRoom => Some(shape),
    }
}

/// The area between the margins from which a floating drawing of a header, a footer or the
/// body counts on a page whose section has its margins at `margins` (with no footnotes) and
/// whose body takes `body`: the body's area where the target says so
/// (`StoryMarginArea::BodyArea`), else the section's margins.
pub(in crate::layout) fn story_margin_area(
    quirks: &Quirks,
    margins: BodyArea,
    body: BodyArea,
) -> BodyArea {
    match quirks.story_margin_area {
        StoryMarginArea::SectionMargins => margins,
        // quirk: StoryMarginArea::BodyArea (src/quirks.rs)
        StoryMarginArea::BodyArea => body,
    }
}

/// The ascent and the descent of a single line on a section's line grid of `pitch`, each
/// rounded to the device's dots on its own, from which the line takes its place in its steps,
/// and how the top of its steps and their height round to the device ([`GridTies`]), where the
/// target says so (`GridSingleLine::PartsRounded`). `None` where the line lies in the middle of
/// its steps from its own height and baseline.
pub(in crate::layout) fn grid_single_parts(
    quirks: &Quirks,
    device: &Device,
    (ascent, descent): (Length, Length),
    pitch: Length,
) -> Option<((Length, Length), GridTies)> {
    match quirks.grid_single_line {
        GridSingleLine::Middle => None,
        // quirk: GridSingleLine::PartsRounded (src/quirks.rs)
        GridSingleLine::PartsRounded => Some(grid_parts(quirks, device, (ascent, descent), pitch)),
    }
}

/// The ascent and the descent of a line of automatic spacing other than single spacing on a
/// section's line grid of `pitch`, each rounded to the device's dots on its own, and how the top
/// of its steps and their height round to the device, as [`grid_single_parts`] gives them for a
/// single line, where the target places such a line as a single line in its steps
/// (`GridMultipleLine::PartsRounded`) and its paragraph's space after does not follow it
/// (`spaced` false). `None` where its single line lies in the middle of its steps from its
/// exact ascent and descent.
pub(in crate::layout) fn grid_multiple_parts(
    quirks: &Quirks,
    device: &Device,
    (ascent, descent): (Length, Length),
    (pitch, spaced): (Length, bool),
) -> Option<((Length, Length), GridTies)> {
    match quirks.grid_multiple_line {
        GridMultipleLine::Middle => None,
        GridMultipleLine::PartsRounded if spaced => None,
        // quirk: GridMultipleLine::PartsRounded (src/quirks.rs)
        GridMultipleLine::PartsRounded => {
            Some(grid_parts(quirks, device, (ascent, descent), pitch))
        }
    }
}

/// How the top of a line's steps on a line grid and their height round to the device's dots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum GridTies {
    /// The top and the height each take the nearest dot of their exact places, a half as the
    /// rounding says, whatever rests the cursor carries.
    Pitch(Rounding),
    /// The height takes the nearest dot of its exact length, a half as the rounding says. Where
    /// the cursor has a twips rest, the top lies the dots of the line's own space before and its
    /// steps part below the dot of the line's box top, the place above that space, which takes
    /// the dot nearest to the sum that the device adds down the page there, a half down the
    /// page; where it has none, as the height.
    FixedPointSum(Rounding),
}

impl GridTies {
    /// How a place halfway between two dots rounds from the pitch.
    pub(in crate::layout) const fn pitch(self) -> Rounding {
        match self {
            Self::Pitch(pitch) | Self::FixedPointSum(pitch) => pitch,
        }
    }
}

/// The ascent and the descent of a line on a line grid of `pitch`, each rounded to the device's
/// dots, and how the top of its steps and their height round ([`GridTies`]): from the pitch, to
/// the nearest dot, a half down the page where the points in binary fixed point hold the pitch
/// exactly, else a half up, as from a pitch cut toward zero; and the top, where the target says
/// so (`GridStepsTop::FixedPointSum`), from the sum that the device adds down the page at the
/// top of the line's box, above its own space before, in a table cell with the move of the
/// cell's text for its vertical alignment.
fn grid_parts(
    quirks: &Quirks,
    device: &Device,
    (ascent, descent): (Length, Length),
    pitch: Length,
) -> ((Length, Length), GridTies) {
    let rounding = if in_fixed_points(pitch) {
        Rounding::HalfUp
    } else {
        Rounding::HalfDown
    };
    let ties = match quirks.grid_steps_top {
        GridStepsTop::PitchTies => GridTies::Pitch(rounding),
        // quirk: GridStepsTop::FixedPointSum (src/quirks.rs)
        GridStepsTop::FixedPointSum => GridTies::FixedPointSum(rounding),
    };
    ((device.snap(ascent), device.snap(descent)), ties)
}

/// The outlined inline VML shape `shape`, on a target where each outlined rectangle, oval and
/// rounded rectangle, with or without an anchor lock, takes the room of its outline across and
/// down on lines with or without text (`VmlObjectSize::TakesStrokeRoom`). `None` where only a
/// rectangle with an anchor lock on a line without text does, or no shape.
pub(in crate::layout) fn outline_stroke_room<T>(quirks: &Quirks, shape: T) -> Option<T> {
    match quirks.vml_object_size {
        VmlObjectSize::TakesStyleSize | VmlObjectSize::TakesAnchorStrokeRoom => None,
        // quirk: VmlObjectSize::TakesStrokeRoom (src/quirks.rs)
        VmlObjectSize::TakesStrokeRoom => Some(shape),
    }
}

/// The run's character style and direct properties for layout ([`Run::character_style`],
/// [`Run::direct_props`]): a computed field's value and a check box take the format of the
/// field's code run where the target says so (`ComputedFieldFormat::CodeRun`), and a page number
/// or page count drops its underline, strikethrough and highlight where it says so
/// (`ComputedFieldDecorations::Dropped`).
pub(crate) fn run_format<'r>(
    quirks: &Quirks,
    run: &'r Run,
) -> (Option<&'r str>, Cow<'r, RunProps>) {
    // quirk: ComputedFieldFormat::CodeRun (src/quirks.rs)
    let code_format = match quirks.computed_field_format {
        ComputedFieldFormat::ResultRun => false,
        ComputedFieldFormat::CodeRun => true,
    };
    // quirk: ComputedFieldDecorations::Dropped (src/quirks.rs)
    let page_decorations = match quirks.computed_field_decorations {
        ComputedFieldDecorations::Drawn => true,
        ComputedFieldDecorations::Dropped => false,
    };
    (
        run.character_style(code_format),
        run.direct_props(code_format, page_decorations),
    )
}

/// What the shape of a table takes from the target: how its first cell sets its grid, how wide
/// the columns of a table with cell spacing are, which room the line between two rows takes,
/// what a merged cell takes over its rows, and which borders its outer cells and its style
/// regions give. It keeps the target's quirks, and each method gives one decision.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct TableRules(Quirks);

/// Whether the line `line` comes before `other` where two cells meet under
/// `CellLineTies::Weight`: the line of the greater weight ([`Border::weight`]), whatever is
/// wider, and of two as heavy the darker color by [`darkness`]. Two lines that look the same
/// come in no order.
pub(in crate::layout) fn weighs_more(line: &Border, other: &Border) -> bool {
    let color = |border: &Border| std::cmp::Reverse(darkness(border.color.drawn()));
    (line.weight(), color(line)) > (other.weight(), color(other))
}

/// The order of the darkness of a line's color, darker first: red plus blue plus twice green,
/// then blue plus twice green, then green, the automatic color as black.
fn darkness(Rgb { r, g, b }: Rgb) -> (u16, u16, u8) {
    let (r, g16, b) = (u16::from(r), u16::from(g), u16::from(b));
    (r + b + 2 * g16, b + 2 * g16, g)
}

impl TableRules {
    /// The rules of the target whose resolved quirks are `quirks`.
    pub(in crate::layout) const fn of(quirks: &Quirks) -> Self {
        Self(*quirks)
    }

    /// Of two lines where two cells meet, `own` of the cell that lays out the line and `other` of
    /// the cell beside it, the line that the table draws: the wider one, or `own` of two of one
    /// width, or on a target that weighs their styles (`CellLineTies::Weight`), the one that
    /// comes first by [`weighs_more`].
    pub(in crate::layout) fn cell_line(self, own: Border, other: Border) -> Border {
        let other_first = match self.0.cell_line_ties {
            CellLineTies::OwnSide => other.width > own.width,
            // quirk: CellLineTies::Weight (src/quirks.rs)
            CellLineTies::Weight => weighs_more(&other, &own),
        };
        if other_first { other } else { own }
    }

    /// The cell spacing `spacing` of a table of fixed layout, where its columns take the widths
    /// of their cells with the spacing beside them (`SpacedColumns::CellWidths`). `None` where
    /// they keep the grid's widths.
    pub(in crate::layout) fn cell_width_spacing<T>(self, spacing: Option<T>) -> Option<T> {
        match self.0.spaced_columns {
            SpacedColumns::Grid => None,
            // quirk: SpacedColumns::CellWidths (src/quirks.rs)
            SpacedColumns::CellWidths => spacing,
        }
    }

    /// The table's own top and bottom lines, `lines`, with which each page's part of a table
    /// with cell spacing opens at a page's top and closes at a page's foot where the table goes
    /// on to another page, as a table of its own (`SpacedTableBreaks::AroundPagePart`); either
    /// is `None` where the table has no such line. `None` where the target draws the table's
    /// outline around the whole table only.
    pub(in crate::layout) fn page_part_lines(
        self,
        lines: (Option<Border>, Option<Border>),
    ) -> Option<(Option<Border>, Option<Border>)> {
        match self.0.spaced_table_breaks {
            SpacedTableBreaks::AroundTable => None,
            // quirk: SpacedTableBreaks::AroundPagePart (src/quirks.rs)
            SpacedTableBreaks::AroundPagePart => Some(lines),
        }
    }

    /// The margin of a left or right side of a cell that no cell, row, table or table style
    /// sets, where the target gives such a side the default margin and places the cell as one
    /// whose margins are set (`UnsetCellMargins::DefaultSides`). `None` where the side has no
    /// margin and the text starts after the cell's left line.
    pub(in crate::layout) fn unset_side_margin(self) -> Option<Length> {
        match self.0.unset_cell_margins {
            UnsetCellMargins::AfterLeftLine => None,
            // quirk: UnsetCellMargins::DefaultSides (src/quirks.rs)
            UnsetCellMargins::DefaultSides => Some(params::UNSET_SIDE_MARGIN),
        }
    }

    /// A table's first cell `cell`, with cell spacing (`spaced`) or without, where an explicit
    /// indent fixes the start of that cell's text: with spacing under
    /// `TableIndent::SpacedTextStart` only. `None` where the indent fixes the grid instead.
    pub(in crate::layout) fn fixed_text_start<T>(self, cell: T, spaced: bool) -> Option<T> {
        // quirk: TableIndent::SpacedTextStart (src/quirks.rs)
        self.0.table_indent.fixes_text_start(spaced).then_some(cell)
    }

    /// Half the first cell's left line in whole twips, `whole`, where an explicit indent fixes
    /// the first cell's text start and the target rounds that half up to a whole twip
    /// (`IndentLineRoom::UpToTwip`). `None` where it takes exactly half the line.
    pub(in crate::layout) fn whole_twip_line_half<T>(self, whole: impl FnOnce() -> T) -> Option<T> {
        match self.0.indent_line_room {
            IndentLineRoom::Exact => None,
            // quirk: IndentLineRoom::UpToTwip (src/quirks.rs)
            IndentLineRoom::UpToTwip => Some(whole()),
        }
    }

    /// The widths in whole twips of the percent columns of a table of automatic layout that also
    /// has other columns, in their order, whose preferred widths take `fiftieths` of a whole of
    /// `whole` each of the table's `table_twips`: each share rounded to the nearest twip, a half
    /// up, and where the target keeps the rounded total of the shares
    /// (`PercentCellRounding::SpreadFromFirst`), that total less the sum of the rounded shares
    /// given out one twip per column from the first.
    pub(in crate::layout) fn percent_twips(
        self,
        table_twips: i64,
        fiftieths: &[i64],
        whole: i64,
    ) -> Vec<i64> {
        let share = |part: i64| div_round(table_twips.saturating_mul(part), whole);
        let each: Vec<i64> = fiftieths.iter().map(|&part| share(part)).collect();
        match self.0.percent_cell_rounding {
            PercentCellRounding::EachCell => each,
            // quirk: PercentCellRounding::SpreadFromFirst (src/quirks.rs)
            PercentCellRounding::SpreadFromFirst => {
                let residual = share(fiftieths.iter().sum()) - each.iter().sum::<i64>();
                let count = i64::try_from(each.len()).unwrap_or(i64::MAX).max(1);
                let (rounds, rest) = (residual.abs() / count, residual.abs() % count);
                each.into_iter()
                    .zip(0_i64..)
                    .map(|(width, j)| width + residual.signum() * (rounds + i64::from(j < rest)))
                    .collect()
            }
        }
    }

    /// What `lines` gives from the cells of a right-to-left table, how far it lies from its place
    /// from the edge-aligned mode on, where the target places it by the lines of its first and
    /// last cell (`RightToLeftEdge::LeadingAndInside`): in the text at its leading edge, in by
    /// half the first cell's line at the leading edge plus half the last cell's line that the
    /// file calls left; floating at an offset, left by half the last cell's line alone. `None`
    /// where it lies by half the line between its first two cells, as a table from the left
    /// does.
    pub(in crate::layout) fn leading_and_inside<T>(self, lines: impl FnOnce() -> T) -> Option<T> {
        match self.0.right_to_left_edge {
            RightToLeftEdge::BetweenCells => None,
            // quirk: RightToLeftEdge::LeadingAndInside (src/quirks.rs)
            RightToLeftEdge::LeadingAndInside => Some(lines()),
        }
    }

    /// What `from_cells` gives from the bottom lines of every cell above a cell below several
    /// cells, the room of the line between the two rows or the parts in which it is drawn, where
    /// each cell above draws its own bottom line along its width (`RowLineRoom::CellsAbove`).
    /// `None` where the cell takes the line of the cell above its first grid column.
    pub(in crate::layout) fn cells_above<T>(self, from_cells: impl FnOnce() -> T) -> Option<T> {
        match self.0.row_line_room {
            RowLineRoom::FirstColumn => None,
            // quirk: RowLineRoom::CellsAbove (src/quirks.rs)
            RowLineRoom::CellsAbove => Some(from_cells()),
        }
    }

    /// The room `room` of the line above a cell that goes on with a merged cell, which its row
    /// takes where the target gives it the room of the undrawn line (`MergedTopRoom::UndrawnLine`).
    /// `None` where it takes no room.
    pub(in crate::layout) fn merged_top_room<T>(self, room: T) -> Option<T> {
        match self.0.merged_top_room {
            MergedTopRoom::NoRoom => None,
            // quirk: MergedTopRoom::UndrawnLine (src/quirks.rs)
            MergedTopRoom::UndrawnLine => Some(room),
        }
    }

    /// The lines that `sides` gives the own box of a cell in a table with cell spacing, where
    /// the target draws each side that the cell does not set with the table's inside line of
    /// that side's direction, at the table's edges as well (`SpacedBoxSides::InsideLines`).
    /// `None` where such a side at the table's edge takes the table's line of that side.
    pub(in crate::layout) fn inside_box_sides<T>(self, sides: impl FnOnce() -> T) -> Option<T> {
        match self.0.spaced_box_sides {
            SpacedBoxSides::TableLines => None,
            // quirk: SpacedBoxSides::InsideLines (src/quirks.rs)
            SpacedBoxSides::InsideLines => Some(sides()),
        }
    }

    /// The fill that `first` gives a cell that goes on with a merged cell, from the merged
    /// cell's first cell, where the target draws that fill over all its rows
    /// (`MergedCellFill::FirstCell`). `None` where each row draws its own.
    pub(in crate::layout) fn first_cell_fill<T>(self, first: impl FnOnce() -> T) -> Option<T> {
        match self.0.merged_cell_fill {
            MergedCellFill::EachRow => None,
            // quirk: MergedCellFill::FirstCell (src/quirks.rs)
            MergedCellFill::FirstCell => Some(first()),
        }
    }

    /// The fill of a cell whose own shading is `own` and to which its table style gives the
    /// fill `style`: the cell's own fill; else the style's, where only a fill of the cell's own
    /// replaces it (`CellShadingOverride::FillOnly`); else none, or white under a foreground of
    /// the shading's own, as the cell's shading without a fill gives
    /// (`CellShadingOverride::AnyShading`).
    pub(in crate::layout) fn cell_fill(
        self,
        own: Option<CellShading>,
        style: Option<Color>,
    ) -> Option<Color> {
        match (own, self.0.cell_shading_override) {
            (Some(CellShading::Fill(fill)), _) => Some(fill),
            (None, _) | (Some(_), CellShadingOverride::FillOnly) => style,
            // quirk: CellShadingOverride::AnyShading (src/quirks.rs)
            (Some(CellShading::NoFill), CellShadingOverride::AnyShading) => None,
            (Some(CellShading::AutomaticFill), CellShadingOverride::AnyShading) => {
                Some(Color::Rgb(WHITE))
            }
        }
    }

    /// Whether the cell is its row's first and last cell, which `ends` gives, where the row's
    /// end cells take the table's outer borders too (`RowEndBorders::RowEnds`). `None` where
    /// only the cells at the grid's edges take them.
    pub(in crate::layout) fn row_end_cells<T>(self, ends: impl FnOnce() -> T) -> Option<T> {
        match self.0.row_end_borders {
            RowEndBorders::GridEdges => None,
            // quirk: RowEndBorders::RowEnds (src/quirks.rs)
            RowEndBorders::RowEnds => Some(ends()),
        }
    }

    /// The sides that `blocks` gives a cell from a style region's borders, drawn around the
    /// region's block of cells, where the target draws them so (`StyleRegionBorders::Blocks`).
    /// `None` where each cell takes the region's borders.
    pub(in crate::layout) fn block_sides<T>(self, blocks: impl FnOnce() -> T) -> Option<T> {
        match self.0.style_region_borders {
            StyleRegionBorders::EachCell => None,
            // quirk: StyleRegionBorders::Blocks (src/quirks.rs)
            StyleRegionBorders::Blocks => Some(blocks()),
        }
    }

    /// The side `border` of a table or a cell as the table takes it, for its lines and for the
    /// room that it takes: with its line cut to whole twips before its lines and gaps are taken
    /// from it where the target holds a border's width in whole twips
    /// (`BorderWidthUnit::WholeTwips`), as it holds a paragraph border's, and with a side of a
    /// 3-D style as one line where the target draws it so (`ThreeDBorders::OneLine`).
    pub(in crate::layout) fn table_border(self, border: Border) -> Border {
        let border = match self.0.border_width_unit {
            BorderWidthUnit::EighthPoints => border,
            // quirk: BorderWidthUnit::WholeTwips (src/quirks.rs)
            BorderWidthUnit::WholeTwips => border.in_whole_twips(),
        };
        // quirk: ThreeDBorders::OneLine (src/quirks.rs)
        match self.0.three_d_borders {
            ThreeDBorders::OneLine => border.as_one_line(),
            ThreeDBorders::Bands => border,
        }
    }
}

/// The content `merges` of the merged cells that a row ends or keeps open, which the target
/// aligns in their part on the page (`SplitMergeAlign::PagePart`). `None` where it aligns them
/// in their whole cell.
pub(in crate::layout) fn page_part_merges<T>(quirks: &Quirks, merges: T) -> Option<T> {
    match quirks.split_merge_align {
        SplitMergeAlign::WholeCell => None,
        // quirk: SplitMergeAlign::PagePart (src/quirks.rs)
        SplitMergeAlign::PagePart => Some(merges),
    }
}

/// The cell margin that a row of an exact height adds to it, of a cell's `top` and `bottom`
/// margins (`ExactRowMargin`).
pub(in crate::layout) fn exact_row_margin<T>(quirks: &Quirks, (top, bottom): (T, T)) -> T {
    match quirks.exact_row_margin {
        // quirk: ExactRowMargin (src/quirks.rs)
        ExactRowMargin::AddsTopMargin => top,
        ExactRowMargin::AddsBottomMargin => bottom,
    }
}

/// What `above` gives a row below header rows that repeat, which takes the room of the line
/// between it and the last header row where the target says so (`RowBelowHeaders::LastHeader`).
/// `None` where it keeps the room of the row before it in the table.
pub(in crate::layout) fn last_header_above<T>(
    quirks: &Quirks,
    above: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.row_below_headers {
        RowBelowHeaders::RowBefore => None,
        // quirk: RowBelowHeaders::LastHeader (src/quirks.rs)
        RowBelowHeaders::LastHeader => Some(above()),
    }
}

/// What `page_top` gives the part of a split row on a later page below the header rows that
/// repeat there, which takes the room of the line of a row that starts a page where the target
/// says so (`SplitPartBelowHeaders::PageTop`). `None` where it keeps the room of the line between
/// it and the row before it, as a row that moves whole there does.
pub(in crate::layout) fn split_part_page_top<T>(
    quirks: &Quirks,
    page_top: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.split_part_below_headers {
        SplitPartBelowHeaders::RowBefore => None,
        // quirk: SplitPartBelowHeaders::PageTop (src/quirks.rs)
        SplitPartBelowHeaders::PageTop => Some(page_top()),
    }
}

/// The left and right x of a cell's fill that `inside` gives inside its side lines, where the
/// target fills a cell so (`CellFillSides::InsideLines`). `None` where it fills between the
/// grid lines.
pub(in crate::layout) fn fill_inside_lines<T>(
    quirks: &Quirks,
    inside: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.cell_fill_sides {
        CellFillSides::GridLines => None,
        // quirk: CellFillSides::InsideLines (src/quirks.rs)
        CellFillSides::InsideLines => Some(inside()),
    }
}

/// The second fills of a filled cell, one over each of its text lines, which `lines` gives,
/// where the target fills the cell again over each line after its own fill
/// (`CellLineFills::EachLine`). None where it fills the cell once.
pub(in crate::layout) fn cell_line_fills<T>(
    quirks: &Quirks,
    lines: impl FnOnce() -> Vec<T>,
) -> Vec<T> {
    match quirks.cell_line_fills {
        CellLineFills::CellOnly => Vec::new(),
        // quirk: CellLineFills::EachLine (src/quirks.rs)
        CellLineFills::EachLine => lines(),
    }
}

/// A cell fill's top or bottom at `place`: moved to the nearest device dot by `snap` where the
/// target puts it there (`CellFillRows::WholeDots`), else the place itself.
pub(in crate::layout) fn fill_row_edge(
    quirks: &Quirks,
    place: Length,
    snap: impl FnOnce(Length) -> Length,
) -> Length {
    match quirks.cell_fill_rows {
        CellFillRows::Exact => place,
        // quirk: CellFillRows::WholeDots (src/quirks.rs)
        CellFillRows::WholeDots => snap(place),
    }
}

/// The top and the bottom of the band of a filled cell's top margin, for a cell that continues
/// a merged region from the row above (`merged_above`) on the same page (`joined_above`) or
/// not: `below_margin`, from the content's top down by the margin, for a cell that continues no
/// region, or, where the target paints it from the cell's top line
/// (`CellTopBand::FromLineEdge`), `from_line`, from the line's drawn lower edge, for each cell
/// that has a top line of its own, also one that continues a region at the top of a page, and
/// else `below_margin` for a cell that joins no cell above. `None` where the target paints no
/// band.
pub(in crate::layout) fn top_band_rows(
    quirks: &Quirks,
    (merged_above, joined_above): (bool, bool),
    below_margin: impl FnOnce() -> Option<(Length, Length)>,
    from_line: impl FnOnce() -> Option<(Length, Length)>,
) -> Option<(Length, Length)> {
    match quirks.cell_top_band {
        CellTopBand::BelowMargin => (!merged_above).then(below_margin).flatten(),
        // quirk: CellTopBand::FromLineEdge (src/quirks.rs)
        CellTopBand::FromLineEdge if joined_above => None,
        CellTopBand::FromLineEdge => match from_line() {
            Some((top, bottom)) => (top < bottom).then_some((top, bottom)),
            None => below_margin(),
        },
    }
}

/// The open merged cell `open` whose lines move from its aligned top, each by its own place,
/// where the target moves them so (`MergedCellLines::FromAlignedTop`). `None` where they move
/// as one block.
pub(in crate::layout) fn lines_from_aligned_top<T>(quirks: &Quirks, open: T) -> Option<T> {
    match quirks.merged_cell_lines {
        MergedCellLines::MovedAsBlock => None,
        // quirk: MergedCellLines::FromAlignedTop (src/quirks.rs)
        MergedCellLines::FromAlignedTop => Some(open),
    }
}

/// The list `list` of a cell's last paragraph whose automatic space after stays at the cell's
/// end, where the target keeps it (`CellEndListSpace::Kept`). `None` where it drops it.
pub(in crate::layout) fn kept_list_space<T>(quirks: &Quirks, list: Option<T>) -> Option<T> {
    match quirks.cell_end_list_space {
        CellEndListSpace::Dropped => None,
        // quirk: CellEndListSpace::Kept (src/quirks.rs)
        CellEndListSpace::Kept => list,
    }
}

/// Whether a row of a nested table fits by its minimum height, which `fits` gives, where such
/// a row moves whole when its minimum does not fit, as a row of the body does
/// (`NestedRowMinimum::MovesWhole`). `None` where it splits wherever it stands.
pub(in crate::layout) fn whole_nested_rows<T>(
    quirks: &Quirks,
    fits: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.nested_row_minimum {
        NestedRowMinimum::Splits => None,
        // quirk: NestedRowMinimum::MovesWhole (src/quirks.rs)
        NestedRowMinimum::MovesWhole => Some(fits()),
    }
}

/// How far below the top of the line that closes a part of a table in a cell, whose room is
/// `room`, the cell's part that a page ends there ends: that room, where the line is drawn as at
/// the foot of a page of the body (`NestedPartFoot::BelowLine`). `None` where the cell's part
/// ends at the top of the bottom lines of the inner table's last row on the page.
pub(in crate::layout) fn nested_part_foot(quirks: &Quirks, room: Length) -> Option<Length> {
    match quirks.nested_part_foot {
        NestedPartFoot::OnLine => None,
        // quirk: NestedPartFoot::BelowLine (src/quirks.rs)
        NestedPartFoot::BelowLine => Some(room),
    }
}

/// What lies above a row of a table in a cell, or a later part of such a row that splits, that
/// starts the cell's part on a later page: `start`, the lines of a row that starts a page, where
/// the target draws them there (`NestedPartTop::TableTop`). `None` where the row meets the row
/// before it.
pub(in crate::layout) fn nested_part_top<T>(
    quirks: &Quirks,
    start: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.nested_part_top {
        NestedPartTop::RowBefore => None,
        // quirk: NestedPartTop::TableTop (src/quirks.rs)
        NestedPartTop::TableTop => Some(start()),
    }
}

/// How far the content of a merged cell that a row carries to the next page moves there, for
/// its exact move `exact`: that move, or that move rounded to the device's dots
/// (`CarriedMergeMove::ToDot`).
pub(in crate::layout) fn carried_merge_move(
    quirks: &Quirks,
    device: &Device,
    exact: Length,
) -> Length {
    match quirks.carried_merge_move {
        CarriedMergeMove::Exact => exact,
        // quirk: CarriedMergeMove::ToDot (src/quirks.rs)
        CarriedMergeMove::ToDot => device.snap(exact),
    }
}

/// How far a floating table placed at an offset across lies left of that offset: one twip
/// under `FloatingTableLeft::TwipLeft`, else none.
pub(in crate::layout) fn floating_table_shift_left(quirks: &Quirks) -> Length {
    match quirks.floating_table_left {
        // quirk: FloatingTableLeft::TwipLeft (src/quirks.rs)
        FloatingTableLeft::TwipLeft => Length::from_units(Length::UNITS_PER_TWIP),
        FloatingTableLeft::AtOffset => Length::ZERO,
    }
}

/// How far a floating table placed from `anchor` at an offset down lies above that offset: one
/// twip from the page or the margin under `FloatingTableTop::TwipHigher`, else none.
pub(in crate::layout) fn floating_table_rise(quirks: &Quirks, anchor: Anchor) -> Length {
    match (quirks.floating_table_top, anchor) {
        // quirk: FloatingTableTop::TwipHigher (src/quirks.rs)
        (FloatingTableTop::TwipHigher, Anchor::Page | Anchor::Margin) => {
            Length::from_units(Length::UNITS_PER_TWIP)
        }
        _ => Length::ZERO,
    }
}

/// Whether a floating table breaks across pages, which `breaks` gives from where it stands, on
/// a target whose floating tables break so (`FloatingTableBreaks::AcrossPages`). `None` where
/// they stay whole.
pub(in crate::layout) fn floating_breaks<T>(
    quirks: &Quirks,
    breaks: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.floating_table_breaks {
        FloatingTableBreaks::Whole => None,
        // quirk: FloatingTableBreaks::AcrossPages (src/quirks.rs)
        FloatingTableBreaks::AcrossPages => Some(breaks()),
    }
}

/// The top of a floating table of the body placed from the page or the margin at `top`, whose
/// rows break across pages: on a target that keeps on the page the part of the table that its
/// page holds when its rows are laid out from its place in the flow
/// (`FloatingBreakTop::FlowPartOnPage`), the higher of `top` and `kept`, which gives where that
/// part ends at the page's bottom edge; else `top`.
pub(in crate::layout) fn floating_break_top(
    quirks: &Quirks,
    top: Length,
    kept: impl FnOnce() -> Length,
) -> Length {
    match quirks.floating_break_top {
        FloatingBreakTop::AtOffset => top,
        // quirk: FloatingBreakTop::FlowPartOnPage (src/quirks.rs)
        FloatingBreakTop::FlowPartOnPage => top.min(kept()),
    }
}

/// The fit room of a line ([`super::line::height::LineBox::fit_room`]), which `room` measures,
/// on a target whose paragraphs take room below their last line for the faces of their lines'
/// fit (`FitRoomPlace::BelowParagraph`); else none.
pub(in crate::layout) fn fit_room(quirks: &Quirks, room: impl FnOnce() -> Length) -> Length {
    match quirks.fit_room_place {
        FitRoomPlace::Ignored => Length::ZERO,
        // quirk: FitRoomPlace::BelowParagraph (src/quirks.rs)
        FitRoomPlace::BelowParagraph => room(),
    }
}

/// The left edge of a floating drawing anchored in a table cell, `width` wide, that its place
/// puts at `x`: where the target keeps a drawing that wraps text inside its cell
/// (`CellDrawingBounds::InsideCell`) and the drawing `wraps`, moved inside the cell's `sides`,
/// the inner edges of its side lines, its left edge winning when it is wider than the cell;
/// else `x`.
pub(in crate::layout) fn cell_drawing_left(
    quirks: &Quirks,
    (x, width): (Length, Length),
    (sides, wraps): ((Length, Length), bool),
) -> Length {
    match quirks.cell_drawing_bounds {
        // quirk: CellDrawingBounds::InsideCell (src/quirks.rs)
        CellDrawingBounds::InsideCell if wraps => x.min(sides.1 - width).max(sides.0),
        CellDrawingBounds::Unbounded | CellDrawingBounds::InsideCell => x,
    }
}

/// The top of a floating drawing anchored in a table cell that its place puts at `y`: where
/// the target keeps a drawing that wraps text inside its cell
/// (`CellDrawingBounds::InsideCell`) and the drawing `wraps`, not above the cell's text top
/// `cell_top`; else `y`.
pub(in crate::layout) fn cell_drawing_top(
    quirks: &Quirks,
    y: Length,
    (cell_top, wraps): (Length, bool),
) -> Length {
    match quirks.cell_drawing_bounds {
        // quirk: CellDrawingBounds::InsideCell (src/quirks.rs)
        CellDrawingBounds::InsideCell if wraps => y.max(cell_top),
        CellDrawingBounds::Unbounded | CellDrawingBounds::InsideCell => y,
    }
}

/// Whether a floating drawing anchored in a table cell and aligned down from the margins lies
/// at the cell's text top whatever its alignment (`CellDrawingBounds::InsideCell`), rather
/// than aligned in the area of the margins.
pub(in crate::layout) const fn aligns_at_cell_top(quirks: &Quirks) -> bool {
    match quirks.cell_drawing_bounds {
        CellDrawingBounds::Unbounded => false,
        // quirk: CellDrawingBounds::InsideCell (src/quirks.rs)
        CellDrawingBounds::InsideCell => true,
    }
}

/// The cells `cells` whose content the target clips inside their lines
/// (`CellClip::InsideLines`). `None` where it draws their content unclipped.
pub(in crate::layout) fn clipped_cells<T>(quirks: &Quirks, cells: T) -> Option<T> {
    match quirks.cell_clip {
        CellClip::Unclipped => None,
        // quirk: CellClip::InsideLines (src/quirks.rs)
        CellClip::InsideLines => Some(cells),
    }
}

/// Whether the target nests the lines of two sides of a page border of several lines where they
/// meet, so that each line turns the corner (`PageBorderCorners::Nested`); else each side's lines
/// run through the corner square.
pub(in crate::layout) fn nested_page_corners(quirks: &Quirks) -> bool {
    match quirks.page_border_corners {
        PageBorderCorners::Crossed => false,
        // quirk: PageBorderCorners::Nested (src/quirks.rs)
        PageBorderCorners::Nested => true,
    }
}

/// The dashes `dash` of a page border's side, which the target draws in pieces where it draws
/// the sides of the dash styles as their dashes, with the part of each end that lies in the band
/// of the side that it meets as a piece of its own (`PageBorderDashes::CornerPieces`). `None`
/// where it draws them solid, as it may those of `dashSmallGap` ([`small_gap_dash`]).
pub(in crate::layout) fn page_border_dash(
    quirks: &Quirks,
    dash: Option<DashStyle>,
) -> Option<DashStyle> {
    match quirks.page_border_dashes {
        PageBorderDashes::DrawsSolid => None,
        // quirk: PageBorderDashes::CornerPieces (src/quirks.rs)
        PageBorderDashes::CornerPieces => small_gap_dash(quirks, dash),
    }
}

/// Whether the target paints each gap between the lines of a page border's side white and draws
/// the side's parts from its outer edge in (`PageBorderGaps::White`); else the gaps stay empty.
pub(in crate::layout) fn white_page_border_gaps(quirks: &Quirks) -> bool {
    match quirks.page_border_gaps {
        PageBorderGaps::Empty => false,
        // quirk: PageBorderGaps::White (src/quirks.rs)
        PageBorderGaps::White => true,
    }
}

/// Whether the side lines of a paragraph's box run through the paragraph's own space where it
/// draws no top or no bottom line (`BoxSideReach::Spacing`).
pub(in crate::layout) fn box_sides_take_spacing(quirks: &Quirks) -> bool {
    match quirks.box_side_reach {
        BoxSideReach::Lines => false,
        // quirk: BoxSideReach::Spacing (src/quirks.rs)
        BoxSideReach::Spacing => true,
    }
}

/// Whether no cell clip cuts the border lines of a cell's paragraph
/// (`CellParagraphBorders::Whole`).
pub(in crate::layout) fn whole_cell_paragraph_borders(quirks: &Quirks) -> bool {
    match quirks.cell_paragraph_borders {
        CellParagraphBorders::Clipped => false,
        // quirk: CellParagraphBorders::Whole (src/quirks.rs)
        CellParagraphBorders::Whole => true,
    }
}

/// Whether the shading of a paragraph with a left border and no right border passes over the
/// border's space and lies as in a body paragraph without side borders
/// (`LeftBorderFill::PastIndent`).
pub(in crate::layout) fn left_border_fill_past_indent(quirks: &Quirks) -> bool {
    match quirks.left_border_fill {
        LeftBorderFill::ToBorder => false,
        // quirk: LeftBorderFill::PastIndent (src/quirks.rs)
        LeftBorderFill::PastIndent => true,
    }
}

/// Whether the target shows a page border's side of `wave`, `doubleWave` or `dashDotStroked` as
/// its waves or its strokes (`WaveBorders::Waves`), so that a side whose masks the caller does
/// not give is drawn so.
pub(in crate::layout) fn page_border_waves(quirks: &Quirks) -> bool {
    match quirks.wave_borders {
        WaveBorders::OneLine => false,
        // quirk: WaveBorders::Waves (src/quirks.rs)
        WaveBorders::Waves => true,
    }
}

/// The gaps that a distributed line (`w:jc="distribute"`) widens in a document of `settings`: those
/// of `DistributedGaps::KernedTextJoined` in a paragraph that spaces East Asian letters from
/// digits and from Latin letters as `spaces` says, which keep kerned text together from the mode
/// whose spaces share by width, unless the document balances its spaces.
pub(in crate::layout) fn distributed_gaps(
    quirks: &Quirks,
    settings: &Settings,
    spaces: (bool, bool),
) -> GapSpreadMode {
    match quirks.distributed_gaps {
        DistributedGaps::EveryPiece => GapSpreadMode::AllInner,
        // quirk: DistributedGaps::KernedTextJoined (src/quirks.rs)
        DistributedGaps::KernedTextJoined => {
            let joins = settings.mode_rules.shares_stretched_spaces_by_quirk()
                && settings.full_width_spacing != crate::styles::FullWidthSpacing::Twice;
            GapSpreadMode::Characters {
                kerned: joins.then_some(spaces),
            }
        }
    }
}

/// The dashes `dash` of a paragraph border's line, which the target draws where it draws the
/// lines of a dash style as their dashes, a side line in its pieces at the box's corners
/// (`ParagraphBorderDashes::BoxPieces`), and those of `dashSmallGap` where it draws that style
/// so ([`small_gap_dash`]). `None` where it draws them solid.
pub(in crate::layout) fn paragraph_dash(
    quirks: &Quirks,
    dash: Option<DashStyle>,
) -> Option<DashStyle> {
    // A wave's style is there only where the target draws it (`WaveBorders::Waves`).
    if dash.is_some_and(|dash| !dash.breaks_line()) {
        return dash;
    }
    match quirks.paragraph_border_dashes {
        ParagraphBorderDashes::DrawsSolid => None,
        // quirk: ParagraphBorderDashes::BoxPieces (src/quirks.rs)
        ParagraphBorderDashes::BoxPieces => small_gap_dash(quirks, dash),
    }
}

/// The dashes `dash` of a border line, without those of `dashSmallGap` where the target draws
/// that style solid (`SmallGapBorders::DrawsSolid`); where it draws them as dashes fixed to the
/// page (`SmallGapBorders::PageDashes`), `dash` itself.
pub(in crate::layout) fn small_gap_dash(
    quirks: &Quirks,
    dash: Option<DashStyle>,
) -> Option<DashStyle> {
    match quirks.small_gap_borders {
        SmallGapBorders::DrawsSolid => dash.filter(|dash| *dash != DashStyle::SmallGap),
        // quirk: SmallGapBorders::PageDashes (src/quirks.rs)
        SmallGapBorders::PageDashes => dash,
    }
}

/// The frame that `frame` makes of a paragraph whose side lines and shading the target draws on
/// each part of it that a page or a column holds, a part before the last from its top down to
/// the bottom of its last line of text (`ParagraphPartFrames::EachPart`). `None` where it draws
/// them on the paragraph's last part only.
pub(in crate::layout) fn part_frame<T>(quirks: &Quirks, frame: impl FnOnce() -> T) -> Option<T> {
    match quirks.paragraph_part_frames {
        ParagraphPartFrames::LastPart => None,
        // quirk: ParagraphPartFrames::EachPart (src/quirks.rs)
        ParagraphPartFrames::EachPart => Some(frame()),
    }
}

/// The dashes `dash` of a table's border line, which the target draws where it draws the lines
/// of a dash style as their dashes (`BorderDashes::DashesCellPieces`), and those of
/// `dashSmallGap` where it draws that style so ([`small_gap_dash`]). `None` where it draws them
/// solid.
pub(in crate::layout) fn table_dash(quirks: &Quirks, dash: Option<DashStyle>) -> Option<DashStyle> {
    // A wave's style is there only where the target draws it (`WaveBorders::Waves`).
    if dash.is_some_and(|dash| !dash.breaks_line()) {
        return dash;
    }
    match quirks.border_dashes {
        BorderDashes::DrawsSolid => None,
        // quirk: BorderDashes::DashesCellPieces (src/quirks.rs)
        BorderDashes::DashesCellPieces => small_gap_dash(quirks, dash),
    }
}

/// The cuts `cuts` of a table's dashed lines across where they pass from one cell to the next
/// with no line down between them, which the target makes so that the dashes start again in
/// each cell (`BorderDashes::DashesCellPieces`). `None` where it draws the lines solid.
pub(in crate::layout) fn cell_dash_cuts<T>(quirks: &Quirks, cuts: T) -> Option<T> {
    match quirks.border_dashes {
        BorderDashes::DrawsSolid => None,
        // quirk: BorderDashes::DashesCellPieces (src/quirks.rs)
        BorderDashes::DashesCellPieces => Some(cuts),
    }
}

/// How much further left the pieces of a dashed line below a table's last row start, where no
/// line down meets them, and the squares at its passes, than on the lines between rows
/// (`ClosingDashStart::Early`, [`params::CLOSING_DASH_LEAD`]); `None` where they start alike.
pub(in crate::layout) fn closing_dash_lead(quirks: &Quirks) -> Option<Length> {
    match quirks.closing_dash_start {
        ClosingDashStart::AtLine => None,
        // quirk: ClosingDashStart::Early (src/quirks.rs)
        ClosingDashStart::Early => Some(params::CLOSING_DASH_LEAD),
    }
}

/// The limit `later` of the later parts of a cell that splits over pages, which the target
/// applies once the cell has a later part (`LaterPartWidows::Applied`). `None` where it ignores
/// it.
pub(in crate::layout) fn later_part_limit<T>(quirks: &Quirks, later: T) -> Option<T> {
    match quirks.later_part_widows {
        LaterPartWidows::Ignored => None,
        // quirk: LaterPartWidows::Applied (src/quirks.rs)
        LaterPartWidows::Applied => Some(later),
    }
}

/// The edges `part` of a part of a row that splits between pages, which the target fills as
/// a whole row (`SplitRowFills::EachPart`). `None` where it leaves the parts unfilled.
pub(in crate::layout) fn split_part_fills<T>(quirks: &Quirks, part: T) -> Option<T> {
    match quirks.split_row_fills {
        SplitRowFills::Unfilled => None,
        // quirk: SplitRowFills::EachPart (src/quirks.rs)
        SplitRowFills::EachPart => Some(part),
    }
}

/// The index of the cell of a row, or of a part of a row that splits, before whose content
/// the fills of the row's cell `cell` lie (`CellPaintOrder`): its own, where the target paints
/// each cell's fill and then its content in turn, or the first cell's, where it paints the
/// fills of the whole row first.
pub(in crate::layout) const fn cell_fills_entry(quirks: &Quirks, cell: usize) -> usize {
    match quirks.cell_paint_order {
        CellPaintOrder::RowFillsFirst => 0,
        // quirk: CellPaintOrder::EachCellInTurn (src/quirks.rs)
        CellPaintOrder::EachCellInTurn => cell,
    }
}

/// Whether the target cuts the line below a page's last row and the lines of each part of a
/// row that splits at their junctions, as a whole row's lines are (`PagePartJunctions::Cut`);
/// else it draws them whole.
pub(in crate::layout) fn page_part_junctions(quirks: &Quirks) -> bool {
    match quirks.page_part_junctions {
        PagePartJunctions::Whole => false,
        // quirk: PagePartJunctions::Cut (src/quirks.rs)
        PagePartJunctions::Cut => true,
    }
}

/// Whether each single side line of a cell's own box in a table whose cell spacing is zero
/// keeps its dot width and puts its inner edge the cell's margin, in whole dots, outside the
/// content's edge on the dots (`CellBoxLines::InnerEdges`); else each edge of the box goes
/// toward the inside of the box.
pub(in crate::layout) fn cell_box_inner_edges(quirks: &Quirks) -> bool {
    match quirks.cell_box_lines {
        CellBoxLines::Inward => false,
        // quirk: CellBoxLines::InnerEdges (src/quirks.rs)
        CellBoxLines::InnerEdges => true,
    }
}

/// Whether a table with cell spacing paints, beside each row, the line above the table or its
/// part and its left and right lines from the row's top down to the row's text top before the
/// lines of the row's cells, and the rest of its own lines after them
/// (`SpacedOutlineOrder::RowTopFirst`); else all of its own lines come after the cells' lines.
pub(in crate::layout) fn spaced_outline_top_first(quirks: &Quirks) -> bool {
    match quirks.spaced_outline_order {
        SpacedOutlineOrder::AfterCells => false,
        // quirk: SpacedOutlineOrder::RowTopFirst (src/quirks.rs)
        SpacedOutlineOrder::RowTopFirst => true,
    }
}

/// Whether the own box of a cell in a table with cell spacing is painted in pieces with a square
/// at each corner, so that the top and bottom lines' color shows there
/// (`SpacedBoxPieces::CornerSquares`); else each of its lines is painted whole, the side lines
/// last.
pub(in crate::layout) fn spaced_box_corner_squares(quirks: &Quirks) -> bool {
    match quirks.spaced_box_pieces {
        SpacedBoxPieces::WholeLines => false,
        // quirk: SpacedBoxPieces::CornerSquares (src/quirks.rs)
        SpacedBoxPieces::CornerSquares => true,
    }
}

/// Whether a table with cell spacing draws the sides of a line of the style `inset` or `outset`
/// in two shades, its own outline as the line's style says and each cell's own box the reverse
/// (`DepthShades::SpacedTables`); else every side in the line's color.
pub(in crate::layout) fn depth_shades(quirks: &Quirks) -> bool {
    match quirks.depth_shades {
        DepthShades::OneColor => false,
        // quirk: DepthShades::SpacedTables (src/quirks.rs)
        DepthShades::SpacedTables => true,
    }
}

/// Whether a table with cell spacing paints its own lines in pieces with a square at each corner
/// of its outline, so that the line above's or below's color shows there
/// (`SpacedOutlinePieces::CornerSquares`); else each of its lines is painted whole.
pub(in crate::layout) fn spaced_outline_corner_squares(quirks: &Quirks) -> bool {
    match quirks.spaced_outline_pieces {
        SpacedOutlinePieces::WholeLines => false,
        // quirk: SpacedOutlinePieces::CornerSquares (src/quirks.rs)
        SpacedOutlinePieces::CornerSquares => true,
    }
}

/// What `cut` gives an inline picture to show nothing outside of, on a target that cuts such a
/// picture (`InlinePictureClip::LineBox`): the box of its line, or the text area of the text box
/// or the frame that holds its line. `None` where the picture shows whole.
pub(in crate::layout) fn inline_picture_cut<T>(
    quirks: &Quirks,
    cut: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.inline_picture_clip {
        InlinePictureClip::Unknown => None,
        // quirk: InlinePictureClip::LineBox (src/quirks.rs)
        InlinePictureClip::LineBox => cut(),
    }
}

/// Whether a chart paints the line of its area after the rest of the chart
/// (`ChartAreaLine::Last`); else the line follows the area's fill.
pub(in crate::layout) fn chart_area_line_last(quirks: &Quirks) -> bool {
    match quirks.chart_area_line {
        ChartAreaLine::WithFill => false,
        // quirk: ChartAreaLine::Last (src/quirks.rs)
        ChartAreaLine::Last => true,
    }
}

/// Whether an inline chart outside a text box, a frame and a table cell shows nothing above or
/// below the box of its line, the box that cuts an inline picture
/// (`InlineChartClip::LineBox`); else it shows whole.
pub(in crate::layout) fn inline_chart_cut(quirks: &Quirks) -> bool {
    match quirks.inline_chart_clip {
        InlineChartClip::Whole => false,
        // quirk: InlineChartClip::LineBox (src/quirks.rs)
        InlineChartClip::LineBox => true,
    }
}

/// Half-dot (`+0.06 pt` at 600 DPI) offset added to legacy VML metafile (`Emf`/`Wmf`) form
/// placements under `VmlPictureRoom::NaturalScale`, else zero.
pub(in crate::layout) fn vml_metafile_shift(quirks: &Quirks, half_dot: Length) -> Length {
    match quirks.vml_picture_room {
        VmlPictureRoom::AsWritten => Length::ZERO,
        // quirk: VmlPictureRoom::NaturalScale (src/quirks.rs)
        VmlPictureRoom::NaturalScale => half_dot,
    }
}

/// The line around a picture that `line` gives, on a target that draws it wholly outside the
/// picture's box (`PictureLinePlace::Outside`). `None` where the picture has no line.
pub(in crate::layout) fn picture_line<T>(
    quirks: &Quirks,
    line: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.picture_line_place {
        PictureLinePlace::Undrawn => None,
        // quirk: PictureLinePlace::Outside (src/quirks.rs)
        PictureLinePlace::Outside => line(),
    }
}

/// Resolves the `FrameSpan` used for EMF playback (including an EMF embedded inside a WMF via
/// `META_ESCAPE_ENHANCED_METAFILE` / `WMFC`).
fn emf_span(quirks: &Quirks, from_vml: bool) -> f_office_emf::FrameSpan {
    match quirks.emf_frame_span {
        EmfFrameSpan::Frame => f_office_emf::FrameSpan::Frame,
        // quirk: EmfFrameSpan::InclusivePlainDrawingMl (src/quirks.rs)
        EmfFrameSpan::InclusivePlainDrawingMl => {
            if from_vml {
                f_office_emf::FrameSpan::WholePixels
            } else {
                f_office_emf::FrameSpan::InclusivePlain
            }
        }
    }
}

/// Plays an EMF picture into `frame` using the target's `EmfFrameSpan` rule: under
/// `EmfFrameSpan::InclusivePlainDrawingMl`, DrawingML EMF pictures holding plain GDI records
/// without text, palette creation or realization, or an `EMF+` dual comment map `rclFrame`
/// plus one reference-device pixel on both axes; in VML pictures and all other EMF pictures, a
/// box of the frame's span and one pixel holds the span on its nearest whole number of pixels,
/// a half rounded down, and one, except for GDI records that stand in for `EMF+` records that
/// draw, which keep the span alone.
pub(in crate::layout) fn play_emf(
    quirks: &Quirks,
    from_vml: bool,
    bytes: &[u8],
    frame: f_office_emf::Frame,
) -> Option<f_office_emf::Warned<Vec<f_office_emf::Drawing>>> {
    crate::metafile::play_emf(bytes, frame, emf_span(quirks, from_vml))
}

/// Plays a WMF picture into `frame`, passing the target's `EmfFrameSpan` rule for any embedded
/// `WMFC` EMF stream carried in `META_ESCAPE_ENHANCED_METAFILE`. Under
/// `WmfForm::ScreenForm`, the window of a VML picture's file fills its share of the frame
/// on `screen` ([`screen_form_share`]), unless the file's only drawing is one bitmap over its
/// whole window, which fills the frame; the window of a DrawingML picture's file fills its
/// own share ([`own_size_share`]), also when its only drawing is one bitmap.
pub(in crate::layout) fn play_wmf(
    quirks: &Quirks,
    screen: Option<crate::configuration::ScreenPixels>,
    from_vml: bool,
    bytes: &[u8],
    frame: f_office_emf::Frame,
) -> Option<f_office_emf::Warned<Vec<f_office_emf::Drawing>>> {
    let span = emf_span(quirks, from_vml);
    let whole = f_office_emf::WindowShare::WHOLE;
    let share = match quirks.wmf_form {
        WmfForm::WholeBox => None,
        // quirk: WmfForm::ScreenForm (src/quirks.rs)
        WmfForm::ScreenForm => screen.and_then(|screen| {
            if from_vml {
                screen_form_share(screen, bytes)
            } else {
                own_size_share(screen, bytes)
            }
        }),
    };
    let Some(share) = share else {
        return crate::metafile::play_wmf(bytes, frame, span, whole);
    };
    let played = crate::metafile::play_wmf(bytes, frame, span, share)?;
    if !from_vml {
        return Some(played);
    }
    if let [f_office_emf::Drawing::Item(f_office_paint::Item::Image(_))] = played.value.as_slice() {
        // One bitmap over the whole window: the target draws it as an image over the whole frame,
        // which the file played over the whole frame shows.
        let over_frame = crate::metafile::play_wmf(bytes, frame, span, whole)?;
        let near = |first: Length, second: Length| {
            first - second <= Length::from_units(1) && second - first <= Length::from_units(1)
        };
        if let [f_office_emf::Drawing::Item(f_office_paint::Item::Image(image))] =
            over_frame.value.as_slice()
            && image.turn.is_none()
            && image.clip.is_none()
            && near(image.x, frame.x)
            && near(image.y, frame.y)
            && near(image.width, frame.width)
            && near(image.height, frame.height)
        {
            return Some(over_frame);
        }
    }
    Some(played)
}

/// The share of a picture's box, across and down, that the window of a WMF file with a
/// placeable header fills on `screen` under `WmfForm::ScreenForm`. On each side, the file's
/// own size is held in whole steps of `WMF_SIZE_STEPS_PER_MILLIMETER`, rounded down; that size
/// in pixels of the screen, rounded to the nearest whole pixel, is what the window fills, and
/// the size itself fills the box. A file without a placeable header, or a side of less than half
/// a pixel, has none.
fn screen_form_share(
    screen: crate::configuration::ScreenPixels,
    file: &[u8],
) -> Option<f_office_emf::WindowShare> {
    use f_office_units::scale::{TENTHS_OF_MM_PER_INCH, TENTHS_OF_MM_PER_MM};
    let size = f_office_emf::placeable_size(file)?;
    let steps_per_inch = u64::try_from(TENTHS_OF_MM_PER_INCH).ok()?
        * params::WMF_SIZE_STEPS_PER_MILLIMETER
        / u64::try_from(TENTHS_OF_MM_PER_MM).ok()?;
    let share_of =
        |units: u32, (pixels, millimeters): (std::num::NonZeroU32, std::num::NonZeroU32)| {
            let held = u64::from(units) * steps_per_inch / u64::from(size.units_per_inch);
            let pixels = u64::from(pixels.get());
            let screen_steps = u64::from(millimeters.get()) * params::WMF_SIZE_STEPS_PER_MILLIMETER;
            // The held size in pixels, held * pixels / screen_steps, to the nearest whole pixel; the
            // share is that whole number over the held size in pixels.
            let whole = (2 * held * pixels + screen_steps) / (2 * screen_steps);
            (whole * screen_steps, held * pixels)
        };
    let [across, down] = screen.sides();
    f_office_emf::WindowShare::new(share_of(size.across, across), share_of(size.down, down))
}

/// The share of a picture's box, across and down, that the window of the WMF file of a DrawingML
/// picture fills on `screen` under `WmfForm::ScreenForm`, and where the window starts. On each
/// side, the file's own size, its placeable header's bounding box over its units an inch, is n
/// pixels of the screen; the window fills n rounded to the nearest whole pixel, a half up, while
/// the n pixels fill the box. The box starts at the bounding box's origin held in whole steps of
/// `WMF_SIZE_STEPS_PER_MILLIMETER`, rounded to the nearest, a half down, and the window at the
/// origin's exact place on the screen rounded to the nearest whole pixel, a half up, so that the
/// window starts the difference of the two right of or below the box's corner, unless the file
/// creates a palette, whose window starts at the box's corner. A file without a placeable header,
/// or a side of less than half a pixel, has none.
fn own_size_share(
    screen: crate::configuration::ScreenPixels,
    file: &[u8],
) -> Option<f_office_emf::WindowShare> {
    use f_office_units::scale::{TENTHS_OF_MM_PER_INCH, TENTHS_OF_MM_PER_MM};
    let size = f_office_emf::placeable_size(file)?;
    let tenths_per_inch = u64::try_from(TENTHS_OF_MM_PER_INCH).ok()?;
    let tenths_per_mm = u64::try_from(TENTHS_OF_MM_PER_MM).ok()?;
    let steps_per_inch = tenths_per_inch * params::WMF_SIZE_STEPS_PER_MILLIMETER / tenths_per_mm;
    let window_on =
        |units: u32,
         origin: i16,
         (pixels, millimeters): (std::num::NonZeroU32, std::num::NonZeroU32)| {
            let pixels = u64::from(pixels.get());
            // The own size in pixels is own / span: the size in tenths of a millimeter times the
            // screen's pixels, over the screen's tenths of a millimeter.
            let own = u64::from(units) * tenths_per_inch * pixels;
            let span =
                u64::from(size.units_per_inch) * tenths_per_mm * u64::from(millimeters.get());
            let whole = (2 * own + span) / (2 * span);
            // The origin's exact place in pixels, origin * tenths_per_inch * pixels / span, to the
            // nearest whole pixel, a half up.
            let span_signed = i64::try_from(span).ok()?;
            let exact = i64::from(origin) * i64::try_from(tenths_per_inch * pixels).ok()?;
            let start = (2 * exact + span_signed).div_euclid(2 * span_signed);
            // The origin held in steps, origin * steps_per_inch / units_per_inch, to the nearest
            // whole step, a half down.
            let units_per_inch = i64::from(size.units_per_inch);
            let held = -(units_per_inch
                - 2 * i64::from(origin) * i64::try_from(steps_per_inch).ok()?)
            .div_euclid(2 * units_per_inch);
            // The window's start in pixels from the box's corner, over the screen's steps, and as a
            // share of the box's n pixels.
            let screen_steps = u64::from(millimeters.get()) * params::WMF_SIZE_STEPS_PER_MILLIMETER;
            let moved =
                start * i64::try_from(screen_steps).ok()? - held * i64::try_from(pixels).ok()?;
            Some((
                (whole * span, own),
                (moved * span_signed, screen_steps * own),
            ))
        };
    let [across, down] = screen.sides();
    let (extent_across, start_across) = window_on(size.across, size.left, across)?;
    let (extent_down, start_down) = window_on(size.down, size.top, down)?;
    let share = f_office_emf::WindowShare::new(extent_across, extent_down)?;
    if f_office_emf::creates_palette(file) {
        // A file that creates a palette starts its window at the box's corner.
        return Some(share);
    }
    share.starting_at(start_across, start_down)
}

/// The distance from the reference point of a line of metafile text aligned at its top down to
/// its baseline: `font_units`, the face's ascent in font units at the em on the page
/// (`MetafileTopAscent::FontUnits`), or `logical_pixels`, its pixel ascent at the font's size
/// in whole logical units times the logical unit (`MetafileTopAscent::LogicalPixels`), where
/// the font has an em height and the face pixel heights at that size.
pub(in crate::layout) fn metafile_top_ascent(
    quirks: &Quirks,
    font_units: impl FnOnce() -> i64,
    logical_pixels: impl FnOnce() -> Option<i64>,
) -> i64 {
    match quirks.metafile_top_ascent {
        MetafileTopAscent::FontUnits => font_units(),
        // quirk: MetafileTopAscent::LogicalPixels (src/quirks.rs)
        MetafileTopAscent::LogicalPixels => logical_pixels().unwrap_or_else(font_units),
    }
}

/// The top above the baseline (below 0 under it) and the thickness, both in whole dots of
/// `device`, of the single underline of a run of a face of `size`, which is made for East Asian
/// text when `east_asian` holds. `post` gives them from the face's `post` underline, which
/// every face takes but an East Asian one on a target with `EastAsianUnderline::PixelDescent`.
/// That face's line lies a share of its pixel depth below the baseline, from
/// `pixel_descent`, its depth below the baseline in whole pixels at a size in pixels per em,
/// and is a part of the size thick in whole twips, to the nearest dot. A size beyond the
/// pixel sizes takes `post`.
pub(in crate::layout) fn single_underline(
    quirks: &Quirks,
    device: &Device,
    (size, east_asian): (Length, bool),
    post: impl FnOnce() -> (Length, Length),
    pixel_descent: impl FnOnce(u16) -> Option<i64>,
) -> (Length, Length) {
    if !east_asian || quirks.east_asian_underline == EastAsianUnderline::PostTable {
        return post();
    }
    // quirk: EastAsianUnderline::PixelDescent (src/quirks.rs)
    let pels = u16::try_from(device.count(size, Rounding::HalfUp)).ok();
    let Some(descent) = pels.and_then(pixel_descent) else {
        return post();
    };
    let (share, parts) = params::EAST_ASIAN_UNDERLINE_DESCENT_SHARE;
    let below =
        f_office_units::div_round(descent * share, parts) + params::EAST_ASIAN_UNDERLINE_DROP;
    let twip = Length::UNITS_PER_TWIP;
    let twips =
        f_office_units::div_round(size.units(), params::EAST_ASIAN_UNDERLINE_SIZE_PARTS * twip);
    let thickness = Length::from_units(twips * twip);
    (
        -device.dots(below),
        device.line_thickness(thickness, LineRounding::Nearest),
    )
}

/// The rule that places the plot area of the drawn chart `chart` on the target, or `None` where
/// the target does not draw it ([`PlotRules::rule`]).
pub(in crate::layout) fn chart_plot_rule(quirks: &Quirks, chart: &Columns) -> Option<PlotRule> {
    // quirk: ChartPlotArea (src/quirks.rs)
    PlotRules::of(quirks).rule(chart).ok()
}

/// The value axis and the plot area of a chart whose plot area comes from its labels' lines,
/// from `fitted`, the axis of its values and its plot area: on a target whose automatic axis
/// takes as many units as the labels' lines leave room for (`ChartAxisRoom::LabelLines`),
/// those that `roomed` gives for `fitted`, and `fitted` elsewhere.
pub(in crate::layout) fn chart_axis_room<T>(
    quirks: &Quirks,
    fitted: T,
    roomed: impl FnOnce(T) -> Option<T>,
) -> Option<T> {
    match quirks.chart_axis_room {
        ChartAxisRoom::Values => Some(fitted),
        // quirk: ChartAxisRoom::LabelLines (src/quirks.rs)
        ChartAxisRoom::LabelLines => roomed(fitted),
    }
}

/// How a target strokes the outline `outline` of a pie's slice, whose line resolves against
/// `theme`: under `ChartSliceOutline::RoundJoins`, a single line of one solid color, with no
/// dash, a width above 0 and a round join or none, is stroked in its paint
/// ([`translucent_paint`]) at its width with round joins; every other outline is left out, and so
/// is every outline under `Unknown`. A slice without an outline has no stroke.
pub(in crate::layout) fn slice_stroke(
    quirks: &Quirks,
    outline: Option<&SliceOutline>,
    theme: &ShapeTheme,
) -> SliceStroke {
    let Some(outline) = outline else {
        return SliceStroke::None;
    };
    match quirks.chart_slice_outline {
        ChartSliceOutline::Unknown => SliceStroke::LeftOut,
        // quirk: ChartSliceOutline::RoundJoins (src/quirks.rs)
        ChartSliceOutline::RoundJoins => {
            let round = matches!(outline.join, LineJoin::Unwritten | LineJoin::Round);
            let single = outline.look.compound == CompoundLine::Single;
            match outline.look.line(theme) {
                Some((rgb, alpha, width))
                    if round
                        && single
                        && outline.solid_fill
                        && !outline.dashed
                        && width > Length::ZERO =>
                {
                    SliceStroke::Round {
                        paint: translucent_paint(quirks, (rgb, alpha)),
                        width,
                    }
                }
                _ => SliceStroke::LeftOut,
            }
        }
    }
}

/// How a pie's slice is outlined ([`slice_stroke`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SliceStroke {
    /// The slice has no outline.
    None,
    /// Stroked along the slice's edge in `paint`, `width` wide, with round joins.
    Round {
        /// The line's paint.
        paint: SolidPaint,
        /// The line's width.
        width: Length,
    },
    /// The slice has an outline that the target does not draw.
    LeftOut,
}

/// The values that the chart `chart` shows: under `ChartDisplayUnits::Divided`, a chart whose
/// value axis writes display units shows the values of each series divided by the unit of the
/// axis that it stands on ([`Columns::in_display_units`]); under `Unknown`, and where a quotient
/// leaves the range of a decimal, it shows its whole values, and the units are left out. A chart
/// without display units shows its values.
pub(in crate::layout) fn chart_units(quirks: &Quirks, chart: &Columns) -> ChartUnits {
    if !chart.writes_display_units() {
        return ChartUnits::Whole;
    }
    match quirks.chart_display_units {
        ChartDisplayUnits::Unknown => ChartUnits::LeftOut,
        // quirk: ChartDisplayUnits::Divided (src/quirks.rs)
        ChartDisplayUnits::Divided => chart
            .in_display_units()
            .map_or(ChartUnits::LeftOut, |divided| {
                ChartUnits::Divided(Box::new(divided))
            }),
    }
}

/// Whether the items of the chart `shown`, laid out in the display units of its value axes,
/// hold the label of each unit that it shows: under `ChartUnitLabel::TopOfAxis`, enables
/// drawing every supported display unit label ([`Columns::unit_label`] on the primary left value
/// axis and [`crate::chart::SecondaryValueAxis::unit_label`] on a secondary right value axis, alone or beside
/// an axis title) on an automatic plot area ([`Columns::label_units_at_top`]); under `Unknown`,
/// and in every other form, the labels are left out. A chart that shows no label holds every one.
pub(in crate::layout) fn chart_unit_label(quirks: &Quirks, shown: &mut Columns) -> bool {
    if !shown.shows_unit_label() {
        return true;
    }
    match quirks.chart_unit_label {
        ChartUnitLabel::Unknown => false,
        // quirk: ChartUnitLabel::TopOfAxis (src/quirks.rs)
        ChartUnitLabel::TopOfAxis => shown.label_units_at_top(),
    }
}

/// The widest line of the text of a data label whose left and right insets together are `sides`,
/// in a chart frame `frame_width` wide: under `ChartLabelWrap::FifthOfFrame`, a fifth
/// ([`params::CHART_LABEL_WRAP_PARTS`]) of the frame's width less `sides`; under `Unknown`,
/// none, and the label breaks only where its text holds a line break.
pub(in crate::layout) fn chart_label_wrap(
    quirks: &Quirks,
    frame_width: Length,
    sides: Length,
) -> Option<Length> {
    match quirks.chart_label_wrap {
        ChartLabelWrap::Unknown => None,
        // quirk: ChartLabelWrap::FifthOfFrame (src/quirks.rs)
        ChartLabelWrap::FifthOfFrame => {
            Some(frame_width.div_toward_zero(params::CHART_LABEL_WRAP_PARTS) - sides)
        }
    }
}

/// The values that a chart shows ([`chart_units`]).
#[derive(Debug, PartialEq, Eq)]
pub(in crate::layout) enum ChartUnits {
    /// Its values: the chart writes no display units.
    Whole,
    /// The same chart with its values in the display units of its value axes.
    Divided(Box<Columns>),
    /// Its whole values, although it writes display units, which the target does not draw.
    LeftOut,
}

/// Whether a chart of lines or of scatter points paints the line of its axis across the bottom
/// before its series' lines and markers (`ChartAxisOrder::BeforeLines`), rather than after
/// them as a column chart does.
pub(in crate::layout) const fn chart_axis_before_lines(quirks: &Quirks) -> bool {
    match quirks.chart_axis_order {
        ChartAxisOrder::Unknown => false,
        // quirk: ChartAxisOrder::BeforeLines (src/quirks.rs)
        ChartAxisOrder::BeforeLines => true,
    }
}

/// Whether a line chart's series lines show only inside the clip of a scatter chart's series
/// lines (`ChartLineClip::PlotArea`), rather than unclipped.
pub(in crate::layout) const fn chart_line_clip(quirks: &Quirks) -> bool {
    match quirks.chart_line_clip {
        ChartLineClip::Unknown => false,
        // quirk: ChartLineClip::PlotArea (src/quirks.rs)
        ChartLineClip::PlotArea => true,
    }
}

/// The data labels that show a drawn clustered column chart's values, which `drawn` places at the
/// outer end of their bars, on a target that draws them (`ChartDataLabels::OuterEnd`); `None`
/// where the target leaves them out, and the chart is drawn without them, with a warning.
pub(in crate::layout) fn chart_data_labels<T>(
    quirks: &Quirks,
    drawn: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.chart_data_labels {
        ChartDataLabels::LeftOut => None,
        // quirk: ChartDataLabels::OuterEnd (src/quirks.rs)
        ChartDataLabels::OuterEnd => drawn(),
    }
}

/// Whether a drawing placed down from its line (`from_line`, which is evaluated only there)
/// waits for that line, where the target counts it from the line's top
/// (`FromLine::LineTop`). `None` where it counts from the paragraph's top.
pub(in crate::layout) fn line_top_drawing<T>(
    quirks: &Quirks,
    from_line: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.from_line {
        // quirk: FromLine::LineTop (src/quirks.rs)
        FromLine::LineTop => Some(from_line()),
        FromLine::ParagraphTop => None,
    }
}

/// The height of a drawing of `height` that the band of its wrap takes below the drawing's top:
/// all of it, or the whole twips of it (`BandHeight::WholeTwips`).
pub(in crate::layout) fn band_height(quirks: &Quirks, height: Length) -> Length {
    match quirks.band_height {
        BandHeight::Exact => height,
        // quirk: BandHeight::WholeTwips (src/quirks.rs)
        BandHeight::WholeTwips => height.toward_zero_whole(Length::UNITS_PER_TWIP),
    }
}

/// The wrap polygon `polygon` of a drawing beside which a line without room goes down in steps
/// of its height, where the target steps it (`BlockedLines::LineSteps`). `None` where the line
/// goes below the drawing's box.
pub(in crate::layout) fn stepped_lines<T>(quirks: &Quirks, polygon: T) -> Option<T> {
    match quirks.blocked_lines {
        BlockedLines::BelowBox => None,
        // quirk: BlockedLines::LineSteps (src/quirks.rs)
        BlockedLines::LineSteps => Some(polygon),
    }
}

/// The outline `outline` of a tight or through wrap's polygon that is not a rectangle, which a
/// line meets on its band where the target follows it (`PolygonWrap::Outline`). `None` where
/// the line meets the polygon's bounds.
pub(in crate::layout) fn wrap_outline<T>(quirks: &Quirks, outline: T) -> Option<T> {
    match quirks.polygon_wrap {
        PolygonWrap::Bounds => None,
        // quirk: PolygonWrap::Outline (src/quirks.rs)
        PolygonWrap::Outline => Some(outline),
    }
}

/// The height of the band down from a line's top over which it meets wraps beside which text
/// flows: its height `height`, or under automatic multiple spacing above single spacing its
/// single line `single` where the target tests that (`LineWrapBand::SingleLine`).
pub(in crate::layout) fn line_wrap_band(
    quirks: &Quirks,
    (height, single): (Length, Length),
) -> Length {
    match quirks.line_wrap_band {
        LineWrapBand::WholeLine => height,
        // quirk: LineWrapBand::SingleLine (src/quirks.rs)
        LineWrapBand::SingleLine => single.min(height),
    }
}

/// The grid in half-EMUs on which the drawing's width and height, cut toward zero, and the
/// corners of a tight or through wrap's polygon, toward zero from their shares of them, lie: none
/// where the corners lie at their exact shares, or the twip where the target puts them on whole
/// twips (`PolygonPlace::TwipCorners`).
pub(in crate::layout) const fn polygon_grid(quirks: &Quirks) -> Option<i64> {
    match quirks.polygon_place {
        PolygonPlace::Exact => None,
        // quirk: PolygonPlace::TwipCorners (src/quirks.rs)
        PolygonPlace::TwipCorners => Some(Length::UNITS_PER_TWIP),
    }
}

/// How far a line without room beside a tight or through wrap goes down from its own top in
/// steps of `step`, when the wrap's bottom lies `room` below that top: the least whole number of
/// steps that reaches the bottom, or that passes it where a step on the bottom still meets the
/// wrap (`StepEnd::PastBottom`).
pub(in crate::layout) fn step_end(quirks: &Quirks, room: Length, step: Length) -> Length {
    match quirks.step_end {
        StepEnd::AtBottom => room.up_to_whole(step.units()),
        // quirk: StepEnd::PastBottom (src/quirks.rs)
        StepEnd::PastBottom => (room + Length::from_units(1)).up_to_whole(step.units()),
    }
}

/// Whether a paragraph forecasts its widow break again from a line where a drawing beside it
/// breaks the rest of its lines again (`WidowForecast::AsWrapped`); otherwise the forecast of
/// the paragraph's start, from the lines at the column's whole width, stays.
pub(in crate::layout) fn widows_as_wrapped(quirks: &Quirks) -> bool {
    match quirks.widow_forecast {
        WidowForecast::WholeWidth => false,
        // quirk: WidowForecast::AsWrapped (src/quirks.rs)
        WidowForecast::AsWrapped => true,
    }
}

/// The text `text` of a text box, cut inside its outline by `cut` where the target cuts it
/// (`TextBoxClip::InsideOutline`), and as it is where the text overflows.
pub(in crate::layout) fn outline_clip<T>(quirks: &Quirks, text: T, cut: impl FnOnce(T) -> T) -> T {
    match quirks.text_box_clip {
        // quirk: TextBoxClip::InsideOutline (src/quirks.rs)
        TextBoxClip::InsideOutline => cut(text),
        TextBoxClip::Overflow => text,
    }
}

/// The section `section` of a text box's text, without its columns where the target lays out a
/// box's text in one column (`TextBoxColumns::OneColumn`).
pub(in crate::layout) fn text_box_section(
    quirks: &Quirks,
    mut section: crate::body::Section,
) -> crate::body::Section {
    // quirk: TextBoxColumns::OneColumn (src/quirks.rs)
    if quirks.text_box_columns == TextBoxColumns::OneColumn {
        section.columns = crate::body::Columns::default();
    }
    section
}

/// How a target lays out SmartArt shape text (`dsp:txBody`) with automatic line spacing below or
/// above single spacing.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct SmartArtSpacing {
    full_descent: bool,
}

impl SmartArtSpacing {
    /// Reads the target's SmartArt line-spacing rule from `quirks`.
    pub(in crate::layout) fn of(quirks: &Quirks) -> Self {
        let full_descent = match quirks.smartart_low_spacing {
            // quirk: SmartArtLowSpacing::ScaledAscent (src/quirks.rs)
            SmartArtLowSpacing::ScaledAscent => false,
            // quirk: SmartArtLowSpacing::FullDescent (src/quirks.rs)
            SmartArtLowSpacing::FullDescent => true,
        };
        Self { full_descent }
    }

    /// The baseline offset below its top of a SmartArt line with automatic spacing below single
    /// spacing: `height - descent` under `FullDescent`, or `baseline` under `ScaledAscent`.
    pub(in crate::layout) fn low_baseline(
        self,
        (height, descent): (Length, Length),
        baseline: Length,
    ) -> Length {
        if self.full_descent {
            height - descent
        } else {
            baseline
        }
    }

    /// The baseline offset below its top of a SmartArt line with automatic spacing above single
    /// spacing under `FullDescent`:
    /// `min(ascent, part/whole * single) + part/whole * (height - single)` for
    /// [`params::SMARTART_TALL_BASELINE_SHARE`], or `None` under `ScaledAscent`.
    pub(in crate::layout) fn tall_baseline(
        self,
        (ascent, descent, height): (Length, Length, Length),
    ) -> Option<Length> {
        if !self.full_descent {
            return None;
        }
        let (part, whole) = params::SMARTART_TALL_BASELINE_SHARE;
        let single = ascent + descent;
        let base = ascent.min(Length::from_units(single.units() * part / whole));
        let extra = Length::from_units((height - single).units() * part / whole);
        Some(base + extra)
    }

    /// Where a SmartArt shape's text ends: at the bottom of its last line's text
    /// (`top + unrounded_baseline + descent`) when that line has automatic spacing above single
    /// spacing under `FullDescent`, or `fallback` otherwise.
    pub(in crate::layout) fn text_end(
        self,
        last: Option<&super::PlacedLine>,
        fallback: Length,
    ) -> Length {
        if self.full_descent
            && let Some(last) = last
            && matches!(
                last.spacing,
                crate::props::LineSpacing::Auto(n) if n > f_office_units::scale::LINE
            )
        {
            last.top + last.unrounded_baseline + last.descent
        } else {
            fallback
        }
    }
}

/// How far the last line of a DrawingML text box's text moves down from the place of its spacing,
/// from `lines`, the records of the box's lines, and the box's exact top `box_top`, its `height`
/// and its bottom inset `bottom`: none under `BoxLastLine::Spaced`, and under
/// `BoxLastLine::RoomBelow` the [`room_below_drop`] of the lines above the box's text bottom,
/// which runs to the box's text top ([`box_text_top`]) with the height cut to whole twips, less
/// the bottom inset.
pub(in crate::layout) fn box_last_line_drop(
    quirks: &Quirks,
    device: &Device,
    lines: &[super::PlacedLine],
    (box_top, height, bottom): (Length, Length, Length),
) -> Length {
    match quirks.box_last_line {
        BoxLastLine::Spaced => Length::ZERO,
        // quirk: BoxLastLine::RoomBelow (src/quirks.rs)
        BoxLastLine::RoomBelow => {
            let text_bottom = box_text_top(quirks, box_top)
                + height.down_to_whole(Length::UNITS_PER_TWIP)
                - bottom;
            room_below_drop(device, lines, text_bottom, Room::Exact)
        }
    }
}

/// How far the last line of a frame with a height moves down from the place of its spacing,
/// from `lines`, the records of the frame's lines, and `height_bottom`, the frame's top plus its
/// height `w:h`, exact or at least, or `None` for a frame without a height: none under
/// `FrameLastLine::Spaced` or for such a frame, and under `FrameLastLine::RoomOnDots` the
/// [`room_below_drop`] of the lines above that bottom on the dots: none where they reach below
/// it, and no move down where less than a dot of room lies below the line on the dots.
pub(in crate::layout) fn frame_last_line_drop(
    quirks: &Quirks,
    device: &Device,
    lines: &[super::PlacedLine],
    height_bottom: Option<Length>,
) -> Length {
    match (quirks.frame_last_line, height_bottom) {
        // quirk: FrameLastLine::RoomOnDots (src/quirks.rs)
        (FrameLastLine::RoomOnDots, Some(bottom)) => {
            room_below_drop(device, lines, bottom, Room::OnDots)
        }
        _ => Length::ZERO,
    }
}

/// How far the last of `lines`, the records of the lines of a box of text that ends at
/// `text_bottom`, moves down from the place of its spacing by the room below it: none unless
/// every line lies outside tables, in single spacing ([`takes_single`]) without space before or
/// after, the last line is of the form [`super::BaselineForm::SingleTop`] or
/// [`super::BaselineForm::SingleBottom`] and room lies below it. The last line then sits below
/// its rounded top (the exact top rounded to the nearest dot) by the larger of its exact ascent,
/// rounded, and its bottom less its rounded descent: its bottom lies the rounded sum of its exact
/// height and the room below it less that room rounded below its top. Under [`Room::OnDots`],
/// a line moves down only where the room on the dots is at least a dot too.
fn room_below_drop(
    device: &Device,
    lines: &[super::PlacedLine],
    text_bottom: Length,
    counted: Room,
) -> Length {
    let Some(line) = lines.last() else {
        return Length::ZERO;
    };
    let single = line.ascent + line.descent;
    let room = text_bottom - (line.top + single);
    let single_spaced = |line: &super::PlacedLine| {
        line.area == super::LineArea::OutsideTables
            && takes_single(line.spacing, line.ascent + line.descent)
            && line.before == Length::ZERO
            && line.after == Length::ZERO
    };
    if !lines.iter().all(single_spaced) || room < Length::ZERO {
        return Length::ZERO;
    }
    // Where the spacing puts the baseline below the line's rounded top, and the line's bottom on
    // the dots.
    let (spaced, dots_bottom) = match line.baseline_form {
        super::BaselineForm::SingleTop => (
            device.rounded_down_baseline((line.ascent, line.descent), single, false),
            device.snap(line.top) + device.snap(single),
        ),
        super::BaselineForm::SingleBottom => (
            line.top + line.baseline - device.snap(line.top),
            device.snap(line.top + single),
        ),
        _ => return Length::ZERO,
    };
    let line_bottom = device.snap(single + room) - device.snap(room);
    let offset = device
        .snap(line.ascent)
        .max(line_bottom - device.snap(line.descent));
    let drop = offset - spaced;
    if counted == Room::OnDots && device.snap(text_bottom) - dots_bottom < device.dots(1) {
        return drop.min(Length::ZERO);
    }
    drop
}

/// Which room below a last line [`room_below_drop`] asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Room {
    /// Room below the line's exact bottom.
    Exact,
    /// Room below the line's exact bottom, and at least a dot between the line's bottom on the
    /// dots and the bottom of the box of text rounded to the nearest dot for a line that the
    /// room moves down.
    OnDots,
}

/// Whether a line of the spacing `spacing` whose single height is `single` is a single line:
/// one whole line of automatic spacing, or at-least spacing whose minimum is at most `single`,
/// which leaves the line its single height.
fn takes_single(spacing: LineSpacing, single: Length) -> bool {
    match spacing {
        LineSpacing::AtLeast(minimum) => minimum <= single,
        _ => spacing == LineSpacing::SINGLE,
    }
}

/// How far inside the left and right edges of a DrawingML text box its text keeps its side
/// insets, from `half_outline`, the exact half of the outline's width: that half rounded to the
/// nearest whole twip (exact half twips rounding down) under `BoxOutlineLeft::WholeTwipsHalf`.
pub(in crate::layout) fn box_outline_left(quirks: &Quirks, half_outline: Length) -> Length {
    match quirks.box_outline_left {
        // quirk: BoxOutlineLeft::WholeTwipsHalf (src/quirks.rs)
        BoxOutlineLeft::WholeTwipsHalf => nearest_twip_half_down(half_outline),
        BoxOutlineLeft::ExactHalf => half_outline,
    }
}

/// The share of an area of the page, in thousandths of a percent, that a drawing's place or
/// size takes from the share `share` that its file gives: the share as written under
/// `AreaShare::AsWritten`, or that share cut toward zero to whole tenths of a percent under
/// `AreaShare::WholeTenths`.
pub(in crate::layout) fn area_share(quirks: &Quirks, share: i64) -> i64 {
    match quirks.area_share {
        AreaShare::AsWritten => share,
        // quirk: AreaShare::WholeTenths (src/quirks.rs)
        AreaShare::WholeTenths => share - share % params::AREA_SHARE_STEP,
    }
}

/// Whether a floating drawing that is aligned across and placed down by an offset, in a
/// compatibility mode below 15, lies the top of its effect extent below the offset's place: only
/// a VML shape with an active shadow (`vml_shadow`) under `AlignedEffectTop::VmlShadows`, and
/// every drawing under `AlignedEffectTop::AllDrawings`.
pub(in crate::layout) const fn aligned_effect_top(quirks: &Quirks, vml_shadow: bool) -> bool {
    match quirks.aligned_effect_top {
        AlignedEffectTop::VmlShadows => vml_shadow,
        // quirk: AlignedEffectTop::AllDrawings (src/quirks.rs)
        AlignedEffectTop::AllDrawings => true,
    }
}

/// The extents around a floating VML drawing of the written `width` and `height` that an
/// alignment aligns together with it, from its effect extents `effect`: those extents under
/// `VmlAlignedBox::Side`, or under `VmlAlignedBox::PixelBox` the right and the bottom extents
/// grown, where they are smaller, to the room from the width and the height to the drawing's
/// pixel box: each in the nearest whole pixel of `VML_ALIGNED_PIXELS_PER_INCH`, a half up, when
/// that is larger. The drawing stays at the box's left and top.
pub(in crate::layout) fn vml_aligned_extents(
    quirks: &Quirks,
    effect: Edges<Length>,
    (width, height): (Length, Length),
) -> Edges<Length> {
    match quirks.vml_aligned_box {
        VmlAlignedBox::Side => effect,
        // quirk: VmlAlignedBox::PixelBox (src/quirks.rs)
        VmlAlignedBox::PixelBox => {
            let pixel = Length::UNITS_PER_INCH / params::VML_ALIGNED_PIXELS_PER_INCH;
            let room = |side: Length| (side.nearest_whole(pixel) - side).max(Length::ZERO);
            Edges {
                right: effect.right.max(room(width)),
                bottom: effect.bottom.max(room(height)),
                ..effect
            }
        }
    }
}

/// The width or the height of a drawing from `part`, the part of an area of the page that its
/// share takes: that part under `ShareSize::Exact`, or the nearest whole twip to it under
/// `ShareSize::NearestTwip`.
pub(in crate::layout) fn share_size(quirks: &Quirks, part: Length) -> Length {
    match quirks.share_size {
        ShareSize::Exact => part,
        // quirk: ShareSize::NearestTwip (src/quirks.rs)
        ShareSize::NearestTwip => part.nearest_whole(Length::UNITS_PER_TWIP),
    }
}

/// `half_outline` rounded to the nearest whole twip, an exact half twip down; none for no
/// outline.
fn nearest_twip_half_down(half_outline: Length) -> Length {
    if half_outline <= Length::ZERO {
        Length::ZERO
    } else {
        Length::from_units(half_outline.units() + Length::UNITS_PER_TWIP / 2 - 1)
            .down_to_whole(Length::UNITS_PER_TWIP)
    }
}

/// The top that the text of a DrawingML text box counts its top inset from, from the box's
/// exact top `box_top`: that top rounded to the nearest whole twip under
/// `BoxTextTop::NearestTwipTop`.
pub(in crate::layout) fn box_text_top(quirks: &Quirks, box_top: Length) -> Length {
    match quirks.box_text_top {
        // quirk: BoxTextTop::NearestTwipTop (src/quirks.rs)
        BoxTextTop::NearestTwipTop => box_top.nearest_whole(Length::UNITS_PER_TWIP),
        BoxTextTop::ExactTop => box_top,
    }
}

/// How far below the top edge of a DrawingML text box's outline its text keeps its top inset,
/// from `half_outline`, the exact half of the outline's width: that half rounded to the nearest
/// whole twip (an exact half twip down), as at the left edge, under
/// `BoxTextTop::NearestTwipTop`.
pub(in crate::layout) fn box_outline_top(quirks: &Quirks, half_outline: Length) -> Length {
    match quirks.box_text_top {
        // quirk: BoxTextTop::NearestTwipTop (src/quirks.rs)
        BoxTextTop::NearestTwipTop => nearest_twip_half_down(half_outline),
        BoxTextTop::ExactTop => half_outline,
    }
}

/// The insets of a VML text box's text from the edges of its box, from its own `insets` and
/// the width of its `outline`: inside the outline under `VmlBoxOutline::InsideRoundedHalf`,
/// half the width rounded up to whole twips at the left and top and the rest at the right and
/// bottom, and else from the outline's middle.
pub(in crate::layout) fn vml_box_insets(
    quirks: &Quirks,
    insets: Edges<Length>,
    outline: Length,
) -> Edges<Length> {
    match quirks.vml_box_outline {
        // quirk: VmlBoxOutline::InsideRoundedHalf (src/quirks.rs)
        VmlBoxOutline::InsideRoundedHalf => {
            let lead = outline
                .up_to_whole(2 * Length::UNITS_PER_TWIP)
                .div_toward_zero(2);
            let rest = outline - lead;
            Edges {
                top: insets.top + lead,
                right: insets.right + rest,
                bottom: insets.bottom + rest,
                left: insets.left + lead,
            }
        }
        VmlBoxOutline::Middle => insets,
    }
}

/// How far a frame placed at an offset across lies left of that offset: a twip under
/// `FrameLeft::TwipLeft`.
pub(in crate::layout) fn frame_shift_left(quirks: &Quirks) -> Length {
    match quirks.frame_left {
        // quirk: FrameLeft::TwipLeft (src/quirks.rs)
        FrameLeft::TwipLeft => Length::from_units(Length::UNITS_PER_TWIP),
        FrameLeft::AtOffset => Length::ZERO,
    }
}

/// The bottom down to which the box of a frame's last paragraph reaches when the frame's
/// paragraphs end above it: under `FrameLastBox::ToFrameBottom`, `height_bottom`, the frame's top
/// plus its height, for a frame with a height, exact or at least; none under
/// `FrameLastBox::ToLastLine`, where the box ends below the paragraph's last line.
pub(in crate::layout) fn frame_last_box_bottom(
    quirks: &Quirks,
    height_bottom: Option<Length>,
) -> Option<Length> {
    match quirks.frame_last_box {
        // quirk: FrameLastBox::ToFrameBottom (src/quirks.rs)
        FrameLastBox::ToFrameBottom => height_bottom,
        FrameLastBox::ToLastLine => None,
    }
}

/// The bottom down to which the box of a text box's last paragraph reaches when the text ends
/// above it: `area_bottom`, the bottom of the text area in the place that the text anchor gives
/// it, under `TextBoxLastBox::ToAreaBottom`, but in a box that fits its text (`fits_text`) only
/// in the modes whose boxes cover the space after there. None elsewhere, where the box ends below
/// the paragraph's last line.
pub(in crate::layout) fn text_box_last_box_bottom(
    quirks: &Quirks,
    mode_rules: ModeRules,
    (fits_text, area_bottom): (bool, Length),
) -> Option<Length> {
    match quirks.text_box_last_box {
        // quirk: TextBoxLastBox::ToAreaBottom (src/quirks.rs)
        TextBoxLastBox::ToAreaBottom => {
            (!fits_text || mode_rules.covers_fitted_space_after()).then_some(area_bottom)
        }
        TextBoxLastBox::Unknown => None,
    }
}

/// How far a frame placed from `anchor` at an offset down lies above that offset: one twip from
/// the page or the margin under `FrameTop::TwipHigher`, else none.
pub(in crate::layout) fn frame_rise(quirks: &Quirks, anchor: Anchor) -> Length {
    match (quirks.frame_top, anchor) {
        // quirk: FrameTop::TwipHigher (src/quirks.rs)
        (FrameTop::TwipHigher, Anchor::Page | Anchor::Margin) => {
            Length::from_units(Length::UNITS_PER_TWIP)
        }
        _ => Length::ZERO,
    }
}

/// Whether the cursor starts its twips rest at the top of a frame, as at the body's top at the
/// top margin: under `FrameTwips::FromTop`, where the top lies at whole twips from the page's
/// top ([`super::line::height::twips_rest`]); never under `FrameTwips::Unstarted`.
pub(in crate::layout) fn frame_starts_twips(quirks: &Quirks) -> bool {
    match quirks.frame_twips {
        // quirk: FrameTwips::FromTop (src/quirks.rs)
        FrameTwips::FromTop => true,
        FrameTwips::Unstarted => false,
    }
}

/// Whether the cursor starts its twips rest at a header's top, the header distance from the
/// page's top, and the body below a header that reaches past the top margin goes on with the
/// rest at the header's end: under `HeaderTwips::FromDistance`; never under
/// `HeaderTwips::Unstarted`.
pub(in crate::layout) fn header_starts_twips(quirks: &Quirks) -> bool {
    match quirks.header_twips_rest {
        // quirk: HeaderTwips::FromDistance (src/quirks.rs)
        HeaderTwips::FromDistance => true,
        HeaderTwips::Unstarted => false,
    }
}

/// How much wider than its line a frame without a width that holds one line is: half a twip
/// under `FrameFittedWidth::HalfTwipWider`.
pub(in crate::layout) fn frame_fitted_room(quirks: &Quirks) -> Length {
    match quirks.frame_fitted_width {
        // quirk: FrameFittedWidth::HalfTwipWider (src/quirks.rs)
        FrameFittedWidth::HalfTwipWider => params::FRAME_FITTED_ROOM,
        FrameFittedWidth::Line => Length::ZERO,
    }
}

/// The text of a `STYLEREF` field taken from the page, `text`, as the target shows it: a
/// no-break space as a plain space (`StyleRefNoBreakSpace::Plain`), and without the spaces at
/// its end (`StyleRefTrailingSpaces::Dropped`).
pub(in crate::layout) fn style_ref_text(quirks: &Quirks, text: String) -> String {
    let text = match quirks.style_ref_no_break_space {
        StyleRefNoBreakSpace::Kept => text,
        // quirk: StyleRefNoBreakSpace (src/quirks.rs)
        StyleRefNoBreakSpace::Plain => text.replace('\u{a0}', " "),
    };
    match quirks.style_ref_trailing_spaces {
        StyleRefTrailingSpaces::Kept => text,
        // quirk: StyleRefTrailingSpaces (src/quirks.rs)
        StyleRefTrailingSpaces::Dropped => text.trim_end_matches(' ').to_owned(),
    }
}

/// The advance added by `w:autoSpaceDE` / `w:autoSpaceDN` and the portion stepped on its own in
/// whole dots by the layout device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct AutoSpace {
    /// Width added to the glyph's advance.
    pub advance: Length,
    /// Width stepped in whole dots on its own by the layout device, or zero when summed into the
    /// glyph's advance before rounding.
    pub extra: Length,
}

/// The space that `w:autoSpaceDE` or `w:autoSpaceDN` adds to the first glyph of an East Asian /
/// Latin or East Asian / digit pair for a face of `size` and `metrics` under `quirks`, where
/// `extra_pitch` is the sum of any active `w:docGrid/@w:charSpace` pitch and the run's full-cell
/// `w:spacing` pitch (`2 * w:spacing` when `w:balanceSingleByteDoubleByteWidth` is set, else
/// `w:spacing`), and `balanced` is whether `w:balanceSingleByteDoubleByteWidth` is set with a
/// half-em balance unit.
pub(in crate::layout) fn east_asian_auto_space(
    quirks: &Quirks,
    size: Length,
    extra_pitch: Length,
    metrics: &crate::FaceMetrics,
    balanced: bool,
) -> AutoSpace {
    let quarter = (size + extra_pitch)
        .max(Length::ZERO)
        .div_toward_zero(crate::params::EAST_ASIAN_SPACING_PARTS);
    // quirk: EastAsianAutoSpace (src/quirks.rs)
    match quirks.east_asian_auto_space {
        crate::quirks::EastAsianAutoSpace::QuarterEm => AutoSpace {
            advance: quarter,
            extra: Length::ZERO,
        },
        crate::quirks::EastAsianAutoSpace::AverageWidthHalf => {
            let width = if !balanced && !metrics.east_asian && metrics.average_width > 0 {
                let em = i64::from(metrics.units_per_em.max(1));
                let scaled = Length::from_units(f_office_units::div_round(
                    i64::from(metrics.average_width) * size.units(),
                    em,
                ));
                (scaled.div_toward_zero(2)
                    + extra_pitch.div_toward_zero(crate::params::EAST_ASIAN_SPACING_PARTS))
                .max(Length::ZERO)
            } else {
                quarter
            };
            AutoSpace {
                advance: width,
                extra: width,
            }
        }
    }
}

/// The extra right indent added by `w:adjustRightInd` to a top-level body paragraph under
/// `w:docGrid w:type="linesAndChars"` (`CharGridRightIndent::SnapColumn`), or `None` when the target
/// leaves the written right indent unchanged (`CharGridRightIndent::Kept`).
pub(in crate::layout) fn grid_right_indent(
    quirks: &Quirks,
    mode_rules: ModeRules,
    column: Length,
    grid_step: Length,
) -> Option<Length> {
    match quirks.char_grid_right_indent {
        crate::quirks::CharGridRightIndent::Kept => None,
        // quirk: CharGridRightIndent::SnapColumn (src/quirks.rs)
        crate::quirks::CharGridRightIndent::SnapColumn => Some(
            if mode_rules.adjusts_grid_right_indent()
                && column > Length::ZERO
                && grid_step > Length::ZERO
            {
                let twips = (column.units() % grid_step.units()) / Length::UNITS_PER_TWIP;
                Length::from_units(twips * Length::UNITS_PER_TWIP)
            } else {
                Length::ZERO
            },
        ),
    }
}

/// Which spaces of a paragraph `w:balanceSingleByteDoubleByteWidth` balances when
/// `w:wordWrap w:val="0"` is not already balancing every plain space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SpaceBalance {
    /// Do not balance spaces.
    None,
    /// Balance consecutive, leading, after-break/tab, and East-Asian-adjacent spaces, using
    /// average-width fallback for non-East-Asian runs (`w:balanceSingleByteDoubleByteWidth`).
    /// When `width_share_mode` (mode 15+) is true, native half-em spaces that are not isolated
    /// between two East Asian characters become `SpaceKind::BalancedStretch` (stretching on
    /// positive expansion without shrinking) rather than `SpaceKind::Balanced`.
    ConsecutiveAndLeading { width_share_mode: bool },
    /// Without `w:balanceSingleByteDoubleByteWidth`, before mode 15 under `w:useFELayout`:
    /// native half-em East Asian font spaces in balanced positions become
    /// `SpaceKind::BalancedShrink` (suppressing Phase-1 positive stretch while still shrinking on
    /// overfull lines and during line breaking).
    PreMode15Native,
    /// Balance only spaces beside East Asian characters (when `w:useFELayout` is also set).
    BesideEastAsian,
}

/// Chooses how [`super::measure`] balances spaces from `quirks`, `settings`, the document default
/// East Asian slot (`default_kind`, `has_default_ea_font`), whether the body holds East Asian
/// text (`has_east_asian_text`), and mode/layout flags (`fe_layout_balances`, `width_share_mode`).
pub(in crate::layout) fn space_balance(
    quirks: &Quirks,
    settings: &crate::styles::Settings,
    default_kind: crate::text::EastAsianDefault,
    has_default_ea_font: bool,
    has_east_asian_text: bool,
    (fe_layout_balances, width_share_mode): (bool, bool),
) -> SpaceBalance {
    let fallback = if fe_layout_balances {
        SpaceBalance::BesideEastAsian
    } else {
        SpaceBalance::None
    };
    // quirk: EastAsianAutoSpace (src/quirks.rs)
    if quirks.east_asian_auto_space != crate::quirks::EastAsianAutoSpace::AverageWidthHalf {
        return fallback;
    }
    if settings.full_width_spacing != crate::styles::FullWidthSpacing::Twice {
        let pre_mode15_fe =
            settings.gap_spread == crate::styles::GapSpread::Spread && !width_share_mode;
        if pre_mode15_fe
            && (default_kind == crate::text::EastAsianDefault::ThemeSlot
                || (matches!(
                    default_kind,
                    crate::text::EastAsianDefault::LiteralEastAsian
                        | crate::text::EastAsianDefault::LiteralNonEastAsianCharset
                ) && has_east_asian_text))
        {
            return SpaceBalance::PreMode15Native;
        }
        return fallback;
    }
    match default_kind {
        crate::text::EastAsianDefault::ThemeSlot
        | crate::text::EastAsianDefault::LiteralEastAsian => {
            SpaceBalance::ConsecutiveAndLeading { width_share_mode }
        }
        crate::text::EastAsianDefault::LiteralNonEastAsianCharset if has_east_asian_text => {
            SpaceBalance::ConsecutiveAndLeading { width_share_mode }
        }
        crate::text::EastAsianDefault::LiteralNonEastAsianCharset => SpaceBalance::None,
        crate::text::EastAsianDefault::None if has_default_ea_font => SpaceBalance::None,
        crate::text::EastAsianDefault::None => fallback,
    }
}

/// The paragraph mark `hidden` of a header's or footer's last paragraph, whose space after the
/// target drops where the mark is hidden (`HiddenHeaderFooterEnd::DropsSpaceAfter`). `None`
/// where the paragraph keeps its space after.
pub(in crate::layout) fn dropped_end_space<T>(quirks: &Quirks, hidden: T) -> Option<T> {
    match quirks.hidden_header_footer_end {
        HiddenHeaderFooterEnd::KeepsSpaceAfter => None,
        // quirk: HiddenHeaderFooterEnd::DropsSpaceAfter (src/quirks.rs)
        HiddenHeaderFooterEnd::DropsSpaceAfter => Some(hidden),
    }
}

/// The space before `space` of a paragraph with a page break before it, of which the target
/// keeps the part above the space after of the paragraph before the break
/// (`PageBreakBeforeSpace::AboveSpaceAfter`). `None` where it keeps all of it.
pub(in crate::layout) fn space_above_after<T>(quirks: &Quirks, space: T) -> Option<T> {
    match quirks.page_break_before_space {
        PageBreakBeforeSpace::KeepsSpaceBefore => None,
        // quirk: PageBreakBeforeSpace::AboveSpaceAfter (src/quirks.rs)
        PageBreakBeforeSpace::AboveSpaceAfter => Some(space),
    }
}

/// The space that the first line of a paragraph keeps above it after the page breaks that
/// start the paragraph, at the top of the page where the line starts, in the compatibility
/// modes before Word 2013, from `own`, the part of the paragraph's space before that is larger
/// than the space after of the paragraph before the breaks: all of `own`
/// (`LeadingBreakSpace::AboveSpaceAfter`), or none where the space stays above the line of the
/// first break (`LeadingBreakSpace::AboveBreak`).
pub(in crate::layout) fn leading_break_space(quirks: &Quirks, own: Length) -> Length {
    match quirks.leading_break_space {
        LeadingBreakSpace::AboveBreak => Length::ZERO,
        // quirk: LeadingBreakSpace::AboveSpaceAfter (src/quirks.rs)
        LeadingBreakSpace::AboveSpaceAfter => own,
    }
}

/// The first paragraph of the first endnote, `start`, that the endnotes' separator keeps with
/// it at the foot of a page, where the target moves the separator to the next page when the
/// lines of that paragraph that may stand at a page's foot do not fit below it
/// (`EndnoteSeparatorKeep::WithFirstLines`), and `None` where the separator stays alone at
/// the foot whenever it fits (`EndnoteSeparatorKeep::Alone`).
pub(in crate::layout) fn kept_note_start<T>(quirks: &Quirks, start: T) -> Option<T> {
    match quirks.endnote_separator_keep {
        EndnoteSeparatorKeep::Alone => None,
        // quirk: EndnoteSeparatorKeep::WithFirstLines (src/quirks.rs)
        EndnoteSeparatorKeep::WithFirstLines => Some(start),
    }
}

/// The room `room` below the body of a page of a section with vertical alignment, in which the
/// body moves down, where `holds_notes` says whether the page holds footnotes: on every page
/// where the target aligns every page (`AlignmentWithNotes::AlignsPage`), and `None` on a page
/// with footnotes where the target keeps its body at the top margin
/// (`AlignmentWithNotes::TopWithNotes`).
pub(in crate::layout) fn aligned_room<T>(quirks: &Quirks, holds_notes: bool, room: T) -> Option<T> {
    match quirks.alignment_with_notes {
        // quirk: AlignmentWithNotes::AlignsPage (src/quirks.rs)
        AlignmentWithNotes::AlignsPage => Some(room),
        // quirk: AlignmentWithNotes::TopWithNotes (src/quirks.rs)
        AlignmentWithNotes::TopWithNotes => (!holds_notes).then_some(room),
    }
}

/// The text of a `DOCPROPERTY` field that shows the custom date property `date`, a time in UTC,
/// with the field's date and time picture `picture`, on a machine whose time zone lies
/// `zone_minutes` east of UTC: the time itself where the target writes it in UTC
/// (`PropertyDateZone::Utc`), whose field without a picture keeps its stored result (`None`), and
/// its local date at midnight where the target writes that (`PropertyDateZone::LocalDate`), as
/// `d/M/yyyy` without a picture.
pub(in crate::layout) fn property_date(
    quirks: &Quirks,
    zone_minutes: i32,
    date: DateTime,
    picture: Option<&str>,
) -> Option<String> {
    match quirks.property_date_zone {
        // quirk: PropertyDateZone::Utc (src/quirks.rs)
        PropertyDateZone::Utc => picture.map(|picture| date.write(picture)),
        // quirk: PropertyDateZone::LocalDate (src/quirks.rs)
        PropertyDateZone::LocalDate => Some(
            date.local_date(zone_minutes)
                .write(picture.unwrap_or(PROPERTY_DATE_PICTURE)),
        ),
    }
}

/// How the columns of a section share its lines where they are balanced, in a document of the
/// compatibility mode whose `rules` are given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum ColumnBalance {
    /// The limit grows by the smallest height of the section, a line or a space before,
    /// rounded up to whole points, and the last column holds the space after of its last
    /// paragraph below the limit.
    SmallestStep,
    /// The limit grows by the mean height of a line. The first column takes its first line in
    /// any case, a later column takes no line that ends below the limit, and the last column's
    /// space after reaches no lower than the limit.
    MeanLine,
}

/// How the target balances columns in a document of the compatibility mode whose `rules` are
/// given: by the mean height of a line before the mode of Word 2013
/// (`ColumnBalanceBefore15::MeanLine`), and by the smallest height from it on every target.
pub(in crate::layout) fn column_balance(quirks: &Quirks, rules: ModeRules) -> ColumnBalance {
    match quirks.column_balance_before_15 {
        // quirk: ColumnBalanceBefore15::MeanLine (src/quirks.rs)
        ColumnBalanceBefore15::MeanLine if !rules.balances_by_smallest_step() => {
            ColumnBalance::MeanLine
        }
        ColumnBalanceBefore15::MeanLine | ColumnBalanceBefore15::SmallestStep => {
            ColumnBalance::SmallestStep
        }
    }
}

/// The marks `marks` of the first layout of a section of balanced columns that starts on an
/// earlier page, from which its last page is balanced, where the target balances that page
/// (`LastPageBalance::LastPage`). `None` where only a section on one page is balanced.
pub(in crate::layout) fn balanced_last_page<T>(quirks: &Quirks, marks: T) -> Option<T> {
    match quirks.last_page_balance {
        LastPageBalance::OnePage => None,
        // quirk: LastPageBalance::LastPage (src/quirks.rs)
        LastPageBalance::LastPage => Some(marks),
    }
}

/// Whether the own space before of a paragraph that goes on at the top of the next column
/// goes there, where `at_page_top` says whether that column's top is the top of its page and
/// the target leaves the space out there as at the top of a page
/// (`ColumnTopSpace::GoesAtPageTop`).
pub(in crate::layout) fn column_top_space_goes(quirks: &Quirks, at_page_top: bool) -> bool {
    match quirks.column_top_space {
        ColumnTopSpace::Stays => false,
        // quirk: ColumnTopSpace::GoesAtPageTop (src/quirks.rs)
        ColumnTopSpace::GoesAtPageTop => at_page_top,
    }
}

/// What a table in the flow whose rows all go does at the top of a page, for the space before
/// of the paragraph after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum DeletedTableAtTop {
    /// It is a table without height, after which the paragraph keeps its space before.
    Table,
    /// It is not there: the paragraph has the space before that it would have without it.
    Absent,
    /// It is not there, and the paragraph has no space before, as after a page break.
    TakesSpace,
}

/// What a table in the flow whose rows all go does at the top of a page in a document of the
/// rules `rules`: a table without height (`DeletedTableTop::AsTable`), or, where the target
/// takes the mode's rule (`DeletedTableTop::ByMode`), nothing from the mode of
/// `DELETED_TABLE_TOP_MODE` on and the space before of the paragraph after it before that mode.
pub(in crate::layout) fn deleted_table_at_top(
    quirks: &Quirks,
    rules: ModeRules,
) -> DeletedTableAtTop {
    match quirks.deleted_table_top {
        DeletedTableTop::AsTable => DeletedTableAtTop::Table,
        // quirk: DeletedTableTop::ByMode (src/quirks.rs)
        DeletedTableTop::ByMode if rules.deleted_table_keeps_top_space() => {
            DeletedTableAtTop::Absent
        }
        DeletedTableTop::ByMode => DeletedTableAtTop::TakesSpace,
    }
}

/// Whether the paragraph that a run of paragraphs that show nothing and whose marks are hidden
/// joins, in a document of the rules `rules`, draws the border lines of the run's first
/// paragraph when it has a border or a fill of its own: never where the run's borders go
/// (`HiddenMarkBorders::Dropped`), and from the mode of `HIDDEN_MARK_BORDERS_MODE` on where the
/// target takes the mode's rule (`HiddenMarkBorders::ByMode`).
pub(in crate::layout) fn joins_hidden_mark_borders(quirks: &Quirks, rules: ModeRules) -> bool {
    match quirks.hidden_mark_borders {
        HiddenMarkBorders::Dropped => false,
        // quirk: HiddenMarkBorders::ByMode (src/quirks.rs)
        HiddenMarkBorders::ByMode => rules.joins_hidden_mark_borders(),
    }
}

/// Whether the top border line of a paragraph of the line spacing `line` lies from the rounded
/// text edge with the first term of its room alone: on automatic multiple spacing other than
/// single where the target places it so (`MultipleTopBorder::FromTextEdge`).
pub(in crate::layout) fn multiple_top_from_text_edge(quirks: &Quirks, line: LineSpacing) -> bool {
    // quirk: MultipleTopBorder::FromTextEdge (src/quirks.rs)
    quirks.multiple_top_border == MultipleTopBorder::FromTextEdge
        && matches!(line, LineSpacing::Auto(n) if n != f_office_units::scale::LINE)
}

/// Whether the bottom border line of a paragraph of the line spacing `line` lies from the
/// rounded text edge with the part that the spacing adds below the text in its room: on
/// automatic multiple spacing above single where the target places it so
/// (`MultipleBottomBorder::FromTextEdge`).
pub(in crate::layout) fn multiple_bottom_from_text_edge(
    quirks: &Quirks,
    line: LineSpacing,
) -> bool {
    // quirk: MultipleBottomBorder::FromTextEdge (src/quirks.rs)
    quirks.multiple_bottom_border == MultipleBottomBorder::FromTextEdge
        && matches!(line, LineSpacing::Auto(n) if n > f_office_units::scale::LINE)
}

/// Whether the space after that follows a paragraph of single or at-least spacing joins its
/// border's space and width in the place of its bottom line from the rounded text edge, where
/// the target places it so (`BottomBorderSpaceAfter::Joined`).
pub(in crate::layout) fn bottom_border_space_after_joined(quirks: &Quirks) -> bool {
    // quirk: BottomBorderSpaceAfter::Joined (src/quirks.rs)
    quirks.bottom_border_space_after == BottomBorderSpaceAfter::Joined
}

/// Gives the last glyph of an equation that ends its paragraph its italic correction, by
/// `correct`, where the target adds it also when no glyph follows (`EquationEndItalic::Always`);
/// under `Followed` the glyph keeps its advance.
pub(crate) fn correct_equation_end(quirks: &Quirks, correct: impl FnOnce()) {
    // quirk: EquationEndItalic (src/quirks.rs)
    match quirks.equation_end_italic {
        EquationEndItalic::Followed => {}
        EquationEndItalic::Always => correct(),
    }
}

/// Gives a paragraph's resolved properties `props` the borders that it takes side by side, each
/// side from the nearest level of the cascade that names it, where the target takes them so
/// (`BorderSides::EachSide`); under `WholeElement` they keep the whole `w:pBdr` of the nearest
/// level that has one.
pub(crate) fn take_border_sides(quirks: &Quirks, props: &mut ParaProps) {
    // quirk: BorderSides::EachSide (src/quirks.rs)
    if quirks.border_sides == BorderSides::EachSide {
        props.take_border_sides();
    }
}

/// Whether the bottom and the right side of a box of borders draw their lines in the reverse
/// order where they have a shadow (`ShadowedBorderSides::Mirrored`).
pub(in crate::layout) fn mirrors_shadowed_sides(quirks: &Quirks) -> bool {
    match quirks.shadowed_border_sides {
        ShadowedBorderSides::AsWritten => false,
        // quirk: ShadowedBorderSides::Mirrored (src/quirks.rs)
        ShadowedBorderSides::Mirrored => true,
    }
}

/// The bottom or the right side `border` of a box of borders with its lines in the order that the
/// target draws them ([`mirrors_shadowed_sides`]).
pub(in crate::layout) fn far_border_side(quirks: &Quirks, border: Border) -> Border {
    if border.shadow && mirrors_shadowed_sides(quirks) {
        border.mirrored()
    } else {
        border
    }
}

/// The page borders `borders` with the shadows that the target draws: those of the file
/// (`PageBorderShadows::Bars`) or none.
pub(in crate::layout) fn page_border_shadows(
    quirks: &Quirks,
    borders: &PageBorders,
) -> PageBorders {
    match quirks.page_border_shadows {
        PageBorderShadows::Unknown => PageBorders {
            sides: borders.sides.map(|side| side.map(PageSide::without_shadow)),
            ..*borders
        },
        // quirk: PageBorderShadows::Bars (src/quirks.rs)
        PageBorderShadows::Bars => *borders,
    }
}

/// Gives the sides of a paragraph's resolved borders in `props` that lie at the bottom and the
/// right of the page their lines in the order that the target draws them ([`far_border_side`]).
/// Text that reads down the page (`within`) has its top side at the right of the page, and its
/// right side at the bottom. Text that reads up it has its bottom side at the right and its left
/// side at the bottom, and F-Office draws the lines of all its sides in the reverse of Word's
/// order already, so those two sides keep them.
pub(in crate::layout) fn order_far_border_sides(
    quirks: &Quirks,
    within: Within,
    props: &mut ParaProps,
) {
    if let Some(borders) = props.borders_mut() {
        let far = match within {
            Within::TurnedFrame(_, UP, _) => return,
            Within::TurnedFrame(..) => [&mut borders.top, &mut borders.right],
            Within::Page | Within::Cell(..) => [&mut borders.bottom, &mut borders.right],
        };
        for side in far {
            *side = side.map(|border| far_border_side(quirks, border));
        }
    }
}

/// Drops the side between the paragraphs of a group from a paragraph's resolved properties
/// `props` where the target does not draw it (`BetweenBorders::Dropped`), and returns whether it
/// dropped a line; under `Drawn` the side stays.
pub(in crate::layout) fn drop_between_border(quirks: &Quirks, props: &mut ParaProps) -> bool {
    match quirks.between_borders {
        BetweenBorders::Dropped => props.drop_between_border(),
        // quirk: BetweenBorders::Drawn (src/quirks.rs)
        BetweenBorders::Drawn => false,
    }
}

/// The room below its text that the last line of a paragraph whose bottom border is `bottom`
/// needs at the foot of a page: the border's space and width where the target keeps the line
/// only with its border (`FootBorderRoom::Fits`), and none where the border may hang.
pub(in crate::layout) fn foot_border_room(quirks: &Quirks, bottom: Option<Border>) -> Length {
    match (quirks.foot_border_room, bottom) {
        // quirk: FootBorderRoom::Fits (src/quirks.rs)
        (FootBorderRoom::Fits, Some(border)) => border.space + border.total_width(),
        (FootBorderRoom::Fits, None) | (FootBorderRoom::Hangs, _) => Length::ZERO,
    }
}

/// How far below its top a line of automatic spacing below single spacing, off a document grid,
/// of height `height` must end above the end of the body to stay at the foot of a page: its box
/// (`LowMultipleFoot::Box`), so that its text may reach below that end, or none, where it needs
/// its whole single line, as a line of single spacing (`LowMultipleFoot::SingleLine`).
pub(in crate::layout) fn low_multiple_foot(quirks: &Quirks, height: Length) -> Option<Length> {
    match quirks.low_multiple_foot {
        // quirk: LowMultipleFoot::Box (src/quirks.rs)
        LowMultipleFoot::Box => Some(height),
        LowMultipleFoot::SingleLine => None,
    }
}

/// Whether a paragraph whose last line ends with a page break closes on the page of the break,
/// under that line (`PageBreakEnd::BreakPage`), so that the page that the break starts begins
/// after the paragraph's end; else the break starts that page before the paragraph closes.
pub(in crate::layout) fn ends_before_page_break(quirks: &Quirks) -> bool {
    // quirk: PageBreakEnd::BreakPage (src/quirks.rs)
    quirks.page_break_end == PageBreakEnd::BreakPage
}

/// Whether a paragraph that widow control or keep lines together moves whole to the next page
/// takes its top border with it (`MovedBoxTop::WithParagraph`); else the border stays at the
/// foot of the page that the paragraph leaves.
pub(in crate::layout) fn top_moves_with_paragraph(quirks: &Quirks) -> bool {
    // quirk: MovedBoxTop::WithParagraph (src/quirks.rs)
    quirks.moved_box_top == MovedBoxTop::WithParagraph
}

/// Whether a paragraph of the body that holds a page break and nothing else draws none of its
/// border lines, ends the border group of the paragraph before it and lets the paragraph after
/// it go on with its group (`LonePageBreakBorders::Dropped`); else it draws its borders as any
/// paragraph does.
pub(in crate::layout) fn lone_page_break_drops_borders(quirks: &Quirks) -> bool {
    // quirk: LonePageBreakBorders::Dropped (src/quirks.rs)
    quirks.lone_page_break_borders == LonePageBreakBorders::Dropped
}

/// Where the fill `above` of a shaded paragraph and the fill of the shaded paragraph of the
/// same border group right after it, on the same page and in the same column, meet, when the
/// space after of the paragraph above ends at `space_end`, or the line between them starts
/// there: where the target fills the space between them (`SpaceAfterFill::ToNextFill`), at
/// `space_end`, the fill above reaching down to there and the next fill up to there over its
/// own space before, or from below the line, when `space_end` lies no higher than the bottom
/// of the fill above; else none, and each fill stays at its own lines.
pub(in crate::layout) fn next_fill_reach(
    quirks: &Quirks,
    above: &f_office_paint::Rect,
    space_end: Length,
) -> Option<Length> {
    // quirk: SpaceAfterFill::ToNextFill (src/quirks.rs)
    (quirks.space_after_fill == SpaceAfterFill::ToNextFill && space_end >= above.y + above.height)
        .then_some(space_end)
}

/// Whether a paragraph of the body whose first line holds a page break alone, and that goes on
/// after it, starts its box on the next line and draws none of its border lines on the line of
/// the break (`LeadingBreakBorders::AfterBreakLine`); else its box starts on the line of the
/// break, as on any paragraph.
pub(in crate::layout) fn box_after_leading_break(quirks: &Quirks) -> bool {
    // quirk: LeadingBreakBorders::AfterBreakLine (src/quirks.rs)
    quirks.leading_break_borders == LeadingBreakBorders::AfterBreakLine
}

/// Whether the target stacks the lines and gaps of a side of a paragraph's box out from its
/// inner edge in whole dots and joins its sides with its top and bottom lines at the corners as
/// the sides of a page border join (`BoxCorners::Nested`); else each line of a side lies at its
/// own offset and runs through the corners.
pub(in crate::layout) fn nested_box_corners(quirks: &Quirks) -> bool {
    // quirk: BoxCorners::Nested (src/quirks.rs)
    quirks.box_corners == BoxCorners::Nested
}

/// Whether one side of a table's lines covers each box where they cross, or nests there
/// (`TableJoints::Nested`); else each line runs through the box.
pub(in crate::layout) fn nested_table_joints(quirks: &Quirks) -> bool {
    // quirk: TableJoints::Nested (src/quirks.rs)
    quirks.table_joints == TableJoints::Nested
}

/// Whether directly adjacent tables with matching style, layout, direction, and placement join
/// into one table (`AdjacentTables::Joined`).
pub(in crate::layout) fn join_adjacent_tables(quirks: &Quirks) -> bool {
    // quirk: AdjacentTables::Joined (src/quirks.rs)
    quirks.adjacent_tables == crate::quirks::AdjacentTables::Joined
}

/// The blocks `blocks` of a section whose hidden continuous section end keeps its spaces
/// without a line, where the target keeps them
/// (`ContinuousSectionEnd::KeepsSpacesWithoutLine`). `None` where only a block keeps the line.
pub(in crate::layout) fn spaced_section_end<T>(quirks: &Quirks, blocks: T) -> Option<T> {
    match quirks.continuous_section_end {
        ContinuousSectionEnd::OnlyBlockKeepsLine => None,
        // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
        ContinuousSectionEnd::KeepsSpacesWithoutLine => Some(blocks),
    }
}

/// The turn `turn` of a turned cell whose lines may lie on the page's dots, where the target
/// puts them there (`TurnedAcrossDots::PageDots`). `None` where they lie on the frame's dots.
pub(in crate::layout) fn page_dots_turn<T>(quirks: &Quirks, turn: T) -> Option<T> {
    match quirks.turned_across_dots {
        TurnedAcrossDots::FrameDots => None,
        // quirk: TurnedAcrossDots::PageDots (src/quirks.rs)
        TurnedAcrossDots::PageDots => Some(turn),
    }
}

/// The width of each of a section's equal columns from the exact width `exact`: the exact
/// width, or its whole twips (`ColumnWidths::WholeTwips`).
pub(in crate::layout) fn equal_column_width(quirks: &Quirks, exact: Length) -> Length {
    match quirks.column_widths {
        ColumnWidths::Exact => exact,
        // quirk: ColumnWidths::WholeTwips (src/quirks.rs)
        ColumnWidths::WholeTwips => exact.toward_zero_whole(Length::UNITS_PER_TWIP),
    }
}

/// How many of the spaces at the end of a line of a left-to-right paragraph keep the
/// right-to-left level of their runs, from the first: those in runs with `w:rtl` right after
/// the line's written text, where the target keeps them on a line that also holds text of a run
/// without `w:rtl` (`RightToLeftEndSpace::RunLevelBesideLeftToRight`; `beside_left_to_right`
/// says whether it does, and is asked only there), and none where they lie at the line's visual
/// end. The kept spaces then count as the line's written text
/// ([`crate::lines::Line::written_end_spaces`]). `in_right_to_left_runs` says for each space at
/// the line's end, in the line's order, whether its run has `w:rtl`.
pub(in crate::layout) fn kept_end_spaces(
    quirks: &Quirks,
    beside_left_to_right: impl FnOnce() -> bool,
    in_right_to_left_runs: impl IntoIterator<Item = bool>,
) -> usize {
    match quirks.right_to_left_end_space {
        RightToLeftEndSpace::ParagraphLevel => 0,
        // quirk: RightToLeftEndSpace::RunLevelBesideLeftToRight (src/quirks.rs)
        RightToLeftEndSpace::RunLevelBesideLeftToRight => {
            if beside_left_to_right() {
                in_right_to_left_runs
                    .into_iter()
                    .take_while(|&right_to_left| right_to_left)
                    .count()
            } else {
                0
            }
        }
    }
}

/// Which spaces at the end of a word count in the word's fit, in a paragraph that is right to
/// left when `bidi`: beside left-to-right text, those that keep the right-to-left level of their
/// runs ([`kept_end_spaces`]) and, beside a left-to-right letter, those between right-to-left
/// letters.
pub(in crate::layout) const fn end_space_fit(quirks: &Quirks, bidi: bool) -> EndSpaceFit {
    // quirk: RightToLeftEndSpace::RunLevelBesideLeftToRight (src/quirks.rs)
    if !bidi
        && matches!(
            quirks.right_to_left_end_space,
            RightToLeftEndSpace::RunLevelBesideLeftToRight
        )
    {
        EndSpaceFit::WithRightToLeftSpaces
    } else {
        EndSpaceFit::WithoutSpaces
    }
}

/// The columns of a right-to-left section at the mirrors of their places (`mirrored`, which is
/// evaluated only there), where the target mirrors them
/// (`RightToLeftSectionColumns::FromRight`). `None` where they keep their places.
pub(in crate::layout) fn mirrored_columns<T>(
    quirks: &Quirks,
    mirrored: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.right_to_left_section_columns {
        RightToLeftSectionColumns::FromLeft => None,
        // quirk: RightToLeftSectionColumns::FromRight (src/quirks.rs)
        RightToLeftSectionColumns::FromRight => Some(mirrored()),
    }
}

/// The lines between the text columns of a page (`lines`, which is evaluated only there), where
/// the target draws them (`ColumnSeparator::SpaceMiddle`). `None` where it draws none.
pub(in crate::layout) fn column_separators<T>(
    quirks: &Quirks,
    lines: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.column_separator {
        ColumnSeparator::NotDrawn => None,
        // quirk: ColumnSeparator::SpaceMiddle (src/quirks.rs)
        ColumnSeparator::SpaceMiddle => Some(lines()),
    }
}

/// The side of the page being filled for a section that restarts its page numbers, from the
/// rule that the target follows: by the page's place in the document (`by_place`), or by the
/// number of the page before it (`by_number`, `RestartSide::PreviousNumber`). Only the rule
/// that the target follows is evaluated.
pub(in crate::layout) fn restart_side<T>(
    quirks: &Quirks,
    by_place: impl FnOnce() -> T,
    by_number: impl FnOnce() -> T,
) -> T {
    match quirks.restart_side {
        RestartSide::Place => by_place(),
        // quirk: RestartSide::PreviousNumber (src/quirks.rs)
        RestartSide::PreviousNumber => by_number(),
    }
}

/// The last paragraph `last` of a written footnote separator whose space after the target keeps
/// below the separator (`SeparatorSpaceAfter::Kept`). `None` where the separator drops it.
pub(in crate::layout) fn kept_separator_space<T>(quirks: &Quirks, last: T) -> Option<T> {
    match quirks.separator_space_after {
        SeparatorSpaceAfter::Dropped => None,
        // quirk: SeparatorSpaceAfter::Kept (src/quirks.rs)
        SeparatorSpaceAfter::Kept => Some(last),
    }
}

/// Whether the runs without `w:rtl` side by side that hold a right-to-left letter are one
/// left-to-right unit of their line, in place of a numeric token that stands left to right in
/// them (`layout::bidi`).
pub(in crate::layout) const fn mixed_run_units(quirks: &Quirks) -> bool {
    match quirks.mixed_run_numbers {
        MixedRunNumbers::LeftToRight => false,
        // quirk: MixedRunNumbers::UnitOrder (src/quirks.rs)
        MixedRunNumbers::UnitOrder => true,
    }
}

/// How a print with markup fits a page on its paper (`MarkupPaper`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum MarkupFit {
    /// On the page itself, at a scale in whole steps within a margin.
    PageInSteps,
    /// Filling the width of the paper `form` (its width and height), at the exact scale,
    /// centered on its height.
    FormWidth { form: (Length, Length) },
}

/// How a print with markup fits a page `size` of a section of `orientation` on its paper:
/// the page itself, or under `MarkupPaper::FormWidth` the paper form that the class rule
/// (`params::PAPER_FORM_CLASS_RULE`) gives the page, whose sides count in the device's dots of
/// `dots_per_inch`.
pub(in crate::layout) fn markup_fit(
    quirks: &Quirks,
    size: (Length, Length),
    orientation: f_office_paint::Orientation,
    dots_per_inch: i64,
) -> MarkupFit {
    match quirks.markup_paper {
        MarkupPaper::PageInSteps => MarkupFit::PageInSteps,
        // quirk: MarkupPaper::FormWidth (src/quirks.rs)
        MarkupPaper::FormWidth => MarkupFit::FormWidth {
            form: params::PAPER_FORM_CLASS_RULE.paper(size, orientation, dots_per_inch),
        },
    }
}

/// Where a print with markup places its round balloons, right of the right edge of the text
/// column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct RoundPlaces {
    /// The start of the gray markup area.
    pub(in crate::layout) gray_start: Length,
    /// The left of a balloon's line, at its middle.
    pub(in crate::layout) left: Length,
    /// The width of a balloon from the middle of its left line to the middle of its right one.
    pub(in crate::layout) width: Length,
    /// The distance from the middle of a balloon's bottom line to the middle of the top line of
    /// the balloon stacked below it.
    pub(in crate::layout) gap: Length,
    /// The room between the bottom of a balloon's last line and the middle of its bottom line:
    /// the room above its first line, `BALLOON_TOP`.
    pub(in crate::layout) bottom: Length,
}

/// The places of the round balloons, joined to their anchors by dotted connectors, of a print
/// with markup, or none where the target draws square balloons of one-dot lines with solid
/// connectors (`BalloonShape`).
pub(in crate::layout) const fn round_balloons(quirks: &Quirks) -> Option<RoundPlaces> {
    match quirks.balloon_shape {
        BalloonShape::Square => None,
        // quirk: BalloonShape::Round (src/quirks.rs)
        BalloonShape::Round => Some(RoundPlaces {
            gray_start: params::ROUND_MARKUP_GRAY_START,
            left: params::ROUND_BALLOON_LEFT,
            width: params::ROUND_BALLOON_WIDTH,
            gap: params::ROUND_BALLOON_GAP,
            bottom: Length::from_units(params::BALLOON_TOP * crate::grid::DOT),
        }),
    }
}

/// The family of the text of a tracked change of formatting's balloon in a print with all
/// markup, where the document has no balloon text style, or none where the target shows no such
/// balloon (`FormatBalloons`).
pub(in crate::layout) const fn format_balloon_font(quirks: &Quirks) -> Option<&'static str> {
    match quirks.format_balloons {
        FormatBalloons::Hidden => None,
        // quirk: FormatBalloons::Shown (src/quirks.rs)
        FormatBalloons::Shown => Some(SEGOE_UI),
    }
}

/// The family of Word for Windows's own text in balloons where the document has no balloon
/// text style.
const SEGOE_UI: &str = "Segoe UI";

/// How the label of a comment's balloon is written where the document has no balloon text
/// style (`CommentLabel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct CommentLabelForm {
    /// The family of the label, which is bold, and of the label of a deleted cell's balloon.
    pub(in crate::layout) family: &'static str,
    /// Whether the label is a label of the comment's first paragraph, whose descent stays out
    /// of its line as a list label's does, rather than a run of its text.
    pub(in crate::layout) label: bool,
}

/// How the label of a comment's balloon in a print with markup is written (`CommentLabel`).
pub(in crate::layout) const fn comment_label(quirks: &Quirks) -> CommentLabelForm {
    match quirks.comment_label {
        CommentLabel::TimesText => CommentLabelForm {
            family: "Times New Roman",
            label: false,
        },
        // quirk: CommentLabel::SegoeLabel (src/quirks.rs)
        CommentLabel::SegoeLabel => CommentLabelForm {
            family: SEGOE_UI,
            label: true,
        },
    }
}

/// The fill of a comment's range on a line of a print with all markup (`CommentFill`), whose
/// box reaches from `top` to `bottom`, whose spacing is `spacing` and whose text's box about
/// the baseline that it draws on reaches from `text.0` to `text.1`: the fill's top and bottom,
/// and whether it reaches over the spaces at the line's end.
pub(in crate::layout) fn comment_fill(
    quirks: &Quirks,
    (top, bottom): (Length, Length),
    spacing: LineSpacing,
    text: (Length, Length),
) -> ((Length, Length), bool) {
    match quirks.comment_fill {
        CommentFill::LineBox => ((top, bottom), true),
        // quirk: CommentFill::TextBox (src/quirks.rs)
        CommentFill::TextBox => match spacing {
            LineSpacing::Exact(_) => ((top, bottom), false),
            LineSpacing::Auto(_) | LineSpacing::AtLeast(_) => (text, false),
        },
    }
}

/// The bar of a comment's bracket on a line of a print with all markup (`CommentBracket`): its
/// shape, and its top and bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum BracketBar {
    /// A bar one device dot wide from `top` to `bottom`, the line's box, inside the edges of
    /// the range's fill.
    LineBoxDot { top: Length, bottom: Length },
    /// A bar from `top` to `bottom` outside the edges of the range's fill, as wide as a line of
    /// the paper, with a serif at each end that slants into the range.
    PixelBar { top: Length, bottom: Length },
}

/// The bar of a comment's bracket on a line of a print with all markup (`CommentBracket`),
/// whose box reaches from `top` to `bottom` and which draws on the baseline `base`. `pixels`
/// gives the line's largest height above that baseline and its largest depth below it in whole
/// pixels of the layout device, over its runs, where the bar follows them; a line with no run
/// whose face gives them takes its box's.
pub(in crate::layout) fn comment_bracket(
    quirks: &Quirks,
    (top, bottom): (Length, Length),
    base: Length,
    pixels: impl FnOnce() -> Option<(Length, Length)>,
) -> BracketBar {
    match quirks.comment_bracket {
        CommentBracket::LineBoxDot => BracketBar::LineBoxDot { top, bottom },
        // quirk: CommentBracket::PixelBar (src/quirks.rs)
        CommentBracket::PixelBar => {
            let (above, below) = pixels().unwrap_or((base - top, bottom - base));
            BracketBar::PixelBar {
                top: base - above + params::BRACKET_TOP_INSET,
                bottom: base + below - params::BRACKET_BOTTOM_INSET,
            }
        }
    }
}
