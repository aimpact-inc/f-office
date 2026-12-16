//! Unified typed editor commands, view state, and command outcomes.

use f_office::transaction::{
    BuiltInStyle, CellBorderSides, EditPosition, EditRange, FindQuery, Fragment, PageSetup,
    TabStopKind,
};
use f_office::{
    Alignment, BorderLine, BorderStyle, HighlightColor, Length, LineSpacing, LineStyle,
};

use super::Selection;

/// Standard line spacing presets exposed in the editor UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineSpacingPreset {
    /// Single spacing (1.0x = 240/240).
    Single,
    /// 1.15x spacing (276/240).
    OnePointOneFive,
    /// 1.5x spacing (360/240).
    OnePointFive,
    /// Double spacing (2.0x = 480/240).
    Double,
    /// 2.5x spacing (600/240).
    TwoPointFive,
    /// 3.0x spacing (720/240).
    Triple,
}

impl LineSpacingPreset {
    /// The preset as a [`LineSpacing`] rule in 240ths of a line.
    #[must_use]
    pub const fn to_spacing(self) -> LineSpacing {
        let lines_240: i64 = match self {
            Self::Single => 240,
            Self::OnePointOneFive => 276,
            Self::OnePointFive => 360,
            Self::Double => 480,
            Self::TwoPointFive => 600,
            Self::Triple => 720,
        };
        LineSpacing::Auto(lines_240)
    }
}

/// Zoom setting for the document canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ZoomLevel {
    /// Fit page width to viewport.
    FitWidth,
    /// Fixed zoom percentage in Word's range (`10..=500`, default `100`).
    Percent(u16),
    /// Standard 100% view.
    #[default]
    Actual,
}

impl ZoomLevel {
    /// Clamps a typed percentage into Word's valid `10..=500` range.
    #[must_use]
    pub const fn clamped_percent(percent: u16) -> Self {
        let clamped = if percent < 10 {
            10
        } else if percent > 500 {
            500
        } else {
            percent
        };
        Self::Percent(clamped)
    }

    /// Numeric zoom percentage when fixed, or `None` for [`Self::FitWidth`].
    #[must_use]
    pub const fn percent(self) -> Option<u16> {
        match self {
            Self::FitWidth => None,
            Self::Actual => Some(100),
            Self::Percent(p) => Some(p),
        }
    }
}

/// Color theme mode for the editor chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    /// Follow host operating system appearance.
    #[default]
    System,
    /// Light theme.
    Light,
    /// Dark theme.
    Dark,
}

/// The unit in which the editor shows the lengths of its rulers and dialogs and reads the lengths
/// typed there, as Word's "Show measurements in units of" does. The document keeps its lengths in
/// twips; the unit changes only what the person sees and types.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MeasurementUnit {
    /// Inches: the unit of the regions that measure in inches, and of a locale that names no
    /// language.
    #[default]
    Inches,
    /// Centimeters: the unit of the regions that measure in the metric system.
    Centimeters,
    /// Millimeters.
    Millimeters,
}

/// The regions that measure in inches, by their two-letter and their three-digit codes: the
/// United States, Liberia and Myanmar.
const INCH_REGIONS: [&str; 6] = ["US", "LR", "MM", "840", "430", "104"];

/// The languages whose likely region measures in inches, for a locale that names no region:
/// English (the United States) and Burmese (Myanmar).
const INCH_LANGUAGES: [&str; 2] = ["en", "my"];

impl MeasurementUnit {
    /// The unit of a locale: a BCP 47 language tag, such as `en-US` or `de`, or a POSIX locale,
    /// such as `de_DE.UTF-8`. A locale whose region is the United States, Liberia or Myanmar
    /// measures in inches, and one with another region in centimeters. A locale without a region
    /// measures in inches for English and Burmese and in centimeters for every other language.
    /// A locale that names no language, such as an empty one, `C` or `POSIX`, measures in
    /// inches, the unit of Word's default setup.
    #[must_use]
    pub fn from_locale(locale: &str) -> Self {
        let tag = locale.split(['.', '@']).next().unwrap_or_default().trim();
        let mut subtags = tag.split(['-', '_']);
        let language = subtags.next().unwrap_or_default();
        let is_language = matches!(language.len(), 2 | 3 | 5..=8)
            && language.bytes().all(|byte| byte.is_ascii_alphabetic())
            && !language.eq_ignore_ascii_case("posix");
        if !is_language {
            return Self::Inches;
        }
        // An extended language subtag (three letters) and a script (four letters) may come
        // before the region; a variant, an extension or a private use part ends the search.
        let region = subtags
            .find(|subtag| {
                !(matches!(subtag.len(), 3 | 4) && subtag.bytes().all(|b| b.is_ascii_alphabetic()))
            })
            .filter(|subtag| {
                (subtag.len() == 2 && subtag.bytes().all(|b| b.is_ascii_alphabetic()))
                    || (subtag.len() == 3 && subtag.bytes().all(|b| b.is_ascii_digit()))
            });
        let inches = match region {
            Some(region) => INCH_REGIONS
                .iter()
                .any(|code| code.eq_ignore_ascii_case(region)),
            None => INCH_LANGUAGES
                .iter()
                .any(|code| code.eq_ignore_ascii_case(language)),
        };
        if inches {
            Self::Inches
        } else {
            Self::Centimeters
        }
    }
}

/// Modal dialog or popover requested by a UI command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UiDialog {
    /// Focus the document title field in the header bar.
    FocusTitle,
    /// Page setup dialog (orientation, paper size, margins).
    PageSetup,
    /// Find bar (search row only).
    Find,
    /// Find and replace bar (search + replace rows).
    FindAndReplace,
    /// Insert / edit hyperlink popover.
    LinkPopover,
    /// Insert table row×column grid picker dialog.
    InsertTable,
    /// Table properties dialog (the row height and the column width of the cells).
    TableProperties,
    /// Paragraph indentation options dialog.
    Indentation,
    /// Custom line & paragraph spacing dialog.
    CustomSpacing,
    /// Word count dialog.
    WordCount,
    /// Search-the-menus command palette.
    MenuSearch,
    /// Keyboard shortcuts dialog.
    KeyboardShortcuts,
}

/// The text that an input method composes (**IME composition**): it stands in the document as
/// text of the current version, which the editor underlines, and its transactions make one step
/// of the history with the text that commits it; cancelling it undoes that step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ImeComposition {
    /// The text composed so far.
    pub text: String,
    /// The caret's byte offset in `text`, if the input method gives one.
    pub cursor_utf8: Option<usize>,
    /// Where the composed text stands in the current version.
    pub range: EditRange,
}

/// Non-document editor view flags kept on [`super::EditorSession`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "EditorViewState holds independent UI toggle flags"
)]
pub struct EditorViewState {
    /// Whether horizontal and vertical rulers are visible (off by default).
    pub show_ruler: bool,
    /// Whether non-printing formatting marks (`¶`, spaces, tabs) are visible.
    pub show_formatting_marks: bool,
    /// Whether menu bar and header are collapsed (`Ctrl+F1`).
    pub compact_chrome: bool,
    /// Whether the word count status pill is shown while typing.
    pub show_word_count_pill: bool,
    /// Whether one-shot Format Painter mode is armed (next click/selection applies copied format).
    pub paint_format_active: bool,
    /// Active canvas zoom setting.
    pub zoom: ZoomLevel,
    /// Active UI theme mode.
    pub theme: ThemeMode,
    /// The unit of the rulers' marks and of the dialogs' lengths.
    pub unit: MeasurementUnit,
    /// Currently open dialog or popover, if any.
    pub active_dialog: Option<UiDialog>,
    /// The line that the table border commands draw.
    pub border_pen: BorderPen,
}

impl Default for EditorViewState {
    fn default() -> Self {
        Self {
            show_ruler: true,
            show_formatting_marks: false,
            compact_chrome: false,
            show_word_count_pill: true,
            paint_format_active: false,
            zoom: ZoomLevel::Actual,
            theme: ThemeMode::System,
            unit: MeasurementUnit::Inches,
            active_dialog: None,
            border_pen: BorderPen::default(),
        }
    }
}

/// The widths that a border pen takes, in eighths of a point (`w:sz`): from a quarter of a point
/// to 12 points, as Word's borders.
pub const BORDER_PEN_WIDTHS: std::ops::RangeInclusive<u8> = 2..=96;

/// The width of Word's pen when a session starts, in eighths of a point: half a point.
const DEFAULT_PEN_WIDTH: u8 = 4;

/// The line that the table border commands draw (**border pen**), as the pen of Word's table
/// borders: its style, or none to take borders away, its width and its color. A session starts
/// with Word's pen, a single line half a point wide of the automatic color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BorderPen {
    /// The style of the line, or `None` for no line.
    pub style: Option<BorderStyle>,
    /// The width of the line in eighths of a point (`w:sz`), within [`BORDER_PEN_WIDTHS`].
    pub width_eighth_points: u8,
    /// The color of the line, or `None` for automatic.
    pub color: Option<[u8; 3]>,
}

impl BorderPen {
    /// The line that the pen draws, or none when it takes borders away.
    #[must_use]
    pub fn line(self) -> Option<BorderLine> {
        let style = self.style?;
        let width = Length::from_eighth_points(i64::from(self.width_eighth_points))?;
        Some(BorderLine::new(style, width, Length::ZERO, self.color))
    }
}

impl Default for BorderPen {
    fn default() -> Self {
        Self {
            style: Some(BorderStyle::Lines(LineStyle::Single)),
            width_eighth_points: DEFAULT_PEN_WIDTH,
            color: None,
        }
    }
}

/// Outcome returned when an [`EditorCommand`] succeeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandOutcome {
    /// Command was a valid no-op (e.g., Backspace at story start, cancelling an empty IME).
    NoOp,
    /// Document AST changed and revision incremented.
    DocumentChanged {
        /// New document revision number.
        revision: u64,
    },
    /// Only selection or find-match highlight moved (document bytes unchanged).
    SelectionChanged,
    /// The fragment that `Copy` or `Cut` copied (with the document changed for `Cut`).
    Clipboard {
        /// The fragment to write to the platform clipboard in its formats.
        payload: Fragment,
        /// Whether the document was also mutated (`true` for `Cut`, `false` for `Copy`).
        mutated: bool,
    },
    /// Result of `ReplaceAll`, giving the number of replaced occurrences.
    Replaced {
        /// Number of matches replaced in a single undo step.
        count: usize,
    },
    /// View state or dialog visibility updated.
    ViewUpdated,
    /// Host should immediately flush a save of the current document bytes.
    SaveRequested,
}

/// Single typed operation enum routed through [`super::EditorSession::dispatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorCommand {
    // --- History & Save ---
    /// Undo the last editing step (`Ctrl+Z`).
    Undo,
    /// Redo the last undone step (`Ctrl+Y`).
    Redo,
    /// Request an immediate save through the host (`Ctrl+S`).
    SaveNow,

    // --- Text Editing & Selection ---
    /// Insert plain text at the current selection (replacing any non-collapsed selection).
    InsertText(String),
    /// Replace a specific explicit range with `text`.
    ReplaceRange {
        /// Target range to replace.
        range: EditRange,
        /// Replacement UTF-8 text.
        text: String,
    },
    /// Delete backward (`Backspace`).
    DeleteBackward,
    /// Delete forward (`Delete`).
    DeleteForward,
    /// Delete to the start of the previous word (`Ctrl+Backspace`).
    DeleteWordBackward,
    /// Delete to the start of the next word (`Ctrl+Delete`).
    DeleteWordForward,
    /// Delete the active selection (`Edit > Delete`).
    DeleteSelection,
    /// Split the current paragraph (`Enter`).
    SplitParagraph,
    /// Insert a soft line break (`Shift+Enter`).
    InsertLineBreak,
    /// Insert an explicit page break (`Ctrl+Enter`).
    InsertPageBreak,
    /// Insert an explicit column break (`Ctrl+Shift+Enter`).
    InsertColumnBreak,
    /// Insert a standard horizontal rule paragraph (`Insert > Horizontal line`).
    InsertHorizontalLine,
    /// Insert an editable `rows` x `cols` table at the current selection.
    InsertTable {
        /// Number of rows (`1..=20`).
        rows: usize,
        /// Number of columns (`1..=20`).
        cols: usize,
    },
    /// Insert an inline PNG, JPEG, GIF, WebP or SVG image at the current selection.
    InsertImage {
        /// Raw encoded image bytes (PNG, JPEG, GIF, WebP or SVG).
        bytes: Vec<u8>,
        /// Optional source filename for alt/display metadata.
        filename: Option<String>,
    },
    /// Insert or delete rows or columns of the table at the selection, or delete the table.
    EditTable(TableEdit),
    /// Move the right border of the table cell that holds `at`, a line of its table's grid, by
    /// `change_twips`, to the right for a positive move, as one undo step: the column on the
    /// left of the line grows and the column on its right shrinks by as much, or at the table's
    /// right edge the table grows or shrinks. The selection stays.
    ResizeTableColumn {
        /// A place in the cell.
        at: EditPosition,
        /// The move of the border, in twips.
        change_twips: i32,
    },
    /// Set the height of the row of the table cell that holds `at` to `height_twips`, as one
    /// undo step: its exact height when the row has one, else its least height. The selection
    /// stays.
    ResizeTableRow {
        /// A place in a cell of the row.
        at: EditPosition,
        /// The height of the row, in twips.
        height_twips: u32,
    },
    /// Set the size of the table cells of the selection, from the cell of its start to the cell
    /// of its end, as one undo step, as the boxes of Word's cell size and Table Properties do:
    /// each row of the selection takes the height `height_twips`, its exact height when the row
    /// has one, else its least height; each cell of the selection's first row takes the width
    /// `width_twips`, and the table grows or shrinks by the change, the other columns keeping
    /// their widths. `None` keeps that size. The selection stays.
    SetCellSize {
        /// The height of each row, in twips.
        height_twips: Option<u32>,
        /// The width of each cell of the first row, in twips.
        width_twips: Option<u32>,
    },
    /// Set the borders `sides` of the table cells of the selection, from the cell of its start
    /// to the cell of its end, to `line`, or to no line for `None`, as one undo step. The cells
    /// beside the selection take the line on their sides that face it. The selection stays.
    SetCellBorders {
        /// The sides of the cells that change.
        sides: CellBorderSides,
        /// The line of those sides.
        line: Option<BorderLine>,
    },
    /// Set the borders `sides` of the table cells of the selection to the line of the session's
    /// border pen ([`EditorViewState::border_pen`]), or to no line when the pen has none, as
    /// [`EditorCommand::SetCellBorders`] does.
    ApplyBorderPen(CellBorderSides),
    /// Handle `Tab`: in a table cell, select the next cell's contents, or add a row after the
    /// table's last cell and move into its first cell; elsewhere list demote, first-line indent
    /// at paragraph start, or literal tab.
    InsertTab,
    /// Handle `Shift+Tab`: in a table cell, select the previous cell's contents; elsewhere list
    /// promote or outdent.
    OutdentTab,
    /// Insert a tab character (`Ctrl+Tab`), which also types a tab in a table cell, where `Tab`
    /// moves to the next cell.
    InsertTabCharacter,
    /// Select the entire active story (`Ctrl+A`).
    SelectAll,
    /// Update the active caret or selection.
    SetSelection(Selection),
    /// Update live IME pre-edit text without mutating the document or undo stack.
    ImePreedit {
        /// Marked pre-edit text.
        text: String,
        /// Caret UTF-8 byte offset within `text`.
        cursor_utf8: Option<usize>,
    },
    /// Commit an IME composition as a single atomic undo step.
    ImeCommit(String),
    /// Cancel an active IME composition with zero change to document or undo history.
    ImeCancel,

    // --- Clipboard ---
    /// Copy the active selection to a [`Fragment`] in the clipboard's formats (`Ctrl+C`).
    Copy,
    /// Cut the active selection (copy + delete in a single undo step, `Ctrl+X`).
    Cut,
    /// Paste a fragment from the clipboard (`Ctrl+V`).
    Paste(Fragment),
    /// Paste the fragment's plain text only, with the formatting at the caret (`Ctrl+Shift+V`).
    PasteTextOnly(Fragment),

    // --- Character Formatting ---
    /// Toggle bold (`Ctrl+B`).
    ToggleBold,
    /// Toggle italic (`Ctrl+I`).
    ToggleItalic,
    /// Toggle single underline (`Ctrl+U`).
    ToggleUnderline,
    /// Toggle strikethrough.
    ToggleStrikethrough,
    /// Toggle superscript (`Ctrl+Shift+=`).
    ToggleSuperscript,
    /// Toggle subscript (`Ctrl+=`).
    ToggleSubscript,
    /// Set font family name.
    SetFontFamily(String),
    /// Set font size in half-points (`2..=3276`, e.g. `22` = 11 pt).
    SetFontSize(u32),
    /// Step font size up along Word's standard ladder (`Ctrl+Shift+.`).
    GrowFont,
    /// Step font size down along Word's standard ladder (`Ctrl+Shift+,`).
    ShrinkFont,
    /// Increase font size by 1 point (`Ctrl+]`).
    GrowFontOnePoint,
    /// Decrease font size by 1 point (`Ctrl+[`).
    ShrinkFontOnePoint,
    /// Set text RGB hex color (6 hex digits) or `None` for Automatic.
    SetTextColor(Option<String>),
    /// Set text highlight color or `None` for No Color.
    SetHighlight(Option<HighlightColor>),
    /// Reset direct character formatting (`Ctrl+Space`).
    ResetCharacterFormatting,
    /// Reset paragraph formatting (`Ctrl+Q`).
    ResetParagraphFormatting,
    /// Clear both character and paragraph direct formatting.
    ClearFormatting,
    /// Copy run and paragraph formatting at the caret/selection (`Alt+Ctrl+C`).
    CopyFormatting,
    /// Apply previously copied formatting to the active selection or word/paragraph (`Alt+Ctrl+V`).
    PasteFormatting,
    /// Toggle one-shot Format Painter toolbar mode (copies format when turning on, cancels when off).
    TogglePaintFormat,
    /// Cancel armed Format Painter mode (`Escape`) without modifying the document.
    CancelPaintFormat,

    // --- Paragraph, Lists & Tabs ---
    /// Apply a built-in paragraph style (`Normal`, `Title`, `Subtitle`, `Heading 1` to `Heading 6`,
    /// `List Bullet`).
    ApplyStyle(BuiltInStyle),
    /// Set paragraph horizontal alignment (`Ctrl+L/E/R/J`).
    Align(Alignment),
    /// Increase indent or list nesting level (`Ctrl+M`).
    IncreaseIndent,
    /// Decrease indent or list nesting level (`Ctrl+Shift+M`).
    DecreaseIndent,
    /// Set explicit paragraph indents in twips.
    SetIndents {
        /// Left indent in twips.
        left_twips: Option<i32>,
        /// Right indent in twips.
        right_twips: Option<i32>,
        /// First-line (positive) or hanging (negative) indent in twips.
        first_line_twips: Option<i32>,
    },
    /// Set line spacing to a standard preset.
    SetLineSpacing(LineSpacingPreset),
    /// Set custom line spacing and space before/after in twips.
    SetCustomSpacing {
        /// Line spacing rule.
        line_spacing: Option<LineSpacing>,
        /// Space before paragraph in twips.
        space_before_twips: Option<u32>,
        /// Space after paragraph in twips.
        space_after_twips: Option<u32>,
    },
    /// Set paragraph line spacing and space before/after in twips (dialog apply alias).
    SetParagraphSpacing {
        /// Line spacing rule.
        line_spacing: Option<LineSpacing>,
        /// Space before paragraph in twips.
        space_before_twips: Option<u32>,
        /// Space after paragraph in twips.
        space_after_twips: Option<u32>,
    },
    /// Toggle 12 pt space before paragraph (`Ctrl+0`).
    ToggleSpaceBefore,
    /// Toggle 8 pt space after paragraph.
    ToggleSpaceAfter,
    /// Toggle a paragraph pagination flag.
    TogglePagination(PaginationFlag),
    /// Toggle bulleted list membership on the active paragraphs (`Ctrl+Shift+8`).
    ToggleBulletedList,
    /// Toggle numbered list membership on the active paragraphs (`Ctrl+Shift+7`).
    ToggleNumberedList,
    /// Apply or remove a bulleted list.
    ApplyBullets(BulletChoice),
    /// Apply or remove a numbered list.
    ApplyNumbering(NumberingChoice),
    /// Add a tab stop of a kind at a place in twips.
    AddTabStop(TabStopKind, i32),
    /// Move a tab stop from `from_twips` to `to_twips`.
    MoveTabStop {
        /// Existing stop position in twips.
        from_twips: i32,
        /// New stop position in twips.
        to_twips: i32,
    },
    /// Remove the tab stop at `position_twips`.
    RemoveTabStop(i32),

    // --- Links ---
    /// Insert a new external/internal hyperlink or edit the link at the selection.
    InsertOrEditLink {
        /// Destination URL or `#bookmark`.
        url: String,
        /// Optional display text override (used when inserting or renaming link text).
        text: Option<String>,
        /// Optional hover tooltip.
        tooltip: Option<String>,
    },
    /// Apply a hyperlink URL, display text, and tooltip from the link popover.
    ApplyLink {
        /// Destination URL or `#bookmark`.
        url: String,
        /// Optional display text override.
        text: Option<String>,
        /// Optional hover tooltip.
        tooltip: Option<String>,
    },
    /// Remove hyperlink markup at the selection while keeping its text.
    RemoveLink,
    /// Copy the active hyperlink's URL to the clipboard without mutating the document.
    CopyLink,

    // --- Page Setup ---
    /// Apply a complete [`PageSetup`] (validated before committing).
    SetPageSetup(PageSetup),
    /// Update one or more page margins in twips (from ruler drag).
    SetMargins {
        /// Top margin in twips.
        top_twips: Option<i32>,
        /// Bottom margin in twips.
        bottom_twips: Option<i32>,
        /// Left margin in twips.
        left_twips: Option<i32>,
        /// Right margin in twips.
        right_twips: Option<i32>,
    },
    /// Set equal-width section column count (`1`, `2`, or `3` columns with 0.5 in / 720 twip spacing).
    SetColumns(u8),

    // --- Find & Replace ---
    /// Set active search query and jump to the first match after the caret.
    SetFindQuery(FindQuery),
    /// Advance to the next match (wrapping around).
    FindNext,
    /// Move to the previous match (wrapping around).
    FindPrevious,
    /// Replace the active match with `replacement` and advance to the next match.
    ReplaceCurrent(String),
    /// Replace every match in the document in a single undo step.
    ReplaceAll(String),
    /// Close the find bar while preserving the current selection.
    CloseFind,

    // --- View & Dialog Chrome Commands ---
    /// Toggle horizontal and vertical rulers.
    ToggleRuler,
    /// Toggle non-printing formatting marks (`Ctrl+Shift+8`).
    ToggleFormattingMarks,
    /// Toggle compact chrome / hidden menus (`Ctrl+F1`).
    ToggleCompactChrome,
    /// Toggle the live word count status pill.
    ToggleWordCountPill,
    /// Set canvas zoom level.
    SetZoom(ZoomLevel),
    /// Zoom in to the viewer's next zoom step. The view of the pages carries it out, as the
    /// steps follow the zoom that the pages have; the session keeps the level that results.
    ZoomIn,
    /// Zoom out to the viewer's next zoom step, as [`EditorCommand::ZoomIn`] does.
    ZoomOut,
    /// Scroll to the page with this index, 0 for the first page. The view of the pages carries
    /// it out; it changes nothing in the session.
    GoToPage(usize),
    /// Set editor theme mode.
    SetTheme(ThemeMode),
    /// Set the unit of the rulers and the dialogs' lengths.
    SetMeasurementUnit(MeasurementUnit),
    /// Set the style of the border pen, or `None` for a pen that takes borders away.
    SetBorderPenStyle(Option<BorderStyle>),
    /// Set the width of the border pen in eighths of a point; a width outside
    /// [`BORDER_PEN_WIDTHS`] changes nothing.
    SetBorderPenWidth(u8),
    /// Set the color of the border pen, or `None` for automatic.
    SetBorderPenColor(Option<[u8; 3]>),
    /// Focus the document title field.
    FocusTitle,
    /// Open the Page Setup dialog.
    OpenPageSetup,
    /// Open the Find bar (`Ctrl+F`).
    OpenFind,
    /// Open the Find and Replace bar (`Ctrl+H`).
    OpenReplace,
    /// Open the Insert/Edit Link popover (`Ctrl+K`).
    OpenLinkPopover,
    /// Open the Insert > Table grid picker.
    OpenInsertTable,
    /// Open the Table Properties dialog of the table cell at the selection.
    OpenTableProperties,
    /// Open the platform file picker to insert an image (`Insert > Image`). The host carries it
    /// out and inserts the chosen file with [`EditorCommand::InsertImage`]; the edit session
    /// itself has no picker, and changes nothing for it.
    OpenInsertImage,
    /// Open the Indentation Options dialog.
    OpenIndentation,
    /// Open the Custom Spacing dialog.
    OpenSpacing,
    /// Open the Word Count dialog (`Ctrl+Shift+G`).
    OpenWordCount,
    /// Open Search the Menus (`Alt+Q`).
    OpenMenuSearch,
    /// Open the Keyboard Shortcuts dialog (`Ctrl+/`).
    OpenShortcuts,
    /// Close any open modal dialog or popover.
    CloseDialog,
}

/// Makes [`EditorCommandKind`], with one kind for each variant of [`EditorCommand`] named in its
/// list, and [`EditorCommand::kind`], whose match names each variant: a variant of the command
/// that the list leaves out stops the build at that match.
macro_rules! command_kinds {
    ($($kind:ident),+ $(,)?) => {
        /// The kind of an [`EditorCommand`] (**Command kind**): its variant without its data.
        ///
        /// It is not `#[non_exhaustive]`: a match on it in another crate names every kind, so
        /// that a new command stops the build of each table of commands until the table has it.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum EditorCommandKind {
            $(
                #[doc = concat!("[`EditorCommand::", stringify!($kind), "`].")]
                $kind,
            )+
        }

        impl EditorCommandKind {
            /// Every kind, in the order of the variants of [`EditorCommand`].
            pub const ALL: &'static [Self] = &[$(Self::$kind),+];
        }

        impl EditorCommand {
            /// The command's kind.
            #[must_use]
            pub const fn kind(&self) -> EditorCommandKind {
                match self {
                    $(Self::$kind { .. } => EditorCommandKind::$kind,)+
                }
            }
        }
    };
}

command_kinds! {
    Undo, Redo, SaveNow, InsertText, ReplaceRange, DeleteBackward, DeleteForward,
    DeleteWordBackward, DeleteWordForward, DeleteSelection, SplitParagraph, InsertLineBreak,
    InsertPageBreak, InsertColumnBreak, InsertHorizontalLine, InsertTable, InsertImage, EditTable,
    ResizeTableColumn, ResizeTableRow, SetCellSize, SetCellBorders, ApplyBorderPen, InsertTab,
    OutdentTab, InsertTabCharacter,
    SelectAll, SetSelection, ImePreedit, ImeCommit, ImeCancel, Copy, Cut, Paste, PasteTextOnly,
    ToggleBold, ToggleItalic, ToggleUnderline, ToggleStrikethrough, ToggleSuperscript,
    ToggleSubscript, SetFontFamily, SetFontSize, GrowFont, ShrinkFont, GrowFontOnePoint,
    ShrinkFontOnePoint, SetTextColor, SetHighlight, ResetCharacterFormatting,
    ResetParagraphFormatting, ClearFormatting, CopyFormatting, PasteFormatting, TogglePaintFormat,
    CancelPaintFormat, ApplyStyle, Align, IncreaseIndent, DecreaseIndent, SetIndents,
    SetLineSpacing, SetCustomSpacing, SetParagraphSpacing, ToggleSpaceBefore, ToggleSpaceAfter,
    TogglePagination, ToggleBulletedList, ToggleNumberedList, ApplyBullets, ApplyNumbering,
    AddTabStop, MoveTabStop, RemoveTabStop, InsertOrEditLink, ApplyLink, RemoveLink, CopyLink,
    SetPageSetup, SetMargins, SetColumns, SetFindQuery, FindNext, FindPrevious, ReplaceCurrent,
    ReplaceAll, CloseFind, ToggleRuler, ToggleFormattingMarks, ToggleCompactChrome,
    ToggleWordCountPill, SetZoom, ZoomIn, ZoomOut, GoToPage, SetTheme, SetMeasurementUnit,
    SetBorderPenStyle, SetBorderPenWidth, SetBorderPenColor,
    FocusTitle, OpenPageSetup, OpenFind, OpenReplace, OpenLinkPopover, OpenInsertTable,
    OpenTableProperties, OpenInsertImage, OpenIndentation, OpenSpacing, OpenWordCount, OpenMenuSearch, OpenShortcuts,
    CloseDialog,
}

/// A paragraph's property of pagination that a command turns on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaginationFlag {
    /// Keep the paragraph on the page of the next one (`w:keepNext`).
    KeepWithNext,
    /// Keep the paragraph's lines on one page (`w:keepLines`).
    KeepLinesTogether,
    /// Keep a paragraph's first and last lines from standing alone on a page
    /// (`w:widowControl`).
    WidowOrphanControl,
    /// Start the paragraph on a new page (`w:pageBreakBefore`).
    PageBreakBefore,
}

/// The bullets of Word's bullet library that a command applies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BulletChoice {
    /// The filled round bullet of the library's bullet list.
    #[default]
    Disc,
    /// No bullets: the paragraphs leave their list.
    None,
}

/// The numbers of Word's numbering library that a command applies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NumberingChoice {
    /// Arabic numbers followed by a period: 1. 2. 3.
    #[default]
    Decimal,
    /// No numbers: the paragraphs leave their list.
    None,
}

/// A change of the rows or columns of the table at the selection, or of the whole table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TableEdit {
    /// Insert a row above the rows of the selection.
    InsertRowAbove,
    /// Insert a row below the rows of the selection.
    InsertRowBelow,
    /// Insert a column left of the columns of the selection.
    InsertColumnLeft,
    /// Insert a column right of the columns of the selection.
    InsertColumnRight,
    /// Delete the rows of the selection.
    DeleteRow,
    /// Delete the columns of the selection.
    DeleteColumn,
    /// Delete the table.
    DeleteTable,
}
