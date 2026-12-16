//! The tail reflow of [`EditableLayoutEngine`]: with a viewport horizon set, a reflow lays out
//! the pages through the page after the last page that the caller shows and pauses at the next
//! page that starts cleanly; the cached pages from the first that starts at or after the same
//! paragraph stay in place, and the paragraphs between wait for later reflows that resume from
//! the checkpoint of the page at which the reflow paused.
//!
//! While paragraphs wait, the engine's pages are those of the last layout of each part of the
//! document: the pages before the first resume point show the document, and the pages from it
//! on show the cached layout of the paragraphs after a gap. The page and line indices stay
//! consistent, so every page can be drawn and read; only its content waits.

use std::collections::BTreeMap;
use std::ops::{Range, RangeInclusive};

use f_office_fonts::FontDb;
use f_office_units::Length;

use super::{DirtyBlocks, DirtyPage, EditableLayoutEngine, IncrementalEditUpdate};
use crate::ArtPictures;
use crate::layout::{CheckpointMove, FlowPlace, PageCheckpoint, ReflowStart};

/// How many pages each reflow lays out that lays out the waiting paragraphs before an edit of a
/// later paragraph.
const SETTLE_PAGES: usize = 2;

/// A page at which a reflow paused: the checkpoint of the page, from which the layout of the
/// paragraphs that wait goes on, and the place through which the edits changed the layout,
/// before which the layout from it cannot converge with the cached pages.
#[derive(Clone, Debug)]
struct TailResume {
    page: usize,
    checkpoint: PageCheckpoint,
    dirty_through: FlowPlace,
}

impl TailResume {
    /// Moves the resume point with the pages after `stop`, the first cached page that a reflow
    /// kept, by the blocks, pages and text map lines that the reflow added before them.
    fn shift(&mut self, stop: usize, (block_delta, page_delta, line_delta): (isize, isize, isize)) {
        self.page = self.page.saturating_add_signed(page_delta);
        self.dirty_through = self.dirty_through.shifted(block_delta);
        self.checkpoint.shift_after(
            stop,
            CheckpointMove {
                blocks: block_delta,
                lines: line_delta,
                section_pages: page_delta,
            },
        );
    }
}

/// The page counts of the reflows since the last time that no paragraph waited: the count
/// before the first, and the least and the most after each.
#[derive(Clone, Copy, Debug)]
struct PassCounts {
    before: usize,
    least: usize,
    most: usize,
}

/// What the headers and footers of a page show of its place among the pages (**page stamp**):
/// the index of the page and the page count with which the layout drew them, which a page
/// keeps while later layouts move it or change the page count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PageStamp {
    page: usize,
    count: usize,
}

impl PageStamp {
    /// The stamps of the pages `pages`, whose headers and footers a layout drew with the page
    /// count `count`.
    pub(super) fn of_pages(pages: Range<usize>, count: usize) -> Vec<Self> {
        pages.map(|page| Self { page, count }).collect()
    }

    /// Whether the headers and footers of page `page` of `count` pages may show another page
    /// number or page count than the page's stamp: the page has another index, or another
    /// count when a header or a footer may show the count (`count_shown`).
    const fn stale(self, page: usize, count: usize, count_shown: bool) -> bool {
        self.page != page || (count_shown && self.count != count)
    }
}

/// Deferred off-screen pages of a plain multi-page paragraph updated on the fast path while a
/// viewport horizon was active.
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingMultiPage {
    pub(super) block_idx: usize,
    pub(super) first_page: usize,
}

/// The paragraphs whose layout waits after paused reflows.
#[derive(Clone, Debug, Default)]
pub(super) struct TailReflow {
    /// The pages at which reflows paused, in page order, each before the cached pages that
    /// follow its gap.
    resumes: Vec<TailResume>,
    /// Deferred off-screen pages of a multi-page single-paragraph fast update.
    pub(super) multipage: Option<PendingMultiPage>,
    /// The page counts since the last time that no paragraph waited.
    counts: Option<PassCounts>,
    /// The first page from which the pages may differ from what the caller was told, which the
    /// engine tells once the pages before the first resume point reach it.
    untold_from: Option<usize>,
}

impl TailReflow {
    /// The places of the cached pages after each resume point whose layout the edits before the
    /// paused reflows changed, from the place where the resume point's page starts through the
    /// last changed place, moved by `block_delta` blocks: a reflow that converged inside them
    /// would keep their cached layout and leave the paragraphs that wait, so no reflow converges
    /// there.
    pub(super) fn waiting_blocks(&self, block_delta: isize) -> Vec<RangeInclusive<FlowPlace>> {
        self.resumes
            .iter()
            .filter(|resume| resume.dirty_through >= resume.checkpoint.place())
            .map(|resume| {
                resume.checkpoint.place().shifted(block_delta)
                    ..=resume.dirty_through.shifted(block_delta)
            })
            .collect()
    }

    /// Moves the resume points after page `page` by `lines_delta` text map lines, after an edit
    /// that changed the lines of that page alone.
    pub(super) fn shift_lines_after(&mut self, page: usize, lines_delta: isize) {
        for resume in self.resumes.iter_mut().filter(|resume| resume.page > page) {
            let checkpoint = &mut resume.checkpoint;
            checkpoint.first_line_idx =
                checkpoint.first_line_idx.saturating_add_signed(lines_delta);
        }
    }
}

/// What one reflow did, for the bookkeeping of the tail.
pub(super) struct PassOutcome {
    /// The new pages that the reflow laid out.
    pub(super) span: Range<usize>,
    /// The index before the reflow of the first cached page that stays after the new pages, or
    /// `None` when the reflow ran to the end of the body.
    pub(super) stop: Option<usize>,
    /// The checkpoint of the page at which the reflow paused.
    pub(super) paused: Option<PageCheckpoint>,
    /// The place through which the edit changed the layout.
    pub(super) last_dirty: FlowPlace,
    /// The blocks, pages and text map lines that the reflow added before the pages that stay.
    pub(super) deltas: (isize, isize, isize),
    /// The page count before the reflow.
    pub(super) pages_before: usize,
}

impl EditableLayoutEngine {
    /// Sets the last page that the caller shows, from 0, or `None` to lay out every edit to its
    /// end. While it is set, a reflow after an edit lays out the pages through the page after it
    /// and pauses at the next page that starts cleanly with a paragraph: the pages after keep
    /// their cached layout until [`Self::step_tail_reflow`], [`Self::reflow_through_page`] or
    /// [`Self::finish_pending_reflow`] lays out the paragraphs that wait.
    pub const fn set_viewport_horizon(&mut self, last_visible_page: Option<usize>) {
        self.viewport_horizon = last_visible_page;
    }

    /// Whether paragraphs wait for their layout after a reflow that paused.
    #[must_use]
    pub const fn has_pending_tail_reflow(&self) -> bool {
        !self.tail.resumes.is_empty() || self.tail.multipage.is_some()
    }

    /// The first page whose layout waits, if any: the pages before it show the document, and the
    /// pages from it on show a cached layout of the paragraphs after those that wait.
    #[must_use]
    pub fn pending_tail_page(&self) -> Option<usize> {
        match (
            self.tail.resumes.first().map(|resume| resume.page),
            self.tail.multipage.map(|mp| mp.first_page),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// The first body block whose layout waits, if any: the block that starts the pending tail
    /// page.
    #[cfg(test)]
    pub(super) fn pending_tail_block(&self) -> Option<usize> {
        match (
            self.tail
                .resumes
                .first()
                .map(|resume| (resume.page, resume.checkpoint.first_block_idx)),
            self.tail.multipage.map(|mp| (mp.first_page, mp.block_idx)),
        ) {
            (Some((pa, ba)), Some((pb, bb))) => Some(if pa <= pb { ba } else { bb }),
            (Some((_, ba)), None) => Some(ba),
            (None, Some((_, bb))) => Some(bb),
            (None, None) => None,
        }
    }

    /// Lays out at most `max_pages` pages (at least one) of the paragraphs that wait, from the
    /// first page whose layout waits, or once no paragraph waits, the pages that wait for a page
    /// stamp refresh ([`Self::has_stale_page_stamps`]); `None` when neither waits. An edit made
    /// between two steps needs no step first: the engine lays out the paragraphs that wait before
    /// an edited paragraph itself, and the pages that wait for their refresh need nothing before
    /// an edit.
    pub fn step_tail_reflow(
        &mut self,
        max_pages: usize,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Option<IncrementalEditUpdate> {
        if let Some(mp) = self.tail.multipage
            && self
                .tail
                .resumes
                .first()
                .is_none_or(|resume| mp.first_page <= resume.page)
        {
            let last_page = mp.first_page.saturating_add(max_pages.max(1) - 1);
            return Some(self.settle_pending_multipage(mp, Some(last_page), (fonts, art)));
        }
        let Some(first) = self.tail.resumes.first().cloned() else {
            return self.refresh_stale_stamps(Some(max_pages), (fonts, art));
        };
        let last_page = first.page.saturating_add(max_pages.max(1) - 1);
        Some(self.resume_tail(&first, Some(last_page), (fonts, art)))
    }

    /// Lays out the paragraphs that wait until every page through `page` shows the document,
    /// such as before the caller shows a page past the pages whose layout is done; `None` when
    /// no page through `page` waits.
    pub fn reflow_through_page(
        &mut self,
        page: usize,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Option<IncrementalEditUpdate> {
        let mut merged = None;
        while let Some(mp) = self.tail.multipage.filter(|mp| mp.first_page <= page) {
            let update = self.settle_pending_multipage(mp, Some(page), (fonts, art));
            merged = Some(merge_updates(merged, update));
        }
        while let Some(first) = self
            .tail
            .resumes
            .first()
            .filter(|resume| resume.page <= page)
            .cloned()
        {
            let update = self.resume_tail(&first, Some(page), (fonts, art));
            merged = Some(merge_updates(merged, update));
        }
        merged
    }

    /// Lays out every paragraph that waits and then every page that waits for a page stamp
    /// refresh, such as before the whole document is read, written or its fields updated; `None`
    /// when neither waits.
    pub fn finish_pending_reflow(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Option<IncrementalEditUpdate> {
        let mut merged = None;
        if let Some(mp) = self.tail.multipage {
            let update = self.settle_pending_multipage(mp, None, (fonts, art));
            merged = Some(merge_updates(merged, update));
        }
        while let Some(first) = self.tail.resumes.first().cloned() {
            let update = self.resume_tail(&first, None, (fonts, art));
            merged = Some(merge_updates(merged, update));
        }
        if let Some(update) = self.refresh_stale_stamps(None, (fonts, art)) {
            merged = Some(merge_updates(merged, update));
        }
        merged
    }

    /// Lays out the paragraphs that wait through body block `block`, a few pages at a time, so
    /// that the pages that hold the block show the document, such as before an edit of it or a
    /// caret that moves to it; `None` when no paragraph through it waits.
    pub fn reflow_through_block(
        &mut self,
        block: usize,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Option<IncrementalEditUpdate> {
        self.reflow_through_place(FlowPlace::through(block), (fonts, art))
    }

    /// Lays out the paragraphs that wait through the place `place`, as
    /// [`Self::reflow_through_block`] does through a whole block, such as before an edit of the
    /// rows of a table from `place` on.
    pub(super) fn reflow_through_place(
        &mut self,
        place: FlowPlace,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Option<IncrementalEditUpdate> {
        let mut merged = None;
        if let Some(mp) = self
            .tail
            .multipage
            .filter(|mp| FlowPlace::through(mp.block_idx) < place)
        {
            let update = self.settle_pending_multipage(mp, None, (fonts, art));
            merged = Some(merge_updates(merged, update));
        }
        while let Some(first) = self
            .tail
            .resumes
            .first()
            .filter(|resume| resume.checkpoint.place() <= place)
            .cloned()
        {
            let last_page = first.page + SETTLE_PAGES - 1;
            let update = self.resume_tail(&first, Some(last_page), (fonts, art));
            merged = Some(merge_updates(merged, update));
        }
        merged
    }

    fn settle_pending_multipage(
        &mut self,
        mp: PendingMultiPage,
        up_to_page: Option<usize>,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        self.tail.multipage = None;
        if let Ok(update) = self.try_fast_multipage_at(mp.block_idx, up_to_page, (fonts, art)) {
            return update;
        }
        let dirty = DirtyBlocks::of_splice(mp.block_idx, (1, 1), None, 0);
        self.reflow_dirty_range(FlowPlace::start(mp.block_idx), dirty, (fonts, art))
    }

    /// Resumes the layout of the paragraphs that wait at `resume`, until the pages converge with
    /// the cached pages after the last block whose layout the edits changed, the body ends, or
    /// the reflow pauses past `last_page`.
    fn resume_tail(
        &mut self,
        resume: &TailResume,
        last_page: Option<usize>,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let first = resume.checkpoint.place();
        let dirty = DirtyBlocks {
            same_paragraphs_from: first,
            last_dirty: resume.dirty_through.max(first),
            block_delta: 0,
        };
        self.reflow_pass(
            resume.page,
            ReflowStart::Checkpoint(&resume.checkpoint),
            (dirty, last_page),
            (fonts, art),
        )
    }

    /// Takes the outcome of one reflow into the tail and returns the pages that it changed for
    /// the caller: the new pages, and the pages that moved, as far as the pages that show the
    /// document reach.
    pub(super) fn settle_pass(&mut self, outcome: &PassOutcome) -> Vec<DirtyPage> {
        let waited = self.has_pending_tail_reflow();
        self.carry_resumes(outcome);
        self.count_pages(outcome, waited);
        self.changed_pages(outcome)
    }

    /// Keeps the resume points after the reflow's stop, moved with the pages after it, and adds
    /// the page at which the reflow paused, the first, which takes over the changed blocks of the
    /// resume points that the reflow overtook; a reflow that ran to the end of the body laid out
    /// every paragraph that waited.
    fn carry_resumes(&mut self, outcome: &PassOutcome) {
        let Some(stop) = outcome.stop else {
            self.tail.resumes.clear();
            self.tail.multipage = None;
            return;
        };
        if let Some(mp) = &mut self.tail.multipage {
            if mp.first_page <= stop {
                self.tail.multipage = None;
            } else {
                mp.block_idx = mp.block_idx.saturating_add_signed(outcome.deltas.0);
                mp.first_page = mp.first_page.saturating_add_signed(outcome.deltas.1);
            }
        }
        let (kept, overtaken): (Vec<_>, Vec<_>) = std::mem::take(&mut self.tail.resumes)
            .into_iter()
            .partition(|resume| resume.page > stop);
        let block_delta = outcome.deltas.0;
        let paused = outcome.paused.clone().map(|checkpoint| TailResume {
            page: outcome.span.end,
            checkpoint,
            dirty_through: overtaken
                .iter()
                .map(|resume| resume.dirty_through.shifted(block_delta))
                .fold(outcome.last_dirty, FlowPlace::max),
        });
        let kept = kept.into_iter().map(|mut resume| {
            resume.shift(stop, outcome.deltas);
            resume
        });
        self.tail.resumes = paused.into_iter().chain(kept).collect();
    }

    /// Counts the pages of the reflow, and once no paragraph waits, marks the document-wide
    /// fields for their deferred refresh when a field of the body, a note or a bookmark's page
    /// that a reflow drew may show another page than the final pages.
    fn count_pages(&mut self, outcome: &PassOutcome, waited: bool) {
        let after = self.pages.len();
        let counts = match self.tail.counts.filter(|_| waited) {
            Some(counts) => PassCounts {
                least: counts.least.min(after),
                most: counts.most.max(after),
                ..counts
            },
            None => PassCounts {
                before: outcome.pages_before,
                least: after,
                most: after,
            },
        };
        if self.has_pending_tail_reflow() {
            self.tail.counts = Some(counts);
            return;
        }
        self.tail.counts = None;
        let moved = counts.before != after || counts.least != after || counts.most != after;
        if moved && self.doc_flags.page_fields.deferred {
            self.deferred_fields_dirty = true;
        }
    }

    /// Whether pages wait for a **page stamp refresh**: the document draws headers or footers,
    /// and the stamp of a page shows another page index than the page now has, or another page
    /// count when a header or a footer may show the count.
    /// Once no paragraph waits, [`Self::step_tail_reflow`] lays out such pages again, and
    /// [`Self::finish_pending_reflow`] lays out all of them.
    #[must_use]
    pub fn has_stale_page_stamps(&self) -> bool {
        self.stale_stamps().is_some()
    }

    /// The pages from the first through the last whose stamps show another page index, or
    /// another page count when a header or a footer may show it, than the pages now have, when
    /// the document draws headers or footers.
    fn stale_stamps(&self) -> Option<RangeInclusive<usize>> {
        if !self.draws_headers_or_footers() {
            return None;
        }
        let count = self.pages.len();
        let count_shown = self.doc_flags.page_fields.count_in_headers_or_footers;
        let stale = |(page, stamp): (usize, &PageStamp)| stamp.stale(page, count, count_shown);
        let first = self.stamps.iter().enumerate().position(stale)?;
        let last = self.stamps.iter().enumerate().rposition(stale)?;
        Some(first..=last)
    }

    /// Lays out again the pages whose stamps are stale, once no paragraph waits (**page stamp
    /// refresh**): from the last page at or before the first such page from which a layout
    /// resumes, through at least `max_pages` pages (at least one) and the first such page, or
    /// through the last such page for `None`. The body of the pages comes out as it was, because
    /// the space that a header or a footer takes from the body does not depend on the page
    /// number or the page count, so the reflow converges with the cached pages right after them
    /// and draws only their headers and footers anew, as a layout of the whole document draws
    /// them once it knows the page count. `None` when no page waits for its refresh.
    fn refresh_stale_stamps(
        &mut self,
        max_pages: Option<usize>,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Option<IncrementalEditUpdate> {
        let stale = self.stale_stamps()?;
        let (first, last_stale) = (*stale.start(), *stale.end());
        let (page, checkpoint) = (0..=first).rev().find_map(|page| {
            let checkpoint = self.checkpoints.get(page)?.cloned();
            checkpoint.resumable().then_some((page, checkpoint))
        })?;
        let last = max_pages.map_or(last_stale, |pages| {
            first
                .max(page.saturating_add(pages.max(1) - 1))
                .min(last_stale)
        });
        let through = self.checkpoints.get(last)?.place();
        let dirty = DirtyBlocks {
            same_paragraphs_from: checkpoint.place(),
            last_dirty: through,
            block_delta: 0,
        };
        Some(self.reflow_pass(
            page,
            ReflowStart::Checkpoint(&checkpoint),
            (dirty, None),
            (fonts, art),
        ))
    }

    /// Whether a section of the document has a header or a footer, which may show the page
    /// number or the page count, or differ between odd and even pages.
    fn draws_headers_or_footers(&self) -> bool {
        super::header_and_footer_blocks(&self.parsed)
            .next()
            .is_some()
    }

    /// Whether the cached pages end before the body does (**unlaid tail**): the last resume
    /// point has no cached page after it, or no page is laid out yet.
    pub(super) fn has_unlaid_tail(&self) -> bool {
        self.pages.is_empty()
            || (self.tail.resumes.last()).is_some_and(|resume| resume.page >= self.pages.len())
    }

    /// The pages that the reflow changed for the caller: its new pages, and the pages that moved
    /// after them as far as the pages that show the document reach; the engine tells the moved
    /// pages after the first resume point once the pages before it reach them.
    fn changed_pages(&mut self, outcome: &PassOutcome) -> Vec<DirtyPage> {
        let span = outcome.span.clone();
        let carried = self
            .tail
            .untold_from
            .map(|from| if from < span.start { from } else { span.end });
        let untold = if outcome.deltas.1 == 0 {
            carried
        } else {
            Some(carried.map_or(span.end, |from| from.min(span.end)))
        };
        let shown_end = self.pending_tail_page().unwrap_or(self.pages.len());
        let waits = self.has_pending_tail_reflow();
        let mut pages: Vec<usize> = span.collect();
        self.tail.untold_from = match untold {
            Some(from) if from < shown_end => {
                pages.extend(from..shown_end);
                waits.then_some(shown_end)
            }
            Some(from) if waits => Some(from),
            _ => None,
        };
        pages.sort_unstable();
        pages.dedup();
        pages
            .into_iter()
            .map(|page| DirtyPage { page, strip: None })
            .collect()
    }
}

/// The update of `earlier`, if any, and `later` together, two layouts that changed no block: the
/// pages that either changed, with the band that holds both bands of a page or else the whole
/// page, the blocks from the first that either laid out through the last, and the rest of
/// `later`.
pub(super) fn merge_updates(
    earlier: Option<IncrementalEditUpdate>,
    later: IncrementalEditUpdate,
) -> IncrementalEditUpdate {
    let Some(earlier) = earlier else {
        return later;
    };
    let laid_out_blocks = blocks_of_both(&earlier.laid_out_blocks, &later.laid_out_blocks);
    let mut strips: BTreeMap<usize, Option<(Length, Length)>> = BTreeMap::new();
    for dirty in earlier.dirty_pages.into_iter().chain(later.dirty_pages) {
        strips
            .entry(dirty.page)
            .and_modify(|strip| *strip = band_of_both(*strip, dirty.strip))
            .or_insert(dirty.strip);
    }
    IncrementalEditUpdate {
        dirty_pages: strips
            .into_iter()
            .map(|(page, strip)| DirtyPage { page, strip })
            .collect(),
        reflowed_pages: earlier.reflowed_pages + later.reflowed_pages,
        laid_out_blocks,
        ..later
    }
}

/// The blocks from the first of the blocks `a` and `b` through the last, or the one of them that
/// is not empty.
fn blocks_of_both(a: &Range<usize>, b: &Range<usize>) -> Range<usize> {
    if a.is_empty() {
        b.clone()
    } else if b.is_empty() {
        a.clone()
    } else {
        a.start.min(b.start)..a.end.max(b.end)
    }
}

/// The band that holds the bands `a` and `b` of one page, or `None` (the whole page) when
/// either is the whole page.
fn band_of_both(
    a: Option<(Length, Length)>,
    b: Option<(Length, Length)>,
) -> Option<(Length, Length)> {
    let ((a_top, a_bottom), (b_top, b_bottom)) = (a?, b?);
    Some((a_top.min(b_top), a_bottom.max(b_bottom)))
}
