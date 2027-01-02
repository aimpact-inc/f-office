//! Paragraph properties (`w:pPr`): alignment, spacing, indents, tab stops and lists.

use std::num::NonZeroU32;

use f_office_units::Length;
use f_office_units::scale::{LINE, PERCENT};
use f_office_xml::NodeId;
use f_office_xml::enumeration::{Values, another, own};

use super::border::read_borders;
use super::{
    Borders, Color, FrameMark, FramePr, NamedSides, RunProps, SetIn, overlay, read_shading,
    value_of,
};
use crate::ns::W;
use crate::numbers;
use crate::on_off::{self, off_also_for_none};
use crate::params;
use crate::reader::{PartReader, val};

/// Paragraph alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    /// Left aligned.
    Start,
    /// Centered.
    Center,
    /// Right aligned.
    End,
    /// Justified on every line except the last.
    Both,
    /// Justified as [`Self::Both`] is, except that a line with Thai text keeps its spaces from
    /// shrinking (`thaiDistribute`).
    ThaiDistribute,
}

impl Alignment {
    /// Whether a line of this alignment starts at its paragraph's indent, as a left-aligned
    /// and a justified line do.
    #[must_use]
    pub const fn starts_at_indent(self) -> bool {
        matches!(self, Self::Start | Self::Both | Self::ThaiDistribute)
    }

    /// Whether lines of this alignment other than a paragraph's last span their width.
    #[must_use]
    pub const fn justified(self) -> bool {
        matches!(self, Self::Both | Self::ThaiDistribute)
    }
}

/// Per-line alignment override for an equation (`m:oMathPara` or `m:oMath`) standing alone on a
/// `w:br`-delimited line inside a mixed paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayLineAlign {
    /// Left indent (`m:jc="left"`).
    Left,
    /// Centered independently (`m:jc="center"`).
    Center,
    /// Centered as a block left-aligned to the widest line in the contiguous group (`m:jc="centerGroup"` or omitted).
    CenterGroup,
    /// Right indent (`m:jc="right"`).
    Right,
}

impl DisplayLineAlign {
    /// Converts OMML display justification `(alignment, center_group)` into a per-line display alignment.
    #[must_use]
    pub(crate) const fn from_justification((alignment, center_group): (Alignment, bool)) -> Self {
        match (alignment, center_group) {
            (Alignment::Start, _) => Self::Left,
            (Alignment::End, _) => Self::Right,
            (_, true) => Self::CenterGroup,
            (_, false) => Self::Center,
        }
    }

    /// Converts this display alignment back to `(alignment, is_center_group)`.
    #[must_use]
    pub(crate) const fn to_justification(self) -> (Alignment, bool) {
        match self {
            Self::Left => (Alignment::Start, false),
            Self::Right => (Alignment::End, false),
            Self::Center => (Alignment::Center, false),
            Self::CenterGroup => (Alignment::Center, true),
        }
    }

    /// Physical line alignment for this display justification (OMML `left`/`right` are physical
    /// left/right even in `<w:bidi/>` paragraphs).
    #[must_use]
    pub(crate) const fn alignment(self) -> Alignment {
        match self {
            Self::Left => Alignment::Start,
            Self::Right => Alignment::End,
            Self::Center | Self::CenterGroup => Alignment::Center,
        }
    }
}

/// Document-level display-equation defaults from `w:settings/m:mathPr`
/// (`m:dispDef`, `m:defJc`, `m:lMargin`, `m:rMargin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MathDisplaySettings {
    /// Whether default display-equation placement is enabled (`m:dispDef`, default `true`).
    pub(crate) disp_def: bool,
    /// Default justification for display equations without `m:oMathParaPr/m:jc`
    /// (`m:defJc`, default [`DisplayLineAlign::CenterGroup`]).
    pub(crate) def_jc: DisplayLineAlign,
    /// Extra left margin added to display equations when `disp_def` is `true`
    /// (`m:lMargin`, default `0`).
    pub(crate) left_margin: Length,
    /// Extra right margin added to display equations when `disp_def` is `true`
    /// (`m:rMargin`, default `0`).
    pub(crate) right_margin: Length,
}

impl Default for MathDisplaySettings {
    fn default() -> Self {
        Self {
            disp_def: true,
            def_jc: DisplayLineAlign::CenterGroup,
            left_margin: Length::ZERO,
            right_margin: Length::ZERO,
        }
    }
}

/// Which of the alignments with kashidas a paragraph has (`w:jc`), or none. A justified line
/// of such a paragraph can lengthen joints between Arabic letters with kashidas, tatweel
/// glyphs (U+0640), as well as widen its spaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kashidas {
    /// An alignment without kashidas.
    None,
    /// `lowKashida`.
    Low,
    /// `mediumKashida`.
    Medium,
    /// `highKashida`.
    High,
}

/// `ST_Jc` in a paragraph's alignment, with its kashidas and whether it is `distribute`.
/// Alignments with kashidas are drawn as justified, `distribute` spans every line across all inner
/// character gaps (centering a single visible character), and `numTab` counts as not set here, so
/// that the paragraph takes its style's alignment.
pub(super) const JC: &Values<Option<(Alignment, Kashidas, bool)>> = &Values::new(&[
    own("left", Some((Alignment::Start, Kashidas::None, false))),
    own("start", Some((Alignment::Start, Kashidas::None, false))),
    own("center", Some((Alignment::Center, Kashidas::None, false))),
    own("right", Some((Alignment::End, Kashidas::None, false))),
    own("end", Some((Alignment::End, Kashidas::None, false))),
    own("both", Some((Alignment::Both, Kashidas::None, false))),
    own("distribute", Some((Alignment::Both, Kashidas::None, true))),
    another(
        "mediumKashida",
        Some((Alignment::Both, Kashidas::Medium, false)),
    ),
    another(
        "highKashida",
        Some((Alignment::Both, Kashidas::High, false)),
    ),
    another("lowKashida", Some((Alignment::Both, Kashidas::Low, false))),
    own(
        "thaiDistribute",
        Some((Alignment::ThaiDistribute, Kashidas::None, false)),
    ),
    another("numTab", None),
]);

/// The text alignment of a paragraph: the vertical alignment of the characters of its lines
/// (`w:textAlignment`, ECMA-376 Part 1, 17.3.1.39). F-Office sets every piece of a line on one
/// baseline, whatever the value; the layout warns of the values that can move a piece off it
/// ([`TextAlignment::off_baseline`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlignment {
    /// Word chooses (`auto`).
    Auto,
    /// On the baseline (`baseline`).
    Baseline,
    /// At the top of the line (`top`).
    Top,
    /// In the middle of the line (`center`).
    Center,
    /// At the bottom of the line (`bottom`).
    Bottom,
}

impl TextAlignment {
    /// Whether the value aligns the characters of a line at its top, its middle or its
    /// bottom, which on Word's pages can set a smaller run of a line off the baseline of the
    /// larger one ([`crate::Feature::TextAlignment`]).
    #[must_use]
    pub const fn off_baseline(self) -> bool {
        matches!(self, Self::Top | Self::Center | Self::Bottom)
    }
}

/// `ST_TextAlignment` in a paragraph's text alignment. Each name reads as its own case; the
/// layout, not the reader, warns of the cases that it draws on the baseline, on the lines where
/// they can move a piece.
pub(super) const TEXT_ALIGNMENT: &Values<TextAlignment> = &Values::new(&[
    own("auto", TextAlignment::Auto),
    own("baseline", TextAlignment::Baseline),
    own("top", TextAlignment::Top),
    own("center", TextAlignment::Center),
    own("bottom", TextAlignment::Bottom),
]);

/// `ST_TextboxTightWrap`: whether the lines of a paragraph take part in the tight wrap of its
/// text box (ECMA-376 Part 1, 17.3.1.40), which every value but `none` asks for some of them.
pub(super) const TIGHT_WRAP: &Values<bool> = &Values::new(&[
    own("none", false),
    own("allLines", true),
    own("firstAndLastLine", true),
    own("firstLineOnly", true),
    own("lastLineOnly", true),
]);

/// How the height of a line is computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineSpacing {
    /// A multiple of single spacing, in 240ths.
    Auto(i64),
    /// Exactly this height.
    Exact(Length),
    /// At least this height.
    AtLeast(Length),
}

impl LineSpacing {
    /// Single lines: one whole line of automatic spacing, which counts in 240ths of a line
    /// (ECMA-376 Part 1, 17.3.1.33).
    pub const SINGLE: Self = Self::Auto(LINE);
}

/// How text lines up at a tab stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKind {
    /// Text starts at the stop.
    Left,
    /// Text is centered on the stop.
    Center,
    /// Text ends at the stop.
    Right,
    /// The decimal separator sits at the stop.
    Decimal,
}

/// What a tab of `w:tabs` sets, by its kind (`ST_TabJc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TabSetting {
    /// A stop of this kind.
    Stop(TabKind),
    /// A clear of the stop at its place (`clear`).
    Clear,
    /// A bar (`bar`), which makes no stop: it draws a vertical line at its place, and a tab
    /// goes on to the next stop (ECMA-376 Part 1, 17.18.84). F-Office does not draw the line.
    Bar,
}

/// `ST_TabJc`, what a tab of `w:tabs` sets: `start` is a left stop and `end` a right one, and
/// the list tab `num` is a left stop, as Word draws it. A bar is drawn without its line. A tab
/// without a kind, or whose kind is text outside the type, is a left stop, as Word draws it.
pub(super) const TAB_KIND: &Values<TabSetting> = &Values::new(&[
    own("left", TabSetting::Stop(TabKind::Left)),
    own("start", TabSetting::Stop(TabKind::Left)),
    own("center", TabSetting::Stop(TabKind::Center)),
    own("right", TabSetting::Stop(TabKind::Right)),
    own("end", TabSetting::Stop(TabKind::Right)),
    own("decimal", TabSetting::Stop(TabKind::Decimal)),
    own("clear", TabSetting::Clear),
    own("num", TabSetting::Stop(TabKind::Left)),
    another("bar", TabSetting::Bar),
]);

/// The leader of a tab stop (`ST_TabTlc`): the character that it repeats, if any. A heavy
/// leader is drawn as an underscore.
pub(super) const TAB_LEADER: &Values<Option<char>> = &Values::new(&[
    own("none", None),
    own("dot", Some('.')),
    own("hyphen", Some('-')),
    own("underscore", Some('_')),
    another("heavy", Some('_')),
    own("middleDot", Some('\u{b7}')),
]);

/// One custom tab stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabStop {
    /// The distance from the left edge of the text column.
    pub position: Length,
    /// How text lines up at the stop.
    pub kind: TabKind,
    /// The character that fills the space before the stop, if any.
    pub leader: Option<char>,
}

/// One tab setting of a style or of direct formatting (`w:tab`): a stop, a bar tab, or a tab
/// clear, which removes the stop that an earlier level of the style cascade set at its position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabMark {
    /// A stop.
    Stop(TabStop),
    /// A bar tab (`w:val="bar"`): not a stop, but still counts as a tab setting of the paragraph.
    Bar(Length),
    /// A tab clear (`w:val="clear"`) at this distance from the left edge of the text column.
    Clear(Length),
}

impl TabMark {
    /// The distance of the stop, bar, or clear from the left edge of the text column.
    #[must_use]
    pub const fn position(&self) -> Length {
        match self {
            Self::Stop(stop) => stop.position,
            Self::Bar(position) | Self::Clear(position) => *position,
        }
    }

    /// The stop, or `None` for a bar tab or tab clear.
    #[must_use]
    pub const fn stop(&self) -> Option<TabStop> {
        match self {
            Self::Stop(stop) => Some(*stop),
            Self::Bar(_) | Self::Clear(_) => None,
        }
    }
}

/// The on and off settings of a paragraph after the cascade, each with its default where no
/// layer of the cascade sets it ([`ParaProps::flags`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each field is one on and off element of the markup"
)]
pub(crate) struct ParaFlags {
    /// `w:contextualSpacing`, off by default.
    pub(crate) contextual_spacing: bool,
    /// `w:bidi`, off by default.
    pub(crate) bidi: bool,
    /// `w:snapToGrid`, on by default.
    pub(crate) snap_to_grid: bool,
    /// `w:kinsoku`, on by default.
    pub(crate) kinsoku: bool,
    /// `w:wordWrap`, on by default.
    pub(crate) word_wrap: bool,
    /// `w:overflowPunct`, on by default.
    pub(crate) overflow_punct: bool,
    /// `w:widowControl`, on by default.
    pub(crate) widow_control: bool,
    /// `w:keepNext`, off by default.
    pub(crate) keep_next: bool,
    /// `w:autoSpaceDE`, on by default.
    pub(crate) auto_space_latin: bool,
    /// `w:autoSpaceDN`, on by default.
    pub(crate) auto_space_digits: bool,
    /// `w:keepLines`, off by default.
    pub(crate) keep_lines: bool,
    /// `w:suppressLineNumbers`, off by default.
    pub(crate) suppress_line_numbers: bool,
    /// `w:suppressAutoHyphens`, off by default.
    pub(crate) suppress_auto_hyphens: bool,
    /// `w:pageBreakBefore`, off by default.
    pub(crate) page_break_before: bool,
    /// Whether the paragraph is the empty last paragraph of a section before a new page, off
    /// by default.
    pub(crate) section_end: bool,
    /// Whether the paragraph is a continuous section end, off by default.
    pub(crate) continuous_end: bool,
    /// Whether the paragraph is the empty last paragraph of a section before a continuous
    /// section that keeps its line and stays on its page where that line has no room, off by
    /// default.
    pub(crate) section_end_stays: bool,
    /// Whether the paragraph ends a single-column section before a continuous section in a mode
    /// that drops a trailing empty line after a line break and its space after, off by default.
    pub(crate) continuous_break_end: bool,
    /// Whether the paragraph mark lies inside an open field instruction (between `begin` and
    /// `separate` or `end`), off by default.
    pub(crate) field_code_mark: bool,
    /// `w:beforeAutospacing`, off by default.
    pub(crate) before_auto: bool,
    /// `w:afterAutospacing`, off by default.
    pub(crate) after_auto: bool,
    /// `w:mirrorIndents`, off by default.
    pub(crate) mirror_indents: bool,
    /// `w:adjustRightInd`, on by default.
    pub(crate) adjust_right_indent: bool,
    /// `w:suppressOverlap`, off by default.
    pub(crate) suppress_overlap: bool,
    /// `w:textboxTightWrap` other than `none`, which it is by default.
    pub(crate) tight_wrap: bool,
}

impl ParaFlags {
    /// Whether the paragraph's empty line stays on its page also where it has no room at the
    /// page's foot: the empty paragraph that ends a section before a new page, and the one
    /// before a continuous section that the reader marks to stay.
    pub(crate) const fn stays_at_foot(self) -> bool {
        self.section_end || self.section_end_stays
    }
}

/// Internal parser-set paragraph flags packed into one byte so `ParaProps` does not grow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InternalFlags(u8);

impl InternalFlags {
    /// Paragraph ends a single-column section before a continuous section in a mode that drops a
    /// trailing empty line after a line break together with its space after.
    const CONTINUOUS_BREAK_END: u8 = 1 << 0;
    /// Paragraph mark lies inside an open field instruction (between `begin` and `separate`/`end`).
    const FIELD_CODE_MARK: u8 = 1 << 1;
    /// Paragraph carries a paragraph-level `<w:sectPr>`, so it ends in a section break rather than
    /// a paragraph mark.
    const ENDS_SECTION: u8 = 1 << 2;
    /// Empty section-ending paragraph before a new-page section still counts and draws a line
    /// number because it is the only block of its section or follows a table in a mode that keeps
    /// that line.
    const SECTION_END_LINE_NUMBER: u8 = Self::ENDS_SECTION << 1;
    /// Paragraph holds only display equations (without a list label); on natural page overflow,
    /// Word keeps its own space before above the previous paragraph's space after at the page top.
    const DISPLAY_EQUATION: u8 = Self::SECTION_END_LINE_NUMBER << 1;
    /// Paragraph ends a section before a continuous same-page section in compatibility modes
    /// below 15, where a trailing page break on its last line does not start a new page.
    const CONTINUOUS_PAGE_BREAK_END: u8 = Self::DISPLAY_EQUATION << 1;
    /// Empty paragraph that ends a section before a continuous section on the same page and
    /// keeps its line, which stays on its page also where that line has no room at the page's
    /// foot, as the reader marks it for a target where it does.
    const SECTION_END_STAYS: u8 = Self::CONTINUOUS_PAGE_BREAK_END << 1;

    pub(crate) const fn continuous_break_end(self) -> bool {
        self.0 & Self::CONTINUOUS_BREAK_END != 0
    }

    pub(crate) const fn field_code_mark(self) -> bool {
        self.0 & Self::FIELD_CODE_MARK != 0
    }

    pub(crate) const fn ends_section(self) -> bool {
        self.0 & Self::ENDS_SECTION != 0
    }

    pub(crate) const fn section_end_line_number(self) -> bool {
        self.0 & Self::SECTION_END_LINE_NUMBER != 0
    }

    pub(crate) const fn display_equation(self) -> bool {
        self.0 & Self::DISPLAY_EQUATION != 0
    }

    pub(crate) const fn continuous_page_break_end(self) -> bool {
        self.0 & Self::CONTINUOUS_PAGE_BREAK_END != 0
    }

    pub(crate) const fn section_end_stays(self) -> bool {
        self.0 & Self::SECTION_END_STAYS != 0
    }

    pub(crate) const fn set_continuous_break_end(&mut self) {
        self.0 |= Self::CONTINUOUS_BREAK_END;
    }

    pub(crate) const fn set_field_code_mark(&mut self) {
        self.0 |= Self::FIELD_CODE_MARK;
    }

    pub(crate) const fn set_ends_section(&mut self) {
        self.0 |= Self::ENDS_SECTION;
    }

    pub(crate) const fn set_section_end_line_number(&mut self) {
        self.0 |= Self::SECTION_END_LINE_NUMBER;
    }

    pub(crate) const fn set_display_equation(&mut self) {
        self.0 |= Self::DISPLAY_EQUATION;
    }

    pub(crate) const fn set_continuous_page_break_end(&mut self) {
        self.0 |= Self::CONTINUOUS_PAGE_BREAK_END;
    }

    pub(crate) const fn set_section_end_stays(&mut self) {
        self.0 |= Self::SECTION_END_STAYS;
    }

    const fn overlay(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// Paragraph properties. `None` means "not set here".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParaProps {
    /// The paragraph style ID.
    pub style: Option<String>,
    /// Alignment.
    pub alignment: Option<Alignment>,
    /// The kashidas of the alignment, which `w:jc` sets with it.
    pub kashidas: Option<Kashidas>,
    /// Whether `w:jc` is `distribute`, which spreads every line (including the last) across all
    /// inner character gaps and centers a single visible character.
    pub(crate) distribute: Option<bool>,
    /// The text alignment, the vertical alignment of the characters of the lines
    /// (`w:textAlignment`), with the part that sets it.
    pub text_alignment: Option<SetIn<TextAlignment>>,
    /// Whether the text direction (`w:textDirection`, ECMA-376 Part 1, 17.3.1.41) turns the
    /// text ([`crate::table::turns_text`]), with the part that sets it. [MS-OI29500] 2.1.63
    /// says that Word uses it only for a paragraph in a frame, and Word for Windows's pages
    /// show paragraphs elsewhere upright; F-Office lays out every paragraph upright, and the
    /// layout warns of a turned one in a frame.
    pub text_direction: Option<SetIn<bool>>,
    /// Space above the paragraph.
    pub before: Option<Length>,
    /// Space below the paragraph.
    pub after: Option<Length>,
    /// Space above the paragraph in hundredths of a line (`w:beforeLines`).
    pub(crate) before_lines: SpacingLines,
    /// Space below the paragraph in hundredths of a line (`w:afterLines`).
    pub(crate) after_lines: SpacingLines,
    /// Line spacing.
    pub line: Option<LineSpacing>,
    /// Left indent.
    pub indent_left: Option<Length>,
    /// Right indent.
    pub indent_right: Option<Length>,
    /// First line indent; negative for a hanging indent.
    pub indent_first: Option<Length>,
    /// Character-unit indents (`w:leftChars`/`w:startChars`, `w:rightChars`/`w:endChars`,
    /// `w:firstLineChars`, `w:hangingChars`) that cascade independently of twip indents.
    pub(crate) char_indents: CharIndents,
    /// Pre-resolution CP 0 run properties (e.g. a leading tracked deletion `w:del`/`w:moveFrom`
    /// or complex field boundary `w:fldChar begin` stripped during field resolution), preserved
    /// so `w:firstLineChars` and `w:hangingChars` still resolve against CP 0.
    pub(crate) first_cp_indent: Option<Box<CapturedIndentRun>>,
    /// Ignore spacing between paragraphs of the same style.
    pub contextual_spacing: Option<bool>,
    /// Whether the paragraph runs from right to left (`w:bidi`).
    pub bidi: Option<bool>,
    /// Whether the lines follow the document grid of the section (`w:snapToGrid`), which
    /// they do by default.
    pub snap_to_grid: Option<bool>,
    /// Whether East Asian line breaking keeps some characters off the start and the end of a
    /// line (`w:kinsoku`), which it does by default.
    pub kinsoku: Option<bool>,
    /// Whether Latin and Korean text wraps at word boundaries (`w:wordWrap`), which it does by
    /// default.
    pub word_wrap: Option<bool>,
    /// Whether a punctuation mark of East Asian text that does not fit at the end of a line
    /// may stand past it (`w:overflowPunct`, hanging punctuation), which it may by default.
    /// F-Office hangs no mark and warns where Word would hang one.
    pub overflow_punct: Option<SetIn<bool>>,
    /// Keep a first or a last line from standing alone on a page (`w:widowControl`).
    pub widow_control: Option<bool>,
    /// Keep the paragraph on the page of the next paragraph's start (`w:keepNext`).
    pub keep_next: Option<bool>,
    /// Add space between East Asian characters and Latin letters (`w:autoSpaceDE`).
    pub auto_space_latin: Option<bool>,
    /// Add space between East Asian characters and digits (`w:autoSpaceDN`).
    pub auto_space_digits: Option<bool>,
    /// Keep all lines of the paragraph on one page (`w:keepLines`).
    pub keep_lines: Option<bool>,
    /// Leave the paragraph's lines out of the section's line numbers
    /// (`w:suppressLineNumbers`).
    pub suppress_line_numbers: Option<bool>,
    /// Keep the words of the paragraph whole under the document's automatic hyphenation
    /// (`w:suppressAutoHyphens`).
    pub suppress_auto_hyphens: Option<bool>,
    /// Start the paragraph on a new page (`w:pageBreakBefore`).
    pub page_break_before: Option<bool>,
    /// Whether the paragraph is the empty last paragraph of a section that the next section
    /// follows on a new page, which stays on its page even where it does not fit.
    pub section_end: Option<bool>,
    /// Whether the paragraph is a continuous section end: the empty last paragraph of a
    /// section of one column before a continuous section, after a paragraph of its section,
    /// which holds nothing or only bookmarks, as the quirk `ContinuousSectionEnd` reads it.
    pub continuous_end: Option<bool>,
    /// Internal parser-set flags (`continuous_break_end` and `field_code_mark`).
    pub(crate) internal: InternalFlags,
    /// OMML display justification (`m:oMathParaPr/m:jc`, else `m:mathPr/m:defJc`) for a
    /// paragraph that holds only display equations without a list label.
    pub(crate) display_align: Option<DisplayLineAlign>,
    /// Let Word choose the space above, as for HTML.
    pub before_auto: Option<bool>,
    /// Let Word choose the space below, as for HTML.
    pub after_auto: Option<bool>,
    /// How the paragraph's automatic spacing reads: as HTML user agents space paragraphs
    /// where it is not set. Not a property of the file: the layout sets it from the document's
    /// settings and the target.
    pub html_auto_spacing: Option<HtmlAutoSpacing>,
    /// Whether the left and right indents are the inside and outside indents of mirrored
    /// pages (`w:mirrorIndents`, ECMA-376 Part 1, 17.3.1.18), which they are not by default.
    /// F-Office keeps them on the left and the right, and the layout warns of a paragraph whose
    /// two indents differ.
    pub mirror_indents: Option<SetIn<bool>>,
    /// Whether the right indent moves to the section's grid of characters
    /// (`w:adjustRightInd`, 17.3.1.1), which it does by default. F-Office keeps the right
    /// indent as set, and the layout warns of a paragraph in a section with a grid of
    /// characters.
    pub adjust_right_indent: Option<SetIn<bool>>,
    /// Whether the paragraph's frame must not overlap other frames (`w:suppressOverlap`,
    /// 17.3.1.36), which it may by default. F-Office does not move such a frame, and the layout
    /// warns of one that overlaps another frame of its page.
    pub suppress_overlap: Option<SetIn<bool>>,
    /// Whether the paragraph's lines take part in the tight wrap of its text box
    /// (`w:textboxTightWrap` other than `none`, 17.3.1.40), which they do not by default.
    /// F-Office wraps text around the box's rectangle, and the layout warns of such a
    /// paragraph in a text box.
    pub tight_wrap: Option<SetIn<bool>>,
    /// The HTML div that holds the paragraph (`w:divId`, 17.3.1.10), by its ID in the web
    /// settings part. Word adds the margins and borders of the div and of its outer divs to
    /// the paragraph; F-Office leaves them out, and the layout warns of a paragraph of a div
    /// that has any ([`crate::web_settings::HtmlDivs`]).
    pub div: Option<SetIn<i64>>,
    /// The outline level (`w:outlineLvl`, ECMA-376 Part 1, 17.3.1.20): 0 for a heading of the
    /// top level to 8, and 9 for body text, which has no level. Only the outline of a viewer
    /// reads it.
    pub outline_level: Option<u8>,
    /// Custom tab settings, sorted by position. A tab clear removes an inherited stop; after
    /// the cascade only the clears of the document's defaults stay, with no stop to remove
    /// ([`ParaProps::tab_stops`]).
    pub tabs: Vec<TabMark>,
    /// Paragraph borders. `None` means "not set here". They are boxed, since most paragraphs
    /// have none.
    pub borders: Option<Box<Borders>>,
    /// The sides of the paragraph's borders by name, which the cascade overlays side by side
    /// ([`NamedSides`]); `None` where no level names a side. Boxed, as `borders` is.
    pub named_sides: Option<Box<NamedSides>>,
    /// The fill behind the paragraph (`w:shd`).
    pub shading: Option<Color>,
    /// The list reference (`w:numId`): the list of the paragraph, or the removal of its
    /// styles' list.
    pub numbering: Option<ListRef>,
    /// The list level (`w:ilvl`), which a style can set apart from the list, as one style
    /// names the list and a style based on it names the level.
    pub numbering_level: Option<ListLevel>,
    /// The frame that takes the paragraph out of the text flow (`w:framePr`). It is boxed,
    /// since most paragraphs have none.
    pub frame: Option<Box<FramePr>>,
    /// Properties of the paragraph mark, which size an empty paragraph.
    pub mark: RunProps,
    /// The character style of the paragraph mark (`w:rStyle` in `w:pPr/w:rPr`). Few
    /// paragraphs have one, so it is a boxed text, which keeps paragraphs small.
    pub mark_style: Option<Box<str>>,
    /// The tracked change of the paragraph mark (`w:ins` or `w:del` in `w:pPr/w:rPr`).
    pub mark_change: Option<MarkChange>,
    /// The direct properties before a tracked change of them (`w:pPrChange/w:pPr`), which
    /// number the paragraph in the original text.
    pub original: Option<Box<ParaProps>>,
    /// The author and the date of the tracked change of the direct properties
    /// (`w:pPrChange`).
    pub(crate) original_by: Option<Box<crate::body::ChangeBy>>,
    /// The tracked change of the paragraph mark's properties (`w:rPrChange` in `w:pPr/w:rPr`).
    pub(crate) mark_format_change: Option<Box<crate::body::RunChange>>,
}

/// A tracked change of a paragraph mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkChange {
    /// The mark is new (`w:ins` or `w:moveTo`), so the paragraph is not in the original text.
    Inserted,
    /// The mark is gone (`w:del` or `w:moveFrom`), so the paragraph is not in the new text.
    Deleted,
}

impl ParaProps {
    /// The paragraph's borders, when it has any.
    #[must_use]
    pub fn borders(&self) -> Option<Borders> {
        self.borders.as_deref().copied()
    }

    /// The paragraph's borders, when it has any, for a target's own rules for them.
    pub(crate) fn borders_mut(&mut self) -> Option<&mut Borders> {
        self.borders.as_deref_mut()
    }

    /// Whether the paragraph has a non-zero border descriptor (`w:pBdr` with any visible side,
    /// `w:val="nil"`, or `w:val="none"` with `w:space > 0`), which suppresses pre-mode-15
    /// 512-character text-piece splits.
    #[must_use]
    pub fn has_border_descriptor(&self) -> bool {
        self.borders
            .as_deref()
            .is_some_and(|b| b.has_visible_side())
            || self
                .named_sides
                .as_deref()
                .is_some_and(|sides| sides.has_non_zero_side())
    }

    /// Takes the paragraph's borders side by side, each side from the nearest level of the
    /// cascade that names it ([`NamedSides::borders`]), in place of the whole `w:pBdr` of the
    /// nearest level that has one, for a target whose paragraphs take them so
    /// (`BorderSides::EachSide`).
    pub fn take_border_sides(&mut self) {
        self.borders = self
            .named_sides
            .as_deref()
            .map(|sides| Box::new(sides.borders()));
    }

    /// Makes the paragraph's frame, unless it is a drop cap, one that makes no frame
    /// ([`FrameMark::Plain`]), so that the paragraph stays in the flow, for a paragraph in a
    /// table cell on a target whose cells hold no frames (`CellFrames::InFlow`).
    pub(crate) fn plain_cell_frame(&mut self) {
        if let Some(frame) = self.frame.as_deref_mut().filter(|frame| !frame.drop_cap) {
            frame.mark = FrameMark::Plain;
        }
    }

    /// Drops the top and bottom [none borders](super::Border::none) of the paragraph's borders,
    /// for a target whose paragraphs drop them (`NoneBorders::Dropped`).
    pub fn drop_none_borders(&mut self) {
        if let Some(borders) = self.borders.as_deref_mut() {
            *borders = borders.without_none();
        }
    }

    /// Cuts the line of each side of the paragraph's borders to whole twips, for a target that
    /// holds the width of a paragraph's border in whole twips (`BorderWidthUnit::WholeTwips`).
    pub fn cut_border_widths(&mut self) {
        if let Some(borders) = self.borders.as_deref_mut() {
            *borders = borders.in_whole_twips();
        }
    }

    /// Draws each side of a 3-D style of the paragraph's borders as one line, for a target that
    /// draws them so (`ThreeDBorders::OneLine`).
    pub fn draw_three_d_borders_as_lines(&mut self) {
        if let Some(borders) = self.borders.as_deref_mut() {
            *borders = borders.as_one_line();
        }
    }

    /// Drops the side of the paragraph's borders between the paragraphs of a group, for a target
    /// that does not draw it (`BetweenBorders::Dropped`), and returns whether the side had a line.
    pub fn drop_between_border(&mut self) -> bool {
        self.borders
            .as_deref_mut()
            .and_then(|borders| borders.between.take())
            .is_some()
    }

    /// Drops the paragraph's borders, for the empty paragraph that ends a section before a new
    /// page on a target that draws no border for it (`SectionEndBorders::Dropped`).
    pub fn drop_borders(&mut self) {
        self.borders = None;
    }

    /// The indents of the left and the right side of the page, and whether the first line's
    /// indent lies at the right. `w:left` (`w:start`) indents the side where the paragraph's
    /// lines start and `w:right` (`w:end`) the other side, so the two swap sides in a
    /// right-to-left paragraph (`w:bidi`), and its first line's indent lies at the right.
    #[must_use]
    pub fn side_indents(&self) -> (Length, Length, bool) {
        let start = self.indent_left.unwrap_or(Length::ZERO);
        let end = self.indent_right.unwrap_or(Length::ZERO);
        if self.flags().bidi {
            (end, start, true)
        } else {
            (start, end, false)
        }
    }

    /// Whether this paragraph uses distributed alignment (`w:jc="distribute"`).
    #[must_use]
    pub(crate) fn is_distributed(&self) -> bool {
        self.distribute == Some(true)
    }

    /// Overlays `other` on `self`: every property set in `other` wins. It names each field of
    /// `other`, so that a new field does not compile until it is overlaid here.
    pub fn apply(&mut self, other: &Self) {
        let Self {
            style,
            alignment: _,
            kashidas: _,
            distribute: _,
            text_alignment: _,
            text_direction: _,
            before: _,
            after: _,
            before_lines: _,
            after_lines: _,
            line: _,
            indent_left: _,
            indent_right: _,
            indent_first: _,
            char_indents: _,
            first_cp_indent: _,
            contextual_spacing: _,
            bidi: _,
            snap_to_grid: _,
            kinsoku: _,
            word_wrap: _,
            overflow_punct: _,
            widow_control: _,
            keep_next: _,
            auto_space_latin: _,
            auto_space_digits: _,
            keep_lines: _,
            suppress_line_numbers: _,
            suppress_auto_hyphens: _,
            page_break_before: _,
            section_end: _,
            continuous_end: _,
            internal: _,
            display_align: _,
            before_auto: _,
            after_auto: _,
            html_auto_spacing: _,
            mirror_indents: _,
            adjust_right_indent: _,
            suppress_overlap: _,
            tight_wrap: _,
            div,
            outline_level,
            tabs,
            borders,
            named_sides,
            shading,
            numbering,
            numbering_level,
            frame,
            mark,
            mark_style,
            mark_change,
            // The properties before a tracked change of them belong to the direct properties
            // that hold them, and the cascade does not overlay them.
            original: _,
            original_by: _,
            mark_format_change: _,
        } = other;
        overlay(&mut self.style, style.as_ref());
        self.apply_alignment(other);
        self.apply_spacing(other);
        self.apply_indents(other);
        self.apply_flag_fields(other);
        overlay(&mut self.div, div.as_ref());
        overlay(&mut self.outline_level, outline_level.as_ref());
        overlay(&mut self.borders, borders.as_ref());
        NamedSides::overlay(&mut self.named_sides, named_sides.as_deref());
        overlay(&mut self.shading, shading.as_ref());
        overlay(&mut self.numbering, numbering.as_ref());
        overlay(&mut self.numbering_level, numbering_level.as_ref());
        FramePr::overlay(&mut self.frame, frame.as_deref());
        self.apply_tabs(tabs);
        self.mark.apply(mark);
        overlay(&mut self.mark_style, mark_style.as_ref());
        overlay(&mut self.mark_change, mark_change.as_ref());
    }

    /// Overlays alignment, kashida, distribute, text-alignment, and text-direction fields.
    fn apply_alignment(&mut self, other: &Self) {
        overlay(&mut self.alignment, other.alignment.as_ref());
        overlay(&mut self.kashidas, other.kashidas.as_ref());
        overlay(&mut self.distribute, other.distribute.as_ref());
        overlay(&mut self.text_alignment, other.text_alignment.as_ref());
        overlay(&mut self.text_direction, other.text_direction.as_ref());
    }

    /// Overlays paragraph and line spacing fields from `other`.
    fn apply_spacing(&mut self, other: &Self) {
        overlay(&mut self.before, other.before.as_ref());
        overlay(&mut self.after, other.after.as_ref());
        self.before_lines.overlay(other.before_lines);
        self.after_lines.overlay(other.after_lines);
        overlay(&mut self.line, other.line.as_ref());
    }

    /// Overlays the indents of `other` onto `self`. `w:numId="0"` resets inherited left and
    /// first-line indents at any layer of the cascade, even when no ancestor names a list, while
    /// preserving right indent and `other`'s own `w:ind` values.
    fn apply_indents(&mut self, other: &Self) {
        if other.numbering == Some(ListRef::Removed) {
            self.indent_left = None;
            self.indent_first = None;
            self.char_indents.clear_list_indents();
        }
        overlay(&mut self.indent_left, other.indent_left.as_ref());
        overlay(&mut self.indent_right, other.indent_right.as_ref());
        overlay(&mut self.indent_first, other.indent_first.as_ref());
        self.char_indents.overlay(other.char_indents);
    }

    /// Overlays the on/off flag fields of `other` onto `self`.
    fn apply_flag_fields(&mut self, other: &Self) {
        overlay(
            &mut self.contextual_spacing,
            other.contextual_spacing.as_ref(),
        );
        overlay(&mut self.snap_to_grid, other.snap_to_grid.as_ref());
        overlay(&mut self.kinsoku, other.kinsoku.as_ref());
        overlay(&mut self.word_wrap, other.word_wrap.as_ref());
        overlay(&mut self.overflow_punct, other.overflow_punct.as_ref());
        overlay(&mut self.bidi, other.bidi.as_ref());
        overlay(&mut self.widow_control, other.widow_control.as_ref());
        overlay(&mut self.keep_next, other.keep_next.as_ref());
        overlay(&mut self.auto_space_latin, other.auto_space_latin.as_ref());
        overlay(
            &mut self.auto_space_digits,
            other.auto_space_digits.as_ref(),
        );
        overlay(&mut self.keep_lines, other.keep_lines.as_ref());
        overlay(
            &mut self.suppress_line_numbers,
            other.suppress_line_numbers.as_ref(),
        );
        overlay(
            &mut self.suppress_auto_hyphens,
            other.suppress_auto_hyphens.as_ref(),
        );
        overlay(
            &mut self.page_break_before,
            other.page_break_before.as_ref(),
        );
        overlay(&mut self.section_end, other.section_end.as_ref());
        overlay(&mut self.continuous_end, other.continuous_end.as_ref());
        self.internal.overlay(other.internal);
        overlay(&mut self.display_align, other.display_align.as_ref());
        overlay(&mut self.before_auto, other.before_auto.as_ref());
        overlay(&mut self.after_auto, other.after_auto.as_ref());
        overlay(
            &mut self.html_auto_spacing,
            other.html_auto_spacing.as_ref(),
        );
        overlay(&mut self.mirror_indents, other.mirror_indents.as_ref());
        overlay(
            &mut self.adjust_right_indent,
            other.adjust_right_indent.as_ref(),
        );
        overlay(&mut self.suppress_overlap, other.suppress_overlap.as_ref());
        overlay(&mut self.tight_wrap, other.tight_wrap.as_ref());
    }

    /// Overlays the tab settings `tabs` on the tab settings: each stop replaces any stop at its
    /// position without disturbing a bar tab there, each bar tab keeps any inherited stop at its
    /// position, and a clear removes every mark at its position.
    fn apply_tabs(&mut self, tabs: &[TabMark]) {
        for mark in tabs {
            match mark {
                TabMark::Stop(_) => {
                    self.tabs.retain(|t| {
                        t.position() != mark.position() || matches!(t, TabMark::Bar(_))
                    });
                    self.tabs.push(*mark);
                }
                TabMark::Bar(_) => {
                    self.tabs.retain(|t| {
                        t.position() != mark.position() || !matches!(t, TabMark::Bar(_))
                    });
                    self.tabs.push(*mark);
                }
                TabMark::Clear(_) => {
                    self.tabs.retain(|t| t.position() != mark.position());
                }
            }
        }
        self.tabs.sort_by_key(TabMark::position);
    }

    /// The custom tab stops, by position: the settings without their bar tabs or tab clears.
    pub fn tab_stops(&self) -> impl Iterator<Item = TabStop> + '_ {
        self.tabs.iter().filter_map(TabMark::stop)
    }

    /// Whether the paragraph's resolved tab settings consist of a single non-clear tab mark and
    /// that mark is a decimal stop (`TabKind::Decimal`), counting bar tabs as tab marks.
    #[must_use]
    pub(crate) fn has_sole_decimal_tab(&self) -> bool {
        let mut marks = self
            .tabs
            .iter()
            .filter(|mark| !matches!(mark, TabMark::Clear(_)));
        matches!(
            (marks.next(), marks.next()),
            (Some(TabMark::Stop(stop)), None) if stop.kind == TabKind::Decimal
        )
    }

    /// The space above the paragraph after automatic spacing.
    #[must_use]
    pub fn space_before(&self) -> Length {
        let automatic = self.html_auto_spacing.unwrap_or_default().automatic();
        auto_or(self.flags().before_auto, self.before, automatic)
    }

    /// The space below the paragraph after automatic spacing.
    #[must_use]
    pub fn space_after(&self) -> Length {
        let automatic = self.html_auto_spacing.unwrap_or_default().automatic();
        auto_or(self.flags().after_auto, self.after, automatic)
    }

    /// Resolves non-zero `w:beforeLines` and `w:afterLines` against `unit` (the section's
    /// document-grid line pitch on a typed grid, or 12 pt otherwise), overriding `before` and
    /// `after` on each side where the line count is positive.
    pub(crate) fn resolve_line_spacing(&mut self, unit: Length) {
        if let Some(lines) = self.before_lines.positive() {
            self.before = Some(lines_to_length(unit, lines));
        }
        if let Some(lines) = self.after_lines.positive() {
            self.after = Some(lines_to_length(unit, lines));
        }
    }

    /// Resolves non-zero `<w:ind>` character-unit attributes against `normal_unit` (for
    /// `leftChars`/`startChars` and `rightChars`/`endChars`) and `first_run_unit` (for
    /// `firstLineChars` and `hangingChars`), overriding twip indents where non-zero.
    ///
    /// Whenever a hanging indent is active (from `hangingChars` or from twip `w:hanging`),
    /// `leftChars` specifies line 1's left position (0 when `hangingChars` is active without a
    /// non-zero `leftChars`, ignoring `w:left` twips) and continuation lines indent by the
    /// hanging amount past line 1.
    pub(crate) fn resolve_char_indents(&mut self, normal_unit: Length, first_run_unit: Length) {
        let left_chars = self
            .char_indents
            .left
            .filter(|&chars| chars != 0)
            .map(|chars| chars_to_length(normal_unit, chars));
        if let Some(chars) = self.char_indents.right.filter(|&chars| chars != 0) {
            self.indent_right = Some(chars_to_length(normal_unit, chars));
        }
        match self.char_indents.first {
            Some(FirstLineChars::Hanging(chars)) => {
                let hanging = chars_to_length(first_run_unit, chars);
                let line_one = left_chars.unwrap_or(Length::ZERO);
                self.indent_left = Some(line_one + hanging);
                self.indent_first = Length::ZERO.checked_sub(hanging);
            }
            Some(FirstLineChars::FirstLine(chars)) => {
                if let Some(left) = left_chars {
                    self.indent_left = Some(left);
                }
                self.indent_first = Some(chars_to_length(first_run_unit, chars));
            }
            Some(FirstLineChars::Clear) | None => {
                if let Some(left) = left_chars {
                    let hanging = self
                        .indent_first
                        .filter(|first| first.units() < 0)
                        .and_then(|first| Length::ZERO.checked_sub(first))
                        .unwrap_or(Length::ZERO);
                    self.indent_left = Some(left + hanging);
                }
            }
        }
    }

    /// The on and off settings of the paragraph, each with its default where it is not set.
    /// After the cascade, these are the paragraph's settings; no other place applies their
    /// defaults.
    #[must_use]
    pub(crate) fn flags(&self) -> ParaFlags {
        let on = |value: Option<bool>| value.unwrap_or(true);
        let off = |value: Option<bool>| value.unwrap_or(false);
        ParaFlags {
            contextual_spacing: off(self.contextual_spacing),
            bidi: off(self.bidi),
            snap_to_grid: on(self.snap_to_grid),
            kinsoku: on(self.kinsoku),
            word_wrap: on(self.word_wrap),
            overflow_punct: on(value_of(self.overflow_punct.as_ref())),
            widow_control: on(self.widow_control),
            keep_next: off(self.keep_next),
            auto_space_latin: on(self.auto_space_latin),
            auto_space_digits: on(self.auto_space_digits),
            keep_lines: off(self.keep_lines),
            suppress_line_numbers: off(self.suppress_line_numbers),
            suppress_auto_hyphens: off(self.suppress_auto_hyphens),
            page_break_before: off(self.page_break_before),
            section_end: off(self.section_end),
            continuous_end: off(self.continuous_end),
            section_end_stays: self.internal.section_end_stays(),
            continuous_break_end: self.internal.continuous_break_end(),
            field_code_mark: self.internal.field_code_mark(),
            before_auto: off(self.before_auto),
            after_auto: off(self.after_auto),
            mirror_indents: off(value_of(self.mirror_indents.as_ref())),
            adjust_right_indent: on(value_of(self.adjust_right_indent.as_ref())),
            suppress_overlap: off(value_of(self.suppress_overlap.as_ref())),
            tight_wrap: off(value_of(self.tight_wrap.as_ref())),
        }
    }

    /// Reads a `w:pPr` element.
    pub(crate) fn read(reader: &mut PartReader, ppr: NodeId) -> Self {
        let mut props = Self::default();
        props.read_into(reader, ppr);
        props
    }

    /// Reads the children of a `w:pPr` element into `self`, letting later siblings override
    /// earlier ones.
    pub(crate) fn read_into(&mut self, reader: &mut PartReader, ppr: NodeId) {
        for child in reader.doc.child_elements(ppr) {
            self.read_child(reader, child);
        }
    }

    /// The alignment of `w:jc`, the kashidas that come with it, and whether it is `distribute`.
    fn read_alignment(&mut self, reader: &mut PartReader, child: NodeId) {
        let jc = reader.enumeration(child, "val", JC).flatten();
        self.alignment = jc.map(|(alignment, _, _)| alignment);
        self.kashidas = jc.map(|(_, kashidas, _)| kashidas);
        self.distribute = jc.map(|(_, _, distribute)| distribute);
    }

    fn read_child(&mut self, reader: &mut PartReader, child: NodeId) {
        let doc = reader.doc;
        let Some(element) = doc.element(child) else {
            return;
        };
        match element.name.local {
            "pStyle" => self.style = val(doc, child).map(str::to_owned),
            "jc" => self.read_alignment(reader, child),
            "textAlignment" => {
                self.text_alignment = reader
                    .enumeration(child, "val", TEXT_ALIGNMENT)
                    .map(|alignment| SetIn::read(alignment, reader));
            }
            "textDirection" => {
                self.text_direction = reader
                    .or_missing(child, "val", crate::table::turns_text)
                    .map(|turned| SetIn::read(turned, reader));
            }
            "spacing" => self.read_spacing(reader, child),
            "ind" => self.read_indent(reader, child),
            "tabs" => self.tabs = read_tabs(reader, child),
            "pBdr" => {
                let (borders, sides) = read_borders(reader, child);
                self.borders = Some(Box::new(borders));
                self.named_sides = Some(Box::new(sides));
            }
            "shd" => self.shading = read_shading(reader, child),
            "numPr" => {
                let (list, level) = read_numbering(reader, child);
                self.numbering = list.or(self.numbering.take());
                self.numbering_level = level.or(self.numbering_level);
            }
            "framePr" => self.frame = Some(Box::new(FramePr::read(reader, child))),
            "pPrChange" => self.read_change(reader, child),
            "contextualSpacing" => self.contextual_spacing = Some(off_also_for_none(doc, child)),
            "snapToGrid" => self.snap_to_grid = Some(off_also_for_none(doc, child)),
            "kinsoku" => self.kinsoku = Some(off_also_for_none(doc, child)),
            "wordWrap" => self.word_wrap = Some(off_also_for_none(doc, child)),
            "overflowPunct" => {
                self.overflow_punct = Some(SetIn::read(off_also_for_none(doc, child), reader));
            }
            "bidi" => self.bidi = Some(off_also_for_none(doc, child)),
            "widowControl" => self.widow_control = Some(off_also_for_none(doc, child)),
            "keepNext" => self.keep_next = Some(off_also_for_none(doc, child)),
            "autoSpaceDE" => self.auto_space_latin = Some(off_also_for_none(doc, child)),
            "autoSpaceDN" => self.auto_space_digits = Some(off_also_for_none(doc, child)),
            "keepLines" => self.keep_lines = Some(off_also_for_none(doc, child)),
            "suppressLineNumbers" => {
                self.suppress_line_numbers = Some(off_also_for_none(doc, child));
            }
            "suppressAutoHyphens" => {
                self.suppress_auto_hyphens = Some(off_also_for_none(doc, child));
            }
            "pageBreakBefore" => self.page_break_before = Some(off_also_for_none(doc, child)),
            "mirrorIndents" => {
                self.mirror_indents = Some(SetIn::read(off_also_for_none(doc, child), reader));
            }
            "adjustRightInd" => {
                self.adjust_right_indent = Some(SetIn::read(off_also_for_none(doc, child), reader));
            }
            "suppressOverlap" => {
                self.suppress_overlap = Some(SetIn::read(off_also_for_none(doc, child), reader));
            }
            "textboxTightWrap" => {
                self.tight_wrap = reader
                    .enumeration(child, "val", TIGHT_WRAP)
                    .map(|wraps| SetIn::read(wraps, reader));
            }
            "divId" => {
                self.div = reader
                    .number(child, "val", numbers::ANY)
                    .map(|div| SetIn::read(div, reader));
            }
            "outlineLvl" => {
                self.outline_level =
                    reader.number(child, "val", 0..=i64::from(params::BODY_TEXT_OUTLINE_LEVEL));
            }
            "rPr" => {
                self.mark = RunProps::read(reader, child);
                self.mark_format_change = crate::body::RunChange::read(reader, child, &self.mark);
                self.mark_style = doc
                    .child(child, W, "rStyle")
                    .and_then(|s| doc.attribute(s, Some(W), "val"))
                    .map(Box::from);
                let changed =
                    |names: [&str; 2]| names.iter().any(|n| doc.child(child, W, n).is_some());
                self.mark_change = if changed(["del", "moveFrom"]) {
                    Some(MarkChange::Deleted)
                } else if changed(["ins", "moveTo"]) {
                    Some(MarkChange::Inserted)
                } else {
                    None
                };
            }
            "sectPr" => self.internal.set_ends_section(),
            _ => {}
        }
    }

    /// Reads a tracked change of the direct properties (`w:pPrChange`): the properties before
    /// it, its author and its date.
    fn read_change(&mut self, reader: &mut PartReader, change: NodeId) {
        let doc = reader.doc;
        self.original = doc
            .child(change, W, "pPr")
            .map(|ppr| Box::new(Self::read(reader, ppr)));
        self.original_by = Some(Box::new(crate::body::ChangeBy::read(doc, change)));
    }

    fn read_spacing(&mut self, reader: &mut PartReader, node: NodeId) {
        let doc = reader.doc;
        if let Some(before) = reader.twips(node, "before") {
            self.before = Some(before);
        }
        if let Some(after) = reader.twips(node, "after") {
            self.after = Some(after);
        }
        self.read_spacing_lines(reader, node);
        let flag = |name| {
            doc.attribute(node, Some(W), name)
                .map(|v| on_off::read(v) != Some(false))
        };
        if let Some(auto) = flag("beforeAutospacing") {
            self.before_auto = Some(auto);
        }
        if let Some(auto) = flag("afterAutospacing") {
            self.after_auto = Some(auto);
        }
        let rule = reader
            .enumeration(node, "lineRule", LINE_RULE)
            .unwrap_or(LineRule::Auto);
        // The value is in twips or a universal measure such as `12.95pt`, which a Strict
        // document has (ECMA-376 Part 1, 17.3.1.33 and 22.9.2.15); for the rule `auto`, its
        // twips are 240ths of a line.
        if let Some(line) = reader.line(node, "line") {
            self.line = match rule {
                LineRule::Exact => Length::from_twips(line.abs()).map(LineSpacing::Exact),
                LineRule::AtLeast => Length::from_twips(line).map(LineSpacing::AtLeast),
                LineRule::Auto => Some(LineSpacing::Auto(reader.bounded_line_multiple(line))),
            };
        }
    }

    fn read_spacing_lines(&mut self, reader: &mut PartReader, node: NodeId) {
        if let Some(before) = reader.number::<i32>(node, "beforeLines", numbers::NOT_NEGATIVE) {
            self.before_lines = SpacingLines::of(before);
        }
        if let Some(after) = reader.number::<i32>(node, "afterLines", numbers::NOT_NEGATIVE) {
            self.after_lines = SpacingLines::of(after);
        }
    }

    fn read_indent(&mut self, reader: &mut PartReader, node: NodeId) {
        let left = reader
            .twips(node, "left")
            .or_else(|| reader.twips(node, "start"));
        let right = reader
            .twips(node, "right")
            .or_else(|| reader.twips(node, "end"));
        if left.is_some() {
            self.indent_left = left;
        }
        if right.is_some() {
            self.indent_right = right;
        }
        if let Some(first) = reader.twips(node, "firstLine") {
            self.indent_first = Some(first);
        }
        if let Some(hanging) = reader.twips(node, "hanging") {
            self.indent_first = Length::ZERO.checked_sub(hanging);
        }
        self.read_indent_chars(reader, node);
    }

    fn read_indent_chars(&mut self, reader: &mut PartReader, node: NodeId) {
        if let Some(left) = reader
            .number::<i32>(node, "startChars", numbers::ANY)
            .or_else(|| reader.number::<i32>(node, "leftChars", numbers::ANY))
        {
            self.char_indents.left = Some(left);
        }
        if let Some(right) = reader
            .number::<i32>(node, "endChars", numbers::ANY)
            .or_else(|| reader.number::<i32>(node, "rightChars", numbers::ANY))
        {
            self.char_indents.right = Some(right);
        }
        let first = reader.number::<i32>(node, "firstLineChars", numbers::ANY);
        let hanging = reader.number::<i32>(node, "hangingChars", numbers::ANY);
        if let Some(kind) = first_line_chars_from(first, hanging) {
            self.char_indents.first = Some(kind);
        }
    }
}

/// A list reference (`w:numId` of a paragraph's or a style's `w:numPr`): the list instance whose
/// paragraphs the paragraph joins, or the removal of the list that its styles give it.
/// ECMA-376 17.9.18 has the ID 0 never point to a list instance and only remove the numbering,
/// so an instance that a numbering part defines with the ID 0 numbers no paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListRef {
    /// The ID 0: the paragraph is in no list, also when one of its styles names a list.
    Removed,
    /// The ID of a list instance (`w:num w:numId`).
    Id(NonZeroU32),
}

impl ListRef {
    /// The list reference of the list ID `id`.
    #[must_use]
    pub fn of(id: u32) -> Self {
        NonZeroU32::new(id).map_or(Self::Removed, Self::Id)
    }

    /// The ID of the list instance, or `None` when the reference removes the list.
    #[must_use]
    pub const fn id(self) -> Option<NonZeroU32> {
        match self {
            Self::Removed => None,
            Self::Id(id) => Some(id),
        }
    }
}

/// The list reference and the level of `w:numPr`, each of which may be missing. Both read as
/// numbers through the one reader (`ST_DecimalNumber`), and the level as the part's reader
/// reads a list level.
fn read_numbering(reader: &mut PartReader, node: NodeId) -> (Option<ListRef>, Option<ListLevel>) {
    let doc = reader.doc;
    let list = doc
        .child(node, W, "numId")
        .and_then(|n| reader.number(n, "val", numbers::NOT_NEGATIVE))
        .map(ListRef::of);
    let ilvl = doc
        .child(node, W, "ilvl")
        .and_then(|n| read_list_level(reader, n));
    (list, ilvl)
}

/// A paragraph's level in its list (`w:ilvl` of `w:numPr`), as the document's target reads
/// its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListLevel {
    /// The level of this index, which counts from 0.
    At(usize),
    /// No level: the paragraph shows no number and takes no property of its list's levels.
    Unnumbered,
}

impl ListLevel {
    /// The level of a paragraph that names a list and no level.
    pub const FIRST: Self = Self::At(0);

    /// The index of the level, or `None` for a paragraph without a number.
    #[must_use]
    pub const fn index(self) -> Option<usize> {
        match self {
            Self::At(index) => Some(index),
            Self::Unnumbered => None,
        }
    }
}

/// The list level of the value of `node`'s `w:val`, read as the part's reader reads a list
/// level.
fn read_list_level(reader: &mut PartReader, node: NodeId) -> Option<ListLevel> {
    reader.list_levels().read(reader, node)
}

/// Reads `w:tabs`, sorted by position. Bar tabs are kept as [`TabMark::Bar`] so callers can see
/// whether a paragraph holds non-stop tab marks without treating them as tab stops.
fn read_tabs(reader: &mut PartReader, node: NodeId) -> Vec<TabMark> {
    let doc = reader.doc;
    let mut tabs: Vec<TabMark> = doc
        .child_elements(node)
        .filter(|tab| doc.is(*tab, W, "tab"))
        .filter_map(|tab| {
            let position = reader.twips(tab, "pos")?;
            let setting = reader
                .enumeration(tab, "val", TAB_KIND)
                .unwrap_or(TabSetting::Stop(TabKind::Left));
            let leader = reader.enumeration(tab, "leader", TAB_LEADER).flatten();
            match setting {
                TabSetting::Stop(kind) => Some(TabMark::Stop(TabStop {
                    position,
                    kind,
                    leader,
                })),
                TabSetting::Clear => Some(TabMark::Clear(position)),
                TabSetting::Bar => Some(TabMark::Bar(position)),
            }
        })
        .collect();
    tabs.sort_by_key(TabMark::position);
    tabs
}

/// The `automatic` space where automatic spacing is on, whatever the given value says.
fn auto_or(auto: bool, given: Option<Length>, automatic: Length) -> Length {
    if auto {
        automatic
    } else {
        given.unwrap_or(Length::ZERO)
    }
}

/// How a document reads automatic paragraph spacing (`w:beforeAutospacing`,
/// `w:afterAutospacing`): its HTML auto spacing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HtmlAutoSpacing {
    /// As HTML user agents space paragraphs: 14 pt above and below, the larger of two spaces
    /// that meet, and no automatic space at the top of the document, at the top and end of a
    /// table cell, or between two paragraphs of one list.
    #[default]
    Html,
    /// As fixed values, which the compatibility option `w:doNotUseHTMLParagraphAutoSpacing`
    /// asks for (ECMA-376 Part 4, 14.8.3.15): 5 pt above and below, the sum of two spaces that
    /// meet, and every automatic space kept.
    Fixed,
}

impl HtmlAutoSpacing {
    /// The reading where the option `w:doNotUseHTMLParagraphAutoSpacing` is set (`set`) or not.
    #[must_use]
    pub const fn of(set: bool) -> Self {
        if set { Self::Fixed } else { Self::Html }
    }

    /// The space that automatic spacing gives above or below a paragraph.
    #[must_use]
    pub const fn automatic(self) -> Length {
        Length::from_units(
            match self {
                Self::Html => params::AUTOMATIC_SPACING,
                Self::Fixed => params::FIXED_AUTOMATIC_SPACING,
            } * Length::UNITS_PER_TWIP,
        )
    }

    /// The space between two paragraphs from the space `after` the first and the space
    /// `before` the second: the larger of the two, or their sum in the fixed reading.
    #[must_use]
    pub fn space_between(self, after: Length, before: Length) -> Length {
        match self {
            Self::Html => after.max(before),
            Self::Fixed => after + before,
        }
    }

    /// Whether automatic spacing is left out above the first paragraph of the document, at the
    /// top and end of a table cell and between two paragraphs of one list.
    #[must_use]
    pub const fn drops_automatic_spacing(self) -> bool {
        matches!(self, Self::Html)
    }
}

/// The rule of a paragraph's line spacing (`ST_LineSpacingRule`): a multiple of single
/// spacing, an exact height or a least height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineRule {
    Auto,
    Exact,
    AtLeast,
}

/// `ST_LineSpacingRule`; a missing rule is `auto`.
pub(super) const LINE_RULE: &Values<LineRule> = &Values::new(&[
    own("auto", LineRule::Auto),
    own("exact", LineRule::Exact),
    own("atLeast", LineRule::AtLeast),
]);

/// Optional `w:beforeLines` / `w:afterLines` count in hundredths of a line, stored in two bytes
/// (`0` = absent, `n + 1` = `Some(n)`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SpacingLines(u16);

impl SpacingLines {
    /// Stores a non-negative line count (clamped to `u16::MAX - 1`).
    fn of(lines: i32) -> Self {
        let clamped = u16::try_from(lines.max(0))
            .unwrap_or(u16::MAX)
            .min(u16::MAX - 1);
        Self(clamped + 1)
    }

    /// Replaces `self` when `other` is set (including explicit `0`, which clears inherited lines).
    const fn overlay(&mut self, other: Self) {
        if other.0 != 0 {
            self.0 = other.0;
        }
    }

    /// Returns the positive hundredths-of-a-line count, or `None` when absent or `0`.
    pub(crate) const fn positive(self) -> Option<i32> {
        if self.0 > 1 {
            Some((self.0 - 1) as i32)
        } else {
            None
        }
    }
}

/// Scales `unit` (the height of one line, in twips) by `lines` hundredths of a line, truncating
/// toward zero to whole twips.
fn lines_to_length(unit: Length, lines: i32) -> Length {
    let twip = i128::from(Length::UNITS_PER_TWIP);
    let unit_twips = i128::from(unit.units().max(0)) / twip;
    let twips = (unit_twips * i128::from(lines.max(0))) / i128::from(PERCENT);
    let units = twips.saturating_mul(twip);
    Length::from_units(i64::try_from(units).unwrap_or(i64::MAX))
}

/// Run properties of a CP 0 run (such as a leading tracked deletion or complex field `begin`)
/// captured before revision acceptance or field resolution strips the run from `Paragraph::runs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CapturedIndentRun {
    /// Character style (`w:rStyle`) of the captured run, if any.
    pub(crate) style: Option<String>,
    /// Direct run properties (`w:rPr`) of the captured run.
    pub(crate) props: RunProps,
    /// Whether the captured run's CP 0 item includes `w:spacing` (`false` for `fSpec`).
    pub(crate) include_spacing: bool,
}

/// Cascading `w:firstLineChars` / `w:hangingChars` indent in hundredths of a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FirstLineChars {
    /// Explicit `0`, clearing any inherited character-unit first-line or hanging indent so twip
    /// indents apply.
    Clear,
    /// Positive `w:firstLineChars` count in hundredths of a character.
    FirstLine(i32),
    /// Positive `w:hangingChars` count in hundredths of a character.
    Hanging(i32),
}

/// Character-unit paragraph indents (`w:ind` `*Chars` attributes, ECMA-376 Part 1, 17.3.1.12)
/// that cascade independently of twip indents and resolve once font metrics and section
/// `w:docGrid` `w:charSpace` are known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CharIndents {
    /// `w:leftChars` / `w:startChars` in hundredths of a character (signed; `Some(0)` clears).
    pub(crate) left: Option<i32>,
    /// `w:rightChars` / `w:endChars` in hundredths of a character (signed; `Some(0)` clears).
    pub(crate) right: Option<i32>,
    /// `w:firstLineChars` / `w:hangingChars` in hundredths of a character.
    pub(crate) first: Option<FirstLineChars>,
}

impl CharIndents {
    /// Whether no character-unit indent attribute is active (absent or explicitly cleared).
    #[must_use]
    pub(crate) const fn is_empty(self) -> bool {
        let left_active = matches!(self.left, Some(v) if v != 0);
        let right_active = matches!(self.right, Some(v) if v != 0);
        let first_active = matches!(
            self.first,
            Some(FirstLineChars::FirstLine(_) | FirstLineChars::Hanging(_))
        );
        !left_active && !right_active && !first_active
    }

    /// Overlays `other` onto `self`: any attribute set in `other` (including `0`) wins.
    const fn overlay(&mut self, other: Self) {
        if other.left.is_some() {
            self.left = other.left;
        }
        if other.right.is_some() {
            self.right = other.right;
        }
        if other.first.is_some() {
            self.first = other.first;
        }
    }

    /// Resets inherited left and first-line character indents when `w:numId="0"` removes a list.
    const fn clear_list_indents(&mut self) {
        self.left = None;
        self.first = None;
    }

    /// Clears any inherited first-line or hanging character indent (used for display equations).
    pub(crate) const fn clear_first_line(&mut self) {
        self.first = Some(FirstLineChars::Clear);
    }
}

/// Combines `w:firstLineChars` and `w:hangingChars` from a single `<w:ind>` element. Word stores
/// both in one signed character-unit field (`sprmPFChsFirstLine`), so a negative `firstLineChars`
/// acts as a hanging indent (`Hanging(-f)`) and a negative `hangingChars` acts as a first-line
/// indent (`FirstLine(-h)`). Non-zero `hangingChars` wins over `firstLineChars`, non-zero
/// `firstLineChars` wins over `0`, and `0` on either clears inherited values.
const fn first_line_chars_from(first: Option<i32>, hanging: Option<i32>) -> Option<FirstLineChars> {
    match (first, hanging) {
        (_, Some(h)) if h > 0 => Some(FirstLineChars::Hanging(h)),
        (_, Some(h)) if h < 0 => Some(FirstLineChars::FirstLine(h.saturating_neg())),
        (Some(f), _) if f > 0 => Some(FirstLineChars::FirstLine(f)),
        (Some(f), _) if f < 0 => Some(FirstLineChars::Hanging(f.saturating_neg())),
        (Some(_), _) | (_, Some(_)) => Some(FirstLineChars::Clear),
        (None, None) => None,
    }
}

/// Scales `unit` (the width of one character) by `chars` hundredths of a character using Word's
/// 1/4096-character fixed-point intermediate (`CHAR_SPACE_STEPS`, truncated toward zero from
/// hundredths), rounding the result to whole twips.
fn chars_to_length(unit: Length, chars: i32) -> Length {
    let steps = i128::from(params::CHAR_SPACE_STEPS);
    let twip = i128::from(Length::UNITS_PER_TWIP);
    let fixed_chars = (i128::from(chars) * steps) / i128::from(PERCENT);
    let twips =
        f_office_units::div_round_i128(i128::from(unit.units()) * fixed_chars, steps * twip);
    let units = twips.saturating_mul(twip);
    Length::from_units(i64::try_from(units).unwrap_or(if units < 0 { i64::MIN } else { i64::MAX }))
}
