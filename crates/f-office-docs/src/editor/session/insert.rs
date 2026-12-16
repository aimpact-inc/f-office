//! The commands that insert blocks and change sections: a horizontal line, a table and the
//! changes of its rows and columns, sizes and borders, a picture, hyperlinks, and the page
//! setup.

use f_office::edit::{EditLimits, Inline, image_file};
use f_office::transaction::{
    Affinity, BuiltInStyle, CellBorderSides, Edit, EditPosition, EditRange, HistoryMode, NewTable,
    NodeKey, PageSetup, ParagraphProperty, SectionProperty,
};
use f_office::{BorderLine, BorderSide, BorderStyle, Length, LineStyle, LinkTarget};

use super::{EditorSession, inserted, is_empty};
use crate::editor::commands::{BORDER_PEN_WIDTHS, CommandOutcome, EditorCommand, TableEdit};
use crate::editor::{EditRefusal, Selection, SourceHost, words};

/// The most rows and the most columns of a table that [`EditorCommand::InsertTable`] makes.
const MOST_TABLE_SIZE: usize = 20;

/// The text width that a table takes when the margins of its section leave none:
/// that of a US Letter page with one-inch margins, in twips.
const FALLBACK_WIDTH: i32 = 9_360;

/// The space between the columns that [`EditorCommand::SetColumns`] makes: half an inch, in
/// twips.
const COLUMN_SPACE: u32 = 720;

/// The most columns of a section that Word takes.
const MOST_COLUMNS: u8 = 45;

/// The least width and height of a page that Page Setup takes: an inch, in twips.
const LEAST_PAGE: i32 = 1_440;

/// The least width and height that the margins and the spaces between the columns leave for
/// text: half an inch, in twips.
const LEAST_TEXT: i32 = 720;

/// The width of the line under a horizontal line's paragraph in eighths of a point, and its
/// distance from the text in points.
const RULE_LINE: (i64, i64) = (6, 1);

/// The description of a picture whose file has no name.
const PICTURE_DESCRIPTION: &str = "Picture";

/// The character style of the text of a hyperlink.
const LINK_STYLE: &str = "Hyperlink";

/// The table style of a new table.
const TABLE_STYLE: &str = "TableGrid";

/// Whether the commands of this module run `cmd`.
pub(super) const fn handles(cmd: &EditorCommand) -> bool {
    matches!(
        cmd,
        EditorCommand::InsertHorizontalLine
            | EditorCommand::InsertTable { .. }
            | EditorCommand::InsertImage { .. }
            | EditorCommand::EditTable(_)
            | EditorCommand::ResizeTableColumn { .. }
            | EditorCommand::ResizeTableRow { .. }
            | EditorCommand::SetCellSize { .. }
            | EditorCommand::SetCellBorders { .. }
            | EditorCommand::SetBorderPenStyle(_)
            | EditorCommand::SetBorderPenWidth(_)
            | EditorCommand::SetBorderPenColor(_)
            | EditorCommand::ApplyBorderPen(_)
            | EditorCommand::InsertOrEditLink { .. }
            | EditorCommand::ApplyLink { .. }
            | EditorCommand::RemoveLink
            | EditorCommand::SetPageSetup(_)
            | EditorCommand::SetMargins { .. }
            | EditorCommand::SetColumns(_)
    )
}

impl<H: SourceHost> EditorSession<H> {
    pub(super) fn dispatch_insert(
        &mut self,
        cmd: EditorCommand,
    ) -> Result<CommandOutcome, EditRefusal> {
        let outcome = match cmd {
            EditorCommand::InsertHorizontalLine => self.insert_horizontal_line(),
            EditorCommand::InsertTable { rows, cols } => self.insert_new_table(rows, cols),
            EditorCommand::InsertImage { bytes, filename } => {
                self.insert_picture(bytes, filename.as_deref())
            }
            EditorCommand::EditTable(edit) => self.edit_table(edit),
            EditorCommand::ResizeTableColumn { at, change_twips } => {
                self.edit_cell_at(at, |cell| Edit::ResizeTableColumn {
                    cell,
                    change: change_twips,
                })
            }
            EditorCommand::ResizeTableRow { at, height_twips } => {
                self.edit_cell_at(at, |cell| Edit::ResizeTableRow {
                    cell,
                    height: Some(height_twips),
                })
            }
            EditorCommand::SetCellSize {
                height_twips,
                width_twips,
            } => self.set_cell_size(height_twips, width_twips),
            EditorCommand::SetCellBorders { sides, line } => self.set_cell_borders(sides, line),
            EditorCommand::SetBorderPenStyle(style) => {
                self.view_state.border_pen.style = style;
                self.apply_pen_if_in_table()
            }
            EditorCommand::SetBorderPenWidth(width) => {
                if !BORDER_PEN_WIDTHS.contains(&width) {
                    return Ok(CommandOutcome::NoOp);
                }
                self.view_state.border_pen.width_eighth_points = width;
                self.apply_pen_if_in_table()
            }
            EditorCommand::SetBorderPenColor(color) => {
                self.view_state.border_pen.color = color;
                self.apply_pen_if_in_table()
            }
            EditorCommand::ApplyBorderPen(sides) => {
                self.set_cell_borders(sides, self.view_state.border_pen.line())
            }
            EditorCommand::InsertOrEditLink { url, text, tooltip }
            | EditorCommand::ApplyLink { url, text, tooltip } => {
                self.link(&url, text.as_deref(), tooltip)
            }
            EditorCommand::RemoveLink => self.remove_link(),
            EditorCommand::SetPageSetup(setup) => {
                let range = self.selection_range();
                self.set_page_setup(range, setup)
            }
            EditorCommand::SetMargins {
                top_twips,
                bottom_twips,
                left_twips,
                right_twips,
            } => {
                let mut setup = self.source().page_setup(self.selection.focus);
                let margins = [
                    (top_twips, &mut setup.margin_top_twips),
                    (bottom_twips, &mut setup.margin_bottom_twips),
                    (left_twips, &mut setup.margin_left_twips),
                    (right_twips, &mut setup.margin_right_twips),
                ];
                for (value, slot) in margins {
                    if let Some(value) = value {
                        *slot = value;
                    }
                }
                let here = EditRange::caret(self.selection.focus);
                self.set_page_setup(here, setup)
            }
            EditorCommand::SetColumns(columns) => self.set_columns(columns),
            _ => Ok(CommandOutcome::NoOp),
        };
        if outcome.is_ok() {
            self.pending.clear();
        }
        outcome
    }

    /// Puts a paragraph with a line under it, of no style and no other properties, in place of
    /// the selection: before the paragraph when the selection starts it, else between the two
    /// halves of the paragraph. The caret goes to the start of the paragraph after the line.
    fn insert_horizontal_line(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let line = rule_line().ok_or_else(|| {
            EditRefusal::InvalidArgument("The horizontal line could not be made.".to_owned())
        })?;
        let range = self.selection_range();
        let end = range.end;
        let at_start = range.start.offset == 0;
        let mut edits = self.at_selection_end(|at| Edit::SplitParagraph { at });
        if !at_start {
            // The second split makes the empty paragraph between the halves that the line goes
            // under.
            edits.push(Edit::SplitParagraph {
                at: EditPosition::new(end.paragraph, end.offset, Affinity::After),
            });
        }
        self.commit_to_caret(&edits)?;
        let source = self.source();
        let rule = source
            .paragraph_before(self.selection.focus.paragraph)
            .ok_or(EditRefusal::InvalidPosition)?;
        let place = EditRange::caret(EditPosition::typing(rule, 0));
        self.commit(
            &[
                Edit::ClearParagraphProperties { range: place },
                Edit::SetParagraphProperties {
                    range: place,
                    properties: vec![
                        ParagraphProperty::Style(None),
                        ParagraphProperty::Border(BorderSide::Bottom, Some(line)),
                    ],
                },
            ],
            HistoryMode::Join,
        )?;
        Ok(self.changed())
    }

    /// Inserts a table of `rows` by `cols` in place of the selection, of the table style that
    /// Word gives a new table, its columns sharing the text width of the section, with the
    /// caret in its first cell.
    fn insert_new_table(
        &mut self,
        rows: usize,
        cols: usize,
    ) -> Result<CommandOutcome, EditRefusal> {
        let sizes = 1..=MOST_TABLE_SIZE;
        if !sizes.contains(&rows) || !sizes.contains(&cols) {
            return Err(EditRefusal::InvalidArgument(format!(
                "Table size must be between 1x1 and {MOST_TABLE_SIZE}x{MOST_TABLE_SIZE}."
            )));
        }
        if self
            .source()
            .cell_of(self.selection_range().start.paragraph)
            .is_some()
        {
            return Err(EditRefusal::InvalidArgument(
                "Nested tables are not supported.".to_owned(),
            ));
        }
        let setup = self.source().page_setup(self.selection.focus);
        let width = u32::try_from(column_width(&setup)).unwrap_or_default();
        let table = NewTable::new(rows, cols, width).with_style(TABLE_STYLE);
        let mut edits = vec![Edit::AddStyle {
            style: BuiltInStyle::TableGrid,
        }];
        edits.extend(self.at_selection_end(|at| Edit::InsertTable { at, table }));
        self.commit_to_caret(&edits)
    }

    /// Inserts the picture of the image file `bytes` in place of the selection, at its size at
    /// its resolution made smaller in its aspect to the width of the first text column of its
    /// section when it is wider, described by the name of its file.
    fn insert_picture(
        &mut self,
        bytes: Vec<u8>,
        filename: Option<&str>,
    ) -> Result<CommandOutcome, EditRefusal> {
        let file = image_file(bytes, &EditLimits::default())
            .map_err(|error| EditRefusal::InvalidArgument(error.to_string()))?;
        let description = display_name(filename).unwrap_or_else(|| PICTURE_DESCRIPTION.to_owned());
        let picture = Inline::new(file, description);
        let edits = self.at_selection_end(|at| Edit::InsertPicture { at, picture });
        self.commit_to_caret(&edits)
    }

    /// Inserts rows or columns beside the cells of the selection, as many as it spans, or
    /// deletes its rows, its columns or its table. The caret goes where the edit leaves it.
    fn edit_table(&mut self, edit: TableEdit) -> Result<CommandOutcome, EditRefusal> {
        let (first, last) = self.selected_cells()?;
        let source = self.source();
        let (first_row, first_column) = source
            .cell_index(first)
            .ok_or(EditRefusal::InvalidPosition)?;
        let (last_row, last_column) = source
            .cell_index(last)
            .ok_or(EditRefusal::InvalidPosition)?;
        let (top, bottom) = if first_row <= last_row {
            (first, last)
        } else {
            (last, first)
        };
        let (left, right) = if first_column <= last_column {
            (first, last)
        } else {
            (last, first)
        };
        let rows = first_row.abs_diff(last_row) + 1;
        let columns = first_column.abs_diff(last_column) + 1;
        let edit = match edit {
            TableEdit::InsertRowAbove => Edit::InsertRows {
                cell: top,
                below: false,
                count: rows,
            },
            TableEdit::InsertRowBelow => Edit::InsertRows {
                cell: bottom,
                below: true,
                count: rows,
            },
            TableEdit::InsertColumnLeft => Edit::InsertColumns {
                cell: left,
                right: false,
                count: columns,
            },
            TableEdit::InsertColumnRight => Edit::InsertColumns {
                cell: right,
                right: true,
                count: columns,
            },
            TableEdit::DeleteRow => Edit::DeleteRows {
                first: top,
                last: bottom,
            },
            TableEdit::DeleteColumn => Edit::DeleteColumns {
                first: left,
                last: right,
            },
            TableEdit::DeleteTable => Edit::DeleteTable { table: first },
        };
        self.commit_to_caret(&[edit])
    }

    /// The cells of the corners of the selection's block of table cells: the cell of its start,
    /// and the cell of its end when that is in the same table, else the cell of its start again.
    fn selected_cells(&self) -> Result<(NodeKey, NodeKey), EditRefusal> {
        let range = self.selection_range();
        let source = self.source();
        let first = source
            .cell_of(range.start.paragraph)
            .ok_or(EditRefusal::InvalidPosition)?;
        let table = source.table_of(first);
        let last = source
            .cell_of(range.end.paragraph)
            .filter(|last| source.table_of(*last) == table)
            .unwrap_or(first);
        Ok((first, last))
    }

    /// Sets the height of the rows and the width of the cells of the first row of the
    /// selection's table cells, as one new undo step with the selection where it was.
    fn set_cell_size(
        &mut self,
        height: Option<u32>,
        width: Option<u32>,
    ) -> Result<CommandOutcome, EditRefusal> {
        let (first, last) = self.selected_cells()?;
        self.commit_here(&[Edit::SetCellSize {
            first,
            last,
            height,
            width,
        }])
    }

    /// Sets the borders `sides` of the table cells of the selection to `line`, or to no line, as
    /// one new undo step with the selection where it was.
    fn set_cell_borders(
        &mut self,
        sides: CellBorderSides,
        line: Option<BorderLine>,
    ) -> Result<CommandOutcome, EditRefusal> {
        let (first, last) = self.selected_cells()?;
        self.commit_here(&[Edit::SetCellBorders {
            first,
            last,
            sides,
            line,
        }])
    }

    /// Immediately applies the current border pen to all borders of the selected table cell(s)
    /// when the selection is inside a table; outside a table, keeps the updated pen state only.
    fn apply_pen_if_in_table(&mut self) -> Result<CommandOutcome, EditRefusal> {
        if self.selected_cells().is_ok() {
            self.set_cell_borders(CellBorderSides::All, self.view_state.border_pen.line())
        } else {
            Ok(CommandOutcome::ViewUpdated)
        }
    }

    /// Runs the edit that `edit` makes of the table cell that holds `at` as one new undo step,
    /// with the selection where it was.
    fn edit_cell_at(
        &mut self,
        at: EditPosition,
        edit: impl FnOnce(NodeKey) -> Edit,
    ) -> Result<CommandOutcome, EditRefusal> {
        let cell = self
            .source()
            .cell_of(at.paragraph)
            .ok_or(EditRefusal::InvalidPosition)?;
        self.commit_here(&[edit(cell)])
    }

    /// Makes text a hyperlink to `url`, or `#` and a bookmark's name: the selection, or at a
    /// caret the word that holds it, or else new text at the caret. `text` takes the place of
    /// that text when it differs from it; new text is `text`, or else the address. The link
    /// shows the tip `tooltip`, and no tip when it is none or empty.
    fn link(
        &mut self,
        url: &str,
        text: Option<&str>,
        tooltip: Option<String>,
    ) -> Result<CommandOutcome, EditRefusal> {
        let url = url.trim();
        if url.is_empty() || url == "#" {
            return Err(EditRefusal::InvalidArgument(
                "Type the address of the link.".to_owned(),
            ));
        }
        let target = match url.strip_prefix('#') {
            Some(name) => LinkTarget::Bookmark(name.to_owned()),
            None => LinkTarget::External(normalize_external_url(url)),
        };
        let text = text.filter(|text| !text.is_empty());
        let range = self.word_or_selection()?;
        let shown = self.source().plain_text(Some(range));
        let mut edits = vec![Edit::AddStyle {
            style: BuiltInStyle::Hyperlink,
        }];
        let linked = match text {
            Some(text) if text != shown => Some(text),
            None if is_empty(range) => Some(url),
            _ => None,
        };
        let range = match linked {
            Some(text) => {
                edits.push(Edit::ReplaceText {
                    range,
                    text: text.to_owned(),
                });
                inserted(range)
            }
            None => range,
        };
        edits.push(Edit::SetHyperlink {
            range,
            target,
            style: Some(LINK_STYLE.to_owned()),
            tooltip: tooltip.filter(|tip| !tip.is_empty()),
        });
        let commit = self.commit(&edits, HistoryMode::New)?;
        if let Some(selection) = commit.selection {
            self.selection = Selection::of(selection);
        }
        Ok(self.changed())
    }

    /// Removes the hyperlinks of the selection, or of the word at the caret, keeping their
    /// text.
    fn remove_link(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let range = self.word_or_selection()?;
        self.commit_here(&[Edit::RemoveHyperlink {
            range,
            style: Some(LINK_STYLE.to_owned()),
        }])
    }

    /// The selection, or at a caret the word that holds it or that it touches, or the caret.
    fn word_or_selection(&self) -> Result<EditRange, EditRefusal> {
        let range = self.selection_range();
        if !is_empty(range) {
            return Ok(range);
        }
        let at = range.start;
        let text = self.paragraph_text(at.paragraph)?;
        let (left, right) = words::word_sides(&text, at.offset);
        if !left && !right {
            return Ok(range);
        }
        let word = words::word_at(&text, at.offset);
        Ok(EditRange::new(
            EditPosition::new(at.paragraph, word.start, Affinity::After),
            EditPosition::new(at.paragraph, word.end, Affinity::Before),
        ))
    }

    /// Gives the sections that `range` touches the page size, the margins and the columns of
    /// `setup`, after checking that its pages and its text have room.
    fn set_page_setup(
        &mut self,
        range: EditRange,
        setup: PageSetup,
    ) -> Result<CommandOutcome, EditRefusal> {
        check_page_setup(&setup)?;
        let length = |twips: i32| u32::try_from(twips).unwrap_or_default();
        self.commit_here(&[Edit::SetSectionProperties {
            range,
            properties: vec![
                SectionProperty::PageSize {
                    width: length(setup.width_twips),
                    height: length(setup.height_twips),
                    orientation: setup.orientation,
                },
                SectionProperty::Margins {
                    top: setup.margin_top_twips,
                    right: length(setup.margin_right_twips),
                    bottom: setup.margin_bottom_twips,
                    left: length(setup.margin_left_twips),
                    header: length(setup.header_twips),
                    footer: length(setup.footer_twips),
                    gutter: length(setup.gutter_twips),
                },
                SectionProperty::Columns {
                    count: u16::from(setup.columns),
                    space: length(setup.column_space_twips),
                },
            ],
        }])
    }

    /// Gives the sections of the selection `columns` columns of equal width, half an inch
    /// apart.
    fn set_columns(&mut self, columns: u8) -> Result<CommandOutcome, EditRefusal> {
        if !(1..=MOST_COLUMNS).contains(&columns) {
            return Err(EditRefusal::InvalidArgument(format!(
                "Column count must be between 1 and {MOST_COLUMNS}."
            )));
        }
        let mut setup = self.source().page_setup(self.selection.focus);
        setup.columns = columns;
        setup.column_space_twips = i32::try_from(COLUMN_SPACE).unwrap_or_default();
        check_page_setup(&setup)?;
        let range = self.selection_range();
        self.commit_here(&[Edit::SetSectionProperties {
            range,
            properties: vec![SectionProperty::Columns {
                count: u16::from(columns),
                space: COLUMN_SPACE,
            }],
        }])
    }
}

/// The line under the paragraph of a horizontal line: a single line of three quarters of a
/// point, a point below the text, of the automatic color.
fn rule_line() -> Option<BorderLine> {
    let (width, space) = RULE_LINE;
    Some(BorderLine::new(
        BorderStyle::Lines(LineStyle::Single),
        Length::from_eighth_points(width)?,
        Length::from_points(space)?,
        None,
    ))
}

/// The width of one text column of the pages of `setup`, in twips: the page's width without
/// the side margins, the gutter and the spaces between the columns, shared by the columns.
fn column_width(setup: &PageSetup) -> i32 {
    let columns = i32::from(setup.columns.max(1));
    let width = setup
        .width_twips
        .saturating_sub(setup.margin_left_twips)
        .saturating_sub(setup.margin_right_twips)
        .saturating_sub(setup.gutter_twips)
        .saturating_sub(setup.column_space_twips.saturating_mul(columns - 1))
        / columns;
    if width > 0 { width } else { FALLBACK_WIDTH }
}

/// The name of the file `filename` without its folders and without characters that a
/// document's attribute cannot hold; none for no name or a blank one.
fn display_name(filename: Option<&str>) -> Option<String> {
    let raw = filename?;
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|&character| {
            matches!(
                character,
                '\u{0020}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'
            )
        })
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Checks that the pages of `setup` are at least an inch wide and high, that its side margins
/// and its distances are not below zero, that its columns are 1 to 45, and that the margins,
/// the gutter and the spaces between the columns leave at least half an inch of text width and
/// height.
fn check_page_setup(setup: &PageSetup) -> Result<(), EditRefusal> {
    let refuse = |why: &str| Err(EditRefusal::InvalidArgument(why.to_owned()));
    if setup.width_twips < LEAST_PAGE || setup.height_twips < LEAST_PAGE {
        return refuse("The page must be at least 1 inch wide and high.");
    }
    // A top or a bottom margin below zero is one that the text keeps when its header or its
    // footer grows.
    let margins = [
        setup.margin_left_twips,
        setup.margin_right_twips,
        setup.header_twips,
        setup.footer_twips,
        setup.gutter_twips,
        setup.column_space_twips,
    ];
    if margins.iter().any(|&margin| margin < 0) {
        return refuse("Margins and distances cannot be negative.");
    }
    if !(1..=MOST_COLUMNS).contains(&setup.columns) {
        return Err(EditRefusal::InvalidArgument(format!(
            "Column count must be between 1 and {MOST_COLUMNS}."
        )));
    }
    let width = setup
        .width_twips
        .saturating_sub(setup.margin_left_twips)
        .saturating_sub(setup.margin_right_twips)
        .saturating_sub(setup.gutter_twips);
    let height = setup
        .height_twips
        .saturating_sub(setup.margin_top_twips.saturating_abs())
        .saturating_sub(setup.margin_bottom_twips.saturating_abs());
    if width < LEAST_TEXT || height < LEAST_TEXT {
        return refuse("The margins leave less than 0.5 inch of text.");
    }
    let spaces = setup
        .column_space_twips
        .saturating_mul(i32::from(setup.columns) - 1);
    if width.saturating_sub(spaces) < LEAST_TEXT {
        return refuse("The spaces between the columns leave too little text width.");
    }
    Ok(())
}

/// Prepends `https://` to bare domains (e.g. `example.com`) while preserving explicit URI schemes
/// (`http://`, `https://`, `mailto:`, `tel:`, etc.) and root-relative paths.
fn normalize_external_url(url: &str) -> String {
    let has_scheme = url.split_once(':').is_some_and(|(scheme, _)| {
        let mut bytes = scheme.bytes();
        bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
            && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    });
    if has_scheme || url.starts_with('/') {
        url.to_owned()
    } else {
        format!("https://{url}")
    }
}
