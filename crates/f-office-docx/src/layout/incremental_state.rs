//! Resumable body-layout state (`LayoutState` + `BodyCursor`) allowing `IncrementalLayout`
//! to pause after Page 1 and advance in bounded worker slices without holding `'a` borrows.

use std::borrow::Cow;
use std::rc::Rc;

use f_office_paint::{Item, Page, Rect, Rgb};
use f_office_units::Length;

use crate::body::{Block, Body, ParagraphId, Section, Sections};
use crate::note_setup::NoteLabel;
use crate::numbering::{NumberContext, Numbering};
use crate::table::Table;
use crate::text::{Shaper, ShaperState};

use super::columns;
use super::floating;
use super::frames;
use super::line;
use super::markup::{CommentMarkup, CommentMarkupState};
use super::measure;
use super::notes;
use super::output;
use super::page_items;
use super::paragraph::{HeldBorders, NewPageSpace, ParagraphChunkState, PartFrame, Previous};
use super::sections::{SectionFlow, SectionIndex};
use super::{
    AlignedParts, Band, BodyTop, CellPlace, Column, Context, Layout, PageWraps, PlacedLine, Rest,
    SectionLayout, Story, TableChain, TableTwips, TwipsRest, UpwardWrap,
};

/// Owned, lifetime-free snapshot of [`Layout`] preserved between incremental slices.
pub(crate) struct LayoutState {
    numbering: Numbering,
    device: crate::grid::Device,
    section: Section,
    shaper: ShaperState,
    items: page_items::PageItems,
    y: Length,
    y_rest: i64,
    y_twips: Option<TwipsRest>,
    table_twips: TableTwips,
    previous: Option<Previous>,
    tops: [BodyTop; 3],
    bottoms: [Length; 3],
    story: Option<Story>,
    body_part: Rc<f_office_warnings::Name>,
    output: output::PassOutput,
    page_notes: notes::PageNotes,
    endnote: Option<NoteLabel>,
    endnote_notice: super::endnotes::EndnoteNotice,
    last_line_text_end: Length,
    comment_markup: CommentMarkupState,
    page: Option<Section>,
    story_notes: Length,
    story_margins: (Length, Length),
    story_page: Option<usize>,
    style_page: Option<(Rc<super::style_refs::StyledPages>, usize)>,
    number_context: Option<NumberContext>,
    bands: Vec<Band>,
    hyphen_runs: Option<Vec<measure::HyphenRun>>,
    measured: measure::MeasuredParagraph,
    squares: Vec<floating::Square>,
    frame_boxes: Vec<frames::FrameBox>,
    frame_places: Vec<(usize, Length)>,
    same_baseline: Vec<floating::NarrowedPiece>,
    line_floor: Option<Length>,
    behind: Vec<(u64, Item)>,
    front: Vec<(u64, Item)>,
    column: Column,
    columns: Vec<(Length, Length)>,
    column_index: usize,
    column_top: Length,
    column_ends: Vec<Length>,
    pre_wrap_column_end: Option<Length>,
    section_end_paragraph: Option<(ParagraphId, bool)>,
    suppress_trailing_page_break: Option<ParagraphId>,
    balance: Option<columns::Balance>,
    section_top: columns::SectionTop,
    page_marks: Option<columns::PageMarks>,
    fragment: Option<super::table::Fragment>,
    cell_carried: bool,
    cell_floor: Option<super::table::CellFloor>,
    cell_top: Option<Length>,
    cell_sides: Option<(Length, Length)>,
    cell_prev_style: Option<String>,
    cell_start: super::CellStart,
    table_prev_style: Option<String>,
    body_floatings: usize,
    cell_floatings: usize,
    cell_upward_earlier: Vec<UpwardWrap>,
    cell_upward_found: Vec<UpwardWrap>,
    story_earlier_wraps: Option<Box<PageWraps>>,
    started: bool,
    after_break: bool,
    alone_break: Option<Previous>,
    section_previous: Option<Previous>,
    table_chain: TableChain,
    page_from_break: Option<usize>,
    break_numbers: (usize, (i64, usize)),
    grid_pitch: Option<Length>,
    following_after: Option<Length>,
    kept_tail: Option<usize>,
    centered_middle: Option<line::centered::CenteredMiddle>,
    east_asian_axis: Option<Length>,
    aligned_parts: Option<AlignedParts>,
    glyph_places: Vec<(usize, Length)>,
    own_space_before: Length,
    first_space_before: Length,
    held_borders: HeldBorders,
    drawings_under_fill: Option<page_items::FillsEntry>,
    open_frame: Option<PartFrame>,
    new_page_space: NewPageSpace,
    last_bar: Option<(usize, usize)>,
    text_part: ((usize, usize), (u32, u32)),
    text_piece_length: Option<usize>,
    section_index: SectionIndex,
    section_first_page: usize,
    section_title_page: Option<usize>,
    number_start: i64,
    pending: Option<usize>,
    table_number: usize,
    cell_place: Option<CellPlace>,
    east_asian_text: super::BodyEastAsian,
}

/// Resumable cursor across sections, block chunks, and paragraphs of a body.
#[derive(Default)]
pub(crate) struct BodyCursor {
    section_index: usize,
    section_begin: usize,
    section_entered: bool,
    chunk_index: usize,
    joined_table: Option<Table>,
    paragraph_chunk: Option<ParagraphChunkState>,
    /// Approximate count of body blocks processed so far (for progress reporting).
    pub(crate) blocks_done: usize,
}

impl BodyCursor {
    /// Whether all sections have been processed.
    #[must_use]
    pub(crate) const fn is_done(&self, section_count: usize) -> bool {
        self.section_index >= section_count
    }

    fn advance_section(&mut self, next_begin: Option<usize>) {
        if let Some(end) = next_begin {
            self.section_begin = end;
        }
        self.section_index += 1;
        self.section_entered = false;
        self.chunk_index = 0;
        self.joined_table = None;
        self.paragraph_chunk = None;
    }
}

impl<'a> Layout<'a> {
    /// Detaches all owned mutable fields into a lifetime-free [`LayoutState`].
    pub(crate) fn into_state(self) -> LayoutState {
        LayoutState {
            numbering: self.numbering,
            device: self.device,
            section: self.section,
            shaper: self.shaper.into_state(),
            items: self.items,
            y: self.y,
            y_rest: self.y_rest,
            y_twips: self.y_twips,
            table_twips: self.table_twips,
            previous: self.previous,
            tops: self.tops,
            bottoms: self.bottoms,
            story: self.story,
            body_part: self.body_part,
            output: self.output,
            page_notes: self.page_notes,
            endnote: self.endnote,
            endnote_notice: self.endnote_notice,
            last_line_text_end: self.last_line_text_end,
            comment_markup: self.comment_markup.into_state(),
            page: self.page,
            story_notes: self.story_notes,
            story_margins: self.story_margins,
            story_page: self.story_page,
            style_page: self.style_page,
            number_context: self.number_context,
            bands: self.bands,
            hyphen_runs: self.hyphen_runs,
            measured: self.measured,
            squares: self.squares,
            frame_boxes: self.frame_boxes,
            frame_places: self.frame_places,
            same_baseline: self.same_baseline,
            line_floor: self.line_floor,
            behind: self.behind,
            front: self.front,
            column: self.column,
            columns: self.columns,
            column_index: self.column_index,
            column_top: self.column_top,
            column_ends: self.column_ends,
            pre_wrap_column_end: self.pre_wrap_column_end,
            section_end_paragraph: self.section_end_paragraph,
            suppress_trailing_page_break: self.suppress_trailing_page_break,
            balance: self.balance,
            section_top: self.section_top,
            page_marks: self.page_marks,
            fragment: self.fragment,
            cell_carried: self.cell_carried,
            cell_floor: self.cell_floor,
            cell_top: self.cell_top,
            cell_sides: self.cell_sides,
            cell_prev_style: self.cell_prev_style,
            cell_start: self.cell_start,
            table_prev_style: self.table_prev_style,
            body_floatings: self.body_floatings,
            cell_floatings: self.cell_floatings,
            cell_upward_earlier: self.cell_upward_earlier,
            cell_upward_found: self.cell_upward_found,
            story_earlier_wraps: self.story_earlier_wraps,
            started: self.started,
            after_break: self.after_break,
            alone_break: self.alone_break,
            section_previous: self.section_previous,
            table_chain: self.table_chain,
            page_from_break: self.page_from_break,
            break_numbers: self.break_numbers,
            grid_pitch: self.grid_pitch,
            following_after: self.following_after,
            kept_tail: self.kept_tail,
            centered_middle: self.centered_middle,
            east_asian_axis: self.east_asian_axis,
            aligned_parts: self.aligned_parts,
            glyph_places: self.glyph_places,
            own_space_before: self.own_space_before,
            first_space_before: self.first_space_before,
            held_borders: self.held_borders,
            drawings_under_fill: self.drawings_under_fill,
            open_frame: self.open_frame,
            new_page_space: self.new_page_space,
            last_bar: self.last_bar,
            text_part: self.text_part,
            text_piece_length: self.text_piece_length,
            section_index: self.section_index,
            section_first_page: self.section_first_page,
            section_title_page: self.section_title_page,
            number_start: self.number_start,
            pending: self.pending,
            table_number: self.table_number,
            cell_place: self.cell_place,
            east_asian_text: self.east_asian_text,
        }
    }

    /// Rehydrates a [`Layout`] from borrowed pass inputs and a detached [`LayoutState`].
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "one line for each field of the layout"
    )]
    pub(crate) fn from_state(
        (context, stories): (&'a Context<'a>, &'a Context<'a>),
        sections: &'a Sections<SectionLayout>,
        fonts: &'a dyn crate::Fonts,
        theme: &'a crate::styles::Theme,
        table: &'a crate::styles::FontTable,
        state: LayoutState,
    ) -> Self {
        Self {
            resolved_reuse: None,
            context,
            stories,
            styles: context.styles,
            settings: context.settings,
            numbering: state.numbering,
            device: state.device,
            sections: Cow::Borrowed(sections),
            section: state.section,
            shaper: Shaper::from_state(fonts, theme, table, state.shaper),
            items: state.items,
            y: state.y,
            y_rest: state.y_rest,
            y_twips: state.y_twips,
            table_twips: state.table_twips,
            last_kern_run: None,
            previous: state.previous,
            tops: state.tops,
            bottoms: state.bottoms,
            story: state.story,
            body_part: state.body_part,
            output: state.output,
            page_notes: state.page_notes,
            endnote: state.endnote,
            endnote_notice: state.endnote_notice,
            last_line_text_end: state.last_line_text_end,
            // A paragraph's first line starts its fit room again, and its last line takes it.
            paragraph_fit_room: (0, Length::ZERO),
            comment_markup: CommentMarkup::from_state(&context.comments, state.comment_markup),
            page: state.page,
            story_notes: state.story_notes,
            story_margins: state.story_margins,
            story_page: state.story_page,
            style_page: state.style_page,
            number_context: state.number_context,
            bands: state.bands,
            hyphen_runs: state.hyphen_runs,
            measured: state.measured,
            squares: state.squares,
            frame_boxes: state.frame_boxes,
            frame_places: state.frame_places,
            same_baseline: state.same_baseline,
            line_floor: state.line_floor,
            behind: state.behind,
            front: state.front,
            column: state.column,
            columns: state.columns,
            column_index: state.column_index,
            column_top: state.column_top,
            column_ends: state.column_ends,
            pre_wrap_column_end: state.pre_wrap_column_end,
            section_end_paragraph: state.section_end_paragraph,
            suppress_trailing_page_break: state.suppress_trailing_page_break,
            balance: state.balance,
            section_top: state.section_top,
            page_marks: state.page_marks,
            fragment: state.fragment,
            cell_carried: state.cell_carried,
            cell_floor: state.cell_floor,
            cell_top: state.cell_top,
            cell_sides: state.cell_sides,
            cell_prev_style: state.cell_prev_style,
            cell_start: state.cell_start,
            table_prev_style: state.table_prev_style,
            body_floatings: state.body_floatings,
            cell_floatings: state.cell_floatings,
            cell_upward_earlier: state.cell_upward_earlier,
            cell_upward_found: state.cell_upward_found,
            story_earlier_wraps: state.story_earlier_wraps,
            started: state.started,
            after_break: state.after_break,
            alone_break: state.alone_break,
            section_previous: state.section_previous,
            table_chain: state.table_chain,
            page_from_break: state.page_from_break,
            break_numbers: state.break_numbers,
            grid_pitch: state.grid_pitch,
            following_after: state.following_after,
            kept_tail: state.kept_tail,
            centered_middle: state.centered_middle,
            east_asian_axis: state.east_asian_axis,
            aligned_parts: state.aligned_parts,
            glyph_places: state.glyph_places,
            own_space_before: state.own_space_before,
            first_space_before: state.first_space_before,
            held_borders: state.held_borders,
            drawings_under_fill: state.drawings_under_fill,
            open_frame: state.open_frame,
            // The frame that a frame's story lies in closes it as the story ends, so it holds
            // nothing between the blocks of the body.
            open_last_box: None,
            new_page_space: state.new_page_space,
            last_bar: state.last_bar,
            text_part: state.text_part,
            text_piece_length: state.text_piece_length,
            section_index: state.section_index,
            section_first_page: state.section_first_page,
            section_title_page: state.section_title_page,
            number_start: state.number_start,
            pending: state.pending,
            table_number: state.table_number,
            // The incremental layout stops at no row start.
            row_starts: super::table::RowStarts::default(),
            cell_place: state.cell_place,
            east_asian_text: state.east_asian_text,
        }
    }

    /// Number of body pages finished so far in this pass.
    #[must_use]
    pub(crate) fn finished_page_count(&self) -> usize {
        self.output.pages.len()
    }

    /// Placed lines recorded so far in this pass (for incremental text map/outline previews).
    #[must_use]
    pub(crate) fn placed_lines(&self) -> &[PlacedLine] {
        &self.output.placed
    }

    /// Builds a ready-to-draw preview copy of finished page `index` with provisional headers,
    /// footers, and page background color without mutating the pass's canonical body page or
    /// warnings.
    pub(crate) fn preview_page(
        &mut self,
        index: usize,
        provisional_count: i64,
    ) -> Option<(Page, Vec<PlacedLine>)> {
        let page = self.output.pages.get(index)?.clone();
        let (items, lines) = if self.output.blank_pages.contains(&index) {
            (Vec::new(), Vec::new())
        } else {
            let saved_warnings = self.output.warnings.clone();
            let saved_story_warnings = self.output.story_warnings.clone();
            let result = self.headers_and_footers(index, provisional_count);
            self.output.warnings = saved_warnings;
            self.output.story_warnings = saved_story_warnings;
            result
        };
        let color = self.settings.page_color.map(|[r, g, b]| {
            Item::Rect(Rect {
                x: Length::ZERO,
                y: Length::ZERO,
                width: page.width(),
                height: page.height(),
                color: Rgb { r, g, b },
            })
        });
        let stamped = page.map_items(|mut body| {
            body.splice(0..0, color.into_iter().chain(items));
            body
        });
        Some((stamped, lines))
    }

    fn budget_reached(
        &self,
        stop_pages: Option<usize>,
        processed: usize,
        max_blocks: usize,
    ) -> bool {
        stop_pages.is_some_and(|n| self.output.pages.len() >= n) || processed >= max_blocks
    }

    /// Advances `cursor` through `body.blocks` until either `stop_pages` finished pages exist,
    /// `max_blocks` blocks have been processed, or every section finishes.
    pub(crate) fn step_body(
        &mut self,
        body: &Body,
        cursor: &mut BodyCursor,
        stop_pages: Option<usize>,
        max_blocks: usize,
    ) {
        let blocks = &body.blocks;
        let section_count = self.sections.count();
        let mut processed = 0usize;

        while cursor.section_index < section_count {
            if !self.step_one_section(blocks, cursor, stop_pages, max_blocks, &mut processed) {
                return;
            }
            if self.budget_reached(stop_pages, processed, max_blocks) {
                return;
            }
        }
    }

    fn step_one_section(
        &mut self,
        blocks: &[Block],
        cursor: &mut BodyCursor,
        stop_pages: Option<usize>,
        max_blocks: usize,
        processed: &mut usize,
    ) -> bool {
        let outcome = self.flow_section(
            blocks,
            cursor.section_index,
            cursor.section_begin,
            cursor.section_entered,
            |layout, body_part, entering| {
                if entering {
                    layout.enter_blocks();
                    cursor.section_entered = true;
                    cursor.chunk_index = 0;
                    cursor.joined_table = None;
                    cursor.paragraph_chunk = None;
                }
                if !layout.step_section_chunks(body_part, cursor, stop_pages, max_blocks, processed)
                {
                    return false;
                }
                layout.leave_blocks();
                true
            },
        );
        match outcome {
            SectionFlow::Missing => {
                cursor.advance_section(None);
                true
            }
            SectionFlow::Balanced { end, block_count } => {
                cursor.blocks_done += block_count;
                *processed += block_count.max(1);
                cursor.advance_section(Some(end));
                true
            }
            SectionFlow::Paused => false,
            SectionFlow::Finished {
                end,
                trailing_empty,
            } => {
                cursor.blocks_done += usize::from(trailing_empty);
                cursor.advance_section(Some(end));
                true
            }
        }
    }

    fn step_section_chunks(
        &mut self,
        part: &[Block],
        cursor: &mut BodyCursor,
        stop_pages: Option<usize>,
        max_blocks: usize,
        processed: &mut usize,
    ) -> bool {
        let chunks = super::paragraph_chunks(part);

        while let Some(&chunk) = chunks.get(cursor.chunk_index) {
            let ci = cursor.chunk_index;
            let rest = Rest(chunks.get(ci + 1..).unwrap_or_default());
            let next = chunks.get(ci + 1).and_then(|next| next.first());
            if cursor.paragraph_chunk.is_none() {
                self.note_chunk(ci);
            }
            if !self.step_one_chunk(chunk, rest, next, cursor, stop_pages, max_blocks, processed) {
                return false;
            }
            cursor.chunk_index += 1;
            if self.budget_reached(stop_pages, *processed, max_blocks) {
                return false;
            }
        }
        true
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "chunk stepping forwards cursor, rest lookahead, and slice budget"
    )]
    fn step_one_chunk(
        &mut self,
        chunk: &[Block],
        rest: Rest<'_>,
        next: Option<&Block>,
        cursor: &mut BodyCursor,
        stop_pages: Option<usize>,
        max_blocks: usize,
        processed: &mut usize,
    ) -> bool {
        if matches!(chunk.first(), Some(Block::Paragraph(_))) {
            let group = super::paragraphs_in_chunk(chunk);
            let mut pstate = cursor
                .paragraph_chunk
                .take()
                .unwrap_or_else(|| self.begin_paragraph_chunk(&group, 0));
            let remaining = max_blocks.saturating_sub(*processed).max(1);
            let (chunk_done, count) =
                self.flow_step(&group, rest, &mut pstate, stop_pages, remaining);
            cursor.blocks_done += count;
            *processed += count;
            if !chunk_done {
                cursor.paragraph_chunk = Some(pstate);
                return false;
            }
            return true;
        }
        let count = self.step_table_chunk(chunk, next, rest, &mut cursor.joined_table);
        cursor.blocks_done += count;
        *processed += count;
        true
    }
}
