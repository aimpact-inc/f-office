//! Lock-free incremental dirty-paragraph layout engine for interactive editing.
//!
//! Caches the parsed DOCX model (`ParsedDocx`), per-paragraph placement slots, and per-page
//! checkpoints so single-paragraph edits whose height stays constant skip repagination and splice
//! only the dirty paragraph's items and `TextMap` lines in place, returning the dirty horizontal
//! strip for clipped `render_region` rasterization. Height-changing edits resume layout from the
//! affected page's checkpoint and stop as soon as a downstream page boundary converges.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use f_office_fonts::{FamilyName, FontDb};
use f_office_opc::{Limits, Package};
use f_office_paint::{DisplayList, Item, Page};
use f_office_units::Length;

use crate::body::{Block, Content, Paragraph, ParagraphId, all_paragraphs};
use crate::font_choice::FontChoice;
use crate::layout::{
    CheckpointDisabled, CheckpointMove, Context, ConvergenceTarget, EarlierPass,
    FastMultiPageResult, FastParagraphResult, FastPathBailout, FlowPlace, HeaderStyles, Layout,
    Moved, PageCheckpoint, ParagraphSlot, RecordedNotes, ReflowReason, ReflowStart, ShiftList,
    SlotMove,
};
use crate::parts::{self, Reading};
use crate::pass_loop::{PassDecision, PassLoop};
use crate::text::{Shaper, ShaperSettings};
use crate::text_blocks::TextBlock;
use crate::text_map::{TextMap, turned_apart};
use crate::web_settings::{HtmlDivs, HtmlDivsCache};
use crate::work::{self, Counter};
use crate::{
    ArtPictures, Error, Fonts as _, Options, ParsedDocx, Warnings, profile, text_addresses,
};

mod projection;
mod table_edit;
mod tail;

pub use projection::EditFailure;
use projection::Projection;
use tail::{PageStamp, PassOutcome, PendingMultiPage, TailReflow};

/// The blocks that an edit changed, for the reflow after it.
#[derive(Clone, Copy, Debug)]
struct DirtyBlocks {
    /// The place where the edit's **same-paragraph blocks** start, after the blocks or rows that
    /// it added: from it on, each block holds the paragraphs of the cached block `block_delta`
    /// blocks before it, so that a reflow may pause there or after and keep the cached pages that
    /// start there or after, whose layout then waits.
    same_paragraphs_from: FlowPlace,
    /// The place through which the layout may differ from the cached layout, such as through a
    /// block whose text buffer start marks the edit moved; through the blocks that it put in
    /// place at least.
    last_dirty: FlowPlace,
    /// The blocks that the edit added, less those that it removed.
    block_delta: isize,
}

impl DirtyBlocks {
    /// The blocks of an edit that put `added` blocks in place from block `start`, of which the
    /// last `same` are same-paragraph blocks, and moved the text buffer start marks of the blocks
    /// through `moved`, if any.
    fn of_splice(
        start: usize,
        (added, same): (usize, usize),
        moved: Option<usize>,
        block_delta: isize,
    ) -> Self {
        let last_spliced = start.saturating_add(added.saturating_sub(1));
        Self {
            same_paragraphs_from: FlowPlace::start(
                start.saturating_add(added.saturating_sub(same)),
            ),
            last_dirty: FlowPlace::through(moved.map_or(last_spliced, |m| m.max(last_spliced))),
            block_delta,
        }
    }
}

/// How many of the last blocks of `new`, which take the place of `old`, are **same-paragraph
/// blocks**: counted from the end, each holds the same paragraphs, those of its cells among them,
/// by ID and in order, as the block of `old` at the same place from the end.
fn same_paragraph_blocks(old: &[Block], new: &[Block]) -> usize {
    let ids = |block: &Block| -> Vec<ParagraphId> {
        all_paragraphs(std::slice::from_ref(block))
            .into_iter()
            .map(|paragraph| paragraph.id)
            .collect()
    };
    old.iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|&(old, new)| ids(old) == ids(new))
        .count()
}

/// Blocks that take the place of blocks of the body.
struct BlockSplice {
    /// The first block that they replace.
    start: usize,
    /// The number of blocks that they replace.
    removed: usize,
    /// The blocks.
    blocks: Vec<Block>,
    /// The new end of each section whose paragraph that ends it is among the blocks, by the
    /// index of the section; the end of a section after them moves by the blocks that the
    /// splice adds less those that it removes.
    ends: Vec<(usize, usize)>,
}

impl BlockSplice {
    /// The splice without the blocks at its start that are equal to the blocks of the body
    /// `body` that they replace, keeping at least one block on each side: a reading window can
    /// take unchanged blocks before the changed one again, such as empty paragraphs, at which no
    /// reading window starts in a body that the reader reads as a tree. The blocks after the
    /// changed one stay, as the flags of a paragraph that ends a section follow the block before
    /// it.
    fn without_unchanged_start(mut self, body: &[Block]) -> Self {
        let old = body
            .get(self.start..self.start + self.removed)
            .unwrap_or_default();
        let same = old
            .iter()
            .zip(&self.blocks)
            .take_while(|(old, new)| old == new)
            .count()
            .min(self.removed.saturating_sub(1))
            .min(self.blocks.len().saturating_sub(1));
        self.blocks.drain(..same);
        self.start += same;
        self.removed -= same;
        self
    }
}

/// Dirty region reported for one laid-out page after an incremental edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyPage {
    /// Zero-based page index that needs re-rasterization.
    pub page: usize,
    /// Optional vertical strip `(top, bottom)` in page coordinates (`Length`).
    ///
    /// When `Some`, only this horizontal band changed and callers can rasterize it with
    /// `f_office_raster::Rasterizer::render_region` and patch the existing page buffer in place.
    /// When `None`, the full page changed and should be re-rasterized.
    pub strip: Option<(Length, Length)>,
}

/// Summary of an incremental layout update returned by [`EditableLayoutEngine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncrementalEditUpdate {
    /// Pages (and optional dirty horizontal strips) whose rendered pixels changed.
    pub dirty_pages: Vec<DirtyPage>,
    /// Whether the same-height zero-repagination fast path succeeded.
    pub fast_path: bool,
    /// Number of pages reflowed on the checkpoint-reflow path (`0` on fast path).
    pub reflowed_pages: usize,
    /// Whether checkpoint reflow stopped early at a converged downstream page boundary.
    pub converged_early: bool,
    /// Whether document-wide fields (`NUMPAGES`, `TOC`, `PAGEREF`) were deferred and await
    /// [`EditableLayoutEngine::flush_deferred_fields`] (**deferred fields**): after an update that
    /// moved pages of a document whose headers or footers show the page count, or after a
    /// reflow of a document whose layout took more than one pass, which shows what the earlier
    /// passes of its last whole layout found.
    pub deferred_fields_dirty: bool,
    /// Total number of pages in the document after the update.
    pub total_pages: usize,
    /// The body blocks whose lines the update laid out again, in the body's block numbering
    /// after it: the story text of their paragraphs is that of this layout, and every other
    /// paragraph keeps the text of its last layout. Empty when it laid out no body block.
    pub laid_out_blocks: Range<usize>,
    /// Why the edited paragraph did not take the fast path; `None` when it took it or the
    /// update did not try it.
    pub fast_path_bailout: Option<FastPathBailout>,
    /// Why the update laid out pages again past the edited paragraph: from a checkpoint, or the
    /// whole document and why; `None` when it laid out no page again.
    pub reflow_reason: Option<ReflowReason>,
    /// The pages that the update laid out before a page boundary showed the layout as it was;
    /// `None` when it laid out to the end of the body, paused before that, or laid out the whole
    /// document.
    pub converged_after_pages: Option<usize>,
}

impl IncrementalEditUpdate {
    /// The update with `bailout` as the reason why the fast path was not taken, unless it holds
    /// one already.
    fn off_fast_path(mut self, bailout: FastPathBailout) -> Self {
        self.fast_path_bailout.get_or_insert(bailout);
        self
    }
}

/// Document-wide feature flags cached on [`EditableLayoutEngine`].
#[derive(Clone, Copy, Debug, Default)]
struct DocFeatureFlags {
    page_fields: PageFields,
    bookmark_refs: bool,
    text_boxes: bool,
}

/// Where the document's fields show a page number or the page count, which the layout of later
/// pages can change.
#[derive(Clone, Copy, Debug, Default)]
struct PageFields {
    /// Whether a field shows a page that a tail reflow can leave out of date until the deferred
    /// fields are flushed: the page of a bookmark (`PAGEREF`) anywhere, or the page count
    /// (`NUMPAGES`) in the body or a note. A page count in a header or a footer waits for no
    /// flush: the page stamps lay its page again when the count changes.
    deferred: bool,
    /// Whether a header or a footer may show the page count: a `NUMPAGES` field in one, or a
    /// text box in one, whose fields the search of the contents does not reach. Only then does
    /// a change of the page count make the page stamps stale.
    count_in_headers_or_footers: bool,
}

/// Single-threaded, lock-free incremental layout session for live document editing.
pub struct EditableLayoutEngine {
    package: Package,
    options: Options,
    profile: profile::Profile,
    parsed: ParsedDocx,
    pages: Vec<Page>,
    text_map: TextMap,
    fonts: FontDb,
    slots: ShiftList<Option<ParagraphSlot>>,
    checkpoints: ShiftList<PageCheckpoint>,
    recorded_notes: RecordedNotes,
    body_line_count: usize,
    /// The text map's lines through the end of the body's flow: the body's lines, then those
    /// of the endnotes at the document's end and of the footnotes of the last pages.
    ended_line_count: usize,
    /// Why the checkpoints cannot start a reflow; empty when they can.
    checkpoint_disabled: CheckpointDisabled,
    /// What the passes before the final pass of the last whole layout found, which that pass
    /// showed, and which a reflow after an edit shows again (**kept earlier pass**): the page
    /// count, the pages and the paragraph numbers of the bookmarks. None after a layout of one
    /// pass.
    kept_earlier: Option<EarlierPass>,
    /// The styled text of the pages that the headers and footers show
    /// (**Shown styled text**).
    shown_styles: HeaderStyles,
    deferred_fields_dirty: bool,
    doc_flags: DocFeatureFlags,
    rel_target_lens: HashMap<String, usize>,
    buffer_fills: Vec<usize>,
    html_divs_cache: HtmlDivsCache,
    /// The last page that the caller shows, past which a reflow pauses after the page after it.
    viewport_horizon: Option<usize>,
    /// The paragraphs whose layout waits after paused reflows.
    tail: TailReflow,
    /// The **page stamp** of each page: the page index and page count with which the layout drew
    /// its headers and footers.
    stamps: Vec<PageStamp>,
    /// The package as the engine opened it, which the parts that the source's edits change
    /// take their places in.
    opened: Package,
    /// The editable source of the document, with where the blocks come from in it.
    projection: Box<Projection>,
    /// Whether the blocks left the source through an edit outside it.
    source_left: bool,
}

impl std::fmt::Debug for EditableLayoutEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditableLayoutEngine")
            .field("pages", &self.pages.len())
            .field("blocks", &self.parsed.body.blocks.len())
            .field("checkpoint_disabled", &self.checkpoint_disabled)
            .field("kept_earlier", &self.kept_earlier.is_some())
            .field("deferred_fields_dirty", &self.deferred_fields_dirty)
            .field("viewport_horizon", &self.viewport_horizon)
            .field("pending_tail_page", &self.pending_tail_page())
            .finish_non_exhaustive()
    }
}

impl EditableLayoutEngine {
    /// Opens `package`, parses it once, runs initial layout, and caches per-paragraph slots and
    /// per-page checkpoints for fast incremental edits.
    ///
    /// With `last_visible_page`, the last page that the caller will show first, the engine takes
    /// it as its viewport horizon ([`Self::set_viewport_horizon`]), and a document that one
    /// layout pass lays out with page checkpoints opens in steps (**progressive open**): the
    /// layout lays out the pages through the page after the horizon and pauses at the next page
    /// that starts cleanly, and the paragraphs after it wait, on no page, for the tail reflow
    /// ([`Self::step_tail_reflow`]), whose steps add their pages. Every other document, and every
    /// document without `last_visible_page`, is laid out whole at once.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the configuration, package, or XML fails to read.
    pub fn open(
        package: Package,
        options: Options,
        (fonts, art): (&FontDb, &ArtPictures),
        last_visible_page: Option<usize>,
    ) -> Result<Self, Error> {
        let profile = options.profile().map_err(Error::Configuration)?;
        let mut parsed = ParsedDocx::parse(&package, &options, &profile)?;
        let doc_flags = DocFeatureFlags::of(&parsed, &[&parsed.body.blocks]);
        let rel_target_lens = read_rel_target_lens(&package, &parsed.main)?;
        let buffer_fills =
            compute_buffer_fills(&mut parsed.body.blocks, parsed.reader, &rel_target_lens);
        let projection = Box::new(Projection::read(&package, &parsed)?);
        let mut engine = Self {
            opened: package.clone(),
            package,
            options,
            profile,
            parsed,
            pages: Vec::new(),
            text_map: TextMap::default(),
            fonts: FontDb::default(),
            slots: ShiftList::new(Vec::new(), Counter::BlocksVisited),
            checkpoints: ShiftList::new(Vec::new(), Counter::CheckpointsInspected),
            recorded_notes: RecordedNotes::default(),
            body_line_count: 0,
            ended_line_count: 0,
            checkpoint_disabled: CheckpointDisabled::NONE,
            kept_earlier: None,
            shown_styles: HeaderStyles::default(),
            deferred_fields_dirty: false,
            doc_flags,
            rel_target_lens,
            buffer_fills,
            html_divs_cache: None,
            viewport_horizon: last_visible_page,
            tail: TailReflow::default(),
            stamps: Vec::new(),
            projection,
            source_left: false,
        };
        match last_visible_page {
            Some(last) if engine.opens_in_steps() => engine.open_in_steps(last, (fonts, art)),
            _ => engine.run_full_layout(ReflowReason::Document, (fonts, art)),
        };
        Ok(engine)
    }

    /// Convenience wrapper over [`Self::open`] opening a DOCX byte slice with default OPC limits.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the package cannot be opened or parsed.
    pub fn open_bytes(
        bytes: &[u8],
        options: Options,
        (fonts, art): (&FontDb, &ArtPictures),
        last_visible_page: Option<usize>,
    ) -> Result<Self, Error> {
        let package = Package::open(bytes, &Limits::default()).map_err(Error::Package)?;
        Self::open(package, options, (fonts, art), last_visible_page)
    }

    /// Whether one layout pass lays the document out with a checkpoint on each page, so that it
    /// may open in steps: its body holds blocks, and neither the body nor its headers and
    /// footers hold what a pass after the first shows or what keeps a reflow from a page
    /// checkpoint: a field that shows a page count, the page of a bookmark or the text of a
    /// style's paragraph on the page (`NUMPAGES` in the body, `PAGEREF`, `STYLEREF`), a
    /// floating drawing, or a footnote or endnote.
    fn opens_in_steps(&self) -> bool {
        let blocks = &self.parsed.body.blocks;
        !blocks.is_empty()
            && !crate::body::refers_to_pages(blocks)
            && !crate::body::refers_to_styles(blocks)
            && !crate::stories_refer_to_styles(&self.parsed.sections)
            && !body_or_stories_any_content(&self.parsed, &[blocks], &|content| {
                matches!(
                    content,
                    Content::PageRef(_)
                        | Content::StyleRef(_)
                        | Content::Floating(_)
                        | Content::FootnoteReference(..)
                        | Content::EndnoteReference(..)
                )
            })
    }

    /// Lays out the body from its start through the page after `last_visible_page` and pauses
    /// at the next page that starts cleanly, with no page after it: the paragraphs from there to
    /// the body's end wait for the tail reflow, which adds their pages
    /// (**progressive open**).
    fn open_in_steps(
        &mut self,
        last_visible_page: usize,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        self.text_map = TextMap::new(
            text_addresses::story_paragraphs(
                &self.parsed.body.blocks,
                &self.parsed.sections,
                (&self.parsed.notes, &self.parsed.endnotes),
            ),
            crate::layout::break_texts(&self.parsed.quirks),
            &[],
            Vec::new(),
        );
        let dirty = DirtyBlocks {
            same_paragraphs_from: FlowPlace::start(0),
            last_dirty: FlowPlace::start(self.parsed.body.blocks.len()),
            block_delta: 0,
        };
        self.reflow_pass(
            0,
            ReflowStart::BodyStart,
            (dirty, Some(last_visible_page.saturating_add(1))),
            (fonts, art),
        )
    }

    /// Currently laid-out pages ready for `f-office-raster`.
    #[must_use]
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// Live text map synchronized with [`Self::pages`].
    #[must_use]
    pub const fn text_map(&self) -> &TextMap {
        &self.text_map
    }

    /// Effective font database (caller fonts merged with any document-embedded fonts).
    #[must_use]
    pub const fn fonts(&self) -> &FontDb {
        &self.fonts
    }

    /// The family of the face that draws text that asks for the family `family`, for the
    /// document's target and the fonts of the last layout: `family` itself where the fonts hold a
    /// face of it that the target's font environment permits, else the family that stands in for
    /// it, such as Arimo CF for Arial, or the family of Word's substitute for it; `None` when no
    /// face of the fonts draws it. It reads the font choice of the layout and changes no layout.
    #[must_use]
    pub fn drawing_family(&self, family: &str) -> Option<String> {
        let choice = FontChoice::of(&self.fonts, &self.profile);
        let name = FamilyName::new(family);
        let face = choice
            .face(&name, false, false)
            .or_else(|| choice.family_substitute(&name, false, false))?;
        choice.family_name(face.font)
    }

    /// The Compatifont family that draws text that asks for the family `family` where the fonts
    /// lack a face of `family` itself, for the document's target, whether or not the fonts hold
    /// a face of that family yet, such as Tinos CF for Times New Roman; `None` when no
    /// Compatifont family draws it. It reads the font choice and changes no layout.
    #[must_use]
    pub fn stand_in_family(&self, family: &str) -> Option<String> {
        FontChoice::of(&self.fonts, &self.profile).stand_in_family(family)
    }

    /// Whether the current font database already holds either `family` itself or its direct
    /// Compatifont/configured stand-in face (excluding loose family-substitute fallbacks).
    #[must_use]
    pub fn has_face_or_stand_in(&self, family: &str) -> bool {
        let choice = FontChoice::of(&self.fonts, &self.profile);
        choice
            .face(&FamilyName::new(family), false, false)
            .is_some()
    }

    /// Missing font family names needed by the current parsed document under the loaded fonts,
    /// deduplicated case-insensitively in layout priority order.
    #[must_use]
    pub fn missing_font_families(&self) -> Vec<String> {
        let needs =
            crate::incremental::scan_parsed_font_needs(&self.parsed, &self.profile, &self.fonts);
        let mut seen = std::collections::BTreeSet::new();
        let mut families = Vec::new();
        for (asked, tried, _) in needs {
            let name = asked.or_else(|| tried.into_iter().next());
            if let Some(name) = name
                && !name.is_empty()
                && seen.insert(FamilyName::new(&name))
            {
                families.push(name);
            }
        }
        families
    }

    /// Number of top-level blocks tracked by the layout cache.
    #[must_use]
    pub fn body_block_count(&self) -> usize {
        debug_assert_eq!(self.slots.len(), self.parsed.body.blocks.len());
        self.slots.len()
    }

    /// The text blocks of the body of the current layout, in the order of the document, as a
    /// reader of the document lists them, without the pages of their lines: each block's
    /// [`TextBlock::page_indices`] is none, and the text map gives the pages of the paragraphs.
    #[must_use]
    pub fn text_blocks(&self) -> Vec<TextBlock> {
        self.parsed.text_blocks()
    }

    /// Whether document-wide fields (`NUMPAGES`, `PAGEREF`, `TOC`) await a deferred refresh.
    #[must_use]
    pub const fn deferred_fields_dirty(&self) -> bool {
        self.deferred_fields_dirty
    }

    /// Applies an edit to body paragraph `block_idx` from its serialized `<w:p>...</w:p>` XML.
    ///
    /// Takes the zero-repagination fast path when the paragraph's laid-out height and trailing
    /// state are unchanged, returning only the dirty horizontal strip on that page. Otherwise
    /// resumes layout from the affected page's checkpoint and stops once downstream pagination
    /// converges.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if `para_xml` is not well-formed WordprocessingML or layout fails.
    pub fn update_paragraph(
        &mut self,
        block_idx: usize,
        para_xml: &str,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, Error> {
        self.source_left = true;
        let settled = self.reflow_through_block(block_idx, (fonts, art));
        let update = self.update_paragraph_settled(block_idx, para_xml, (fonts, art))?;
        Ok(tail::merge_updates(settled, update))
    }

    /// [`Self::update_paragraph`] once no paragraph waits for its layout before the paragraph
    /// after `block_idx`.
    fn update_paragraph_settled(
        &mut self,
        block_idx: usize,
        para_xml: &str,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, Error> {
        let keep_id = self
            .parsed
            .body
            .blocks
            .get(block_idx)
            .and_then(|block| match block {
                Block::Paragraph(p) => Some(p.id),
                Block::Table(_) => None,
            });
        let Some(keep_id) = keep_id else {
            return Ok(self
                .run_full_layout(ReflowReason::UnreadableEdit, (fonts, art))
                .off_fast_path(FastPathBailout::NotParagraph));
        };
        let Some(new_para) = self.parse_single_paragraph(para_xml, Some(keep_id))? else {
            return Ok(self.run_full_layout(ReflowReason::UnreadableEdit, (fonts, art)));
        };
        if let Some(slot_block) = self.parsed.body.blocks.get_mut(block_idx) {
            *slot_block = Block::Paragraph(new_para);
        }
        self.address_blocks(block_idx..block_idx + 1);
        self.keep_section_ends(block_idx..block_idx + 1);
        let moved = self.mark_buffers_from(block_idx, 1, 1);

        let bailout = match self.fast_unless_moved(block_idx, moved.is_some(), (fonts, art)) {
            Ok(update) => return Ok(update),
            Err(bailout) => bailout,
        };
        // The paragraph keeps its ID, so it is a same-paragraph block.
        let dirty = DirtyBlocks::of_splice(block_idx, (1, 1), moved, 0);
        Ok(self
            .reflow_dirty_range(FlowPlace::start(block_idx), dirty, (fonts, art))
            .off_fast_path(bailout))
    }

    /// Splices `removed_count` top-level body blocks starting at `start_block` with newly
    /// serialized `<w:p>...</w:p>` paragraphs (e.g., paragraph split, merge, or paste), then
    /// reflows from the affected page's checkpoint with early convergence stop.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if any paragraph XML is invalid or layout fails.
    pub fn splice_body_paragraphs(
        &mut self,
        start_block: usize,
        removed_count: usize,
        new_para_xmls: &[String],
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, Error> {
        self.source_left = true;
        let last_touched = start_block.saturating_add(removed_count.max(1) - 1);
        let settled = self.reflow_through_block(last_touched, (fonts, art));
        let update = self.splice_body_paragraphs_settled(
            start_block,
            removed_count,
            new_para_xmls,
            (fonts, art),
        )?;
        Ok(tail::merge_updates(settled, update))
    }

    /// [`Self::splice_body_paragraphs`] once no paragraph waits for its layout before the last
    /// block that the splice removes.
    fn splice_body_paragraphs_settled(
        &mut self,
        start_block: usize,
        removed_count: usize,
        new_para_xmls: &[String],
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, Error> {
        let old_len = self.parsed.body.blocks.len();
        let end = start_block.saturating_add(removed_count).min(old_len);
        if start_block > old_len {
            return Ok(self.run_full_layout(ReflowReason::UnreadableEdit, (fonts, art)));
        }
        let mut parsed_new = Vec::with_capacity(new_para_xmls.len());
        for (i, xml) in new_para_xmls.iter().enumerate() {
            let keep_id = (i < removed_count)
                .then(|| {
                    self.parsed
                        .body
                        .blocks
                        .get(start_block + i)
                        .and_then(|b| match b {
                            Block::Paragraph(p) => Some(p.id),
                            Block::Table(_) => None,
                        })
                })
                .flatten();
            let Some(para) = self.parse_single_paragraph(xml, keep_id)? else {
                return Ok(self.run_full_layout(ReflowReason::UnreadableEdit, (fonts, art)));
            };
            parsed_new.push(Block::Paragraph(para));
        }
        let removed = end - start_block;
        let splice = BlockSplice {
            start: start_block,
            removed,
            blocks: parsed_new,
            ends: Vec::new(),
        };
        Ok(self.splice_blocks_settled(splice, (fonts, art)))
    }

    /// Puts the blocks of `splice` in place of the blocks of the body that it replaces, once no
    /// paragraph waits for its layout before the last of them, and lays out the pages again from
    /// the first page that holds one of them: in place on the page, when one paragraph takes the
    /// place of one and keeps its height, else from the page's checkpoint until the pages after
    /// it converge with those before.
    fn splice_blocks_settled(
        &mut self,
        splice: BlockSplice,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let BlockSplice {
            start: start_block,
            removed,
            blocks,
            ends,
        } = splice;
        let end = start_block + removed;
        let added = blocks.len();
        let block_delta =
            isize::try_from(added).unwrap_or(0) - isize::try_from(removed).unwrap_or(0);
        let old = self
            .parsed
            .body
            .blocks
            .get(start_block..end)
            .unwrap_or_default();
        let had_open_links = text_addresses::blocks_leave_link_open(old);
        let renumbered = text_addresses::paragraphs_and_tables(old)
            != text_addresses::paragraphs_and_tables(&blocks);
        let same = same_paragraph_blocks(old, &blocks);
        self.parsed.body.blocks.splice(start_block..end, blocks);
        let moved = self.mark_buffers_from(start_block, removed, added);
        self.move_section_ends(end, block_delta, &ends);
        self.keep_section_ends(start_block..start_block + added);
        self.update_spliced_paragraph_meta(
            start_block..start_block + added,
            renumbered,
            had_open_links,
        );
        let bailout = if removed == 1 && added == 1 {
            match self.fast_unless_moved(start_block, moved.is_some(), (fonts, art)) {
                Ok(update) => return update,
                Err(bailout) => bailout,
            }
        } else {
            FastPathBailout::BlockCount
        };
        let dirty = DirtyBlocks::of_splice(start_block, (added, same), moved, block_delta);
        self.reflow_dirty_range(FlowPlace::start(start_block), dirty, (fonts, art))
            .off_fast_path(bailout)
    }

    /// Gives each section of `ends` its new end, by its index, and moves the end of each other
    /// section that ends at or after `end`, the old end of the blocks that a splice replaced, by
    /// `block_delta`, the blocks that it added less those that it removed.
    fn move_section_ends(&mut self, end: usize, block_delta: isize, ends: &[(usize, usize)]) {
        if block_delta == 0 && ends.is_empty() {
            return;
        }
        let mut index = 0;
        self.parsed.sections.for_each_mut(|section| {
            if let Some((_, new_end)) = ends.iter().find(|(at, _)| *at == index) {
                section.end = *new_end;
            } else if section.end >= end {
                section.end = section.end.saturating_add_signed(block_delta);
            }
            index += 1;
        });
    }

    /// Re-lays out the document after new fonts were added to `fonts`, marking any newly loaded
    /// families as installed in the engine's configuration so custom open fonts resolve too.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if updating the resolved target profile fails.
    pub fn relayout_with_fonts(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, Error> {
        let mut added_any = false;
        for (_, info) in fonts.faces() {
            if self
                .options
                .configuration
                .fonts
                .installed
                .insert(info.family.clone(), true)
                .is_none()
            {
                added_any = true;
            }
        }
        if added_any {
            self.profile = self.options.profile().map_err(Error::Configuration)?;
        }
        Ok(self.run_full_layout(ReflowReason::Fonts, (fonts, art)))
    }

    /// Gives the text map the addresses, hyperlinks and bookmarks of the paragraphs of the
    /// body's blocks `blocks`, also of those in their tables and text boxes, where no hyperlink
    /// is open at the first block's start; and whether a hyperlink is open after the last one.
    fn address_blocks(&mut self, blocks: Range<usize>) -> bool {
        let body = &self.parsed.body.blocks;
        let before =
            text_addresses::paragraphs_and_tables(body.get(..blocks.start).unwrap_or_default());
        let (paragraphs, open) =
            text_addresses::body_paragraphs(body.get(blocks).unwrap_or_default(), before);
        self.text_map.upsert_paragraphs(paragraphs);
        open
    }

    /// Gives the text map the paragraph metadata of the body's blocks `spliced`, which a splice
    /// put in place of blocks that held other numbers of paragraphs and tables of the top level
    /// when `renumbered`, and of blocks that left a hyperlink open when `had_open_links`: the
    /// addresses, hyperlinks and bookmarks of their paragraphs, the addresses of the paragraphs
    /// after them when their numbers changed, and their hyperlinks and bookmarks too when a
    /// hyperlink runs on past either end of the splice. No hyperlink is read again after the
    /// splice when none runs on past it.
    fn update_spliced_paragraph_meta(
        &mut self,
        spliced: Range<usize>,
        renumbered: bool,
        had_open_links: bool,
    ) {
        let (start, end) = (spliced.start, spliced.end);
        let open = self.address_blocks(spliced);
        if had_open_links || open {
            self.address_blocks(start..self.parsed.body.blocks.len());
            return;
        }
        if !renumbered {
            return;
        }
        let body = &self.parsed.body.blocks;
        let before = text_addresses::paragraphs_and_tables(body.get(..end).unwrap_or_default());
        let after = body.get(end..).unwrap_or_default();
        for (id, address) in text_addresses::body_addresses(after, before) {
            self.text_map.set_paragraph_address(id, address);
        }
    }

    /// Gives the paragraphs of the body at the indices `touched`, read again from an edit, the
    /// properties that a full read gives the paragraph that ends a section.
    fn keep_section_ends(&mut self, touched: std::ops::Range<usize>) {
        if self.parsed.sections.count() <= 1 {
            return;
        }
        let ends = self
            .parsed
            .sections
            .iter()
            .map(|s| (s.end, s.start, &s.section));
        crate::body::keep_section_ends(
            &mut self.parsed.body.blocks,
            ends,
            (self.parsed.reader, self.parsed.settings.mode_rules),
            touched,
        );
    }

    /// Incrementally updates Word text-buffer start marks after replacing `removed` blocks at
    /// `start_block` with `added` new blocks. Stops as soon as the buffer fill converges back to
    /// the cached pre-edit fill, and returns the last trailing block index (if any) whose
    /// layout-visible `starts_buffer` mark changed.
    fn mark_buffers_from(
        &mut self,
        start_block: usize,
        removed: usize,
        added: usize,
    ) -> Option<usize> {
        let splice_end = start_block + added;
        let new_has_boxes = self
            .parsed
            .body
            .blocks
            .get(start_block..splice_end)
            .unwrap_or_default()
            .iter()
            .any(crate::buffers::block_has_text_boxes);
        if self.doc_flags.text_boxes || new_has_boxes {
            self.doc_flags.text_boxes = self
                .parsed
                .body
                .blocks
                .iter()
                .any(crate::buffers::block_has_text_boxes);
            return self.mark_buffers_with_text_boxes(start_block, removed, added);
        }
        let target = |id: &str| rel_target_len(&self.rel_target_lens, id);
        let counting = crate::buffers::Counting {
            settings: self.parsed.reader,
            target: &target,
        };
        let old_after_removed = start_block
            .checked_add(removed)
            .and_then(|end| end.checked_sub(1))
            .and_then(|idx| self.buffer_fills.get(idx).copied())
            .unwrap_or(crate::params::TEXT_BUFFER_FIRST_FILL);
        let mut filled = start_block
            .checked_sub(1)
            .and_then(|idx| self.buffer_fills.get(idx).copied())
            .unwrap_or(crate::params::TEXT_BUFFER_FIRST_FILL);
        let mut new_fills = Vec::with_capacity(added);
        for block in self
            .parsed
            .body
            .blocks
            .get_mut(start_block..splice_end)
            .unwrap_or_default()
        {
            let _ = crate::buffers::mark_block_from(block, &mut filled, &counting);
            new_fills.push(filled);
        }
        let old_end = start_block
            .saturating_add(removed)
            .min(self.buffer_fills.len());
        self.buffer_fills.splice(start_block..old_end, new_fills);

        let mut prev_old_fill = old_after_removed;
        let mut last_moved = None;
        for idx in splice_end..self.parsed.body.blocks.len() {
            if filled == prev_old_fill {
                break;
            }
            let Some(old_cur) = self.buffer_fills.get(idx).copied() else {
                break;
            };
            prev_old_fill = old_cur;
            if let Some(block) = self.parsed.body.blocks.get_mut(idx)
                && crate::buffers::mark_block_from(block, &mut filled, &counting)
            {
                last_moved = Some(idx);
            }
            if let Some(slot) = self.buffer_fills.get_mut(idx) {
                *slot = filled;
            }
        }
        last_moved
    }

    fn mark_buffers_with_text_boxes(
        &mut self,
        start_block: usize,
        _removed: usize,
        added: usize,
    ) -> Option<usize> {
        let splice_end = start_block + added;
        let before: Vec<Vec<bool>> = self
            .parsed
            .body
            .blocks
            .get(splice_end..)
            .unwrap_or_default()
            .iter()
            .map(crate::buffers::starts)
            .collect();
        self.buffer_fills = compute_buffer_fills(
            &mut self.parsed.body.blocks,
            self.parsed.reader,
            &self.rel_target_lens,
        );
        self.parsed
            .body
            .blocks
            .get(splice_end..)
            .unwrap_or_default()
            .iter()
            .zip(&before)
            .rposition(|(block, old)| crate::buffers::starts(block) != *old)
            .map(|moved| splice_end + moved)
    }

    /// Replaces the engine's package from fresh DOCX bytes (used for structural changes such as
    /// page setup, headers/footers, or style sheet mutations).
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the package cannot be opened or parsed.
    pub fn reload_bytes(
        &mut self,
        bytes: &[u8],
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, Error> {
        let package = Package::open(bytes, &Limits::default()).map_err(Error::Package)?;
        let mut parsed = ParsedDocx::parse(&package, &self.options, &self.profile)?;
        let rel_target_lens = read_rel_target_lens(&package, &parsed.main)?;
        let buffer_fills =
            compute_buffer_fills(&mut parsed.body.blocks, parsed.reader, &rel_target_lens);
        *self.projection = Projection::read(&package, &parsed)?;
        self.buffer_fills = buffer_fills;
        self.doc_flags = DocFeatureFlags::of(&parsed, &[&parsed.body.blocks]);
        self.parsed = parsed;
        self.rel_target_lens = rel_target_lens;
        self.opened = package.clone();
        self.package = package;
        self.html_divs_cache = None;
        self.source_left = false;
        Ok(self.run_full_layout(ReflowReason::Document, (fonts, art)))
    }

    /// Flushes deferred `NUMPAGES`, `PAGEREF`, and `TOC` field updates with a full multi-pass
    /// layout when [`Self::deferred_fields_dirty`] is `true`.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if full layout fails.
    pub fn flush_deferred_fields(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, Error> {
        let finished = self.finish_pending_reflow((fonts, art));
        if !self.deferred_fields_dirty {
            return Ok(finished.unwrap_or_else(|| self.unchanged_update()));
        }
        Ok(self.run_full_layout(ReflowReason::DeferredFields, (fonts, art)))
    }

    fn effective_fonts(&self, fonts: &FontDb) -> FontDb {
        self.parsed
            .embedded_fonts
            .as_ref()
            .map_or_else(|| fonts.clone(), |embedded| fonts.with_embedded(embedded))
    }

    /// The paragraph that the serialized `<w:p>` element `para_xml` holds, read as the body
    /// reads it, with the ID `keep_id` when given.
    fn parse_single_paragraph(
        &self,
        para_xml: &str,
        keep_id: Option<ParagraphId>,
    ) -> Result<Option<Paragraph>, Error> {
        match self.parse_single_block(para_xml, "p")? {
            Some(Block::Paragraph(mut para)) => {
                if let Some(id) = keep_id {
                    para.id = id;
                }
                Ok(Some(para))
            }
            Some(Block::Table(_)) | None => Ok(None),
        }
    }

    /// The block that the serialized element `xml`, a `w:p` or `w:tbl` element named
    /// `element`, holds, read as the body reads it; `None` when `xml` holds no such element or
    /// the reader puts other blocks before it.
    fn parse_single_block(&self, xml: &str, element: &str) -> Result<Option<Block>, Error> {
        let wrapped = format!(
            "<w:document xmlns:w=\"{}\" xmlns:r=\"{}\" xmlns:w14=\"{}\" xmlns:m=\"{}\"><w:body>{xml}</w:body></w:document>",
            crate::ns::W,
            crate::ns::R,
            crate::ns::W14,
            crate::ns::M,
        );
        let mut doc =
            f_office_xml::Document::parse(wrapped.as_bytes(), &f_office_xml::Limits::default())
                .map_err(Error::Xml)?;
        let mut warnings = Warnings::new();
        let mut reading = Reading::new(
            &mut warnings,
            &self.parsed.paragraph_ids,
            self.parsed.reader,
        );
        reading.styles = Some(&self.parsed.styles);
        reading.colors = self.parsed.theme.shapes.colors;
        reading.authors = Some(&self.parsed.authors);
        reading.settings.accept_revisions(&mut doc);
        let Ok(root) = doc.root() else {
            return Ok(None);
        };
        let Some(body_node) = doc.child(root, crate::ns::W, "body") else {
            return Ok(None);
        };
        let Some(node) = doc.child(body_node, crate::ns::W, element) else {
            return Ok(None);
        };
        let blocks = parts::read_with(&doc, (&self.parsed.main, node), &mut reading, |r, n| {
            crate::body::read_block(r, n)
        });
        Ok(blocks
            .filter(|blocks| blocks.before.is_empty())
            .map(|blocks| blocks.own))
    }

    /// Lays out the edited paragraph of body block `block_idx` alone on the fast path, unless
    /// the edit `moved` the text of other blocks; else why it cannot.
    fn fast_unless_moved(
        &mut self,
        block_idx: usize,
        moved: bool,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, FastPathBailout> {
        if moved {
            return Err(FastPathBailout::BlocksMoved);
        }
        self.try_fast_update(block_idx, (fonts, art))
    }

    fn try_fast_update(
        &mut self,
        block_idx: usize,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, FastPathBailout> {
        let slot = self
            .slots
            .get(block_idx)
            .and_then(Moved::transpose)
            .ok_or(FastPathBailout::NoSlot)?
            .cloned();
        if let Some(bailout) = slot.fast_bailout {
            return Err(bailout);
        }
        if slot.has_multipage() {
            let pause_after = self.viewport_horizon.map(|last| last.saturating_add(1));
            let res = self.try_fast_multipage_update(block_idx, &slot, pause_after, (fonts, art));
            if res.is_err()
                && self
                    .tail
                    .multipage
                    .is_some_and(|mp| mp.block_idx == block_idx)
            {
                self.tail.multipage = None;
            }
            return res;
        }
        let has_bookmark_refs = self.doc_flags.bookmark_refs;
        let (effective, _, fast) = self.with_layout(
            (fonts, art),
            EarlierPass::default(),
            |parsed, ckpts, recorded_notes, _, layout| {
                let Some(Block::Paragraph(para)) = parsed.body.blocks.get(block_idx) else {
                    return Err(FastPathBailout::NotParagraph);
                };
                layout.try_fast_paragraph(para, &slot, (ckpts, recorded_notes, has_bookmark_refs))
            },
        );
        let fast = fast?;
        // Where the paragraph and the chain of kept blocks that it belongs to break across
        // pages depends on the boxes of its lines, also of lines that the layout of it alone
        // does not test, such as the first lines of the paragraph after a kept one.
        if !self
            .text_map
            .same_body_line_boxes(slot.lines_range.clone(), &fast.lines)
        {
            return Err(FastPathBailout::LineBoxesChanged);
        }
        self.splice_fast(block_idx, &slot, fast, effective)
            .ok_or(FastPathBailout::PagePrefix)
    }

    pub(super) fn try_fast_multipage_at(
        &mut self,
        block_idx: usize,
        pause_after_page: Option<usize>,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, FastPathBailout> {
        let slot = self
            .slots
            .get(block_idx)
            .and_then(Moved::transpose)
            .ok_or(FastPathBailout::NoSlot)?
            .cloned();
        self.try_fast_multipage_update(block_idx, &slot, pause_after_page, (fonts, art))
    }

    fn try_fast_multipage_update(
        &mut self,
        block_idx: usize,
        slot: &ParagraphSlot,
        pause_after_page: Option<usize>,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<IncrementalEditUpdate, FastPathBailout> {
        let has_bookmark_refs = self.doc_flags.bookmark_refs;
        let (effective, _, fast) = self.with_layout(
            (fonts, art),
            EarlierPass::default(),
            |parsed, ckpts, _, _, layout| {
                let Some(Block::Paragraph(para)) = parsed.body.blocks.get(block_idx) else {
                    return Err(FastPathBailout::NotParagraph);
                };
                layout.try_fast_multipage_paragraph(
                    para,
                    slot,
                    (ckpts, has_bookmark_refs, pause_after_page),
                )
            },
        );
        let fast = fast?;
        // Only check line boxes on the first page when an earlier block may keep this paragraph
        // attached via `w:keepNext`; untouched pages keep identical line boxes automatically.
        let kept_before = block_idx > 0
            && self
                .slots
                .get(block_idx - 1)
                .and_then(Moved::transpose)
                .and_then(|prev| prev.stored().kept_with_next())
                != Some(false);
        if kept_before
            && let Some(first_patch) = fast.patches.iter().find(|patch| patch.span_index == 0)
            && let Some((_, lines_range, _, _)) = slot.multipage_span_bounds(0)
            && !self
                .text_map
                .same_body_line_boxes(lines_range, &first_patch.lines)
        {
            return Err(FastPathBailout::LineBoxesChanged);
        }
        self.splice_fast_multipage(block_idx, slot, fast, effective)
            .ok_or(FastPathBailout::PagePrefix)
    }

    /// Splices each changed page of a fast multi-page single-paragraph update into `self.pages`
    /// and `self.text_map`, leaving untouched pages completely unmodified.
    fn splice_fast_multipage(
        &mut self,
        block_idx: usize,
        slot: &ParagraphSlot,
        fast: FastMultiPageResult,
        effective: FontDb,
    ) -> Option<IncrementalEditUpdate> {
        let font_choice = FontChoice::of(&effective, &self.profile);
        let old_last_items_end = slot.multipage_last_items_end()?;
        let old_last_lines_end = slot.lines_range.end;
        let mut dirty_pages = Vec::with_capacity(fast.patches.len());
        let mut running_lines_delta = 0isize;
        let mut last_items_delta = 0isize;

        for patch in fast.patches {
            let (dirty, items_delta, lines_delta) = self.apply_one_multipage_patch(
                block_idx,
                slot,
                patch,
                running_lines_delta,
                &font_choice,
            )?;
            running_lines_delta += lines_delta;
            if dirty.page == slot.page {
                last_items_delta = items_delta;
            }
            dirty_pages.push(dirty);
        }

        self.finish_fast_multipage_bookkeeping(
            block_idx,
            slot,
            (
                fast.total_lines,
                fast.deferred_first_page,
                running_lines_delta,
            ),
            (old_last_items_end, old_last_lines_end, last_items_delta),
            effective,
        );
        Some(IncrementalEditUpdate {
            dirty_pages,
            fast_path: true,
            reflowed_pages: 0,
            converged_early: false,
            deferred_fields_dirty: self.deferred_fields_dirty,
            total_pages: self.pages.len(),
            laid_out_blocks: block_idx..block_idx + 1,
            fast_path_bailout: None,
            reflow_reason: None,
            converged_after_pages: Some(0),
        })
    }

    fn apply_one_multipage_patch(
        &mut self,
        block_idx: usize,
        slot: &ParagraphSlot,
        patch: crate::layout::FastPagePatch,
        running_lines_delta: isize,
        font_choice: &FontChoice,
    ) -> Option<(DirtyPage, isize, isize)> {
        let pad = Length::from_points(2).unwrap_or(Length::ZERO);
        let (old_items_range, old_lines_range, old_top, old_bottom) =
            slot.multipage_span_bounds(patch.span_index)?;
        let new_items = font_choice.draw_item_stand_ins(patch.items);
        let (new_items_len, items_delta) =
            self.splice_page_items(patch.page, old_items_range, new_items)?;
        let old_lines_len = old_lines_range.end.saturating_sub(old_lines_range.start);
        let shifted_lines = old_lines_range
            .start
            .saturating_add_signed(running_lines_delta)
            ..old_lines_range
                .end
                .saturating_add_signed(running_lines_delta);
        let new_lines_len = self
            .text_map
            .splice_body_lines(shifted_lines, patch.page, patch.lines);
        let lines_delta =
            isize::try_from(new_lines_len).ok()? - isize::try_from(old_lines_len).ok()?;
        if lines_delta != 0 {
            self.checkpoints.shift_from(
                patch.page + 1,
                CheckpointMove {
                    lines: lines_delta,
                    ..CheckpointMove::default()
                },
            );
            self.tail.shift_lines_after(patch.page, lines_delta);
        }
        let top = old_top.min(patch.meta.visual_top);
        let bottom = old_bottom.max(patch.meta.visual_bottom);
        let height = self
            .pages
            .get(patch.page)
            .map_or(bottom + pad, Page::height);
        let dirty = DirtyPage {
            page: patch.page,
            strip: Some(((top - pad).max(Length::ZERO), (bottom + pad).min(height))),
        };
        self.slots.update(block_idx, |edited| {
            if let Some(edited) = edited {
                edited.apply_multipage_patch(patch.meta, new_items_len, new_lines_len, lines_delta);
            }
        });
        Some((dirty, items_delta, lines_delta))
    }

    fn finish_fast_multipage_bookkeeping(
        &mut self,
        block_idx: usize,
        slot: &ParagraphSlot,
        (total_lines, deferred_first_page, running_lines_delta): (usize, Option<usize>, isize),
        (old_last_items_end, old_last_lines_end, last_items_delta): (usize, usize, isize),
        effective: FontDb,
    ) {
        self.body_line_count = self
            .body_line_count
            .saturating_add_signed(running_lines_delta);
        self.ended_line_count = self
            .ended_line_count
            .saturating_add_signed(running_lines_delta);
        self.fonts = effective;

        let complete = deferred_first_page.is_none();
        self.slots.update(block_idx, |edited| {
            if let Some(edited) = edited {
                edited.finish_multipage_patches(total_lines, running_lines_delta, complete);
            }
        });
        self.update_pending_multipage(block_idx, deferred_first_page);
        if running_lines_delta != 0 {
            self.slots.shift_from(
                block_idx + 1,
                SlotMove {
                    pages: 0,
                    lines: running_lines_delta,
                },
            );
        }
        if last_items_delta != 0 || running_lines_delta != 0 {
            self.checkpoints.update(slot.page, |ckpt| {
                ckpt.shift_cells_after(
                    (old_last_items_end, last_items_delta),
                    (old_last_lines_end, running_lines_delta),
                );
            });
        }
        if last_items_delta != 0 {
            self.shift_items_after_fast_splice(block_idx, slot.page, last_items_delta);
        }
    }

    fn update_pending_multipage(&mut self, block_idx: usize, deferred_first_page: Option<usize>) {
        if let Some(first_page) = deferred_first_page {
            self.tail.multipage = Some(PendingMultiPage {
                block_idx,
                first_page,
            });
        } else if self
            .tail
            .multipage
            .is_some_and(|mp| mp.block_idx == block_idx)
        {
            self.tail.multipage = None;
        }
    }

    /// Puts the fast layout `fast` of the paragraph of body block `block_idx`, whose place
    /// `slot` keeps, in place of its items and lines, with the fonts `effective` of that layout,
    /// and gives the update; `None` when the page that `slot` names is missing.
    fn splice_fast(
        &mut self,
        block_idx: usize,
        slot: &ParagraphSlot,
        fast: FastParagraphResult,
        effective: FontDb,
    ) -> Option<IncrementalEditUpdate> {
        let font_choice = FontChoice::of(&effective, &self.profile);
        let new_items = font_choice.draw_item_stand_ins(fast.items);
        let (new_items_len, items_delta) =
            self.splice_page_items(slot.page, slot.items_range.clone(), new_items)?;
        let old_lines_len = slot.lines_range.end.saturating_sub(slot.lines_range.start);
        // Splice TextMap lines in place, preserving any non-body lines (such as footnotes flushed
        // by a leading page break on `slot.start_page`).
        let new_lines_len =
            self.text_map
                .splice_body_lines(slot.lines_range.clone(), slot.start_page, fast.lines);
        let lines_delta =
            isize::try_from(new_lines_len).ok()? - isize::try_from(old_lines_len).ok()?;
        self.body_line_count = self.body_line_count.saturating_add_signed(lines_delta);
        self.ended_line_count = self.ended_line_count.saturating_add_signed(lines_delta);
        self.fonts = effective;

        let band = (
            slot.visual_top.min(fast.visual_top),
            slot.visual_bottom.max(fast.visual_bottom),
        );
        // Update cached ranges on the edited slot and downstream slots/checkpoints.
        self.adjust_after_fast_splice(
            block_idx,
            slot,
            (new_items_len, items_delta),
            (new_lines_len, lines_delta),
            (fast.visual_top, fast.visual_bottom),
        );
        Some(self.fast_update(slot.page, band, block_idx..block_idx + 1))
    }

    /// Puts `new_items` in place of the items at the places `places` of page `page`, and gives
    /// their number and how many more items than before the page holds; `None` when the page
    /// is missing.
    fn splice_page_items(
        &mut self,
        page: usize,
        places: Range<usize>,
        new_items: Vec<Item>,
    ) -> Option<(usize, isize)> {
        let new_len = new_items.len();
        let old_len = places.end.saturating_sub(places.start);
        let delta = isize::try_from(new_len).ok()? - isize::try_from(old_len).ok()?;
        let page_mut = self.pages.get_mut(page)?;
        let empty = Page::new(
            page_mut.width(),
            page_mut.height(),
            page_mut.orientation(),
            Vec::new(),
        );
        // Splice page items in place without cloning unrelated pages.
        let owned = std::mem::replace(page_mut, empty);
        *page_mut = owned.map_items(|mut items| {
            let end = places.end.min(items.len());
            let start = places.start.min(end);
            items.splice(start..end, new_items);
            items
        });
        Some((new_len, delta))
    }

    /// The update of an edit that the fast path laid out: the blocks `blocks`, whose items
    /// changed on page `page` in the band `(top, bottom)` alone.
    fn fast_update(
        &self,
        page: usize,
        (top, bottom): (Length, Length),
        blocks: Range<usize>,
    ) -> IncrementalEditUpdate {
        // A pad of 2 pt holds the overhangs of anti-aliased glyphs.
        let pad = Length::from_points(2).unwrap_or(Length::ZERO);
        let height = self.pages.get(page).map_or(bottom + pad, Page::height);
        IncrementalEditUpdate {
            dirty_pages: vec![DirtyPage {
                page,
                strip: Some(((top - pad).max(Length::ZERO), (bottom + pad).min(height))),
            }],
            fast_path: true,
            reflowed_pages: 0,
            converged_early: false,
            deferred_fields_dirty: self.deferred_fields_dirty,
            total_pages: self.pages.len(),
            laid_out_blocks: blocks,
            fast_path_bailout: None,
            reflow_reason: None,
            converged_after_pages: Some(0),
        }
    }

    fn adjust_after_fast_splice(
        &mut self,
        block_idx: usize,
        old_slot: &ParagraphSlot,
        (new_items_len, items_delta): (usize, isize),
        (new_lines_len, lines_delta): (usize, isize),
        (visual_top, visual_bottom): (Length, Length),
    ) {
        let page_idx = old_slot.page;
        self.slots.update(block_idx, |edited| {
            if let Some(edited) = edited {
                edited.items_range =
                    edited.items_range.start..(edited.items_range.start + new_items_len);
                edited.lines_range =
                    edited.lines_range.start..(edited.lines_range.start + new_lines_len);
                edited.visual_top = visual_top;
                edited.visual_bottom = visual_bottom;
            }
        });
        self.checkpoints.update(page_idx, |ckpt| {
            ckpt.shift_cells_after(
                (old_slot.items_range.end, items_delta),
                (old_slot.lines_range.end, lines_delta),
            );
        });
        if items_delta != 0 {
            self.shift_items_after_fast_splice(block_idx, page_idx, items_delta);
        }
        self.shift_lines_after_fast_splice(block_idx, page_idx, lines_delta);
    }

    /// Moves the text map lines of the blocks after body block `block_idx`, and of the pages
    /// after its page `page_idx`, by `lines_delta`, after the fast path changed the number of
    /// the block's lines.
    fn shift_lines_after_fast_splice(
        &mut self,
        block_idx: usize,
        page_idx: usize,
        lines_delta: isize,
    ) {
        if lines_delta == 0 {
            return;
        }
        let lines = SlotMove {
            pages: 0,
            lines: lines_delta,
        };
        self.slots.shift_from(block_idx + 1, lines);
        let lines = CheckpointMove {
            lines: lines_delta,
            ..CheckpointMove::default()
        };
        self.checkpoints.shift_from(page_idx + 1, lines);
        self.tail.shift_lines_after(page_idx, lines_delta);
    }

    /// Moves the items of the paragraphs after body block `block_idx` on its page `page_idx` by
    /// `items_delta`, after the fast path changed the number of the block's items.
    fn shift_items_after_fast_splice(
        &mut self,
        block_idx: usize,
        page_idx: usize,
        items_delta: isize,
    ) {
        let mut block = block_idx + 1;
        while block < self.slots.len() {
            work::count(Counter::BlocksVisited, 1);
            let on_page = self.slots.update(block, |slot| {
                let Some(slot) = slot else {
                    return true;
                };
                if slot.has_multipage() {
                    if slot.start_page == page_idx {
                        slot.shift_multipage_first_items(items_delta);
                    }
                    return false;
                }
                if slot.page != page_idx {
                    return false;
                }
                slot.items_range = slot.items_range.start.saturating_add_signed(items_delta)
                    ..slot.items_range.end.saturating_add_signed(items_delta);
                true
            });
            if on_page != Some(true) {
                break;
            }
            block += 1;
        }
    }

    fn reflow_dirty_range(
        &mut self,
        first_dirty: FlowPlace,
        dirty: DirtyBlocks,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        if self.tail.multipage.is_some_and(|mp| {
            let place = FlowPlace::start(mp.block_idx);
            place >= first_dirty && place <= dirty.last_dirty
        }) {
            self.tail.multipage = None;
        }
        let ckpt = match self.reflow_start(first_dirty) {
            Ok(start) => start,
            Err(reason) => return self.run_full_layout(reason, (fonts, art)),
        };
        let (start_page, ckpt) = ckpt;
        let pause_after_page = self.viewport_horizon.map(|last| last.saturating_add(1));
        self.reflow_pass(
            start_page,
            ReflowStart::Checkpoint(&ckpt),
            (dirty, pause_after_page),
            (fonts, art),
        )
    }

    /// The page and the checkpoint from which a reflow of the blocks from `first_dirty` on
    /// starts; else why the whole document must be laid out again.
    fn reflow_start(
        &self,
        first_dirty: FlowPlace,
    ) -> Result<(usize, PageCheckpoint), ReflowReason> {
        if !self.checkpoint_disabled.is_empty() {
            return Err(ReflowReason::CheckpointsDisabled(self.checkpoint_disabled));
        }
        let ckpt = self
            .choose_reflow_start_page(first_dirty)
            .and_then(|page| Some((page, self.checkpoints.get(page)?.cloned())))
            .ok_or(ReflowReason::NoCheckpoint)?;
        if !ckpt.1.resumable() || ckpt.1.first_block_idx >= self.parsed.body.blocks.len() {
            return Err(ReflowReason::CheckpointNotResumable);
        }
        Ok(ckpt)
    }

    /// Lays out the body again from `start`, the reflow start of page `start_page`, after the
    /// blocks of `dirty` changed, until the pages converge with those before after the changed
    /// blocks and the changed blocks of the paragraphs that wait, the body ends, or the reflow
    /// pauses past `pause_after_page`, and puts the new pages in place of the old.
    fn reflow_pass(
        &mut self,
        start_page: usize,
        start: ReflowStart<'_>,
        (dirty, pause_after_page): (DirtyBlocks, Option<usize>),
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        // The reflow lays out its first page as page 0, and sees the kept earlier pass from it.
        let earlier = match self
            .kept_earlier
            .as_ref()
            .map(|kept| kept.seen_from_page(start_page))
        {
            None => EarlierPass::default(),
            Some(Ok(seen)) => seen,
            Some(Err(reasons)) => {
                return self
                    .run_full_layout(ReflowReason::CheckpointsDisabled(reasons), (fonts, art));
            }
        };
        let waiting_blocks = self.tail.waiting_blocks(dirty.block_delta);
        let unlaid_tail_end = self
            .has_unlaid_tail()
            .then(|| FlowPlace::start(self.parsed.body.blocks.len()));
        let old_total_pages = self.pages.len();
        let has_bookmark_refs = self.doc_flags.bookmark_refs;
        let old_styles = self.shown_styles.clone();
        let (effective, _, (drawn_pages, reflow)) = self.with_layout(
            (fonts, art),
            earlier,
            |parsed, ckpts, recorded_notes, font_choice, layout| {
                let convergence = ConvergenceTarget {
                    old_checkpoints: ckpts,
                    old_notes: recorded_notes,
                    last_dirty: dirty.last_dirty,
                    same_paragraphs_from: dirty.same_paragraphs_from,
                    waiting_blocks: &waiting_blocks,
                    block_delta: dirty.block_delta,
                    start_page,
                    old_total_pages,
                    has_bookmark_refs,
                    old_styles,
                    pause_after_page,
                    unlaid_tail_end,
                };
                let mut reflow = layout.reflow_from(&parsed.body, start, convergence);
                let drawn_pages = font_choice
                    .draw_symbol_stand_ins(DisplayList::new(std::mem::take(&mut reflow.pages)))
                    .into_pages();
                (drawn_pages, reflow)
            },
        );
        // A wrap or a later anchor that the reflow found asks for a pass after it, which only a
        // whole layout runs, as does an edit that changes what a header or footer shows of the
        // styled text of the pages. Turned text keeps its lines apart in the text map, which only
        // a whole layout orders, and a whole layout of such a document keeps no checkpoint: the
        // first reflow of a document that opened in steps meets it there.
        let whole = reflow.needs_pass.with(
            CheckpointDisabled::TURNED_TEXT,
            reflow.lines.iter().any(|line| !line.upright()),
        );
        if !whole.is_empty() {
            return self.run_full_layout(ReflowReason::CheckpointsDisabled(whole), (fonts, art));
        }
        let reflowed_pages = drawn_pages.len();
        let converged_early = reflow.converged_old_page.is_some() && reflow.paused.is_none();
        let waiting = self.waiting_paragraphs(reflow.paused.as_ref(), reflow.converged_place);
        // The reflow lays out the blocks from its checkpoint's first block through the block
        // before the page at which it paused, or before the cached page at which it converged,
        // with the table that such a page starts inside, or through the body's end.
        let laid_out_end = reflow
            .paused
            .as_ref()
            .map(PageCheckpoint::place)
            .or(reflow.converged_place)
            .map_or(self.parsed.body.blocks.len(), FlowPlace::first_whole_block);
        let laid_out_blocks = start.first_block()..laid_out_end.max(start.first_block());

        let (page_delta, line_delta) = self.apply_reflow_result(
            start_page,
            start,
            dirty.block_delta,
            drawn_pages,
            (reflow.lines, reflow.header_footer_lines, &waiting),
            reflow.slots,
            reflow.checkpoints,
            reflow.converged_old_page,
            reflow.converged_place.map(FlowPlace::first_whole_block),
            reflow.ended_from,
        );
        if let Some(notes) = reflow.recorded_notes {
            self.recorded_notes = notes;
        }
        self.fonts = effective;
        // The reflow showed what the earlier passes of the last whole layout found; whether the
        // edit changed it, only a whole layout knows, so the fields that show it wait for one.
        if self.kept_earlier.is_some() {
            self.deferred_fields_dirty = true;
        }

        let dirty_pages = self.settle_pass(&PassOutcome {
            span: start_page..start_page + reflowed_pages,
            stop: reflow.converged_old_page,
            paused: reflow.paused,
            last_dirty: dirty.last_dirty,
            deltas: (dirty.block_delta, page_delta, line_delta),
            pages_before: old_total_pages,
        });
        IncrementalEditUpdate {
            dirty_pages,
            fast_path: false,
            reflowed_pages,
            converged_early,
            deferred_fields_dirty: self.deferred_fields_dirty,
            total_pages: self.pages.len(),
            laid_out_blocks,
            fast_path_bailout: None,
            reflow_reason: Some(start.reason()),
            converged_after_pages: converged_early.then_some(reflowed_pages),
        }
    }

    /// The paragraphs that wait after a reflow that paused at the page that `paused` starts and
    /// kept the cached pages from the place `kept_from` on: those of the blocks and rows between,
    /// also those in the cells of their tables. None for a reflow that did not pause.
    fn waiting_paragraphs(
        &self,
        paused: Option<&PageCheckpoint>,
        kept_from: Option<FlowPlace>,
    ) -> HashSet<ParagraphId> {
        let (Some(paused), Some(kept_from)) = (paused, kept_from) else {
            return HashSet::new();
        };
        paragraphs_between(&self.parsed.body.blocks, paused.place(), kept_from)
            .into_iter()
            .map(|paragraph| paragraph.id)
            .collect()
    }

    /// The last block of the chain of kept blocks from the paragraph of body block `first`: the
    /// first paragraph from it that is not kept with the next block, as the slots of the
    /// paragraphs say; `None` when a block of the chain has no slot or no known keeps, such as a
    /// table.
    fn kept_chain_end(&self, first: usize) -> Option<usize> {
        let mut block = first;
        loop {
            work::count(Counter::BlocksVisited, 1);
            let kept = self
                .slots
                .get(block)?
                .transpose()?
                .stored()
                .kept_with_next()?;
            if !kept {
                return Some(block);
            }
            block += 1;
        }
    }

    fn choose_reflow_start_page(&self, first_dirty: FlowPlace) -> Option<usize> {
        let slot_page = || {
            let slot = self.slots.get(first_dirty.block)?.transpose()?;
            first_dirty.row.is_none().then_some(slot.start_page())
        };
        let mut page = slot_page().or_else(|| {
            // The last page that starts at or before the place, found by halving: the places
            // of the checkpoints never go back from one page to the next.
            let after = self.checkpoints.partition_point(|c| {
                work::count(Counter::CheckpointsInspected, 1);
                c.place() <= first_dirty
            });
            after.checked_sub(1)
        })?;
        // Walk back one page if editing the very first block or row of a page (in case shrinking
        // pulls it back onto the preceding page!), and then past each page from which no reflow
        // resumes, that starts with a row of a chain of kept rows, or that starts with a chain of
        // kept blocks that the edit changes and that the page before moved there: the page before
        // decided the place of such a chain.
        if page > 0
            && self
                .checkpoints
                .get(page)
                .is_some_and(|c| c.place() == first_dirty)
        {
            page -= 1;
        }
        while page > 0
            && !self.checkpoints.get(page).is_some_and(|c| {
                c.starts_layout_of(first_dirty, |first| self.kept_chain_end(first))
            })
        {
            work::count(Counter::CheckpointsInspected, 1);
            page -= 1;
        }
        Some(page)
    }

    /// Puts the pages, lines, checkpoints and slots of a reflow from `start`, the reflow start of
    /// page `start_page`, in place of the old, keeping the old lines of the paragraphs
    /// `waiting` after the new lines as waiting lines, and returns how many pages and text map
    /// lines the pages after it moved by.
    #[expect(
        clippy::too_many_arguments,
        reason = "applies converged or full-tail reflow slices back into cached engine state"
    )]
    fn apply_reflow_result(
        &mut self,
        start_page: usize,
        start: ReflowStart<'_>,
        block_delta: isize,
        drawn_pages: Vec<Page>,
        (new_lines, header_footer_lines, waiting): (
            Vec<crate::PlacedLine>,
            Vec<crate::PlacedLine>,
            &HashSet<ParagraphId>,
        ),
        touched_slots: Vec<(usize, Option<ParagraphSlot>)>,
        new_checkpoints: Vec<PageCheckpoint>,
        converged_old_page: Option<usize>,
        converged_block_idx: Option<usize>,
        ended_from: Option<usize>,
    ) -> (isize, isize) {
        let reflowed_pages = drawn_pages.len();
        let new_lines_len = new_lines.len();
        let old_page_end = converged_old_page.unwrap_or(self.pages.len());
        // A reflow that ran to the end of the body ended its flow again, so it replaces the
        // lines that the old end of the body's flow placed too.
        let old_line_end = match converged_old_page {
            Some(page) => self
                .checkpoints
                .get(page)
                .map_or(self.body_line_count, Moved::first_line_idx),
            None => self.ended_line_count,
        };
        let old_lines_replaced = old_line_end.saturating_sub(start.first_line());
        let page_delta = isize::try_from(start_page + reflowed_pages).unwrap_or(0)
            - isize::try_from(old_page_end).unwrap_or(0);

        self.pages.splice(start_page..old_page_end, drawn_pages);
        // The reflow drew the headers and footers of its pages with the page count that the
        // pages have now.
        let stamps = PageStamp::of_pages(start_page..start_page + reflowed_pages, self.pages.len());
        self.stamps.splice(start_page..old_page_end, stamps);
        let written =
            self.text_map
                .splice_lines(start.first_line()..old_line_end, new_lines, waiting);
        let line_delta = isize::try_from(written).unwrap_or(0)
            - isize::try_from(old_lines_replaced).unwrap_or(0);
        if let Some(before_end) = ended_from {
            self.body_line_count = start.first_line() + before_end;
            self.ended_line_count = start.first_line() + new_lines_len;
        } else {
            self.body_line_count = self.body_line_count.saturating_add_signed(line_delta);
            self.ended_line_count = self.ended_line_count.saturating_add_signed(line_delta);
        }
        // The lines of the body after the new pages move with their pages; the lines of the
        // headers and footers, which follow the body's lines, are those of the new pages for
        // the new pages, and move with their pages after them.
        let tail_line_start = start.first_line() + written;
        self.text_map
            .shift_pages(tail_line_start..self.ended_line_count, page_delta);
        self.text_map.splice_header_footer_lines(
            self.ended_line_count,
            start_page..old_page_end,
            header_footer_lines,
            page_delta,
        );

        self.splice_checkpoints(
            start_page,
            old_page_end,
            new_checkpoints,
            (block_delta, page_delta, line_delta),
        );
        self.rebuild_slots_after_reflow(
            start.first_block(),
            touched_slots,
            converged_block_idx,
            (block_delta, page_delta, line_delta),
        );
        (page_delta, line_delta)
    }

    /// Puts `new_checkpoints`, those of the new pages from `start_page`, in place of the
    /// checkpoints of the old pages from `start_page` to `old_page_end`, and moves the
    /// checkpoints of the old pages after them by the blocks, pages and text map lines that the
    /// new pages added: the first page of a section moves only for the sections that start at or
    /// after `old_page_end`.
    fn splice_checkpoints(
        &mut self,
        start_page: usize,
        old_page_end: usize,
        new_checkpoints: Vec<PageCheckpoint>,
        (block_delta, page_delta, line_delta): (isize, isize, isize),
    ) {
        let tail = start_page + new_checkpoints.len();
        self.checkpoints
            .splice(start_page..old_page_end, new_checkpoints);
        let moved = CheckpointMove {
            blocks: block_delta,
            lines: line_delta,
            section_pages: 0,
        };
        self.checkpoints.shift_from(tail, moved);
        if page_delta != 0 {
            // The first pages of the sections never go back from one page to the next.
            let first_moved =
                self.checkpoints
                    .partition_point_in(tail..self.checkpoints.len(), |ckpt| {
                        work::count(Counter::CheckpointsInspected, 1);
                        ckpt.section_first_page() < old_page_end
                    });
            let moved = CheckpointMove {
                section_pages: page_delta,
                ..CheckpointMove::default()
            };
            self.checkpoints.shift_from(first_moved, moved);
        }
    }

    fn rebuild_slots_after_reflow(
        &mut self,
        prefix_blocks: usize,
        touched_slots: Vec<(usize, Option<ParagraphSlot>)>,
        converged_block_idx: Option<usize>,
        (block_delta, page_delta, line_delta): (isize, isize, isize),
    ) {
        let new_block_count = self.parsed.body.blocks.len();
        let new_span_end = converged_block_idx.unwrap_or(new_block_count);
        let old_span_end = match converged_block_idx {
            Some(conv_block) => conv_block
                .saturating_add_signed(-block_delta)
                .min(self.slots.len()),
            None => self.slots.len(),
        };
        let span_start = prefix_blocks.min(self.slots.len()).min(old_span_end);
        let span_len = new_span_end.saturating_sub(span_start);
        let mut replacement: Vec<Option<ParagraphSlot>> = vec![None; span_len];
        for (idx, slot) in touched_slots {
            if let Some(rel) = idx.checked_sub(span_start)
                && let Some(target) = replacement.get_mut(rel)
            {
                *target = slot;
            }
        }
        self.slots.splice(span_start..old_span_end, replacement);
        if converged_block_idx.is_some() {
            let moved = SlotMove {
                pages: page_delta,
                lines: line_delta,
            };
            self.slots.shift_from(new_span_end, moved);
        }
        let block_count = self.slots.len();
        if block_count > new_block_count {
            self.slots.truncate(new_block_count);
        } else {
            self.slots.extend(vec![None; new_block_count - block_count]);
        }
    }

    /// Lays out the body again from its start, as after a change of its sections, whose
    /// geometry each page checkpoint holds: when a viewport horizon is set and the cached pages
    /// allow a reflow, up to the page after the horizon, pausing at a page that starts at or
    /// after the last `same` blocks, which hold the paragraphs of the cached blocks
    /// `block_delta` blocks before them, and keeping the cached pages from there, whose layout
    /// then waits; else the whole document. The text map takes the address and marks of every
    /// paragraph again.
    fn reflow_from_body_start(
        &mut self,
        (same, block_delta): (usize, isize),
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let block_count = self.parsed.body.blocks.len();
        let Some(last_shown) = self.viewport_horizon else {
            return self.run_full_layout(ReflowReason::Body, (fonts, art));
        };
        if !self.checkpoint_disabled.is_empty() {
            let reason = ReflowReason::CheckpointsDisabled(self.checkpoint_disabled);
            return self.run_full_layout(reason, (fonts, art));
        }
        if self.checkpoints.is_empty() || block_count == 0 {
            return self.run_full_layout(ReflowReason::Body, (fonts, art));
        }
        self.text_map
            .upsert_paragraphs(text_addresses::story_paragraphs(
                &self.parsed.body.blocks,
                &self.parsed.sections,
                (&self.parsed.notes, &self.parsed.endnotes),
            ));
        let dirty = DirtyBlocks::of_splice(0, (block_count, same), None, block_delta);
        self.reflow_pass(
            0,
            ReflowStart::BodyStart,
            (dirty, Some(last_shown.saturating_add(1))),
            (fonts, art),
        )
    }

    /// Lays out the whole document again, for `reason`, and records its slots and checkpoints.
    fn run_full_layout(
        &mut self,
        reason: ReflowReason,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        let mut pass_loop = PassLoop::new();
        let mut earlier = EarlierPass::default();
        let has_bookmark_refs = self.doc_flags.bookmark_refs;
        let (
            effective,
            final_pass,
            slots,
            checkpoints,
            recorded_notes,
            line_counts,
            (checkpoint_disabled, kept_earlier),
        ) = loop {
            let shown = earlier.clone();
            let (effective, earlier_done, mut recorded) =
                self.with_layout((fonts, art), earlier, |parsed, _, _, _, layout| {
                    layout.run_recording(&parsed.body, has_bookmark_refs)
                });
            match pass_loop.advance(
                &self.parsed.body,
                &self.parsed.sections,
                earlier_done,
                &mut recorded.pass,
            ) {
                PassDecision::Continue(next) => {
                    earlier = *next;
                }
                PassDecision::Done => {
                    let single_pass = pass_loop.pass_number() == 1;
                    break (
                        effective,
                        recorded.pass,
                        recorded.slots,
                        recorded.checkpoints,
                        recorded.recorded_notes,
                        (recorded.body_line_count, recorded.ended_line_count),
                        (
                            recorded.checkpoint_disabled,
                            (!single_pass).then_some(shown),
                        ),
                    );
                }
            }
        };
        let font_choice = FontChoice::of(&effective, &self.profile);

        let (upright, turned) = turned_apart(final_pass.lines);
        let turned_empty = turned.is_empty();
        let story_paragraphs = text_addresses::story_paragraphs(
            &self.parsed.body.blocks,
            &self.parsed.sections,
            (&self.parsed.notes, &self.parsed.endnotes),
        );
        let text_map = TextMap::new(
            story_paragraphs,
            crate::layout::break_texts(&self.parsed.quirks),
            &upright,
            turned,
        );
        let drawn_pages = font_choice
            .draw_symbol_stand_ins(final_pass.list)
            .into_pages();
        let total_pages = drawn_pages.len();
        self.pages = drawn_pages;
        self.stamps = PageStamp::of_pages(0..total_pages, total_pages);
        self.text_map = text_map;
        self.fonts = effective;
        let mut slots = slots;
        if !turned_empty {
            for slot in slots.iter_mut().flatten() {
                slot.fast_bailout.get_or_insert(FastPathBailout::TurnedText);
            }
        }
        self.slots = ShiftList::new(slots, Counter::BlocksVisited);
        self.checkpoints = ShiftList::new(checkpoints, Counter::CheckpointsInspected);
        self.recorded_notes = recorded_notes;
        (self.body_line_count, self.ended_line_count) = line_counts;
        self.checkpoint_disabled =
            checkpoint_disabled.with(CheckpointDisabled::TURNED_TEXT, !turned_empty);
        self.kept_earlier = kept_earlier;
        self.shown_styles = final_pass.styles;
        self.tail = TailReflow::default();
        self.deferred_fields_dirty = false;
        let dirty_pages = (0..total_pages)
            .map(|page| DirtyPage { page, strip: None })
            .collect();
        IncrementalEditUpdate {
            dirty_pages,
            fast_path: false,
            reflowed_pages: total_pages,
            converged_early: false,
            deferred_fields_dirty: false,
            total_pages,
            laid_out_blocks: 0..self.parsed.body.blocks.len(),
            fast_path_bailout: None,
            reflow_reason: Some(reason),
            converged_after_pages: None,
        }
    }

    fn with_layout<R>(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
        earlier: EarlierPass,
        run: impl FnOnce(
            &ParsedDocx,
            &ShiftList<PageCheckpoint>,
            &RecordedNotes,
            &FontChoice<'_>,
            Layout<'_>,
        ) -> R,
    ) -> (FontDb, EarlierPass, R) {
        let effective = self.effective_fonts(fonts);
        let font_choice = FontChoice::of(&effective, &self.profile);
        let html_divs = HtmlDivs::from_cache(
            &self.package,
            self.parsed.web_part.clone(),
            (&self.parsed.paragraph_ids, self.parsed.reader),
            self.html_divs_cache.take(),
        );
        let context = self.build_context(&html_divs, art, earlier);
        let stories = context.for_stories();
        let shaper_settings = self.shaper_settings();
        let shaper = Shaper::new(
            &font_choice,
            &self.parsed.theme,
            &self.parsed.table,
            &shaper_settings,
        );
        let layout = Layout::new((&context, &stories), &self.parsed.sections, shaper);
        let result = run(
            &self.parsed,
            &self.checkpoints,
            &self.recorded_notes,
            &font_choice,
            layout,
        );
        let earlier_done = context.earlier;
        self.html_divs_cache = html_divs.into_cache();
        (effective, earlier_done, result)
    }

    fn build_context<'a>(
        &'a self,
        html_divs: &'a HtmlDivs<'a>,
        art: &'a ArtPictures,
        earlier: EarlierPass,
    ) -> Context<'a> {
        let parsed = &self.parsed;
        Context {
            main: &parsed.main,
            styles: &parsed.styles,
            settings: &parsed.settings,
            html_divs,
            numbering: Rc::clone(&parsed.numbering),
            notes: Rc::clone(&parsed.notes),
            endnotes: Rc::clone(&parsed.endnotes),
            comments: Rc::clone(&parsed.comments),
            device: parsed.device,
            quirks: parsed.quirks,
            now: parsed.now,
            file_name: parsed.file_name.as_deref(),
            properties: std::sync::Arc::clone(&parsed.properties),
            zone_minutes: parsed.zone_minutes,
            screen: parsed.screen,
            earlier,
            balloon_label: parsed.balloon_label,
            art,
            markup_mode: parsed.reader.effective_markup_mode(),
            authors: &parsed.authors,
            proofing_languages: parsed.proofing_languages.as_deref(),
            hyphenation_patterns: &parsed.hyphenation_patterns,
        }
    }

    fn shaper_settings(&self) -> ShaperSettings {
        ShaperSettings::of(
            &self.parsed.settings,
            &self.parsed.quirks,
            self.parsed.device.dot_size(),
        )
        .with_sea_line_break(self.profile.sea_line_break())
        .with_template_run_defaults(self.parsed.styles.template_run_defaults())
    }
}

/// The paragraphs of the body's `blocks` from the place `from` to the place `to`: those of the
/// blocks between, also those in the cells of their tables, and those of the rows between the
/// places of a table that holds either place.
fn paragraphs_between(blocks: &[Block], from: FlowPlace, to: FlowPlace) -> Vec<&Paragraph> {
    let mut out = Vec::new();
    let span = blocks.iter().enumerate().take(to.block.saturating_add(1));
    for (index, block) in span.skip(from.block) {
        let first = if index == from.block { from.row } else { None };
        let end = if index == to.block {
            to.row.unwrap_or(0)
        } else {
            usize::MAX
        };
        match block {
            Block::Paragraph(paragraph) => {
                if first.is_none() && end > 0 {
                    out.push(paragraph);
                }
            }
            Block::Table(table) => {
                let rows = table.rows.iter().enumerate();
                for (_, row) in rows.filter(|(at, _)| first.unwrap_or(0) <= *at && *at < end) {
                    for cell in &row.cells {
                        out.extend(all_paragraphs(&cell.blocks));
                    }
                }
            }
        }
    }
    out
}

fn read_rel_target_lens(package: &Package, main: &str) -> Result<HashMap<String, usize>, Error> {
    let mut warnings = Warnings::new();
    let relationships = parts::relationships(package, main, &mut warnings)?;
    let mut lens = HashMap::new();
    for rel in relationships {
        if rel.external {
            lens.entry(rel.id.clone())
                .or_insert_with(|| crate::buffers::address_characters(&rel.target));
        }
    }
    Ok(lens)
}

fn compute_buffer_fills(
    blocks: &mut [Block],
    settings: crate::reader::settings::ReaderSettings,
    rel_target_lens: &HashMap<String, usize>,
) -> Vec<usize> {
    let target = |id: &str| rel_target_len(rel_target_lens, id);
    let counting = crate::buffers::Counting {
        settings,
        target: &target,
    };
    crate::buffers::mark_with_fills(blocks, &counting)
}

/// The characters of the target of relationship `id` of the body's part, by `rel_target_lens`:
/// none for an ID that the part does not have.
fn rel_target_len(rel_target_lens: &HashMap<String, usize>, id: &str) -> usize {
    rel_target_lens.get(id).copied().unwrap_or(0)
}

impl DocFeatureFlags {
    /// The flags of the document `parsed` whose body holds the blocks of `parts`, in order.
    fn of(parsed: &ParsedDocx, parts: &[&[Block]]) -> Self {
        let blocks = || parts.iter().flat_map(|part| part.iter());
        let page_count = |c: &Content| matches!(c, Content::PageCount);
        Self {
            page_fields: PageFields {
                deferred: body_or_stories_any_content(parsed, parts, &|c| {
                    matches!(c, Content::PageRef(_))
                }) || body_or_notes_any_content(parsed, parts, &page_count),
                count_in_headers_or_footers: headers_or_footers_any_content(parsed, &page_count)
                    || header_and_footer_blocks(parsed)
                        .any(|blocks| blocks.iter().any(crate::buffers::block_has_text_boxes)),
            },
            bookmark_refs: body_or_stories_any_content(parsed, parts, &|c| {
                matches!(c, Content::PageRef(_) | Content::NumberRef(_))
            }),
            text_boxes: blocks().any(crate::buffers::block_has_text_boxes),
        }
    }

    /// Whether `blocks` hold something that a flag reads, so that a change of them may change
    /// the flags.
    fn read_in(blocks: &[Block]) -> bool {
        blocks.iter().any(crate::buffers::block_has_text_boxes)
            || blocks_any_content(blocks, &|c| {
                matches!(
                    c,
                    Content::PageCount | Content::PageRef(_) | Content::NumberRef(_)
                )
            })
    }
}

/// Whether a content of the blocks of the body's `parts` or of the stories of `parsed` answers
/// `pred`.
fn body_or_stories_any_content(
    parsed: &ParsedDocx,
    parts: &[&[Block]],
    pred: &impl Fn(&Content) -> bool,
) -> bool {
    body_or_notes_any_content(parsed, parts, pred) || headers_or_footers_any_content(parsed, pred)
}

/// Whether a content of the blocks of the body's `parts` or of a footnote or an endnote of
/// `parsed` answers `pred`.
fn body_or_notes_any_content(
    parsed: &ParsedDocx,
    parts: &[&[Block]],
    pred: &impl Fn(&Content) -> bool,
) -> bool {
    parts.iter().any(|blocks| blocks_any_content(blocks, pred))
        || parsed
            .notes
            .by_id
            .values()
            .chain(parsed.endnotes.by_id.values())
            .any(|blocks| blocks_any_content(blocks, pred))
}

/// The blocks of each header and each footer of each section of `parsed`.
fn header_and_footer_blocks(parsed: &ParsedDocx) -> impl Iterator<Item = &[Block]> {
    (0..parsed.sections.count())
        .filter_map(|index| parsed.sections.get(index))
        .flat_map(|section| {
            [
                section.headers.default.as_ref(),
                section.headers.first.as_ref(),
                section.headers.even.as_ref(),
                section.footers.default.as_ref(),
                section.footers.first.as_ref(),
                section.footers.even.as_ref(),
            ]
        })
        .flatten()
        .map(|story| &*story.blocks)
}

/// Whether a content of a header or a footer of `parsed` answers `pred`.
fn headers_or_footers_any_content(parsed: &ParsedDocx, pred: &impl Fn(&Content) -> bool) -> bool {
    header_and_footer_blocks(parsed).any(|blocks| blocks_any_content(blocks, pred))
}

fn blocks_any_content(blocks: &[Block], pred: &impl Fn(&Content) -> bool) -> bool {
    blocks.iter().any(|block| match block {
        Block::Paragraph(p) => p.runs.iter().any(|r| r.content.iter().any(pred)),
        Block::Table(t) => t.rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|cell| blocks_any_content(&cell.blocks, pred))
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blank::BlankDocument;
    use crate::buffers;
    use f_office_opc::write_new_package;

    mod projection;
    mod table_rows;
    mod tail;
    mod walk;

    /// The text of paragraph `index` of the documents of [`make_multi_page_docx`].
    fn multi_page_text(index: usize) -> String {
        format!(
            "Paragraph {index:03}: The quick brown fox jumps over the lazy dog across page boundaries."
        )
    }

    /// The markup of each of the `count` paragraphs of a body of [`multi_page_text`] each.
    fn multi_page_body(count: usize) -> Vec<String> {
        (0..count)
            .map(|index| {
                format!(
                    "<w:p><w:r><w:t>{}</w:t></w:r></w:p>",
                    multi_page_text(index)
                )
            })
            .collect()
    }

    fn make_multi_page_docx(paragraph_count: usize) -> Vec<u8> {
        docx_of_body(&multi_page_body(paragraph_count).concat())
    }

    /// The markup of `paragraph` with `text` typed at the start of the text of its first text
    /// element, which then keeps its spaces.
    fn typed(paragraph: &str, text: &str) -> String {
        let (start, _) = paragraph
            .match_indices("<w:t")
            .find(|(at, _)| matches!(paragraph.as_bytes().get(at + 4), Some(b'>' | b' ')))
            .expect("the paragraph has a text element");
        let end = paragraph[start..]
            .find('>')
            .map(|close| start + close + 1)
            .expect("the text element's start tag ends");
        format!(
            r#"{}<w:t xml:space="preserve">{text}{}"#,
            &paragraph[..start],
            &paragraph[end..]
        )
    }

    /// Types `text` at the start of body block `block` of the blocks `body`, a paragraph, gives
    /// the engine its new markup, and checks the engine's pages against a full layout of the
    /// edited document, whose styles part also holds `styles`; the engine's update.
    fn type_into(
        (body, styles): (&mut [String], &str),
        engine: &mut EditableLayoutEngine,
        (block, text): (usize, &str),
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        body[block] = typed(&body[block], text);
        let update = engine
            .update_paragraph(block, &body[block], (fonts, art))
            .unwrap();
        let edited = docx_of_body_and_styles(&body.concat(), styles);
        assert_matches_layout_of(engine, &edited, fonts, art);
        update
    }

    /// A document of the blank document's parts whose body holds `body` and a Letter section.
    fn docx_of_body(body: &str) -> Vec<u8> {
        docx_of_body_and_styles(body, "")
    }

    /// A document as [`docx_of_body`] makes it, whose styles part also holds `styles`.
    fn docx_of_body_and_styles(body: &str, styles: &str) -> Vec<u8> {
        docx_of_main(crate::testing::word_2013_document(body), styles)
    }

    /// A document of the blank document's parts whose main part is `xml` and whose styles part
    /// also holds `styles`.
    fn docx_of_main(xml: String, styles: &str) -> Vec<u8> {
        let mut parts = BlankDocument::default().parts().unwrap();
        if let Some(doc) = parts.iter_mut().find(|(n, _)| *n == "word/document.xml") {
            doc.1 = xml;
        }
        if let Some(part) = parts.iter_mut().find(|(n, _)| *n == "word/styles.xml") {
            part.1 = part
                .1
                .replace("</w:styles>", &format!("{styles}</w:styles>"));
        }
        let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
        write_new_package(&refs, &Limits::default()).unwrap()
    }

    fn test_fonts() -> FontDb {
        let mut db = FontDb::new();
        for dir in [
            "/usr/share/fonts/truetype/crosextra",
            "/usr/share/fonts/truetype/liberation",
            "/usr/share/fonts/truetype/dejavu",
        ] {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("ttf")
                        && let Ok(bytes) = std::fs::read(&path)
                    {
                        let _ = db.add_font(bytes);
                    }
                }
            }
        }
        db
    }

    fn assert_matches_layout_of(
        engine: &EditableLayoutEngine,
        full_bytes: &[u8],
        fonts: &FontDb,
        art: &ArtPictures,
    ) {
        let fresh = cold_layout_of(full_bytes, fonts, art);
        assert_eq!(engine.pages().len(), fresh.list.pages().len());
        assert_first_pages_match(engine, &fresh, engine.pages().len());
    }

    /// The layout of the document `full_bytes` from scratch.
    fn cold_layout_of(full_bytes: &[u8], fonts: &FontDb, art: &ArtPictures) -> crate::LaidOut {
        let pkg = Package::open(full_bytes, &Limits::default()).unwrap();
        crate::layout_lines(&pkg, (fonts, art), &Options::default())
            .unwrap()
            .value
    }

    /// Checks that the first `count` pages of `engine` and their text map lines equal those of
    /// `fresh`.
    fn assert_first_pages_match(
        engine: &EditableLayoutEngine,
        fresh: &crate::LaidOut,
        count: usize,
    ) {
        let pairs = engine.pages().iter().zip(fresh.list.pages()).take(count);
        for (p, (inc_page, fresh_page)) in pairs.enumerate() {
            assert_eq!(
                inc_page.items(),
                fresh_page.items(),
                "page {p} items differ"
            );
            let (ours, theirs) = (engine.text_map().page(p), fresh.text_map.page(p));
            if ours != theirs {
                let (a, b) = (format!("{ours:?}"), format!("{theirs:?}"));
                let at = a
                    .bytes()
                    .zip(b.bytes())
                    .position(|(x, y)| x != y)
                    .unwrap_or(0);
                panic!(
                    "page {p} text_map differs at byte {at}: ...{} against ...{}",
                    a.get(at.saturating_sub(200)..(at + 120).min(a.len()))
                        .unwrap_or(""),
                    b.get(at.saturating_sub(200)..(at + 120).min(b.len()))
                        .unwrap_or("")
                );
            }
        }
    }

    /// The lookup names the family whose face draws each asked family: a stand-in of the caller's
    /// fonts for a family that they lack, such as Liberation Sans for Arial, and nothing for a
    /// family that no face draws.
    #[test]
    fn drawing_family_names_the_stand_in_of_a_missing_family() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let bytes = make_multi_page_docx(1);
        let engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        let has = |family: &str| {
            fonts
                .query(&FamilyName::new(family), false, false)
                .is_some()
        };
        for (asked, stand_in) in [("Arial", "Liberation Sans"), ("Calibri", "Carlito")] {
            if has(stand_in) && !has(asked) {
                assert_eq!(
                    engine.drawing_family(asked).as_deref(),
                    Some(stand_in),
                    "{asked}"
                );
            }
        }
        assert_eq!(engine.drawing_family("No Such Family F-Office"), None);
    }

    /// The lookup of a stand-in names the Compatifont family that draws a family in its place
    /// also while the fonts hold no face of it, and the family that draws a family by F-Office's
    /// drawing rule leads to its own stand-in; a family that no Compatifont family draws has
    /// none.
    #[test]
    fn stand_in_family_names_the_compatifont_family_before_its_face_loads() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let bytes = make_multi_page_docx(1);
        let engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        for (asked, stand_in) in [
            ("Times New Roman", "Tinos CF"),
            ("Arial", "Arimo CF"),
            ("Helvetica", "Arimo CF"),
        ] {
            assert!(
                fonts
                    .query(&FamilyName::new(stand_in), false, false)
                    .is_none(),
                "the test fonts hold {stand_in}"
            );
            assert_eq!(
                engine.stand_in_family(asked).as_deref(),
                Some(stand_in),
                "{asked}"
            );
        }
        assert_eq!(engine.stand_in_family("No Such Family F-Office"), None);
    }

    #[test]
    fn fast_path_edit_matches_full_layout_exactly() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let mut body = multi_page_body(80);
        let bytes = docx_of_body(&body.concat());
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        assert!(engine.pages().len() >= 2, "expected multi-page document");

        // Edit a paragraph in the middle of the document without changing its line count.
        let update = type_into((&mut body, ""), &mut engine, (25, "X"), (&fonts, &art));

        assert!(update.fast_path, "same-height edit must hit fast path");
        assert_eq!(update.reflowed_pages, 0);
        assert_eq!(update.dirty_pages.len(), 1);
        assert!(update.dirty_pages[0].strip.is_some());
    }

    #[test]
    fn reflow_path_converges_early_and_matches_full_layout() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        // ~10 pages so editing page 2 can converge well before the last page.
        let mut body = multi_page_body(320);
        let bytes = docx_of_body(&body.concat());
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        let initial_pages = engine.pages().len();
        assert!(
            initial_pages >= 6,
            "expected >= 6 pages, got {initial_pages}"
        );

        // Expand a paragraph on page 1 so it wraps to extra lines and triggers reflow.
        let long_addition = " Extra text that definitely wraps onto several additional lines to force a genuine paragraph height increase and trigger checkpoint reflow.";
        let update = type_into(
            (&mut body, ""),
            &mut engine,
            (45, long_addition),
            (&fonts, &art),
        );

        assert!(!update.fast_path, "height-changing edit must reflow");
        assert!(update.reflowed_pages > 0);
    }

    /// Whether each run of each body block starts a text buffer.
    fn buffer_starts(engine: &EditableLayoutEngine) -> Vec<Vec<bool>> {
        engine
            .parsed
            .body
            .blocks
            .iter()
            .map(buffers::starts)
            .collect()
    }

    /// An edit that changes the characters before a later paragraph moves the run that starts a
    /// text buffer in it, as a full parse of the edited document marks it: a split adds a
    /// paragraph mark, a merge takes it away, and typing adds the typed characters.
    #[test]
    fn edits_mark_the_runs_that_start_a_text_buffer_as_a_full_parse() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
        // Thirty runs of 20 characters: with a first paragraph of 7 characters, the buffer
        // holds exactly 512 characters after the 25th run, so one more character before them
        // moves the start of the next buffer one run earlier.
        let runs: String = (0..30)
            .map(|_| r#"<w:r><w:t xml:space="preserve">word word word word </w:t></w:r>"#)
            .collect();
        let long = format!("<w:p>{runs}</w:p>");
        let body = |first: &[String]| format!("{}{long}", first.concat());
        let bytes = docx_of_body(&body(&[paragraph("Opening")]));
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        let fresh_starts = |first: &[String]| {
            let bytes = docx_of_body(&body(first));
            let fresh =
                EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                    .unwrap();
            (bytes, buffer_starts(&fresh))
        };
        let start_of =
            |starts: &[Vec<bool>]| starts.last().and_then(|runs| runs.iter().position(|&s| s));
        assert_eq!(start_of(&buffer_starts(&engine)), Some(25));

        let split = [paragraph("Ope"), paragraph("ning")];
        engine
            .splice_body_paragraphs(0, 1, &split, (&fonts, &art))
            .unwrap();
        let (split_bytes, split_starts) = fresh_starts(&split);
        assert_eq!(start_of(&split_starts), Some(24));
        assert_eq!(buffer_starts(&engine), split_starts, "after a split");
        assert_matches_layout_of(&engine, &split_bytes, &fonts, &art);

        let merged = [paragraph("Opening")];
        engine
            .splice_body_paragraphs(0, 2, &merged, (&fonts, &art))
            .unwrap();
        let (merged_bytes, merged_starts) = fresh_starts(&merged);
        assert_eq!(buffer_starts(&engine), merged_starts, "after a merge");
        assert_matches_layout_of(&engine, &merged_bytes, &fonts, &art);

        let typed = [paragraph("Opening and forty more characters of text")];
        engine
            .update_paragraph(0, &typed[0], (&fonts, &art))
            .unwrap();
        let (typed_bytes, typed_starts) = fresh_starts(&typed);
        assert_ne!(start_of(&typed_starts), Some(25));
        assert_eq!(buffer_starts(&engine), typed_starts, "after typing");
        assert_matches_layout_of(&engine, &typed_bytes, &fonts, &art);
    }

    /// A document of the blank document's parts with a part of the notes `notes` (ID and text)
    /// of the kind `kind` (`footnote` or `endnote`), whose body holds `body` and a Letter
    /// section.
    fn docx_with_notes(body: &str, kind: &str, notes: &[(u32, &str)]) -> Vec<u8> {
        use std::fmt::Write;
        let package = Package::open(&docx_of_body(body), &Limits::default()).unwrap();
        let mut part = format!(
            concat!(
                r#"<w:{kind}s xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
                r#"<w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}>"#,
                r#"<w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}>"#,
            ),
            kind = kind
        );
        for (id, text) in notes {
            let _ = write!(
                part,
                r#"<w:{kind} w:id="{id}"><w:p><w:r><w:{kind}Ref/></w:r><w:r><w:t xml:space="preserve"> {text}</w:t></w:r></w:p></w:{kind}>"#
            );
        }
        let _ = write!(part, "</w:{kind}s>");
        let mut parts: Vec<(String, Vec<u8>)> = package
            .part_names()
            .map(|name| (name.to_owned(), package.read_part(name).unwrap().unwrap()))
            .collect();
        for (name, bytes) in &mut parts {
            let text = String::from_utf8(std::mem::take(bytes)).unwrap();
            *bytes = match name.as_str() {
                "[Content_Types].xml" => text.replace(
                    "</Types>",
                    &format!(r#"<Override PartName="/word/{kind}s.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}s+xml"/></Types>"#),
                ),
                "word/_rels/document.xml.rels" => text.replace(
                    "</Relationships>",
                    &format!(r#"<Relationship Id="rIdNotes" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}s" Target="{kind}s.xml"/></Relationships>"#),
                ),
                _ => text,
            }
            .into_bytes();
        }
        parts.push((format!("word/{kind}s.xml"), part.into_bytes()));
        let refs: Vec<(&str, &[u8])> = parts
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        write_new_package(&refs, &Limits::default()).unwrap()
    }

    /// A reflow that resumes at the top of the page that a section starts on lays the page out
    /// as a full layout does: the first paragraph of the section takes only the part of its
    /// space before beyond the space after of the last paragraph of the section before, and the
    /// footnotes go on numbering from those of the pages before.
    #[test]
    fn reflow_from_a_section_start_matches_full_layout() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let note = |id: u32| {
            format!(
                r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#
            )
        };
        let last = format!("<w:p><w:r><w:t>Next</w:t></w:r>{}</w:p>", note(2));
        let body = format!(
            concat!(
                "<w:p><w:r><w:t>First</w:t></w:r>{first_note}</w:p>",
                r#"<w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/><w:pgSz w:w="12240" w:h="15840"/>"#,
                r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
                "</w:sectPr></w:pPr><w:r><w:t>End</w:t></w:r></w:p>",
                r#"<w:p><w:pPr><w:spacing w:before="240"/></w:pPr><w:r><w:t>Head</w:t></w:r></w:p>"#,
                "{last}",
            ),
            first_note = note(1),
            last = last,
        );
        let bytes = docx_with_notes(&body, "footnote", &[(1, "one"), (2, "two")]);
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        assert_matches_layout_of(&engine, &bytes, &fonts, &art);
        assert_eq!(engine.pages().len(), 2);

        let update = engine.update_paragraph(3, &last, (&fonts, &art)).unwrap();
        assert!(
            update.fast_path,
            "same-height footnote edit must hit the fast path"
        );
        assert_matches_layout_of(&engine, &bytes, &fonts, &art);

        // A height-changing edit on the same footnote paragraph must resume from the section
        // start checkpoint and match a full cold layout.
        let taller = format!(
            "<w:p><w:r><w:t>{}</w:t></w:r>{}</w:p>",
            "Next words that wrap onto more lines. ".repeat(10),
            note(2)
        );
        let reflow_update = engine.update_paragraph(3, &taller, (&fonts, &art)).unwrap();
        assert!(
            !reflow_update.fast_path && reflow_update.reflowed_pages < reflow_update.total_pages,
            "height-changing update must resume from the page's checkpoint: {reflow_update:?}"
        );
        let taller_body = body.replace(&last, &taller);
        let taller_bytes = docx_with_notes(&taller_body, "footnote", &[(1, "one"), (2, "two")]);
        assert_matches_layout_of(&engine, &taller_bytes, &fonts, &art);
    }

    /// The body of a document of two sections, whose first section ends with a paragraph of
    /// properties `properties` and runs `runs`.
    fn section_end_body(properties: &str, runs: &str) -> String {
        format!(
            concat!(
                "<w:p><w:r><w:t>Alpha</w:t></w:r></w:p>",
                "<w:p><w:pPr>{properties}",
                r#"<w:sectPr><w:type w:val="nextPage"/><w:pgSz w:w="12240" w:h="15840"/>"#,
                r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
                "</w:sectPr></w:pPr>{runs}</w:p>",
                "<w:p><w:r><w:t>Next</w:t></w:r></w:p>",
            ),
            properties = properties,
            runs = runs,
        )
    }

    /// The second paragraph of `body`.
    fn second_paragraph(body: &str) -> &str {
        let from = body.find("</w:p>").unwrap() + "</w:p>".len();
        let rest = &body[from..];
        &rest[..rest.find("</w:p>").unwrap() + "</w:p>".len()]
    }

    /// Updates the second paragraph of `before`, the body of a document, to that of `after`,
    /// and checks that the engine's layout equals that of a full layout before and after.
    fn assert_section_end_update(before: &str, after: &str, total_pages: usize) {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let bytes = docx_of_body(before);
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        assert_matches_layout_of(&engine, &bytes, &fonts, &art);
        let update = engine
            .update_paragraph(1, second_paragraph(after), (&fonts, &art))
            .unwrap();
        assert!(
            !update.fast_path && update.total_pages == total_pages,
            "the update must lay out {total_pages} pages: {update:?}"
        );
        assert_matches_layout_of(&engine, &docx_of_body(after), &fonts, &art);
    }

    /// A reflow that converges after a page on which no paragraph starts, here a page that holds
    /// only the end of a paragraph after its page break, drops the pages that the edit removed,
    /// as the checkpoint of each page stays at the page's index.
    #[test]
    fn reflow_converges_after_a_page_on_which_no_paragraph_starts() {
        assert_section_end_update(
            &section_end_body("", r#"<w:r><w:br w:type="page"/><w:t>End</w:t></w:r>"#),
            &section_end_body("", "<w:r><w:t>End</w:t></w:r>"),
            2,
        );
    }

    /// A paragraph that an edit leaves empty at the end of a section, before a section that
    /// starts on a new page, takes no page break before it, as in a full layout, so that it gets
    /// no page of its own.
    #[test]
    fn emptied_last_paragraph_of_a_section_takes_no_page_break_before() {
        let breaks = "<w:pageBreakBefore/>";
        assert_section_end_update(
            &section_end_body(breaks, "<w:r><w:t>End</w:t></w:r>"),
            &section_end_body(breaks, ""),
            2,
        );
    }

    /// A reflow that resumes on a page of a section of another page size or orientation than the
    /// first section places its text on the printer's dots of that page, as a full layout does.
    #[test]
    fn reflow_on_a_landscape_section_uses_its_page_device() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let body = |edited: &str| {
            format!(
                concat!(
                    r#"<w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/><w:pgSz w:w="12240" w:h="15840"/>"#,
                    r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
                    "</w:sectPr></w:pPr><w:r><w:t>Portrait</w:t></w:r></w:p>",
                    "<w:p><w:r><w:t>Landscape</w:t></w:r></w:p>",
                    "{edited}",
                ),
                edited = edited,
            )
        };
        let landscape = |body: &str| {
            let package = Package::open(&docx_of_body(body), &Limits::default()).unwrap();
            let mut parts: Vec<(String, Vec<u8>)> = package
                .part_names()
                .map(|name| (name.to_owned(), package.read_part(name).unwrap().unwrap()))
                .collect();
            for (name, bytes) in &mut parts {
                if name == "word/document.xml" {
                    let text = String::from_utf8(std::mem::take(bytes)).unwrap();
                    let last = text.rfind(r#"<w:pgSz w:w="12240" w:h="15840"/>"#).unwrap();
                    *bytes = format!(
                        r#"{}<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>{}"#,
                        &text[..last],
                        &text[last + r#"<w:pgSz w:w="12240" w:h="15840"/>"#.len()..]
                    )
                    .into_bytes();
                }
            }
            let refs: Vec<(&str, &[u8])> = parts
                .iter()
                .map(|(n, d)| (n.as_str(), d.as_slice()))
                .collect();
            write_new_package(&refs, &Limits::default()).unwrap()
        };
        let short = "<w:p><w:r><w:t>Edited</w:t></w:r></w:p>".to_owned();
        let long = format!(
            "<w:p><w:r><w:t>{}</w:t></w:r></w:p>",
            "Edited words that wrap onto more lines. ".repeat(12)
        );
        let bytes = landscape(&body(&short));
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        assert_matches_layout_of(&engine, &bytes, &fonts, &art);

        let update = engine.update_paragraph(2, &long, (&fonts, &art)).unwrap();
        assert!(
            !update.fast_path && update.reflowed_pages < update.total_pages,
            "the update must resume from the page's checkpoint: {update:?}"
        );
        assert_matches_layout_of(&engine, &landscape(&body(&long)), &fonts, &art);
    }

    #[test]
    fn recording_pass_matches_full_layout_for_continued_floating_tables() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let float_tbl = |cell_text: &str| {
            format!(
                concat!(
                    r#"<w:tbl>"#,
                    r#"<w:tblPr>"#,
                    r#"<w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="0"/>"#,
                    r#"<w:tblW w:w="4000" w:type="dxa"/>"#,
                    r#"</w:tblPr>"#,
                    r#"<w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>"#,
                    r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>"#,
                    r#"<w:p><w:r><w:t>{cell_text}</w:t></w:r></w:p></w:tc></w:tr>"#,
                    r#"</w:tbl>"#,
                ),
                cell_text = cell_text,
            )
        };
        let mut parts = BlankDocument::default().parts().unwrap();
        for (name, xml) in &mut parts {
            if *name == "word/document.xml" {
                *xml = format!(
                    concat!(
                        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
                        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
                        r#"<w:body>{t1}{t2}<w:p><w:r><w:t>After</w:t></w:r></w:p>"#,
                        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/>"#,
                        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
                        r#"</w:sectPr></w:body></w:document>"#,
                    ),
                    t1 = float_tbl("FirstFloatRow"),
                    t2 = float_tbl("SecondFloatRow"),
                );
            }
        }
        let slices: Vec<(&str, &[u8])> = parts
            .iter()
            .map(|(name, xml)| (*name, xml.as_bytes()))
            .collect();
        let bytes = write_new_package(&slices, &Limits::default()).unwrap();

        let engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        assert_matches_layout_of(&engine, &bytes, &fonts, &art);

        let body_paras = engine.text_map().story(crate::text_map::TextStory::Body);
        let all_text: String = engine
            .text_map()
            .page(0)
            .iter()
            .filter_map(|line| {
                let p = body_paras.get(line.paragraph)?;
                p.text.get(line.start as usize..line.end as usize)
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            all_text.contains("FirstFloatRow"),
            "first continued floating table row was dropped: {all_text:?}"
        );
        assert!(
            all_text.contains("SecondFloatRow"),
            "second continued floating table row missing: {all_text:?}"
        );
    }

    #[test]
    fn missing_font_families_and_relayout_with_fonts_update_drawing_family() {
        let mut parts = BlankDocument::default().parts().unwrap();
        let xml = concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
            r#"<w:body><w:p><w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/></w:rPr><w:t>Hello</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>"#,
        );
        if let Some(doc) = parts.iter_mut().find(|(n, _)| *n == "word/document.xml") {
            doc.1 = xml.to_owned();
        }
        let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
        let bytes = write_new_package(&refs, &Limits::default()).unwrap();

        let empty_fonts = FontDb::new();
        let art = ArtPictures::default();
        let mut engine = EditableLayoutEngine::open_bytes(
            &bytes,
            Options::default(),
            (&empty_fonts, &art),
            None,
        )
        .unwrap();
        let before = (
            engine.has_face_or_stand_in("Arial"),
            engine.missing_font_families().iter().any(|f| f == "Arial"),
            engine.drawing_family("Arial"),
        );
        let full_fonts = test_fonts();
        let update = engine.relayout_with_fonts((&full_fonts, &art)).unwrap();
        assert_eq!(
            (
                before,
                engine.has_face_or_stand_in("Arial"),
                engine.drawing_family("Arial").is_some(),
                update.dirty_pages.len(),
            ),
            ((false, true, None), true, true, 1)
        );
    }

    /// The decimal list of the blank document's numbering part.
    const DECIMAL_LIST: &str = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr>"#;

    /// The markup of three paragraphs of one short line each, with the paragraph properties
    /// `properties`.
    fn three_items(properties: &str) -> Vec<String> {
        (0..3)
            .map(|i| {
                format!("<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>Item {i}</w:t></w:r></w:p>")
            })
            .collect()
    }

    /// A reflow from a page's checkpoint counts the list items from the counters before the
    /// page, also when the page starts inside a run of paragraphs whose list items the layout
    /// counted together before it placed the first one.
    #[test]
    fn reflow_counts_list_items_from_the_counters_before_the_page() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let mut body = three_items(DECIMAL_LIST);
        let bytes = docx_of_body(&body.concat());
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        for text in ["X", "Y"] {
            type_into((&mut body, ""), &mut engine, (1, text), (&fonts, &art));
        }
    }

    /// An edit that keeps the height of a paragraph whose style puts it in a list gives the
    /// paragraph the label that its place in the list gives it.
    #[test]
    fn edit_of_a_list_item_of_its_style_keeps_its_label() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let style = format!(
            r#"<w:style w:type="paragraph" w:styleId="ListNumber"><w:name w:val="List Number"/><w:basedOn w:val="Normal"/><w:pPr>{DECIMAL_LIST}</w:pPr></w:style>"#
        );
        let mut body = three_items(r#"<w:pStyle w:val="ListNumber"/>"#);
        let bytes = docx_of_body_and_styles(&body.concat(), &style);
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        type_into((&mut body, &style), &mut engine, (2, "X"), (&fonts, &art));
    }

    #[test]
    fn fast_path_handles_lists_and_page_break_before_with_exact_parity() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let mut body = three_items(&format!("<w:pageBreakBefore/>{DECIMAL_LIST}"));
        let bytes = docx_of_body(&body.concat());
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        let update = type_into((&mut body, ""), &mut engine, (1, "Z"), (&fonts, &art));
        assert!(update.fast_path, "list edit must hit fast path: {update:?}");
    }

    #[test]
    fn fast_path_handles_paragraph_before_shaded_table_with_exact_parity() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let mut rows = String::new();
        for i in 0..12 {
            use std::fmt::Write;
            let _ = write!(
                rows,
                r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="EEEEEE"/></w:tcPr><w:p><w:r><w:t>Cell {i}</w:t></w:r></w:p></w:tc></w:tr>"#
            );
        }
        let mut body = vec![
            "<w:p><w:r><w:t>Before table</w:t></w:r></w:p>".to_owned(),
            format!(
                r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>{rows}</w:tbl>"#
            ),
            "<w:p><w:r><w:t>After table</w:t></w:r></w:p>".to_owned(),
        ];
        let bytes = docx_of_body(&body.concat());
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        let update = type_into((&mut body, ""), &mut engine, (0, "X "), (&fonts, &art));
        assert!(
            update.fast_path,
            "paragraph before table must hit fast path: {update:?}"
        );
    }

    #[test]
    fn fast_path_handles_leading_page_breaks_including_last_page_with_exact_parity() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let mut body = vec![
            "<w:p><w:r><w:t>Page one</w:t></w:r></w:p>".to_owned(),
            r#"<w:p><w:r><w:br w:type="page"/><w:t>Page two</w:t></w:r></w:p>"#.to_owned(),
            r#"<w:p><w:r><w:br w:type="page"/><w:t>Page three</w:t></w:r></w:p>"#.to_owned(),
        ];
        let bytes = docx_of_body(&body.concat());
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        for idx in [1, 2] {
            // Insert after the leading page break so the paragraph stays a leading-break paragraph.
            let update = type_into((&mut body, ""), &mut engine, (idx, "Q "), (&fonts, &art));
            assert!(
                update.fast_path,
                "leading page-break paragraph {idx} must hit fast path: {update:?}"
            );
        }
        // Inserting before the leading page break places text on the preceding page and must fall
        // back from the fast path while preserving exact parity.
        body[1] = body[1].replacen(
            "<w:br ",
            r#"<w:t xml:space="preserve">Before </w:t><w:br "#,
            1,
        );
        let update = engine
            .update_paragraph(1, &body[1], (&fonts, &art))
            .unwrap();
        assert!(
            !update.fast_path,
            "text inserted before leading page break must not hit fast path"
        );
        assert_matches_layout_of(&engine, &docx_of_body(&body.concat()), &fonts, &art);
    }

    #[test]
    fn fast_path_handles_footnotes_and_endnotes_across_pages_with_exact_parity() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        for kind in ["footnote", "endnote"] {
            let body = format!(
                concat!(
                    r#"<w:p><w:r><w:t>First</w:t></w:r><w:r><w:{kind}Reference w:id="1"/></w:r></w:p>"#,
                    r#"<w:p><w:r><w:br w:type="page"/><w:t>Second</w:t></w:r><w:r><w:{kind}Reference w:id="2"/></w:r></w:p>"#,
                    r#"<w:p><w:r><w:br w:type="page"/><w:t>Third</w:t></w:r><w:r><w:{kind}Reference w:id="3"/></w:r></w:p>"#,
                ),
                kind = kind,
            );
            let bytes = docx_with_notes(&body, kind, &[(1, "one"), (2, "two"), (3, "three")]);
            let mut engine =
                EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                    .unwrap();
            let edited_mid = format!(
                r#"<w:p><w:r><w:br w:type="page"/><w:t>Second edited</w:t></w:r><w:r><w:{kind}Reference w:id="2"/></w:r></w:p>"#
            );
            let upd_mid = engine
                .update_paragraph(1, &edited_mid, (&fonts, &art))
                .unwrap();
            assert!(upd_mid.fast_path, "{kind} mid edit must hit fast path");
            let edited_end = format!(
                r#"<w:p><w:r><w:br w:type="page"/><w:t>Third edited</w:t></w:r><w:r><w:{kind}Reference w:id="3"/></w:r></w:p>"#
            );
            let upd_end = engine
                .update_paragraph(2, &edited_end, (&fonts, &art))
                .unwrap();
            assert!(upd_end.fast_path, "{kind} end edit must hit fast path");
            let expected_body = format!(
                r#"<w:p><w:r><w:t>First</w:t></w:r><w:r><w:{kind}Reference w:id="1"/></w:r></w:p>{edited_mid}{edited_end}"#
            );
            let expected_bytes = docx_with_notes(
                &expected_body,
                kind,
                &[(1, "one"), (2, "two"), (3, "three")],
            );
            assert_matches_layout_of(&engine, &expected_bytes, &fonts, &art);
        }
    }

    /// A document of the blank document's parts whose body holds `body_xml` and a Letter section
    /// whose footer shows the word "page" and the field `field`, such as `PAGE` or `NUMPAGES`.
    fn docx_with_footer_field(body_xml: &str, field: &str) -> Vec<u8> {
        let mut parts = BlankDocument::default().parts().unwrap();
        let doc_xml = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
                r#"<w:body>{body_xml}<w:sectPr><w:footerReference w:type="default" r:id="rIdFtr"/>"#,
                r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
                r#"</w:sectPr></w:body></w:document>"#,
            ),
            body_xml = body_xml,
        );
        let footer_xml = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
                r#"<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
                r#"<w:p><w:r><w:t xml:space="preserve">page </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
                r#"<w:r><w:instrText> {field} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
                r#"<w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:ftr>"#,
            ),
            field = field,
        );
        for (name, xml) in &mut parts {
            match *name {
                "word/document.xml" => xml.clone_from(&doc_xml),
                "[Content_Types].xml" => {
                    *xml = xml.replace(
                        "</Types>",
                        r#"<Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#,
                    );
                }
                "word/_rels/document.xml.rels" => {
                    *xml = xml.replace(
                        "</Relationships>",
                        r#"<Relationship Id="rIdFtr" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#,
                    );
                }
                _ => {}
            }
        }
        parts.push(("word/footer1.xml", footer_xml));
        let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
        write_new_package(&refs, &Limits::default()).unwrap()
    }

    #[test]
    fn checkpoint_reflow_preserves_page_number_field_in_footer() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let mut body = String::new();
        for i in 0..40 {
            use std::fmt::Write;
            let _ = write!(
                body,
                "<w:p><w:r><w:t>Line {i}: repeated filler words to ensure two pages in this test document.</w:t></w:r></w:p>"
            );
        }
        let build = |body_xml: &str| docx_with_footer_field(body_xml, "PAGE");
        let bytes = build(&body);
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        assert!(engine.pages().len() >= 2);
        let xml =
            "<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>Updated on page two</w:t></w:r></w:p>";
        let update = engine.update_paragraph(39, xml, (&fonts, &art)).unwrap();
        assert!(!update.fast_path && update.reflowed_pages < update.total_pages);
        let expected_body = body.replace(
            "<w:p><w:r><w:t>Line 39: repeated filler words to ensure two pages in this test document.</w:t></w:r></w:p>",
            xml,
        );
        assert_matches_layout_of(&engine, &build(&expected_body), &fonts, &art);
    }
}
