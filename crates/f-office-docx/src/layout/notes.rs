//! Footnotes at the bottom of pages.

use std::collections::HashMap;

use f_office_units::Length;

use crate::body::{Block, Columns, Content, NoteId, NoteMark, Notes, Paragraph, Section};
use crate::lines::{Line, NoteNumber, Piece};
use crate::note_setup::{NoteLabel, NoteRestart, NoteSetup};
use crate::text::FontNotes;

use super::output::StoryKey;
use super::pages::StoryInputs;
use super::sections::SectionIndex;
use super::{Layout, Previous};

mod flow;
mod splits;
#[cfg(test)]
mod tests;

pub(super) use splits::{Foot, Part};

/// The rest of a footnote that starts the footnotes of a page, from the page of its reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rest {
    /// The footnote's number.
    number: NoteNumber,
    /// The first line of the rest: 0 for a footnote that goes on whole, below mode 15.
    from: usize,
    /// How many footnotes after it go on whole from the page of their references, below mode
    /// 15.
    carried: usize,
}

/// The footnotes that a layout pass has numbered: part of its output.
#[derive(Clone, Debug, Default)]
pub(super) struct NoteNumbers {
    /// Global index of `numbered[0]` (`0` in full passes; `> 0` when seeded for a fast update).
    base: usize,
    /// The number of each footnote ID, in the order of the first references.
    numbers: HashMap<NoteId, NoteNumber>,
    /// Each numbered footnote, at the place of its number minus `base`.
    numbered: Vec<NumberedNote>,
    /// The place of each footnote among the footnotes whose references stand on its page, as
    /// the pages of this pass end.
    places: NotePlaces,
    /// The height of each footnote without the space after its last paragraph, and that
    /// paragraph, by number.
    sizes: HashMap<NoteNumber, (Length, Option<Previous>)>,
    /// The last height of each separator, with the story inputs of its layout, which a use
    /// with equal story inputs takes again.
    separators: HashMap<Separator, (StoryInputs, SeparatorHeight)>,
    /// Cached full height of the listed footnote `continuationNotice` story, keyed by story inputs.
    continuation_notice: Option<(StoryInputs, Length)>,
}

impl NoteNumbers {
    /// Seeds a [`NoteNumbers`] table from a slice of previously numbered notes starting at global
    /// index `base`.
    pub(super) fn seeded(base: usize, notes: &[NumberedNote]) -> Self {
        let mut numbers = HashMap::with_capacity(notes.len());
        for (offset, note) in notes.iter().enumerate() {
            numbers.insert(note.id, NoteNumber::of_index(base + offset));
        }
        Self {
            base,
            numbers,
            numbered: notes.to_vec(),
            ..Self::default()
        }
    }

    /// The numbered notes stored in this table (starting at global index `base`).
    pub(super) fn numbered(&self) -> &[NumberedNote] {
        &self.numbered
    }

    /// Looks up a numbered footnote by its global [`NoteNumber`].
    pub(super) fn get(&self, number: NoteNumber) -> Option<&NumberedNote> {
        number
            .index()
            .checked_sub(self.base)
            .and_then(|idx| self.numbered.get(idx))
    }

    /// The places of the footnotes on their pages that this pass found.
    pub(super) fn take_places(&mut self) -> NotePlaces {
        std::mem::take(&mut self.places)
    }

    /// How many footnotes have been numbered so far (global count), for rewinding a trial.
    pub(super) fn count(&self) -> usize {
        self.base + self.numbered.len()
    }

    /// Discards footnotes numbered after global `count`, keeping cached sizes of earlier notes and
    /// separators.
    pub(super) fn take_back(&mut self, count: usize) {
        let local = count.saturating_sub(self.base);
        if local >= self.numbered.len() {
            return;
        }
        for (offset, note) in self.numbered.drain(local..).enumerate() {
            self.numbers.remove(&note.id);
            self.sizes
                .remove(&NoteNumber::of_index(self.base + local + offset));
        }
    }

    /// Snapshot of recorded per-page footnote places, for rewinding a [`super::columns::Mark`].
    pub(super) fn places(&self) -> NotePlaces {
        self.places.clone()
    }

    /// Restores recorded per-page footnote places from a snapshot.
    pub(super) fn restore_places(&mut self, places: &NotePlaces) {
        self.places.clone_from(places);
    }
}

/// A footnote or an endnote that a layout pass has numbered at its first reference.
#[derive(Clone, Debug)]
pub(super) struct NumberedNote {
    /// Its ID.
    pub(super) id: NoteId,
    /// The section of its first reference.
    section: SectionIndex,
    /// The index of the page being filled when its first reference was measured.
    page: usize,
    /// What its reference and its mark show.
    pub(super) label: NoteLabel,
    /// Its running number: the number that a note after it in a section whose numbers go on
    /// counts from. It is its number, except in a section whose numbers start again on each
    /// page, where the running numbers go on through the pages.
    running: i64,
}

impl NumberedNote {
    /// Whether `other` is the same note with the same number: its ID, section, label and
    /// running number, wherever its reference was measured.
    pub(super) fn numbers_as(&self, other: &Self) -> bool {
        self.id == other.id
            && self.section == other.section
            && self.label == other.label
            && self.running == other.running
    }
}

/// The place of each footnote among the footnotes whose references stand on its page, from 0,
/// by footnote ID: what a pass found, which numbers the footnotes of the next pass in a section
/// whose footnotes start their numbers again on each page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotePlaces(HashMap<NoteId, usize>);

impl NotePlaces {
    /// Whether no footnote of such a section stands on a page.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A separator of the footnotes of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Separator {
    /// The separator above the footnotes of a page (`w:separator`).
    Normal,
    /// The separator above the rest of a footnote that started on the page before
    /// (`w:continuationSeparator`).
    Continuation,
}

impl Separator {
    /// The blocks of this separator in the footnotes `notes`.
    pub(super) fn blocks(self, notes: &Notes) -> &[Block] {
        match self {
            Self::Normal => &notes.separator,
            Self::Continuation => &notes.continuation,
        }
    }
}

/// A footnote of the footnotes part that the layout lays out: its ID, which names its story
/// ([`super::StoryKind::key`]), and its blocks.
#[derive(Clone, Copy, Debug)]
pub(super) struct Footnote<'a> {
    /// Its ID in the footnotes part.
    pub(super) id: NoteId,
    /// Its blocks.
    pub(super) blocks: &'a [Block],
}

/// The height of a separator laid out from 0, with the warnings and the font notes of its
/// layout, which each use of the height adds to the layout again, as a new layout of the
/// separator would.
#[derive(Clone, Debug)]
struct SeparatorHeight {
    height: Length,
    warnings: crate::Warnings,
    notes: FontNotes,
}

/// The footnotes of the page being filled: part of the page state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PageNotes {
    /// The numbers of the footnotes on the page being filled.
    page: Vec<NoteNumber>,
    /// The height that those footnotes and the separator take at the bottom of the page.
    height: Length,
    /// The first lines of the footnote of the page that goes on to the next page, which is
    /// the last one but those that go on whole after it.
    pub(super) part: Option<Part>,
    /// The rest of a footnote that starts the footnotes of the page.
    rest: Option<Rest>,
    /// The room for the lines that widow control binds to a line of the paragraph being laid
    /// out, when the footnote of that line goes on to the next page.
    reserve: Option<splits::Reserve>,
    /// How far below `page_bottom - height` a line bringing footnotes below
    /// `NOTE_WHOLE_ROOM_MODE` reached into the trailing footnote's `after` spacing.
    slack: Length,
}

impl PageNotes {
    /// Whether no footnotes are currently recorded on the page.
    pub(super) fn is_empty(&self) -> bool {
        self.page.is_empty()
    }

    /// Smallest global note index referenced by this page's footnotes or carried rest, if any.
    pub(super) fn min_note_index(&self) -> Option<usize> {
        let mut min = self.page.iter().map(|n| n.index()).min();
        if let Some(rest) = self.rest {
            let idx = rest.number.index();
            min = Some(min.map_or(idx, |m| m.min(idx)));
        }
        min
    }

    /// The footnotes of the page that go on to the next page whole with the rest of its part.
    pub(super) fn carried(&self) -> Vec<NoteNumber> {
        self.part.map_or_else(Vec::new, |part| {
            splits::carried_with(&self.page, part).to_vec()
        })
    }
}

/// Where the footnotes of a page stand across.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoteColumns {
    /// Within the margins of the section.
    Section,
    /// At the foot of the text column that holds their reference, as wide as it.
    Reference,
    /// In the columns of the footnote area, as many as the section's text columns, which have
    /// one width: each column filled before the next.
    Flow(usize),
}

impl<'a> Layout<'a> {
    /// The number of a footnote, numbering it when its first reference comes, as the
    /// footnotes of the current section are numbered, with the reference's `mark`.
    pub(super) fn note_number(&mut self, id: NoteId, mark: NoteMark) -> NoteNumber {
        if let Some(number) = self.output.notes.numbers.get(&id) {
            return *number;
        }
        let setup = self.section_layout(self.section_index).notes.footnotes;
        let places = Some(&self.context.earlier.note_places);
        let note = self.numbered_note((id, mark), &self.output.notes.numbered, setup, places);
        let number = NoteNumber::of_index(self.output.notes.count());
        self.output.notes.numbered.push(note);
        self.output.notes.numbers.insert(id, number);
        number
    }

    /// What the reference and the mark of the footnote `number` show.
    pub(super) fn note_label(&self, number: NoteNumber) -> NoteLabel {
        self.output
            .notes
            .get(number)
            .map_or(NoteLabel::FIRST, |note| note.label)
    }

    /// Numbers the note `id`, whose first reference comes now, after the notes `before` of
    /// its kind, as `setup` numbers the notes of its kind in the current section (ECMA-376
    /// Part 1, 17.11, `w:numRestart` and `w:numStart`): with numbers that go on, the running
    /// number of the note before plus 1, or `setup.start` for the first note; with numbers
    /// that start again in each section, also `setup.start` for the first note of the
    /// section; with numbers that start again on each page, `setup.start` plus the note's
    /// place on its page, while its running number goes on from the note before. A note whose
    /// reference has a custom mark takes no number: the next note gets the number it would
    /// have had.
    pub(super) fn numbered_note(
        &self,
        (id, mark): (NoteId, NoteMark),
        before: &[NumberedNote],
        setup: NoteSetup,
        places: Option<&NotePlaces>,
    ) -> NumberedNote {
        let section = self.section_index;
        let page = self.output.pages.len();
        let last = before.last();
        let next = last.map_or(setup.start, |last| last.running.saturating_add(1));
        let (value, running) = match setup.restart {
            NoteRestart::EachPage => {
                let place = places
                    .and_then(|places| places.0.get(&id).copied())
                    .unwrap_or_else(|| place_when_measured(before, (section, page)));
                let value = setup
                    .start
                    .saturating_add(f_office_units::count_factor(place));
                (value, next)
            }
            NoteRestart::EachSection if last.is_none_or(|last| last.section != section) => {
                (setup.start, setup.start)
            }
            NoteRestart::EachSection | NoteRestart::Continuous => (next, next),
        };
        let running = match mark {
            NoteMark::Number => running,
            NoteMark::Custom => running.saturating_sub(1),
        };
        NumberedNote {
            id,
            section,
            page,
            label: NoteLabel {
                value,
                format: setup.format,
            },
            running,
        }
    }

    /// The footnotes whose references are on a line and not yet on this page, and the
    /// height they add at the bottom of the page, with the separator when they are the first.
    pub(super) fn new_notes(&mut self, line: &Line) -> (Vec<NoteNumber>, Length) {
        let mut numbers: Vec<NoteNumber> = line
            .placed
            .iter()
            .filter_map(|p| match p.piece {
                Piece::Note(number, _) => Some(number),
                _ => None,
            })
            .filter(|n| !self.page_notes.page.contains(n))
            .collect();
        numbers.dedup();
        if numbers.is_empty() {
            return (numbers, Length::ZERO);
        }
        if let NoteColumns::Flow(columns) = self.note_columns() {
            let mut all = self.page_notes.page.clone();
            all.extend(&numbers);
            let height = self.separator_height(Separator::Normal) + self.note_flow(&all, columns).0;
            return (numbers, height - self.page_notes.height);
        }
        let last = self.page_notes.page.last().copied();
        let mut height = self.notes_span(last, &numbers);
        if self.page_notes.page.is_empty() {
            height += self.separator_height(Separator::Normal);
        }
        (numbers, height)
    }

    /// The height of the footnotes already on this page.
    pub(super) fn notes_height(&self) -> Length {
        self.page_notes.height
    }

    /// The height of the footnotes that a line of the body has below it on this page: none
    /// for a line in a table cell, which the page does not fit by itself.
    pub(super) fn body_notes(&self) -> Length {
        if self.column.cell.is_some() {
            Length::ZERO
        } else {
            self.fitted_notes(self.notes_height())
        }
    }

    /// The height `notes` of the footnotes of a page as the fit of a line above them counts
    /// it: none below the compatibility mode from which the line needs more than the room of
    /// its text.
    pub(super) fn fitted_notes(&self, notes: Length) -> Length {
        if self.settings.mode_rules.notes_need_whole_line_room() {
            notes
        } else {
            Length::ZERO
        }
    }

    /// The section whose margins a footnote and its separator are laid out in: the text
    /// column being filled where the footnotes stand at the foot of their reference's column,
    /// the first column where they flow in the columns of the footnote area, and else the
    /// section.
    pub(super) fn note_section(&self) -> Section {
        match self.note_columns() {
            NoteColumns::Section => self.section,
            NoteColumns::Reference => self.column_section(self.column_index),
            NoteColumns::Flow(_) => self.column_section(0),
        }
    }

    /// The section for laying out a footnote separator: the note section without the section's
    /// document grid (`line_pitch`, `spacing_line_pitch`, `char_pitch`), since Word lays out note
    /// separators off the document grid even when the section has `w:docGrid`.
    pub(super) fn separator_section(&self) -> Section {
        Section {
            line_pitch: None,
            spacing_line_pitch: None,
            char_pitch: None,
            indent_char_space: None,
            ..self.note_section()
        }
    }

    /// The section as a section of one column: the text column `index`.
    fn column_section(&self, index: usize) -> Section {
        let mut section = self.section;
        if let Some(&(left, width)) = self.columns.get(index) {
            section.left = left;
            section.right = section.width - left - width;
            section.columns = Columns::default();
        }
        section
    }

    /// Where the footnotes of the page being filled stand across: in a section of more than
    /// one text column, before `NOTE_FLOW_MODE` at the foot of the column that holds their
    /// reference, outside a table cell, and from it in the columns of the footnote area when
    /// the text columns have one width.
    fn note_columns(&self) -> NoteColumns {
        let Some(&(_, width)) = self.columns.first().filter(|_| self.columns.len() > 1) else {
            return NoteColumns::Section;
        };
        if self.settings.mode_rules.notes_in_reference_column() {
            if self.column.cell.is_none() {
                NoteColumns::Reference
            } else {
                NoteColumns::Section
            }
        } else if self.columns.iter().all(|column| column.1 == width) {
            NoteColumns::Flow(self.columns.len())
        } else {
            NoteColumns::Section
        }
    }

    /// Lays out the footnotes of the text column that ends now at its foot, when each footnote
    /// stands at the foot of the column of its reference, so that the next column of the page
    /// starts with none.
    pub(super) fn place_column_notes(&mut self) {
        if self.note_columns() == NoteColumns::Reference {
            self.place_notes();
        }
    }

    /// Records footnotes as placed on this page.
    pub(super) fn add_notes(&mut self, numbers: Vec<NoteNumber>, height: Length) {
        self.page_notes.page.extend(numbers);
        self.page_notes.height += height;
    }

    /// Merges footnotes carried by a cell part of a split row onto this page, deduplicating
    /// notes already present (such as a split footnote's continuation carried by `place_notes`)
    /// and sharing a single separator across cells on the same page.
    pub(super) fn merge_page_notes(&mut self, other: PageNotes) {
        if other.page.is_empty() {
            return;
        }
        if self.page_notes.page.is_empty()
            || (self.page_notes.rest == other.rest && other.page.starts_with(&self.page_notes.page))
        {
            self.page_notes = other;
            return;
        }
        let added: Vec<NoteNumber> = other
            .page
            .into_iter()
            .filter(|n| !self.page_notes.page.contains(n))
            .collect();
        self.page_notes.slack = self.page_notes.slack.max(other.slack);
        if added.is_empty() {
            return;
        }
        self.append_merged_notes(added, other.part);
    }

    /// Appends deduplicated `added` footnotes (and an optional split `part` for the last one)
    /// onto a non-empty `self.page_notes`.
    fn append_merged_notes(&mut self, added: Vec<NoteNumber>, part: Option<Part>) {
        if let NoteColumns::Flow(columns) = self.note_columns() {
            self.page_notes.page.extend(added);
            let height = self.separator_height(Separator::Normal)
                + self.note_flow(&self.page_notes.page.clone(), columns).0;
            self.page_notes.height = height;
            return;
        }
        let last = self.page_notes.page.last().copied();
        let height = match part {
            Some(split) if added.last().copied() == Some(split.number) => {
                let before = added.get(..added.len() - 1).unwrap_or_default();
                let mut span = self.notes_span(last, before);
                if let Some(prev) = before.last().copied().or(last) {
                    span -= self.note_after(prev, None) - self.note_after(prev, Some(split.number));
                }
                if self.page_notes.part.is_none() {
                    self.page_notes.part = Some(split);
                }
                span + split.kept
            }
            _ => self.notes_span(last, &added),
        };
        self.page_notes.page.extend(added);
        self.page_notes.height += height;
    }

    /// The portion of a footnote's trailing explicit space after that a bringing line may overlap
    /// instead of splitting or moving to the next page: zero from `NOTE_WHOLE_ROOM_MODE`, `after`
    /// below it.
    pub(super) fn note_after_slack(&self, after: Length) -> Length {
        after - self.fitted_notes(after)
    }

    /// The trailing space after of the last footnote in `numbers` that a line bringing footnotes
    /// below `NOTE_WHOLE_ROOM_MODE` may overlap instead of splitting or moving to the next page.
    pub(super) fn note_trailing_slack(&mut self, numbers: &[NoteNumber]) -> Length {
        let after = numbers
            .last()
            .map_or(Length::ZERO, |&n| self.note_after(n, None));
        self.note_after_slack(after)
    }

    /// Records how far below `page_bottom - notes_height` a line that brought footnotes below
    /// `NOTE_WHOLE_ROOM_MODE` reached into the trailing footnote's `after` spacing.
    pub(super) fn record_note_slack(&mut self, body_bottom: Length, max_slack: Length) {
        if max_slack <= Length::ZERO {
            return;
        }
        let top = self.page_bottom() - self.page_notes.height;
        if body_bottom > top {
            self.page_notes.slack = self
                .page_notes
                .slack
                .max((body_bottom - top).min(max_slack));
        }
    }

    /// Top of the footnote separator on this page: `bottom` (`page_bottom - height`) for
    /// `PageBottom`, or directly below the deepest body content (including trailing paragraph
    /// `after` spacing, clamped to `bottom`) for `BeneathText`.
    fn notes_top(&self, bottom: Length) -> Length {
        if !self
            .section_layout(self.section_index)
            .footnotes_beneath_text
        {
            return bottom;
        }
        let after = self.previous.as_ref().map_or(Length::ZERO, |p| p.after);
        let current = self.y + after;
        let text_end = if self.note_columns() == NoteColumns::Reference {
            current
        } else {
            self.column_ends.iter().copied().fold(current, Length::max)
        };
        text_end.min(bottom)
    }

    /// Lays out the footnotes of the page that ends now, so that they end at the bottom
    /// margin, below the separator. A page that starts with the rest of a footnote has the
    /// continuation separator, and the rest of a footnote that goes on becomes the first
    /// footnote of the next page.
    pub(super) fn place_notes(&mut self) {
        let numbers = std::mem::take(&mut self.page_notes.page);
        let height = std::mem::take(&mut self.page_notes.height);
        let part = self.page_notes.part.take();
        let rest = self.page_notes.rest.take();
        let slack = std::mem::take(&mut self.page_notes.slack);
        if numbers.is_empty() {
            return;
        }
        self.record_places(&numbers, rest);
        let mut y = self.notes_top(self.page_bottom() - height + slack);
        let separator = if rest.is_some() {
            if self.context.notes.has_continuation_notice && !self.has_listed_footnote_notice() {
                self.output
                    .warnings
                    .push(crate::Warning::FeatureNotSupported {
                        part: (*self.context.notes.part).clone(),
                        feature: crate::Feature::ContinuationNotice,
                    });
            }
            Separator::Continuation
        } else {
            Separator::Normal
        };
        let (items, end) = self.separator(separator, y);
        self.items.extend(items);
        y = end;
        if let NoteColumns::Flow(columns) = self.note_columns() {
            for run in self.note_flow(&numbers, columns).1 {
                let section = self.column_section(run.column);
                self.place_note(&section, run.number, y + run.top, run.lines);
            }
            return;
        }
        let section = self.note_section();
        let carried = part.map_or(&[][..], |part| splits::carried_with(&numbers, part));
        for (index, number) in numbers.iter().enumerate() {
            let from = rest.filter(|r| r.number == *number).map_or(0, |r| r.from);
            let to = part.filter(|p| p.number == *number).map(|p| p.lines);
            if to == Some(0) || carried.contains(number) {
                continue;
            }
            let cut = self.place_note(&section, *number, y, (from, to));
            y += self.placed_note_step(&numbers, index, (part, carried)) - cut;
        }
        if let Some(part) = part {
            self.place_footnote_continuation_notice(&section, y);
            let carried = carried.to_vec();
            self.carry_note_rest(part, &carried);
        }
    }

    /// Vertical advance for the footnote placed at `index` in `numbers`: `part.kept` when this
    /// footnote splits onto the next page, or its full size plus its space after otherwise.
    fn placed_note_step(
        &mut self,
        numbers: &[NoteNumber],
        index: usize,
        (part, carried): (Option<Part>, &[NoteNumber]),
    ) -> Length {
        let Some(&number) = numbers.get(index) else {
            return Length::ZERO;
        };
        if let Some(split) = part.filter(|p| p.number == number) {
            return split.kept;
        }
        let next = numbers
            .get(index + 1)
            .copied()
            .filter(|n| !carried.contains(n) && part.is_none_or(|p| p.number != *n || p.lines > 0));
        self.note_size(number).0 + self.note_after(number, next)
    }

    /// Whether `word/footnotes.xml` defines a `continuationNotice` story whose ID is listed under
    /// `<w:settings><w:footnotePr>`.
    pub(super) fn has_listed_footnote_notice(&self) -> bool {
        self.context.notes.continuation_notice_id.is_some_and(|id| {
            !self.context.notes.continuation_notice.is_empty()
                && self.settings.listed_footnotes.contains(id)
        })
    }

    /// Full height of the listed footnote `continuationNotice` story (including trailing
    /// non-automatic space after), or zero when none is active.
    pub(super) fn footnote_notice_height(&mut self) -> Length {
        if !self.has_listed_footnote_notice() {
            return Length::ZERO;
        }
        let section = self.note_section();
        let inputs = self.story_inputs(&section);
        if let Some((kept, height)) = &self.output.notes.continuation_notice
            && *kept == inputs
        {
            return *height;
        }
        let height = self.measure_footnote_notice(&inputs);
        self.output.notes.continuation_notice = Some((inputs, height));
        height
    }

    /// Places the listed footnote `continuationNotice` story at `top` below the last footnote line
    /// on a continuing page.
    fn place_footnote_continuation_notice(&mut self, section: &Section, top: Length) {
        if !self.has_listed_footnote_notice() {
            return;
        }
        let blocks = self.context.notes.continuation_notice.clone();
        let story = super::Story {
            kind: super::StoryKind::FootnoteContinuationNotice,
            numbers: super::StoryNumbers::PAGE_ONE,
        };
        let (items, _, lines) = self.placed_story(section, &blocks, top, story);
        self.items.extend(items);
        self.output.placed.extend(lines);
    }

    /// Lays out the lines of the footnote `number` from the line `from` to the line `to`, or
    /// to its end, with the margins of `section` and the top of the first of them at `y`.
    /// Gives the height of the lines before `from`.
    fn place_note(
        &mut self,
        section: &Section,
        number: NoteNumber,
        y: Length,
        (from, to): (usize, Option<usize>),
    ) -> Length {
        let Some(story) = self.note_story(number) else {
            return Length::ZERO;
        };
        if from == 0 && to.is_none() {
            let (items, _, lines) = self.placed_note(section, story, y, number);
            self.items.extend(items);
            self.output.placed.extend(lines);
            return Length::ZERO;
        }
        let (items, lines, cut) = self.note_lines(section, story, y, number, (from, to));
        self.items.extend(items);
        self.output.placed.extend(lines);
        cut
    }

    /// Records the place of each footnote `numbers` of the page that ends now among those
    /// whose references stand on the page, all but the rest `rest` of a footnote from the page
    /// before and the footnotes that went on whole with it, for the footnotes of the sections
    /// that start their numbers again on each page.
    fn record_places(&mut self, numbers: &[NoteNumber], rest: Option<Rest>) {
        let carried = rest.map_or(&[][..], |rest| {
            splits::following(numbers, rest.number, rest.carried)
        });
        let referenced = numbers.iter().filter(|number| {
            Some(**number) != rest.map(|rest| rest.number) && !carried.contains(number)
        });
        for (place, number) in referenced.enumerate() {
            let Some(note) = self.output.notes.get(*number) else {
                continue;
            };
            let setup = self.section_layout(note.section).notes.footnotes;
            if setup.restart == NoteRestart::EachPage {
                self.output.notes.places.0.insert(note.id, place);
            }
        }
    }

    /// The footnote `number` in the footnotes part.
    fn note_story(&self, number: NoteNumber) -> Option<Footnote<'a>> {
        let note = self.output.notes.get(number)?;
        let context = self.context;
        let blocks = context.notes.by_id.get(&note.id)?;
        Some(Footnote {
            id: note.id,
            blocks,
        })
    }

    /// The height of a footnote without the space after its last paragraph, and that
    /// paragraph.
    fn note_size(&mut self, number: NoteNumber) -> (Length, Option<Previous>) {
        if let Some(size) = self.output.notes.sizes.get(&number) {
            return size.clone();
        }
        let size = self
            .note_story(number)
            .map_or((Length::ZERO, None), |note| self.note_end(note, number));
        self.output.notes.sizes.insert(number, size.clone());
        size
    }

    /// The space after the last paragraph of a footnote that stays below it: before the
    /// footnote `next` of the page, or at the page's foot. Contextual spacing removes it
    /// before a footnote whose first paragraph has the same style.
    fn note_after(&mut self, number: NoteNumber, next: Option<NoteNumber>) -> Length {
        let Some(last) = self.note_size(number).1.filter(|p| !p.after_auto) else {
            return Length::ZERO;
        };
        let first = next.and_then(|n| self.note_story(n));
        let dropped = match first.and_then(|note| note.blocks.first()) {
            Some(Block::Paragraph(p)) => {
                let props = self
                    .styles
                    .paragraph_properties_without_list_level(&p.props, None);
                last.drops_after_before(props.style.as_deref())
            }
            _ => false,
        };
        if dropped { Length::ZERO } else { last.after }
    }

    /// The height that the footnotes `numbers` add below the footnote `last` of the page:
    /// each with the space after it, and without the space after `last` that the first of
    /// them removes.
    fn notes_span(&mut self, last: Option<NoteNumber>, numbers: &[NoteNumber]) -> Length {
        let mut height = Length::ZERO;
        let mut before = last;
        for number in numbers {
            if let Some(before) = before {
                height -= self.note_after(before, None) - self.note_after(before, Some(*number));
            }
            height += self.note_size(*number).0 + self.note_after(*number, None);
            before = Some(*number);
        }
        height
    }

    /// The height of a separator: where its layout from 0 ends. A page asks it again for each
    /// line that brings its first footnotes or lacks room for them, so the height is kept with
    /// the story inputs of its layout, and a use with equal story inputs takes it again in
    /// place of a new layout. Each use adds the font notes of the layout, as a new layout would,
    /// and its warnings as those of a layout of the separator, which count once
    /// ([`super::StoryKind::key`]).
    fn separator_height(&mut self, separator: Separator) -> Length {
        let section = self.separator_section();
        let inputs = self.story_inputs(&section);
        if let Some((kept, height)) = self.output.notes.separators.get(&separator)
            && *kept == inputs
        {
            let height = height.clone();
            return self.use_separator(separator, height);
        }
        let mut layout = self.separator_from(&inputs, separator);
        let height = SeparatorHeight {
            height: layout.y + layout.separator_after(),
            warnings: std::mem::take(&mut layout.output.warnings),
            notes: layout.shaper.take_notes(),
        };
        self.output
            .notes
            .separators
            .insert(separator, (inputs, height.clone()));
        self.use_separator(separator, height)
    }

    /// The space below the last line of a separator, in this separator's layout, that takes
    /// room above the footnotes: the space after its last paragraph when the target keeps it
    /// ([`super::decisions::kept_separator_space`]) and the separator is the written one that
    /// the settings list, and none for the separator that Word draws itself.
    pub(super) fn separator_after(&self) -> Length {
        let listed =
            self.context.settings.footnote_separators == crate::styles::NoteSeparators::Listed;
        self.previous
            .as_ref()
            .filter(|last| listed && !last.after_auto)
            .and_then(|last| super::decisions::kept_separator_space(&self.context.quirks, last))
            .map_or(Length::ZERO, |last| last.after)
    }

    /// Adds the warnings and the font notes of a layout of `separator`, and gives its height.
    fn use_separator(&mut self, separator: Separator, height: SeparatorHeight) -> Length {
        let key = StoryKey::Separator(separator);
        self.output.join_story_warnings(key, height.warnings);
        self.shaper.add_notes(height.notes);
        height.height
    }
}

/// The place on its page of a note whose first reference is measured on the page `page` of
/// the section `section`, in a pass that knows no earlier place: the count of the notes
/// `before` that were measured there, which a later pass corrects from the pages.
fn place_when_measured(before: &[NumberedNote], (section, page): (SectionIndex, usize)) -> usize {
    before
        .iter()
        .rev()
        .take_while(|note| note.section == section && note.page == page)
        .count()
}

impl Layout<'_> {
    /// Warns once that the note marks in `paragraphs`, the text of a text box or, when
    /// `frame`, of a frame, show 1 where the box stands in its note: a footnote mark in a text
    /// box of a footnote and an endnote mark in a text box or a frame of an endnote, whose
    /// stories do not take the note's number (**Feature not supported**). The warning names
    /// `part`.
    pub(super) fn warn_of_box_note_marks<'p>(
        &mut self,
        paragraphs: impl IntoIterator<Item = &'p Paragraph> + Clone,
        frame: bool,
        part: &str,
    ) {
        let in_footnote = !frame
            && self
                .story
                .as_ref()
                .is_some_and(|story| matches!(story.kind, super::StoryKind::Footnote { .. }));
        let in_endnote = self.endnote.is_some();
        let footnote_mark = |content: &Content| matches!(content, Content::FootnoteMark);
        let endnote_mark = |content: &Content| matches!(content, Content::EndnoteMark);
        let shows_one = (in_footnote && holds(paragraphs.clone(), &footnote_mark))
            || (in_endnote && holds(paragraphs, &endnote_mark));
        if shows_one {
            self.warn_of_feature(crate::Feature::NoteMarkInBox, part);
        }
    }
}

/// Whether the runs of `paragraphs` hold a content that `found` finds.
fn holds<'p>(
    paragraphs: impl IntoIterator<Item = &'p Paragraph>,
    found: &dyn Fn(&Content) -> bool,
) -> bool {
    paragraphs
        .into_iter()
        .flat_map(|paragraph| &paragraph.runs)
        .flat_map(|run| &run.content)
        .any(found)
}
