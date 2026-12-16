//! The commands of formatting: of characters, which at a caret the next typed text takes, of
//! paragraphs, styles, lists and tab stops, and Format Painter.

use f_office::transaction::{
    BuiltInStyle, Edit, EditPosition, EditRange, FirstLine, FontSlot, HistoryMode, ListDefinition,
    ListKind, ListPlace, NodeKey, ParagraphProperty, RunProperty, SelectionFormat, TabStopKind,
    TriState,
};
use f_office::{Underline, VerticalAlign};

use super::{EditorSession, Painter, is_empty};
use crate::editor::commands::{
    BulletChoice, CommandOutcome, EditorCommand, LineSpacingPreset, NumberingChoice, PaginationFlag,
};
use crate::editor::{EditRefusal, SourceHost, words};

/// Word's ladder of font sizes in half points, which `Ctrl+Shift+>` and `Ctrl+Shift+<` step
/// along: 8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48 and 72 pt.
const FONT_SIZES: [u32; 16] = [
    16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48, 52, 56, 72, 96, 144,
];

/// The font size in half points of text that sets none: 11 pt.
const DEFAULT_FONT_SIZE: u32 = 22;

/// The smallest and the largest font size in half points that Word takes: 1 and 1,638 pt.
const FONT_SIZE_RANGE: std::ops::RangeInclusive<u32> = 2..=3_276;

/// The space before a paragraph that `Ctrl+0` turns on, in twips: 12 pt.
const SPACE_BEFORE: u32 = 240;

/// The space after a paragraph that its toggle turns on, in twips: 8 pt.
const SPACE_AFTER: u32 = 160;

/// How far Increase Indent and Decrease Indent move a paragraph's start indent, in twips:
/// half an inch.
const INDENT_STEP: i32 = 720;

/// Whether the commands of formatting run `cmd`.
pub(super) const fn handles(cmd: &EditorCommand) -> bool {
    matches!(
        cmd,
        EditorCommand::ToggleBold
            | EditorCommand::ToggleItalic
            | EditorCommand::ToggleUnderline
            | EditorCommand::ToggleStrikethrough
            | EditorCommand::ToggleSuperscript
            | EditorCommand::ToggleSubscript
            | EditorCommand::SetFontFamily(_)
            | EditorCommand::SetFontSize(_)
            | EditorCommand::GrowFont
            | EditorCommand::ShrinkFont
            | EditorCommand::GrowFontOnePoint
            | EditorCommand::ShrinkFontOnePoint
            | EditorCommand::SetTextColor(_)
            | EditorCommand::SetHighlight(_)
            | EditorCommand::ResetCharacterFormatting
            | EditorCommand::ResetParagraphFormatting
            | EditorCommand::ClearFormatting
            | EditorCommand::CopyFormatting
            | EditorCommand::PasteFormatting
            | EditorCommand::TogglePaintFormat
            | EditorCommand::CancelPaintFormat
            | EditorCommand::ApplyStyle(_)
            | EditorCommand::Align(_)
            | EditorCommand::IncreaseIndent
            | EditorCommand::DecreaseIndent
            | EditorCommand::SetIndents { .. }
            | EditorCommand::SetLineSpacing(_)
            | EditorCommand::SetCustomSpacing { .. }
            | EditorCommand::SetParagraphSpacing { .. }
            | EditorCommand::ToggleSpaceBefore
            | EditorCommand::ToggleSpaceAfter
            | EditorCommand::TogglePagination(_)
            | EditorCommand::ToggleBulletedList
            | EditorCommand::ToggleNumberedList
            | EditorCommand::ApplyBullets(_)
            | EditorCommand::ApplyNumbering(_)
            | EditorCommand::AddTabStop(_, _)
            | EditorCommand::MoveTabStop { .. }
            | EditorCommand::RemoveTabStop(_)
    )
}

/// Puts the formatting `pending`, which the next typed text takes, on top of `shown`.
pub(super) fn overlay(shown: &mut SelectionFormat, pending: &[RunProperty]) {
    let state = |on: Option<bool>| {
        if on == Some(true) {
            TriState::On
        } else {
            TriState::Off
        }
    };
    for property in pending {
        match property {
            RunProperty::Bold(on) => shown.bold = state(*on),
            RunProperty::Italic(on) => shown.italic = state(*on),
            RunProperty::Strike(on) => shown.strike = state(*on),
            RunProperty::Underline(line) => {
                shown.underline = state(line.map(|line| line != Underline::None));
            }
            RunProperty::VerticalAlign(place) => shown.vertical_align = *place,
            RunProperty::Font(FontSlot::Ascii, family) => shown.font_family.clone_from(family),
            RunProperty::Size(size) => shown.font_size_half_pt = *size,
            RunProperty::Color(color) => shown.text_color_hex.clone_from(color),
            RunProperty::Highlight(color) => shown.highlight = *color,
            _ => {}
        }
    }
}

/// Whether `first` and `second` set the same property of a run.
fn same_property(first: &RunProperty, second: &RunProperty) -> bool {
    match (first, second) {
        (RunProperty::Font(one, _), RunProperty::Font(other, _)) => one == other,
        _ => std::mem::discriminant(first) == std::mem::discriminant(second),
    }
}

/// The font size of Word's ladder after `size` (`grow`) or before it, or beyond the ladder
/// 10 pt more or 1 pt less, within the sizes that Word takes.
fn ladder_step(size: u32, grow: bool) -> u32 {
    let next = if grow {
        FONT_SIZES
            .iter()
            .copied()
            .find(|&step| step > size)
            .unwrap_or_else(|| size.saturating_add(20))
    } else {
        FONT_SIZES
            .iter()
            .rev()
            .copied()
            .find(|&step| step < size)
            .unwrap_or_else(|| size.saturating_sub(2))
    };
    next.clamp(*FONT_SIZE_RANGE.start(), *FONT_SIZE_RANGE.end())
}

impl<H: SourceHost> EditorSession<H> {
    pub(super) fn dispatch_format(
        &mut self,
        cmd: EditorCommand,
    ) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::ToggleBold => {
                let on = self.selection_format().bold != TriState::On;
                self.format_characters(vec![
                    RunProperty::Bold(Some(on)),
                    RunProperty::BoldComplexScript(Some(on)),
                ])
            }
            EditorCommand::ToggleItalic => {
                let on = self.selection_format().italic != TriState::On;
                self.format_characters(vec![
                    RunProperty::Italic(Some(on)),
                    RunProperty::ItalicComplexScript(Some(on)),
                ])
            }
            EditorCommand::ToggleUnderline => {
                let on = self.selection_format().underline != TriState::On;
                let line = if on {
                    Underline::Single
                } else {
                    Underline::None
                };
                self.format_characters(vec![RunProperty::Underline(Some(line))])
            }
            EditorCommand::ToggleStrikethrough => {
                let on = self.selection_format().strike != TriState::On;
                self.format_characters(vec![RunProperty::Strike(Some(on))])
            }
            EditorCommand::ToggleSuperscript => self.toggle_place(VerticalAlign::Superscript),
            EditorCommand::ToggleSubscript => self.toggle_place(VerticalAlign::Subscript),
            EditorCommand::SetFontFamily(family) => self.format_characters(vec![
                RunProperty::Font(FontSlot::Ascii, Some(family.clone())),
                RunProperty::Font(FontSlot::HighAnsi, Some(family)),
            ]),
            EditorCommand::SetFontSize(size) if !FONT_SIZE_RANGE.contains(&size) => {
                Err(EditRefusal::InvalidArgument(
                    "The font size must be between 1 and 1638 points.".to_owned(),
                ))
            }
            EditorCommand::SetFontSize(size) => self.set_font_size(size),
            EditorCommand::GrowFont => self.set_font_size(ladder_step(self.font_size(), true)),
            EditorCommand::ShrinkFont => self.set_font_size(ladder_step(self.font_size(), false)),
            EditorCommand::GrowFontOnePoint => self.set_font_size(
                self.font_size()
                    .saturating_add(2)
                    .min(*FONT_SIZE_RANGE.end()),
            ),
            EditorCommand::ShrinkFontOnePoint => self.set_font_size(
                self.font_size()
                    .saturating_sub(2)
                    .max(*FONT_SIZE_RANGE.start()),
            ),
            EditorCommand::SetTextColor(color) => {
                let color = color.map(|color| color.trim_start_matches('#').to_ascii_uppercase());
                self.format_characters(vec![RunProperty::Color(color)])
            }
            EditorCommand::SetHighlight(color) => {
                self.format_characters(vec![RunProperty::Highlight(color)])
            }
            EditorCommand::ResetCharacterFormatting => self.reset_characters(),
            EditorCommand::ResetParagraphFormatting => {
                let range = self.selection_range();
                self.commit_here(&[Edit::ClearParagraphProperties { range }])
            }
            EditorCommand::ClearFormatting => self.clear_formatting(),
            EditorCommand::CopyFormatting => {
                self.copy_formatting(false);
                Ok(CommandOutcome::ViewUpdated)
            }
            EditorCommand::TogglePaintFormat => {
                if self.view_state.paint_format_active {
                    self.view_state.paint_format_active = false;
                } else {
                    self.copy_formatting(true);
                }
                Ok(CommandOutcome::ViewUpdated)
            }
            EditorCommand::CancelPaintFormat => {
                if !self.view_state.paint_format_active {
                    return Ok(CommandOutcome::NoOp);
                }
                self.view_state.paint_format_active = false;
                Ok(CommandOutcome::ViewUpdated)
            }
            EditorCommand::PasteFormatting => self.paste_formatting(),
            cmd => self.dispatch_paragraph(cmd),
        }
    }

    fn dispatch_paragraph(&mut self, cmd: EditorCommand) -> Result<CommandOutcome, EditRefusal> {
        let format = self.selection_format();
        let properties = match cmd {
            EditorCommand::ApplyStyle(style) => return self.apply_style(style),
            EditorCommand::IncreaseIndent => return self.indent(1),
            EditorCommand::DecreaseIndent => return self.indent(-1),
            EditorCommand::Align(alignment) => {
                vec![ParagraphProperty::Alignment(Some(alignment))]
            }
            EditorCommand::SetIndents {
                left_twips,
                right_twips,
                first_line_twips,
            } => indents(left_twips, right_twips, first_line_twips),
            EditorCommand::SetLineSpacing(preset) => line_spacing(preset),
            EditorCommand::SetCustomSpacing {
                line_spacing,
                space_before_twips,
                space_after_twips,
            }
            | EditorCommand::SetParagraphSpacing {
                line_spacing,
                space_before_twips,
                space_after_twips,
            } => [
                line_spacing.map(|spacing| ParagraphProperty::LineSpacing(Some(spacing))),
                space_before_twips.map(|space| ParagraphProperty::SpaceBefore(Some(space))),
                space_after_twips.map(|space| ParagraphProperty::SpaceAfter(Some(space))),
            ]
            .into_iter()
            .flatten()
            .collect(),
            EditorCommand::ToggleSpaceBefore => vec![ParagraphProperty::SpaceBefore(Some(
                if format.has_space_before {
                    0
                } else {
                    SPACE_BEFORE
                },
            ))],
            EditorCommand::ToggleSpaceAfter => vec![ParagraphProperty::SpaceAfter(Some(
                if format.has_space_after {
                    0
                } else {
                    SPACE_AFTER
                },
            ))],
            EditorCommand::TogglePagination(flag) => vec![match flag {
                PaginationFlag::KeepWithNext => {
                    ParagraphProperty::KeepNext(Some(!format.keep_with_next))
                }
                PaginationFlag::KeepLinesTogether => {
                    ParagraphProperty::KeepLines(Some(!format.keep_lines_together))
                }
                PaginationFlag::WidowOrphanControl => {
                    ParagraphProperty::WidowControl(Some(!format.widow_control))
                }
                PaginationFlag::PageBreakBefore => {
                    ParagraphProperty::PageBreakBefore(Some(!format.page_break_before))
                }
            }],
            cmd => return self.dispatch_lists_and_tabs(&cmd, &format),
        };
        if properties.is_empty() {
            return Ok(CommandOutcome::NoOp);
        }
        let range = self.selection_range();
        self.commit_here(&[Edit::SetParagraphProperties { range, properties }])
    }

    fn dispatch_lists_and_tabs(
        &mut self,
        cmd: &EditorCommand,
        format: &SelectionFormat,
    ) -> Result<CommandOutcome, EditRefusal> {
        match *cmd {
            EditorCommand::ToggleBulletedList => {
                let on = format.list_kind != Some(ListKind::Bulleted);
                self.set_list(on.then(ListDefinition::bullets))
            }
            EditorCommand::ToggleNumberedList => {
                let on = format.list_kind != Some(ListKind::Numbered);
                self.set_list(on.then(ListDefinition::numbers))
            }
            EditorCommand::ApplyBullets(choice) => {
                self.set_list((choice == BulletChoice::Disc).then(ListDefinition::bullets))
            }
            EditorCommand::ApplyNumbering(choice) => {
                self.set_list((choice == NumberingChoice::Decimal).then(ListDefinition::numbers))
            }
            EditorCommand::AddTabStop(kind, position) => {
                let range = self.selection_range();
                self.commit_here(&[Edit::SetParagraphProperties {
                    range,
                    properties: vec![ParagraphProperty::Tab(position, Some(kind))],
                }])
            }
            EditorCommand::RemoveTabStop(position) => self.move_tab_stop(position, None),
            EditorCommand::MoveTabStop {
                from_twips,
                to_twips,
            } => self.move_tab_stop(from_twips, Some(to_twips)),
            _ => Ok(CommandOutcome::NoOp),
        }
    }

    /// Sets `properties` on the characters of the selection, or of the word whose inside
    /// holds the caret; at a caret elsewhere, the next typed text takes them.
    fn format_characters(
        &mut self,
        properties: Vec<RunProperty>,
    ) -> Result<CommandOutcome, EditRefusal> {
        let target = self.character_target(true);
        if is_empty(target) {
            for property in properties {
                self.pending.retain(|held| !same_property(held, &property));
                self.pending.push(property);
            }
            return Ok(CommandOutcome::ViewUpdated);
        }
        self.commit_here(&[Edit::SetRunProperties {
            range: target,
            properties,
        }])
    }

    /// The text that a formatting of characters changes: the selection, or at a caret the word
    /// of letters and digits that holds it, when letters or digits stand on both of its sides
    /// (`inside`) or on either side, as Word formats a whole word at a caret; else the caret.
    fn character_target(&self, inside: bool) -> EditRange {
        let range = self.selection_range();
        if !is_empty(range) {
            return range;
        }
        let at = range.start;
        let Ok(text) = self.paragraph_text(at.paragraph) else {
            return range;
        };
        let (left, right) = words::word_sides(&text, at.offset);
        let hits = if inside { left && right } else { left || right };
        let word = words::word_at(&text, at.offset);
        if !hits || word.is_empty() {
            return range;
        }
        EditRange::new(
            EditPosition::typing(at.paragraph, word.start),
            EditPosition::typing(at.paragraph, word.end),
        )
    }

    /// Turns superscript or subscript, `place`, on or off.
    fn toggle_place(&mut self, place: VerticalAlign) -> Result<CommandOutcome, EditRefusal> {
        let on = self.selection_format().vertical_align != Some(place);
        let place = if on { place } else { VerticalAlign::Baseline };
        self.format_characters(vec![RunProperty::VerticalAlign(Some(place))])
    }

    /// The font size in half points that the selection shows, or the default size.
    fn font_size(&self) -> u32 {
        self.selection_format()
            .font_size_half_pt
            .unwrap_or(DEFAULT_FONT_SIZE)
    }

    fn set_font_size(&mut self, size: u32) -> Result<CommandOutcome, EditRefusal> {
        self.format_characters(vec![
            RunProperty::Size(Some(size)),
            RunProperty::SizeComplexScript(Some(size)),
        ])
    }

    /// Removes the direct formatting of the characters (`Ctrl+Space`), or at a caret the
    /// formatting that the next typed text would take.
    fn reset_characters(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let target = self.character_target(true);
        self.pending.clear();
        if is_empty(target) {
            return Ok(CommandOutcome::ViewUpdated);
        }
        self.commit_here(&[Edit::ClearRunProperties { range: target }])
    }

    /// Clear All Formatting: the characters lose their direct formatting and their character
    /// style, and the paragraphs their direct formatting and their style.
    fn clear_formatting(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let target = self.character_target(true);
        let range = self.selection_range();
        self.pending.clear();
        let mut edits = Vec::with_capacity(4);
        if !is_empty(target) {
            edits.push(Edit::ClearRunProperties { range: target });
            edits.push(Edit::SetRunProperties {
                range: target,
                properties: vec![RunProperty::Style(None)],
            });
        }
        edits.push(Edit::ClearParagraphProperties { range });
        edits.push(Edit::SetParagraphProperties {
            range,
            properties: vec![ParagraphProperty::Style(None)],
        });
        self.commit_here(&edits)
    }

    /// Format Painter's copy of the formatting at the start of the selection, or at the caret
    /// with the formatting that the caret holds for typed text; `arm` paints the next
    /// selection once.
    fn copy_formatting(&mut self, arm: bool) {
        let range = self.selection_range();
        let from = if is_empty(range) {
            EditPosition::typing(range.start.paragraph, range.start.offset)
        } else {
            range.start
        };
        self.painter = Some(Painter {
            from,
            pending: self.pending.clone(),
        });
        self.view_state.paint_format_active = arm;
    }

    /// Paints the copied formatting on the paragraphs of the selection and on its characters,
    /// or on the word at the caret; at a caret outside a word the next typed text takes it.
    fn paste_formatting(&mut self) -> Result<CommandOutcome, EditRefusal> {
        let Some(painter) = self.painter.clone() else {
            self.view_state.paint_format_active = false;
            return Ok(CommandOutcome::NoOp);
        };
        let target = self.character_target(false);
        let mut edits = vec![Edit::CopyFormatting {
            from: painter.from,
            to: target,
            paragraphs: true,
        }];
        if !painter.pending.is_empty() && !is_empty(target) {
            edits.push(Edit::SetRunProperties {
                range: target,
                properties: painter.pending.clone(),
            });
        }
        let outcome = self.commit_here(&edits)?;
        self.view_state.paint_format_active = false;
        if is_empty(target) {
            self.pending = painter.pending;
        }
        Ok(outcome)
    }

    /// Applies the built-in style `style` to the paragraphs of the selection, adding its
    /// definition when the document lacks it; `List Bullet` also puts them in the bullet list.
    fn apply_style(&mut self, style: BuiltInStyle) -> Result<CommandOutcome, EditRefusal> {
        let id = match style {
            BuiltInStyle::Normal => None,
            other => Some(other.id().ok_or_else(|| {
                EditRefusal::InvalidArgument("Word has no such built-in style.".to_owned())
            })?),
        };
        let range = self.selection_range();
        let mut edits = vec![
            Edit::AddStyle { style },
            Edit::SetParagraphProperties {
                range,
                properties: vec![ParagraphProperty::Style(id)],
            },
        ];
        if style == BuiltInStyle::ListBullet {
            edits.push(self.list_edit(range, Some(ListDefinition::bullets())));
        }
        self.commit_here(&edits)
    }

    /// Puts the paragraphs of the selection in a list like `list`, the document's own when it
    /// has one, or takes them out of their list for `None`.
    fn set_list(&mut self, list: Option<ListDefinition>) -> Result<CommandOutcome, EditRefusal> {
        let range = self.selection_range();
        let edit = self.list_edit(range, list);
        self.commit_here(&[edit])
    }

    fn list_edit(&self, range: EditRange, list: Option<ListDefinition>) -> Edit {
        match list {
            None => Edit::SetList { range, list: None },
            Some(list) => match self.source().list_like(&list) {
                Some(id) => Edit::SetList {
                    range,
                    list: Some(ListPlace::new(id, 0)),
                },
                None => Edit::NewList { range, list },
            },
        }
    }

    /// Increase Indent (`steps` 1) and Decrease Indent (`steps` -1): a paragraph of a list
    /// changes its level, another paragraph its start indent by half an inch, not below 0.
    fn indent(&mut self, steps: i8) -> Result<CommandOutcome, EditRefusal> {
        let range = self.selection_range();
        let mut edits = Vec::new();
        for paragraph in self
            .source()
            .formatted_paragraphs_of(range)
            .unwrap_or_default()
        {
            let here = EditRange::caret(EditPosition::typing(paragraph, 0));
            if let Some(place) = self.source().own_list(paragraph) {
                if steps < 0 && place.level == 0 {
                    edits.push(Edit::SetList {
                        range: here,
                        list: None,
                    });
                } else {
                    edits.push(Edit::ChangeListLevel {
                        range: here,
                        levels: steps,
                    });
                }
                continue;
            }
            let start = self
                .source()
                .selection_format(here)
                .ok()
                .and_then(|format| format.indent_start_twips)
                .unwrap_or(0);
            let moved = start.saturating_add(i32::from(steps) * INDENT_STEP).max(0);
            if moved != start {
                edits.push(Edit::SetParagraphProperties {
                    range: here,
                    properties: vec![ParagraphProperty::IndentStart(Some(moved))],
                });
            }
        }
        if edits.is_empty() {
            return Ok(CommandOutcome::NoOp);
        }
        self.commit_here(&edits)
    }

    /// Removes the tab stop at `from` of the paragraphs of the selection, and with `to` sets
    /// one of its kind there. A stop that their style sets, which shows after their own goes,
    /// is cleared in the same step of the history, as Word clears it.
    fn move_tab_stop(&mut self, from: i32, to: Option<i32>) -> Result<CommandOutcome, EditRefusal> {
        let range = self.selection_range();
        let kind = self
            .source()
            .tab_stops(range.start.paragraph)
            .iter()
            .find(|stop| stop.position_twips == from)
            .map_or(TabStopKind::Left, |stop| stop.kind);
        let mut properties = vec![ParagraphProperty::Tab(from, None)];
        if let Some(to) = to {
            properties.push(ParagraphProperty::Tab(to, Some(kind)));
        }
        self.commit(
            &[Edit::SetParagraphProperties { range, properties }],
            HistoryMode::New,
        )?;
        let range = self.selection_range();
        let shown: Vec<NodeKey> = self
            .source()
            .formatted_paragraphs_of(range)
            .unwrap_or_default()
            .into_iter()
            .filter(|&paragraph| {
                to != Some(from)
                    && self
                        .source()
                        .tab_stops(paragraph)
                        .iter()
                        .any(|stop| stop.position_twips == from)
            })
            .collect();
        if !shown.is_empty() {
            let clears: Vec<Edit> = shown
                .into_iter()
                .map(|paragraph| Edit::SetParagraphProperties {
                    range: EditRange::caret(EditPosition::typing(paragraph, 0)),
                    properties: vec![ParagraphProperty::Tab(from, Some(TabStopKind::Clear))],
                })
                .collect();
            self.commit(&clears, HistoryMode::Join)?;
        }
        Ok(self.changed())
    }
}

/// The indents of the Indentation dialog, each in twips where it gives one: the first line
/// further in for a positive value, and hanging for a negative one.
fn indents(
    start: Option<i32>,
    end: Option<i32>,
    first_line: Option<i32>,
) -> Vec<ParagraphProperty> {
    let first_line = first_line.map(|first| {
        let width = first.unsigned_abs();
        if first < 0 {
            FirstLine::Hanging(width)
        } else {
            FirstLine::Indent(width)
        }
    });
    [
        start.map(|start| ParagraphProperty::IndentStart(Some(start))),
        end.map(|end| ParagraphProperty::IndentEnd(Some(end))),
        first_line.map(|first| ParagraphProperty::FirstLine(Some(first))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn line_spacing(preset: LineSpacingPreset) -> Vec<ParagraphProperty> {
    vec![ParagraphProperty::LineSpacing(Some(preset.to_spacing()))]
}
