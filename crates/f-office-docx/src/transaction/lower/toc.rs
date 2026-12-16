//! Package-safe `TOC` (Table of Contents) and `TOF` (`TOC \c` / `TOC \a`) rebuild and
//! page-number writeback.
//!
//! Uses the library's laid-out [`TextBlock`] entries (`source`, `outline_level`, `toc_level`,
//! `page_indices`), [`Styles`], [`crate::body::toc`] switch rules, and formatted layout page numbers
//! (respecting section restarts, number formats, and chapter prefixes). Missing `_Toc...`
//! bookmarks take the next annotation numbers of [`NextNumbers`] across all story parts. The
//! new entries of a field and the new bookmarks are **rewrites** of the main document part.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use f_office_opc::{Package, PartChange};
use f_office_units::Length;
use f_office_units::scale::THOUSANDTHS;
use f_office_xml::{Document, Limits as XmlLimits, NodeId, XmlPart, escaped};

use super::fields::{
    FldCharKind, collect_direct_text, fld_char_kind, main_part, read_styles, refresh_stage,
    w_prefix_with_colon, write_refresh,
};
use super::numbers::NextNumbers;
use super::rewrite::{Place, Rewrite};
use crate::body::ParagraphIds;
use crate::body::toc::{EntryField, entry_field, entry_field_text};
use crate::fields_eval::{
    ParsedTocField, TocEntrySpec, TocKind, parse_seq_field, parse_toc_field, render_toc_xml,
};
use crate::lengths;
use crate::ns::W;
use crate::on_off;
use crate::params::{DEFAULT_MARGIN, DEFAULT_PAGE_SIZE};
use crate::part_names::is_xml_name;
use crate::patch::PatchFault;
use crate::styles::Styles;
use crate::text_blocks::{TextBlock, TextBlockKind};
use crate::transaction::staged::{self, StagedPackage, StagedPartChange};

/// Base numeric offset for synthesized `_Toc` bookmark names (`1_000_000`).
const TOC_BOOKMARK_BASE: u64 = (THOUSANDTHS as u64) * (THOUSANDTHS as u64);

/// Layout outputs consumed by [`plan_toc_refresh`] so edit-time TOC/TOF rebuild uses the same
/// heading levels, styles, and formatted section page numbers as layout.
#[derive(Clone, Copy, Debug)]
pub struct TocLayout<'a> {
    /// Body text blocks from layout, carrying `source` spans, `outline_level`, `toc_level`,
    /// `page_indices`, style IDs, and visible paragraph text.
    pub text_blocks: &'a [TextBlock],
    /// Formatted page number text of each 0-based page index from layout.
    pub page_numbers: &'a [String],
    /// Formatted page number text recorded by layout for each bookmark.
    pub bookmark_pages: &'a BTreeMap<String, String>,
}

/// Planned ZIP part replacements produced by [`plan_toc_refresh`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TocRefreshPlan {
    changes: Vec<StagedPartChange>,
    /// Number of unlocked `TOC` / `TOF` fields found in the main document body.
    pub toc_count: usize,
    /// Number of `TOC` / `TOF` fields whose XML changed in this pass.
    pub updated_tocs: usize,
}

impl TocRefreshPlan {
    /// Returns `true` when no part bytes need to be rewritten.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Borrows the planned part replacements for `f_office_opc::write_package`.
    #[must_use]
    pub fn part_changes(&self) -> Vec<PartChange<'_>> {
        staged::part_changes(&self.changes)
    }
}

/// Returns `true` when the main document part contains at least one unlocked `TOC` / `TOF` field.
///
/// # Errors
///
/// Returns [`PatchFault`] when the main document part cannot be opened or parsed as XML within
/// `limits`.
pub fn has_unlocked_toc(package: &Package, limits: &XmlLimits) -> Result<bool, PatchFault> {
    let (_main_name, main) = main_part(package, limits)?;
    let main_doc = main.original();
    let root = main_doc.root().map_err(PatchFault::PartNotXml)?;
    let Some(body) = main_doc.child(root, W, "body") else {
        return Ok(false);
    };
    Ok(!find_toc_regions(main_doc, body).is_empty())
}

/// Rebuilds all unlocked `TOC`, `TOC \c`, and `TOC \a` fields in the main document part,
/// inserting stable `_Toc...` bookmarks on target paragraphs where absent and writing formatted
/// layout page numbers from `layout`.
///
/// # Errors
///
/// Returns [`PatchFault`] when the main document part cannot be opened or parsed as XML within
/// `limits`, or when allocating a globally unique bookmark ID overflows.
pub fn plan_toc_refresh(
    package: &Package,
    layout: &TocLayout<'_>,
    limits: &XmlLimits,
) -> Result<TocRefreshPlan, PatchFault> {
    let (main_name, main) = main_part(package, limits)?;
    let main_doc = main.original();
    let root = main_doc.root().map_err(PatchFault::PartNotXml)?;
    let Some(body) = main_doc.child(root, W, "body") else {
        return Ok(TocRefreshPlan::default());
    };
    let Some(w_prefix) = w_prefix_with_colon(main_doc, root) else {
        return Ok(TocRefreshPlan::default());
    };

    let regions = find_toc_regions(main_doc, body);
    if regions.is_empty() {
        return Ok(TocRefreshPlan::default());
    }

    let styles = read_styles(package, &main_name, limits);
    let tab_pos_twips = body_text_width_twips(main_doc, body);
    let mut bookmarks = BookmarkAllocator::new(package, (&main_name, &main), limits);
    let block_index = index_text_blocks(layout.text_blocks);
    let candidates = collect_target_paragraphs(&main, body, &block_index, layout, &regions);

    let (rewrites, updated_tocs) = build_toc_rewrites(
        &RewriteContext {
            part: &main,
            w_prefix: &w_prefix,
            styles: &styles,
            layout,
            tab_pos_twips,
        },
        &regions,
        &candidates,
        &mut bookmarks,
    )?;

    let mut stage = bookmarks.stage;
    write_refresh(&mut stage, (&main_name, &main), rewrites)?;
    Ok(TocRefreshPlan {
        changes: stage.changes(),
        toc_count: regions.len(),
        updated_tocs,
    })
}

fn index_text_blocks(blocks: &[TextBlock]) -> HashMap<(usize, usize), &TextBlock> {
    let mut map = HashMap::new();
    for block in blocks {
        if matches!(block.kind, TextBlockKind::Paragraph { .. })
            && let Some(source) = &block.source
        {
            map.insert((source.start, source.end), block);
        }
    }
    map
}

/// The paragraphs of one `TOC` field, from the paragraph of its begin to the paragraph of its
/// end, siblings in one container.
#[derive(Clone, Debug)]
struct TocRegion {
    /// The bytes of the paragraphs in the part as read.
    replace_span: Range<usize>,
    /// The paragraph of the field's begin.
    first: NodeId,
    /// The paragraph of the field's end.
    last: NodeId,
    instr: String,
    spec: ParsedTocField,
}

#[derive(Default)]
struct RegionScanState {
    depth: usize,
    locked: bool,
    /// The paragraph of the open field's begin, with the start of its span.
    start: Option<(NodeId, usize)>,
    in_code: bool,
    instr: String,
}

fn find_toc_regions(doc: &Document, container: NodeId) -> Vec<TocRegion> {
    let mut regions = Vec::new();
    let mut state = RegionScanState::default();
    for child in doc.child_elements(container) {
        if doc.is(child, W, "p") {
            scan_para_for_toc(doc, child, &mut state, &mut regions);
        } else if doc.is(child, W, "sdt")
            && let Some(content) = doc.child(child, W, "sdtContent")
        {
            regions.extend(find_toc_regions(doc, content));
        }
    }
    regions
}

fn scan_para_for_toc(
    doc: &Document,
    para: NodeId,
    state: &mut RegionScanState,
    regions: &mut Vec<TocRegion>,
) {
    let Ok(para_span) = doc.span(para) else {
        return;
    };
    let mut runs = Vec::new();
    collect_para_runs(doc, para, &mut runs);
    for run in runs {
        if let Some(fld_char) = doc.child(run, W, "fldChar") {
            step_toc_fld_char(doc, fld_char, (para, &para_span), state, regions);
        } else if state.depth == 1 && state.in_code {
            append_run_instr_text(doc, run, &mut state.instr);
        }
    }
}

fn step_toc_fld_char(
    doc: &Document,
    fld_char: NodeId,
    (para, para_span): (NodeId, &Range<usize>),
    state: &mut RegionScanState,
    regions: &mut Vec<TocRegion>,
) {
    let Some(kind) = fld_char_kind(doc, fld_char) else {
        return;
    };
    match kind {
        FldCharKind::Begin => {
            if state.depth == 0 {
                state.start = Some((para, para_span.start));
                state.locked = doc
                    .attribute(fld_char, Some(W), "fldLock")
                    .is_some_and(|v| on_off::read(v) == Some(true));
                state.in_code = true;
                state.instr.clear();
            }
            state.depth += 1;
        }
        FldCharKind::Separate => {
            if state.depth == 1 {
                state.in_code = false;
            }
        }
        FldCharKind::End => {
            if state.depth == 1 {
                if !state.locked
                    && let Some((first, start)) = state.start
                    && let Some(spec) = parse_toc_field(&state.instr)
                {
                    regions.push(TocRegion {
                        replace_span: start..para_span.end,
                        first,
                        last: para,
                        instr: state.instr.clone(),
                        spec,
                    });
                }
                *state = RegionScanState::default();
            } else {
                state.depth = state.depth.saturating_sub(1);
            }
        }
    }
}

fn collect_para_runs(doc: &Document, node: NodeId, out: &mut Vec<NodeId>) {
    for child in doc.child_elements(node) {
        if doc.is(child, W, "pPr") || doc.is(child, W, "del") || doc.is(child, W, "moveFrom") {
            continue;
        }
        if doc.is(child, W, "r") {
            out.push(child);
        } else if doc.is(child, W, "hyperlink")
            || doc.is(child, W, "ins")
            || doc.is(child, W, "moveTo")
            || doc.is(child, W, "smartTag")
            || doc.is(child, W, "sdt")
            || doc.is(child, W, "sdtContent")
        {
            collect_para_runs(doc, child, out);
        }
    }
}

/// The names and the annotation numbers (`w:id`) of the new `_Toc` bookmarks of a refresh.
struct BookmarkAllocator<'a> {
    package: &'a Package,
    /// The main document part, with its name.
    main: (&'a str, &'a XmlPart),
    /// The stage of the refresh, which reads the parts beside the main document part.
    stage: StagedPackage,
    /// The annotation numbers, found at the first bookmark: above those of the main document
    /// part and of the XML parts that its relationships name.
    numbers: Option<NextNumbers>,
    names: HashSet<String>,
    next_seq: u64,
    assigned_by_para: HashMap<usize, String>,
}

impl<'a> BookmarkAllocator<'a> {
    fn new(package: &'a Package, main: (&'a str, &'a XmlPart), limits: &XmlLimits) -> Self {
        let main_doc = main.1.original();
        let mut names = HashSet::new();
        let mut stack: Vec<NodeId> = main_doc.root().into_iter().collect();
        while let Some(node) = stack.pop() {
            if main_doc.is(node, W, "bookmarkStart")
                && let Some(name) = main_doc.attribute(node, Some(W), "name")
            {
                names.insert(name.to_owned());
            }
            stack.extend(main_doc.child_elements(node));
        }
        Self {
            package,
            main,
            stage: refresh_stage(package, limits),
            numbers: None,
            names,
            next_seq: 0,
            assigned_by_para: HashMap::new(),
        }
    }

    /// The annotation numbers of the refresh: at the first call, those above the numbers of the
    /// main document part and of each XML part that its relationships name, which the stage
    /// reads; a part that does not read holds none.
    fn numbers(&mut self) -> &mut NextNumbers {
        let (package, (main_name, main)) = (self.package, self.main);
        let stage = &mut self.stage;
        self.numbers.get_or_insert_with(|| {
            let related: Vec<String> = package.relationships(main_name).map_or_default(|part| {
                (part.relationships.iter())
                    .filter(|rel| !rel.external && is_xml_name(&rel.target))
                    .map(|rel| rel.target.clone())
                    .collect()
            });
            for name in &related {
                stage.read_from(package, name);
            }
            (related.iter())
                .filter_map(|name| stage.xml(name))
                .fold(NextNumbers::of_main(main), NextNumbers::with_part)
        })
    }

    fn allocate(&mut self) -> Result<(u64, String), PatchFault> {
        let id = self
            .numbers()
            .take_annotation()
            .ok_or(PatchFault::NoFreeId("bookmark"))?;
        loop {
            self.next_seq = self.next_seq.saturating_add(1);
            let candidate = format!("_Toc{}", TOC_BOOKMARK_BASE + self.next_seq);
            if self.names.insert(candidate.clone()) {
                return Ok((id, candidate));
            }
        }
    }
}

struct SeqCaption {
    identifier: String,
    text_after_seq: String,
}

struct TcEntry {
    field: EntryField,
    text: Option<String>,
}

struct TargetParagraph {
    para_start: usize,
    /// Where the start of a new bookmark goes: after the paragraph's properties, or first in it.
    start_place: Place,
    /// Where the end of a new bookmark goes: last in the paragraph.
    end_place: Place,
    style: Option<String>,
    outline_level: Option<u8>,
    seq_captions: Vec<SeqCaption>,
    tc_entries: Vec<TcEntry>,
    text: String,
    page_text: Option<String>,
    existing_bookmark: Option<String>,
}

fn collect_target_paragraphs(
    part: &XmlPart,
    container: NodeId,
    blocks: &HashMap<(usize, usize), &TextBlock>,
    layout: &TocLayout<'_>,
    regions: &[TocRegion],
) -> Vec<TargetParagraph> {
    let mut out = Vec::new();
    walk_target_paragraphs(part, container, blocks, layout, regions, &mut out);
    out
}

fn walk_target_paragraphs(
    part: &XmlPart,
    node: NodeId,
    blocks: &HashMap<(usize, usize), &TextBlock>,
    layout: &TocLayout<'_>,
    regions: &[TocRegion],
    out: &mut Vec<TargetParagraph>,
) {
    let doc = part.original();
    for child in doc.child_elements(node) {
        if doc.is(child, W, "p") {
            if let Some(target) = read_target_paragraph(part, child, blocks, layout, regions) {
                out.push(target);
            }
        } else if doc.is(child, W, "sdt") {
            if let Some(content) = doc.child(child, W, "sdtContent") {
                walk_target_paragraphs(part, content, blocks, layout, regions, out);
            }
        } else if doc.is(child, W, "tbl") || doc.is(child, W, "tr") || doc.is(child, W, "tc") {
            walk_target_paragraphs(part, child, blocks, layout, regions, out);
        }
    }
}

fn read_target_paragraph(
    part: &XmlPart,
    paragraph: NodeId,
    blocks: &HashMap<(usize, usize), &TextBlock>,
    layout: &TocLayout<'_>,
    regions: &[TocRegion],
) -> Option<TargetParagraph> {
    let doc = part.original();
    let span = doc.span(paragraph).ok()?;
    if regions
        .iter()
        .any(|r| span.start >= r.replace_span.start && span.end <= r.replace_span.end)
    {
        return None;
    }
    let block = blocks.get(&(span.start, span.end)).copied()?;
    let TextBlockKind::Paragraph { style, text } = &block.kind else {
        return None;
    };
    let normalized_text = text.replace(['\t', '\n'], " ").trim().to_owned();
    let (seq_captions, tc_entries) = collect_paragraph_toc_fields(doc, paragraph);
    if normalized_text.is_empty() && tc_entries.is_empty() {
        return None;
    }
    // A paragraph written as one empty tag holds nothing that a bookmark could mark.
    if doc.start_tag_span(paragraph).ok()?.end == span.end {
        return None;
    }
    let start_place = doc
        .child(paragraph, W, "pPr")
        .map_or(Place::First(part.key(paragraph)), |ppr| {
            Place::After(part.key(ppr))
        });
    let page_text = block
        .page_indices
        .as_ref()
        .and_then(|range| layout.page_numbers.get(*range.start()))
        .cloned();
    Some(TargetParagraph {
        para_start: span.start,
        start_place,
        end_place: Place::Last(part.key(paragraph)),
        style: style.clone(),
        outline_level: block.outline_level,
        seq_captions,
        tc_entries,
        text: normalized_text,
        page_text,
        existing_bookmark: find_para_bookmark(doc, paragraph),
    })
}

fn find_para_bookmark(doc: &Document, para: NodeId) -> Option<String> {
    let mut fallback = None;
    for child in doc.child_elements(para) {
        if doc.is(child, W, "bookmarkStart")
            && let Some(name) = doc.attribute(child, Some(W), "name")
        {
            if name.starts_with("_Toc") {
                return Some(name.to_owned());
            }
            if fallback.is_none() && !name.is_empty() {
                fallback = Some(name.to_owned());
            }
        }
    }
    fallback
}

/// Scans `para` for `SEQ` fields (recording the identifier and the visible text following the
/// field for `\a` label-omitted tables of figures) and `TC` entry fields (for `\f`/`\l`).
fn collect_paragraph_toc_fields(doc: &Document, para: NodeId) -> (Vec<SeqCaption>, Vec<TcEntry>) {
    let mut seqs = Vec::new();
    let mut tcs = Vec::new();
    let placeholder_id = ParagraphIds::default().next();
    let mut state = FieldScanState::default();
    walk_para_toc_fields(doc, para, placeholder_id, &mut state, &mut seqs, &mut tcs);
    for caption in &mut seqs {
        let cleaned = caption.text_after_seq.replace(['\t', '\n'], " ");
        cleaned.trim().clone_into(&mut caption.text_after_seq);
    }
    (seqs, tcs)
}

#[derive(Default)]
struct FieldScanState {
    in_code: bool,
    instr: String,
    active_seq_id: Option<String>,
}

fn walk_para_toc_fields(
    doc: &Document,
    node: NodeId,
    placeholder_id: crate::body::ParagraphId,
    state: &mut FieldScanState,
    seqs: &mut Vec<SeqCaption>,
    tcs: &mut Vec<TcEntry>,
) {
    for child in doc.child_elements(node) {
        if doc.is(child, W, "pPr") || doc.is(child, W, "del") || doc.is(child, W, "moveFrom") {
            continue;
        }
        if doc.is(child, W, "fldSimple") {
            if let Some(instr) = doc.attribute(child, Some(W), "instr") {
                record_toc_field(instr, placeholder_id, seqs, tcs);
            }
            continue;
        }
        if doc.is(child, W, "r") {
            step_run_toc_field(doc, child, placeholder_id, state, seqs, tcs);
        } else if is_inline_wrapper(doc, child) {
            walk_para_toc_fields(doc, child, placeholder_id, state, seqs, tcs);
        }
    }
}

fn is_inline_wrapper(doc: &Document, node: NodeId) -> bool {
    doc.is(node, W, "hyperlink")
        || doc.is(node, W, "ins")
        || doc.is(node, W, "moveTo")
        || doc.is(node, W, "smartTag")
        || doc.is(node, W, "sdt")
        || doc.is(node, W, "sdtContent")
}

fn step_run_toc_field(
    doc: &Document,
    run: NodeId,
    placeholder_id: crate::body::ParagraphId,
    state: &mut FieldScanState,
    seqs: &mut Vec<SeqCaption>,
    tcs: &mut Vec<TcEntry>,
) {
    if let Some(fld_char) = doc.child(run, W, "fldChar") {
        step_run_fld_char(doc, fld_char, placeholder_id, state, seqs, tcs);
        return;
    }
    if state.in_code {
        append_run_instr_text(doc, run, &mut state.instr);
    } else if state.active_seq_id.is_none() && !seqs.is_empty() {
        append_run_text_to_captions(doc, run, seqs);
    }
}

fn step_run_fld_char(
    doc: &Document,
    fld_char: NodeId,
    placeholder_id: crate::body::ParagraphId,
    state: &mut FieldScanState,
    seqs: &mut Vec<SeqCaption>,
    tcs: &mut Vec<TcEntry>,
) {
    match fld_char_kind(doc, fld_char) {
        Some(FldCharKind::Begin) => {
            state.in_code = true;
            state.instr.clear();
            state.active_seq_id = None;
        }
        Some(FldCharKind::Separate) => {
            if state.in_code {
                state.active_seq_id = parse_seq_field(&state.instr).map(|p| p.identifier);
                record_tc_only(&state.instr, placeholder_id, tcs);
            }
            state.in_code = false;
        }
        Some(FldCharKind::End) => {
            if state.in_code {
                record_toc_field(&state.instr, placeholder_id, seqs, tcs);
            } else if let Some(id) = state.active_seq_id.take() {
                push_seq_caption(id, seqs);
            }
            state.in_code = false;
        }
        None => {}
    }
}

fn record_toc_field(
    instr: &str,
    placeholder_id: crate::body::ParagraphId,
    seqs: &mut Vec<SeqCaption>,
    tcs: &mut Vec<TcEntry>,
) {
    if let Some(parsed) = parse_seq_field(instr) {
        push_seq_caption(parsed.identifier, seqs);
    }
    record_tc_only(instr, placeholder_id, tcs);
}

fn push_seq_caption(identifier: String, seqs: &mut Vec<SeqCaption>) {
    if !seqs.iter().any(|c| c.identifier == identifier) {
        seqs.push(SeqCaption {
            identifier,
            text_after_seq: String::new(),
        });
    }
}

fn record_tc_only(instr: &str, placeholder_id: crate::body::ParagraphId, tcs: &mut Vec<TcEntry>) {
    if crate::body::field_code::kind(instr).is_some_and(|k| k.eq_ignore_ascii_case("TC")) {
        tcs.push(TcEntry {
            field: entry_field(instr, placeholder_id),
            text: entry_field_text(instr),
        });
    }
}

fn append_run_text_to_captions(doc: &Document, run: NodeId, seqs: &mut [SeqCaption]) {
    for sub in doc.child_elements(run) {
        if doc.is(sub, W, "t") {
            let piece = collect_direct_text(doc, sub);
            for caption in seqs.iter_mut() {
                caption.text_after_seq.push_str(&piece);
            }
        }
    }
}

fn append_run_instr_text(doc: &Document, run: NodeId, instr: &mut String) {
    for sub in doc.child_elements(run) {
        if doc.is(sub, W, "instrText") {
            instr.push_str(&collect_direct_text(doc, sub));
        }
    }
}

struct RewriteContext<'a> {
    part: &'a XmlPart,
    w_prefix: &'a str,
    styles: &'a Styles,
    layout: &'a TocLayout<'a>,
    tab_pos_twips: i64,
}

/// The rewrites of the entries of each field of `regions` whose XML changes, with the new
/// bookmarks of their target paragraphs, and the number of those fields.
fn build_toc_rewrites(
    ctx: &RewriteContext<'_>,
    regions: &[TocRegion],
    candidates: &[TargetParagraph],
    bookmarks: &mut BookmarkAllocator<'_>,
) -> Result<(Vec<Rewrite>, usize), PatchFault> {
    let mut rewrites = Vec::new();
    let mut updated_tocs = 0usize;

    for region in regions {
        let entries =
            build_entries_for_region(ctx, &region.spec, candidates, bookmarks, &mut rewrites)?;
        let rendered = render_toc_xml(
            ctx.w_prefix,
            &region.instr,
            &region.spec,
            &entries,
            ctx.tab_pos_twips,
            escaped,
        );
        let existing = ctx
            .part
            .original_bytes()
            .get(region.replace_span.clone())
            .unwrap_or_default();
        if existing != rendered.as_bytes() {
            updated_tocs += 1;
            let place = Place::Nodes(ctx.part.key(region.first), ctx.part.key(region.last));
            rewrites.push(Rewrite::new(rewrites.len(), place, rendered));
        }
    }
    Ok((rewrites, updated_tocs))
}

fn build_entries_for_region(
    ctx: &RewriteContext<'_>,
    spec: &ParsedTocField,
    candidates: &[TargetParagraph],
    bookmarks: &mut BookmarkAllocator<'_>,
    rewrites: &mut Vec<Rewrite>,
) -> Result<Vec<TocEntrySpec>, PatchFault> {
    let mut entries = Vec::new();
    for target in candidates {
        let Some((level, entry_text)) = match_target_entry(spec, target, ctx.styles) else {
            continue;
        };
        if entry_text.is_empty() {
            continue;
        }
        let bookmark = ensure_target_bookmark(ctx.w_prefix, target, bookmarks, rewrites)?;
        let page_text = resolve_page_text(&bookmark, target, ctx.layout);
        entries.push(TocEntrySpec {
            level,
            text: entry_text,
            bookmark,
            page_text,
        });
    }
    Ok(entries)
}

fn resolve_page_text(bookmark: &str, target: &TargetParagraph, layout: &TocLayout<'_>) -> String {
    layout
        .bookmark_pages
        .get(bookmark)
        .or_else(|| {
            layout
                .bookmark_pages
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(bookmark))
                .map(|(_, page)| page)
        })
        .or(target.page_text.as_ref())
        .cloned()
        .unwrap_or_default()
}

fn match_target_entry(
    spec: &ParsedTocField,
    target: &TargetParagraph,
    styles: &Styles,
) -> Option<(u8, String)> {
    if let TocKind::Sequence {
        identifier,
        omit_label,
    } = &spec.kind
    {
        let caption = target
            .seq_captions
            .iter()
            .find(|c| c.identifier == *identifier)?;
        let text = if *omit_label && !caption.text_after_seq.is_empty() {
            caption.text_after_seq.clone()
        } else {
            target.text.clone()
        };
        return Some((1, text));
    }
    if let Some(level) =
        spec.switches
            .style_or_outline_level(target.style.as_deref(), target.outline_level, styles)
    {
        return Some((level + 1, target.text.clone()));
    }
    let fields = spec.switches.entry_fields.as_ref()?;
    let matched = target
        .tc_entries
        .iter()
        .find(|tc| fields.lists(&tc.field))?;
    let text = matched.text.clone().unwrap_or_else(|| target.text.clone());
    Some((matched.field.level + 1, text))
}

fn ensure_target_bookmark(
    w_prefix: &str,
    target: &TargetParagraph,
    bookmarks: &mut BookmarkAllocator<'_>,
    rewrites: &mut Vec<Rewrite>,
) -> Result<String, PatchFault> {
    if let Some(existing) = &target.existing_bookmark {
        return Ok(existing.clone());
    }
    if let Some(assigned) = bookmarks.assigned_by_para.get(&target.para_start) {
        return Ok(assigned.clone());
    }
    let (id, name) = bookmarks.allocate()?;
    bookmarks
        .assigned_by_para
        .insert(target.para_start, name.clone());
    let start =
        format!("<{w_prefix}bookmarkStart {w_prefix}id=\"{id}\" {w_prefix}name=\"{name}\"/>");
    rewrites.push(Rewrite::new(
        rewrites.len(),
        target.start_place.clone(),
        start,
    ));
    let end = format!("<{w_prefix}bookmarkEnd {w_prefix}id=\"{id}\"/>");
    rewrites.push(Rewrite::new(rewrites.len(), target.end_place.clone(), end));
    Ok(name)
}

fn body_text_width_twips(doc: &Document, body: NodeId) -> i64 {
    let to_twips = |len: Length| len.units() / Length::UNITS_PER_TWIP;
    let default_page_w = DEFAULT_PAGE_SIZE.0;
    let default_margin = DEFAULT_MARGIN;
    let default_width = to_twips(default_page_w) - 2 * to_twips(default_margin);
    let Some(sect_pr) = doc.child(body, W, "sectPr") else {
        return default_width;
    };
    let read_len = |node: Option<NodeId>, attr: &str, fallback: Length| {
        node.and_then(|n| doc.attribute(n, Some(W), attr))
            .and_then(lengths::twips)
            .unwrap_or(fallback)
    };
    let page_w = read_len(doc.child(sect_pr, W, "pgSz"), "w", default_page_w);
    let pg_mar = doc.child(sect_pr, W, "pgMar");
    let left = read_len(pg_mar, "left", default_margin);
    let right = read_len(pg_mar, "right", default_margin);
    let width = to_twips(page_w)
        .saturating_sub(to_twips(left))
        .saturating_sub(to_twips(right));
    if width > 0 { width } else { default_width }
}
