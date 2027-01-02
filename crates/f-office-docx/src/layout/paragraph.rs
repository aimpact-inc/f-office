//! Paragraphs: their flow with spacing and borders, and the rules that move lines to the next
//! page, which keep a paragraph whole, with the next one, or without a lone first or last line.

use std::num::NonZeroU32;
use std::rc::Rc;

use f_office_paint::{Item, Rect, Rgb};
use f_office_units::scale::LINE;
use f_office_units::{Edges, Length};

use crate::body::{Content, Paragraph};
use crate::grid::LineRounding;
use crate::lines::{Frame, Line, LineEnd, Piece, break_lines};
use crate::props::{
    Border, Borders, Color, DashStyle, FrameMark, HtmlAutoSpacing, LineSpacing, ListRef, ParaProps,
    RunProps,
};
use crate::quirks::Quirks;
use crate::text::FaceIndex;

use super::dashes::{Direction, drawn_piece, squares_at_ends};
use super::floating::{AnchorPages, holds_later};
use super::frames::frame_lead;
use super::line::height::SpaceBefore;
use super::line::{LinePlace, needed_room};
use super::measure::RunFeatures;
use super::page_items::FillsEntry;
use super::{Layout, Resolved, Rest, StoryKind, floating};

use crate::params::BORDER_REACH;
use crate::params::WIDOW_LINES;

pub(in crate::layout) mod box_corners;
mod frame_boxes;
mod part_frames;
mod run_on;

pub(super) use frame_boxes::OpenLastBox;
pub(super) use part_frames::PartFrame;
pub(super) use run_on::{RunOn, run_base};

/// Where the side lines of a paragraph's border start: the page they start on, from 1, their
/// top on it, and the top line that the paragraph drew there, if any.
type SidesFrom = (usize, Length, Option<BoxLine>);

/// A top or bottom line of a paragraph's box as its side lines meet it.
#[derive(Clone, Copy, Debug)]
struct BoxLine {
    /// The line's border.
    border: Border,
    /// The edge of the line on the text's side as drawn: the bottom of a top line, and the top
    /// of a bottom line.
    inner: Length,
    /// Where the page items hold the line as drawn, when the target draws it again with the
    /// pieces of the box's corners ([`Layout::open_box_line`]).
    drawn: Option<DrawnLine>,
}

/// The page items of a top or bottom line of a paragraph's box: the entry before its lines,
/// which takes the line and its corner pieces in the order that the target draws them, and the
/// places of its lines as the paragraph drew them, from the first to the one after the last.
#[derive(Clone, Copy, Debug)]
struct DrawnLine {
    /// The entry that takes the line and its corner pieces.
    entry: FillsEntry,
    /// The places of the line's rectangles as drawn.
    places: (usize, usize),
}

/// Where the shading of a paragraph starts: the fills entry that it keeps before its items on
/// the page where it starts, if any, that page, from 1, and the shading's top on it.
type FillFrom = (Option<FillsEntry>, usize, Length);

/// The paragraph border line `border` whose edge on the text's side as drawn is `inner`, where
/// the box's side lines end their corner pieces, and whose page items are `drawn`, or `None`
/// for a border that draws no line.
fn drawn_edge(border: Border, inner: Length, drawn: Option<DrawnLine>) -> Option<BoxLine> {
    (!border.is_none()).then_some(BoxLine {
        border,
        inner,
        drawn,
    })
}

/// For each line of a paragraph, the piece that a drawing beside it leaves.
type Narrowed = Vec<Option<floating::NarrowedPiece>>;

/// What the next paragraph needs to know about the one before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Previous {
    pub(super) style: Option<String>,
    contextual: bool,
    pub(super) after: Length,
    /// Whether the space after is automatic spacing.
    pub(super) after_auto: bool,
    /// The list (`w:numId`) of a list paragraph.
    list: Option<NonZeroU32>,
    /// How the document reads automatic spacing, for this paragraph's target.
    reading: HtmlAutoSpacing,
    /// Whether the paragraph is kept with the next one (`w:keepNext`).
    pub(super) kept: bool,
    /// What the next paragraph's own space before does at the top of a new page: it stays
    /// after a continuous section end.
    pub(super) next_space: NewPageSpace,
    /// The paragraph's fill, when it has one and no bottom line of its own below it, for the
    /// fill of a shaded paragraph right after it to meet
    /// ([`super::decisions::next_fill_reach`]).
    fill: Option<FillAbove>,
}

impl Previous {
    /// Whether this paragraph ended with an open shading fill that a following paragraph may meet.
    pub(super) const fn has_fill(&self) -> bool {
        self.fill.is_some()
    }
}

/// The fill of a shaded paragraph as it lies among the page items: its place there, the page,
/// from 1, and the column that it lies in, its rectangle, and the border group of its paragraph
/// ([`border_group`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FillAbove {
    place: super::page_items::FillPlace,
    at: (usize, usize),
    rect: Rect,
    group: (Option<Borders>, (Length, Length)),
}

/// What the fill of a shaded paragraph meets above it: the fill `above` of the shaded paragraph
/// right before it, the paragraph's own space before, the part of its space before that is
/// larger than the space after of the paragraph before, and where the fill above ends at the
/// line between the two paragraphs, when the paragraph draws one and its fill starts below it:
/// the line's top edge as drawn, and in a table cell, a frame or a text box the end of the space
/// after of the paragraph above ([`super::decisions::next_fill_reach`]).
#[derive(Clone, Debug)]
pub(super) struct FillMeet {
    above: FillAbove,
    own_before: Length,
    line_between: Option<Length>,
}

/// What the own space before of a paragraph does when its first line starts the next page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum NewPageSpace {
    /// It goes, as at the top of a page after any natural break.
    #[default]
    Goes,
    /// It stays above the line, as after a continuous section end.
    Stays,
}

/// The rooms of a paragraph's top and bottom border that the boxes of its first and its last
/// line hold as space, under `BorderSpace::Held`, and the room that its last line needs below
/// its text at the foot of a page, under `FootBorderRoom::Fits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HeldBorders {
    /// The top border's width and space, which the first line's box holds as space before,
    /// until that line is placed.
    pub(super) top: Length,
    /// The bottom border's space and width, which the last line's box holds as space after.
    pub(super) bottom: Length,
    /// The bottom border's space and width, which must fit below the last line's text at the
    /// foot of a page, and below each line's text in the modes where every line needs it
    /// ([`super::decisions::foot_border_room`]).
    pub(super) foot: Length,
    /// The frame's bottom, down to which the box of the last line reaches when the paragraph is
    /// the last of a frame whose last paragraph's box reaches down to its bottom
    /// ([`super::decisions::frame_last_box_bottom`]).
    pub(super) reach: Option<Length>,
}

impl HeldBorders {
    /// No border room in a box.
    pub(super) const NONE: Self = Self {
        top: Length::ZERO,
        bottom: Length::ZERO,
        foot: Length::ZERO,
        reach: None,
    };
}

impl Previous {
    pub(super) fn of(props: &ParaProps) -> Self {
        let flags = props.flags();
        Self {
            style: props.style.clone(),
            contextual: flags.contextual_spacing,
            after: props.space_after(),
            after_auto: flags.after_auto,
            list: list_of(props),
            reading: props.html_auto_spacing.unwrap_or_default(),
            kept: flags.keep_next,
            next_space: if flags.continuous_end {
                NewPageSpace::Stays
            } else {
                NewPageSpace::Goes
            },
            fill: None,
        }
    }

    /// Whether contextual spacing removes this paragraph's space after before a paragraph of
    /// the style `style`.
    pub(super) fn drops_after_before(&self, style: Option<&str>) -> bool {
        drops_contextual_spacing(self.contextual, self.style.as_deref(), style)
    }

    /// Whether this paragraph's space after stays at the end of a table cell: a written space
    /// after, an automatic one where the reading keeps every automatic space, and, where the
    /// target's `quirks` keep it ([`super::decisions::kept_list_space`]), the automatic space
    /// after of a list paragraph.
    pub(in crate::layout) fn keeps_after_at_cell_end(&self, quirks: &Quirks) -> bool {
        !self.after_auto
            || !self.reading.drops_automatic_spacing()
            || super::decisions::kept_list_space(quirks, self.list.as_ref()).is_some()
    }
}

/// The space between two paragraphs: the space after of the paragraph before and the space
/// before of the next one that count, and the reading that joins them.
#[derive(Clone, Copy, Debug)]
pub(super) struct Gap {
    /// The space after of the paragraph before that counts.
    pub(super) after: Length,
    /// The space before of the next paragraph that counts.
    pub(super) before: Length,
    /// How the document reads automatic spacing, which says how the two join.
    reading: HtmlAutoSpacing,
}

impl Gap {
    /// The whole space between the two paragraphs.
    pub(super) fn total(self) -> Length {
        self.reading.space_between(self.after, self.before)
    }

    /// The part of the whole space beyond the space after, which the next paragraph's own space
    /// before gives.
    pub(super) fn own(self) -> Length {
        self.total() - self.after
    }
}

/// Whether contextual spacing removes a paragraph's space on the side of a neighbour: the
/// paragraph has contextual spacing (`contextual`), and its style `own` is the neighbour's style
/// `other`. Its space after drops before such a paragraph, and its space before after one; the
/// edge of a table cell counts as a paragraph of the default paragraph style.
fn drops_contextual_spacing(contextual: bool, own: Option<&str>, other: Option<&str>) -> bool {
    contextual && own == other
}

/// Whether a run shows nothing: no text, tab, break, object or drawing. With `blank`, text of
/// only spaces counts as nothing too.
fn is_empty_run(run: &crate::body::Run, blank: bool) -> bool {
    run.content
        .iter()
        .all(|content| shows_nothing(content, blank))
}

/// Whether a run's content shows nothing: empty text (or, with `blank`, text of only spaces),
/// a field's or a control's edge, a field code or a bookmark.
pub(super) fn shows_nothing(content: &Content, blank: bool) -> bool {
    match content {
        Content::Text(text) => text.chars().all(|c| blank && c == ' '),
        Content::FieldBegin
        | Content::FieldLock
        | Content::DropDown(_)
        | Content::DropDownMark(_)
        | Content::FieldCode(_)
        | Content::FieldSeparate
        | Content::FieldEnd
        | Content::FieldMark
        | Content::HyperlinkEdge
        | Content::ControlEdge
        | Content::RemovedEdge
        | Content::Bookmark(_) => true,
        _ => false,
    }
}

impl Layout<'_> {
    /// Records the page number text of a paragraph's bookmarks, on the page of its first
    /// line, with the chapter number when page numbers there start with one.
    fn note_bookmarks(&mut self, paragraph: &Paragraph, resolved: &Resolved) {
        let number = self.page_number(self.output.pages.len());
        let text = self.chapter_prefix().unwrap_or_default() + &self.section.page_number(number);
        for content in paragraph.runs.iter().flat_map(|run| &run.content) {
            if let Content::Bookmark(name) = content {
                self.output.found_bookmarks.record(name, || text.clone());
                if let Some(label) = &resolved.label {
                    self.output
                        .found_numbers
                        .record(name, || label.reference.clone());
                }
            }
        }
    }

    /// Whether the paragraph mark of a paragraph is hidden (`w:vanish`), from its paragraph
    /// style, the mark's character style or the mark's own properties.
    fn mark_hidden(&self, resolved: &Resolved) -> bool {
        // F-Office hides the last empty paragraph of a cell or of the document in the same way.
        // quirk: HiddenLastMark::HidesEmptyParagraph (src/quirks.rs)
        self.mark_props(&resolved.run, &resolved.props)
            .hidden
            .unwrap_or(false)
    }

    /// Whether a paragraph shows nothing: its mark is hidden, and every run is empty or
    /// hidden, from the paragraph's style, the run's character style or its own properties.
    pub(super) fn shows_nothing(&self, paragraph: &Paragraph, resolved: &Resolved) -> bool {
        // A continuous section end shows nothing, with a list label or a paragraph border too.
        // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
        (self.mark_hidden(resolved) || resolved.props.flags().continuous_end)
            && self.runs_show_nothing(paragraph, resolved, false)
    }

    /// Whether every run of a paragraph is empty or hidden, from the paragraph's style, the
    /// run's character style or its own properties. With `blank`, runs of only spaces count
    /// as empty too.
    fn runs_show_nothing(&self, paragraph: &Paragraph, resolved: &Resolved, blank: bool) -> bool {
        paragraph
            .runs
            .iter()
            .all(|run| self.run_hidden(run, resolved) || is_empty_run(run, blank))
    }

    /// Whether a run of a paragraph is hidden, from the paragraph's style, the run's character
    /// style or its own properties.
    fn run_hidden(&self, run: &crate::body::Run, resolved: &Resolved) -> bool {
        let mut props = RunProps::clone(&resolved.run);
        if let Some(style) = &run.style {
            self.styles.apply_character(&mut props, style);
        }
        props.apply(&run.props);
        props.hidden.unwrap_or(false)
    }

    /// Whether a paragraph is a lone page break of the body that draws none of its border
    /// lines ([`super::decisions::lone_page_break_drops_borders`]): it lies in the body, and it
    /// holds one page break in a run that is not hidden and nothing else that shows.
    fn drops_lone_break_borders(&self, paragraph: &Paragraph, resolved: &Resolved) -> bool {
        self.column.cell.is_none()
            && self.story.is_none()
            && super::decisions::lone_page_break_drops_borders(&self.context.quirks)
            && self.holds_lone_page_break(paragraph, resolved)
    }

    /// Whether a paragraph holds one page break in a run that is not hidden, and nothing else
    /// that shows.
    fn holds_lone_page_break(&self, paragraph: &Paragraph, resolved: &Resolved) -> bool {
        let mut breaks = 0usize;
        let mut shown = paragraph
            .runs
            .iter()
            .filter(|run| !self.run_hidden(run, resolved))
            .flat_map(|run| &run.content);
        let others_show_nothing = shown.all(|content| {
            let is_break = matches!(content, Content::PageBreak);
            breaks += usize::from(is_break);
            is_break || shows_nothing(content, false)
        });
        others_show_nothing && breaks == 1
    }

    /// Whether a paragraph starts its box after the line of its leading page break
    /// ([`super::decisions::box_after_leading_break`]): it lies in the body, and the first
    /// content that shows in its runs that are not hidden is a page break, with more that shows
    /// after it.
    fn starts_box_after_break(&self, paragraph: &Paragraph, resolved: &Resolved) -> bool {
        self.column.cell.is_none()
            && self.story.is_none()
            && super::decisions::box_after_leading_break(&self.context.quirks)
            && self.leads_with_page_break(paragraph, resolved)
    }

    /// Whether the first content that shows in the runs of a paragraph that are not hidden is
    /// a page break, and more content shows after it.
    fn leads_with_page_break(&self, paragraph: &Paragraph, resolved: &Resolved) -> bool {
        let mut shown = paragraph
            .runs
            .iter()
            .filter(|run| !self.run_hidden(run, resolved))
            .flat_map(|run| &run.content)
            .filter(|content| !shows_nothing(content, false));
        matches!(shown.next(), Some(Content::PageBreak)) && shown.next().is_some()
    }

    /// The border keys of the paragraphs next to the paragraph at `index` that make its border
    /// group. A lone page break after it that draws none of its border lines ends the group
    /// ([`Self::drops_lone_break_borders`]), and so does a paragraph after it that starts its
    /// box after the line of its leading page break ([`Self::starts_box_after_break`]); the
    /// paragraph after either goes on with the group of that paragraph's borders.
    fn group_of(&self, paragraphs: &[&Paragraph], resolved: &[Resolved], index: usize) -> Group {
        let key = |i: usize| {
            resolved
                .get(i)
                .filter(|r| !r.props.flags().continuous_end)
                .and_then(|r| BorderKey::of(&r.props))
        };
        let break_next = paragraphs
            .get(index + 1)
            .zip(resolved.get(index + 1))
            .is_some_and(|(next, r)| {
                self.drops_lone_break_borders(next, r) || self.starts_box_after_break(next, r)
            });
        Group {
            previous: index.checked_sub(1).and_then(key),
            next: key(index + 1).filter(|_| !break_next),
        }
    }

    /// Whether the paragraph at `index` takes no room: an empty paragraph whose paragraph
    /// mark is hidden, but for the last paragraph of a table cell, whose mark ends the cell, a
    /// run-on lead, which lays out with the paragraph after it, and a paragraph that joins the
    /// one before it without a line. `rest` holds the blocks after the paragraphs.
    fn takes_no_room(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        index: usize,
        rest: Rest<'_>,
    ) -> bool {
        let cell_end =
            self.column.cell.is_some() && rest.table().is_none() && index + 1 == paragraphs.len();
        let hidden = !cell_end
            && paragraphs
                .get(index)
                .zip(resolved.get(index))
                .is_some_and(|(paragraph, r)| self.shows_nothing(paragraph, r));
        let lead = resolved.get(index).is_some_and(Resolved::runs_on);
        hidden || lead || self.join_without_line(paragraphs, resolved, index)
    }

    /// Gives the paragraph that shows something after a run of paragraphs that show nothing and
    /// whose marks are hidden the border lines of the run's first paragraph, in place of its
    /// own, when it has a border or a fill of its own and the target and the mode join them
    /// so ([`super::decisions::joins_hidden_mark_borders`]). The run's paragraphs then have no
    /// borders, so that the joined paragraph starts its own group of borders. Its fill stays
    /// its own.
    fn join_hidden_mark_borders(&self, paragraphs: &[&Paragraph], resolved: &mut [Resolved]) {
        if !super::decisions::joins_hidden_mark_borders(
            &self.context.quirks,
            self.settings.mode_rules,
        ) {
            return;
        }
        let hidden: Vec<bool> = paragraphs
            .iter()
            .zip(resolved.iter())
            .map(|(paragraph, r)| self.shows_nothing(paragraph, r))
            .collect();
        let mut run_start = None;
        for (index, &shows_nothing) in hidden.iter().enumerate() {
            if shows_nothing {
                run_start.get_or_insert(index);
                continue;
            }
            let Some(first) = run_start.take() else {
                continue;
            };
            if !resolved.get(index).is_some_and(|r| decorated(&r.props)) {
                continue;
            }
            let lines = resolved.get(first).and_then(|r| r.props.borders());
            for paragraph in resolved.get_mut(first..index).into_iter().flatten() {
                Rc::make_mut(&mut paragraph.props).drop_borders();
            }
            if let Some(joined) = resolved.get_mut(index) {
                Rc::make_mut(&mut joined.props).borders = lines.map(Box::new);
            }
        }
    }

    /// Whether a paragraph has a hidden paragraph mark, shows nothing, and does not lie in a
    /// frame. Such paragraphs collapse between a visible hidden-mark lead and the paragraph it
    /// joins or runs on into.
    fn is_empty_hidden_mark(&self, paragraph: &Paragraph, resolved: &Resolved) -> bool {
        self.mark_hidden(resolved)
            && self.runs_show_nothing(paragraph, resolved, false)
            && resolved.props.frame.is_none()
    }

    /// Joins the paragraph at `index` to the nearest non-empty paragraph before it (skipping
    /// intermediate empty paragraphs whose marks are hidden), when that one shows something and
    /// its mark is hidden, and this one shows nothing but spaces and its mark, has no list label
    /// and ends no section. The join adds no line, and the joined paragraph ends with this
    /// paragraph's mark, so that its space after follows. Gives whether it joined them.
    fn join_without_line(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        index: usize,
    ) -> bool {
        let Some((paragraph, props)) = paragraph_at(paragraphs, resolved, index) else {
            return false;
        };
        let mut prev_index = index;
        let (before, before_resolved) = loop {
            let Some(prev) = prev_index.checked_sub(1) else {
                return false;
            };
            let Some((p, r)) = paragraph_at(paragraphs, resolved, prev) else {
                return false;
            };
            if self.is_empty_hidden_mark(p, r) {
                prev_index = prev;
                continue;
            }
            break (p, r);
        };
        let joins = self.mark_hidden(before_resolved)
            && !self.runs_show_nothing(before, before_resolved, false)
            && list_of(&props.props).is_none()
            && !props.props.flags().section_end
            && self.runs_show_nothing(paragraph, props, true);
        if joins && self.previous.is_some() {
            self.previous = Some(Previous::of(&props.props));
        }
        joins
    }
}

/// The paragraph at `index` of `paragraphs`, with its entry of `resolved`.
fn paragraph_at<'a>(
    paragraphs: &[&'a Paragraph],
    resolved: &'a [Resolved],
    index: usize,
) -> Option<(&'a Paragraph, &'a Resolved)> {
    paragraphs.get(index).copied().zip(resolved.get(index))
}

/// The color of a shaded paragraph's fill. A white fill is a fill like any other: it covers
/// the drawings behind the text under it.
fn paragraph_fill(props: &ParaProps) -> Option<Rgb> {
    props.shading.and_then(Color::rgb)
}

/// Whether a paragraph has a border line of its own on some side, or a fill.
fn decorated(props: &ParaProps) -> bool {
    let lined = props.borders().is_some_and(|b| {
        [b.top, b.bottom, b.left, b.right]
            .iter()
            .flatten()
            .any(|line| !line.is_none())
    });
    lined || paragraph_fill(props).is_some()
}

/// Whether a line starts after a clearing line break.
fn clears(line: &Line) -> bool {
    line.placed.first().is_some_and(|p| p.piece == Piece::Clear)
}

/// The line spacing of a paragraph with the properties `props`: single spacing when it sets
/// none.
fn line_spacing(props: &ParaProps) -> LineSpacing {
    props.line.unwrap_or(LineSpacing::Auto(LINE))
}

/// The side of a paragraph's text on which a border line lies from the rounded text edge
/// ([`Layout::text_edge_room`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextEdgeSide {
    /// Above the first line, below a top border, with the room of the paragraph's bottom
    /// border that the line's box holds below its text: on a first line that is also the
    /// paragraph's last under `BorderSpace::Held`, and 0 elsewhere.
    Top(Length),
    /// Below the last line, above a bottom border, with the part of the line below its text
    /// that the room takes: what multiple spacing above single spacing adds to the line under
    /// `MultipleBottomBorder::FromTextEdge`, and 0 elsewhere.
    Bottom(Length),
}

/// The list instance of a list paragraph, none when its list reference removes its list.
fn list_of(props: &ParaProps) -> Option<NonZeroU32> {
    props.numbering.and_then(ListRef::id)
}

/// The borders and outer horizontal indents that identify a paragraph's border group.
/// Consecutive paragraphs with equal keys form one group that shares a top line and a bottom
/// line; differing outer indents split the group.
#[derive(Clone, Copy, PartialEq, Eq)]
struct BorderKey {
    borders: Borders,
    left: Length,
    right: Length,
}

impl BorderKey {
    fn of(props: &ParaProps) -> Option<Self> {
        let borders = props.borders()?;
        let (left, right) = outer_indents(props);
        Some(Self {
            borders,
            left,
            right,
        })
    }
}

/// The borders of a paragraph, if any, and its outer left and right indents
/// ([`outer_indents`]): consecutive paragraphs with equal ones make one border group, and the
/// fills of two shaded paragraphs, one right after the other, meet only when theirs are equal
/// ([`super::decisions::next_fill_reach`]).
fn border_group(props: &ParaProps) -> (Option<Borders>, (Length, Length)) {
    (props.borders(), outer_indents(props))
}

/// The outer left and right indents of a paragraph's border and shading box from the column's
/// edges: a hanging first line moves its side out by the hanging distance, while a positive
/// first-line indent leaves the box at the paragraph's side indents.
fn outer_indents(props: &ParaProps) -> (Length, Length) {
    let first = props.indent_first.unwrap_or(Length::ZERO).min(Length::ZERO);
    let (left_side, right_side, first_right) = props.side_indents();
    let (first_left, first_right) = if first_right {
        (Length::ZERO, first)
    } else {
        (first, Length::ZERO)
    };
    (left_side + first_left, right_side + first_right)
}

/// The border keys of the neighboring paragraphs. Paragraphs with equal borders and equal outer
/// horizontal indents form a group that shares one top line and one bottom line.
#[derive(Clone, Copy)]
struct Group {
    previous: Option<BorderKey>,
    next: Option<BorderKey>,
}

impl Group {
    /// Where the side lines of a paragraph start: at its top line, which is at `now`, when it
    /// starts its group, and else at its `start`, so that they run through the space between
    /// the paragraphs of the group.
    fn sides_top(&self, props: &ParaProps, (start, now): (Length, Length)) -> Length {
        if self.previous == BorderKey::of(props) {
            start
        } else {
            now
        }
    }

    /// Whether the side lines of a paragraph with `props` that draws no line on the side of its
    /// box towards the paragraph `neighbor`, the one before or after it, run through its own
    /// space there, on a target whose side lines take that space
    /// ([`super::decisions::box_sides_take_spacing`]): not those of a shaded paragraph, except
    /// towards a paragraph of the same box.
    fn sides_take_space(neighbor: Option<&BorderKey>, props: &ParaProps) -> bool {
        paragraph_fill(props).is_none() || neighbor == BorderKey::of(props).as_ref()
    }

    /// The line between this paragraph and the one before it that a paragraph with `props`
    /// draws: the side between the paragraphs of its borders, when it does not start its group.
    /// A target that does not draw that side has dropped it from the borders.
    fn between(&self, props: &ParaProps) -> Option<Border> {
        let key = BorderKey::of(props);
        key.and_then(|k| k.borders.between)
            .filter(|_| self.previous == key)
    }

    /// The top and the bottom border line that a paragraph with `props` draws: its top line
    /// when it starts its group, and its bottom line when it ends it.
    fn lines(&self, props: &ParaProps) -> (Option<Border>, Option<Border>) {
        let key = BorderKey::of(props);
        let top = key
            .and_then(|k| k.borders.top)
            .filter(|_| self.previous != key);
        let bottom = key
            .and_then(|k| k.borders.bottom)
            .filter(|_| self.next != key);
        (top, bottom)
    }
}

/// The box of a paragraph that starts on the line after the line of its leading page break, at
/// the top of the page that the break begins ([`super::decisions::box_after_leading_break`]).
#[derive(Clone, Debug)]
struct BoxAfterBreak {
    /// The top line above the paragraph's first line, when that line comes after the line of
    /// the first break.
    top: Option<Border>,
    /// The index of the paragraph's first line among its lines, after the leading page breaks
    /// that the compatibility mode puts before it, whether a line stands there or not.
    first: usize,
    /// The paragraph's properties without its borders, with which the line of the break lays
    /// out its shading.
    plain: ParaProps,
}

/// Where the side lines and the shading of the part of a paragraph being laid out start, and
/// whether its part frame is open ([`Layout::open_part_frame`]).
#[derive(Clone, Copy, Debug)]
struct BoxFrom {
    /// Where the side lines start.
    sides: SidesFrom,
    /// Where the shading starts.
    fill: FillFrom,
    /// Whether the part frame is open.
    framed: bool,
    /// Where the fill of the paragraph before ends at the line between the two paragraphs, when
    /// the shading starts below that line: the line's top edge as drawn, and in a table cell, a
    /// frame or a text box the end of the space after of the paragraph before.
    line_between: Option<Length>,
    /// Whether the side lines run through the paragraph's space after where it draws no bottom
    /// line ([`Group::sides_take_space`]).
    takes_space: bool,
    /// The part of a cell of a row that splits in which the box started
    /// ([`Layout::part_step`]). In a later part, the side lines start at the top of that part.
    part: Option<usize>,
}

/// Whether a paragraph starts a page with `w:pageBreakBefore`, so that a chain of kept blocks
/// before it ends there.
pub(super) fn starts_page(r: &Resolved) -> bool {
    r.props.flags().page_break_before
}

/// Whether a paragraph is kept with the next one (`w:keepNext`).
fn kept(r: &Resolved) -> bool {
    r.props.flags().keep_next
}

/// Whether the kept paragraph `r` of `lines` lines may split at the page's foot: without
/// `w:keepLines`, with at least two lines, and under widow control with enough lines to leave
/// two on each page. It splits there when its lines run past the foot, and from Word 2013 on
/// also when they all fit (`KEPT_SPLIT_MODE`).
fn splits_kept(r: &Resolved, lines: usize) -> bool {
    let flags = r.props.flags();
    let least = if flags.widow_control {
        2 * WIDOW_LINES
    } else {
        2
    };
    flags.keep_next && !flags.keep_lines && !flags.section_end && lines >= least
}

/// The lines of a kept paragraph that splits that go to the next page with the paragraph after
/// it: its last line, and the line before it under widow control.
fn kept_tail_lines(r: &Resolved) -> usize {
    if r.props.flags().widow_control {
        WIDOW_LINES
    } else {
        1
    }
}

/// The number of its `lines` lines that a paragraph needs on the page of the chain of kept
/// paragraphs before it. The paragraph after the chain needs the lines that orphan control
/// keeps together. A paragraph of three lines cannot split under widow control, and one with
/// `w:keepLines` cannot split at all. The empty paragraph that ends a section before a new
/// page stays on its page anyway, as does one that the reader marks to stay before a continuous
/// section, so the chain needs no room for it. A kept paragraph that
/// `splits` needs only the lines of a paragraph that is not kept.
fn needed_lines(r: &Resolved, lines: usize, splits: bool) -> usize {
    let flags = r.props.flags();
    let whole = (flags.keep_next && !splits) || flags.keep_lines;
    if flags.stays_at_foot() {
        0
    } else if whole {
        lines
    } else if flags.widow_control {
        // A paragraph too short to leave enough lines on both pages moves as a whole.
        if lines < 2 * WIDOW_LINES {
            lines
        } else {
            WIDOW_LINES
        }
    } else {
        1
    }
}

/// The relative line offset before which widow/orphan control or `w:keepLines` breaks when
/// `first_break` (`> 0`) of `count` remaining lines fit in the current column or page.
fn widow_break_offset(first_break: usize, count: usize, whole: bool) -> Option<usize> {
    if whole || first_break == 1 {
        Some(0)
    } else if first_break + 1 == count {
        // Moving one more line down must not leave the first line alone.
        let moved = count.saturating_sub(WIDOW_LINES);
        Some(if moved < WIDOW_LINES { 0 } else { moved })
    } else {
        None
    }
}

/// The widow break of a paragraph that is being placed.
#[derive(Clone, Copy)]
struct WidowBreak {
    /// The line before which widow control or `w:keepLines` breaks the page, if any.
    line: Option<usize>,
    /// The part of a split cell where the forecast found the break. Widow control finds its
    /// break for the part where the paragraph starts, from a forecast that does not see wraps;
    /// when a line goes on to the next part before the break, the break no longer applies.
    cell_part: Option<usize>,
    /// The column of the page that holds the paragraph's last placed line, and the first of
    /// the paragraph's lines there.
    column: ((usize, usize), usize),
    /// The column of the page where `line` was most recently forecast.
    forecast_column: (usize, usize),
    /// Whether the paragraph's lone last line overflowed out of an empty-page column and must
    /// skip remaining non-empty-page columns until a fresh page starts.
    overflow_widow: bool,
    /// Whether the break was forecast again after a drawing broke the lines again
    /// ([`Layout::wrap_and_forecast`]). Such a break applies once its line has met the drawings
    /// of its place: a line that goes below a drawing breaks again at the whole width there,
    /// and the forecast from it can find that the paragraph fits.
    after_wraps: bool,
    /// Whether a `w:keepLines` paragraph in compatibility modes below 15 has already checked
    /// for wraps starting inside its vertical span.
    aligned_keep_wrap: bool,
    /// Cached [`Line::first_index`] for the paragraph's current `lines`, refreshed whenever
    /// `lines` is re-broken or trimmed.
    first_line: usize,
}

impl WidowBreak {
    /// Notes that the line `index` stands in the column `here`, which a new column or page
    /// starts with it.
    fn placed(&mut self, here: (usize, usize), index: usize) {
        if here != self.column.0 {
            self.column = (here, index);
        }
        self.overflow_widow = false;
    }

    /// Trims any rebroken trailing empty/page-break line and refreshes `first_line` when `lines`
    /// changed (or `rebroken` is already known).
    fn sync_end(
        &mut self,
        lines: &mut Vec<Line>,
        narrow: &mut Narrowed,
        frame: &Frame,
        (end_trim, rebroken): ((bool, bool), bool),
    ) {
        if trim_rebroken_end(lines, narrow, end_trim) || rebroken {
            self.first_line = Line::first_index(lines, frame.breaking.leading_breaks);
        }
    }

    /// Whether the page breaks before the line `index`, in the part `part` of a split cell,
    /// at the check before the line meets the drawings of its place or, with `after_wraps`,
    /// at the check after it.
    fn breaks_before(&self, index: usize, part: Option<usize>, after_wraps: bool) -> bool {
        self.line == Some(index) && self.cell_part == part && self.after_wraps == after_wraps
    }
}

/// The line of a paragraph that is about to be placed, with its start and width from the
/// column edge when no drawing narrows it, and the part of that start that it keeps past the
/// wrap edge of a drawing on its left ([`kept_past_wrap_edge`]).
#[derive(Clone, Copy)]
struct Wrap {
    index: usize,
    first: bool,
    normal: (Length, Length),
    kept: Length,
}

impl Wrap {
    /// Line `index` of a paragraph in its frame `frame`, on a page whose column is `width`
    /// wide: `first` says whether it is the paragraph's first line, `bidi` whether the
    /// paragraph runs from right to left, and `keeps_hanging_first_start` whether compatibility
    /// modes below 15 keep `first_start` on a hanging-indent first line beside a left drawing.
    fn of(
        frame: &Frame,
        (index, first): (usize, bool),
        width: Length,
        bidi: bool,
        keeps_hanging_first_start: bool,
    ) -> Self {
        let normal = frame.on_page(first, width, bidi);
        let kept = kept_past_wrap_edge(frame, first, bidi, normal.0, keeps_hanging_first_start);
        Self {
            index,
            first,
            normal,
            kept,
        }
    }
}

/// Whether a resolved paragraph in a lazy recorded chunk may inspect or group with paragraphs
/// beyond the immediately following one (`index + 1` is always resolved via `min_end = index + 2`).
fn resolved_needs_lookahead(resolved: &Resolved) -> bool {
    let props = &resolved.props;
    props.flags().keep_next || props.frame.is_some()
}

/// Resumable state for stepping through one contiguous chunk of paragraphs.
pub(super) struct ParagraphChunkState {
    resolved: Vec<Resolved>,
    /// The run-on paragraphs of the chunk by their index, which layout reads in place of the
    /// paragraphs there.
    joined: Vec<(usize, Paragraph)>,
    run_start: Option<(crate::numbering::Numbering, super::TableChain)>,
    /// The numbering from before each paragraph's resolve, by the paragraph's index, which only
    /// a recorded chunk keeps ([`Layout::begin_recorded_paragraph_chunk`]). The resolve of the
    /// chunk counts the list items of all its paragraphs before the first is placed, so a
    /// checkpoint at a paragraph of the chunk takes the counters from before that paragraph.
    numbering_before: Vec<crate::numbering::Numbering>,
    after_kept_row: bool,
    framed_until: usize,
    with_frame: bool,
    lazy: bool,
    pub(super) index: usize,
}

impl ParagraphChunkState {
    /// The numbering from before the resolve of the chunk's paragraph `index`, which a recorded
    /// chunk keeps.
    pub(super) fn numbering_before(&self, index: usize) -> Option<&crate::numbering::Numbering> {
        self.numbering_before.get(index)
    }

    /// The numbering immediately after resolving paragraph `index`.
    pub(super) fn numbering_after<'a>(
        &'a self,
        index: usize,
        fallback: &'a crate::numbering::Numbering,
    ) -> &'a crate::numbering::Numbering {
        self.numbering_before.get(index + 1).unwrap_or(fallback)
    }

    /// Resolved properties and list label of paragraph `index`, if already resolved.
    pub(super) fn resolved_at(&self, index: usize) -> Option<&Resolved> {
        self.resolved.get(index)
    }

    /// Whether paragraph `index` is part of a run-on hidden-mark join.
    pub(super) fn is_joined(&self, index: usize) -> bool {
        self.joined.iter().any(|(at, _)| *at == index)
    }

    /// Whether the chunk's paragraph `index` has a list label, which the list items before it
    /// number.
    pub(super) fn has_label(&self, index: usize) -> bool {
        self.resolved
            .get(index)
            .is_some_and(|resolved| resolved.label.is_some())
    }
}

impl Layout<'_> {
    /// Applies vertical HTML `w:div` margins (`w:marTop` on div entry, `w:marBottom` on div exit)
    /// across a contiguous paragraph slice, collapsing them with each paragraph's own spacing.
    pub(super) fn apply_div_vertical_margins(&self, resolved: &mut [Resolved]) {
        if !resolved.iter().any(|r| r.props.div.is_some()) {
            return;
        }
        let divs: Vec<Option<i64>> = resolved
            .iter()
            .map(|r| r.props.div.as_ref().map(|d| d.value))
            .collect();
        for (index, item) in resolved.iter_mut().enumerate() {
            let Some(cur) = divs.get(index).copied().flatten() else {
                continue;
            };
            let prev = index
                .checked_sub(1)
                .and_then(|i| divs.get(i).copied().flatten());
            let next = divs.get(index + 1).copied().flatten();
            let top = self.context.html_divs.entered_top(prev, cur);
            if top > Length::ZERO && top >= item.props.space_before() {
                let props = Rc::make_mut(&mut item.props);
                props.before = Some(top);
                props.before_auto = Some(false);
            }
            let bottom = self.context.html_divs.exited_bottom(cur, next);
            if bottom > Length::ZERO && bottom >= item.props.space_after() {
                let props = Rc::make_mut(&mut item.props);
                props.after = Some(bottom);
                props.after_auto = Some(false);
            }
        }
    }

    /// Prepares a contiguous paragraph chunk for incremental stepping via [`Self::flow_step`].
    pub(super) fn begin_paragraph_chunk(
        &mut self,
        paragraphs: &[&Paragraph],
        first: usize,
    ) -> ParagraphChunkState {
        self.begin_chunk(paragraphs, first, false)
    }

    /// Prepares a chunk as [`Self::begin_paragraph_chunk`] does, and keeps the numbering from
    /// before each paragraph's resolve for the checkpoints of a recording layout.
    pub(super) fn begin_recorded_paragraph_chunk(
        &mut self,
        paragraphs: &[&Paragraph],
        first: usize,
    ) -> ParagraphChunkState {
        self.begin_chunk(paragraphs, first, true)
    }

    /// Prepares a chunk for recorded reflow, resolving paragraphs lazily on demand when no
    /// footnote stories, `STYLEREF` headers, or page-mark trials can observe ahead-of-cursor list
    /// counters. Falls back to eager resolution for all other chunks.
    pub(super) fn begin_lazy_recorded_paragraph_chunk(
        &mut self,
        paragraphs: &[&Paragraph],
        first: usize,
    ) -> ParagraphChunkState {
        let can_defer = self.context.notes.by_id.is_empty()
            && self.context.earlier.header_styles.0.is_none()
            && !self.keeps_page_marks();
        if !can_defer {
            return self.begin_recorded_paragraph_chunk(paragraphs, first);
        }
        let after_kept_row = std::mem::take(&mut self.table_chain) == super::TableChain::GoesOn;
        ParagraphChunkState {
            resolved: Vec::new(),
            joined: Vec::new(),
            run_start: None,
            numbering_before: Vec::new(),
            after_kept_row,
            framed_until: 0,
            with_frame: false,
            lazy: true,
            index: first,
        }
    }

    /// Ensures `state.resolved` and `state.numbering_before` cover paragraph `index` and any
    /// immediately chaining lookahead neighbors needed by `flow_step`.
    pub(super) fn ensure_chunk_resolved(
        &mut self,
        state: &mut ParagraphChunkState,
        paragraphs: &[&Paragraph],
        index: usize,
    ) {
        if !state.lazy {
            return;
        }
        let min_end = (index + 2).min(paragraphs.len());
        while state.resolved.len() < paragraphs.len() {
            let need_more = state.resolved.len() < min_end
                || state.resolved.last().is_some_and(resolved_needs_lookahead);
            if !need_more {
                break;
            }
            let next_idx = state.resolved.len();
            let Some(&paragraph) = paragraphs.get(next_idx) else {
                break;
            };
            state.numbering_before.push(self.numbering.clone());
            let resolved = self.resolve(paragraph);
            let needs_eager = resolved.props.div.is_some()
                || self.mark_hidden(&resolved)
                || resolved.props.flags().continuous_end;
            state.resolved.push(resolved);
            if needs_eager {
                self.finish_eager_chunk_resolve(state, paragraphs);
                return;
            }
        }
    }

    fn finish_eager_chunk_resolve(
        &mut self,
        state: &mut ParagraphChunkState,
        paragraphs: &[&Paragraph],
    ) {
        let already = state.resolved.len();
        for &paragraph in paragraphs.get(already..).unwrap_or_default() {
            state.numbering_before.push(self.numbering.clone());
            state.resolved.push(self.resolve(paragraph));
        }
        self.apply_div_vertical_margins(&mut state.resolved);
        self.join_hidden_mark_borders(paragraphs, &mut state.resolved);
        state.joined = self.join_run_ons(paragraphs, &mut state.resolved);
        state.lazy = false;
    }

    fn begin_chunk(
        &mut self,
        paragraphs: &[&Paragraph],
        first: usize,
        keep_numbering: bool,
    ) -> ParagraphChunkState {
        // Capture numbering and keep-chain state before `resolve` mutates list counters and
        // before `table_chain` is taken, matching synchronous `flow` rewind semantics.
        let run_start = self
            .keeps_page_marks()
            .then(|| (self.numbering.clone(), self.table_chain));
        let mut numbering_before = Vec::new();
        let mut resolved = Vec::with_capacity(paragraphs.len());
        for paragraph in paragraphs {
            if keep_numbering {
                numbering_before.push(self.numbering.clone());
            }
            resolved.push(self.resolve(paragraph));
        }
        self.apply_div_vertical_margins(&mut resolved);
        self.join_hidden_mark_borders(paragraphs, &mut resolved);
        let joined = self.join_run_ons(paragraphs, &mut resolved);
        let after_kept_row = std::mem::take(&mut self.table_chain) == super::TableChain::GoesOn;
        ParagraphChunkState {
            resolved,
            joined,
            run_start,
            numbering_before,
            after_kept_row,
            framed_until: 0,
            with_frame: false,
            lazy: false,
            index: first,
        }
    }

    /// Advances `state` through `paragraphs`, stopping early when `stop_pages` is reached or
    /// `max_paragraphs` paragraphs have been processed. Returns `true` when the chunk is finished
    /// and the number of paragraphs processed.
    pub(super) fn flow_step(
        &mut self,
        paragraphs: &[&Paragraph],
        rest: Rest<'_>,
        state: &mut ParagraphChunkState,
        stop_pages: Option<usize>,
        max_paragraphs: usize,
    ) -> (bool, usize) {
        if paragraphs.is_empty() {
            return (true, 0);
        }
        // Layout reads each run-on paragraph in place of the paragraph that ends it.
        let joined = std::mem::take(&mut state.joined);
        let with_joined: Vec<&Paragraph>;
        let paragraphs = if joined.is_empty() {
            paragraphs
        } else {
            with_joined = paragraphs
                .iter()
                .enumerate()
                .map(|(index, &paragraph)| {
                    joined
                        .iter()
                        .find(|(at, _)| *at == index)
                        .map_or(paragraph, |(_, run_on)| run_on)
                })
                .collect();
            &with_joined
        };
        let done = self.flow_paragraphs(paragraphs, rest, state, (stop_pages, max_paragraphs));
        state.joined = joined;
        done
    }

    /// Advances `state` through `paragraphs` as [`Self::flow_step`] does, after the run-on
    /// paragraphs took the places of the paragraphs that end them.
    fn flow_paragraphs(
        &mut self,
        paragraphs: &[&Paragraph],
        rest: Rest<'_>,
        state: &mut ParagraphChunkState,
        (stop_pages, max_paragraphs): (Option<usize>, usize),
    ) -> (bool, usize) {
        let mut processed = 0usize;
        while state.index < paragraphs.len() {
            let index = state.index;
            state.index += 1;
            if index < state.framed_until {
                continue;
            }
            if !self.flow_one_paragraph(paragraphs, rest, state, index) {
                continue;
            }
            processed += 1;
            let hit_limit = stop_pages.is_some_and(|n| self.output.pages.len() >= n)
                || processed >= max_paragraphs;
            if hit_limit {
                return (state.index >= paragraphs.len(), processed);
            }
        }
        (true, processed)
    }

    fn flow_one_paragraph(
        &mut self,
        paragraphs: &[&Paragraph],
        rest: Rest<'_>,
        state: &mut ParagraphChunkState,
        index: usize,
    ) -> bool {
        let Some(&paragraph) = paragraphs.get(index) else {
            return false;
        };
        self.note_paragraph_start(
            index,
            state.run_start.as_ref().filter(|_| !state.with_frame),
        );
        let group = self.group_of(paragraphs, &state.resolved, index);
        if self.takes_no_room(paragraphs, &state.resolved, index, rest) {
            self.clear_active_paragraph_mark();
            return false;
        }
        if let Some((end, moved)) = self.frame_at(paragraphs, &state.resolved, index, rest) {
            self.clear_active_paragraph_mark();
            state.framed_until = end;
            state.with_frame = moved;
            return true;
        }
        self.place_body_paragraph(paragraphs, rest, state, index, paragraph, &group);
        self.clear_active_paragraph_mark();
        true
    }

    fn place_body_paragraph(
        &mut self,
        paragraphs: &[&Paragraph],
        rest: Rest<'_>,
        state: &mut ParagraphChunkState,
        index: usize,
        paragraph: &Paragraph,
        group: &Group,
    ) {
        let with_frame = std::mem::take(&mut state.with_frame);
        let Some(resolved_paragraph) = state.resolved.get(index) else {
            return;
        };
        self.page_start(paragraph, resolved_paragraph, with_frame);
        self.note_moved_paragraph_start(false, None);
        let chained = index
            .checked_sub(1)
            .and_then(|before| state.resolved.get(before))
            .map_or(state.after_kept_row, kept);
        let drawings_top =
            self.y + gap_parts(self.previous.as_ref(), &resolved_paragraph.props).after;
        let floating_pushes = !self.page_has_no_line()
            && self.floating_overflows_page(paragraph, resolved_paragraph, None, drawings_top);
        if self.column.cell.is_none()
            && (self.keep_breaks(paragraphs, &state.resolved, (index, chained), rest)
                || floating_pushes)
        {
            self.next_column();
            self.previous = None;
            let stays = self
                .section_previous
                .as_ref()
                .is_some_and(|p| p.next_space == NewPageSpace::Stays);
            self.note_moved_paragraph_start(!stays, None);
            if !stays {
                self.advance_space(-resolved_paragraph.props.space_before());
            }
        }
        let previous = Previous::of(&resolved_paragraph.props);
        self.following_after = state.resolved.get(index + 1).map(|next| {
            if drops_after(&previous, &next.props) {
                Length::ZERO
            } else {
                previous.after
            }
        });
        self.kept_tail = self.kept_tail(paragraphs, &state.resolved, index, rest);
        self.before_frame_band((paragraphs, &state.resolved), index, |layout| {
            layout.paragraph(paragraph, resolved_paragraph, group);
        });
        self.following_after = None;
        self.kept_tail = None;
        let last = index + 1 == paragraphs.len();
        self.end_header_or_footer(paragraph, resolved_paragraph, (last, rest));
    }

    /// Ends a header or a footer at its last paragraph, `paragraph`, laid out just now: the
    /// last of its run of paragraphs when `last`, with no block in `rest` after it. When it
    /// shows something and its mark is hidden, no paragraph comes after it to join, and on a
    /// target that drops its space after the story ends at its last line, as when it joins an
    /// empty paragraph without space after.
    fn end_header_or_footer(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
        (last, rest): (bool, Rest<'_>),
    ) {
        let header_or_footer = matches!(
            self.story.as_ref().map(|story| &story.kind),
            Some(StoryKind::Header { .. } | StoryKind::Footer { .. })
        );
        if last
            && rest.is_end()
            && header_or_footer
            && self.column.cell.is_none()
            && self.mark_hidden(resolved)
            && !self.runs_show_nothing(paragraph, resolved, false)
            && let Some(previous) =
                super::decisions::dropped_end_space(&self.context.quirks, self.previous.as_mut())
                    .flatten()
        {
            previous.after = Length::ZERO;
            previous.after_auto = false;
        }
    }

    /// Whether a paragraph that is kept with the next one must start a new page, because
    /// the chain of kept blocks that it starts and the first lines of the paragraph after
    /// them, or the start of the table after them, do not fit on this page. Only the first
    /// block of a chain tests it: with `chained`, the paragraph goes on a chain that the
    /// blocks before it started, and it goes where they leave it. So a chain that does not
    /// fit even at the top of a page fills the page and breaks at its foot.
    fn keep_breaks(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        (index, chained): (usize, bool),
        rest: Rest<'_>,
    ) -> bool {
        if chained || self.page_has_no_line() || !resolved.get(index).is_some_and(kept) {
            return false;
        }
        self.chain_breaks(paragraphs, resolved, index, rest)
    }

    /// The last lines of the paragraph at `index` that go to the next page with the paragraph
    /// after it: a kept paragraph that splits leaves them there when the blocks after it do not
    /// fit below its last line. Whether its own lines fit, widow control decides.
    fn kept_tail(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        index: usize,
        rest: Rest<'_>,
    ) -> Option<usize> {
        let (paragraph, r) = paragraphs.get(index).zip(resolved.get(index))?;
        let mode_splits = self.settings.mode_rules.splits_kept_paragraphs();
        if self.column.cell.is_some() || !mode_splits || !kept(r) {
            return None;
        }
        let lines = self.prepare(paragraph, r).0.len();
        if !splits_kept(r, lines) {
            return None;
        }
        self.chain_breaks_from(paragraphs, resolved, (index, true), rest)
            .then(|| kept_tail_lines(r))
    }

    /// Whether the paragraph at `index`, the chain of kept paragraphs that it starts, and the
    /// first lines of the paragraph after them or the start of the table after them, do not
    /// fit on this page. A paragraph with `w:pageBreakBefore` starts a page anyway, so the
    /// chain ends before it and needs no room for it.
    ///
    /// A paragraph in a frame takes no room in the flow, so it takes none in the chain. A frame
    /// that hangs on the text must fit on the page as a whole. From Word 2013 on, a drop cap
    /// is no link of the chain, which goes on to the paragraph after it. At every other frame
    /// the chain ends, whether or not the frame's paragraph is kept with the next one.
    pub(super) fn chain_breaks(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        index: usize,
        rest: Rest<'_>,
    ) -> bool {
        self.chain_breaks_from(paragraphs, resolved, (index, false), rest)
    }

    /// As [`Self::chain_breaks`], where the paragraph at `index` needs all its lines when
    /// `whole_first` is set, so that a kept paragraph that splits does not end the chain there.
    fn chain_breaks_from(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        (index, whole_first): (usize, bool),
        rest: Rest<'_>,
    ) -> bool {
        let bottom = self.body_end();
        let mut y = self.y;
        let mut previous = self.previous.clone();
        // The chain's first paragraph has the space above it that `space_before` gives it:
        // after a continuous section end, only the part of its space before beyond the end's
        // space after.
        let mut section = self
            .section_previous
            .clone()
            .filter(|p| p.next_space == NewPageSpace::Stays);
        let mut at = index;
        while let Some((paragraph, r)) = paragraphs.get(at).zip(resolved.get(at)) {
            // A run-on lead lays out with the paragraph after it.
            if r.runs_on() {
                at += 1;
                continue;
            }
            if at > index && starts_page(r) {
                return false;
            }
            if let Some((frame, end)) = self.frame_run(resolved, at) {
                let run = paragraphs.get(at..end).unwrap_or_default();
                let run_resolved = resolved.get(at..end).unwrap_or_default();
                let reach = self.frame_reach(run, run_resolved, frame);
                let top = y + frame_lead(previous.as_ref());
                if reach.is_some_and(|reach| top + reach > bottom) {
                    return true;
                }
                if !self.goes_with_text(frame) {
                    return false;
                }
                at = end;
                continue;
            }
            let (gap, own) = if let Some(end) = section.take() {
                let rest = gap_parts(Some(&end), &r.props).own();
                (rest, rest)
            } else {
                let parts = gap_parts(previous.as_ref(), &r.props);
                (parts.total(), parts.own())
            };
            y += gap;
            let link = (r, resolved.get(at + 1));
            let whole = whole_first && at == index;
            let Some((end, ends)) = self.link_end(paragraph, link, (y, own), (bottom, whole))
            else {
                return true;
            };
            // A page break in a kept paragraph ends the chain at the break, as a paragraph
            // with `w:pageBreakBefore` ends it before that paragraph, and a kept paragraph
            // that splits ends it after its first lines.
            if !kept(r) || ends {
                return false;
            }
            y = end;
            previous = Some(Previous::of(&r.props));
            at += 1;
        }
        // A chain that runs into a table stays with the table's first row, and goes on through
        // the table's kept rows.
        let Some((table, after)) = rest.table() else {
            return false;
        };
        let top = y + previous.map_or(Length::ZERO, |p| p.after);
        self.table_chain_breaks(table, (top, bottom), after)
    }

    /// Whether the lines that the paragraph `paragraph` needs at the foot of a page fit on this
    /// page when nothing stands before it and its space before starts at `top`: its first line,
    /// or the lines that widow control or `w:keepLines` keeps together.
    pub(super) fn first_lines_fit(
        &mut self,
        paragraph: &Paragraph,
        r: &Resolved,
        top: Length,
    ) -> bool {
        let gap = gap_parts(None, &r.props);
        let bottom = self.body_end();
        self.link_end(
            paragraph,
            (r, None),
            (top + gap.total(), gap.own()),
            (bottom, false),
        )
        .is_some()
    }

    /// Where the lines end that the paragraph `paragraph` needs on this page as a link of a
    /// chain of kept paragraphs, when its first line starts at `y`, and whether a page break
    /// ends them, or `None` when they run past `bottom`. `next` is the paragraph after it,
    /// which can remove its space after. `space_before` is the part of the paragraph's space
    /// before that the space after of the paragraph before it does not give.
    ///
    /// A line that a drawing of the page leaves no room beside goes below the drawing, with
    /// that space before for the paragraph's first line, as in the layout. What follows a page
    /// break starts the next page, so the paragraph needs no room for it. A kept paragraph that
    /// splits needs only its first lines, and the chain ends with them, unless `whole` asks for
    /// all its lines. The flag that it gives is whether the chain ends there.
    fn link_end(
        &mut self,
        paragraph: &Paragraph,
        (r, next): (&Resolved, Option<&Resolved>),
        (mut y, mut space_before): (Length, Length),
        (bottom, whole): (Length, bool),
    ) -> Option<(Length, bool)> {
        let (lines, mark, _) = self.prepare(paragraph, r);
        if self.floating_overflows_page(paragraph, r, Some(&lines), y - space_before) {
            return None;
        }
        // A paragraph that starts with a leading page break followed by text, or an empty column
        // break, stays on the current page/column and ends the keep chain at that break, matching
        // `leave_before_line_wrap` and `line_page` so `keepNext` neither pulls a preceding kept
        // paragraph onto the next page nor overflows before executing its own break.
        if lines.first().is_some_and(|line| {
            line.starts_with_page_break(0, lines.len() == 1) || line.holds_only_column_break()
        }) {
            return Some((y, true));
        }
        let may_split = !whole && splits_kept(r, lines.len());
        let frame = self.frame(r);
        let dropped = next.is_some_and(|next| drops_after(&Previous::of(&r.props), &next.props));
        let own = if dropped {
            Length::ZERO
        } else {
            r.props.space_after()
        };
        let first = needed_lines(r, lines.len(), true);
        let needed = if whole {
            lines.len()
        } else {
            needed_lines(r, lines.len(), false)
        };
        let page_break = lines
            .iter()
            .take(needed)
            .position(|line| line.end == LineEnd::PageBreak);
        let needed = page_break.map_or(needed, |at| at + 1);
        let first_line = Line::first_index(&lines, frame.breaking.leading_breaks);
        let (bands_len, squares_len) = (self.bands.len(), self.squares.len());
        let has_own_bands =
            self.push_link_wraps(paragraph, &lines, (y - space_before, &r.props, mark));
        let check_bands = self.uses_modern_floating_layout() || has_own_bands;
        let mut outcome = None;
        let mut fit_all = true;
        for (n, line) in lines.iter().enumerate().take(needed) {
            let size = self.line_box_of(line, (mark, n + 1 == lines.len()), &r.props);
            let now = self.wrap_for(&frame, (n, n == first_line), r.props.flags().bidi);
            let after = if n + 1 == lines.len() {
                own
            } else {
                Length::ZERO
            };
            y = self.advance_forecast_wraps(y, &mut space_before, &size, after, now, check_bands);
            if y + needed_room(&size, after, self.body_notes()) > bottom {
                // In every mode, a kept paragraph whose lines run past the foot splits there
                // when its first lines fit.
                outcome = (may_split && n >= first).then_some((y, true));
                fit_all = false;
                break;
            }
            y += size.height;
            space_before = Length::ZERO;
        }
        self.bands.truncate(bands_len);
        self.squares.truncate(squares_len);
        if !fit_all {
            return outcome;
        }
        // From Word 2013 on, a kept paragraph that may split splits also when all its lines
        // fit, and its first lines end the chain.
        let splits = may_split && self.settings.mode_rules.splits_kept_paragraphs();
        Some((y, page_break.is_some() || splits))
    }

    fn push_link_wraps(
        &mut self,
        paragraph: &Paragraph,
        lines: &[Line],
        (top, props, mark): (Length, &ParaProps, Option<FaceIndex>),
    ) -> bool {
        if self.column.cell.is_some()
            || self.story.is_some()
            || self.skips_continuous_end_wrap(paragraph.id, lines, 0)
        {
            return false;
        }
        let later = self.context.earlier.later_anchors.of(paragraph.id);
        let (own_bands, own_squares) =
            self.forecast_paragraph_wraps(paragraph, (top, lines, props, mark), &later);
        let has_bands = !own_bands.is_empty();
        self.bands.extend(own_bands);
        self.squares.extend(own_squares);
        has_bands
    }

    /// The frame of the paragraph at `index` and the end of the run of paragraphs that share
    /// it, when the frame has a place of its own. A frame that lies where its text would lie,
    /// at the start of the text column, is laid out in the flow, so that a run of such frames
    /// stacks. Neighbor paragraphs with equal frame properties share one frame.
    pub(super) fn frame_run(
        &self,
        resolved: &[Resolved],
        index: usize,
    ) -> Option<(crate::props::FramePr, usize)> {
        let frame = *resolved.get(index)?.props.frame.as_deref()?;
        if !self.holds_frames() || frame.mark == FrameMark::Plain || frame.in_place() {
            return None;
        }
        let v_anchor = self.v_anchor(frame);
        let shared = resolved
            .get(index..)
            .unwrap_or_default()
            .iter()
            .take_while(|r| {
                r.props
                    .frame
                    .as_deref()
                    .is_some_and(|other| frame.same_frame(other, v_anchor, self.v_anchor(*other)))
            })
            .count();
        Some((frame, index + shared))
    }

    /// Lays out the frame of the paragraph at `index`, when it has a frame with a place of its
    /// own, and gives the end of the run of paragraphs in that frame, and whether the frame
    /// started the next page. A frame that has no room on this page, or whose text has none,
    /// starts the next page, and its text follows it there.
    fn frame_at(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        index: usize,
        rest: Rest<'_>,
    ) -> Option<(usize, bool)> {
        let (frame, end) = self.frame_run(resolved, index)?;
        let run = paragraphs.get(index..end).unwrap_or_default();
        let run_resolved = resolved.get(index..end).unwrap_or_default();
        let moved = self.frame_leaves_page(paragraphs, resolved, (index, end), rest);
        if moved {
            self.next_column();
            self.previous = None;
            self.frame_places.clear();
        }
        let place = self.held_frame_place(index);
        self.frame_paragraphs((run, run_resolved), frame, place);
        Some((end, moved))
    }

    /// The place that the paragraph before held for the frame of the paragraph at `index`.
    fn held_frame_place(&self, index: usize) -> Option<Length> {
        self.frame_places
            .iter()
            .find(|&&(at, _)| at == index)
            .map(|&(_, place)| place)
    }

    /// Whether a paragraph that starts after a page break — or the endnote separator starting
    /// the endnotes flow — drops its space before in the document's compatibility mode.
    pub(super) fn drops_leading_break_space(&self) -> bool {
        self.settings.mode_rules.drops_space_after_page_break()
    }

    /// Starts a page for a paragraph that asks for one. A paragraph with `w:pageBreakBefore`
    /// starts a page, as after a page break. So does a paragraph that the wrap of its own
    /// drawing moved off the page before. `with_frame` says that a frame took the paragraph to
    /// the next page: it starts that page without space above it, as a paragraph does that is
    /// kept with the next one.
    fn page_start(&mut self, paragraph: &Paragraph, resolved: &Resolved, with_frame: bool) {
        let break_before =
            resolved.props.flags().page_break_before || self.held_for_wrap(paragraph);
        let space_before = resolved.props.space_before();
        self.page_break_own = None;
        if break_before && self.column.cell.is_none() && !self.page_has_no_line() {
            let own = gap_parts(self.previous.as_ref(), &resolved.props).own();
            self.new_page();
            if self.drops_leading_break_space() {
                self.page_break_own = Some(own);
                // From Word 2013 on, the paragraph has no space above it there.
                self.previous = None;
                self.advance_space(-space_before);
            } else if resolved.props.flags().page_break_before
                && super::decisions::space_above_after(&self.context.quirks, space_before).is_some()
            {
                // Before it, a paragraph with a page break before it keeps the part of its
                // space before that is larger than the space after of the paragraph before
                // the break, which stays on the page before, as at the top of a section that
                // starts a new page.
                self.section_previous = self.previous.take();
            } else {
                self.previous = None;
            }
        }
        if with_frame {
            self.advance_space(-space_before);
        }
    }

    /// Whether a frame goes with the paragraph after it: a drop cap, from Word 2013 on.
    fn goes_with_text(&self, frame: crate::props::FramePr) -> bool {
        frame.drop_cap && self.settings.mode_rules.moves_drop_cap_with_text()
    }

    /// Whether the frame of the paragraphs from `start` to `end` starts the next page: a frame
    /// of the body that hangs on the text and does not fit on this page as a whole, and from
    /// Word 2013 on also a drop cap whose text, the paragraph after it, has no room on this
    /// page for the lines that it needs there.
    fn frame_leaves_page(
        &mut self,
        paragraphs: &[&Paragraph],
        resolved: &[Resolved],
        (start, end): (usize, usize),
        rest: Rest<'_>,
    ) -> bool {
        if self.column.cell.is_some() || self.story.is_some() || self.page_has_no_line() {
            return false;
        }
        let Some(&frame) = resolved.get(start).and_then(|r| r.props.frame.as_deref()) else {
            return false;
        };
        let run = paragraphs.get(start..end).unwrap_or_default();
        let run_resolved = resolved.get(start..end).unwrap_or_default();
        let Some(reach) = self.frame_reach(run, run_resolved, frame) else {
            return false;
        };
        let place = self
            .held_frame_place(start)
            .unwrap_or_else(|| self.frame_text_place());
        if place + reach > self.body_end() {
            return true;
        }
        self.goes_with_text(frame)
            && end < paragraphs.len()
            && self.chain_breaks(paragraphs, resolved, end, rest)
    }

    /// Starts the next column or page for a paragraph whose first line, of `lines`, has no
    /// room on this one below a top border that takes `room`. A paragraph with drawings
    /// (`anchors`) takes its drawings with it, and a paragraph with a top border takes the
    /// border with it: the border stands above the line on the new page and not at the foot
    /// of the old one. Where the target takes the border with the paragraph
    /// ([`super::decisions::top_moves_with_paragraph`]), a paragraph of the body with a top
    /// border leaves too when widow control or keep lines together moves all its lines to the
    /// next page ([`Self::moves_whole`]). An empty line that stays and a page break that leads
    /// the paragraph stay on their page, as they do without a border.
    fn first_leaves_page(
        &mut self,
        paragraph: &Paragraph,
        lines: &[Line],
        frame: &Frame,
        props: &ParaProps,
        mark: Option<FaceIndex>,
        (anchors, room, later): (bool, Length, &[usize]),
    ) {
        let Some(line) = lines.first() else { return };
        let last = lines.len() == 1;
        let stays = self.empty_lines() == super::EmptyLines::Stay && line.placed.is_empty();
        let held = stays || line.starts_with_page_break(0, last);
        if !anchors && (room == Length::ZERO || held) {
            return;
        }
        self.y += room;
        let leaves = self.leaves_page(line, props, (mark, 0, last))
            || (anchors
                && !held
                && self.anchor_wraps_leave_page(
                    paragraph,
                    (lines, frame, props, mark),
                    (room, later),
                ))
            || (room > Length::ZERO
                && !held
                && self.column.cell.is_none()
                && super::decisions::top_moves_with_paragraph(&self.context.quirks)
                && self.moves_whole(lines, frame, props, mark));
        self.y -= room;
        if leaves {
            self.own_space_before = self.leave_column(self.own_space_before);
        }
    }

    /// Whether existing wraps on the page together with `paragraph`'s own non-waiting wrapped
    /// drawings push `paragraph`'s first line past the body foot, so that the anchor paragraph
    /// and all of its drawings must move together to the next page before placing them.
    fn anchor_wraps_leave_page(
        &mut self,
        paragraph: &Paragraph,
        (lines, frame, props, mark): (&[Line], &Frame, &ParaProps, Option<FaceIndex>),
        (room, later): (Length, &[usize]),
    ) -> bool {
        let same_page_legacy_column =
            self.column_index + 1 < self.columns.len() && !self.uses_modern_floating_layout();
        if self.column.cell.is_none()
            && self.story.is_none()
            && !self.page_has_no_line()
            && !props.flags().section_end
            && !same_page_legacy_column
            && !self.skips_continuous_end_wrap(paragraph.id, lines, 0)
            && let Some(line) = lines.first()
        {
            let drawings_top = self.y - room - self.own_space_before;
            let (own_bands, own_squares) =
                self.forecast_paragraph_wraps(paragraph, (drawings_top, lines, props, mark), later);
            if self.bands.is_empty()
                && self.squares.is_empty()
                && own_bands.is_empty()
                && own_squares.is_empty()
            {
                return false;
            }
            let (bands_len, squares_len) = (self.bands.len(), self.squares.len());
            self.bands.extend(own_bands);
            self.squares.extend(own_squares);
            let last = lines.len() == 1;
            let size = self.line_box_of(line, (mark, last), props);
            let after = self.kept_after(props, last);
            let now = self.wrap_for(frame, (0, true), props.flags().bidi);
            let mut space_before = self.own_space_before + room;
            let wrapped_y =
                self.advance_forecast_wraps(self.y, &mut space_before, &size, after, now, true);
            self.bands.truncate(bands_len);
            self.squares.truncate(squares_len);
            if wrapped_y <= self.y {
                return false;
            }
            let saved_y = self.y;
            self.y = wrapped_y;
            let leaves = self.leaves_page(line, props, (mark, 0, last));
            self.y = saved_y;
            return leaves;
        }
        false
    }

    /// Whether widow control or keep lines together, forecast from here, moves every line of
    /// the paragraph of `lines` to the next page or column ([`Self::widow_break`]). The
    /// forecast leaves the footnotes of the page and the kept tail as they were, so that the
    /// paragraph's own forecast ([`Self::widow_start`]) finds them.
    fn moves_whole(
        &mut self,
        lines: &[Line],
        frame: &Frame,
        props: &ParaProps,
        mark: Option<FaceIndex>,
    ) -> bool {
        let kept = (self.kept_tail, self.page_notes.clone());
        let first_line = Line::first_index(lines, frame.breaking.leading_breaks);
        let whole = self.widow_break(lines, (frame, first_line), props, mark, None) == Some(0);
        (self.kept_tail, self.page_notes) = kept;
        whole
    }

    /// Places the space before of a paragraph that starts here, sets its own space before and
    /// what that space does at the top of a new page, and gives the place where it starts, the
    /// previous paragraph state to preserve on a moved-paragraph mark when a display equation
    /// keeps its own space before on natural page overflow, its own space before: the part of
    /// its space before that is larger than the space after of the paragraph before it, and the
    /// fill of the paragraph before, which the paragraph's fill meets.
    fn paragraph_top(
        &mut self,
        props: &ParaProps,
    ) -> (Length, Option<Previous>, Length, Option<FillMeet>) {
        let start = self.y;
        let above = self.previous.as_ref().and_then(|p| p.fill.clone());
        // After a continuous section end, the space after of the paragraph before it is
        // placed already, and the rest of this paragraph's space before stays above it at the
        // top of the next page too.
        let section_space = self
            .section_previous
            .as_ref()
            .map_or(NewPageSpace::Goes, |p| p.next_space);
        let after = match section_space {
            NewPageSpace::Goes => gap_parts(self.previous.as_ref(), props).after,
            NewPageSpace::Stays => Length::ZERO,
        };
        let keep_display_space = props.internal.display_equation()
            && self.column.cell.is_none()
            && !self.after_break
            && section_space == NewPageSpace::Goes;
        let overflow_previous = keep_display_space.then(|| self.previous.clone()).flatten();
        let alone_break = self.alone_break.take().filter(|_| self.after_break);
        self.space_before(props);
        self.previous = None;
        // The paragraph starts below the space after the paragraph before it, so that its own
        // space before lies inside it.
        self.start_space_before((self.y - start - after).max(Length::ZERO));
        // After a page break in a paragraph without text, which keeps its space after on the
        // page before, the part of this paragraph's own space before that is larger than that
        // space after is a space that the new page dropped.
        if let Some(alone) = alone_break.filter(|_| self.column.cell.is_none()) {
            self.first_space_before = gap_parts(Some(&alone), props).own();
        }
        self.new_page_space = if keep_display_space {
            NewPageSpace::Stays
        } else {
            section_space
        };
        let above = above.map(|above| FillMeet {
            above,
            own_before: self.own_space_before,
            line_between: None,
        });
        (start, overflow_previous, self.own_space_before, above)
    }

    /// Sets the own space before of the paragraph being laid out, `before`, and the space that
    /// its first line is below, as the paragraph starts and, with 0, once that line is placed.
    fn start_space_before(&mut self, before: Length) {
        self.own_space_before = before;
        self.first_space_before = before;
    }

    /// Places a line of a paragraph. A column break that starts a paragraph which goes on
    /// after the break takes the paragraph's own space before to the next column, above the
    /// text there, and the column that it ends gets none of it. `carries` says whether the
    /// paragraph can do so: with the anchor of a floating drawing before the break, the
    /// space stays above the break's line. Before compatibility mode 15, a line of the body
    /// that holds only a column break takes no room.
    fn line_at_break(
        &mut self,
        line: &Line,
        next: Option<&Line>,
        props: &ParaProps,
        (mark, carries, run_script): (
            Option<FaceIndex>,
            bool,
            Option<crate::props::EastAsianScript>,
        ),
        place: LinePlace,
    ) {
        let only_break = line.holds_only_column_break();
        let leads = only_break && place.index == 0 && !place.last;
        let no_room = only_break
            && self.column.cell.is_none()
            && !self.settings.mode_rules.column_break_line_has_height();
        // A line without room has no space above it either, so before mode 15 the space
        // before of a paragraph with an anchor before the break stands in no column.
        let before = if leads && (carries || no_room) {
            self.own_space_before
        } else {
            Length::ZERO
        };
        let page = self.output.pages.len();
        self.y -= before;
        if no_room {
            self.next_column();
        } else {
            let spaced = self.written_end_spaces(line, next, props, run_script);
            self.line(
                &self.with_kashidas(&spaced, props, place),
                props,
                mark,
                place,
            );
        }
        if carries && self.output.pages.len() == page {
            let at_page_top = self.column_top <= self.page_top(page);
            let drops = self.drops_leading_break_space()
                && super::decisions::column_top_space_goes(&self.context.quirks, at_page_top);
            if !drops {
                self.y += before;
            }
        }
    }

    fn paragraph(&mut self, paragraph: &Paragraph, resolved: &Resolved, group: &Group) {
        crate::work::count(crate::work::Counter::ParagraphsVisited, 1);
        self.note_format_changes(paragraph, resolved);
        self.note_comment_ranges(paragraph);
        let mut props = ParaProps::clone(&resolved.props);
        // A lone page break that draws none of its border lines lays out as a paragraph without
        // borders, so that its shading fills its line as without them.
        if self.drops_lone_break_borders(paragraph, resolved) {
            props.drop_borders();
        }
        // A table cell's lines follow the line grid only when the document sets
        // `w:adjustLineHeightInTable`. A zero at-least spacing (`w:line="0"
        // w:lineRule="atLeast"`) leaves the paragraph off the document line grid.
        let cell_grid =
            self.table_number == 0 || self.settings.cell_grid == crate::styles::CellGrid::Follows;
        let line_grid = !matches!(
            props.line,
            Some(crate::props::LineSpacing::AtLeast(min)) if min <= Length::ZERO
        );
        self.grid_pitch = self
            .section
            .line_pitch
            .filter(|_| props.flags().snap_to_grid && cell_grid && line_grid);
        let (lines, mark_face, features, dropped_lead) =
            self.prepare_with(paragraph, resolved, self.drops_leading_break_space());
        if dropped_lead {
            props.before = Some(Length::ZERO);
            props.before_auto = Some(false);
            props.indent_first = Some(Length::ZERO);
        }
        // A drawing placed down from its paragraph whose anchor stands on a later page than
        // the paragraph's first line counts from the top of the paragraph's part on that page.
        // A pass places such a drawing from the paragraph's top, finds the page of its anchor
        // and records the drawing when that page is a later one; the next pass lets the
        // drawings that an earlier pass recorded wait for the lines of their anchors.
        if !self.may_anchor_later(paragraph, &lines) {
            self.paragraph_lines(
                paragraph,
                (resolved, props, group, dropped_lead),
                (lines, mark_face, features),
                &[],
            );
            return;
        }
        let later = self.context.earlier.later_anchors.of(paragraph.id);
        let lines = (lines, mark_face, features);
        let pages = self.paragraph_lines(
            paragraph,
            (resolved, props, group, dropped_lead),
            lines,
            &later,
        );
        for drawing in pages.later() {
            self.output.found_later.push((paragraph.id, drawing));
        }
    }

    /// Lays out a paragraph from its prepared `lines`, with the face of its mark and the
    /// features that its runs show, after [`Self::paragraph`] set its grid. The drawings of
    /// `later`, placed down from the paragraph, wait for the lines of their anchors and count
    /// from the top of the paragraph's part on their page, and the paragraph does not take
    /// them with it when its first line goes to the next page. Gives the pages of the
    /// paragraph's lines that hold the anchor marks of drawings placed down from it.
    fn paragraph_lines(
        &mut self,
        paragraph: &Paragraph,
        (resolved, props, group, dropped_lead): (&Resolved, ParaProps, &Group, bool),
        (lines, mark_face, features): (Vec<Line>, Option<FaceIndex>, RunFeatures),
        later: &[usize],
    ) -> AnchorPages {
        let dropped_end = self.start_trailing_break_end(&props, &lines);
        let mut frame = self.frame_with(resolved, dropped_lead);
        let mut column_width = self.column.width;
        // The paragraph's own space before, which its first line may keep after its leading
        // page breaks.
        let (start, mut overflow_previous, own_before, above) = self.paragraph_top(&props);
        let anchors = anchors_drawings(paragraph, later);
        let mut pages = AnchorPages::default();
        let (top, bottom, between) = self.border_lines(
            paragraph,
            group,
            &props,
            (&lines, &frame, mark_face, anchors, later),
        );
        // A paragraph whose box starts after the line of its leading page break draws none of
        // its border lines on that line, and fills it as a paragraph without borders.
        let mut after_break =
            self.box_after_break(&lines, (&props, group), frame.breaking.leading_breaks);
        let opening = after_break.as_ref().map_or(&props, |after| &after.plain);
        let (top, between) = after_break
            .as_ref()
            .map_or((top, between), |_| (None, None));
        // A shaded paragraph keeps a fills entry before its items for its fill, which comes
        // after them.
        let fills = self.open_paragraph_fill(opening);
        // The paragraph's drawings count from its top, above its top border.
        let drawings_top = self.y - self.own_space_before;
        let first_on_empty_page = self.page_has_no_line();
        let mut waiting =
            self.floating(paragraph, (drawings_top, &lines, &props, mark_face), later);
        let mut from = self.open_paragraph_box(
            (top, between),
            (&props, opening, group),
            (&lines, &frame, mark_face),
            (fills, start, paragraph, anchors, later),
        );
        let mut widows = self.widow_start(&lines, &frame, &props, mark_face);
        self.text_part = ((self.output.pages.len(), self.column_index), (0, 0));
        let mut lines = lines;
        // The start and width of the lines that a drawing beside them narrows.
        let mut narrow: Narrowed = vec![None; lines.len()];
        let mut index = 0;
        // Whether the line goes on the baseline of the one before, in a further free piece.
        let mut continues = false;
        // Whether the line before stood beside a drop cap in the text.
        let mut beside_drop_cap = false;
        let end_trim = self.paragraph_end_trim(dropped_end, &props, paragraph.id);
        while index < lines.len() {
            let Some(stays) = self.prepare_line_column(
                (&mut lines, &mut narrow, index, end_trim),
                (&mut column_width, &mut frame, resolved, &props, mark_face),
                (&mut widows, &waiting, later),
            ) else {
                continue;
            };
            // The paragraph's first line, which may come after leading page breaks.
            let first = index == widows.first_line;
            let (bidi, line_props) = (props.flags().bidi, resolved.line_props(&props, first));
            let now = self.wrap_for(&frame, (index, first), bidi);
            // A drawing that waits for the line of its anchor is placed before the line meets
            // the wraps, as a drawing placed from the paragraph is placed before its lines.
            if self.floating_on_line(paragraph, (&lines, index, &props, mark_face), &mut waiting) {
                widows.line = None;
            }
            let retry = self.wrap_and_forecast(
                (&mut lines, &mut narrow),
                (now, &frame),
                (&props, mark_face),
                (&mut widows, stays || continues, paragraph.id),
            );
            widows.sync_end(&mut lines, &mut narrow, &frame, (end_trim, false));
            if retry {
                continue;
            }
            let Some(line) = lines.get(index) else {
                self.pre_wrap_column_end = None;
                break;
            };
            let piece = narrow.get(index).copied().flatten();
            beside_drop_cap = self.lines_under_drop_cap(line, piece.is_some(), beside_drop_cap);
            let (top, page, held) = self.draw_paragraph_line(
                (paragraph, resolved, line_props),
                (&lines, &frame, piece, now.normal),
                (
                    index,
                    first,
                    bidi,
                    mark_face,
                    anchors,
                    first_on_empty_page && anchors && index == 0,
                ),
                (&mut pages, &mut widows, &mut overflow_previous),
            );
            self.space_after_leading_breaks((index, widows.first_line), page, own_before);
            self.open_box_after_break(
                (&mut after_break, index),
                &props,
                (&lines, mark_face),
                &mut from,
            );
            continues = self.go_on_beside(&mut lines, &mut narrow, index, &frame, (top, page));
            widows.sync_end(&mut lines, &mut narrow, &frame, (end_trim, continues));
            if index == 0 && !held {
                self.note_bookmarks(paragraph, resolved);
            }
            index += 1;
        }
        self.finish_paragraph_lines(
            (paragraph, resolved, &props, bottom),
            (&lines, mark_face, features, dropped_end),
            (from, above),
        );
        pages
    }

    /// Applies any pending widow break before line `index`, advances past column/page overflow,
    /// re-breaks for a new column's width, and re-forecasts widow/orphan control when entering a
    /// new body column or page. Returns `None` when a continuation widow break advanced to another
    /// column or page so the caller re-runs the line loop there, or `Some(stays)` otherwise.
    fn prepare_line_column(
        &mut self,
        (lines, narrow, index, end_trim): (&mut Vec<Line>, &mut Narrowed, usize, (bool, bool)),
        (column_width, frame, resolved, props, mark_face): (
            &mut Length,
            &mut Frame,
            &Resolved,
            &ParaProps,
            Option<FaceIndex>,
        ),
        (widows, waiting, later): (&mut WidowBreak, &floating::Waiting, &[usize]),
    ) -> Option<bool> {
        if widows.breaks_before(index, self.filled_part(), false) {
            self.break_before_line();
            widows.line = None;
        }
        let (stays, overflowed) =
            self.leave_before_line_wrap(lines, index, (props, mark_face), (waiting, later));
        // The lines that go on in a column of another width break for that width.
        let rebroken = self.column_frame(
            (column_width, frame),
            (&mut *lines, &mut *narrow, index, widows.first_line),
            resolved,
        );
        if rebroken || trim_rebroken_end(lines, narrow, end_trim) {
            widows.first_line = Line::first_index(lines, frame.breaking.leading_breaks);
        }
        if self.continue_widow_in_column(
            lines,
            index,
            (frame, props, mark_face),
            (widows, overflowed),
        ) {
            return None;
        }
        Some(stays)
    }

    /// Re-evaluates widow/orphan control when a body paragraph enters a new column or page at
    /// line `index`. Returns `true` when it advances to another column or page before `index`.
    fn continue_widow_in_column(
        &mut self,
        lines: &[Line],
        index: usize,
        (frame, props, mark): (&Frame, &ParaProps, Option<FaceIndex>),
        (widows, overflowed): (&mut WidowBreak, bool),
    ) -> bool {
        if self.column.cell.is_some() || self.story.is_some() {
            return false;
        }
        let here = (self.output.pages.len(), self.column_index);
        if here == widows.forecast_column {
            return false;
        }
        widows.forecast_column = here;
        widows.after_wraps = false;
        widows.cell_part = self.filled_part();
        let next_break =
            self.continuation_widow_break(lines, index, (frame, props, mark), (widows, overflowed));
        if next_break == Some(index) && !self.page_has_no_line() {
            self.break_before_line();
            widows.line = None;
            return (self.output.pages.len(), self.column_index) != here;
        }
        widows.line = next_break.filter(|&at| at > index);
        false
    }

    /// Returns the widow/orphan break index for a continuation column or page starting at `index`.
    fn continuation_widow_break(
        &mut self,
        lines: &[Line],
        index: usize,
        (frame, props, mark): (&Frame, &ParaProps, Option<FaceIndex>),
        (widows, overflowed): (&mut WidowBreak, bool),
    ) -> Option<usize> {
        let remaining = lines.get(index..)?;
        if remaining.len() == 1 {
            let flags = props.flags();
            let lone_overflow = (overflowed || widows.overflow_widow)
                && lines.len() >= 2
                && flags.widow_control
                && !flags.keep_lines;
            if lone_overflow {
                widows.overflow_widow = true;
                return Some(index);
            }
            return None;
        }
        self.widow_break_from_column(lines, (index, widows.first_line), frame, props, mark)
    }

    /// Advances to the next column or page before line `index` meets wraps when the line cannot
    /// fit on the current page, returning `(stays, overflowed)`.
    fn leave_before_line_wrap(
        &mut self,
        lines: &[Line],
        index: usize,
        (props, mark_face): (&ParaProps, Option<FaceIndex>),
        (waiting, later): (&floating::Waiting, &[usize]),
    ) -> (bool, bool) {
        let Some(line) = lines.get(index) else {
            return (false, false);
        };
        let last = index + 1 == lines.len();
        let stays = self.empty_lines() == super::EmptyLines::Stay && line.placed.is_empty();
        let can_leave =
            !waiting.has_placed() || holds_later(line, later) || waiting.holds_waiting(line);
        let overflowed = !stays
            && !line.starts_with_page_break(index, last)
            && !line.holds_only_column_break()
            && can_leave
            && self.leaves_page(line, props, (mark_face, index, last));
        if overflowed {
            self.own_space_before = self.leave_column(self.own_space_before);
        }
        (stays, overflowed)
    }

    /// Places one line of `paragraph`, updates anchor-page and widow tracking, and returns the
    /// line's `(top, page, holds_page_break)`.
    fn draw_paragraph_line(
        &mut self,
        (paragraph, resolved, line_props): (&Paragraph, &Resolved, &ParaProps),
        (lines, frame, piece, normal): (
            &[Line],
            &Frame,
            Option<floating::NarrowedPiece>,
            (Length, Length),
        ),
        (index, first, bidi, mark_face, anchors, stays_on_page): (
            usize,
            bool,
            bool,
            Option<FaceIndex>,
            bool,
            bool,
        ),
        (pages, widows, overflow_previous): (
            &mut AnchorPages,
            &mut WidowBreak,
            &mut Option<Previous>,
        ),
    ) -> (Length, usize, bool) {
        let Some(line) = lines.get(index) else {
            return (self.y, self.output.pages.len(), false);
        };
        let before_rule = lines
            .get(index + 1)
            .is_some_and(|next| self.holds_horizontal_rule(next));
        let disp_def = self.settings.math_display.disp_def;
        let mut place = line_place(
            frame,
            (piece, normal),
            ((index, lines.len(), paragraph.id), first),
            (
                bidi,
                stays_on_page,
                before_rule,
                center_group_width(lines, index, line_props, disp_def),
            ),
        );
        if disp_def && !line_props.internal.display_equation() && line.display_align.is_some() {
            let left_margin = self.settings.math_display.left_margin;
            let right_margin = self.settings.math_display.right_margin;
            place.start += left_margin;
            place.width = (place.width - left_margin - right_margin).max(Length::ZERO);
        }
        let held = place.last && self.holds_page_break(line);
        if index == 0 {
            if !anchors {
                self.note_moved_paragraph_start(
                    self.new_page_space == NewPageSpace::Goes,
                    overflow_previous.take(),
                );
            }
            self.clear_active_paragraph_mark();
        }
        self.note_styled_parts(paragraph, resolved, index == 0);
        let (top, page) = (self.y, self.output.pages.len());
        let carries = !anchors || !anchors_before_column_break(paragraph);
        let placed = self.output.placed.len();
        let run_script = resolved.run.east_asian_script();
        self.line_at_break(
            line,
            lines.get(index + 1),
            line_props,
            (mark_face, carries, run_script),
            place,
        );
        if let Some(placed) = self.output.placed.get(placed) {
            pages.note(paragraph, line, placed.page);
        }
        widows.placed((self.output.pages.len(), self.column_index), index);
        self.start_space_before(Length::ZERO);
        self.held_borders.top = Length::ZERO;
        (top, page, held)
    }

    /// Flushes paragraph pictures, warns on paragraph features, closes the paragraph frame, and
    /// applies any page break after the paragraph's last line.
    fn finish_paragraph_lines(
        &mut self,
        (paragraph, resolved, props, bottom): (&Paragraph, &Resolved, &ParaProps, Option<Border>),
        (lines, mark_face, features, dropped_end): (&[Line], Option<FaceIndex>, RunFeatures, bool),
        (from, above): (BoxFrom, Option<FillMeet>),
    ) {
        self.flush_paragraph_pictures();
        self.warn_of_paragraph_features(lines, props, features);
        let sides = match self.part_top() {
            Some(top) if self.filled_part() != from.part => (from.sides.0, top, None),
            _ => from.sides,
        };
        let (sides, fill) = self.last_part_start((sides, from.fill), from.framed);
        let above = above.map(|meet| FillMeet {
            line_between: from.line_between,
            ..meet
        });
        self.finish_paragraph_frame(
            (lines, mark_face),
            (props, bottom),
            (sides, fill, above),
            (dropped_end, paragraph.id, from.takes_space),
        );
        self.page_after_end(paragraph, resolved, lines);
    }

    /// The box after the leading page break of the paragraph of `lines` with `props` in the
    /// border group `group`, where the target starts the box of a paragraph of the body there
    /// ([`super::decisions::box_after_leading_break`]) and the paragraph's first line holds a
    /// page break alone and lines follow it. The box starts a group of its own: it has its top
    /// line above the paragraph's first line, after the leading page breaks that `breaks` puts
    /// before it, when the paragraph has that line and it comes after the first break.
    fn box_after_break(
        &self,
        lines: &[Line],
        (props, group): (&ParaProps, &Group),
        breaks: crate::lines::LeadingBreaks,
    ) -> Option<BoxAfterBreak> {
        let leads = lines
            .first()
            .is_some_and(|line| line.starts_with_page_break(0, lines.len() == 1));
        let applies = leads
            && self.column.cell.is_none()
            && self.story.is_none()
            && super::decisions::box_after_leading_break(&self.context.quirks);
        applies.then(|| {
            let leading = lines
                .iter()
                .take_while(|line| line.holds_only_page_break())
                .count();
            let own = Group {
                previous: None,
                next: group.next,
            };
            let (top, _) = own.lines(props);
            let mut plain = props.clone();
            plain.drop_borders();
            let first = breaks.before_first_line(leading);
            BoxAfterBreak {
                top: top.filter(|_| first > 0 && first < lines.len()),
                first,
                plain,
            }
        })
    }

    /// Draws the top line `top` of a paragraph with `props` above its first line, the first
    /// of `lines`, when it has one, and moves the starts of the paragraph's side lines and
    /// shading, `sides` and `fill`, to the line and below it.
    fn draw_top_line(
        &mut self,
        top: Option<Border>,
        props: &ParaProps,
        (lines, mark_face): (&[Line], Option<FaceIndex>),
        (sides, fill): (&mut SidesFrom, &mut FillFrom),
    ) {
        let Some(border) = top else { return };
        let first = self.items.len();
        let entry = self.open_box_line();
        let (line_top, inner) = self.top_border((lines, mark_face), props, border);
        let drawn = entry.map(|(entry, first)| DrawnLine {
            entry,
            places: (first, self.items.len()),
        });
        self.free_cell_borders(first);
        sides.1 = line_top.unwrap_or(sides.1);
        sides.2 = drawn_edge(border, inner, drawn);
        fill.2 = self.device.fill_edge(inner).unwrap_or(fill.2);
    }

    /// Opens the box of a paragraph with `props` whose shading entry `fills` was opened before
    /// its floating drawings: clears full-width wraps before a top or `between` border so the
    /// border moves below them with the first line, draws `between` and `top` above the first
    /// line of `lines`, and opens the part frame with `opening` (the properties of the leading
    /// page-break line when the box starts after it).
    fn open_paragraph_box(
        &mut self,
        (top, between): (Option<Border>, Option<Border>),
        (props, opening, group): (&ParaProps, &ParaProps, &Group),
        (lines, frame, mark_face): (&[Line], &Frame, Option<FaceIndex>),
        (fills, start, paragraph, anchors, later): (
            Option<FillsEntry>,
            Length,
            &Paragraph,
            bool,
            &[usize],
        ),
    ) -> BoxFrom {
        let page_before = self.output.pages.len();
        let moved_below_wrap = self.clear_wraps_before_top_border(
            (top, between),
            (lines, frame, props, mark_face),
            (paragraph, anchors, later),
        );
        let fills = if self.output.pages.len() == page_before {
            fills
        } else {
            self.open_paragraph_fill(opening)
        };
        let sides_top = if moved_below_wrap {
            self.y
        } else if super::decisions::box_sides_take_spacing(&self.context.quirks)
            && top.is_none()
            && Group::sides_take_space(group.previous.as_ref(), opening)
        {
            self.y - self.page_break_own.unwrap_or(self.own_space_before)
        } else {
            group.sides_top(opening, (start, self.y))
        };
        let mut sides = (self.output.pages.len(), sides_top, None);
        let mut fill = (fills, self.output.pages.len(), self.y);
        // The shading starts below the line between as below a top line, where the target
        // stops a fill at its lines. The fill of the paragraph before, when it reaches down to
        // this one, ends at the line's top edge, and in a table cell, a frame or a text box
        // where its space after ends, above the line's space.
        let mut line_between = None;
        if let Some(border) = between {
            let space_end = self.device.snap(self.y - self.own_space_before);
            let first = self.items.len();
            let (line_top, inner) = self.between_line(props, border, moved_below_wrap);
            self.free_cell_borders(first);
            if let Some(edge) = self.device.fill_edge(inner) {
                fill.2 = edge;
                line_between = Some(if self.in_cell_frame_or_text_box() {
                    space_end
                } else {
                    line_top
                });
            }
        }
        self.draw_top_line(top, props, (lines, mark_face), (&mut sides, &mut fill));
        let framed = self.open_part_frame(opening, (sides, fill));
        BoxFrom {
            sides,
            fill,
            framed,
            line_between,
            takes_space: super::decisions::box_sides_take_spacing(&self.context.quirks)
                && Group::sides_take_space(group.next.as_ref(), props),
            part: self.filled_part(),
        }
    }

    /// Places the space above the paragraph's first line after the page breaks that start the
    /// paragraph, once the line `index` of `lines`, the last of those breaks, is placed and its
    /// break started a page after the `page` pages before it. Before compatibility mode 15, the
    /// line keeps there the part `own` of its space before that the target keeps
    /// ([`super::decisions::leading_break_space`]); the box of the paragraph starts below it.
    fn space_after_leading_breaks(
        &mut self,
        (index, first_line): (usize, usize),
        page: usize,
        own: Length,
    ) {
        let last_break = index + 1 == first_line;
        if last_break
            && self.output.pages.len() > page
            && self.column.cell.is_none()
            && !self.drops_leading_break_space()
        {
            self.advance_space(super::decisions::leading_break_space(
                &self.context.quirks,
                own,
            ));
        }
    }

    /// Starts the box `after` of a paragraph with `props` whose box starts after the line of
    /// its leading page break, once the line `index` of `lines` is placed, at the top of the
    /// page that the line's break began. The box starts after the line of the first break,
    /// and its top line stands above the paragraph's first line: after the first break's line
    /// the box starts with its top line when the first line follows, and else without one,
    /// with the side lines and the shading from the top of the column, and it starts again
    /// with its top line after the line of the last break before the first line. Sets where
    /// the side lines and the shading of the paragraph's part start and whether its part
    /// frame is open, `from`. Does nothing without such a box or after other lines.
    fn open_box_after_break(
        &mut self,
        (after, index): (&mut Option<BoxAfterBreak>, usize),
        props: &ParaProps,
        (lines, mark_face): (&[Line], Option<FaceIndex>),
        from: &mut BoxFrom,
    ) {
        let Some(next) = after.as_ref() else { return };
        let top = next.top.filter(|_| index + 1 == next.first);
        if index > 0 && top.is_none() {
            return;
        }
        if top.is_some() || next.top.is_none() {
            *after = None;
        }
        // The part of the line of the break drew its side lines and its shading when its page
        // ended.
        self.open_frame = None;
        let page = self.output.pages.len();
        let mut sides = (page, self.y, None);
        let mut fill = (self.open_paragraph_fill(props), page, self.y);
        let rest = lines.get(index + 1..).unwrap_or_default();
        self.draw_top_line(top, props, (rest, mark_face), (&mut sides, &mut fill));
        let framed = self.open_part_frame(props, (sides, fill));
        *from = BoxFrom {
            sides,
            fill,
            framed,
            line_between: None,
            takes_space: from.takes_space,
            part: from.part,
        };
    }

    /// Starts the page that the page break at the end of the paragraph of `lines` begins, after
    /// the paragraph closed on the page of the break, where the target closes it there
    /// ([`Self::holds_page_break`]). The bookmarks of a paragraph of that one line belong to the
    /// page that the break starts, as where the break starts it at once.
    fn page_after_end(&mut self, paragraph: &Paragraph, resolved: &Resolved, lines: &[Line]) {
        if !lines.last().is_some_and(|line| self.holds_page_break(line)) {
            return;
        }
        self.start_break_page();
        if lines.len() == 1 {
            self.note_bookmarks(paragraph, resolved);
        }
    }

    /// Returns `(dropped_end, drop_page_break)` for trimming re-broken lines of `paragraph_id`.
    fn paragraph_end_trim(
        &self,
        dropped_end: bool,
        props: &ParaProps,
        paragraph_id: crate::body::ParagraphId,
    ) -> (bool, bool) {
        (
            dropped_end,
            self.drops_continuous_page_break(props, paragraph_id),
        )
    }

    /// Whether a body paragraph drops a trailing page break on its last line at a continuous
    /// section end before compatibility mode 15, or before a skipped empty section-end paragraph
    /// when flushing section-end endnotes.
    fn drops_continuous_page_break(
        &self,
        props: &ParaProps,
        paragraph_id: crate::body::ParagraphId,
    ) -> bool {
        self.column.cell.is_none()
            && self.story.is_none()
            && (props.internal.continuous_page_break_end()
                || self.suppress_trailing_page_break == Some(paragraph_id))
    }

    /// Notes when a continuous section-end paragraph dropped its trailing empty line after a
    /// line break so that its space after requires no room at the foot of the page.
    fn start_trailing_break_end(&mut self, props: &ParaProps, lines: &[Line]) -> bool {
        let dropped = props.flags().continuous_break_end
            && self.column.cell.is_none()
            && self.story.is_none()
            && lines
                .last()
                .is_some_and(|line| matches!(line.end, LineEnd::Break(_)));
        if dropped {
            self.following_after = Some(Length::ZERO);
        }
        dropped
    }

    /// Closes a paragraph's bottom border, side lines, fill and trailing spacing state. The box
    /// of a last paragraph that reaches down to the bottom of its frame or text box stays open
    /// for the story to close ([`Self::leave_last_box_open`]). The fill meets the fill of the
    /// shaded paragraph right before as `above` says, and the next paragraph learns of it. With
    /// `takes_space`, side lines without a bottom line run on through the space after.
    fn finish_paragraph_frame(
        &mut self,
        (lines, mark_face): (&[Line], Option<FaceIndex>),
        (props, bottom): (&ParaProps, Option<crate::props::Border>),
        (sides_from, fill_from, above): (SidesFrom, FillFrom, Option<FillMeet>),
        (dropped_end, paragraph_id, takes_space): (bool, crate::body::ParagraphId, bool),
    ) {
        self.held_borders = HeldBorders::NONE;
        if self.leave_last_box_open(
            (paragraph_id, props, bottom),
            (sides_from, fill_from, above.as_ref()),
        ) {
            self.last_bar = None;
            self.finish_paragraph_spacing(lines, props, dropped_end, paragraph_id);
            return;
        }
        // The last line's box as the page placed it, with the room of the bottom border that it
        // holds.
        let last = lines
            .last()
            .map(|line| self.line_box_of(line, (mark_face, true), props));
        let first = self.items.len();
        let bottom_inner = bottom.map(|border| {
            let entry = self.open_box_line();
            let inner = self.bottom_border(props, border, last);
            let drawn = entry.map(|(entry, first)| DrawnLine {
                entry,
                places: (first, self.items.len()),
            });
            (border, inner, drawn)
        });
        let fill_to = bottom_inner.and_then(|(_, inner, _)| self.device.fill_edge(inner));
        self.last_bar = None;
        let bottom_line =
            bottom_inner.and_then(|(border, inner, drawn)| drawn_edge(border, inner, drawn));
        let bottom_drawn = bottom_line.is_some();
        let end = self.y;
        if bottom.is_none() && takes_space {
            self.y += self.kept_after(props, true);
        }
        self.side_lines(sides_from, props, bottom_line);
        self.y = end;
        self.free_cell_borders(first);
        let fill = self.fill_paragraph(fill_from, (fill_to, above), props);
        self.finish_paragraph_spacing(lines, props, dropped_end, paragraph_id);
        if let Some(previous) = self.previous.as_mut() {
            previous.fill = fill.filter(|_| !bottom_drawn);
        }
    }

    /// Lets no cell clip cut the border lines of a paragraph in a table cell, the page items from
    /// the place `first` on, where the target draws them whole
    /// ([`super::decisions::whole_cell_paragraph_borders`]).
    pub(super) fn free_cell_borders(&mut self, first: usize) {
        if self.column.cell.is_some()
            && super::decisions::whole_cell_paragraph_borders(&self.context.quirks)
        {
            self.items.stand_alone(first);
        }
    }

    /// Records the spacing state that the finished paragraph leaves for the block after it.
    /// After a page break at its end, the paragraph's space after stays on its page. After a
    /// dropped trailing empty line on a continuous section end (before mode 15), the paragraph's
    /// space after does not push the next block down, and the next section's first paragraph
    /// keeps only the part of its space before beyond it.
    fn finish_paragraph_spacing(
        &mut self,
        lines: &[Line],
        props: &ParaProps,
        dropped_end: bool,
        paragraph_id: crate::body::ParagraphId,
    ) {
        if dropped_end {
            self.previous = None;
            self.section_previous = Some(Previous::of(props));
            self.alone_break = None;
            return;
        }
        let broken =
            lines.last().is_some_and(Line::breaks_page_or_column) && self.column.cell.is_none();
        self.previous = (!broken).then(|| Previous::of(props));
        self.alone_break = (broken && breaks_page_alone(lines)).then(|| Previous::of(props));
        if broken
            && self
                .section_end_paragraph
                .is_some_and(|(id, _)| id == paragraph_id)
        {
            self.section_previous = Some(Previous::of(props));
        }
    }

    /// Gives the warnings of the paragraph's features that F-Office lays out in another way,
    /// once for the paragraph each, from its laid out `lines`, its properties and the features
    /// that its runs that draw text show, `runs`: once for each feature and part.
    fn warn_of_paragraph_features(&mut self, lines: &[Line], props: &ParaProps, runs: RunFeatures) {
        self.warn_of_text_alignment(lines, props);
        self.warn_of_text_direction(props);
        self.warn_of_paragraph_settings(props);
        for (feature, part) in runs {
            self.warn_of_feature(feature, part.as_str());
        }
    }

    /// Warns once for the paragraph of each of its settings that F-Office does not apply, where
    /// the setting would change the page:
    /// mirrored indents whose left and
    /// right indents differ (`w:mirrorIndents`), a right indent that moves to the section's grid
    /// of characters in a paragraph on the grid (`w:adjustRightInd`, on by default), lines that
    /// take part in the tight wrap of their text box (`w:textboxTightWrap`), and an HTML div
    /// with margins or borders (`w:divId`), which Word adds to the paragraph. Each warning names
    /// the part that sets the setting
    /// ([`Layout::setting_part`]).
    fn warn_of_paragraph_settings(&mut self, props: &ParaProps) {
        let flags = props.flags();
        let indent = |side: Option<Length>| side.unwrap_or(Length::ZERO);
        let in_text_box = self
            .story
            .as_ref()
            .is_some_and(|story| matches!(story.kind, super::StoryKind::TextBox { .. }));
        let bordered_div = props
            .div
            .as_ref()
            .filter(|div| self.context.html_divs.has_border(div.value));
        let features = [
            (
                flags.mirror_indents && indent(props.indent_left) != indent(props.indent_right),
                crate::Feature::MirrorIndents,
                props.mirror_indents.as_ref().map(|set| set.part.as_str()),
            ),
            (
                flags.adjust_right_indent
                    && flags.snap_to_grid
                    && self.section.char_pitch.is_some()
                    && super::decisions::grid_right_indent(
                        &self.context.quirks,
                        self.settings.mode_rules,
                        Length::ZERO,
                        Length::ZERO,
                    )
                    .is_none(),
                crate::Feature::GridRightIndent,
                props
                    .adjust_right_indent
                    .as_ref()
                    .map(|set| set.part.as_str()),
            ),
            (
                flags.tight_wrap && in_text_box,
                crate::Feature::TextBoxTightWrap,
                props.tight_wrap.as_ref().map(|set| set.part.as_str()),
            ),
            (
                bordered_div.is_some(),
                crate::Feature::HtmlDiv,
                bordered_div.map(|set| set.part.as_str()),
            ),
        ];
        for (_, feature, part) in features.into_iter().filter(|(acts, ..)| *acts) {
            let part = self.setting_part(part);
            self.warn_of_feature(feature, part);
        }
    }

    /// Warns once for the paragraph when its text alignment lies off the baseline and one of
    /// its `lines` holds pieces of two heights ([`Layout::holds_two_heights`]) that F-Office
    /// sets on one baseline, where the text alignment sets the smaller run of such lines higher:
    /// every such line but a centered line
    /// whose pieces' middles F-Office puts on one line ([`Layout::centered_line`]). The warning
    /// names the part that sets the text alignment.
    fn warn_of_text_alignment(&mut self, lines: &[Line], props: &ParaProps) {
        let Some(set) = props
            .text_alignment
            .as_ref()
            .filter(|set| set.value.off_baseline())
        else {
            return;
        };
        // A centered line whose pieces' middles lie on one line is drawn as Word draws it.
        // quirk: CenteredLine::MiddlesShared (src/quirks.rs)
        if lines
            .iter()
            .any(|line| self.holds_two_heights(line) && self.centered_line(line, props).is_none())
        {
            self.warn_of_feature(crate::Feature::TextAlignment, set.part.as_str());
        }
    }

    /// Warns once for the paragraph when it stands in a frame and its text direction turns the
    /// text: Word uses a paragraph's text direction only in a frame ([MS-OI29500] 2.1.63), and
    /// F-Office lays the paragraph out upright. Outside frames, the text stays upright, as
    /// F-Office lays it out. The warning names the part
    /// that sets the text direction.
    fn warn_of_text_direction(&mut self, props: &ParaProps) {
        let framed = props
            .frame
            .as_deref()
            .is_some_and(|frame| frame.mark == crate::props::FrameMark::Frame);
        let Some(set) = props.text_direction.as_ref().filter(|set| set.value) else {
            return;
        };
        if framed {
            self.warn_of_feature(crate::Feature::ParagraphTextDirection, set.part.as_str());
        }
    }

    /// When the column has another width than `width`, the width of the column for which
    /// the lines from `index` on were broken: takes the paragraph's frame in this column and
    /// breaks those lines again for it.
    fn column_frame(
        &self,
        (width, frame): (&mut Length, &mut Frame),
        (lines, narrow, index, first_line): (&mut Vec<Line>, &mut Narrowed, usize, usize),
        resolved: &Resolved,
    ) -> bool {
        if std::mem::replace(width, self.column.width) == self.column.width {
            return false;
        }
        *frame = self.frame(resolved);
        break_again(lines, narrow, index, first_line, frame);
        true
    }

    /// The room that a line of the box `size` with the space `after` below it needs to stay
    /// where it is: in a cell of a row that splits, its whole height and that space; in the
    /// body, what the footnotes of the page ask for.
    fn line_room(&self, size: &super::line::height::LineBox, after: Length) -> Length {
        if self.column.cell.is_some() {
            size.height + after
        } else {
            needed_room(size, after, self.body_notes())
        }
    }

    /// The line of a paragraph before which widow control or `w:keepLines` breaks the page,
    /// or, in a cell of a row that splits, moves the rest of the cell to the next page. In a
    /// cell, widow control applies from Word 2013 on.
    fn forced_break(
        &mut self,
        lines: &[Line],
        (frame, first_line): (&Frame, usize),
        props: &ParaProps,
        mark: Option<FaceIndex>,
    ) -> Option<usize> {
        if self.column.cell.is_none() {
            return self.widow_break(lines, (frame, first_line), props, mark, None);
        }
        self.carry_limit()
            .filter(|_| self.settings.mode_rules.controls_widows_in_cells())
            .and_then(|limit| {
                self.widow_break(lines, (frame, first_line), props, mark, Some(limit))
            })
    }

    /// Starts the next column or page before a line, or, in a cell, moves the rest of the
    /// cell to the next page.
    fn break_before_line(&mut self) {
        if self.column.cell.is_some() {
            self.carry_rest();
        } else if !self.page_has_no_line() {
            self.next_column();
        } else if let Some(balance) = self.balance.as_mut() {
            // A balance trial whose height limit cannot hold the first column's kept or
            // widow-protected paragraph must grow its limit rather than splitting the paragraph.
            balance.overflowed = true;
        }
    }

    /// Goes on with the line at `index`, placed from `top` on `page`, in the next free piece
    /// beside drawings on its baseline, when that piece holds the line that follows: breaks the
    /// rest of the paragraph for it, and keeps the lowest bottom of the line's parts for the
    /// line after them. Gives whether the line goes on.
    fn go_on_beside(
        &mut self,
        lines: &mut Vec<Line>,
        narrow: &mut Narrowed,
        index: usize,
        frame: &Frame,
        (top, page): (Length, usize),
    ) -> bool {
        if !self.same_baseline.is_empty() && page == self.output.pages.len() {
            let piece = self.same_baseline.remove(0);
            let rest = Line::pieces(lines.get(index + 1..).unwrap_or_default());
            let shift = piece
                .edge
                .filter(|_| !self.uses_modern_floating_layout())
                .unwrap_or(Length::ZERO);
            let next = break_part(&rest, frame, (piece.start, piece.width), (false, shift));
            if next.first().is_some_and(|line| holds(line, piece.width)) {
                let bottom = self.line_floor.map_or(self.y, |floor| floor.max(self.y));
                lines.truncate(index + 1);
                narrow.truncate(index + 1);
                narrow.push(Some(piece));
                narrow.extend(std::iter::repeat_n(None, next.len().saturating_sub(1)));
                lines.extend(next);
                self.move_to(top);
                self.line_floor = Some(bottom);
                return true;
            }
        }
        self.same_baseline.clear();
        if let Some(bottom) = self.line_floor.take()
            && bottom > self.y
        {
            self.move_to(bottom);
        }
        false
    }

    /// The [`Wrap`] of line `index` of a paragraph in `frame` (`first` says whether it is the
    /// paragraph's first line, `bidi` whether it runs from right to left).
    fn wrap_for(&self, frame: &Frame, (index, first): (usize, bool), bidi: bool) -> Wrap {
        Wrap::of(
            frame,
            (index, first),
            self.column.width,
            bidi,
            !self.uses_modern_floating_layout(),
        )
    }

    /// In compatibility modes below 15, shifts a `w:keepLines` body paragraph down when one of
    /// its lines starts above a wrapped drawing's top yet overlaps that wrap's band.
    fn align_keep_lines_to_wrap(
        &mut self,
        lines: &[Line],
        (first_index, first, keeps): (usize, bool, bool),
        (props, mark): (&ParaProps, Option<FaceIndex>),
        checked: &mut bool,
    ) {
        if !first
            || *checked
            || keeps
            || !props.flags().keep_lines
            || self.uses_modern_floating_layout()
            || self.column.cell.is_some()
            || self.story.is_some()
            || self.squares.is_empty()
        {
            return;
        }
        *checked = true;
        let bands: Vec<(Length, Length)> = lines
            .get(first_index..)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(offset, line)| {
                let last = first_index + offset + 1 == lines.len();
                let size = self.line_box_of(line, (mark, last), props);
                (size.height, self.wrap_band(&size))
            })
            .collect();
        if let Some((target, keeps_before)) = self.keep_lines_wrap_target(&bands) {
            let space = if keeps_before {
                std::mem::take(&mut self.own_space_before)
            } else {
                Length::ZERO
            };
            self.move_to(target + space);
        }
    }

    /// Breaks `pieces` in `frame` for `piece` (or `normal` when no drawing narrows the line),
    /// shifting custom and default tab stops to the left wrap edge in compatibility modes below 15.
    fn break_for_piece(
        &self,
        pieces: &[Piece],
        frame: &Frame,
        piece: Option<floating::NarrowedPiece>,
        normal: (Length, Length),
    ) -> Vec<Line> {
        let shift = piece
            .and_then(|p| p.edge)
            .filter(|_| !self.uses_modern_floating_layout())
            .unwrap_or(Length::ZERO);
        let bounds = piece.map_or(normal, |p| (p.start, p.width));
        break_part(pieces, frame, bounds, (piece.is_some(), shift))
    }

    /// Clears full-width `wrapTopAndBottom` bands and `wrapSquare` wraps before opening a
    /// paragraph's top or between border, so the border (and its `width + space` room) moves below
    /// the wrap together with the first line. Returns `true` if `self.y` moved below a wrap.
    fn clear_wraps_before_top_border(
        &mut self,
        (top, between): (Option<Border>, Option<Border>),
        (lines, frame, props, mark_face): (&[Line], &Frame, &ParaProps, Option<FaceIndex>),
        (paragraph, anchors, later): (&Paragraph, bool, &[usize]),
    ) -> bool {
        let room = top.map_or(Length::ZERO, |b| b.total_width() + b.space)
            + between.map_or(Length::ZERO, |b| b.total_width() + b.space);
        let Some(line) = self.first_line_for_border_wrap(room, lines, paragraph.id) else {
            return false;
        };
        let last = lines.len() == 1;
        let size = self.line_box_of(line, (mark_face, last), props);
        let after = self.kept_after(props, last);
        let now = self.wrap_for(frame, (0, true), props.flags().bidi);
        let space = self.own_space_before;
        let mut moved = false;
        while let Some(bottom) = self
            .full_wrap_below_border(&size, after, room, now)
            .filter(|&b| b + space > self.y)
        {
            self.move_to(bottom + space);
            moved = true;
        }
        if moved {
            self.own_space_before = Length::ZERO;
            self.first_leaves_page(
                paragraph,
                lines,
                frame,
                props,
                mark_face,
                (anchors, room, later),
            );
        }
        moved
    }

    /// Returns the paragraph's first line when it has a top/between border (`room > 0`), wraps are
    /// present on the page, and the first line participates in wrap clearing.
    fn first_line_for_border_wrap<'a>(
        &self,
        room: Length,
        lines: &'a [Line],
        paragraph: crate::body::ParagraphId,
    ) -> Option<&'a Line> {
        if room == Length::ZERO || (self.bands.is_empty() && self.squares.is_empty()) {
            return None;
        }
        let line = lines.first()?;
        let last = lines.len() == 1;
        let stays = (self.empty_lines() == super::EmptyLines::Stay
            || self.is_continuous_end_empty_line(paragraph, last))
            && line.placed.is_empty();
        if stays
            || line.starts_with_page_break(0, last)
            || line.holds_only_column_break()
            || self.skips_continuous_end_wrap(paragraph, lines, 0)
        {
            return None;
        }
        Some(line)
    }

    /// Bottom of any band or full-width square wrap overlapping the bordered first line at `self.y`.
    fn full_wrap_below_border(
        &self,
        size: &super::line::height::LineBox,
        after: Length,
        room: Length,
        now: Wrap,
    ) -> Option<Length> {
        self.band_below_with_room(size, after, room).or_else(|| {
            let wrap_after = if self.uses_modern_floating_layout() {
                Length::ZERO
            } else {
                after
            };
            let span = floating::LineWrap {
                top: self.y + room,
                band: self.wrap_band(size),
                step: size.step(),
                before: self.own_space_before + room,
                after: wrap_after,
            };
            match self.beside(span, now.normal, now.kept) {
                Some(floating::Beside::Below(bottom) | floating::Beside::Step(bottom)) => {
                    Some(bottom)
                }
                Some(floating::Beside::Line(..)) | None => None,
            }
        })
    }

    /// Clears stacked `wrapTopAndBottom` bands and full-width or stepped `wrapSquare` wraps
    /// iteratively until `self.y` either lands clear of every wrap or beside a `wrapSquare`
    /// drawing with horizontal room. Keeps `self.own_space_before` above the final cleared wrap.
    fn clear_stacked_wraps(
        &mut self,
        size: &super::line::height::LineBox,
        after: Length,
        now: Wrap,
    ) -> (Option<floating::NarrowedPiece>, Length, bool) {
        let space = self.own_space_before;
        let wrap_after = if self.uses_modern_floating_layout() {
            Length::ZERO
        } else {
            after
        };
        let mut moved = false;
        let mut last_below = self.y;
        loop {
            let next_bottom = if let Some(below) = self.band_below(size, after) {
                Some(below)
            } else {
                let span = floating::LineWrap {
                    top: self.y,
                    band: self.wrap_band(size),
                    step: size.step(),
                    before: self.own_space_before,
                    after: wrap_after,
                };
                match self.beside(span, now.normal, now.kept) {
                    Some(floating::Beside::Line(piece, below, line_steps, more)) => {
                        if moved {
                            self.own_space_before = Length::ZERO;
                        }
                        self.same_baseline = more;
                        return (Some(piece), below, line_steps);
                    }
                    Some(floating::Beside::Below(bottom) | floating::Beside::Step(bottom)) => {
                        Some(bottom)
                    }
                    None => None,
                }
            };
            let Some(bottom) = next_bottom.filter(|&b| b + space > self.y) else {
                break;
            };
            self.move_to(bottom + space);
            moved = true;
            last_below = bottom;
        }
        if moved {
            self.own_space_before = Length::ZERO;
        }
        (None, last_below, false)
    }

    /// Breaks the lines of a paragraph from `now.index` on again when a drawing that text
    /// flows beside narrows the line there, or when the line has passed the drawing.
    fn wrap_beside(
        &mut self,
        lines: &mut Vec<Line>,
        narrow: &mut Narrowed,
        now: Wrap,
        frame: &Frame,
        (props, mark): (&ParaProps, Option<FaceIndex>),
    ) {
        let Some(line) = lines.get(now.index) else {
            return;
        };
        self.same_baseline.clear();
        if clears(line) {
            self.clear_floats();
        }
        let last = now.index + 1 == lines.len();
        let size = self.line_box_of(line, (mark, last), props);
        let after = self.kept_after(props, last);
        let (mut wanted, below, line_steps) = self.clear_stacked_wraps(&size, after, now);
        let modern = self.uses_modern_floating_layout();
        wanted = choose_no_text_piece(line, wanted, &mut self.same_baseline, modern);
        let multi_piece = !self.same_baseline.is_empty();
        // In modern floating layout, beside a stepping (tight/through) wrap, or after exhausting
        // multiple pieces on the same baseline, an overflowing line leaves the wrap; beside a
        // single-piece square wrap in compatibility modes below 15, text splits in place.
        let can_drop = modern || line_steps || multi_piece;
        let drop_below = if line_steps {
            below
        } else {
            below + self.own_space_before
        };
        let tail = lines.get(now.index..).unwrap_or_default();
        let needs_fallback = wanted.is_some_and(|piece| {
            (multi_piece && rejects_piece(tail, piece.width, modern))
                || (can_drop && drop_below > self.y && overflows_piece(tail, piece.width, modern))
        });
        if narrow.get(now.index).copied().flatten() == wanted && !needs_fallback {
            return;
        }
        let pieces = Line::pieces(tail);
        let mut rest = self.break_for_piece(&pieces, frame, wanted, now.normal);
        // A piece that cannot hold one whole word stays empty, and the line goes on in the
        // next free piece on its baseline until one holds it or no free piece remains.
        if let Some(mut piece) = wanted {
            while !self.same_baseline.is_empty() && rejects_piece(&rest, piece.width, modern) {
                let next = self.same_baseline.remove(0);
                let more = std::mem::take(&mut self.same_baseline);
                narrow.truncate(now.index);
                lines.truncate(now.index + 1);
                rest = self.break_for_piece(&pieces, frame, Some(next), now.normal);
                self.same_baseline = more;
                piece = next;
                wanted = Some(next);
            }
            // A line beside a drawing that cannot hold one whole word, or (in modern floating
            // layout) a line of inline objects that no free piece holds, moves below the drawing.
            // In compatibility modes below 15, exhausting multiple pieces beside a square wrap
            // steps down by the line height rather than jumping directly to the wrap's bottom.
            if can_drop && drop_below > self.y && overflows_piece(&rest, piece.width, modern) {
                let (target, clear_before) = if !modern && !line_steps && size.step() > Length::ZERO
                {
                    (self.y + size.step(), true)
                } else {
                    (drop_below, false)
                };
                self.move_to(target);
                if clear_before {
                    self.own_space_before = Length::ZERO;
                }
                lines.truncate(now.index + 1);
                narrow.truncate(now.index);
                lines.splice(
                    now.index..,
                    break_part(&pieces, frame, now.normal, (false, Length::ZERO)),
                );
                self.wrap_beside(lines, narrow, now, frame, (props, mark));
                return;
            }
        }
        lines.truncate(now.index);
        narrow.truncate(now.index);
        narrow.extend(std::iter::repeat_n(wanted, rest.len()));
        lines.extend(rest);
    }

    /// Advances a forecast cursor `y` past stacked `wrapTopAndBottom` bands (when `check_bands`
    /// holds) and full-width `wrapSquare` wraps that leave no horizontal room for the line.
    fn advance_forecast_wraps(
        &self,
        mut y: Length,
        space_before: &mut Length,
        size: &super::line::height::LineBox,
        after: Length,
        now: Wrap,
        check_bands: bool,
    ) -> Length {
        let has_bands = check_bands && !self.bands.is_empty();
        if !has_bands && self.squares.is_empty() {
            return y;
        }
        let modern = self.uses_modern_floating_layout();
        let band_base = if modern {
            self.wrap_band(size)
        } else {
            size.height + after
        };
        let wrap_after = if modern { Length::ZERO } else { after };
        let space = *space_before;
        let mut moved = false;
        let column = (self.column.left, self.column.left + self.column.width);
        loop {
            let band = has_bands.then(|| {
                super::line::top_below_bands(&self.bands, column, y - space, space + band_base)
            });
            let next_bottom = band.flatten().or_else(|| {
                let span = floating::LineWrap {
                    top: y,
                    band: self.wrap_band(size),
                    step: size.step(),
                    before: space,
                    after: wrap_after,
                };
                match self.beside(span, now.normal, now.kept) {
                    Some(floating::Beside::Below(bottom) | floating::Beside::Step(bottom)) => {
                        Some(bottom)
                    }
                    _ => None,
                }
            });
            let Some(bottom) = next_bottom.filter(|&b| b + space > y) else {
                break;
            };
            y = bottom + space;
            moved = true;
        }
        if moved {
            *space_before = Length::ZERO;
        }
        y
    }

    /// The first line of a paragraph that has no room on the page where the paragraph starts,
    /// if the lines before it hold no page or column break. In the body, each line needs its
    /// room above the footnotes of the page, those of the lines before it and its own among
    /// them, as when the line is placed; the caller takes the recorded footnotes away again.
    fn first_break(
        &mut self,
        lines: &[Line],
        (frame, from, first_line): (&Frame, usize, usize),
        props: &ParaProps,
        mark: Option<FaceIndex>,
        limit: Option<Length>,
    ) -> Option<usize> {
        let had_part = self.page_notes.part.is_some();
        let flags = props.flags();
        let check_wraps = self.uses_modern_floating_layout() || flags.keep_lines;
        let mut y = self.y;
        let mut space_before = self.own_space_before;
        for (index, line) in lines.iter().enumerate() {
            let last = index + 1 == lines.len();
            let size = self.line_box_of(line, (mark, last), props);
            let after = self.kept_after(props, last);
            let first = index == 0 && self.page_has_no_line();
            let stays = self.empty_lines() == super::EmptyLines::Stay && line.placed.is_empty();
            if check_wraps && !stays {
                let line_index = from + index;
                let now = self.wrap_for(frame, (line_index, line_index == first_line), flags.bidi);
                y = self.advance_forecast_wraps(y, &mut space_before, &size, after, now, true);
            }
            let over = if let Some(limit) = limit {
                self.forecast_cell_over(line, (y, &size, after), (limit, first, had_part))
            } else {
                self.forecast_over(line, (y, &size, after), first)
            };
            if over && !first {
                return Some(index);
            }
            if line.breaks_page_or_column() {
                return None;
            }
            y += size.height;
            space_before = Length::ZERO;
        }
        None
    }

    /// Whether a line in a cell of a row that splits overflows its part's limit during widow
    /// control forecasting, accounting for the line's own footnotes (and splitting a footnote
    /// when part of it fits) unless the fragment defers part 0 footnotes.
    fn forecast_cell_over(
        &mut self,
        line: &Line,
        (y, size, after): (Length, &super::line::height::LineBox, Length),
        (limit, first, had_part): (Length, bool, bool),
    ) -> bool {
        let line_bottom = y + self.line_room(size, after);
        if self.fragment_defers_notes() {
            return line_bottom > limit;
        }
        if !had_part && self.page_notes.part.is_some() {
            return true;
        }
        let cur_limit = self.carry_limit().unwrap_or(limit);
        let (numbers, room) = self.new_notes(line);
        let slack = self.note_trailing_slack(&numbers);
        let over = line_bottom + room - slack > cur_limit;
        if over
            && !first
            && room > Length::ZERO
            && line_bottom <= cur_limit
            && let Some((with_part, part)) =
                self.split_part_for_limit(&numbers, line_bottom, cur_limit)
        {
            self.add_notes(numbers, with_part);
            self.keep_part(part);
            return false;
        }
        self.add_notes(numbers, room);
        over
    }

    /// Whether a line of the body at `y`, with the box `size` and the space `after`, has no
    /// room above the footnotes of the page, in a forecast: it records the line's footnotes.
    /// A line whose footnote goes on to the next page has room, and the lines after it have
    /// none. `first` is the first line of a page, which stays in any case.
    fn forecast_over(
        &mut self,
        line: &Line,
        (y, size, after): (Length, &super::line::height::LineBox, Length),
        first: bool,
    ) -> bool {
        let (numbers, room) = self.new_notes(line);
        if self.body_has_ended() {
            return true;
        }
        let slack = self.note_trailing_slack(&numbers);
        let over = self.lacks_room_at(y, size, after, room, slack);
        let part = if over && !first {
            self.split_part(&numbers, (y, size, after), Length::ZERO)
        } else {
            None
        };
        let Some((room, part)) = part else {
            self.add_notes(numbers, room);
            return over;
        };
        self.add_notes(numbers, room);
        self.keep_part(part);
        false
    }

    /// The line before which a page break must come so that neither the first nor the last
    /// line of the paragraph stands alone on a page, or so that a paragraph with
    /// `w:keepLines` stays whole. `None` means that the lines can break where they fill the
    /// page. `limit` is where the rest of a cell must end; without it the lines are the
    /// body's, which end above the footnotes of the page.
    fn widow_break(
        &mut self,
        lines: &[Line],
        (frame, first_line): (&Frame, usize),
        props: &ParaProps,
        mark: Option<FaceIndex>,
        limit: Option<Length>,
    ) -> Option<usize> {
        let flags = props.flags();
        let (widows, whole) = (flags.widow_control, flags.keep_lines);
        let tail = self.kept_tail.take();
        if !(widows || whole || tail.is_some()) || lines.len() < 2 {
            return None;
        }
        // The forecast records the footnotes of the lines, and the page gets its footnotes
        // back as they were before it.
        let notes = self.page_notes.clone();
        let first_break = self.first_break(lines, (frame, 0, first_line), props, mark, limit);
        let splits = self.forecast_splits(&notes);
        self.page_notes = notes;
        // A kept paragraph whose lines all fit leaves its last lines to the paragraph after it.
        if first_break.is_none() {
            return tail.map(|moved| lines.len().saturating_sub(moved));
        }
        if !(widows || whole) {
            return None;
        }
        // A line whose footnote goes on to the next page ends the body of its page. Widow
        // control moves that break down: the lines that it binds to the line stay.
        if splits && !whole {
            if let Some(first) = first_break {
                self.reserve_bound_lines(lines, (props, mark), first);
            }
            return None;
        }
        let first_break = first_break.filter(|index| *index > 0)?;
        widow_break_offset(first_break, lines.len(), whole)
    }

    /// Forecasts a widow/orphan (or `w:keepLines` when `from == 0`) break for the remaining lines
    /// `lines[from..]` after entering a new body column or page.
    fn widow_break_from_column(
        &mut self,
        lines: &[Line],
        (from, first_line): (usize, usize),
        frame: &Frame,
        props: &ParaProps,
        mark: Option<FaceIndex>,
    ) -> Option<usize> {
        let remaining = lines.get(from..)?;
        let flags = props.flags();
        let whole = from == 0 && flags.keep_lines;
        if !(flags.widow_control || whole) || remaining.len() < 2 {
            return None;
        }
        let notes = self.page_notes.clone();
        let first_break = self.first_break(remaining, (frame, from, first_line), props, mark, None);
        let splits = self.forecast_splits(&notes);
        self.page_notes = notes;
        if splits && !whole {
            if let Some(rel) = first_break {
                self.reserve_bound_lines(remaining, (props, mark), rel);
            }
            return None;
        }
        let rel = first_break.filter(|index| *index > 0)?;
        widow_break_offset(rel, remaining.len(), whole).map(|offset| from + offset)
    }

    /// The widow break that a paragraph of the lines `lines` starts with: the forecast of its
    /// start ([`Self::forced_break`]), in the column where it starts.
    fn widow_start(
        &mut self,
        lines: &[Line],
        frame: &Frame,
        props: &ParaProps,
        mark: Option<FaceIndex>,
    ) -> WidowBreak {
        let here = (self.output.pages.len(), self.column_index);
        let first_line = Line::first_index(lines, frame.breaking.leading_breaks);
        WidowBreak {
            line: self.forced_break(lines, (frame, first_line), props, mark),
            cell_part: self.filled_part(),
            column: (here, 0),
            forecast_column: here,
            overflow_widow: false,
            after_wraps: false,
            aligned_keep_wrap: false,
            first_line,
        }
    }

    /// Breaks the lines of a paragraph from `now.index` on again beside the drawings of the page
    /// ([`Self::wrap_beside`]), unless the line `keeps` its place: an empty line that stays, or
    /// a line that goes on on the baseline of the one before. A line that a drawing or a frame
    /// of the page before narrowed has its whole width again on a page without them. Where the
    /// target counts the lines as the drawings break them and they broke again in the body,
    /// widow control forecasts its break again from that line ([`Self::widow_break_from`]),
    /// and the break replaces the one of the paragraph's start, whose line numbers belong to
    /// the lines before; it applies to its line once the line has met the drawings of its
    /// place. Gives whether the line goes to the next page, with the last line, before it is
    /// placed.
    fn wrap_and_forecast(
        &mut self,
        (lines, narrow): (&mut Vec<Line>, &mut Narrowed),
        (now, frame): (Wrap, &Frame),
        (props, mark): (&ParaProps, Option<FaceIndex>),
        (widows, keeps, paragraph): (&mut WidowBreak, bool, crate::body::ParagraphId),
    ) -> bool {
        self.pre_wrap_column_end =
            (self.columns.len() > 1).then_some(self.y - self.own_space_before);
        let was = (lines.len(), narrow.get(now.index).copied().flatten());
        if keeps || self.skips_continuous_end_wrap(paragraph, lines, now.index) {
            return false;
        }
        self.align_keep_lines_to_wrap(
            lines,
            (now.index, now.first, false),
            (props, mark),
            &mut widows.aligned_keep_wrap,
        );
        if was.1.is_some() || !self.squares.is_empty() {
            self.wrap_beside(lines, narrow, now, frame, (props, mark));
            let broken = (lines.len(), narrow.get(now.index).copied().flatten()) != was;
            if broken {
                widows.first_line = Line::first_index(lines, frame.breaking.leading_breaks);
            }
            if broken
                && self.column.cell.is_none()
                && self.story.is_none()
                && super::decisions::widows_as_wrapped(&self.context.quirks)
            {
                self.forecast_after_wraps(lines, (frame, now.index), (props, mark), widows);
            }
        }
        if !widows.breaks_before(now.index, self.filled_part(), true) {
            return false;
        }
        self.break_before_line();
        self.pre_wrap_column_end = None;
        widows.line = None;
        true
    }

    /// Whether line `index` of `paragraph` is the empty last line of a continuous section end.
    fn skips_continuous_end_wrap(
        &self,
        paragraph: crate::body::ParagraphId,
        lines: &[Line],
        index: usize,
    ) -> bool {
        self.is_continuous_end_empty_line(paragraph, index + 1 == lines.len())
            && lines.get(index).is_some_and(|line| line.placed.is_empty())
    }

    /// Whether the last line (`last`) of body paragraph `paragraph` ends a section before a
    /// continuous section on the same page. When that line holds nothing, Word leaves it at its
    /// flow position without wrapping it around floating tables or drawings.
    pub(super) fn is_continuous_end_empty_line(
        &self,
        paragraph: crate::body::ParagraphId,
        last: bool,
    ) -> bool {
        self.column.cell.is_none()
            && self.story.is_none()
            && last
            && self.section_end_paragraph == Some((paragraph, true))
    }

    /// Forecasts the widow break of [`Self::wrap_and_forecast`] again from the line `from`,
    /// which a drawing has just broken again, with the lines as they now break.
    fn forecast_after_wraps(
        &mut self,
        lines: &[Line],
        (frame, from): (&Frame, usize),
        (props, mark): (&ParaProps, Option<FaceIndex>),
        widows: &mut WidowBreak,
    ) {
        let here = (self.output.pages.len(), self.column_index);
        let part_start = if here == widows.column.0 {
            widows.column.1
        } else {
            from
        };
        widows.line = self.widow_break_from(
            lines,
            (frame, from, part_start, widows.first_line),
            props,
            mark,
        );
        widows.cell_part = self.filled_part();
        widows.after_wraps = true;
    }

    /// The line before which widow control breaks the page, forecast again from the line
    /// `from` at the current place, after a drawing beside the lines has broken them again
    /// there; the lines from `part_start` on stand on the current page. Only the paragraph's
    /// last line counts: when it alone would go to the next page, the line before it goes too,
    /// if that leaves two lines on the page where the paragraph starts, or one on a later page.
    /// `None` means that the lines break where they fill the page.
    fn widow_break_from(
        &mut self,
        lines: &[Line],
        (frame, from, part_start, first_line): (&Frame, usize, usize, usize),
        props: &ParaProps,
        mark: Option<FaceIndex>,
    ) -> Option<usize> {
        let flags = props.flags();
        if !flags.widow_control || flags.keep_lines {
            return None;
        }
        // The forecast records the footnotes of the lines, and the page gets its footnotes
        // back as they were before it.
        let notes = self.page_notes.clone();
        let first_break = self.first_break(
            lines.get(from..)?,
            (frame, from, first_line),
            props,
            mark,
            None,
        );
        let splits = self.forecast_splits(&notes);
        self.page_notes = notes;
        let at = from + first_break.filter(|_| !splits)?;
        let least = if part_start == 0 { WIDOW_LINES } else { 1 };
        let moved = at.checked_sub(1)?;
        let alone = at + 1 == lines.len();
        (alone && moved >= from && moved.saturating_sub(part_start) >= least).then_some(moved)
    }

    /// Draws the top border of a paragraph whose first lines are `lines` and adds its width
    /// and space to the paragraph. A target can place the line of a paragraph of single or
    /// at-least spacing from the rounded text edge below it, in every story
    /// ([`Layout::top_line_from_text_edge`]). Otherwise, above a first line whose at-least
    /// minimum sets its height, the line stands on the text's single line
    /// ([`Layout::on_ascent_shift`]), and above any other first line, in every story, a target
    /// can place the line with the paragraph's start and the border's room rounded apart
    /// ([`Layout::top_line_rounded_apart`]). In the body above a first line without extra
    /// room, it returns the line's top where a target places the line from the text edge or
    /// rounded apart: the side lines of a box start there. It also returns the line's bottom as drawn, where the
    /// paragraph's fill can start ([`crate::grid::Device::fill_edge`]) and where the corner pieces of the
    /// box's side lines end ([`Layout::side_lines`]).
    fn top_border(
        &mut self,
        (lines, mark_face): (&[Line], Option<FaceIndex>),
        props: &ParaProps,
        border: Border,
    ) -> (Option<Length>, Length) {
        let first = lines
            .first()
            .map(|line| self.line_box_of(line, (mark_face, lines.len() == 1), props));
        let least = first.filter(|size| size.least_extra() > Length::ZERO);
        if let Some(size) = self.device.text_edge_line(line_spacing(props), first) {
            let held = if lines.len() == 1 {
                self.held_borders.bottom
            } else {
                Length::ZERO
            };
            let (top, inner) = self.top_line_from_text_edge((&size, held), props, border);
            let sides = (least.is_none() && self.story.is_none()).then_some(top);
            return (sides, inner);
        }
        if super::decisions::multiple_top_from_text_edge(&self.context.quirks, line_spacing(props))
        {
            let (top, inner) = self.multiple_top_line(props, border);
            return (self.story.is_none().then_some(top), inner);
        }
        if least.is_none()
            && let Some((top, inner)) = self.top_line_rounded_apart(props, border)
        {
            return (self.story.is_none().then_some(top), inner);
        }
        let shift = least.map_or(Length::ZERO, |size| self.on_ascent_shift(&size, border));
        self.y += shift;
        let (_, inner) = self.border_line(props, border, true);
        self.y -= shift;
        (None, inner)
    }

    /// How far below the place before a top border its line lies, above a first line of the box
    /// `size` with extra room from an at-least minimum, where the line does not lie from the
    /// rounded text edge: it stands on the text's single line, the line's baseline as the page
    /// places it less the line's ascent and the border's width and space rounded to the device
    /// together.
    fn on_ascent_shift(&self, size: &super::line::height::LineBox, border: Border) -> Length {
        let rule = border.total_width() + border.space;
        let space = SpaceBefore::of(self.first_space_before, self.own_space_before);
        let at = (self.y + rule, space);
        let (ties, box_top) = (self.ties(), self.box_top(at));
        let base = super::line::height::placed_baseline(
            &self.device,
            at,
            size,
            (ties, box_top),
            (self.y_rest, None),
        );
        base - self.device.snap(size.ascent + rule) - self.y
    }

    /// Draws a paragraph's bottom border line, lengthens the last bar of a list to it, and
    /// returns the line's top as drawn, where the paragraph's fill can end
    /// ([`crate::grid::Device::fill_edge`]) and where the corner pieces of the box's side lines start
    /// ([`Layout::side_lines`]). A target can place
    /// the line of a paragraph of single or at-least spacing whose last line has the box `last`
    /// from the rounded text edge above it ([`Layout::bottom_line_from_text_edge`]), with the
    /// space after that follows the paragraph where the target joins it
    /// ([`super::decisions::bottom_border_space_after_joined`]), and the
    /// line of a paragraph of multiple spacing above single spacing whose last line's baseline
    /// that spacing places from the rounded text edge with the part that the spacing adds below
    /// the text and the space after that follows the paragraph
    /// ([`super::decisions::multiple_bottom_from_text_edge`]).
    fn bottom_border(
        &mut self,
        props: &ParaProps,
        border: Border,
        last: Option<super::line::height::LineBox>,
    ) -> Length {
        let above = self.y;
        let spacing = line_spacing(props);
        let multiple = last.filter(|size| {
            size.multiple
                && super::decisions::multiple_bottom_from_text_edge(&self.context.quirks, spacing)
        });
        let inner = if let Some(size) = self.device.text_edge_line(spacing, last) {
            let joined = super::decisions::bottom_border_space_after_joined(&self.context.quirks);
            let after = if joined {
                self.kept_after(props, true)
            } else {
                Length::ZERO
            };
            self.bottom_line_from_text_edge(&size, props, border, (Length::ZERO, after))
        } else if let Some(size) = multiple {
            // The space after that follows the line joins the border's width and space.
            let after = self.kept_after(props, true);
            self.bottom_line_from_text_edge(&size, props, border, (size.multiple_extra(), after))
        } else {
            self.border_line(props, border, false).1
        };
        self.lengthen_last_bar(self.y - above);
        inner
    }

    /// The whole dots between a paragraph's rounded outer edge and its rounded text edge, next
    /// to a line of the box `line_box` on the side `side`, with the border's width and space
    /// `rule`. Below a top border: `rule` with the line's extra room from an at-least minimum
    /// above the text, rounded to the nearest dot, but no more than the line's height with
    /// `rule` and the bottom border's room that the side names, rounded to the nearest dot, less
    /// the line's ascent and descent, each rounded to the nearest dot. Above a bottom border, with the part `below` of the line below its text
    /// that the side names: `rule` with `below`, rounded to the nearest dot, less `below`
    /// rounded to the nearest dot, but no more than the line's height with `rule`, rounded to
    /// the nearest dot, less its extra room, `below`, its ascent and its descent, each rounded
    /// to the nearest dot.
    fn text_edge_room(
        &self,
        line_box: &super::line::height::LineBox,
        rule: Length,
        side: TextEdgeSide,
    ) -> Length {
        let device = self.device;
        let extra = line_box.least_extra();
        let glyphs = device.snap(line_box.ascent) + device.snap(line_box.descent);
        let (outer, line) = match side {
            TextEdgeSide::Top(held) => (
                device.snap(rule + extra),
                device.snap(rule + line_box.height + held) - glyphs,
            ),
            TextEdgeSide::Bottom(below) => (
                device.snap(rule + below) - device.snap(below),
                device.snap(rule + line_box.height)
                    - device.snap(extra)
                    - device.snap(below)
                    - glyphs,
            ),
        };
        outer.min(line)
    }

    /// Draws a paragraph's top border line from the rounded text edge below it, under
    /// `BorderTextEdge::Rounded`, above a first line of the box `size` that holds the room
    /// `held` of the paragraph's bottom border below its text: the place before the border
    /// rounded to the nearest dot, plus the whole dots of [`Self::text_edge_room`], less
    /// the border's space and each of its lines and gaps rounded down to whole dots, a line or a
    /// gap at least one dot. It adds the border's width and space to the paragraph and returns
    /// the top and the bottom of the line as drawn.
    fn top_line_from_text_edge(
        &mut self,
        (size, held): (&super::line::height::LineBox, Length),
        props: &ParaProps,
        border: Border,
    ) -> (Length, Length) {
        let rule = border.total_width() + border.space;
        let room = self.text_edge_room(size, rule, TextEdgeSide::Top(held));
        let edge = self.device.snap(self.y) + room;
        self.top_line_above(edge, props, border)
    }

    /// Draws a paragraph's top border line of multiple spacing from the rounded text edge,
    /// under `MultipleTopBorder::FromTextEdge`: the place before the border rounded to the
    /// nearest dot, plus the border's width and space rounded to the nearest dot, less the
    /// border's space and each of its lines and gaps rounded down to whole dots, a line or a gap
    /// at least one dot. It adds the border's width and space to the paragraph and returns the
    /// top and the bottom of the line as drawn.
    fn multiple_top_line(&mut self, props: &ParaProps, border: Border) -> (Length, Length) {
        let edge = self.device.snap(self.y) + self.device.snap(border.total_width() + border.space);
        self.top_line_above(edge, props, border)
    }

    /// Draws a paragraph's top border line above the text edge `edge`: the border's space and
    /// each of its lines and gaps rounded down to whole dots, a line or a gap at least one dot,
    /// stack up from it. It adds the border's width and space to the paragraph and returns the
    /// top and the bottom of the line as drawn.
    fn top_line_above(
        &mut self,
        edge: Length,
        props: &ParaProps,
        border: Border,
    ) -> (Length, Length) {
        let rule = border.total_width() + border.space;
        let edges = self.border_edges(props);
        let parts = self.drawn_parts(border);
        let room = parts.iter().copied().sum::<Length>() + self.device.floor(border.space);
        let top = edge - room;
        let bottom = self.stacked_lines(&parts, edges, top, border);
        self.y += rule;
        (top, bottom)
    }

    /// Draws a paragraph's bottom border line from the rounded text edge above it, under
    /// `BorderTextEdge::Rounded` or `MultipleBottomBorder::FromTextEdge`, below a last line of
    /// the box `size` whose part `below` lies below its text, with the space `after` that
    /// follows the paragraph joining the border's space and width (0 where it does not join
    /// them): the place below the border's space and width and `after` rounded to the nearest
    /// dot, less the whole dots of [`Self::text_edge_room`] of the three, plus the border's
    /// space rounded down to whole dots, from where its lines and gaps stack down, each rounded
    /// down to whole dots, a line or a gap at least one dot. It adds the border's space and
    /// width to the paragraph and returns the line's top as drawn.
    fn bottom_line_from_text_edge(
        &mut self,
        size: &super::line::height::LineBox,
        props: &ParaProps,
        border: Border,
        (below, after): (Length, Length),
    ) -> Length {
        let rule = border.space + border.total_width();
        let room = self.text_edge_room(size, rule + after, TextEdgeSide::Bottom(below));
        let edge = self.device.snap(self.y + rule + after) - room;
        let top = edge + self.device.floor(border.space);
        let edges = self.border_edges(props);
        let parts = self.drawn_parts(border);
        self.stacked_lines(&parts, edges, top, border);
        self.y += rule;
        top
    }

    /// Draws a paragraph's top border line under `TopBorderPlace::RoundedApart`: the place
    /// where the paragraph starts, above its own space before, rounded to the nearest dot, plus
    /// that space before and the border's width and space rounded together to the nearest dot,
    /// less the border's space and each of its lines and gaps rounded down to whole dots, a line
    /// or a gap at least one dot ([`crate::grid::Device::rounded_apart_top`]). It adds the
    /// border's width and space to the paragraph and returns the top and the bottom of the line
    /// as drawn, and `None` on a target that places the line otherwise.
    fn top_line_rounded_apart(
        &mut self,
        props: &ParaProps,
        border: Border,
    ) -> Option<(Length, Length)> {
        let parts = self.drawn_parts(border);
        let before = self.own_space_before;
        let top = self
            .device
            .rounded_apart_top((self.y - before, before), border, &parts)?;
        let edges = self.border_edges(props);
        let bottom = self.stacked_lines(&parts, edges, top, border);
        self.y += border.total_width() + border.space;
        Some((top, bottom))
    }

    /// The lines and gaps of `border` as drawn when they are stacked: each rounded down to whole
    /// dots, a line or a gap at least one dot. The lines of a border whose lines touch have no
    /// gaps between them ([`Border::touches`]).
    fn drawn_parts(&self, border: Border) -> Vec<Length> {
        box_corners::drawn_parts_of(&self.device, border)
    }

    /// The thickness of a paragraph border's line as drawn: rounded down to whole device dots,
    /// and at least one.
    fn border_thickness(&self, thickness: Length) -> Length {
        self.device.line_thickness(thickness, LineRounding::Down)
    }

    /// Draws the lines of `parts`, a line, a gap, a line and so on, stacked down from `top`
    /// between the ends `left` and `right`, each line in its color of the lines of `border` and
    /// with its dashes ([`Self::push_across_line`]), and returns the place below the last part.
    fn stacked_lines(
        &mut self,
        parts: &[Length],
        (left, right): (Length, Length),
        top: Length,
        border: Border,
    ) -> Length {
        let colors = border.line_colors();
        let mut y = top;
        for (index, size) in parts.iter().enumerate() {
            if index % 2 == 0 {
                let line = Rect {
                    x: left,
                    y,
                    width: right - left,
                    height: *size,
                    color: colors.get(index / 2).copied().unwrap_or(Rgb::BLACK),
                };
                self.push_across_line(&line, border.dash);
            }
            y += *size;
        }
        y
    }

    /// Draws `line`, a paragraph border's line across, with the dashes `dash`
    /// ([`Self::push_border_piece`]). Where the target draws the dashes and they keep a square at
    /// each end of the line ([`squares_at_ends`]), each end is a square as long as the line is
    /// high, drawn whole, and the dashes lie between them.
    fn push_across_line(&mut self, line: &Rect, dash: Option<DashStyle>) {
        let drawn = super::decisions::paragraph_dash(&self.context.quirks, dash);
        let side = line.height;
        if !squares_at_ends(drawn) || line.width <= side * 2 {
            self.push_border_piece(line, dash, Direction::Across);
            return;
        }
        let square = |x: Length| Rect {
            x,
            width: side,
            ..*line
        };
        self.items.push(Item::Rect(square(line.x)));
        let between = Rect {
            x: line.x + side,
            width: line.width - side * 2,
            ..*line
        };
        self.push_border_piece(&between, dash, Direction::Across);
        self.items
            .push(Item::Rect(square(line.x + line.width - side)));
    }

    /// Draws `piece`, a piece of a paragraph border's line that runs in `direction`, as the
    /// dashes `dash` from its left or top end where the target draws a line of a dash style as
    /// its dashes ([`super::decisions::paragraph_dash`]), and else whole. A piece whose dashes
    /// would take the page's items beyond `MAX_DASHED_PAGE_ITEMS` is drawn whole, with the
    /// warning `limit-reached`.
    fn push_border_piece(&mut self, piece: &Rect, dash: Option<DashStyle>, direction: Direction) {
        for item in self.border_piece(piece, dash, direction) {
            self.items.push(item);
        }
    }

    /// The items of `piece`, a piece of a paragraph border's line that runs in `direction`,
    /// drawn as [`Self::push_border_piece`] draws it.
    fn border_piece(
        &mut self,
        piece: &Rect,
        dash: Option<DashStyle>,
        direction: Direction,
    ) -> Vec<Item> {
        let dash = super::decisions::paragraph_dash(&self.context.quirks, dash);
        let edges = Edges {
            left: piece.x,
            top: piece.y,
            right: piece.x + piece.width,
            bottom: piece.y + piece.height,
        };
        let (item, limited) =
            drawn_piece(edges, (dash, piece.color), direction, self.items.count());
        if limited {
            self.output.warnings.push(crate::Warning::LimitReached {
                part: (*self.body_part).clone(),
                limit: crate::warnings::Limit::DashedItems,
            });
        }
        vec![item]
    }

    /// The rooms of the top border, `top` (its width and space), and of the bottom border,
    /// `bottom`, of the paragraph `paragraph` that the boxes of its first and its last line hold
    /// as space before and after: both under `BorderSpace::Held` outside table cells, and none
    /// otherwise ([`crate::grid::Device::held_border_room`]); the room that the last line needs
    /// for the bottom border at the foot of a page outside table cells
    /// ([`super::decisions::foot_border_room`]); and the frame's bottom, down to which the box of
    /// its last line reaches when it is the last paragraph of a frame whose last paragraph's box
    /// reaches there.
    fn held_borders_of(
        &self,
        paragraph: crate::body::ParagraphId,
        (top, border): (Length, Option<Border>),
    ) -> HeldBorders {
        let in_cell = self.column.cell.is_some();
        let (top, bottom) = self.device.held_border_room(in_cell, (top, border));
        // A table's rows, not its paragraphs' lines, find the page in a cell.
        let foot = if in_cell {
            Length::ZERO
        } else {
            super::decisions::foot_border_room(&self.context.quirks, border)
        };
        let reach = match self.story.as_ref().map(|story| &story.kind) {
            Some(StoryKind::Frame {
                last_box: Some(last),
                ..
            }) if last.paragraph == paragraph => Some(last.reach),
            _ => None,
        };
        HeldBorders {
            top,
            bottom,
            foot,
            reach,
        }
    }

    /// The top, bottom and between lines that a paragraph with `props` of the group `group`
    /// draws ([`Group::lines`], [`Group::between`]). It holds the rooms of its top and bottom
    /// lines in its line boxes ([`Self::held_borders_of`]), and takes its first line of `lines`
    /// to the next page when it does not fit with the room of its top or between line
    /// ([`Self::first_leaves_page`]).
    fn border_lines(
        &mut self,
        paragraph: &Paragraph,
        group: &Group,
        props: &ParaProps,
        (lines, frame, mark_face, anchors, later): (
            &[Line],
            &Frame,
            Option<FaceIndex>,
            bool,
            &[usize],
        ),
    ) -> (Option<Border>, Option<Border>, Option<Border>) {
        let (top, bottom) = group.lines(props);
        let between = group.between(props);
        let room = top.map_or(Length::ZERO, |b| b.total_width() + b.space);
        self.held_borders = self.held_borders_of(paragraph.id, (room, bottom));
        self.clear_reserve();
        let between_room = between.map_or(Length::ZERO, |b| b.total_width() + b.space + b.space);
        self.first_leaves_page(
            paragraph,
            lines,
            frame,
            props,
            mark_face,
            (anchors, room + between_room, later),
        );
        (top, bottom, between)
    }

    /// Draws the line between a paragraph and the one before it in their group, `border`, and
    /// adds its space, its width and its space again to the paragraph above its first line. The
    /// line lies its space below the space after of the paragraph before, and the paragraph's own
    /// space before lies below the line's second space. At the top of a column the line lies at
    /// the column's top, without the space above it. It gives the line's top and bottom edges as
    /// drawn.
    fn between_line(
        &mut self,
        props: &ParaProps,
        border: Border,
        moved_below_wrap: bool,
    ) -> (Length, Length) {
        let above = self.y - self.own_space_before;
        let space = if moved_below_wrap || above <= self.column_top {
            Length::ZERO
        } else {
            border.space
        };
        let end = self.y + space + border.total_width() + border.space;
        self.y = above + space;
        let edges = self.border_line(props, border, true);
        self.y = end;
        edges
    }

    /// Draws a paragraph border line and adds its space and width to the paragraph. Above the
    /// text the line comes first, and below the text the space comes first. It returns the
    /// line's edges as drawn, the one away from the text and the one on the text's side: above
    /// the text the top of its highest part and the bottom of its lowest part, and below it the
    /// bottom of its lowest part and the top of its highest part.
    fn border_line(&mut self, props: &ParaProps, border: Border, above: bool) -> (Length, Length) {
        let edges = self.border_edges(props);
        if above {
            self.y += border.shadow_width();
        } else {
            self.y += border.space;
        }
        let stacked = if above {
            None
        } else {
            self.device
                .stacked_bottom_top(self.y, border.parts.sizes().len())
        };
        let line_edges = if let Some(top) = stacked {
            let parts = self.drawn_parts(border);
            (self.stacked_lines(&parts, edges, top, border), top)
        } else {
            self.nearest_lines(border, edges, above)
        };
        if above {
            self.y += border.width + border.space;
        } else {
            self.y += border.total_width();
        }
        line_edges
    }

    /// Draws the lines of `border` from the place `self.y`, each at its own offset rounded to the
    /// nearest dot, between the ends `left` and `right`, and returns the line's edges as drawn,
    /// the one away from the text and the one on the text's side, as [`Self::border_line`] does. The lines of a border whose lines touch
    /// stack from the nearest dot of `self.y` ([`Border::touching_lines`]).
    fn nearest_lines(
        &mut self,
        border: Border,
        (left, right): (Length, Length),
        above: bool,
    ) -> (Length, Length) {
        let lines: Vec<(Length, Length)> = if border.touches() {
            let top = self.device.snap(self.y);
            border
                .touching_lines(|thickness| self.border_thickness(thickness))
                .into_iter()
                .map(|(offset, height)| (top + offset, height))
                .collect()
        } else {
            border
                .lines()
                .into_iter()
                .map(|(offset, thickness)| {
                    (
                        self.device.snap(self.y + offset),
                        self.border_thickness(thickness),
                    )
                })
                .collect()
        };
        let mut drawn: Option<(Length, Length)> = None;
        for ((y, height), color) in lines.into_iter().zip(border.line_colors()) {
            let line = Rect {
                x: left,
                y,
                width: right - left,
                height,
                color,
            };
            self.push_across_line(&line, border.dash);
            drawn = Some(drawn.map_or((y, y + height), |(top, bottom)| {
                (top.min(y), bottom.max(y + height))
            }));
        }
        let (top, bottom) = drawn.unwrap_or((self.y, self.y));
        if above { (top, bottom) } else { (bottom, top) }
    }

    /// The left and right ends of a paragraph's text, at its indents: the column's edges moved
    /// in by the side indents, and out on the side where a hanging first line starts. They are
    /// not on the device grid.
    fn indented_ends(&self, props: &ParaProps) -> (Length, Length) {
        let (left, width) = (self.column.left, self.column.width);
        let (left_outer, right_outer) = outer_indents(props);
        (left + left_outer, left + width - right_outer)
    }

    /// The dot of the end `x` of a right-to-left paragraph in the body, where a right-to-left
    /// line of the paragraph would start there: such a line takes its place on the device
    /// grid from the column's right edge, as `right_edge_shift` gives it, so the end lies the
    /// dot of that edge less the end's distance from it, rounded as a line's start. On a
    /// target whose glyphs take the edge steps, the line's glyphs lie
    /// `params::RIGHT_TO_LEFT_LINE_DOTS` further right, and so does the end.
    fn right_to_left_end(&self, x: Length) -> Length {
        let right = self.column.left + self.column.width;
        let shift = match self.device.advances() {
            crate::grid::Advances::RightEdge { .. } => {
                self.device.dots(crate::params::RIGHT_TO_LEFT_LINE_DOTS)
            }
            crate::grid::Advances::PdfSteps => Length::ZERO,
        };
        let start = self.device.line_start(right - x);
        self.device.snap(right) - self.device.snap(start) + shift
    }

    /// The left and right ends of a paragraph's top and bottom lines, which are also the inner
    /// edges of its side lines. They reach past both indents, with their ends on the device
    /// grid, and a side line lies its space further out, rounded down to whole device dots.
    fn border_edges(&self, props: &ParaProps) -> (Length, Length) {
        let c = &self.column;
        let reach = self.device.floor(BORDER_REACH);
        // In the body, each end lands on the dot where a line of the paragraph would start
        // there: the dot of the column's edge, and past it the indented offset, rounded as a
        // line's start; in a right-to-left paragraph, from the column's right edge. A table
        // cell keeps the nearest dot of the end itself.
        let dot = self.column_dot();
        let right_to_left = props.flags().bidi;
        let edge = |x: Length| {
            if c.cell.is_some() {
                self.device.snap(x)
            } else if right_to_left {
                self.right_to_left_end(x)
            } else {
                dot + self.device.snap(self.device.line_start(x - c.left))
            }
        };
        let space =
            |side: Option<Border>| side.map_or(Length::ZERO, |b| self.device.floor(b.space));
        let borders = props.borders().unwrap_or_default();
        let (left, right) = self.indented_ends(props);
        (
            edge(left) - reach - space(borders.left),
            edge(right) + reach + space(borders.right),
        )
    }

    /// Draws the side lines of a paragraph's border from `top` down to the paragraph's end,
    /// outside the ends of its top and bottom lines. On a paragraph that runs onto another
    /// page, they start at the top of the last page's column, as the shading does. Each side
    /// line ends its corner pieces at the bottom of `top_line`, the top line that the paragraph
    /// drew on the page of `top`, and at the top of `bottom_line`, its bottom line
    /// ([`Self::side_pieces`]). Where the target joins the sides with the top and bottom lines
    /// at the corners, [`Self::nested_side_lines`] draws them.
    fn side_lines(
        &mut self,
        (page, top, top_line): SidesFrom,
        props: &ParaProps,
        bottom_line: Option<BoxLine>,
    ) {
        let Some(borders) = props.borders() else {
            return;
        };
        let (top, top_line) = if self.output.pages.len() == page {
            (top, top_line)
        } else {
            (self.column_top, None)
        };
        if super::decisions::nested_box_corners(&self.context.quirks) {
            self.nested_side_lines((top, top_line), props, bottom_line);
            return;
        }
        let top_inner = top_line.map(|line| line.inner);
        let bottom_inner = bottom_line.map(|line| line.inner);
        let (left, right) = self.border_edges(props);
        let sides = [(borders.left, left, -1), (borders.right, right, 1)];
        for (border, inner, outward) in sides {
            let Some(border) = border else { continue };
            let (y, end) = (self.device.snap(top), self.device.snap(self.y));
            for ((x, width), color) in self
                .side_line_places(border, inner, outward)
                .into_iter()
                .zip(border.line_colors())
            {
                let line = Rect {
                    x,
                    y,
                    width,
                    height: end - y,
                    color,
                };
                self.side_pieces(&line, border.dash, (top_inner, bottom_inner));
            }
        }
    }

    /// The left edge and the width of each line of the side `border` of a paragraph's box
    /// whose inner edge is `inner`, on the left side for an `outward` below 0. The left line's
    /// offsets count from its inner edge, on the right; the lines of a border whose lines touch
    /// stack out from it.
    fn side_line_places(
        &self,
        border: Border,
        inner: Length,
        outward: i32,
    ) -> Vec<(Length, Length)> {
        if border.touches() {
            let lines = border.touching_lines(|thickness| self.border_thickness(thickness));
            let width: Length = lines.iter().map(|(_, width)| *width).sum();
            lines
                .into_iter()
                .map(|(offset, line)| {
                    let x = if outward < 0 {
                        inner - width + offset
                    } else {
                        inner + offset
                    };
                    (x, line)
                })
                .collect()
        } else if outward < 0 {
            border
                .lines_from_end()
                .into_iter()
                .map(|(offset, thickness)| {
                    let width = self.border_thickness(thickness);
                    (inner - offset - width, width)
                })
                .collect()
        } else {
            border
                .lines()
                .into_iter()
                .map(|(offset, thickness)| (inner + offset, self.border_thickness(thickness)))
                .collect()
        }
    }

    /// Draws `line`, a side line of a paragraph's box, with the dashes `dash`. Where the target
    /// draws them ([`super::decisions::paragraph_dash`]), the line is drawn in pieces: a corner
    /// piece from its top down to `top_inner`, the bottom of the box's top line as drawn, and
    /// one from `bottom_inner`, the top of its bottom line as drawn, down to its end, each drawn
    /// whole where the paragraph drew that line, and between them its dashes from the top
    /// ([`Self::push_border_piece`]). Elsewhere the line is drawn whole, or as its waves where it
    /// shows them.
    fn side_pieces(
        &mut self,
        line: &Rect,
        dash: Option<DashStyle>,
        (top_inner, bottom_inner): (Option<Length>, Option<Length>),
    ) {
        let drawn = super::decisions::paragraph_dash(&self.context.quirks, dash);
        if !drawn.is_some_and(DashStyle::breaks_line) {
            self.push_border_piece(line, dash, Direction::Down);
            return;
        }
        let (top, bottom) = (line.y, line.y + line.height);
        let upper = top_inner.map_or(top, |inner| inner.max(top).min(bottom));
        let lower = bottom_inner.map_or(bottom, |inner| inner.max(upper).min(bottom));
        let band = |from: Length, to: Length| Rect {
            y: from,
            height: to - from,
            ..*line
        };
        if upper > top {
            self.items.push(Item::Rect(band(top, upper)));
        }
        if lower > upper {
            self.push_border_piece(&band(upper, lower), dash, Direction::Down);
        }
        if bottom > lower {
            self.items.push(Item::Rect(band(lower, bottom)));
        }
    }

    /// Whether the paragraph being laid out lies in a table cell, a frame or a text box.
    fn in_cell_frame_or_text_box(&self) -> bool {
        self.column.cell.is_some()
            || matches!(
                self.story.as_ref().map(|story| &story.kind),
                Some(super::StoryKind::Frame { .. } | super::StoryKind::TextBox { .. })
            )
    }

    /// Opens the fills entry of a shaded paragraph, before its items. In a table cell, a
    /// drawings entry comes before it, which takes the drawings behind the text that the
    /// paragraph anchors, so that its fill lies above them.
    fn open_paragraph_fill(&mut self, props: &ParaProps) -> Option<FillsEntry> {
        let shaded = paragraph_fill(props).is_some();
        self.drawings_under_fill =
            (shaded && self.column.cell.is_some()).then(|| self.items.open_drawings());
        shaded.then(|| self.items.open_fills())
    }

    /// The left and right ends of the shading of a paragraph with `props`. In the body, it reaches
    /// as far as the top and bottom lines, whether the paragraph has them or not. In a table cell,
    /// it fills between the indents, and out to a side's border. Beside a left border alone, the
    /// target can lay it as without side borders
    /// ([`super::decisions::left_border_fill_past_indent`]).
    fn fill_ends(&self, props: &ParaProps) -> (Length, Length) {
        let borders = props.borders().unwrap_or_default();
        let (has_left, has_right) = (borders.left.is_some(), borders.right.is_some());
        if has_left
            && !has_right
            && super::decisions::left_border_fill_past_indent(&self.context.quirks)
        {
            let mut plain = props.clone();
            plain.drop_borders();
            return self.border_edges(&plain);
        }
        let edges = self.border_edges(props);
        if self.column.cell.is_none() {
            return edges;
        }
        let ends = self.indented_ends(props);
        (
            if has_left { edges.0 } else { ends.0 },
            if has_right { edges.1 } else { ends.1 },
        )
    }

    /// Fills the area of a paragraph with its shading, under its text: across to the ends of
    /// its top and bottom border lines, whether it has them or not, and down from below its
    /// space before to the end of its last line. A side with a border fills out to it, over
    /// the border's space. In a table cell, the fill keeps to the indents on a side without a
    /// border. A part of the paragraph on an earlier page or column is filled when the target
    /// draws each part of it, and stays unfilled when it draws the last part only.
    ///
    /// The fill goes from `top` into the paragraph's fills entry `entry` on the page `page`,
    /// down to `bottom` when it is given and to the paragraph's end otherwise. When the
    /// paragraph ends on a later page, or in a later part of a cell of a row that splits, the
    /// fill of its last part goes into the page's own fills, before all the page's items, from
    /// the top of that page or part. In a table cell, the fill lies above the drawings behind
    /// the text that the paragraph anchors, which its drawings entry holds.
    ///
    /// A fill that starts on the page and in the column of the fill of the shaded paragraph
    /// right before, in the same border group, meets it as the target does, as `above` says
    /// ([`super::decisions::next_fill_reach`]). It gives the fill as it lies, or none for a
    /// paragraph without a fill.
    fn fill_paragraph(
        &mut self,
        (entry, page, top): FillFrom,
        (bottom, above): (Option<Length>, Option<FillMeet>),
        props: &ParaProps,
    ) -> Option<FillAbove> {
        self.drawings_under_fill = None;
        let color = paragraph_fill(props)?;
        let part_top = entry
            .filter(|entry| !self.items.holds_fills(*entry))
            .and_then(|_| self.part_top());
        let (entry, top) = match part_top {
            _ if self.output.pages.len() != page => (None, self.column_top),
            Some(part_top) => (None, part_top),
            None => (entry, top),
        };
        let (left, right) = self.fill_ends(props);
        // The fill's top and bottom lie on the nearest dots, as the border lines do, so that a
        // fill right below a line starts at the line's lower edge.
        let (y, bottom) = (
            self.device.snap(top),
            self.device.snap(bottom.unwrap_or(self.y)),
        );
        let mut rect = Rect {
            x: left,
            y,
            width: right - left,
            height: bottom - y,
            color,
        };
        let at = (self.output.pages.len(), self.column_index);
        let group = border_group(props);
        self.meet_fill_above(
            above.filter(|meet| meet.above.group == group),
            (&mut rect, top),
            (at, page == at.0 && part_top.is_none()),
        );
        // The fill of an empty paragraph on the page that a page break began keeps a section
        // from starting on that page no more than its line number does.
        let only_empty = self.page_from_break == Some(self.output.pages.len())
            && self.items.count() == self.break_numbers.0;
        let place = self
            .items
            .put_paragraph_fill(entry, Item::Rect(rect.clone()));
        if only_empty {
            self.break_numbers.0 = self.items.count();
        }
        place.map(|place| FillAbove {
            place,
            at,
            rect,
            group,
        })
    }

    /// Lets the fill of the shaded paragraph right before, of the same border group, and the
    /// fill `next` of the paragraph after it, whose top before it lies on a dot is `top`, meet
    /// as the target does ([`super::decisions::next_fill_reach`]), as `above` says, when `next`
    /// starts on its paragraph's first page (`starts`) and the fill above lies on the page and
    /// in the column of `next`, `at`. At a line between them, the fill above reaches down to
    /// the line's top edge, and in a table cell, a frame or a text box to the end of its space
    /// after, and `next` starts below the line already. Else they meet where the space after of
    /// the paragraph above ends, the paragraph's own space before above `top`: the fill above
    /// reaches down to there, and `next` reaches up to there.
    fn meet_fill_above(
        &mut self,
        above: Option<FillMeet>,
        (next, top): (&mut Rect, Length),
        (at, starts): ((usize, usize), bool),
    ) {
        let Some(meet) = above.filter(|meet| starts && meet.above.at == at) else {
            return;
        };
        let (space_end, next_top) = meet.line_between.map_or_else(
            || {
                let end = self.device.snap(top - meet.own_before);
                (end, end)
            },
            |end| (end, next.y),
        );
        if let Some(end) =
            super::decisions::next_fill_reach(&self.context.quirks, &meet.above.rect, space_end)
            && let Some(reached) = self.items.fill_at_mut(meet.above.place, &meet.above.rect)
        {
            reached.height = end - reached.y;
            if next_top < next.y {
                next.height += next.y - next_top;
                next.y = next_top;
            }
        }
    }

    fn space_before(&mut self, props: &ParaProps) {
        // Automatic space before is left out above the first paragraph of the document, even
        // when that paragraph is empty.
        let first = !std::mem::replace(&mut self.started, true);
        let above_columns = self.column.cell.is_none()
            && std::mem::take(&mut self.section_top) == super::columns::SectionTop::Pending;
        let top = first && self.output.pages.is_empty() && self.column.cell.is_none();
        let section_previous = self.section_previous.take();
        let flags = props.flags();
        // The fixed reading of automatic spacing keeps it there, and at the top of a cell.
        let dropped = flags.before_auto
            && props
                .html_auto_spacing
                .unwrap_or_default()
                .drops_automatic_spacing();
        if top && dropped {
            return;
        }
        // So is it above the first block of a table cell (not after a nested table in the cell).
        let cell_top = self.column.cell.is_some() && self.previous.is_none();
        let cell_start = std::mem::take(&mut self.cell_start);
        if cell_top && cell_start == super::CellStart::Top && dropped {
            return;
        }
        // At the top of a table cell, contextual spacing compares against the paragraph
        // immediately before the cell in document stream order (the previous cell's last
        // paragraph, the paragraph before the table for row 0 cell 0, or the previous row's
        // end-of-row mark as the default paragraph style).
        if cell_top
            && drops_contextual_spacing(
                flags.contextual_spacing,
                props.style.as_deref(),
                self.cell_prev_style
                    .as_deref()
                    .or_else(|| self.styles.default_paragraph_style()),
            )
        {
            return;
        }
        // A paragraph that starts a page after a page break has no space above it.
        if std::mem::take(&mut self.after_break) {
            return;
        }
        // At the top of a section that starts a new page, the space between the paragraphs
        // loses the space after, which stays on the page before. So it does below balanced
        // columns, whose section holds the space after of its last paragraph.
        if let Some(previous) = section_previous {
            let own = gap_parts(Some(&previous), props).own();
            if above_columns {
                self.column_top = self.y;
            }
            self.advance_space(own);
            return;
        }
        // Above the columns of a section that balances them, the space after of the paragraph
        // before the section lies above all columns, which start level below it. The rest of
        // this paragraph's space before belongs to the first column.
        if above_columns {
            let parts = gap_parts(self.previous.as_ref(), props);
            self.advance_space(parts.after);
            self.column_top = self.y;
            self.advance_space(parts.own());
            return;
        }
        // The space between the paragraphs, a length of whole twips, adds its twips rest.
        // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
        self.advance_space(gap(self.previous.as_ref(), props));
    }
}

/// Whether a paragraph anchors a floating drawing other than those of `later`, which wait for
/// the page of their anchor: their indexes in the order of the paragraph's drawings.
fn anchors_drawings(paragraph: &Paragraph, later: &[usize]) -> bool {
    let content = paragraph.runs.iter().flat_map(|run| &run.content);
    let drawings = content.filter(|content| matches!(content, Content::Floating(_)));
    drawings
        .enumerate()
        .any(|(index, _)| !later.contains(&index))
}

/// The place of line `index` of a paragraph of `count` lines with the ID `paragraph`, which
/// lies in the piece `narrowed` that the wraps of its page leave, or else at `normal`, the
/// start and width in its column that the paragraph's frame `frame` gives: a wrap on the line's
/// left moves its start to the piece's wrap edge, and the line keeps part of its start past
/// it. The first line's own indent counts on a left-to-right line that starts at its indent;
/// `first` says whether the line is the paragraph's first.
fn line_place(
    frame: &Frame,
    (narrowed, normal): (Option<floating::NarrowedPiece>, (Length, Length)),
    ((index, count, paragraph), first): ((usize, usize, crate::body::ParagraphId), bool),
    (bidi, stays_on_page, before_rule, center_group_width): (bool, bool, bool, Option<Length>),
) -> LinePlace {
    let (start, width) = narrowed.map_or(normal, |piece| (piece.start, piece.width));
    let edge = narrowed.and_then(|piece| piece.edge);
    let own = if first && start == normal.0 && !bidi {
        frame.first_start - frame.start
    } else {
        Length::ZERO
    };
    LinePlace {
        start,
        own,
        edge,
        width,
        index,
        last: index + 1 == count,
        before_rule,
        stays_on_page,
        center_group_width,
        paragraph,
    }
}

fn is_center_group_line(line: &Line, props: &ParaProps, disp_def: bool) -> bool {
    disp_def
        && line.display_align.or(props.display_align)
            == Some(crate::props::DisplayLineAlign::CenterGroup)
}

/// Widest line width in the contiguous `centerGroup` display-math line group containing `index`,
/// bounded by non-`centerGroup` lines or page/column breaks, or `None` when the line is not
/// `centerGroup`-justified (or `m:dispDef` is off).
fn center_group_width(
    lines: &[Line],
    index: usize,
    props: &ParaProps,
    disp_def: bool,
) -> Option<Length> {
    let line = lines.get(index)?;
    let in_group = |l: &Line| {
        is_center_group_line(l, props, disp_def)
            && !matches!(l.end, LineEnd::PageBreak | LineEnd::ColumnBreak)
    };
    if !in_group(line) {
        return None;
    }
    let start = lines
        .get(..index)
        .and_then(|head| head.iter().rposition(|l| !in_group(l)))
        .map_or(0, |at| at + 1);
    let end = lines
        .get(index..)
        .and_then(|tail| tail.iter().position(|l| !in_group(l)))
        .map_or(lines.len(), |off| index + off);
    lines.get(start..end)?.iter().map(Line::width).max()
}

/// The part of a line's start `normal` from the column edge that the line keeps past the wrap
/// edge of a drawing on its left, which moves its start there ([`floating::StartPastWrap`]). A
/// left-to-right line keeps neither its left indent nor a hanging indent from compatibility mode
/// 15 on: the paragraph's first line keeps its first-line indent, and a later line starts at the
/// wrap edge. Below compatibility mode 15, a hanging-indent first line keeps its `first_start`
/// (`left - hanging`, signed) past the wrap edge. A right-to-left line keeps its whole start, the
/// indent on the side where it ends. `first` says whether the line is the paragraph's first.
fn kept_past_wrap_edge(
    frame: &Frame,
    first: bool,
    bidi: bool,
    normal: Length,
    keeps_hanging_first_start: bool,
) -> Length {
    if bidi {
        normal
    } else if first {
        let own = frame.first_start - frame.start;
        if own < Length::ZERO && keeps_hanging_first_start {
            frame.first_start
        } else {
            own.max(Length::ZERO)
        }
    } else {
        Length::ZERO
    }
}

/// Whether a paragraph anchors a floating drawing before its first column break.
fn anchors_before_column_break(paragraph: &Paragraph) -> bool {
    paragraph
        .runs
        .iter()
        .flat_map(|run| &run.content)
        .take_while(|content| !matches!(content, Content::ColumnBreak))
        .any(|content| matches!(content, Content::Floating(_)))
}

/// Breaks the lines of a paragraph from `index` on again for `frame`, the paragraph's frame
/// in a column of another width. A line after the paragraph's first one has no first-line
/// indent; the lines up to the first one, after leading page breaks, break as the paragraph.
fn break_again(
    lines: &mut Vec<Line>,
    narrow: &mut Narrowed,
    index: usize,
    first_line: usize,
    frame: &Frame,
) {
    let pieces = Line::pieces(lines.get(index..).unwrap_or_default());
    let rest = if index <= first_line {
        break_lines(&pieces, frame)
    } else {
        break_part(
            &pieces,
            frame,
            (frame.start, frame.width),
            (false, Length::ZERO),
        )
    };
    lines.truncate(index);
    narrow.truncate(index);
    narrow.extend(std::iter::repeat_n(None, rest.len()));
    lines.extend(rest);
}

/// Drops a trailing empty line that follows a line break (`LineEnd::Break`), returning whether a
/// line was dropped. A line holding only `Piece::Clear` (from `<w:br w:clear="..."/>`) and no
/// floating anchors counts as empty. Checking `LineEnd::Wrap` on the last line keeps the helper
/// idempotent when earlier empty break lines precede the final break.
pub(super) fn drop_trailing_empty_break_line(lines: &mut Vec<Line>) -> bool {
    let has_break = lines.len() >= 2
        && lines
            .get(lines.len() - 2)
            .is_some_and(|line| matches!(line.end, LineEnd::Break(_)))
        && lines.last().is_some_and(|line| {
            line.end == LineEnd::Wrap
                && line.anchors.is_empty()
                && line
                    .placed
                    .iter()
                    .all(|placed| placed.piece == Piece::Clear)
        });
    if has_break {
        lines.pop();
    }
    has_break
}

/// Clears a trailing `LineEnd::PageBreak` on the last line of a paragraph that ends a section
/// before a continuous same-page section in compatibility modes below 15 without
/// `w:splitPgBreakAndParaMark`. Earlier page breaks in the same paragraph stay intact.
pub(super) fn clear_trailing_continuous_page_break(lines: &mut [Line]) {
    if let Some(last) = lines.last_mut()
        && last.end == LineEnd::PageBreak
    {
        last.end = LineEnd::Wrap;
    }
}

/// Keeps a dropped trailing empty line after a line break absent and any trailing continuous
/// section-end page break cleared after re-breaking lines for floating wraps or a column width
/// change.
fn trim_rebroken_end(
    lines: &mut Vec<Line>,
    narrow: &mut Narrowed,
    (dropped_end, drop_page_break): (bool, bool),
) -> bool {
    let mut changed = false;
    if dropped_end && drop_trailing_empty_break_line(lines) {
        narrow.truncate(lines.len());
        changed = true;
    }
    if drop_page_break
        && lines
            .last()
            .is_some_and(|line| line.end == LineEnd::PageBreak)
    {
        clear_trailing_continuous_page_break(lines);
        changed = true;
    }
    changed
}

/// Breaks the rest of a paragraph into lines that start at `start` with `width` from the
/// column edge: only its first line, or all of its lines when they flow beside a drawing.
/// When `tab_origin` is non-zero, measures custom and default tab stops from that wrap edge.
fn break_part(
    pieces: &[Piece],
    frame: &Frame,
    (start, width): (Length, Length),
    (all, tab_origin): (bool, Length),
) -> Vec<Line> {
    let mut part = frame.clone();
    part.first_start = start;
    part.first_width = width;
    if tab_origin != Length::ZERO {
        part.tabs.shift_origin(tab_origin);
    }
    if all {
        part.start = part.first_start;
        part.width = part.first_width;
    }
    break_lines(pieces, &part)
}

/// The space between the previous paragraph and this one: the larger of the space after and
/// the space before, or their sum in the fixed reading of automatic spacing, without either
/// of them between paragraphs of one style with contextual spacing.
pub(super) fn gap(previous: Option<&Previous>, props: &ParaProps) -> Length {
    gap_parts(previous, props).total()
}

/// Whether a paragraph of the properties `props` removes the space after of the `previous`
/// one: contextual spacing between paragraphs of one style, or automatic spacing between
/// paragraphs of the same list where the reading drops it.
fn drops_after(previous: &Previous, props: &ParaProps) -> bool {
    let same_list = previous.list.is_some() && previous.list == list_of(props);
    let dropped = previous.after_auto && previous.reading.drops_automatic_spacing();
    previous.drops_after_before(props.style.as_deref()) || (same_list && dropped)
}

/// Whether the paragraph of `lines` holds a page break and no text: one line, which the page
/// break ends and which has no width.
fn breaks_page_alone(lines: &[Line]) -> bool {
    matches!(lines, [line] if line.end == LineEnd::PageBreak && line.width() == Length::ZERO)
}

/// The space after the previous paragraph and the space before this one that count for the
/// space between them.
pub(super) fn gap_parts(previous: Option<&Previous>, props: &ParaProps) -> Gap {
    // Between two paragraphs of the same list, automatic spacing gives no space where the
    // reading drops it.
    let same_list = previous.is_some_and(|p| p.list.is_some() && p.list == list_of(props));
    let flags = props.flags();
    let reading = props.html_auto_spacing.unwrap_or_default();
    let before = if same_list && flags.before_auto && reading.drops_automatic_spacing() {
        Length::ZERO
    } else {
        props.space_before()
    };
    let contextual = flags.contextual_spacing;
    match previous {
        Some(previous) => {
            let after = if drops_after(previous, props) {
                Length::ZERO
            } else {
                previous.after
            };
            // When contextual spacing removes only the space after of the paragraph before,
            // the part of this paragraph's space before beyond that space after stays.
            let own = props.style.as_deref();
            let before = if drops_contextual_spacing(contextual, own, previous.style.as_deref()) {
                Length::ZERO
            } else if previous.drops_after_before(props.style.as_deref()) {
                (before - previous.after).max(Length::ZERO)
            } else {
                before
            };
            Gap {
                after,
                before,
                reading,
            }
        }
        None => Gap {
            after: Length::ZERO,
            before,
            reading,
        },
    }
}

/// Whether a line holds a glyph other than the ASCII space U+0020: every other space counts,
/// such as a no-break space (U+00A0), an ideographic space (U+3000) or an em space (U+2003).
/// A line without one chooses its free piece beside a drawing by its own rule
/// (`Layout::wrap_beside`).
///
/// It differs from `line::height::holds_glyph_besides_white_space`, which the line's height
/// asks, on a line of only white space with a space other than U+0020, such as a no-break,
/// ideographic or em space.
pub(super) fn holds_glyph_besides_ascii_space(line: &Line) -> bool {
    line.placed
        .iter()
        .any(|placed| matches!(&placed.piece, Piece::Glyph(glyph) if glyph.ch != ' '))
}

/// Whether a line holds an inline object, such as a picture or a shape.
fn holds_object(line: &Line) -> bool {
    line.placed
        .iter()
        .any(|placed| matches!(placed.piece, Piece::Object { .. }))
}

/// Whether a free piece of `width` beside a drawing holds the first line broken for it: a line
/// that splits no word and no object, and whose content fits the piece.
fn holds(line: &Line, width: Length) -> bool {
    line.end != LineEnd::Split && line.width() <= width
}

/// Whether a line holds body content beyond a list label, tabs, ASCII spaces, and zero-width
/// marks: a non-label glyph other than U+0020, an inline object other than a label's legacy
/// spacer, a rule, a check box, or an equation bar, vinculum, or diagonal.
fn holds_body_content(line: &Line) -> bool {
    line.placed.iter().any(|placed| match placed.piece {
        Piece::Glyph(glyph) => !glyph.label && glyph.ch != ' ',
        Piece::Object {
            picture, drawing, ..
        } => picture.is_some() || drawing.is_some(),
        Piece::Rule { .. }
        | Piece::CheckBox { .. }
        | Piece::Bar { .. }
        | Piece::Vinculum { .. }
        | Piece::Diagonal { .. } => true,
        _ => false,
    })
}

/// Whether a line holds at least one list-label glyph.
fn holds_label_glyph(line: &Line) -> bool {
    line.placed
        .iter()
        .any(|placed| matches!(placed.piece, Piece::Glyph(glyph) if glyph.label))
}

/// Whether a line holds at least one tab or positional tab.
fn holds_tab(line: &Line) -> bool {
    line.placed.iter().any(|placed| {
        matches!(
            placed.piece,
            Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
        )
    })
}

/// Whether `lines` starts with a wrapped line that holds only a list label or a tab wrapped before
/// a word that did not fit, while later lines carry the paragraph's text (modern floating layout,
/// compatibility mode 15+). Leading ASCII spaces and a tab wrapped before a second tab stay beside
/// the wrap.
fn orphans_prefix(lines: &[Line], modern: bool) -> bool {
    modern
        && lines.len() > 1
        && lines.first().is_some_and(|line| {
            line.end == LineEnd::Wrap
                && !holds_body_content(line)
                && (holds_label_glyph(line) || (line.wrapped.is_some() && holds_tab(line)))
        })
}

/// Chooses the narrowed piece for a line without text when multiple free pieces lie on the same
/// baseline: in modern floating layout (compatibility mode 15+), a line of inline objects takes
/// the first piece from the left that holds its width (or the first piece if none does); in
/// earlier modes, it keeps to the first piece; and any other line without text (such as an empty
/// paragraph or a line of tabs) keeps to the widest piece.
fn choose_no_text_piece(
    line: &Line,
    wanted: Option<floating::NarrowedPiece>,
    same_baseline: &mut Vec<floating::NarrowedPiece>,
    modern: bool,
) -> Option<floating::NarrowedPiece> {
    if holds_glyph_besides_ascii_space(line) || same_baseline.is_empty() {
        return wanted;
    }
    let pieces: Vec<_> = wanted.into_iter().chain(same_baseline.drain(..)).collect();
    if !holds_object(line) {
        return pieces.into_iter().max_by_key(|piece| piece.width);
    }
    if modern {
        let objects_width = line.width();
        pieces
            .iter()
            .copied()
            .find(|piece| objects_width <= piece.width)
            .or_else(|| pieces.first().copied())
    } else {
        pieces.first().copied()
    }
}

/// Whether a narrowed piece of `width` beside a drawing cannot hold the first line of `lines`,
/// sending it to the next free piece on the same baseline.
fn rejects_piece(lines: &[Line], width: Length, modern: bool) -> bool {
    lines.first().is_some_and(|line| {
        let legacy_zero = !modern && width == Length::ZERO;
        let unfit = if legacy_zero {
            line.end == LineEnd::Split
        } else {
            !holds(line, width)
                && (modern || holds_glyph_besides_ascii_space(line) || !holds_object(line))
        };
        unfit || orphans_prefix(lines, modern)
    })
}

/// Whether `lines`, broken for a narrowed piece of `width` beside a drawing, cannot stay there and
/// must move below the drawing.
fn overflows_piece(lines: &[Line], width: Length, modern: bool) -> bool {
    lines
        .first()
        .is_some_and(|line| overflows_narrow(line, width, modern) || orphans_prefix(lines, modern))
}

/// Whether a line broken for a narrowed piece of `width` beside a drawing cannot stay there and
/// must move below the drawing: it splits a word, or (in modern floating layout) holds only inline
/// objects wider than `width`.
fn overflows_narrow(line: &Line, width: Length, modern: bool) -> bool {
    line.end == LineEnd::Split
        || (modern
            && !holds_glyph_besides_ascii_space(line)
            && holds_object(line)
            && !holds(line, width))
}

#[cfg(test)]
mod tests;
