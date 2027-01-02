//! Pages: which header and footer a page takes, where its body starts and ends, how headers,
//! footers and notes are laid out, and how a page is finished.

use f_office_paint::{Item, Page, Rect, Rgb};
use f_office_units::{Edges, Length};

use std::rc::Rc;

use crate::art_pictures::ArtPictures;
use crate::body::{
    ArtSide, Block, BorderPages, NoteId, PageAlign, PageBorders, PageSide, PieceSide, Section,
};
use crate::grid::Device;
use crate::lines::NoteNumber;
use crate::note_setup::NoteLabel;
use crate::numbering::ListCounters;
use crate::props::{ArtStyle, Border, DashStyle, PieceStyle};

use super::dashes::{self, Direction};
use super::decisions;
use super::floating::wrap_box_clipped;
use super::line::height::{REST_PARTS, twips_rest};
use super::notes::{Footnote, Separator};
use super::output::{BodyArea, PassOutput};
use super::page_items::{BodyPlaces, painted};
use super::sections::Parity;
use super::style_refs::StyledPages;
use super::{
    BodyTop, Kind, Layout, LineStory, PartStory, PlacedLine, Story, StoryKind, StoryNumbers,
};
use super::{art_borders, piece_borders};

mod border_shadows;

use border_shadows::{Corners, Shadows};

/// The height of the page on which a story (a header, a footer, a footnote, a text box) is
/// laid out. It is endless because a story never breaks to a next page: its lines go onto the
/// real page later, as a whole. It is a part of the largest length, not the largest length
/// itself, so that the layout can still add lengths to it without an overflow. The other
/// places that read the page's height during a story read this height too, also a frame or a
/// floating table in a story.
pub(super) const ENDLESS_STORY_HEIGHT: Length =
    Length::from_units(i64::MAX / crate::params::STORY_HEIGHT_PARTS);

/// The story inputs: what the layout of a story reads from the layout that holds it, besides
/// its blocks, its top, its kind and its numbers, and what can change within a pass. A story
/// laid out again with equal story inputs gives the same items, end, warnings and font notes.
#[derive(Clone, Debug)]
pub(super) struct StoryInputs {
    /// The section with whose margins the story is laid out.
    section: Section,
    /// The section of the page that holds the story.
    page: Section,
    /// The height of the footnotes of the page that holds the story, which its floating
    /// drawings without wrapping keep above the end of the page's margins.
    notes: Length,
    /// The section's un-pushed `(top, bottom)` margins on the page that holds the story.
    section_margins: (Length, Length),
    /// The list counters of the flow that holds the story, from which its lists go on.
    counters: ListCounters,
    /// The styled text of the pages, and the page whose styled text the story's `STYLEREF`
    /// fields show.
    style_page: Option<(Rc<StyledPages>, usize)>,
}

impl PartialEq for StoryInputs {
    /// The styled text of the pages is equal when it is the same record: no layout changes a
    /// record once it is made.
    fn eq(&self, other: &Self) -> bool {
        let style_page = match (&self.style_page, &other.style_page) {
            (Some((pages, page)), Some((others, other_page))) => {
                Rc::ptr_eq(pages, others) && page == other_page
            }
            (None, None) => true,
            _ => false,
        };
        self.section == other.section
            && self.page == other.page
            && self.notes == other.notes
            && self.section_margins == other.section_margins
            && self.counters == other.counters
            && style_page
    }
}

/// The section that a header or footer is laid out with: its lines keep their own heights,
/// off the section's document grid, and fill the whole width between the margins in one
/// column, whatever the columns of the body.
fn margin_story(section: &Section) -> Section {
    Section {
        line_pitch: None,
        spacing_line_pitch: None,
        char_pitch: None,
        indent_char_space: None,
        columns: crate::body::Columns::default(),
        ..*section
    }
}

impl<'a> Layout<'a> {
    /// The header and footer kind of a page, from 0.
    fn kind(&self, index: usize) -> Kind {
        let info = self.page_info(index);
        if info.first && self.section_of(info.section).title_page {
            Kind::First
        } else if self.settings.even_and_odd_headers && Parity::of(info.number) == Parity::Even {
            Kind::Even
        } else {
            Kind::Default
        }
    }

    /// Whether a page of the current section can show the header and footer of `kind`: those
    /// of the first page only with a title page (`w:titlePg`), those of even pages only with
    /// even and odd headers (`w:evenAndOddHeaders`), as [`Self::kind`] chooses them.
    fn shows(&self, kind: Kind) -> bool {
        match kind {
            Kind::First => self.section.title_page,
            Kind::Even => self.settings.even_and_odd_headers,
            Kind::Default => true,
        }
    }

    pub(super) fn page_number(&self, index: usize) -> i64 {
        self.page_info(index).number
    }

    pub(super) fn page_top(&self, index: usize) -> Length {
        self.body_top_of(index).at()
    }

    /// Where the body starts on the page of `index`, with the twips rest that the cursor takes
    /// there.
    pub(super) fn body_top_of(&self, index: usize) -> BodyTop {
        self.tops
            .get(Self::slot(self.kind(index)))
            .copied()
            .unwrap_or(BodyTop::Margin(self.section.top))
    }

    /// Where the body ends on the page being filled, or where balanced columns end.
    pub(super) fn page_bottom(&self) -> Length {
        let bottom = self.body_bottom_of(self.output.pages.len());
        self.balance.map_or(bottom, |b| bottom.min(b.limit))
    }

    /// Where the body ends on the page of `index`, at the bottom margin or above a footer that
    /// reaches past it.
    pub(super) fn body_bottom_of(&self, index: usize) -> Length {
        self.bottoms
            .get(Self::slot(self.kind(index)))
            .copied()
            .unwrap_or(self.section.height - self.section.bottom)
    }

    /// Where the body of the page being filled ends above the footnotes placed on it so far.
    pub(super) fn body_end(&self) -> Length {
        let end = self.page_bottom() - self.notes_height() - self.endnote_notice.room;
        // Below a line whose footnote goes on to the next page, the body has ended.
        if self.body_has_ended() {
            end.min(self.y)
        } else {
            end
        }
    }

    pub(super) fn page_kind_slot(&self, index: usize) -> usize {
        Self::slot(self.kind(index))
    }

    const fn slot(kind: Kind) -> usize {
        match kind {
            Kind::First => 0,
            Kind::Even => 1,
            Kind::Default => 2,
        }
    }

    /// Measures where the body starts and ends on the pages of each kind of the section that
    /// its pages can show ([`Self::shows`]); a kind that they cannot show keeps the margins, and
    /// its header and footer are not laid out, so they give no warnings.
    pub(super) fn measure_body(&mut self) {
        // With the styled text of an earlier pass, the header and footer of the page being
        // started show its `STYLEREF` text, which may take more or fewer lines.
        if self.context.earlier.header_styles.0.is_some() {
            self.story_page = Some(self.first_page + self.output.pages.len());
        }
        let kinds = [Kind::First, Kind::Even, Kind::Default];
        self.tops = kinds.map(|kind| self.body_top(kind));
        self.bottoms = kinds.map(|kind| self.body_bottom(kind));
        self.story_page = None;
    }

    /// The body starts at the top margin, or below the header and the space after its last
    /// paragraph when they reach further down, with the twips rest there that the header's
    /// layout carries (`decisions::header_starts_twips`) and the space after adds.
    fn body_top(&mut self, kind: Kind) -> BodyTop {
        // A copy of the current section's headers, which share their blocks, so that the
        // header's layout can read them while it writes into this layout; the same holds for
        // the footers below.
        let headers = self.section_layout(self.section_index).headers.clone();
        let top = self.section.top;
        // A fixed top margin keeps the body where it is, over a header that reaches below it.
        let Some(header) = headers.get(kind) else {
            return BodyTop::Margin(top);
        };
        if self.section.fixed.0 || !self.shows(kind) {
            return BodyTop::Margin(top);
        }
        let section = margin_story(&self.section);
        let layout = self.header_layout(&section, header, section.header, StoryNumbers::PAGE_ONE);
        let after = layout.previous.as_ref().map_or(Length::ZERO, |p| p.after);
        let end = layout.y + after;
        if end <= top {
            return BodyTop::Margin(top);
        }
        // quirk: HeaderTwips::FromDistance (src/quirks.rs)
        let twips = layout
            .twips_here()
            .zip(twips_rest(&layout.device, after))
            .map(|(header, space)| header + space);
        BodyTop::BelowHeader(end, twips)
    }

    /// The body ends at the bottom margin, or above the footer when the footer reaches
    /// further up.
    fn body_bottom(&mut self, kind: Kind) -> Length {
        let footers = self.section_layout(self.section_index).footers.clone();
        let height = self.section.height;
        let bottom = height - self.section.bottom;
        let Some(footer) = footers.get(kind) else {
            return bottom;
        };
        if self.section.fixed.1 || !self.shows(kind) {
            return bottom;
        }
        let section = margin_story(&self.section);
        let (footer, _) = self.footer_height(&section, footer, StoryNumbers::PAGE_ONE);
        bottom.min(height - self.section.footer - footer)
    }

    /// The height of a footer, with the space after its last paragraph, which Word keeps
    /// above the footer distance, and the height rest by which the exact sum of its lines'
    /// heights lies past it.
    fn footer_height(
        &mut self,
        section: &Section,
        footer: &PartStory,
        numbers: StoryNumbers,
    ) -> (Length, i64) {
        let layout = self.footer_layout(section, footer, (Length::ZERO, 0), numbers);
        let after = layout.previous.as_ref().map_or(Length::ZERO, |p| p.after);
        (layout.y + after, layout.y_rest)
    }

    /// Lays out the header from the header distance down, and the footer so that it ends at
    /// the footer distance from the bottom edge. Gives their items and the records of their
    /// lines.
    pub(super) fn headers_and_footers(
        &mut self,
        index: usize,
        count: i64,
    ) -> (Vec<Item>, Vec<PlacedLine>) {
        self.story_page = Some(self.first_page + index);
        let kind = self.kind(index);
        let info = self.page_info(index);
        let fit_page = self.story_fit_page(index, info.section, kind);
        let numbers = StoryNumbers::on_page(info.number, count).with_fit_page(fit_page);
        let section = self.page_section(index);
        let part = self.section_layout(info.section);
        let (headers, footers, borders) =
            (part.headers.clone(), part.footers.clone(), part.borders);
        let margins = margin_story(&section);
        // The floating drawings of the page's header and footer count from the margins of the
        // area that the target chooses: the section's, or the area that the page's body took.
        let between = BodyArea {
            top: section.top,
            end: section.height - section.bottom,
            notes: Length::ZERO,
        };
        let body = self
            .output
            .body_areas
            .get(index)
            .copied()
            .unwrap_or(between);
        let (mut items, lines) = self.with_story_margin_area(&section, &margins, body, |layout| {
            let (mut items, mut lines) = (Vec::new(), Vec::new());
            if let Some(header) = headers.get(kind) {
                let mut hdr = layout.header_layout(&margins, header, section.header, numbers);
                lines.extend(story_lines(&mut hdr, index));
                items.extend(hdr.page_items());
            }
            if let Some(footer) = footers.get(kind) {
                let height = layout.footer_height(&margins, footer, numbers);
                let top = footer_start(section.height - section.footer, height);
                let mut ftr = layout.footer_layout(&margins, footer, top, numbers);
                lines.extend(story_lines(&mut ftr, index));
                items.extend(ftr.page_items());
            }
            (items, lines)
        });
        let shown = borders.filter(|b| match b.pages {
            BorderPages::All => true,
            BorderPages::First => info.first,
            BorderPages::NotFirst => !info.first,
        });
        if let Some(borders) = shown {
            let pictures = self.context.art;
            let quirks = &self.context.quirks;
            let borders = decisions::page_border_shadows(quirks, &borders);
            let drawing = SideDrawing {
                nested: decisions::nested_page_corners(quirks),
                white_gaps: decisions::white_page_border_gaps(quirks),
                waves: decisions::page_border_waves(quirks),
                dashes: borders.sides.map(|side| {
                    let dash = side.and_then(PageSide::line).and_then(|border| border.dash);
                    decisions::page_border_dash(quirks, dash)
                }),
            };
            let ((missing_art, missing_pieces), limited) = page_borders(
                &borders,
                (&section, &self.device),
                (drawing, decisions::mirrors_shadowed_sides(quirks)),
                pictures,
                &mut items,
            );
            if limited {
                self.output.warnings.push(crate::Warning::LimitReached {
                    part: (*self.body_part).clone(),
                    limit: crate::warnings::Limit::DashedItems,
                });
            }
            for (style, size) in missing_art {
                self.output
                    .warnings
                    .push(crate::Warning::ArtBorderNotDrawn {
                        style: style.name(),
                        size,
                    });
            }
            for (style, size) in missing_pieces {
                self.output
                    .warnings
                    .push(crate::Warning::BorderPiecesNotDrawn {
                        style: style.name(),
                        size,
                    });
            }
        }
        self.story_page = None;
        (items, lines)
    }

    /// Lays out a separator of the footnotes from `top` on one endless page, and returns its
    /// items and the position where its room ends, below the space after it that the target
    /// keeps ([`Layout::separator_after`]).
    pub(super) fn separator(&mut self, separator: Separator, top: Length) -> (Vec<Item>, Length) {
        let section = self.separator_section();
        let context = self.context;
        let blocks = separator.blocks(&context.notes);
        let mut layout = self.story_layout(&section, blocks, top, note_separator(separator));
        let end = layout.y + layout.separator_after();
        (layout.page_items(), end)
    }

    /// Lays out the endnotes' continuation separator at the cursor, at the top of a page that
    /// the endnotes go on to, and moves the cursor below it and the space after its last
    /// paragraph.
    fn endnote_continuation(&mut self) {
        let section = Section {
            line_pitch: None,
            spacing_line_pitch: None,
            char_pitch: None,
            indent_char_space: None,
            ..self.section
        };
        let context = self.context;
        let blocks = Separator::Continuation.blocks(&context.endnotes);
        let story = Story {
            kind: StoryKind::EndnoteContinuation,
            numbers: StoryNumbers::PAGE_ONE,
        };
        let mut layout = self.story_layout(&section, blocks, self.y, story);
        let after = layout
            .previous
            .as_ref()
            .filter(|last| !last.after_auto)
            .map_or(Length::ZERO, |last| last.after);
        let end = layout.y + after;
        self.items.extend(layout.page_items());
        self.move_to(end);
        self.endnote_notice.has_line = false;
        let start = self.endnote_notice.index;
        self.refresh_endnote_notice_room(start);
        self.endnote_notice.recheck_next = true;
    }

    /// Lays out a separator of the footnotes from 0 with the story inputs `inputs`, as
    /// [`Self::story_from`] does.
    pub(super) fn separator_from(&self, inputs: &StoryInputs, separator: Separator) -> Layout<'a> {
        let blocks = separator.blocks(&self.context.notes);
        self.story_from(inputs, blocks, (Length::ZERO, 0), note_separator(separator))
    }

    /// Lays out the footnote `continuationNotice` story from 0 with `inputs` and returns its full
    /// height including trailing non-automatic space after its last paragraph.
    pub(super) fn measure_footnote_notice(&self, inputs: &StoryInputs) -> Length {
        let blocks = &self.context.notes.continuation_notice;
        let story = Story {
            kind: StoryKind::FootnoteContinuationNotice,
            numbers: StoryNumbers::PAGE_ONE,
        };
        let layout = self.story_from(inputs, blocks, (Length::ZERO, 0), story);
        let after = layout
            .previous
            .as_ref()
            .filter(|last| !last.after_auto)
            .map_or(Length::ZERO, |last| last.after);
        layout.y + after
    }

    /// Lays out a footnote, whose `w:footnoteRef` marks show its number, with the margins of
    /// `section`, and gives the records of its lines too.
    pub(super) fn placed_note(
        &mut self,
        section: &Section,
        note: Footnote<'_>,
        top: Length,
        number: NoteNumber,
    ) -> (Vec<Item>, Length, Vec<PlacedLine>) {
        let story = footnote(self.note_label(number), note.id);
        self.placed_story(section, note.blocks, top, story)
    }

    /// Lays out the lines of a footnote from the line `from` to the line `to`, or to its end,
    /// with the margins of `section` and the top of the first of them at `top`: the part of a footnote that stands on one
    /// page when the footnote goes on to the next. Gives the items, the records of the lines,
    /// and the height of the footnote's lines before `from`.
    pub(super) fn note_lines(
        &mut self,
        section: &Section,
        note: Footnote<'_>,
        top: Length,
        number: NoteNumber,
        (from, to): (usize, Option<usize>),
    ) -> (Vec<Item>, Vec<PlacedLine>, Length) {
        let story = footnote(self.note_label(number), note.id);
        let mut layout = self.story_layout(section, note.blocks, Length::ZERO, story);
        let placed = std::mem::take(&mut layout.output.placed);
        let to = to.unwrap_or(placed.len()).min(placed.len());
        let Some(first) = placed.get(from) else {
            return (Vec::new(), Vec::new(), Length::ZERO);
        };
        let cut = first.top;
        // A carried line's items join the page later, so a range from or to one is empty.
        let end = placed
            .get(to)
            .map_or(Some(layout.items.len()), |line| line.item.index());
        let mut items = first
            .item
            .index()
            .zip(end)
            .map_or_default(|(start, end)| layout.items.cloned(start..end));
        super::table::move_items(&mut items, top - cut);
        let page = self.output.pages.len();
        let lines = placed
            .get(from..to)
            .unwrap_or_default()
            .iter()
            .map(|line| {
                let mut line = PlacedLine {
                    page,
                    story: LineStory::Footnote,
                    item: super::FirstItem::Carried,
                    ..line.clone()
                };
                line.move_down(top - cut);
                line
            })
            .collect();
        (items, lines, cut)
    }

    /// Lays out blocks as [`Self::story_in`] does, and gives the records of their lines too,
    /// as lines of this page whose items join the page as a whole, of the story that the kind
    /// of `story` names, or none for a kind whose lines are not recorded.
    pub(super) fn placed_story(
        &mut self,
        section: &Section,
        blocks: &[Block],
        top: Length,
        story: Story,
    ) -> (Vec<Item>, Length, Vec<PlacedLine>) {
        self.placed_story_dropping_last(section, blocks, top, story, |_| Length::ZERO)
    }

    /// [`Self::placed_story`] whose last line moves down by what `drop` gives for the records of
    /// the story's lines: the line's baseline, and its items with the items after them. A story
    /// whose last line lies in a table keeps its lines. The box of a last paragraph that the
    /// paragraph left open closes after that move ([`Self::close_last_box`]), and the
    /// items then lie under the clip that it gives.
    pub(super) fn placed_story_dropping_last(
        &mut self,
        section: &Section,
        blocks: &[Block],
        top: Length,
        story: Story,
        drop: impl FnOnce(&[PlacedLine]) -> Length,
    ) -> (Vec<Item>, Length, Vec<PlacedLine>) {
        let page = self.output.pages.len();
        let part = story.kind.part(|| self.output.story_parts.take(page));
        let mut layout = self.story_layout(section, blocks, top, story);
        let dy = match layout.output.placed.last() {
            Some(line)
                if line.area == super::LineArea::OutsideTables
                    && matches!(line.item, super::FirstItem::At(_)) =>
            {
                drop(&layout.output.placed)
            }
            _ => Length::ZERO,
        };
        if dy != Length::ZERO
            && let Some(line) = layout.output.placed.last_mut()
            && let super::FirstItem::At(first) = line.item
        {
            line.baseline += dy;
            let end = layout.items.len();
            layout.items.move_down(first..end, dy);
        }
        let cut = layout.close_last_box();
        let lines = story_lines(&mut layout, self.output.pages.len())
            .into_iter()
            .map(|line| PlacedLine {
                item: super::FirstItem::Carried,
                part: part.unwrap_or(line.part),
                ..line
            })
            .collect();
        let y = layout.end_of_story();
        let items = layout.page_items();
        let items = match cut {
            Some(clip) => wrap_box_clipped(items, clip),
            None => items,
        };
        (items, y, lines)
    }

    /// Lays out blocks from `top` on one endless page with the margins of `section`, as
    /// `story` says, and returns their items and the position where they end.
    pub(super) fn story_in(
        &mut self,
        section: &Section,
        blocks: &[Block],
        top: Length,
        story: Story,
    ) -> (Vec<Item>, Length) {
        let mut layout = self.story_layout(section, blocks, top, story);
        let y = layout.end_of_story();
        (layout.page_items(), y)
    }

    /// Where the story laid out by this layout ends: below its last line, and for a kind that
    /// ends below the space after of its last paragraph, as [`Self::end_below_space_after`].
    fn end_of_story(&self) -> Length {
        if self
            .story
            .as_ref()
            .is_some_and(|story| story.kind.ends_below_space_after())
        {
            self.end_below_space_after()
        } else {
            self.y
        }
    }

    /// Where the story laid out by this layout ends below the space after its last paragraph,
    /// unless that space is automatic.
    fn end_below_space_after(&self) -> Length {
        let after = self
            .previous
            .as_ref()
            .filter(|p| !p.after_auto)
            .map_or(Length::ZERO, |p| p.after);
        self.y + after
    }

    /// Lays out a header as [`Self::story_layout`] does, with the numbers `numbers`.
    fn header_layout(
        &mut self,
        section: &Section,
        header: &PartStory,
        top: Length,
        numbers: StoryNumbers,
    ) -> Layout<'a> {
        let kind = StoryKind::Header {
            part: Rc::clone(&header.part),
        };
        self.story_layout(section, &header.blocks, top, Story { kind, numbers })
    }

    /// Lays out a footer as [`Self::story_layout_with_rest`] does, with the numbers `numbers`.
    /// A footer laid out to end at the footer distance starts with the opposite of the height
    /// rest of its lines' exact sum, so that its last line ends exactly there, without a rest,
    /// as Word places it up from its bottom.
    fn footer_layout(
        &mut self,
        section: &Section,
        footer: &PartStory,
        top: (Length, i64),
        numbers: StoryNumbers,
    ) -> Layout<'a> {
        let kind = StoryKind::Footer {
            part: Rc::clone(&footer.part),
        };
        self.story_layout_with_rest(section, &footer.blocks, top, Story { kind, numbers })
    }

    /// Where a story laid out from `top` ends, below the space after its last paragraph unless
    /// that space is automatic, as in a table cell.
    pub(super) fn story_end(
        &mut self,
        section: &Section,
        blocks: &[Block],
        top: Length,
        story: Story,
    ) -> Length {
        self.story_layout(section, blocks, top, story)
            .end_below_space_after()
    }

    /// Where a SmartArt shape's story laid out from `top` ends: at the bottom of its last line's
    /// text (`unrounded_baseline + descent`) when that line has automatic spacing above single
    /// spacing (dropping the trailing extra line-spacing slack below the last line's descent),
    /// and otherwise at [`Self::end_of_story`].
    pub(super) fn smartart_text_end(
        &mut self,
        section: &Section,
        blocks: &[Block],
        top: Length,
        story: Story,
    ) -> Length {
        let layout = self.story_layout(section, blocks, top, story);
        decisions::SmartArtSpacing::of(&self.context.quirks)
            .text_end(layout.output.placed.last(), layout.end_of_story())
    }

    /// Where the kept lines of a clipped DrawingML text box (`vertOverflow="clip"`) end when laid
    /// out from `top` in `section`: the first line is always kept, followed by every subsequent
    /// line whose bottom lies at or above `limit_bottom`.
    pub(super) fn smartart_clipped_text_end(
        &mut self,
        section: &Section,
        blocks: &[Block],
        top: Length,
        limit_bottom: Length,
        story: Story,
    ) -> Length {
        let layout = self.story_layout(section, blocks, top, story);
        let kept = layout
            .output
            .placed
            .iter()
            .enumerate()
            .take_while(|&(i, line)| i == 0 || line.top + line.height <= limit_bottom)
            .count();
        let last_kept = kept
            .checked_sub(1)
            .and_then(|i| layout.output.placed.get(i));
        let fallback = if kept < layout.output.placed.len() {
            last_kept.map_or(top, |line| line.top + line.height)
        } else {
            layout.end_of_story()
        };
        decisions::SmartArtSpacing::of(&self.context.quirks).text_end(last_kept, fallback)
    }

    /// Where the footnote `number` ends when it starts at 0, without the space after its last
    /// paragraph, and that paragraph.
    pub(super) fn note_end(
        &mut self,
        note: Footnote<'_>,
        number: NoteNumber,
    ) -> (Length, Option<super::Previous>) {
        let section = self.note_section();
        let story = footnote(self.note_label(number), note.id);
        let layout = self.story_layout(&section, note.blocks, Length::ZERO, story);
        (layout.y, layout.previous.clone())
    }

    /// Lays out blocks whose warnings another layout of them gives, as `layout` does, and adds
    /// none of its warnings (**Warnings trial**): a layout that only
    /// measures blocks, which the layout lays out again where it places them, and the header
    /// rows that a table repeats at the top of a page, which warned where the table starts.
    pub(super) fn layout_without_warnings<T>(&mut self, layout: impl FnOnce(&mut Self) -> T) -> T {
        let trial = self.output.start_trial();
        let value = layout(self);
        self.output.end_trial(trial, false);
        value
    }

    /// Lays out blocks from `top` with the margins of `section`, as a story of the kind and with
    /// the numbers of `story`. The story's layout has an output and a shaper of its own; when it
    /// ends, its warnings and the notes of its shaper join this layout's, the warnings of a
    /// story that the layout lays out more than once as those of one layout of it, under the
    /// story's key ([`StoryKind::key`]).
    pub(super) fn story_layout(
        &mut self,
        section: &Section,
        blocks: &[Block],
        top: Length,
        story: Story,
    ) -> Layout<'a> {
        self.story_layout_with_rest(section, blocks, (top, 0), story)
    }

    /// Lays out blocks as [`Self::story_layout`] does, from `top` with the height rest `rest`,
    /// which the cursor starts with.
    fn story_layout_with_rest(
        &mut self,
        section: &Section,
        blocks: &[Block],
        (top, rest): (Length, i64),
        story: Story,
    ) -> Layout<'a> {
        let inputs = self.story_inputs(section);
        let key = story.kind.key();
        let mut layout = self.story_from(&inputs, blocks, (top, rest), story);
        if let Some(key) = key {
            let warnings = std::mem::take(&mut layout.output.warnings);
            self.output.join_story_warnings(key, warnings);
        } else {
            self.output.join_warnings_of(&mut layout.output);
        }
        self.shaper.add_notes(layout.shaper.take_notes());
        layout
    }

    /// The story inputs of a story with the margins of `section` in this layout.
    pub(super) fn story_inputs(&self, section: &Section) -> StoryInputs {
        let styles = self
            .output
            .style_pages
            .clone()
            .or_else(|| self.context.earlier.header_styles.0.clone());
        StoryInputs {
            section: *section,
            page: self.page.unwrap_or(*section),
            notes: self.story_notes,
            section_margins: if self.page.is_some() {
                self.story_margins
            } else {
                (section.top, section.bottom)
            },
            counters: self.numbering.counters().clone(),
            style_page: styles.zip(self.story_page),
        }
    }

    /// Vertical page geometry `(height, top, bottom)` for resolving `Anchor::Page` and
    /// `Anchor::Margin` of floating tables and frames: uses the real page height and the
    /// section's un-pushed top and bottom margins even inside a header, footer, or other story
    /// whose `self.section` has a synthetic top and endless height.
    pub(super) fn vertical_page_margins(&self) -> (Length, Length, Length) {
        match self.page {
            Some(page) => (page.height, self.story_margins.0, self.story_margins.1),
            None => (self.section.height, self.section.top, self.section.bottom),
        }
    }

    /// Measures the bottom-of-page room that the endnote `continuationNotice` blocks need on an
    /// endless page from 0: every paragraph's full height and spacing up to the last line's text
    /// bottom (excluding multiple-spacing extra on the last line and trailing paragraph `after`).
    pub(super) fn measure_endnote_notice(&self, blocks: &[Block]) -> Length {
        let mut section = self.section;
        section.line_numbers = None;
        section.right_to_left = false;
        section.top = Length::ZERO;
        section.height = ENDLESS_STORY_HEIGHT;
        section.bottom = Length::ZERO;
        let mut layout = Layout::story(
            (self.stories, self.stories),
            &section,
            blocks.len(),
            self.shaper.fork(),
            self.numbering
                .with_counters(self.numbering.counters().clone()),
        );
        layout.output = PassOutput::for_story();
        layout.blocks(blocks);
        if matches!(blocks.last(), Some(Block::Paragraph(_))) {
            layout.last_line_text_end
        } else {
            layout.y
        }
    }

    /// Measures the total height of the endnote separator blocks (including the trailing space
    /// after their last paragraph) on an endless page from 0, dropping the first paragraph's
    /// space before when `drop_before` is set.
    pub(super) fn measure_endnote_separator(&self, blocks: &[Block], drop_before: bool) -> Length {
        let mut section = self.section;
        section.line_pitch = None;
        section.spacing_line_pitch = None;
        section.char_pitch = None;
        section.indent_char_space = None;
        section.line_numbers = None;
        section.right_to_left = false;
        section.top = Length::ZERO;
        section.height = ENDLESS_STORY_HEIGHT;
        section.bottom = Length::ZERO;
        let mut layout = Layout::story(
            (self.stories, self.stories),
            &section,
            blocks.len(),
            self.shaper.fork(),
            self.numbering
                .with_counters(self.numbering.counters().clone()),
        );
        layout.output = PassOutput::for_story();
        layout.after_break = drop_before;
        layout.blocks(blocks);
        let after = layout
            .previous
            .as_ref()
            .map_or(Length::ZERO, |previous| previous.after);
        layout.y + after
    }

    /// Lays out blocks from `top`, with the height rest `rest` on the cursor, as a story of the
    /// kind and with the numbers of `story`, from the story inputs `inputs`: of this layout it
    /// reads only them, the context of its stories, the list definitions and the fonts. The
    /// warnings and the font notes stay in the story's layout. For a multi-block header or footer
    /// in compatibility mode 15+, runs a second pass when pass 1 finds upward-reaching or
    /// page/margin-relative floating wraps so earlier paragraphs of the story wrap around them.
    fn story_from(
        &self,
        inputs: &StoryInputs,
        blocks: &[Block],
        (top, rest): (Length, i64),
        story: Story,
    ) -> Layout<'a> {
        let mut layout = self.run_story_pass(inputs, blocks, (top, rest), story.clone(), None);
        if blocks.len() > 1
            && layout.is_header_or_footer_story()
            && layout.uses_modern_floating_layout()
            && !layout.output.found.is_empty()
        {
            let found = std::mem::take(&mut layout.output.found);
            return self.run_story_pass(inputs, blocks, (top, rest), story, Some(found));
        }
        layout
    }

    /// Runs one layout pass of a story with `inputs`, pre-loading `earlier` wraps when running
    /// the second pass of a mode-15+ header or footer.
    fn run_story_pass(
        &self,
        inputs: &StoryInputs,
        blocks: &[Block],
        (top, rest): (Length, i64),
        story: Story,
        earlier: Option<super::PageWraps>,
    ) -> Layout<'a> {
        let StoryInputs {
            mut section,
            page,
            notes,
            section_margins,
            counters,
            style_page,
        } = inputs.clone();
        // Only body lines have line numbers.
        section.line_numbers = None;
        // The rule for a table in a right-to-left section is the body's.
        section.right_to_left = false;
        section.top = top;
        section.height = ENDLESS_STORY_HEIGHT;
        section.bottom = Length::ZERO;
        // A story goes on from the counters of the lists of the flow that holds it.
        let mut layout = Layout::story(
            (self.stories, self.stories),
            &section,
            blocks.len(),
            self.shaper.fork(),
            self.numbering.with_counters(counters),
        );
        layout.output = PassOutput::for_story();
        if let StoryKind::TextBox {
            turn: Some((turn, glyphs)),
            ..
        } = story.kind
        {
            layout.column.within = super::Within::TurnedFrame(false, turn, glyphs);
        }
        let starts_twips = match story.kind {
            StoryKind::Frame { .. } => decisions::frame_starts_twips(&layout.context.quirks),
            StoryKind::Header { .. } => decisions::header_starts_twips(&layout.context.quirks),
            _ => false,
        };
        layout.story = Some(story);
        layout.y_rest = rest;
        // A frame's top at whole twips, and a header's top at the header distance, start the
        // cursor's twips rest, as the body's top at the top margin does, on a target whose
        // frames or headers start one.
        if starts_twips {
            layout.start_twips(top);
        }
        // The story's lines are written on its page, so the PDF writer offsets their text
        // objects by the steps of the page's size and orientation, not of the story page's
        // endless height.
        layout.device = layout
            .device
            .with_page(page.width, page.height, page.orientation);
        layout.page = Some(page);
        layout.story_notes = notes;
        layout.story_margins = section_margins;
        layout.style_page = style_page;
        if let Some(earlier) = earlier {
            layout
                .squares
                .extend(earlier.squares.iter().map(|(_, s)| s.clone()));
            layout.bands.extend(earlier.bands.iter().map(|(_, b)| *b));
            for upward in &earlier.upward {
                match &upward.wrap {
                    super::UpwardShape::Band(b) => layout.bands.push(*b),
                    super::UpwardShape::Square(s) => layout.squares.push(s.clone()),
                }
            }
            layout.story_earlier_wraps = Some(Box::new(earlier));
        }
        layout.blocks(blocks);
        layout
    }

    /// Starts the wraps of a new page: the body keeps out of the boxes and bands of the
    /// floating drawings in the page's header and footer, as out of those of its own
    /// drawings.
    pub(super) fn start_wraps(&mut self) {
        self.bands.clear();
        self.squares.clear();
        self.frame_boxes.clear();
        let (bands, squares) = self.wraps_for_page(self.output.pages.len());
        self.bands = bands;
        self.squares = squares;
    }

    /// Runs `f` with `self.page`, `self.story_notes`, and `self.story_margins` set to the margin
    /// area that `section` and `body` give header and footer floating drawings on this target.
    fn with_story_margin_area<T>(
        &mut self,
        section: &Section,
        margins: &Section,
        body: BodyArea,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let between = BodyArea {
            top: section.top,
            end: section.height - section.bottom,
            notes: Length::ZERO,
        };
        let area = decisions::story_margin_area(&self.context.quirks, between, body);
        let frame = Section {
            top: area.top,
            bottom: section.height - area.end,
            ..*margins
        };
        // Header and footer drawings only subtract the page's footnote height from the margin area
        // in modern floating layout (mode 15+) when neither the header nor the footer pushes past
        // the section's margins.
        let pushed = area.top != between.top || area.end != between.end;
        let story_notes = if !pushed && self.uses_modern_floating_layout() {
            area.notes
        } else {
            Length::ZERO
        };
        let body_page = self.page.replace(frame);
        let body_notes = std::mem::replace(&mut self.story_notes, story_notes);
        let body_margins =
            std::mem::replace(&mut self.story_margins, (section.top, section.bottom));
        let result = f(self);
        self.page = body_page;
        self.story_notes = body_notes;
        self.story_margins = body_margins;
        result
    }

    /// Page number of the first page in `section` that uses header/footer slot `kind`, up to
    /// `index`. Word fits the width of an unbroken header or footer text box once on that first
    /// page of the section and reuses that width on later pages of the section.
    fn story_fit_page(
        &self,
        index: usize,
        section: super::sections::SectionIndex,
        kind: Kind,
    ) -> i64 {
        (0..=index)
            .find(|&page| self.page_info(page).section == section && self.kind(page) == kind)
            .map_or_else(
                || self.page_number(index),
                |page| self.page_info(page).number,
            )
    }

    /// Computes the floating-drawing bands and square wraps present on page `index` (from its
    /// header, footer, and earlier-pass page/upward wraps).
    pub(in crate::layout) fn wraps_for_page(
        &mut self,
        index: usize,
    ) -> (Vec<super::Band>, Vec<super::floating::Square>) {
        let kind = self.kind(index);
        let number = self.page_number(index);
        let fit_page = self.story_fit_page(index, self.section_index, kind);
        let numbers = StoryNumbers::on_page(number, number).with_fit_page(fit_page);
        let page_section = self.section;
        let section = margin_story(&page_section);
        let body = BodyArea {
            top: self.page_top(index),
            end: self.body_bottom_of(index),
            notes: Length::ZERO,
        };
        let part = self.section_layout(self.section_index);
        let (headers, footers) = (part.headers.clone(), part.footers.clone());
        let (mut squares, mut bands) =
            self.with_story_margin_area(&page_section, &section, body, |layout| {
                let mut squares = Vec::new();
                let mut bands = Vec::new();
                let mut collect = |story: Layout<'_>| {
                    squares.extend(story.squares);
                    bands.extend(story.bands);
                    for shape in story.output.story_frame_wraps {
                        match shape {
                            super::UpwardShape::Band(b) => bands.push(b),
                            super::UpwardShape::Square(s) => squares.push(s),
                        }
                    }
                };
                if let Some(header) = headers.get(kind) {
                    let hdr = layout.header_layout(&section, header, section.header, numbers);
                    collect(hdr);
                }
                if let Some(footer) = footers.get(kind) {
                    let height = layout.footer_height(&section, footer, numbers);
                    let top = footer_start(section.height - section.footer, height);
                    let ftr = layout.footer_layout(&section, footer, top, numbers);
                    collect(ftr);
                }
                (squares, bands)
            });
        // Drawings placed from the page or its margins keep the text out from the top of their
        // page, also before the paragraph that anchors them.
        squares.extend(
            self.context
                .earlier
                .wraps
                .squares
                .iter()
                .filter(|(page, _)| *page == index)
                .map(|(_, s)| s.clone()),
        );
        bands.extend(
            self.context
                .earlier
                .wraps
                .bands
                .iter()
                .filter(|(page, _)| *page == index)
                .map(|(_, b)| *b),
        );
        for upward in self
            .context
            .earlier
            .wraps
            .upward
            .iter()
            .filter(|u| u.page == index)
        {
            match &upward.wrap {
                super::UpwardShape::Band(b) => bands.push(*b),
                super::UpwardShape::Square(s) => squares.push(s.clone()),
            }
        }
        (bands, squares)
    }

    /// Takes the items of the page being filled, with the drawings behind the text first and
    /// the drawings in front of it last, each layer from the bottom of its stack up.
    fn page_items(&mut self) -> Vec<Item> {
        self.placed_page_items().0
    }

    /// Takes the items of the page being filled as [`Self::page_items`] does, with the places
    /// of the items of its body entries among them.
    fn placed_page_items(&mut self) -> (Vec<Item>, BodyPlaces) {
        let stacked = |mut layer: Vec<(u64, Item)>| {
            layer.sort_by_key(|(stack, _)| *stack);
            layer.into_iter().map(|(_, item)| item)
        };
        let prefix = self.behind.len() + self.items.page_fills_len();
        let mut items: Vec<Item> = stacked(std::mem::take(&mut self.behind)).collect();
        let (mut body, places) = self.items.take();
        items.append(&mut body);
        items.extend(stacked(std::mem::take(&mut self.front)));
        (items, BodyPlaces::new(prefix, places))
    }

    /// Moves the body of the page being filled down by half the room below it, or by all of
    /// it, when its section centers the body or puts it at the bottom margin. Drawings that
    /// float and the notes stay where they are.
    fn align_page(&mut self) {
        // The body ends below the space after its last paragraph.
        let after = self.previous.as_ref().map_or(Length::ZERO, |p| p.after);
        let notes = self.notes_height();
        let room = self.page_bottom() - notes - self.y - after;
        let Some(room) = decisions::aligned_room(&self.context.quirks, notes > Length::ZERO, room)
        else {
            return;
        };
        let dy = match self.section.vertical {
            PageAlign::Top => return,
            PageAlign::Center => room.div_toward_zero(2),
            PageAlign::Bottom => room,
        };
        if dy > Length::ZERO && self.column.cell.is_none() {
            self.shift(0..self.items.len(), dy);
        }
    }

    /// Whether nothing has been laid out on the page being filled yet, a floating drawing
    /// included.
    pub(super) fn page_is_empty(&self) -> bool {
        self.items.is_empty() && self.behind.is_empty() && self.front.is_empty()
    }

    /// Whether the page being filled has no line yet: nothing is laid out on it, and the
    /// first column is at the top of the page. An empty paragraph draws nothing and takes its
    /// line, so a page that holds only empty paragraphs is full at its foot as any other.
    pub(super) fn page_has_no_line(&self) -> bool {
        self.page_is_empty()
            && self.column_index == 0
            && self.y <= self.page_top(self.output.pages.len())
    }

    pub(super) fn new_page(&mut self) {
        self.place_endnote_continuation_notice();
        // Before the page's alignment, which moves the lines with the text.
        self.close_frame_part();
        self.paint_column_separators();
        self.clip_column_pictures();
        self.align_page();
        let index = self.output.pages.len();
        let area = BodyArea {
            top: self.page_top(index),
            end: self.body_bottom_of(index),
            notes: self.notes_height(),
        };
        self.place_notes();
        let info = self.page_info(index);
        self.output.page_infos.push(info);
        let page_text =
            self.chapter_prefix().unwrap_or_default() + &self.section.page_number(info.number);
        self.output.page_numbers.push(page_text);
        self.output.body_areas.push(area);
        let cells = self.cell_slots_flat();
        let (items, body_places) = self.placed_page_items();
        self.place_cell_slots(cells, &body_places);
        self.output.page_body_places.push(body_places);
        // A page keeps its exact size; the target's PDF writer rounds it in the output stage.
        // The page carries its section's orientation to the PDF writer's page offsets.
        let section = &self.section;
        self.output.pages.push(Page::new(
            section.width,
            section.height,
            section.orientation,
            items,
        ));
        crate::work::count(crate::work::Counter::PagesLaidOut, 1);
        if let Some(index) = self.pending.take() {
            let saved = self.output.line_count;
            self.adopt(index);
            if self.needs_restart_blank_page(index) {
                self.output.blank_pages.push(self.output.pages.len());
                self.new_page();
                self.adopt(index);
            }
            if self
                .section
                .line_numbers
                .is_some_and(|n| n.restart == crate::body::LineNumberRestart::NewSection)
            {
                self.output.line_count = saved;
            }
            // A continuous section started on the page before, so this page is not its first.
            self.section_title_page = None;
        } else if self.settings.side_margins != crate::styles::SideMargins::Section {
            // The new page takes the side margins of its side.
            let section = self.section_of(self.section_index);
            self.take_side_margins(&section);
            self.set_columns();
        }
        if self.context.earlier.header_styles.0.is_some() {
            self.measure_body();
        }
        self.start_wraps();
        self.move_to_body_top(self.output.pages.len());
        self.first_column();
        if self.endnote.is_some() {
            self.endnote_continuation();
        }
    }

    /// Moves the cursor to the body's top on the page of `index`. The body's top at the top
    /// margin, a length of whole twips from the page's top, starts the cursor's twips rest; a
    /// body below its header takes the rest at the header's end where the header carries one
    /// (`HeaderTwips::FromDistance`), and otherwise starts none.
    pub(super) fn move_to_body_top(&mut self, index: usize) {
        let top = self.body_top_of(index);
        self.move_to(top.at());
        match top {
            // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
            BodyTop::Margin(at) => self.start_twips(at),
            // quirk: HeaderTwips::FromDistance (src/quirks.rs)
            BodyTop::BelowHeader(_, twips) => self.set_twips(twips),
        }
    }
}

/// Where a footer starts so that it ends at `bottom` without a height rest, from the height and
/// the height rest of its first pass from 0: the bottom less that height, and the opposite of
/// that rest, carried into whole half-EMUs as the cursor carries a rest, so that the place and
/// its rest together are the exact top.
fn footer_start(bottom: Length, (height, rest): (Length, i64)) -> (Length, i64) {
    let carry = f_office_units::div_round(-rest, REST_PARTS);
    (
        bottom - height + Length::from_units(carry),
        -rest - carry * REST_PARTS,
    )
}

/// Takes the records of the lines of a story laid out on its own, for the page `index` and
/// the story that the kind of the layout's story names; none for a kind whose lines are not
/// recorded.
fn story_lines(layout: &mut Layout<'_>, index: usize) -> Vec<PlacedLine> {
    let mut lines = std::mem::take(&mut layout.output.placed);
    let Some(story) = layout
        .story
        .as_ref()
        .and_then(|story| story.kind.line_story())
    else {
        return Vec::new();
    };
    for line in &mut lines {
        line.page = index;
        line.story = story;
    }
    lines
}

/// The story of the footnote `id`, whose mark shows `label`.
fn footnote(label: NoteLabel, id: NoteId) -> Story {
    Story {
        kind: StoryKind::Footnote { id },
        numbers: StoryNumbers::of_note(label),
    }
}

/// The story of a footnote separator, whose fields show page 1 of 1.
const fn note_separator(separator: Separator) -> Story {
    Story {
        kind: StoryKind::NoteSeparator(separator),
        numbers: StoryNumbers::PAGE_ONE,
    }
}

/// The outer edges of a section's page borders on the device, with each side `width` wide:
/// each side's space from the page's edge, or, measured from the text, its space and width
/// outside the margins, put on the device's dots as [`Device::page_border_edges`] says.
fn outer_edges(
    borders: &PageBorders,
    (section, device): (&Section, &Device),
    width: Edges<Length>,
) -> Edges<Length> {
    let space = borders.sides.map(|side| match side {
        Some(PageSide::Line(border)) => border.space,
        Some(PageSide::Art(art)) => art.space,
        Some(PageSide::Pieces(pieces)) => pieces.space,
        None => Length::ZERO,
    });
    let (page_w, page_h) = (section.width, section.height);
    let from = if borders.from_page {
        Edges {
            left: Length::ZERO,
            top: Length::ZERO,
            right: page_w,
            bottom: page_h,
        }
    } else {
        Edges {
            left: section.left,
            top: section.top,
            right: page_w - section.right,
            bottom: page_h - section.bottom,
        }
    };
    device.page_border_edges((from, borders.from_page), (space, width))
}

/// The style and size of each art side, and of each side of pieces, that a page border could
/// not draw for want of its pictures or masks.
type UndrawnSides = (Vec<(ArtStyle, u32)>, Vec<(PieceStyle, u32)>);

/// The lines of a section's page borders, as filled rectangles. A line's outer edge lies its
/// space from the page edge, or, measured from the text, its space and width outside the
/// margins. The top and bottom lines run across the whole box, and the side lines down it.
/// Word puts each outer edge on a device dot as the quirk `PageBorderEdges` says
/// ([`Device::page_border_edges`]), and each line on the device as the quirk `PageBorderLines`
/// says ([`Device::page_border_lines`]).
/// The bands of a 3-D style touch, and where two sides of 3-D styles meet, their bands nest
/// ([`band_ends`]); as the target's `drawing` says ([`SideDrawing`]), the lines of two sides of
/// more than one line join as [`corner_join`] says, the gaps between a side's lines are painted
/// white ([`side_rects`]), and a side of a dash style is drawn in pieces ([`dashed_side`]). A
/// side of an art style is as wide as its corner square, and its pictures
/// come from `pictures` ([`art_borders::art_items`]). A side of pieces, such as `wave`, is as wide
/// as its band, and its pieces take their masks from `pictures`
/// ([`piece_borders::piece_items`]). This adds the items to `items` and gives the style and size
/// of each art side whose picture `pictures` lacks, and of each side of pieces for which it lacks
/// a mask and which it does not draw as waves, with whether the limit of dashed items made a
/// piece of a dashed side, or a side of waves, whole.
fn page_borders(
    borders: &PageBorders,
    (section, device): (&Section, &Device),
    (drawing, mirrored): (SideDrawing, bool),
    pictures: &ArtPictures,
    items: &mut Vec<Item>,
) -> (UndrawnSides, bool) {
    let thick = |width: Length| device.page_border_line(width);
    let written = borders.sides.map(|side| {
        side.and_then(PageSide::line)
            .map(|b| device.drawn_border(b))
    });
    let sides = if mirrored {
        Edges {
            right: written.right.map(mirrored_by_shadow),
            bottom: written.bottom.map(mirrored_by_shadow),
            ..written
        }
    } else {
        written
    };
    let arts = borders.sides.map(|side| side.and_then(PageSide::art));
    let pieces = borders.sides.map(|side| side.and_then(PageSide::pieces));
    let art_width = |(art, pieces): (Option<ArtSide>, Option<PieceSide>)| {
        art.map(|art| device.dots(art_borders::corner_dots(art.size, device)))
            .or_else(|| pieces.map(|side| device.dots(side.style.band_and_tile(side.size).0)))
    };
    // Each side's lines as their offset from its top or left edge and their thickness; the
    // outer edge of the top and the left sides is their top or left.
    let lines_of = |side: Option<Border>, outer_first: bool| {
        side.map_or_else(Vec::new, |b| {
            if b.touches() {
                b.touching_lines(thick)
            } else {
                device.page_border_lines(b, thick(b.width), outer_first)
            }
        })
    };
    let drawn = Edges {
        left: lines_of(sides.left, true),
        top: lines_of(sides.top, true),
        right: lines_of(sides.right, false),
        bottom: lines_of(sides.bottom, false),
    };
    let width = Edges {
        left: art_width((arts.left, pieces.left))
            .unwrap_or_else(|| side_width(sides.left, &drawn.left, thick)),
        top: art_width((arts.top, pieces.top))
            .unwrap_or_else(|| side_width(sides.top, &drawn.top, thick)),
        right: art_width((arts.right, pieces.right))
            .unwrap_or_else(|| side_width(sides.right, &drawn.right, thick)),
        bottom: art_width((arts.bottom, pieces.bottom))
            .unwrap_or_else(|| side_width(sides.bottom, &drawn.bottom, thick)),
    };
    // Whether each side is a side of pieces, whose nest is its whole band.
    let of_pieces = pieces.map(|side| side.is_some());
    let nest = |side: Option<Border>, lines: &[(Length, Length)], band: (Length, bool), is_band| {
        if is_band {
            Nest::band(band.0)
        } else {
            side_nest(side, lines, band)
        }
    };
    let nests = Edges {
        left: nest(sides.left, &drawn.left, (width.left, true), of_pieces.left),
        top: nest(sides.top, &drawn.top, (width.top, true), of_pieces.top),
        right: nest(
            sides.right,
            &drawn.right,
            (width.right, false),
            of_pieces.right,
        ),
        bottom: nest(
            sides.bottom,
            &drawn.bottom,
            (width.bottom, false),
            of_pieces.bottom,
        ),
    };
    let shadows = Shadows::of(&borders.sides, &nests);
    let with_shadow = Edges {
        left: width.left + shadows.room.left,
        top: width.top + shadows.room.top,
        right: width.right + shadows.room.right,
        bottom: width.bottom + shadows.room.bottom,
    };
    let edges = shadows.line_edges(outer_edges(borders, (section, device), with_shadow));
    shadows.bars(items, &borders.sides, (edges, &nests));
    // The bottom side as the top would draw it, for the piece over the right side's room.
    let over_right = written
        .bottom
        .map(|side| (side, lines_of(Some(side), true)));
    let limited = sides_rects(
        items,
        (&sides, &drawn, &nests),
        (edges, &width),
        (drawing, of_pieces),
        (&shadows, over_right),
    );
    let missing_art = art_borders::art_items(&arts, edges, device, pictures, items);
    let (missing_pieces, limited_waves) = piece_borders::piece_items(
        &pieces,
        (edges, width),
        (device, drawing.waves),
        pictures,
        items,
    );
    ((missing_art, missing_pieces), limited || limited_waves)
}

/// The bottom or the right side `border` with its lines in the reverse order where it has a
/// shadow.
fn mirrored_by_shadow(border: Border) -> Border {
    if border.shadow {
        border.mirrored()
    } else {
        border
    }
}

/// A side of a page border at a corner: its lines, whether it is a side of pieces, and its
/// dashes.
type CornerSide = (Option<Border>, bool, Option<DashStyle>);

/// The sides of a page border at its corners: their lines, whether each is a side of pieces, and
/// their dashes ([`CornerSide`]).
type SidesAtCorners<'a> = (
    &'a Edges<Option<Border>>,
    Edges<bool>,
    Edges<Option<DashStyle>>,
);

/// How a page border's side of dashes is drawn over the band of the side that it meets at an end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EndPiece {
    /// As part of the side, whose dashes run on.
    Joined,
    /// As a piece of its own with the side's dashes.
    Dashed,
    /// With the dashes of the side that it meets, which the two sides share.
    Turned,
    /// Solid.
    Solid,
}

/// The dashes of a page border's side, and how it is drawn at its start and at its end.
type PieceDash = (DashStyle, (EndPiece, EndPiece));

/// How a target draws the sides of a page border: whether the lines of two sides of more than
/// one line nest at a corner (`nested`), whether the gaps between a side's lines are painted
/// white (`white_gaps`), whether a side of pieces without its masks is drawn as waves (`waves`),
/// and the dashes of each side, none where the side is drawn solid (`dashes`).
#[derive(Clone, Copy)]
struct SideDrawing {
    nested: bool,
    white_gaps: bool,
    waves: bool,
    dashes: Edges<Option<DashStyle>>,
}

/// The dashes of each side of the page border's sides `sides` whose dashes are `dashes`, and how
/// the top and the bottom are drawn over the sides down. Each has a piece of its own at its right
/// end, and at its left end where the left side has the same dashes and draws like it, unless
/// their shadows set them `apart`. The dashes of `dashSmallGap`, which are fixed to the page,
/// turn at the top corners into those of a side down that draws alike, and run on over one at
/// the bottom; where the two sides differ in color alone, the corner is solid. A side down runs
/// between the sides across and has no such piece.
fn side_piece_dashes(
    sides: &Edges<Option<Border>>,
    dashes: Edges<Option<DashStyle>>,
    apart: Corners<bool>,
) -> Edges<Option<PieceDash>> {
    let piece = |(side, dash): (Option<Border>, DashStyle),
                 (down, down_dash): (Option<Border>, Option<DashStyle>),
                 (apart, top): (bool, bool)| {
        let (Some(side), Some(down)) = (side, down) else {
            return EndPiece::Joined;
        };
        if apart || Some(dash) != down_dash || !side.draws_like(&down) {
            EndPiece::Joined
        } else if dash != DashStyle::SmallGap {
            EndPiece::Dashed
        } else if side.color != down.color {
            EndPiece::Solid
        } else if top {
            EndPiece::Turned
        } else {
            EndPiece::Dashed
        }
    };
    let across = |side: Option<Border>, dash: Option<DashStyle>, apart: (bool, bool), top: bool| {
        dash.map(|dash| {
            let start = piece((side, dash), (sides.left, dashes.left), (apart.0, top));
            let end = piece((side, dash), (sides.right, dashes.right), (apart.1, top));
            let end = if end == EndPiece::Joined {
                EndPiece::Dashed
            } else {
                end
            };
            (dash, (start, end))
        })
    };
    let down =
        |dash: Option<DashStyle>| dash.map(|dash| (dash, (EndPiece::Joined, EndPiece::Joined)));
    Edges {
        left: down(dashes.left),
        top: across(
            sides.top,
            dashes.top,
            (apart.top_left, apart.top_right),
            true,
        ),
        right: down(dashes.right),
        bottom: across(
            sides.bottom,
            dashes.bottom,
            (apart.bottom_left, apart.bottom_right),
            false,
        ),
    }
}

/// Adds to `items` the lines of the page border's sides `sides`, whose lines are `drawn` and
/// whose nests are `nests`, in the box whose outer edges are `edges`, each side `width` wide.
/// Each corner joins its two sides as [`corner_join`] says, with the `drawing`'s `nested`, or,
/// where a side of lines meets a side of pieces (`pieced`) or where one of its two sides is
/// drawn with the `drawing`'s dashes, with the side across over ([`meets_pieces`]); with its
/// `white_gaps` each side's gaps are painted white ([`side_rects`]), and a side of dashes is
/// drawn in pieces ([`dashed_side`], [`side_piece_dashes`]). Where the `shadows` lie apart at a
/// corner, the side across runs over the room of the side down's shadow too; over that of the
/// right side, a bottom side with a shadow of its own ends in a piece with the lines of
/// `over_right`, the side as the top would draw it, below its bar ([`Shadows::bars`]). Says
/// whether the limit of dashed items made a piece whole.
fn sides_rects(
    items: &mut Vec<Item>,
    (sides, drawn, nests): SideLines<'_>,
    (edges, width): (Edges<Length>, &Edges<Length>),
    (drawing, pieced): (SideDrawing, Edges<bool>),
    (shadows, over_right): (&Shadows, Option<LinedSide>),
) -> bool {
    let Edges {
        left,
        top,
        right,
        bottom,
    } = edges;
    let joins = corner_joins(
        (sides, pieced, drawing.dashes),
        nests,
        (drawing.nested, shadows.apart),
    );
    let piece_dashes = side_piece_dashes(sides, drawing.dashes, shadows.apart);
    let right_piece =
        over_right.filter(|_| shadows.apart.bottom_right && shadows.room.bottom > Length::ZERO);
    let over = over_corners(shadows, nests, right_piece.is_some());
    let box_across = |y: Length, height: Length, before: Length, after: Length| {
        [left - before, y, right + after - (left - before), height]
    };
    // The lines in the order top, left, bottom and right, each with its box, whether it runs
    // across, whether its outer edge is its top or left, its own parts, and the joins and the
    // sides at its ends: the top and bottom lines run across, and the side lines down.
    let lines = [
        (
            (sides.top, &drawn.top, piece_dashes.top),
            box_across(top, width.top, over.top_left.0, over.top_right.0),
            true,
            true,
            (
                &nests.top,
                (
                    (joins.top_left, &over.top_left.1),
                    (joins.top_right, &over.top_right.1),
                ),
            ),
        ),
        (
            (sides.left, &drawn.left, piece_dashes.left),
            [left, top, width.left, bottom - top],
            false,
            true,
            (
                &nests.left,
                (
                    (joins.top_left, &nests.top),
                    (joins.bottom_left, &nests.bottom),
                ),
            ),
        ),
        (
            (sides.bottom, &drawn.bottom, piece_dashes.bottom),
            box_across(
                bottom - width.bottom,
                width.bottom,
                over.bottom_left.0,
                over.bottom_right.0,
            ),
            true,
            false,
            (
                &nests.bottom,
                (
                    (joins.bottom_left, &over.bottom_left.1),
                    (joins.bottom_right, &over.bottom_right.1),
                ),
            ),
        ),
        (
            (sides.right, &drawn.right, piece_dashes.right),
            [right - width.right, top, width.right, bottom - top],
            false,
            false,
            (
                &nests.right,
                (
                    (joins.top_right, &nests.top),
                    (joins.bottom_right, &nests.bottom),
                ),
            ),
        ),
    ];
    let mut limited = false;
    for ((side, drawn, dash), bounds, across, outer_first, (own, ends)) in lines {
        if let Some(border) = side {
            limited |= side_rects(
                items,
                (border, drawn, dash),
                bounds,
                (across, outer_first, drawing.white_gaps),
                (own, ends),
            );
        }
    }
    if let Some(piece) = right_piece {
        let beside = (nests.right.inner, shadows.room.right);
        limited |= piece_over_right(items, piece, (edges, width.bottom), beside, drawing);
    }
    limited
}

/// How the sides of a page border, `sides` with the dashes `dashes`, of which `pieced` are sides
/// of pieces, whose nests are `nests`, join at each corner, where the lines nest when `nested`: with the side across over where the two sides' shadows lie
/// `apart` there, where a side of lines meets a side of pieces ([`meets_pieces`]), and where one
/// of two sides has dashes, and else as [`corner_join`] says.
fn corner_joins(
    (sides, pieced, dashes): SidesAtCorners<'_>,
    nests: &Edges<Nest>,
    (nested, apart): (bool, Corners<bool>),
) -> Corners<Join> {
    let join = |(across, a): (CornerSide, &Nest), (down, d): (CornerSide, &Nest), apart: bool| {
        let with_dash = across.0.is_some() && down.0.is_some() && (across.2.or(down.2)).is_some();
        if apart || with_dash || meets_pieces((across.0, down.0), (across.1, down.1)) {
            Join::AcrossOver
        } else {
            corner_join((across.0, a), (down.0, d), nested)
        }
    };
    let top = ((sides.top, pieced.top, dashes.top), &nests.top);
    let bottom = ((sides.bottom, pieced.bottom, dashes.bottom), &nests.bottom);
    let left = ((sides.left, pieced.left, dashes.left), &nests.left);
    let right = ((sides.right, pieced.right, dashes.right), &nests.right);
    Corners {
        top_left: join(top, left, apart.top_left),
        top_right: join(top, right, apart.top_right),
        bottom_left: join(bottom, left, apart.bottom_left),
        bottom_right: join(bottom, right, apart.bottom_right),
    }
}

/// How far a side across of a page border with the nests `nests` runs at each corner beyond the
/// outer edge of the side down that it meets, and that side as it meets it: over the room of the
/// side down's shadow where the `shadows` lie apart. With a piece of its own over the right side
/// (`right_piece`), the bottom side stops before that side instead.
fn over_corners(
    shadows: &Shadows,
    nests: &Edges<Nest>,
    right_piece: bool,
) -> Corners<(Length, Nest)> {
    let Shadows { room, apart } = shadows;
    let over = |apart: bool, room: Length, nest: &Nest| {
        if apart {
            (room, Nest::band(nest.inner + room))
        } else {
            (Length::ZERO, nest.clone())
        }
    };
    Corners {
        top_left: over(apart.top_left, room.left, &nests.left),
        top_right: over(apart.top_right, room.right, &nests.right),
        bottom_left: over(apart.bottom_left, room.left, &nests.left),
        bottom_right: if right_piece {
            (-nests.right.inner, Nest::default())
        } else {
            over(apart.bottom_right, room.right, &nests.right)
        },
    }
}

/// Adds to `items` the piece of a page border's bottom side over the right side and the room of
/// its shadow, `border` with the places `lines` of its lines, below the bottom side's bar: at the
/// bottom right corner of the lines' outer edges `edges`, over a right side that is `inner` wide
/// with the shadow's `room`, as high as the bottom side's `width`. Says whether the limit of
/// dashed items made it whole.
fn piece_over_right(
    items: &mut Vec<Item>,
    (border, lines): LinedSide,
    (edges, width): (Edges<Length>, Length),
    (inner, room): (Length, Length),
    drawing: SideDrawing,
) -> bool {
    let own = side_nest(Some(border), &lines, (width, true));
    let end = (Join::Crossed, &Nest::default());
    let dash = drawing.dashes.bottom;
    let dash = dash.map(|dash| (dash, (EndPiece::Joined, EndPiece::Joined)));
    side_rects(
        items,
        (border, &lines, dash),
        [edges.right - inner, edges.bottom, inner + room, width],
        (true, true, drawing.white_gaps),
        (&own, (end, end)),
    )
}

/// Whether a corner joins a side of lines to a side of pieces, from the lines of the side across
/// and of the side down, `sides`, and whether each is a side of pieces, `pieced`. There the side
/// of lines down stops at the inner edge of the side of pieces across, and the side of lines
/// across runs to the outer edge of the side of pieces down, as a side of pieces meets a side of
/// another style.
const fn meets_pieces(
    (across, down): (Option<Border>, Option<Border>),
    (across_pieced, down_pieced): (bool, bool),
) -> bool {
    (across.is_some() && down_pieced) || (across_pieced && down.is_some())
}

/// One part of a border's side that nests at the corners, of a page border or of a paragraph's
/// box: a line, or the gap between two lines, as its distances from the side's outer edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct Part {
    /// The distance of the part's outer edge from the side's outer edge.
    outer: Length,
    /// The distance of the part's inner edge from the side's outer edge.
    inner: Length,
    /// Whether the part is a line; else it is a gap.
    pub(in crate::layout) line: bool,
}

/// A border's side as the sides at its ends meet it: its parts from its outer edge, none for a
/// side that does not nest ([`side_nest`]), and the distance of its innermost line's inner edge
/// from its outer edge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct Nest {
    /// The side's lines and the gaps between them, from its outer edge in.
    pub(in crate::layout) parts: Vec<Part>,
    /// The distance of the inner edge of the side's innermost line from its outer edge.
    inner: Length,
}

impl Nest {
    /// A side drawn as one band of the width `width` that does not nest, such as a side of
    /// pieces: its inner edge lies its width from its outer edge.
    const fn band(width: Length) -> Self {
        Self {
            parts: Vec::new(),
            inner: width,
        }
    }
}

/// The border's side `side` as the sides at its ends meet it, whose lines are `lines` at their
/// offsets and thicknesses in its band of the width `width` (`outer_first` when its outer edge
/// is the band's top or left). A side has parts, its lines and the gaps between them from its
/// outer edge in, when its lines touch (a 3-D style) or when it has more than one line.
pub(in crate::layout) fn side_nest(
    side: Option<Border>,
    lines: &[(Length, Length)],
    (width, outer_first): (Length, bool),
) -> Nest {
    let mut spans: Vec<(Length, Length)> = lines
        .iter()
        .map(|&(offset, thickness)| {
            if outer_first {
                (offset, offset + thickness)
            } else {
                (width - offset - thickness, width - offset)
            }
        })
        .collect();
    spans.sort_by_key(|&(outer, _)| outer);
    let inner = spans.last().map_or(Length::ZERO, |&(_, inner)| inner);
    let has_parts = side.is_some_and(|b| b.touches() || lines.len() > 1);
    let mut parts: Vec<Part> = Vec::new();
    for (outer, inner) in spans.into_iter().filter(|_| has_parts) {
        if let Some(gap_outer) = parts.last().map(|last| last.inner)
            && outer > gap_outer
        {
            parts.push(Part {
                outer: gap_outer,
                inner: outer,
                line: false,
            });
        }
        parts.push(Part {
            outer,
            inner,
            line: true,
        });
    }
    Nest { parts, inner }
}

/// How the lines of two sides of a border meet at the corner that they share, of a page border
/// or of a paragraph's box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum Join {
    /// Each side's lines run through the corner square.
    Crossed,
    /// The parts of the two sides nest ([`band_ends`]).
    Nested,
    /// The top or the bottom side runs its lines to the outer edge of the side that it meets,
    /// and that side's lines stop at its inner edge.
    AcrossOver,
}

/// How the border's side `across`, the top or the bottom, and the side `down`, the left or the
/// right, each with its [`Nest`], join at their corner. Two sides of 3-D styles nest. With
/// `nested`, two sides that draw the same lines ([`Border::draws_like`]) nest, and two that
/// differ, one of them with more than one line, join with the across side over. Every other
/// corner, of two single lines or where a side is missing, has its lines crossed.
pub(in crate::layout) fn corner_join(
    (across, across_nest): (Option<Border>, &Nest),
    (down, down_nest): (Option<Border>, &Nest),
    nested: bool,
) -> Join {
    let (Some(across), Some(down)) = (across, down) else {
        return Join::Crossed;
    };
    if across.touches() && down.touches() {
        return Join::Nested;
    }
    if !nested || (across_nest.parts.is_empty() && down_nest.parts.is_empty()) {
        return Join::Crossed;
    }
    if across.draws_like(&down) {
        Join::Nested
    } else {
        Join::AcrossOver
    }
}

/// The join of a border's side at one of its ends, and the side that it meets there.
type End<'a> = (Join, &'a Nest);

/// A side of a page border and the places of its lines.
type LinedSide = (Border, Vec<(Length, Length)>);

/// The sides of a page border, the places of each side's lines, and each side's nest.
type SideLines<'a> = (
    &'a Edges<Option<Border>>,
    &'a Edges<Vec<(Length, Length)>>,
    &'a Edges<Nest>,
);

/// Adds to `items` the lines `drawn` of the page border's side `border` in the box `[x, y, w,
/// h]`: across it from the left when `across`, else down it from the top, at their offsets
/// and thicknesses. With `outer_first` the first line lies at the side's outer edge. The lines
/// of the side, whose nest is `own`, end where they join the sides at its ends, `ends`
/// ([`band_ends`]). With `white_gaps`, a side with gaps is drawn part by part from its outer
/// edge in, each gap a white band that ends as a line of its part number would
/// ([`side_parts_rects`]). A side of one line with the dashes of `dash` is drawn in pieces
/// ([`dashed_side`]): a side across is cut at the inner edge of the side that it meets at its
/// right end, and at that of the side at its left end only where `dash` says that it keeps a
/// piece there ([`EndPiece`]); a side down, which runs between the bands of the sides across, is
/// not cut. Says whether the limit of dashed items made a piece whole.
fn side_rects(
    items: &mut Vec<Item>,
    (border, drawn, dash): (Border, &[(Length, Length)], Option<PieceDash>),
    [x, y, w, h]: [Length; 4],
    (across, outer_first, white_gaps): (bool, bool, bool),
    (own, ends): (&Nest, (End<'_>, End<'_>)),
) -> bool {
    let colors = border.line_colors();
    let count = drawn.len();
    // The color of the line at the depth `depth` from the side's outer edge.
    let color_at = |depth: usize| {
        let index = if outer_first {
            depth
        } else {
            count - 1 - depth
        };
        colors.get(index).copied()
    };
    let has_gap = own.parts.iter().any(|part| !part.line);
    if white_gaps && has_gap && !border.touches() {
        side_parts_rects(
            items,
            [x, y, w, h],
            (across, outer_first),
            own,
            ends,
            color_at,
        );
        return false;
    }
    // Where a side of dashes is cut along it, the cut at its start only where it keeps a piece
    // there; a cut at the side's own end is none.
    let cuts = |at_start: EndPiece| {
        if across {
            let start = if at_start == EndPiece::Joined {
                Length::ZERO
            } else {
                ends.0.1.inner
            };
            (x + start, x + w - ends.1.1.inner)
        } else {
            (y, y + h)
        }
    };
    let mut limited = false;
    for (index, (&(offset, thickness), color)) in
        drawn.iter().zip(colors.iter().copied()).enumerate()
    {
        let depth = if outer_first {
            index
        } else {
            count - 1 - index
        };
        // The number of the line's part from the side's outer edge, counting the gaps.
        let part = own
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| part.line)
            .nth(depth)
            .map(|(number, _)| number);
        let nested = band_ends(part, across, ends);
        let [x, y, width, height] = if across {
            [x + nested.0, y + offset, w - nested.0 - nested.1, thickness]
        } else {
            [x + offset, y + nested.0, thickness, h - nested.0 - nested.1]
        };
        let line = Rect {
            x,
            y,
            width,
            height,
            color,
        };
        match dash.filter(|_| count == 1) {
            Some(dash) => {
                limited |= dashed_side(items, (&line, dash), cuts(dash.1.0), across);
            }
            None => items.push(Item::Rect(line)),
        }
    }
    limited
}

/// Adds to `items` the line `line` of a page border's side of one line with the dashes `dash`,
/// across the page when `across`, else down it, in its pieces: from its start to `cuts.0`, from
/// there to `cuts.1` and from there to its end, each drawn as its dashes from a dash at the
/// piece's start, as [`dashes::drawn_piece`] draws them, the first and the last piece as `dash`
/// says ([`EndPiece`]). A piece at an end as long as the line is wide is so drawn whole, unless
/// its dashes are fixed to the page. Says whether the limit of dashed items made a piece whole.
fn dashed_side(
    items: &mut Vec<Item>,
    (line, (dash, at_ends)): (&Rect, PieceDash),
    cuts: (Length, Length),
    across: bool,
) -> bool {
    let direction = if across {
        Direction::Across
    } else {
        Direction::Down
    };
    let edges = Edges {
        left: line.x,
        top: line.y,
        right: line.x + line.width,
        bottom: line.y + line.height,
    };
    let (start, end) = dashes::span(edges, direction);
    let first = cuts.0.clamp(start, end);
    let last = cuts.1.clamp(first, end);
    let mut limited = false;
    for (from, to, drawn) in [
        (start, first, at_ends.0),
        (first, last, EndPiece::Joined),
        (last, end, at_ends.1),
    ] {
        if to <= from {
            continue;
        }
        let piece = dashes::along(edges, (from, to), direction);
        let held = items.iter().map(painted).sum();
        let (dash, direction) = match drawn {
            EndPiece::Joined | EndPiece::Dashed => (Some(dash), direction),
            EndPiece::Turned => (Some(dash), direction.turned()),
            EndPiece::Solid => (None, direction),
        };
        let (item, made_whole) = dashes::drawn_piece(piece, (dash, line.color), direction, held);
        limited |= made_whole;
        items.push(item);
    }
    limited
}

/// Adds to `items` each part of a page border's side whose nest is `own`, in the box `[x, y, w,
/// h]`, from its outer edge in: a line in its color, `color_at` its depth among the lines, and a
/// gap in white. Each part ends where a part of its number ends at the joins `ends`
/// ([`band_ends`]); across the box when `across`, else down it, and with `outer_first` the
/// side's outer edge is the box's top or left.
fn side_parts_rects(
    items: &mut Vec<Item>,
    [x, y, w, h]: [Length; 4],
    (across, outer_first): (bool, bool),
    own: &Nest,
    ends: (End<'_>, End<'_>),
    color_at: impl Fn(usize) -> Option<Rgb>,
) {
    let mut depth = 0;
    for (number, part) in own.parts.iter().enumerate() {
        let color = if part.line {
            depth += 1;
            color_at(depth - 1)
        } else {
            Some(Rgb::WHITE)
        };
        let Some(color) = color else { continue };
        let (start, end) = band_ends(Some(number), across, ends);
        let thickness = part.inner - part.outer;
        let [x, y, width, height] = match (across, outer_first) {
            (true, true) => [x + start, y + part.outer, w - start - end, thickness],
            (true, false) => [x + start, y + h - part.inner, w - start - end, thickness],
            (false, true) => [x + part.outer, y + start, thickness, h - start - end],
            (false, false) => [x + w - part.inner, y + start, thickness, h - start - end],
        };
        items.push(Item::Rect(Rect {
            x,
            y,
            width,
            height,
            color,
        }));
    }
}

/// How wide a page border's side `side` is on the device, whose lines are `lines`: a side of
/// a 3-D style as wide as its bands as drawn, and any other its width rounded by `thick`.
fn side_width(
    side: Option<Border>,
    lines: &[(Length, Length)],
    thick: impl Fn(Length) -> Length,
) -> Length {
    side.map_or(Length::ZERO, |b| {
        if b.touches() {
            lines.iter().map(|(_, thickness)| *thickness).sum()
        } else {
            thick(b.width)
        }
    })
}

/// How far the line of a border's side that is its part `part` from its outer edge, a gap
/// counting as a part (none for a side without parts), stops short of each end of the side,
/// where it joins the sides `ends`. Where the lines cross, it runs to the end. Where the across
/// side runs over, a line of the top or the bottom (`across`) runs to the end, and a line of the
/// left or the right side stops at the inner edge of the top's or the bottom's innermost line.
/// Where the parts nest, a line of the top or the bottom runs to the outer edge of the other
/// side's part of the same number and covers the corner square that they share, and a line of
/// the left or the right side stops at the inner edge of the top's or the bottom's part of the
/// same number; where the other side has fewer parts, the line stops at its inner edge. A point
/// of the corner square so takes the part whose number is the smaller of its two numbers, as the
/// bands of the 3-D styles do.
fn band_ends(
    part: Option<usize>,
    across: bool,
    (start, end): (End<'_>, End<'_>),
) -> (Length, Length) {
    let reach = |(join, other): End<'_>| match join {
        Join::Crossed => Length::ZERO,
        Join::AcrossOver => {
            if across {
                Length::ZERO
            } else {
                other.inner
            }
        }
        Join::Nested => match (part.map(|part| other.parts.get(part)), other.parts.last()) {
            (None, _) | (_, None) => Length::ZERO,
            (Some(Some(meets)), _) => {
                if across {
                    meets.outer
                } else {
                    meets.inner
                }
            }
            (Some(None), Some(last)) => last.inner,
        },
    };
    (reach(start), reach(end))
}

#[cfg(test)]
mod tests;
