//! Typed OOXML-shaped document AST nodes, unified story addresses, formatting snapshots, and
//! typed refusals for [`super::EditableDoc`].

use std::fmt;

use f_office_units::Length;

use crate::params;

/// Converts a [`Length`] constant from `crate::params` to whole twips (`i32`).
pub(super) fn length_to_twips_i32(len: Length) -> i32 {
    i32::try_from(len.units() / Length::UNITS_PER_TWIP).unwrap_or(0)
}

/// Largest valid OOXML list nesting level (`0..=max_list_level()`).
pub(super) fn max_list_level() -> u8 {
    u8::try_from(params::LIST_LEVELS.saturating_sub(1)).unwrap_or(0)
}

/// Stable identifier of a block node inside an [`super::EditableDoc`].
///
/// IDs are assigned monotonically and never reused while a document is open, so undo/redo and
/// concurrent queries never suffer ID churn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u64);

/// Unified story identifier across every text-bearing story of a WordprocessingML package.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoryId {
    /// The main document body (`word/document.xml`).
    #[default]
    Body,
    /// A section header part (0-based index in package relationship order).
    Header(usize),
    /// A section footer part (0-based index in package relationship order).
    Footer(usize),
    /// Footnotes story (`word/footnotes.xml`).
    Footnotes,
    /// Endnotes story (`word/endnotes.xml`).
    Endnotes,
    /// Comments story (`word/comments.xml`).
    Comments,
    /// A text box story by layout order number.
    TextBox(u32),
    /// A frame story by layout order number.
    Frame(u32),
}

/// Stable address of a caret or range endpoint: `(story, node_id, offset)` where `offset` is a
/// UTF-8 byte offset within the target paragraph's plain text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocPosition {
    /// Story containing the node.
    pub story: StoryId,
    /// Stable block node identifier inside `story`.
    pub node_id: NodeId,
    /// UTF-8 byte offset inside the paragraph's text (0 for opaque blocks).
    pub offset: usize,
}

impl DocPosition {
    /// Creates a new document position.
    #[must_use]
    pub const fn new(story: StoryId, node_id: NodeId, offset: usize) -> Self {
        Self {
            story,
            node_id,
            offset,
        }
    }
}

/// Ordered or directional selection inside a single story.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocRange {
    /// Selection anchor (where the selection started).
    pub anchor: DocPosition,
    /// Active selection head (caret end).
    pub focus: DocPosition,
}

impl DocRange {
    /// Collapsed caret range at `pos`.
    #[must_use]
    pub const fn collapsed(pos: DocPosition) -> Self {
        Self {
            anchor: pos,
            focus: pos,
        }
    }

    /// Creates a range from `anchor` to `focus`.
    #[must_use]
    pub const fn new(anchor: DocPosition, focus: DocPosition) -> Self {
        Self { anchor, focus }
    }

    /// Whether the range is collapsed (a single caret).
    #[must_use]
    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }
}

/// Kind of preserved opaque OOXML construct that is rendered and round-tripped byte-for-byte
/// without inner text mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OpaqueKind {
    /// Locked content control (`w:sdt` with `contentLocked` or `sdtContentLocked`).
    LockedSdt,
    /// Unlocked content control wrapper (`w:sdt`).
    Sdt,
    /// Table block (`w:tbl`).
    Table,
    /// Office Math equation (`m:oMath` or `m:oMathPara`).
    Equation,
    /// DrawingML or VML drawing (`w:drawing`, `w:pict`).
    Drawing,
    /// Embedded chart.
    Chart,
    /// SmartArt diagram.
    SmartArt,
    /// Complex or simple Word field (`w:fldChar`, `w:fldSimple`).
    ComplexField,
    /// Other unknown or custom OOXML markup preserved verbatim.
    Other,
}

impl OpaqueKind {
    /// Plain-language plural label used in refusal messages.
    #[must_use]
    pub const fn display_plural(self) -> &'static str {
        match self {
            Self::LockedSdt => "Locked content controls",
            Self::Sdt => "Content controls",
            Self::Table => "Tables",
            Self::Equation => "Equations",
            Self::Drawing => "Drawings",
            Self::Chart => "Charts",
            Self::SmartArt => "SmartArt graphics",
            Self::ComplexField => "Fields",
            Self::Other => "Embedded objects",
        }
    }
}

/// Typed refusal returned when an operation cannot be applied without dropping or corrupting
/// preserved OOXML markup, or when preconditions fail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditRefusal {
    /// Target lies inside a locked content control (`w:lock w:val="contentLocked"`).
    LockedSdt,
    /// Target lies inside a complex or simple Word field.
    ComplexField,
    /// Target lies inside a preserved opaque construct (equation, drawing, chart, SmartArt, etc.).
    OpaqueNode(OpaqueKind),
    /// Caret is at the start or end of a story where deletion cannot proceed.
    StoryBoundary,
    /// Supplied position or node ID does not exist in the document.
    InvalidPosition,
    /// Caller's expected document revision does not match the current revision.
    RevisionMismatch {
        /// Revision expected by the caller.
        expected: u64,
        /// Actual current document revision.
        actual: u64,
    },
    /// Selection spans two different stories.
    CrossStorySelection,
    /// Page setup margins or dimensions leave no printable area.
    InvalidPageSetup(String),
    /// Command requires a non-empty selection or target URL.
    InvalidArgument(String),
    /// Undo stack is empty.
    NothingToUndo,
    /// Redo stack is empty.
    NothingToRedo,
}

impl EditRefusal {
    /// Plain-language message suitable for a user-facing refusal toast.
    #[must_use]
    pub fn user_message(&self) -> String {
        match self {
            Self::LockedSdt => {
                "This change is not allowed because the selection is locked.".to_owned()
            }
            Self::ComplexField => "Fields cannot be edited in this version.".to_owned(),
            Self::OpaqueNode(kind) => {
                format!(
                    "{} cannot be edited in this version.",
                    kind.display_plural()
                )
            }
            Self::StoryBoundary => "Cannot delete past the edge of the story.".to_owned(),
            Self::InvalidPosition => "The target position is no longer valid.".to_owned(),
            Self::RevisionMismatch { expected, actual } => {
                format!("Document changed concurrently (expected rev {expected}, actual {actual}).")
            }
            Self::CrossStorySelection => "Selection cannot span multiple stories.".to_owned(),
            Self::InvalidPageSetup(reason) => format!("Invalid page setup: {reason}"),
            Self::InvalidArgument(reason) => reason.clone(),
            Self::NothingToUndo => "Nothing to undo.".to_owned(),
            Self::NothingToRedo => "Nothing to redo.".to_owned(),
        }
    }
}

impl fmt::Display for EditRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.user_message())
    }
}

impl std::error::Error for EditRefusal {}

/// Built-in paragraph style choices exposed by the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltInStyle {
    /// `Normal`
    Normal,
    /// `Title`
    Title,
    /// `Subtitle`
    Subtitle,
    /// `Heading1`
    Heading1,
    /// `Heading2`
    Heading2,
    /// `Heading3`
    Heading3,
    /// `Heading4`
    Heading4,
    /// `Heading5`
    Heading5,
    /// `Heading6`
    Heading6,
    /// `ListBullet`
    ListBullet,
}

impl BuiltInStyle {
    /// WordprocessingML `w:pStyle` value.
    #[must_use]
    pub const fn style_id(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Title => "Title",
            Self::Subtitle => "Subtitle",
            Self::Heading1 => "Heading1",
            Self::Heading2 => "Heading2",
            Self::Heading3 => "Heading3",
            Self::Heading4 => "Heading4",
            Self::Heading5 => "Heading5",
            Self::Heading6 => "Heading6",
            Self::ListBullet => "ListBullet",
        }
    }

    /// Parses a WordprocessingML style ID into a [`BuiltInStyle`].
    #[must_use]
    pub fn from_style_id(id: &str) -> Option<Self> {
        match id {
            "Normal" => Some(Self::Normal),
            "Title" => Some(Self::Title),
            "Subtitle" => Some(Self::Subtitle),
            "Heading1" => Some(Self::Heading1),
            "Heading2" => Some(Self::Heading2),
            "Heading3" => Some(Self::Heading3),
            "Heading4" => Some(Self::Heading4),
            "Heading5" => Some(Self::Heading5),
            "Heading6" => Some(Self::Heading6),
            "ListBullet" => Some(Self::ListBullet),
            _ => None,
        }
    }

    /// Next paragraph style applied when pressing Enter at the end of a paragraph in this style.
    #[must_use]
    pub const fn next_style(self) -> Self {
        match self {
            Self::ListBullet => Self::ListBullet,
            Self::Normal
            | Self::Title
            | Self::Subtitle
            | Self::Heading1
            | Self::Heading2
            | Self::Heading3
            | Self::Heading4
            | Self::Heading5
            | Self::Heading6 => Self::Normal,
        }
    }
}

/// Paragraph horizontal alignment (`w:jc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Alignment {
    /// Left-aligned (`left`).
    #[default]
    Left,
    /// Centered (`center`).
    Center,
    /// Right-aligned (`right`).
    Right,
    /// Justified (`both`).
    Justified,
}

/// Shared left/center/right alignment spellings across `w:jc` and `w:tab`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HorizontalAlign {
    Left,
    Center,
    Right,
}

fn parse_horizontal_align(val: &str) -> Option<HorizontalAlign> {
    match val {
        "left" | "start" => Some(HorizontalAlign::Left),
        "center" => Some(HorizontalAlign::Center),
        "right" | "end" => Some(HorizontalAlign::Right),
        _ => None,
    }
}

impl Alignment {
    /// WordprocessingML `w:jc/@w:val` value.
    #[must_use]
    pub const fn xml_val(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justified => "both",
        }
    }

    /// Parses a `w:jc/@w:val` value.
    #[must_use]
    pub fn from_xml(val: &str) -> Option<Self> {
        match parse_horizontal_align(val) {
            Some(HorizontalAlign::Left) => Some(Self::Left),
            Some(HorizontalAlign::Center) => Some(Self::Center),
            Some(HorizontalAlign::Right) => Some(Self::Right),
            None => matches!(val, "both" | "distribute").then_some(Self::Justified),
        }
    }
}

/// Paragraph line spacing (`w:spacing/@w:line` and `@w:lineRule`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineSpacing {
    /// Multiple of single line height in 240ths of a line (`w:lineRule="auto"`).
    Auto {
        /// Line multiple in 240ths (240 = single, 360 = 1.5, 480 = double).
        lines_240: u32,
    },
    /// Minimum height in twips (`w:lineRule="atLeast"`).
    AtLeast {
        /// Minimum line height in twips.
        twips: u32,
    },
    /// Exact height in twips (`w:lineRule="exact"`).
    Exact {
        /// Exact line height in twips.
        twips: u32,
    },
}

/// Tab stop alignment kind (`w:tab/@w:val`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabKind {
    /// Left-aligned tab stop.
    Left,
    /// Center-aligned tab stop.
    Center,
    /// Right-aligned tab stop.
    Right,
    /// Decimal-aligned tab stop.
    Decimal,
}

impl TabKind {
    /// WordprocessingML `w:tab/@w:val` value.
    #[must_use]
    pub const fn xml_val(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Decimal => "decimal",
        }
    }

    /// Parses `w:tab/@w:val`.
    #[must_use]
    pub fn from_xml(val: &str) -> Option<Self> {
        match parse_horizontal_align(val) {
            Some(HorizontalAlign::Left) => Some(Self::Left),
            Some(HorizontalAlign::Center) => Some(Self::Center),
            Some(HorizontalAlign::Right) => Some(Self::Right),
            None => (val == "decimal").then_some(Self::Decimal),
        }
    }
}

/// Explicit paragraph tab stop (`w:tabs/w:tab`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabStop {
    /// Tab alignment kind.
    pub kind: TabKind,
    /// Horizontal stop position in twips from the left margin.
    pub position_twips: i32,
}

/// Paragraph pagination control flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaginationFlag {
    /// `w:keepNext`
    KeepWithNext,
    /// `w:keepLines`
    KeepLinesTogether,
    /// `w:widowControl`
    WidowOrphanControl,
    /// `w:pageBreakBefore`
    PageBreakBefore,
}

/// Bullet list library choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BulletChoice {
    /// Standard solid round bullet (`w:numId="1"` in blank template).
    #[default]
    Disc,
    /// Remove bulleted list formatting.
    None,
}

/// Numbered list library choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NumberingChoice {
    /// Standard decimal list (`w:numId="2"` in blank template).
    #[default]
    Decimal,
    /// Remove numbered list formatting.
    None,
}

/// List membership kind of a paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListKind {
    /// Bulleted list.
    Bulleted,
    /// Numbered list.
    Numbered,
}

/// Vertical script alignment (`w:vertAlign`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VerticalAlign {
    /// Normal baseline.
    #[default]
    Baseline,
    /// Superscript (`superscript`).
    Superscript,
    /// Subscript (`subscript`).
    Subscript,
}

/// WordprocessingML highlight color names (`w:highlight/@w:val`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HighlightColor {
    /// `yellow`
    Yellow,
    /// `green`
    Green,
    /// `cyan`
    Cyan,
    /// `magenta`
    Magenta,
    /// `blue`
    Blue,
    /// `red`
    Red,
    /// `darkBlue`
    DarkBlue,
    /// `darkCyan`
    DarkCyan,
    /// `darkGreen`
    DarkGreen,
    /// `darkMagenta`
    DarkMagenta,
    /// `darkRed`
    DarkRed,
    /// `darkYellow`
    DarkYellow,
    /// `darkGray`
    DarkGray,
    /// `lightGray`
    LightGray,
    /// `black`
    Black,
}

impl HighlightColor {
    /// Converts from the main reader's [`crate::props::HighlightColor`].
    pub(crate) const fn from_main(color: crate::props::HighlightColor) -> Option<Self> {
        match color {
            crate::props::HighlightColor::Yellow => Some(Self::Yellow),
            crate::props::HighlightColor::Green => Some(Self::Green),
            crate::props::HighlightColor::Cyan => Some(Self::Cyan),
            crate::props::HighlightColor::Magenta => Some(Self::Magenta),
            crate::props::HighlightColor::Blue => Some(Self::Blue),
            crate::props::HighlightColor::Red => Some(Self::Red),
            crate::props::HighlightColor::DarkBlue => Some(Self::DarkBlue),
            crate::props::HighlightColor::DarkCyan => Some(Self::DarkCyan),
            crate::props::HighlightColor::DarkGreen => Some(Self::DarkGreen),
            crate::props::HighlightColor::DarkMagenta => Some(Self::DarkMagenta),
            crate::props::HighlightColor::DarkRed => Some(Self::DarkRed),
            crate::props::HighlightColor::DarkYellow => Some(Self::DarkYellow),
            crate::props::HighlightColor::DarkGray => Some(Self::DarkGray),
            crate::props::HighlightColor::LightGray => Some(Self::LightGray),
            crate::props::HighlightColor::Black => Some(Self::Black),
            crate::props::HighlightColor::White => None,
        }
    }

    /// Converts to the main reader's [`crate::props::HighlightColor`].
    const fn to_main(self) -> crate::props::HighlightColor {
        match self {
            Self::Yellow => crate::props::HighlightColor::Yellow,
            Self::Green => crate::props::HighlightColor::Green,
            Self::Cyan => crate::props::HighlightColor::Cyan,
            Self::Magenta => crate::props::HighlightColor::Magenta,
            Self::Blue => crate::props::HighlightColor::Blue,
            Self::Red => crate::props::HighlightColor::Red,
            Self::DarkBlue => crate::props::HighlightColor::DarkBlue,
            Self::DarkCyan => crate::props::HighlightColor::DarkCyan,
            Self::DarkGreen => crate::props::HighlightColor::DarkGreen,
            Self::DarkMagenta => crate::props::HighlightColor::DarkMagenta,
            Self::DarkRed => crate::props::HighlightColor::DarkRed,
            Self::DarkYellow => crate::props::HighlightColor::DarkYellow,
            Self::DarkGray => crate::props::HighlightColor::DarkGray,
            Self::LightGray => crate::props::HighlightColor::LightGray,
            Self::Black => crate::props::HighlightColor::Black,
        }
    }

    /// WordprocessingML `w:highlight/@w:val` value.
    #[must_use]
    pub fn xml_val(self) -> &'static str {
        self.to_main().name()
    }

    /// Parses a `w:highlight/@w:val` value using the main reader's `ST_HighlightColor` table.
    #[must_use]
    pub fn from_xml(val: &str) -> Option<Self> {
        let (hl, _, _) = crate::props::HIGHLIGHT.find(val)?;
        Self::from_main(hl.color()?)
    }

    /// Standard Word sRGB color `[r, g, b]` for this highlight, from the canonical
    /// `ST_HighlightColor` table.
    #[must_use]
    pub fn rgb(self) -> [u8; 3] {
        self.to_main().in_table(&crate::params::HIGHLIGHT_COLORS)
    }
}

/// Page orientation (`w:pgSz/@w:orient`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PageOrientation {
    /// Upright portrait page.
    #[default]
    Portrait,
    /// Horizontal landscape page.
    Landscape,
}

/// Section page geometry and margins (`w:sectPr`), all dimensions in twips (1440 twips = 1 inch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageSetup {
    /// Page width in twips (default US Letter portrait: 12240).
    pub width_twips: i32,
    /// Page height in twips (default US Letter portrait: 15840).
    pub height_twips: i32,
    /// Page orientation.
    pub orientation: PageOrientation,
    /// Top margin in twips (default 1440 = 1 in).
    pub margin_top_twips: i32,
    /// Bottom margin in twips (default 1440 = 1 in).
    pub margin_bottom_twips: i32,
    /// Left margin in twips (default 1440 = 1 in).
    pub margin_left_twips: i32,
    /// Right margin in twips (default 1440 = 1 in).
    pub margin_right_twips: i32,
    /// Header distance from top edge in twips (default 720).
    pub header_twips: i32,
    /// Footer distance from bottom edge in twips (default 720).
    pub footer_twips: i32,
    /// Number of equal-width section columns (`1` = single column, `2..=3` multi-column).
    pub columns: u8,
    /// Space between adjacent columns in twips (default 720 = 0.5 in).
    pub column_space_twips: i32,
    /// Original `<w:sectPr>` XML preserved verbatim when unmodified.
    pub raw_xml: Option<String>,
    /// Preserved child elements inside `<w:sectPr>` (e.g. `headerReference`, `footerReference`).
    pub raw_extras: Vec<String>,
}

impl Default for PageSetup {
    fn default() -> Self {
        let margin = length_to_twips_i32(params::DEFAULT_MARGIN);
        let hf = length_to_twips_i32(params::DEFAULT_HEADER_DISTANCE);
        Self {
            width_twips: length_to_twips_i32(params::DEFAULT_PAGE_SIZE.0),
            height_twips: length_to_twips_i32(params::DEFAULT_PAGE_SIZE.1),
            orientation: PageOrientation::Portrait,
            margin_top_twips: margin,
            margin_bottom_twips: margin,
            margin_left_twips: margin,
            margin_right_twips: margin,
            header_twips: hf,
            footer_twips: hf,
            columns: 1,
            column_space_twips: hf,
            raw_xml: None,
            raw_extras: Vec::new(),
        }
    }
}

impl PageSetup {
    /// Validates that margins and column gutters leave positive printable width and height.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidPageSetup`] if page size, margins, or columns are invalid.
    pub fn validate(&self) -> Result<(), EditRefusal> {
        let min_page = length_to_twips_i32(params::DEFAULT_MARGIN);
        if self.width_twips < min_page || self.height_twips < min_page {
            return Err(EditRefusal::InvalidPageSetup(
                "page dimensions must be at least 1 inch".to_owned(),
            ));
        }
        if self.margin_top_twips < 0
            || self.margin_bottom_twips < 0
            || self.margin_left_twips < 0
            || self.margin_right_twips < 0
        {
            return Err(EditRefusal::InvalidPageSetup(
                "margins cannot be negative".to_owned(),
            ));
        }
        if self.columns == 0 || self.column_space_twips < 0 {
            return Err(EditRefusal::InvalidPageSetup(
                "column count must be at least 1 and column spacing cannot be negative".to_owned(),
            ));
        }
        let min_printable = length_to_twips_i32(params::DEFAULT_HEADER_DISTANCE);
        let horiz = self
            .margin_left_twips
            .saturating_add(self.margin_right_twips);
        let vert = self
            .margin_top_twips
            .saturating_add(self.margin_bottom_twips);
        if horiz >= self.width_twips.saturating_sub(min_printable)
            || vert >= self.height_twips.saturating_sub(min_printable)
        {
            return Err(EditRefusal::InvalidPageSetup(
                "margins leave less than 0.5 inch of printable area".to_owned(),
            ));
        }
        let gaps =
            i32::from(self.columns.saturating_sub(1)).saturating_mul(self.column_space_twips);
        if self.width_twips.saturating_sub(horiz).saturating_sub(gaps) < min_printable {
            return Err(EditRefusal::InvalidPageSetup(
                "column spacing leaves insufficient printable width".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Property-change tracking metadata (`w:rPrChange` / `w:pPrChange`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyChange {
    /// Author name recorded on export.
    pub author: String,
    /// ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
    pub date: String,
    /// Serialized prior `<w:rPr>` or `<w:pPr>` XML element.
    pub prior_xml: String,
}

/// Verbatim source XML snapshots of modeled `<w:rPr>` children so editing text never loses
/// attributes like theme fonts, East Asian/complex-script faces, theme colors, underline styles,
/// or `white`/`none` highlights when the corresponding typed field is not modified.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PreservedRunXml {
    pub(crate) rfonts: Option<(Option<String>, String)>,
    pub(crate) bold: Option<(Option<bool>, String)>,
    pub(crate) italic: Option<(Option<bool>, String)>,
    pub(crate) strike: Option<(Option<bool>, String)>,
    pub(crate) sz: Option<(Option<u32>, String)>,
    pub(crate) color: Option<(Option<String>, String)>,
    pub(crate) underline: Option<(Option<bool>, String)>,
    pub(crate) highlight: Option<(Option<HighlightColor>, String)>,
}

impl PreservedRunXml {
    pub(crate) const fn is_empty(&self) -> bool {
        self.rfonts.is_none()
            && self.bold.is_none()
            && self.italic.is_none()
            && self.strike.is_none()
            && self.sz.is_none()
            && self.color.is_none()
            && self.underline.is_none()
            && self.highlight.is_none()
    }
}

/// Character formatting properties (`w:rPr`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunProps {
    /// Character style ID (`w:rStyle`).
    pub style_id: Option<String>,
    /// Font family name (`w:rFonts`).
    pub font_family: Option<String>,
    /// Font size in half-points (`w:sz`, e.g. 22 = 11 pt).
    pub font_size_half_pt: Option<u32>,
    /// Bold (`w:b`).
    pub bold: Option<bool>,
    /// Italic (`w:i`).
    pub italic: Option<bool>,
    /// Single underline (`w:u`).
    pub underline: Option<bool>,
    /// Strikethrough (`w:strike`).
    pub strike: Option<bool>,
    /// Vertical script alignment (`w:vertAlign`).
    pub vertical_align: Option<VerticalAlign>,
    /// Foreground text RGB hex color (6 uppercase hex digits, e.g. `"FF0000"`, or `None` for auto).
    pub color_hex: Option<String>,
    /// Text highlight color (`w:highlight`).
    pub highlight: Option<HighlightColor>,
    /// Optional tracked property change (`w:rPrChange`).
    pub rpr_change: Option<Box<PropertyChange>>,
    /// Unknown `<w:rPr>` child elements preserved verbatim.
    pub raw_extras: Vec<String>,
    /// Source XML snapshots for modeled `<w:rPr>` children kept intact while untouched.
    pub(crate) preserved: Option<Box<PreservedRunXml>>,
}

impl RunProps {
    /// Whether no formatting properties are set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.style_id.is_none()
            && self.font_family.is_none()
            && self.font_size_half_pt.is_none()
            && self.bold.is_none()
            && self.italic.is_none()
            && self.underline.is_none()
            && self.strike.is_none()
            && self.vertical_align.is_none()
            && self.color_hex.is_none()
            && self.highlight.is_none()
            && self.rpr_change.is_none()
            && self.raw_extras.is_empty()
            && self
                .preserved
                .as_deref()
                .is_none_or(PreservedRunXml::is_empty)
    }

    /// Sets or clears highlight formatting, dropping any preserved raw `<w:highlight>` snapshot.
    pub fn set_highlight(&mut self, hl: Option<HighlightColor>) {
        self.highlight = hl;
        if let Some(preserved) = self.preserved.as_deref_mut() {
            preserved.highlight = None;
        }
    }

    /// Sets or clears text color, dropping any preserved raw `<w:color>` snapshot.
    pub fn set_color_hex(&mut self, color: Option<String>) {
        self.color_hex = color;
        if let Some(preserved) = self.preserved.as_deref_mut() {
            preserved.color = None;
        }
    }
}

/// Parsed `<w:spacing>` field values captured alongside raw XML for untouched round-tripping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpacingSnapshot {
    pub(crate) before: Option<u32>,
    pub(crate) after: Option<u32>,
    pub(crate) line: Option<LineSpacing>,
}

/// Parsed `<w:ind>` field values captured alongside raw XML for untouched round-tripping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IndentSnapshot {
    pub(crate) left: Option<i32>,
    pub(crate) right: Option<i32>,
    pub(crate) first_line: Option<i32>,
}

/// Parsed `<w:numPr>` field values captured alongside raw XML for untouched round-tripping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NumPrSnapshot {
    pub(crate) num_id: Option<u32>,
    pub(crate) num_level: Option<u8>,
}

/// Verbatim source XML snapshots of modeled `<w:pPr>` children so editing text never loses
/// attributes like `*Chars` indents, tab dot leaders, `beforeLines`/`afterLines`, `distribute`
/// or `start`/`end` alignment, or extra `<w:numPr>` children while untouched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PreservedParaXml {
    pub(crate) jc: Option<(Option<Alignment>, String)>,
    pub(crate) spacing: Option<(SpacingSnapshot, String)>,
    pub(crate) ind: Option<(IndentSnapshot, String)>,
    pub(crate) tabs: Option<(Vec<TabStop>, String)>,
    pub(crate) num_pr: Option<(NumPrSnapshot, String)>,
}

impl PreservedParaXml {
    pub(crate) const fn is_empty(&self) -> bool {
        self.jc.is_none()
            && self.spacing.is_none()
            && self.ind.is_none()
            && self.tabs.is_none()
            && self.num_pr.is_none()
    }
}

/// Paragraph formatting properties (`w:pPr`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParagraphProps {
    /// Paragraph style ID (`w:pStyle`).
    pub style_id: Option<String>,
    /// Horizontal alignment (`w:jc`).
    pub alignment: Option<Alignment>,
    /// Line spacing rule (`w:spacing/@w:line`, `@w:lineRule`).
    pub line_spacing: Option<LineSpacing>,
    /// Space before paragraph in twips (`w:spacing/@w:before`).
    pub space_before_twips: Option<u32>,
    /// Space after paragraph in twips (`w:spacing/@w:after`).
    pub space_after_twips: Option<u32>,
    /// Left indent in twips (`w:ind/@w:left`).
    pub indent_left_twips: Option<i32>,
    /// Right indent in twips (`w:ind/@w:right`).
    pub indent_right_twips: Option<i32>,
    /// First-line indent (positive) or hanging indent (negative) in twips.
    pub indent_first_line_twips: Option<i32>,
    /// Explicit tab stops (`w:tabs`).
    pub tab_stops: Vec<TabStop>,
    /// List numbering ID (`w:numPr/w:numId`).
    pub num_id: Option<u32>,
    /// List level 0..=8 (`w:numPr/w:ilvl`).
    pub num_level: Option<u8>,
    /// Keep with next paragraph (`w:keepNext`).
    pub keep_with_next: bool,
    /// Keep lines together (`w:keepLines`).
    pub keep_lines_together: bool,
    /// Widow/orphan control (`w:widowControl`).
    pub widow_control: Option<bool>,
    /// Page break before paragraph (`w:pageBreakBefore`).
    pub page_break_before: bool,
    /// Paragraph-mark run properties (`w:pPr/w:rPr`), preserving caret formatting across splits
    /// and on empty paragraphs.
    pub mark_run_props: Option<Box<RunProps>>,
    /// Optional tracked paragraph property change (`w:pPrChange`).
    pub ppr_change: Option<Box<PropertyChange>>,
    /// Unknown `<w:pPr>` child elements preserved verbatim.
    pub raw_extras: Vec<String>,
    /// Source XML snapshots for modeled `<w:pPr>` children kept intact while untouched.
    pub(crate) preserved: Option<Box<PreservedParaXml>>,
}

impl ParagraphProps {
    /// Whether no paragraph properties are set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.style_id.is_none()
            && self.alignment.is_none()
            && self.line_spacing.is_none()
            && self.space_before_twips.is_none()
            && self.space_after_twips.is_none()
            && self.indent_left_twips.is_none()
            && self.indent_right_twips.is_none()
            && self.indent_first_line_twips.is_none()
            && self.tab_stops.is_empty()
            && self.num_id.is_none()
            && self.num_level.is_none()
            && !self.keep_with_next
            && !self.keep_lines_together
            && self.widow_control.is_none()
            && !self.page_break_before
            && self
                .mark_run_props
                .as_deref()
                .is_none_or(RunProps::is_empty)
            && self.ppr_change.is_none()
            && self.raw_extras.is_empty()
            && self
                .preserved
                .as_deref()
                .is_none_or(PreservedParaXml::is_empty)
    }

    /// Infers the list kind when `num_id` is set.
    #[must_use]
    pub const fn list_kind(&self) -> Option<ListKind> {
        match self.num_id {
            Some(1) => Some(ListKind::Bulleted),
            Some(id) if id >= 2 => Some(ListKind::Numbered),
            _ => None,
        }
    }
}

/// Inline text run (`w:r`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunNode {
    /// Plain UTF-8 text of the run.
    pub text: String,
    /// Character formatting properties.
    pub props: RunProps,
}

/// Inline break kind (`w:br`, `w:tab`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BreakKind {
    /// Soft line break (`<w:br/>`), represented as `'\n'` in paragraph plain text.
    Line,
    /// Explicit page break (`<w:br w:type="page"/>`), represented as `'\u{000C}'` in text.
    Page,
    /// Column break (`<w:br w:type="column"/>`), represented as `'\u{000E}'` in text.
    Column,
    /// Tab character (`<w:tab/>`), represented as `'\t'` in text.
    Tab,
}

impl BreakKind {
    /// Single-character representation inside a paragraph's flattened UTF-8 text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Line => "\n",
            Self::Page => "\u{000C}",
            Self::Column => "\u{000E}",
            Self::Tab => "\t",
        }
    }
}

/// External hyperlink (`w:hyperlink`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HyperlinkNode {
    /// Existing relationship ID in `word/_rels/document.xml.rels`, or `None` if newly added.
    pub rel_id: Option<String>,
    /// Target URL.
    pub url: String,
    /// Optional tooltip (`w:tooltip`).
    pub tooltip: Option<String>,
    /// Runs displayed inside the hyperlink.
    pub runs: Vec<RunNode>,
}

/// Tracked insertion (`w:ins`) or deletion (`w:del`) wrapper.
///
/// Transient `w:id` is minted only during OOXML export so live edits and undo/redo never churn IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackedRunNode {
    /// Revision author (`w:author`).
    pub author: String,
    /// ISO-8601 UTC timestamp (`w:date`).
    pub date: String,
    /// Runs inside the revision wrapper.
    pub runs: Vec<RunNode>,
}

/// Opaque inline element preserved verbatim (equation, drawing, field, locked inline SDT,
/// bookmark, comment anchor, footnote/comment reference, or unmodeled run child).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpaqueInlineNode {
    /// Construct kind for refusal diagnostics.
    pub kind: OpaqueKind,
    /// Exact original XML bytes of the inline element.
    pub raw_xml: String,
    /// True for zero-width editorial markers and preserved unmodeled run items (bookmarks,
    /// comment anchors, footnote/comment references, soft hyphens, column breaks) that occupy
    /// 0 bytes in paragraph plain text and stay intact in place across surrounding text edits.
    pub zero_width: bool,
}

impl OpaqueInlineNode {
    /// Whether this zero-width marker closes a range (`w:bookmarkEnd`, `w:commentRangeEnd`) so
    /// boundary splits keep inserted text inside the range.
    #[must_use]
    pub(crate) fn is_closing_marker(&self) -> bool {
        if !self.zero_width {
            return false;
        }
        let trimmed = self.raw_xml.trim_start();
        trimmed.starts_with("<w:bookmarkEnd") || trimmed.starts_with("<w:commentRangeEnd")
    }

    /// Rendered UTF-8 text emitted by `Document::story_text` for this opaque inline construct:
    /// - Zero-width preserved markers emit 0 bytes (`""`).
    /// - Locked/unlocked `<w:sdt>` and `<w:fldSimple>` emit their inner `<w:t>` text.
    /// - `<m:oMath>` equations emit 0 bytes (`""`).
    /// - Inline `<w:drawing>` / `<w:pict>` / `<w:object>` emit `U+FFFC` (3 bytes).
    /// - Floating `<wp:anchor>` drawings and field control runs (`w:fldChar`, `w:instrText`) emit 0 bytes.
    #[must_use]
    pub fn rendered_text(&self) -> String {
        if self.zero_width {
            return String::new();
        }
        match self.kind {
            OpaqueKind::LockedSdt | OpaqueKind::Sdt => extract_opaque_w_text(&self.raw_xml, true),
            OpaqueKind::ComplexField | OpaqueKind::Other => {
                extract_opaque_w_text(&self.raw_xml, false)
            }
            OpaqueKind::Equation | OpaqueKind::Table => String::new(),
            OpaqueKind::Drawing | OpaqueKind::SmartArt | OpaqueKind::Chart => {
                if is_inline_object_xml(&self.raw_xml) {
                    "\u{FFFC}".to_owned()
                } else {
                    String::new()
                }
            }
        }
    }

    /// Rendered UTF-8 byte length of this opaque inline construct in `Document::story_text`.
    #[must_use]
    pub fn rendered_text_len(&self) -> usize {
        self.rendered_text().len()
    }
}

fn is_inline_object_xml(raw_xml: &str) -> bool {
    if raw_xml.contains("<wp:inline") || raw_xml.contains(":inline") {
        return true;
    }
    if raw_xml.contains("<wp:anchor") || raw_xml.contains(":anchor") {
        return false;
    }
    raw_xml.contains("<w:drawing") || raw_xml.contains("<w:pict") || raw_xml.contains("<w:object")
}

fn extract_opaque_w_text(raw_xml: &str, sdt_content_only: bool) -> String {
    let wrapped = format!(
        "<w:p xmlns:w=\"{}\" xmlns:r=\"{}\" xmlns:m=\"{}\" xmlns:wp=\"{}\">{raw_xml}</w:p>",
        crate::ns::W,
        crate::ns::R,
        crate::ns::M,
        crate::ns::WP,
    );
    let Ok(doc) = f_office_xml::Document::parse_with_aliases(
        wrapped.as_bytes(),
        &f_office_xml::Limits::default(),
        crate::ns::STRICT_ALIASES,
    ) else {
        return String::new();
    };
    let Ok(root) = doc.root() else {
        return String::new();
    };
    let mut out = String::new();
    collect_opaque_inline_text(&doc, root, sdt_content_only, &mut out);
    out
}

fn collect_opaque_inline_text(
    doc: &f_office_xml::Document,
    node: f_office_xml::NodeId,
    in_sdt_root: bool,
    out: &mut String,
) {
    for child in doc.child_elements(node) {
        if let Some(el) = doc.element(child)
            && doc.is(child, crate::ns::W, el.name.local)
        {
            match el.name.local {
                "sdtPr" | "del" | "moveFrom" | "instrText" | "fldChar" => {}
                "t" => out.push_str(&doc.text_content(child)),
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                "drawing" | "pict" | "object" => {
                    if doc.child(child, crate::ns::WP, "anchor").is_none() {
                        out.push('\u{FFFC}');
                    }
                }
                "sdt" | "sdtContent" => collect_opaque_inline_text(doc, child, false, out),
                _ if !in_sdt_root => collect_opaque_inline_text(doc, child, false, out),
                _ => {}
            }
        } else if !in_sdt_root {
            collect_opaque_inline_text(doc, child, false, out);
        }
    }
}

/// Child node of a [`ParagraphNode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineNode {
    /// Ordinary editable text run.
    Run(RunNode),
    /// Inline break or tab inside a run with formatting.
    Break {
        /// Break kind.
        kind: BreakKind,
        /// Formatting properties of the enclosing run.
        props: RunProps,
    },
    /// External hyperlink containing one or more runs.
    Hyperlink(HyperlinkNode),
    /// Tracked insertion (`w:ins`).
    TrackedInsert(TrackedRunNode),
    /// Tracked deletion (`w:del`).
    TrackedDelete(TrackedRunNode),
    /// Preserved opaque inline construct (represented as one U+FFFC placeholder char in offsets).
    Opaque(OpaqueInlineNode),
}

impl InlineNode {
    /// Plain-text length (in UTF-8 bytes) contributed by this inline node to paragraph offsets.
    #[must_use]
    pub fn text_len(&self) -> usize {
        match self {
            Self::Run(run) => run.text.len(),
            Self::Break { kind, .. } => kind.as_str().len(),
            Self::Hyperlink(link) => link.runs.iter().map(|r| r.text.len()).sum(),
            Self::TrackedInsert(tr) => tr.runs.iter().map(|r| r.text.len()).sum(),
            Self::TrackedDelete(_) => 0,
            Self::Opaque(o) => {
                if o.zero_width {
                    0
                } else {
                    '\u{FFFC}'.len_utf8()
                }
            }
        }
    }

    /// Appends this inline node's plain text to `out`.
    pub fn push_plain_text(&self, out: &mut String) {
        match self {
            Self::Run(run) => out.push_str(&run.text),
            Self::Break { kind, .. } => out.push_str(kind.as_str()),
            Self::Hyperlink(link) => {
                for run in &link.runs {
                    out.push_str(&run.text);
                }
            }
            Self::TrackedInsert(tr) => {
                for run in &tr.runs {
                    out.push_str(&run.text);
                }
            }
            Self::TrackedDelete(_) => {}
            Self::Opaque(o) => {
                if !o.zero_width {
                    out.push('\u{FFFC}');
                }
            }
        }
    }

    /// Whether the node shows text in the layout's text: an opaque node whose rendered text is
    /// not empty, or another node with text.
    pub(crate) fn shows_text(&self) -> bool {
        match self {
            Self::Opaque(opaque) => !opaque.rendered_text().is_empty(),
            other => other.text_len() > 0,
        }
    }
}

/// Editable paragraph block (`w:p`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParagraphNode {
    /// Stable node ID within the document.
    pub id: NodeId,
    /// Paragraph formatting properties.
    pub props: ParagraphProps,
    /// Ordered inline children.
    pub children: Vec<InlineNode>,
    /// Exact original `<w:p>...</w:p>` XML bytes; emitted verbatim while `dirty == false`.
    pub raw_xml: Option<String>,
    /// Whether this paragraph has been mutated since opening.
    pub dirty: bool,
}

impl ParagraphNode {
    /// Creates a fresh dirty paragraph with a single run (or empty if `text` is empty).
    #[must_use]
    pub fn new(id: NodeId, props: ParagraphProps, text: String, run_props: RunProps) -> Self {
        let children = if text.is_empty() {
            Vec::new()
        } else {
            vec![InlineNode::Run(RunNode {
                text,
                props: run_props,
            })]
        };
        Self {
            id,
            props,
            children,
            raw_xml: None,
            dirty: true,
        }
    }

    /// Flattened plain UTF-8 text of the paragraph.
    #[must_use]
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for child in &self.children {
            child.push_plain_text(&mut out);
        }
        out
    }

    /// Total UTF-8 byte length of the paragraph's plain text.
    #[must_use]
    pub fn text_len(&self) -> usize {
        self.children.iter().map(InlineNode::text_len).sum()
    }

    /// The index of the last inline node that shows text in the layout's text (see
    /// [`InlineNode::shows_text`]). None when no node shows any.
    pub(crate) fn last_shown(&self) -> Option<usize> {
        self.children.iter().rposition(InlineNode::shows_text)
    }

    /// The text that the layout's text shows of the inline node at `index` as one unit, or none
    /// when it shows its own text byte for byte: an opaque node's rendered text; for a page or
    /// a column break, the line end that ends its line, or no text when `hidden`, the indexes
    /// of the breaks that the layout's text does not show, holds it.
    fn unit_text(child: &InlineNode, index: usize, hidden: &[usize]) -> Option<String> {
        match child {
            InlineNode::Opaque(opaque) => Some(opaque.rendered_text()),
            _ if hidden.contains(&index) => Some(String::new()),
            InlineNode::Break {
                kind: BreakKind::Page | BreakKind::Column,
                ..
            } => Some("\n".to_owned()),
            _ => None,
        }
    }

    /// The text that the layout's text shows of the paragraph, without its list label: each
    /// inline node's own text, an opaque node's rendered text, a page or column break as a line
    /// end, and nothing for the breaks `hidden` (see [`Self::unit_text`]).
    pub(crate) fn shown_text(&self, hidden: &[usize]) -> String {
        let mut shown = String::new();
        for (index, child) in self.children.iter().enumerate() {
            match Self::unit_text(child, index, hidden) {
                Some(unit) => shown.push_str(&unit),
                None => child.push_plain_text(&mut shown),
            }
        }
        shown
    }

    /// Maps a UTF-8 byte offset in this paragraph's [`EditableDoc`](super::EditableDoc) space
    /// (excluding any list-label prefix) to the corresponding UTF-8 byte offset in the text that
    /// the layout shows of it ([`Self::shown_text`] with the breaks `hidden`), accounting for the
    /// span that each opaque inline node and each hidden break show.
    pub(crate) fn doc_offset_to_viewer_offset(&self, doc_offset: usize, hidden: &[usize]) -> usize {
        let mut doc_cur = 0usize;
        let mut view_cur = 0usize;
        for (index, child) in self.children.iter().enumerate() {
            let doc_len = child.text_len();
            if let Some(rendered) = Self::unit_text(child, index, hidden) {
                let view_len = rendered.len();
                if doc_offset <= doc_cur {
                    return view_cur;
                }
                if doc_offset < doc_cur + doc_len {
                    return view_cur + interior_viewer_offset(&rendered, doc_offset - doc_cur);
                }
                doc_cur += doc_len;
                view_cur += view_len;
            } else {
                if doc_offset <= doc_cur + doc_len {
                    return view_cur + (doc_offset - doc_cur);
                }
                doc_cur += doc_len;
                view_cur += doc_len;
            }
        }
        view_cur + doc_offset.saturating_sub(doc_cur)
    }

    /// Maps a UTF-8 byte offset in the text that the layout shows of the paragraph (after
    /// subtracting any list-label prefix), with the breaks `hidden`, back to this paragraph's
    /// [`EditableDoc`](super::EditableDoc) offset space.
    ///
    /// Offsets landing strictly inside an opaque inline node map to an interior offset inside that
    /// node's placeholder span so subsequent edits emit the node's typed [`EditRefusal`].
    pub(crate) fn viewer_offset_to_doc_offset(
        &self,
        viewer_offset: usize,
        hidden: &[usize],
    ) -> usize {
        let mut doc_cur = 0usize;
        let mut view_cur = 0usize;
        for (index, child) in self.children.iter().enumerate() {
            let doc_len = child.text_len();
            if let Some(rendered) = Self::unit_text(child, index, hidden) {
                let view_len = rendered.len();
                if view_len == 0 {
                    if viewer_offset <= view_cur {
                        return doc_cur;
                    }
                    doc_cur += doc_len;
                    continue;
                }
                if viewer_offset <= view_cur {
                    return doc_cur;
                }
                if viewer_offset < view_cur + view_len {
                    let local = viewer_offset - view_cur;
                    let first_ch = rendered.chars().next().map_or(1, char::len_utf8);
                    return doc_cur + if local <= first_ch { 1 } else { 2 };
                }
                doc_cur += doc_len;
                view_cur += view_len;
            } else {
                if viewer_offset <= view_cur + doc_len {
                    let mut text = String::new();
                    child.push_plain_text(&mut text);
                    let mut local = (viewer_offset - view_cur).min(text.len());
                    while local > 0 && !text.is_char_boundary(local) {
                        local -= 1;
                    }
                    return doc_cur + local;
                }
                doc_cur += doc_len;
                view_cur += doc_len;
            }
        }
        doc_cur
    }

    /// Returns the direct [`RunProps`] of the character starting at `offset` (used when replacing
    /// a selection so inherited style font/size defaults are not stamped as direct overrides).
    #[must_use]
    pub fn direct_run_props_at(&self, offset: usize) -> RunProps {
        let mut cursor = 0usize;
        for child in &self.children {
            let len = child.text_len();
            if len > 0
                && offset >= cursor
                && offset < cursor + len
                && let Some(props) = super::ops::first_run_props(child)
            {
                return props;
            }
            cursor += len;
        }
        super::ops::props_at_offset(self, offset)
    }
}

fn interior_viewer_offset(rendered: &str, local_doc: usize) -> usize {
    if rendered.is_empty() {
        return 0;
    }
    let mut chars = rendered.char_indices();
    let Some((_, first)) = chars.next() else {
        return 0;
    };
    let first_end = first.len_utf8();
    if first_end >= rendered.len() {
        return 0;
    }
    if local_doc <= 1 {
        return first_end;
    }
    chars.last().map_or(first_end, |(idx, _)| idx)
}

/// One cell (`<w:tc>`) inside an editable [`TableRowNode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCellNode {
    /// Explicit cell width in twips (`<w:tcW w:w="..." w:type="dxa"/>`).
    pub width_twips: i32,
    /// Ordered editable paragraphs inside this cell (always at least one per OOXML).
    pub paragraphs: Vec<ParagraphNode>,
}

/// One row (`<w:tr>`) inside an editable [`TableNode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRowNode {
    /// Cells in left-to-right column order (`<w:tc>`).
    pub cells: Vec<TableCellNode>,
}

/// Editable table block (`<w:tbl>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableNode {
    /// Stable node identifier of this table block.
    pub id: NodeId,
    /// Column widths in twips (`<w:gridCol w:w="..."/>`).
    pub col_widths_twips: Vec<i32>,
    /// Rows of cells (`<w:tr>`).
    pub rows: Vec<TableRowNode>,
    /// Exact original `<w:tbl>` XML when preserved untouched (`None` for newly inserted tables).
    pub raw_xml: Option<String>,
    /// Whether this table or any cell paragraph inside it has been mutated.
    pub dirty: bool,
}

impl TableNode {
    /// Whether this table or any paragraph inside its cells has been mutated.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
            || self.rows.iter().any(|row| {
                row.cells
                    .iter()
                    .any(|cell| cell.paragraphs.iter().any(|p| p.dirty))
            })
    }

    /// Total number of paragraphs across all cells in reading (row-major) order.
    #[must_use]
    pub fn paragraph_count(&self) -> usize {
        self.rows
            .iter()
            .flat_map(|row| row.cells.iter())
            .map(|cell| cell.paragraphs.len())
            .sum()
    }

    /// Iterates over every cell paragraph in reading (row-major) order.
    pub fn paragraphs(&self) -> impl Iterator<Item = &ParagraphNode> {
        self.rows
            .iter()
            .flat_map(|row| row.cells.iter())
            .flat_map(|cell| cell.paragraphs.iter())
    }
}

/// A change of the rows, the columns or the whole of an editable [`TableNode`], made at the cells
/// that a selection covers ([`super::EditableDoc::edit_table`]). A selection covers the rows and
/// the columns from the cell of its start to the cell of its end; a caret covers its own cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TableEdit {
    /// Inserts as many rows as the selection covers above its first row.
    InsertRowAbove,
    /// Inserts as many rows as the selection covers below its last row.
    InsertRowBelow,
    /// Inserts as many columns as the selection covers left of its first column.
    InsertColumnLeft,
    /// Inserts as many columns as the selection covers right of its last column.
    InsertColumnRight,
    /// Deletes the rows that the selection covers, and the table when they are all its rows.
    DeleteRow,
    /// Deletes the columns that the selection covers, and the table when they are all its
    /// columns.
    DeleteColumn,
    /// Deletes the table.
    DeleteTable,
}

/// Preserved opaque block element (table, locked SDT, equation paragraph, etc.).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpaqueBlockNode {
    /// Stable node ID within the document.
    pub id: NodeId,
    /// Kind of opaque construct for typed refusals.
    pub kind: OpaqueKind,
    /// Exact original XML bytes kept in place on export.
    pub raw_xml: String,
}

/// Top-level block node inside a story.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockNode {
    /// Editable paragraph (`w:p`).
    Paragraph(ParagraphNode),
    /// Editable table (`w:tbl`).
    Table(TableNode),
    /// Preserved opaque block (`w:tbl`, `w:sdt`, `m:oMathPara`, unknown XML).
    Opaque(OpaqueBlockNode),
}

impl BlockNode {
    /// Stable node identifier of this block.
    #[must_use]
    pub const fn id(&self) -> NodeId {
        match self {
            Self::Paragraph(p) => p.id,
            Self::Table(t) => t.id,
            Self::Opaque(o) => o.id,
        }
    }

    /// Whether this block has been mutated since opening.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        match self {
            Self::Paragraph(p) => p.dirty,
            Self::Table(t) => t.is_dirty(),
            Self::Opaque(_) => false,
        }
    }
}

/// Tri-state toggle value for toolbar controls driven by [`SelectionFormat`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TriState {
    /// Formatting is off across the entire selection.
    #[default]
    Off,
    /// Formatting is on across the entire selection.
    On,
    /// Selection contains both on and off runs (toolbar shows toggle as off / mixed).
    Mixed,
}

/// Resolved formatting state at the caret or across the active selection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "SelectionFormat mirrors independent OOXML spacing and pagination flags for UI controls"
)]
pub struct SelectionFormat {
    /// Bold state.
    pub bold: TriState,
    /// Italic state.
    pub italic: TriState,
    /// Underline state.
    pub underline: TriState,
    /// Strikethrough state.
    pub strike: TriState,
    /// Superscript state.
    pub superscript: TriState,
    /// Subscript state.
    pub subscript: TriState,
    /// Font family name (`None` when mixed across selection).
    pub font_family: Option<String>,
    /// Font size in half-points (`None` when mixed across selection).
    pub font_size_half_pt: Option<u32>,
    /// Text color RGB hex (`None` when automatic or mixed).
    pub text_color_hex: Option<String>,
    /// Text highlight color (`None` when unhighlighted or mixed).
    pub highlight: Option<HighlightColor>,
    /// Paragraph style (`None` when mixed across selection).
    pub style: Option<BuiltInStyle>,
    /// Paragraph alignment (`None` when mixed across selection).
    pub alignment: Option<Alignment>,
    /// Line spacing (`None` when mixed across selection).
    pub line_spacing: Option<LineSpacing>,
    /// Whether space before paragraph is non-zero.
    pub has_space_before: bool,
    /// Whether space after paragraph is non-zero.
    pub has_space_after: bool,
    /// Space before paragraph in twips (`None` when mixed across selection).
    pub space_before_twips: Option<u32>,
    /// Space after paragraph in twips (`None` when mixed across selection).
    pub space_after_twips: Option<u32>,
    /// Active list kind (`None` when not in a list or mixed).
    pub list_kind: Option<ListKind>,
    /// Current list level (`0..=8`) when inside a list.
    pub list_level: Option<u8>,
    /// Left indent in twips (`None` when mixed).
    pub indent_left_twips: Option<i32>,
    /// Right indent in twips (`None` when mixed).
    pub indent_right_twips: Option<i32>,
    /// First-line indent in twips (`None` when mixed).
    pub indent_first_line_twips: Option<i32>,
    /// Resolved paragraph tab stops (empty when none or mixed across paragraphs).
    pub tab_stops: Vec<TabStop>,
    /// Active hyperlink URL if the caret or selection lies inside a hyperlink.
    pub active_link_url: Option<String>,
    /// Active hyperlink hover tooltip if the caret or selection lies inside a hyperlink.
    pub link_tooltip: Option<String>,
    /// Keep with next paragraph flag.
    pub keep_with_next: bool,
    /// Keep lines together flag.
    pub keep_lines_together: bool,
    /// Widow/orphan control flag.
    pub widow_control: bool,
    /// Page break before paragraph flag.
    pub page_break_before: bool,
}

/// Word and character count metrics for a document or active selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordCount {
    /// Number of pages (from layout when available, else 1).
    pub pages: usize,
    /// Number of whitespace-separated words.
    pub words: usize,
    /// Character count excluding whitespace.
    pub chars_no_spaces: usize,
    /// Character count including spaces.
    pub chars_with_spaces: usize,
    /// Number of paragraphs.
    pub paragraphs: usize,
    /// Number of lines (breaks + paragraphs, or layout lines when supplied).
    pub lines: usize,
}

/// Multi-format clipboard payload produced by Copy/Cut and consumed by Paste.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardPayload {
    /// Serialized internal OOXML paragraph/run fragment (`<w:p>...</w:p>`), if available.
    pub ooxml_fragment: Option<String>,
    /// Sanitized HTML representation for interoperability with external apps.
    pub html: Option<String>,
    /// Plain text representation (`\r\n` line endings on copy).
    pub plain_text: String,
}

/// Search options for document Find and Replace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindQuery {
    /// Text needle to search for.
    pub needle: String,
    /// Whether matching is case-sensitive.
    pub match_case: bool,
    /// Whether matches must align to word boundaries.
    pub whole_word: bool,
}

/// One search match inside a story.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindMatch {
    /// Matched range inside the document.
    pub range: DocRange,
}
