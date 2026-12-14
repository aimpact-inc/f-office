//! Lock-free incremental dirty-paragraph layout engine for interactive editing.
//!
//! Caches the parsed DOCX model (`ParsedDocx`), per-paragraph placement slots, and per-page
//! checkpoints so single-paragraph edits whose height stays constant skip repagination and splice
//! only the dirty paragraph's items and `TextMap` lines in place, returning the dirty horizontal
//! strip for clipped `render_region` rasterization. Height-changing edits resume layout from the
//! affected page's checkpoint and stop as soon as a downstream page boundary converges.

use std::num::NonZeroUsize;
use std::rc::Rc;

use f_office_fonts::{FamilyName, FontDb};
use f_office_opc::{Limits, Package};
use f_office_paint::{DisplayList, Page};
use f_office_units::Length;

use crate::body::{Block, Content, Paragraph, ParagraphId};
use crate::font_choice::FontChoice;
use crate::layout::{
    Context, ConvergenceTarget, EarlierPass, Layout, PageCheckpoint, ParagraphSlot,
};
use crate::parts::{self, Reading};
use crate::pass_loop::{PassDecision, PassLoop};
use crate::text::{Shaper, ShaperSettings};
use crate::text_blocks::{Address, AddressStep};
use crate::text_map::{TextMap, turned_apart};
use crate::web_settings::{HtmlDivs, HtmlDivsCache};
use crate::{
    ArtPictures, Error, Fonts as _, Options, ParsedDocx, Warnings, profile, text_addresses,
};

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
    /// [`EditableLayoutEngine::flush_deferred_fields`].
    pub deferred_fields_dirty: bool,
    /// Total number of pages in the document after the update.
    pub total_pages: usize,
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
    slots: Vec<Option<ParagraphSlot>>,
    checkpoints: Vec<PageCheckpoint>,
    body_line_count: usize,
    checkpoint_safe: bool,
    deferred_fields_dirty: bool,
    has_page_count_fields: bool,
    html_divs_cache: HtmlDivsCache,
}

impl std::fmt::Debug for EditableLayoutEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditableLayoutEngine")
            .field("pages", &self.pages.len())
            .field("blocks", &self.parsed.body.blocks.len())
            .field("checkpoint_safe", &self.checkpoint_safe)
            .field("deferred_fields_dirty", &self.deferred_fields_dirty)
            .finish_non_exhaustive()
    }
}

impl EditableLayoutEngine {
    /// Opens `package`, parses it once, runs initial layout, and caches per-paragraph slots and
    /// per-page checkpoints for fast incremental edits.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] if the configuration, package, or XML fails to read.
    pub fn open(
        package: Package,
        options: Options,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Result<Self, Error> {
        let profile = options.profile().map_err(Error::Configuration)?;
        let parsed = ParsedDocx::parse(&package, &options, &profile)?;
        let has_page_count_fields = body_or_stories_have_page_count(&parsed);
        let mut engine = Self {
            package,
            options,
            profile,
            parsed,
            pages: Vec::new(),
            text_map: TextMap::default(),
            fonts: FontDb::default(),
            slots: Vec::new(),
            checkpoints: Vec::new(),
            body_line_count: 0,
            checkpoint_safe: false,
            deferred_fields_dirty: false,
            has_page_count_fields,
            html_divs_cache: None,
        };
        engine.run_full_layout((fonts, art));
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
    ) -> Result<Self, Error> {
        let package = Package::open(bytes, &Limits::default()).map_err(Error::Package)?;
        Self::open(package, options, (fonts, art))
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
            return Ok(self.run_full_layout((fonts, art)));
        };
        let Some(new_para) = self.parse_single_paragraph(para_xml, Some(keep_id))? else {
            return Ok(self.run_full_layout((fonts, art)));
        };
        let mut open_links = Vec::new();
        let marks = crate::text_links::RunMarks::of(&new_para, &mut open_links);
        let new_marks = (!marks.is_empty()).then_some(marks);
        self.text_map.upsert_paragraph_meta(
            keep_id,
            Address::top(AddressStep::Paragraph(
                NonZeroUsize::new(block_idx + 1).unwrap_or(NonZeroUsize::MIN),
            )),
            new_marks,
        );
        if let Some(slot_block) = self.parsed.body.blocks.get_mut(block_idx) {
            *slot_block = Block::Paragraph(new_para);
        }

        if let Some(update) = self.try_fast_update(block_idx, (fonts, art)) {
            return Ok(update);
        }
        Ok(self.reflow_dirty_range(block_idx, block_idx, 0, (fonts, art)))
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
        let old_len = self.parsed.body.blocks.len();
        let end = start_block.saturating_add(removed_count).min(old_len);
        if start_block > old_len {
            return Ok(self.run_full_layout((fonts, art)));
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
                return Ok(self.run_full_layout((fonts, art)));
            };
            parsed_new.push(Block::Paragraph(para));
        }
        let added = parsed_new.len();
        let removed = end - start_block;
        let block_delta =
            isize::try_from(added).unwrap_or(0) - isize::try_from(removed).unwrap_or(0);
        self.parsed.body.blocks.splice(start_block..end, parsed_new);
        if block_delta != 0 {
            self.parsed.sections.for_each_mut(|sec| {
                if sec.end >= end {
                    sec.end = sec.end.saturating_add_signed(block_delta);
                }
            });
        }
        let mut open_links = Vec::new();
        for (idx, block) in self.parsed.body.blocks.iter().enumerate().skip(start_block) {
            if let Block::Paragraph(para) = block {
                let marks = crate::text_links::RunMarks::of(para, &mut open_links);
                let opt_marks = (!marks.is_empty()).then_some(marks);
                self.text_map.upsert_paragraph_meta(
                    para.id,
                    Address::top(AddressStep::Paragraph(
                        NonZeroUsize::new(idx + 1).unwrap_or(NonZeroUsize::MIN),
                    )),
                    opt_marks,
                );
            }
        }
        let last_dirty = start_block.saturating_add(added.saturating_sub(1));
        Ok(self.reflow_dirty_range(start_block, last_dirty, block_delta, (fonts, art)))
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
        Ok(self.run_full_layout((fonts, art)))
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
        self.parsed = ParsedDocx::parse(&package, &self.options, &self.profile)?;
        self.package = package;
        self.has_page_count_fields = body_or_stories_have_page_count(&self.parsed);
        self.html_divs_cache = None;
        Ok(self.run_full_layout((fonts, art)))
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
        if !self.deferred_fields_dirty {
            return Ok(IncrementalEditUpdate {
                dirty_pages: Vec::new(),
                fast_path: true,
                reflowed_pages: 0,
                converged_early: false,
                deferred_fields_dirty: false,
                total_pages: self.pages.len(),
            });
        }
        Ok(self.run_full_layout((fonts, art)))
    }

    fn effective_fonts(&self, fonts: &FontDb) -> FontDb {
        self.parsed
            .embedded_fonts
            .as_ref()
            .map_or_else(|| fonts.clone(), |embedded| fonts.with_embedded(embedded))
    }

    fn parse_single_paragraph(
        &self,
        para_xml: &str,
        keep_id: Option<ParagraphId>,
    ) -> Result<Option<Paragraph>, Error> {
        let wrapped = format!(
            "<w:document xmlns:w=\"{}\" xmlns:r=\"{}\" xmlns:w14=\"{}\" xmlns:m=\"{}\"><w:body>{para_xml}</w:body></w:document>",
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
        let Some(p_node) = doc.child(body_node, crate::ns::W, "p") else {
            return Ok(None);
        };
        let blocks = parts::read_with(&doc, (&self.parsed.main, p_node), &mut reading, |r, n| {
            crate::body::read_paragraph(r, n)
        });
        if !blocks.before.is_empty() {
            return Ok(None);
        }
        match blocks.own {
            Block::Paragraph(mut para) => {
                if let Some(id) = keep_id {
                    para.id = id;
                }
                Ok(Some(para))
            }
            Block::Table(_) => Ok(None),
        }
    }

    fn try_fast_update(
        &mut self,
        block_idx: usize,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> Option<IncrementalEditUpdate> {
        let slot = self.slots.get(block_idx)?.as_ref()?.clone();
        if !slot.fast_eligible {
            return None;
        }
        let (effective, _, fast) = self.with_layout(
            (fonts, art),
            EarlierPass::default(),
            |parsed, ckpts, _, layout| {
                let ckpt = ckpts.get(slot.page)?;
                let Block::Paragraph(para) = parsed.body.blocks.get(block_idx)? else {
                    return None;
                };
                layout.try_fast_paragraph(para, &slot, ckpt)
            },
        );
        let fast = fast?;
        let font_choice = FontChoice::of(&effective, &self.profile);

        let page_ref = self.pages.get(slot.page)?;
        let (pw, ph, orient) = (page_ref.width(), page_ref.height(), page_ref.orientation());
        let drawn_items = font_choice
            .draw_symbol_stand_ins(DisplayList::new(vec![Page::new(
                pw, ph, orient, fast.items,
            )]))
            .into_pages()
            .pop()?
            .map_items(|items| items);
        let new_items = drawn_items.items().to_vec();
        let new_items_len = new_items.len();
        let old_items_len = slot.items_range.end.saturating_sub(slot.items_range.start);
        let items_delta =
            isize::try_from(new_items_len).ok()? - isize::try_from(old_items_len).ok()?;

        let new_lines_len = fast.lines.len();
        let old_lines_len = slot.lines_range.end.saturating_sub(slot.lines_range.start);
        let lines_delta =
            isize::try_from(new_lines_len).ok()? - isize::try_from(old_lines_len).ok()?;

        // Splice page items in place without cloning unrelated pages.
        let empty = Page::new(pw, ph, orient, Vec::new());
        if let Some(page_mut) = self.pages.get_mut(slot.page) {
            let owned = std::mem::replace(page_mut, empty);
            *page_mut = owned.map_items(|mut items| {
                let end = slot.items_range.end.min(items.len());
                let start = slot.items_range.start.min(end);
                items.splice(start..end, new_items);
                items
            });
        }
        // Splice TextMap lines in place.
        self.text_map
            .splice_lines(slot.lines_range.clone(), fast.lines);
        self.body_line_count = self.body_line_count.saturating_add_signed(lines_delta);
        self.fonts = effective;

        // Compute dirty vertical strip with 2pt pad for anti-aliased glyph overhangs.
        let pad = Length::from_points(2).unwrap_or(Length::ZERO);
        let strip_top = (slot.visual_top.min(fast.visual_top) - pad).max(Length::ZERO);
        let strip_bottom = (slot.visual_bottom.max(fast.visual_bottom) + pad).min(ph);

        // Update cached ranges on the edited slot and downstream slots/checkpoints.
        self.adjust_after_fast_splice(
            block_idx,
            &slot,
            (new_items_len, items_delta),
            (new_lines_len, lines_delta),
            (fast.visual_top, fast.visual_bottom),
        );

        Some(IncrementalEditUpdate {
            dirty_pages: vec![DirtyPage {
                page: slot.page,
                strip: Some((strip_top, strip_bottom)),
            }],
            fast_path: true,
            reflowed_pages: 0,
            converged_early: false,
            deferred_fields_dirty: self.deferred_fields_dirty,
            total_pages: self.pages.len(),
        })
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
        if let Some(Some(edited)) = self.slots.get_mut(block_idx) {
            edited.items_range =
                edited.items_range.start..(edited.items_range.start + new_items_len);
            edited.lines_range =
                edited.lines_range.start..(edited.lines_range.start + new_lines_len);
            edited.visual_top = visual_top;
            edited.visual_bottom = visual_bottom;
        }
        for slot in self.slots.iter_mut().skip(block_idx + 1).flatten() {
            if slot.page == page_idx && items_delta != 0 {
                slot.items_range = slot.items_range.start.saturating_add_signed(items_delta)
                    ..slot.items_range.end.saturating_add_signed(items_delta);
            }
            if lines_delta != 0 {
                slot.lines_range = slot.lines_range.start.saturating_add_signed(lines_delta)
                    ..slot.lines_range.end.saturating_add_signed(lines_delta);
            }
        }
        if lines_delta != 0 {
            for ckpt in self.checkpoints.iter_mut().skip(page_idx + 1) {
                ckpt.first_line_idx = ckpt.first_line_idx.saturating_add_signed(lines_delta);
            }
        }
    }

    fn reflow_dirty_range(
        &mut self,
        first_dirty_block: usize,
        last_dirty_block: usize,
        block_delta: isize,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        if !self.checkpoint_safe || self.checkpoints.is_empty() {
            return self.run_full_layout((fonts, art));
        }
        let Some(start_page) = self.choose_reflow_start_page(first_dirty_block) else {
            return self.run_full_layout((fonts, art));
        };
        let Some(ckpt) = self.checkpoints.get(start_page).cloned() else {
            return self.run_full_layout((fonts, art));
        };
        if !ckpt.resumable || ckpt.first_block_idx >= self.parsed.body.blocks.len() {
            return self.run_full_layout((fonts, art));
        }

        let old_total_pages = self.pages.len();
        let (
            effective,
            _,
            (
                drawn_pages,
                reflow_lines,
                reflow_slots,
                reflow_ckpts,
                converged_old_page,
                converged_block_idx,
                has_headers_or_footers,
            ),
        ) = self.with_layout(
            (fonts, art),
            EarlierPass::default(),
            |parsed, ckpts, font_choice, layout| {
                let convergence = ConvergenceTarget {
                    old_checkpoints: ckpts,
                    last_dirty_block,
                    block_delta,
                    start_page,
                    old_total_pages,
                };
                let reflow = layout.reflow_from_checkpoint(&parsed.body, &ckpt, convergence);
                let drawn_pages = font_choice
                    .draw_symbol_stand_ins(DisplayList::new(reflow.pages))
                    .into_pages();
                (
                    drawn_pages,
                    reflow.lines,
                    reflow.slots,
                    reflow.checkpoints,
                    reflow.converged_old_page,
                    reflow.converged_block_idx,
                    reflow.has_headers_or_footers,
                )
            },
        );
        let reflowed_pages = drawn_pages.len();
        let converged_early = converged_old_page.is_some();

        self.apply_reflow_result(
            start_page,
            &ckpt,
            block_delta,
            drawn_pages,
            reflow_lines,
            reflow_slots,
            reflow_ckpts,
            converged_old_page,
            converged_block_idx,
        );
        self.fonts = effective;

        let page_count_changed = self.pages.len() != old_total_pages;
        if page_count_changed && (has_headers_or_footers || self.has_page_count_fields) {
            self.deferred_fields_dirty = true;
        }
        let dirty_pages = (start_page..start_page + reflowed_pages)
            .map(|page| DirtyPage { page, strip: None })
            .collect();
        IncrementalEditUpdate {
            dirty_pages,
            fast_path: false,
            reflowed_pages,
            converged_early,
            deferred_fields_dirty: self.deferred_fields_dirty,
            total_pages: self.pages.len(),
        }
    }

    fn choose_reflow_start_page(&self, first_dirty_block: usize) -> Option<usize> {
        let mut page = self
            .slots
            .get(first_dirty_block)
            .and_then(|s| s.as_ref().map(|slot| slot.page))
            .or_else(|| {
                self.checkpoints
                    .iter()
                    .rposition(|c| c.first_block_idx <= first_dirty_block)
            })?;
        // Walk back one page if editing the very first block of a page (in case shrinking pulls it
        // back onto the preceding page!).
        if page > 0
            && self
                .checkpoints
                .get(page)
                .is_some_and(|c| c.first_block_idx == first_dirty_block)
        {
            page -= 1;
        }
        while page > 0 && !self.checkpoints.get(page).is_some_and(|c| c.resumable) {
            page -= 1;
        }
        Some(page)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "applies converged or full-tail reflow slices back into cached engine state"
    )]
    fn apply_reflow_result(
        &mut self,
        start_page: usize,
        start_ckpt: &PageCheckpoint,
        block_delta: isize,
        drawn_pages: Vec<Page>,
        new_lines: Vec<crate::PlacedLine>,
        touched_slots: Vec<(usize, Option<ParagraphSlot>)>,
        new_checkpoints: Vec<PageCheckpoint>,
        converged_old_page: Option<usize>,
        converged_block_idx: Option<usize>,
    ) {
        let reflowed_pages = drawn_pages.len();
        let new_lines_len = new_lines.len();
        let old_page_end = converged_old_page.unwrap_or(self.pages.len());
        let old_line_end = converged_old_page
            .and_then(|p| self.checkpoints.get(p).map(|c| c.first_line_idx))
            .unwrap_or(self.body_line_count);
        let old_lines_replaced = old_line_end.saturating_sub(start_ckpt.first_line_idx);
        let line_delta = isize::try_from(new_lines_len).unwrap_or(0)
            - isize::try_from(old_lines_replaced).unwrap_or(0);
        let page_delta = isize::try_from(start_page + reflowed_pages).unwrap_or(0)
            - isize::try_from(old_page_end).unwrap_or(0);

        self.pages.splice(start_page..old_page_end, drawn_pages);
        self.text_map
            .splice_lines(start_ckpt.first_line_idx..old_line_end, new_lines);
        self.body_line_count = self.body_line_count.saturating_add_signed(line_delta);
        let tail_line_start = start_ckpt.first_line_idx + new_lines_len;
        if page_delta != 0 {
            self.text_map.shift_pages_from(tail_line_start, page_delta);
        }

        self.splice_checkpoints(
            start_page,
            old_page_end,
            new_checkpoints,
            block_delta,
            line_delta,
        );
        self.rebuild_slots_after_reflow(
            start_ckpt.first_block_idx,
            touched_slots,
            converged_block_idx,
            (block_delta, page_delta, line_delta),
        );
    }

    fn splice_checkpoints(
        &mut self,
        start_page: usize,
        old_page_end: usize,
        new_checkpoints: Vec<PageCheckpoint>,
        block_delta: isize,
        line_delta: isize,
    ) {
        let mut tail_ckpts = if old_page_end < self.checkpoints.len() {
            self.checkpoints.split_off(old_page_end)
        } else {
            Vec::new()
        };
        self.checkpoints.truncate(start_page);
        self.checkpoints.extend(new_checkpoints);
        for ckpt in &mut tail_ckpts {
            ckpt.first_block_idx = ckpt.first_block_idx.saturating_add_signed(block_delta);
            ckpt.first_line_idx = ckpt.first_line_idx.saturating_add_signed(line_delta);
        }
        self.checkpoints.extend(tail_ckpts);
    }

    fn rebuild_slots_after_reflow(
        &mut self,
        prefix_blocks: usize,
        touched_slots: Vec<(usize, Option<ParagraphSlot>)>,
        converged_block_idx: Option<usize>,
        deltas: (isize, isize, isize),
    ) {
        let new_block_count = self.parsed.body.blocks.len();
        let mut next_slots: Vec<Option<ParagraphSlot>> = vec![None; new_block_count];
        for (idx, slot) in self.slots.iter().enumerate().take(prefix_blocks) {
            if let Some(target) = next_slots.get_mut(idx) {
                target.clone_from(slot);
            }
        }
        for (idx, slot) in touched_slots {
            if let Some(target) = next_slots.get_mut(idx) {
                *target = slot;
            }
        }
        if let Some(conv_block) = converged_block_idx {
            self.copy_shifted_tail_slots(&mut next_slots, conv_block, deltas);
        }
        self.slots = next_slots;
    }

    fn copy_shifted_tail_slots(
        &self,
        next_slots: &mut [Option<ParagraphSlot>],
        conv_block: usize,
        (block_delta, page_delta, line_delta): (isize, isize, isize),
    ) {
        for (new_idx, target) in next_slots.iter_mut().enumerate().skip(conv_block) {
            let old_idx = new_idx.saturating_add_signed(-block_delta);
            if let Some(Some(mut slot)) = self.slots.get(old_idx).cloned() {
                slot.block_idx = new_idx;
                slot.page = slot.page.saturating_add_signed(page_delta);
                slot.lines_range = slot.lines_range.start.saturating_add_signed(line_delta)
                    ..slot.lines_range.end.saturating_add_signed(line_delta);
                *target = Some(slot);
            }
        }
    }

    fn run_full_layout(&mut self, (fonts, art): (&FontDb, &ArtPictures)) -> IncrementalEditUpdate {
        let mut pass_loop = PassLoop::new();
        let mut earlier = EarlierPass::default();
        let (effective, final_pass, slots, checkpoints, body_line_count, checkpoint_safe) = loop {
            let (effective, earlier_done, mut recorded) =
                self.with_layout((fonts, art), earlier, |parsed, _, _, layout| {
                    layout.run_recording(&parsed.body)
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
                        recorded.body_line_count,
                        recorded.checkpoint_safe && single_pass,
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
        let text_map = TextMap::new(story_paragraphs, &upright, turned);
        let drawn_pages = font_choice
            .draw_symbol_stand_ins(final_pass.list)
            .into_pages();
        let total_pages = drawn_pages.len();
        self.pages = drawn_pages;
        self.text_map = text_map;
        self.fonts = effective;
        self.slots = slots;
        self.checkpoints = checkpoints;
        self.body_line_count = body_line_count;
        self.checkpoint_safe = checkpoint_safe && turned_empty;
        if !turned_empty {
            for slot in self.slots.iter_mut().flatten() {
                slot.fast_eligible = false;
            }
        }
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
        }
    }

    fn with_layout<R>(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
        earlier: EarlierPass,
        run: impl FnOnce(&ParsedDocx, &[PageCheckpoint], &FontChoice<'_>, Layout<'_>) -> R,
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
        let result = run(&self.parsed, &self.checkpoints, &font_choice, layout);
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

fn body_or_stories_have_page_count(parsed: &ParsedDocx) -> bool {
    if blocks_have_page_count(&parsed.body.blocks) {
        return true;
    }
    for i in 0..parsed.sections.count() {
        if let Some(sec) = parsed.sections.get(i) {
            for story in [
                sec.headers.default.as_ref(),
                sec.headers.first.as_ref(),
                sec.headers.even.as_ref(),
                sec.footers.default.as_ref(),
                sec.footers.first.as_ref(),
                sec.footers.even.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                if blocks_have_page_count(&story.blocks) {
                    return true;
                }
            }
        }
    }
    false
}

fn blocks_have_page_count(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Paragraph(p) => p.runs.iter().any(|r| {
            r.content
                .iter()
                .any(|c| matches!(c, Content::PageCount | Content::PageRef(_)))
        }),
        Block::Table(t) => t.rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|cell| blocks_have_page_count(&cell.blocks))
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blank::BlankDocument;
    use crate::editable::{DocPosition, EditableDoc, StoryId};
    use f_office_opc::write_new_package;

    fn make_multi_page_docx(paragraph_count: usize) -> Vec<u8> {
        use std::fmt::Write;
        let mut body = String::new();
        for i in 0..paragraph_count {
            let _ = write!(
                body,
                "<w:p><w:r><w:t>Paragraph {i:03}: The quick brown fox jumps over the lazy dog across page boundaries.</w:t></w:r></w:p>"
            );
        }
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
             <w:body>{body}<w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
             <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr>\
             </w:body></w:document>"
        );
        let mut parts = BlankDocument::default().parts().unwrap();
        if let Some(doc) = parts.iter_mut().find(|(n, _)| *n == "word/document.xml") {
            doc.1 = xml;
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

    fn assert_matches_full_layout(
        engine: &EditableLayoutEngine,
        doc: &EditableDoc,
        fonts: &FontDb,
        art: &ArtPictures,
    ) {
        let full_bytes = doc.to_docx_bytes().unwrap();
        let pkg = Package::open(&full_bytes, &Limits::default()).unwrap();
        let fresh = crate::layout_lines(&pkg, (fonts, art), &Options::default())
            .unwrap()
            .value;
        assert_eq!(engine.pages().len(), fresh.list.pages().len());
        for (p, (inc_page, fresh_page)) in engine.pages().iter().zip(fresh.list.pages()).enumerate()
        {
            assert_eq!(
                inc_page.items(),
                fresh_page.items(),
                "page {p} items differ"
            );
            assert_eq!(
                engine.text_map().page(p),
                fresh.text_map.page(p),
                "page {p} text_map differs"
            );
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
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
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

    #[test]
    fn fast_path_edit_matches_full_layout_exactly() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        let bytes = make_multi_page_docx(80);
        let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
        assert!(engine.pages().len() >= 2, "expected multi-page document");

        // Edit a paragraph in the middle of the document without changing its line count.
        let target_idx = 25;
        let node_id = doc.story(StoryId::Body).unwrap().blocks[target_idx].id();
        doc.insert_text(DocPosition::new(StoryId::Body, node_id, 0), "X", None)
            .unwrap();
        let para_xml = doc.serialize_paragraph_xml(StoryId::Body, node_id).unwrap();
        let update = engine
            .update_paragraph(target_idx, &para_xml, (&fonts, &art))
            .unwrap();

        assert!(update.fast_path, "same-height edit must hit fast path");
        assert_eq!(update.reflowed_pages, 0);
        assert_eq!(update.dirty_pages.len(), 1);
        assert!(update.dirty_pages[0].strip.is_some());
        assert_matches_full_layout(&engine, &doc, &fonts, &art);
    }

    #[test]
    fn reflow_path_converges_early_and_matches_full_layout() {
        let fonts = test_fonts();
        let art = ArtPictures::default();
        // ~10 pages so editing page 2 can converge well before the last page.
        let bytes = make_multi_page_docx(320);
        let mut doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
        let initial_pages = engine.pages().len();
        assert!(
            initial_pages >= 6,
            "expected >= 6 pages, got {initial_pages}"
        );

        // Expand a paragraph on page 1 so it wraps to extra lines and triggers reflow.
        let target_idx = 45;
        let node_id = doc.story(StoryId::Body).unwrap().blocks[target_idx].id();
        let long_addition = " Extra text that definitely wraps onto several additional lines to force a genuine paragraph height increase and trigger checkpoint reflow.";
        doc.insert_text(
            DocPosition::new(StoryId::Body, node_id, 0),
            long_addition,
            None,
        )
        .unwrap();
        let para_xml = doc.serialize_paragraph_xml(StoryId::Body, node_id).unwrap();
        let update = engine
            .update_paragraph(target_idx, &para_xml, (&fonts, &art))
            .unwrap();

        assert!(!update.fast_path, "height-changing edit must reflow");
        assert!(update.reflowed_pages > 0);
        assert_matches_full_layout(&engine, &doc, &fonts, &art);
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

        let doc = EditableDoc::from_docx_bytes(&bytes).unwrap();
        let engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art)).unwrap();
        assert_matches_full_layout(&engine, &doc, &fonts, &art);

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
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&empty_fonts, &art))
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
}
