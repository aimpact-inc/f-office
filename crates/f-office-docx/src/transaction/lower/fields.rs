//! Package-safe edit-time writeback of cached field results (`=` formulas and `SEQ` counters).
//!
//! The new result of a field is a **rewrite** of its editable XML part: in place of the nodes
//! between the run of its `fldChar(separate)` and the run of its `fldChar(end)`, or of the
//! content of a `w:fldSimple`. The refresh keeps run formatting (`<w:rPr>`), locked fields
//! (`w:fldLock="true"`) and fields that hold another field as they are, and every byte that no
//! rewrite covers and every part that no field changes stays as read.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use f_office_opc::{Package, PartChange, Relationship};
use f_office_xml::{Document, Limits as XmlLimits, NodeId, NodeKey, XmlPart, escaped};

use super::rewrite::{self, Place, Rewrite};
use crate::body::ParagraphIds;
use crate::configuration::NumberSeparators;
use crate::fields_eval::{
    BookmarkContext, CellAddr, SeqTracker, TableFormulaCell, TableFormulaGrid, evaluate_formula,
    evaluate_table_formulas, parse_seq_field,
};
use crate::ns::{self, W};
use crate::on_off;
use crate::params::BODY_TEXT_OUTLINE_LEVEL;
use crate::parts;
use crate::patch::PatchFault;
use crate::props::ParaProps;
use crate::reader::PartReader;
use crate::styles::Styles;
use crate::transaction::staged::{self, StagedPackage, StagedPartChange};
use crate::warnings::Warnings;

/// Summary of cached field updates performed by field refresh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FieldRefreshReport {
    /// Number of `=` formula fields whose cached text was updated.
    pub updated_formulas: usize,
    /// Number of `SEQ` fields whose cached text was updated.
    pub updated_seq: usize,
    /// Number of `TOC` / `TOF` tables rebuilt or updated with resolved page numbers.
    pub updated_tocs: usize,
    /// Number of table formula cells that hit a dependency cycle (`FormulaError::Cycle`).
    pub formula_cycles: usize,
    /// Number of formula fields that evaluated to a Word error message.
    pub formula_errors: usize,
}

impl FieldRefreshReport {
    /// Total number of fields (`=`, `SEQ`, `TOC`/`TOF`) whose cached result changed.
    #[must_use]
    pub const fn total_updated(self) -> usize {
        self.updated_formulas + self.updated_seq + self.updated_tocs
    }
}

/// Field character delimiter kind from `w:fldChar/@w:fldCharType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FldCharKind {
    Begin,
    Separate,
    End,
}

/// Parses `w:fldChar/@w:fldCharType` into a typed [`FldCharKind`].
pub(super) fn fld_char_kind(doc: &Document, fld_char: NodeId) -> Option<FldCharKind> {
    match doc.attribute(fld_char, Some(W), "fldCharType")? {
        "begin" => Some(FldCharKind::Begin),
        "separate" => Some(FldCharKind::Separate),
        "end" => Some(FldCharKind::End),
        _ => None,
    }
}

/// Planned ZIP part replacements produced by [`plan_field_refresh`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FieldRefreshPlan {
    changes: Vec<StagedPartChange>,
    /// Counts of updated fields and formula diagnostics.
    pub report: FieldRefreshReport,
}

impl FieldRefreshPlan {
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

/// The main document part of `package` as an editable XML part, with its name: the fault of a
/// package without one, or of a main part that does not parse within `limits` (with the
/// namespaces of Strict read as those of Transitional).
pub(super) fn main_part(
    package: &Package,
    limits: &XmlLimits,
) -> Result<(String, XmlPart), PatchFault> {
    let name = package
        .main_document()
        .map_err(|err| PatchFault::MainPart(err.to_string()))?;
    let bytes = package
        .part(&name)
        .ok_or_else(|| PatchFault::NoSuchPart(name.clone()))?;
    let part = XmlPart::parse(Arc::from(bytes), limits, ns::STRICT_ALIASES)
        .map_err(PatchFault::PartNotXml)?;
    Ok((name, part))
}

/// The staged package of a refresh of `package`, whose XML parts read within `limits`: it
/// reads the parts besides the main document part, and keeps the new bytes of each part that
/// the refresh changes.
pub(super) fn refresh_stage(package: &Package, limits: &XmlLimits) -> StagedPackage {
    StagedPackage::new(*limits).with_names(package.part_names())
}

/// Writes `rewrites`, made for the part `part` as read, into a copy of it, and keeps the copy's
/// bytes in `stage` as the new bytes of the part `name` when they differ from those as read. In
/// the order of their footprints, a rewrite whose footprint overlaps that of a rewrite before
/// it is left out, as of a field inside the result of another field.
///
/// # Errors
///
/// Returns [`PatchFault::PartBroken`] when the part refuses a rewrite.
pub(super) fn write_refresh(
    stage: &mut StagedPackage,
    (name, part): (&str, &XmlPart),
    rewrites: Vec<Rewrite>,
) -> Result<(), PatchFault> {
    let kept = without_overlaps(part, rewrites);
    if kept.is_empty() {
        return Ok(());
    }
    let mut edited = part.clone();
    rewrite::apply(&mut edited, kept).map_err(|fault| PatchFault::PartBroken(fault.fault))?;
    let bytes = edited.to_bytes();
    if bytes.as_slice() != part.original_bytes() {
        stage.add_bytes(name, Arc::from(bytes));
    }
    Ok(())
}

/// The rewrites `rewrites` of `part` without those whose footprints overlap the footprint of
/// one before them, in the order of the starts and then the ends of their footprints, each
/// rewrite of one footprint in the order of `rewrites`.
fn without_overlaps(part: &XmlPart, rewrites: Vec<Rewrite>) -> Vec<Rewrite> {
    let mut placed: Vec<(Range<usize>, Rewrite)> = rewrites
        .into_iter()
        .filter_map(|rewrite| Some((rewrite.footprint(part)?, rewrite)))
        .collect();
    placed.sort_by_key(|(footprint, _)| (footprint.start, footprint.end));
    let mut reach = 0;
    let mut kept = Vec::with_capacity(placed.len());
    for (footprint, rewrite) in placed {
        if footprint.start >= reach {
            reach = footprint.end;
            kept.push(rewrite);
        }
    }
    kept
}

fn parse_part_xml(
    package: &Package,
    name: &str,
    bytes: &[u8],
    limits: &XmlLimits,
) -> Result<(Document, NodeId), PatchFault> {
    if limits == &package.limits().xml {
        parts::xml(package, (name, bytes), &mut Warnings::new()).map_err(PatchFault::PartNotXml)
    } else {
        let mut doc = Document::parse_with_aliases(bytes, limits, ns::STRICT_ALIASES)
            .map_err(PatchFault::PartNotXml)?;
        doc.strip_namespace_attributes(ns::NOTE);
        let root = doc.root().map_err(PatchFault::PartNotXml)?;
        Ok((doc, root))
    }
}

/// Computes package-safe cached field updates across the main document story (formulas and `SEQ`)
/// and any linked headers/footers (formulas and read-only `SEQ \c`).
///
/// # Errors
///
/// Returns [`PatchFault`] when the main document part cannot be opened or parsed as XML within
/// `limits`.
pub fn plan_field_refresh(
    package: &Package,
    separators: NumberSeparators,
    limits: &XmlLimits,
) -> Result<FieldRefreshPlan, PatchFault> {
    let (main_name, main) = main_part(package, limits)?;

    let styles = read_styles(package, &main_name, limits);
    let bookmarks = collect_bookmarks(main.original(), separators);
    let mut seq = SeqTracker::new();
    let mut report = FieldRefreshReport::default();
    let mut stage = refresh_stage(package, limits);

    let rewrites = refresh_story(
        &main,
        &styles,
        &bookmarks,
        &mut seq,
        separators,
        true,
        &mut report,
    );
    write_refresh(&mut stage, (&main_name, &main), rewrites)?;

    for part_name in header_footer_parts(package, &main_name) {
        if !stage.read_from(package, &part_name) {
            continue;
        }
        let Some(part) = stage.xml(&part_name).cloned() else {
            continue;
        };
        let rewrites = refresh_story(
            &part,
            &styles,
            &bookmarks,
            &mut seq,
            separators,
            false,
            &mut report,
        );
        write_refresh(&mut stage, (&part_name, &part), rewrites)?;
    }

    Ok(FieldRefreshPlan {
        changes: stage.changes(),
        report,
    })
}

fn header_footer_parts(package: &Package, main_name: &str) -> Vec<String> {
    let Ok(rels) = parts::relationships(package, main_name, &mut Warnings::new()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for rel in rels {
        if !rel.external
            && (rel.rel_type.ends_with("/header") || rel.rel_type.ends_with("/footer"))
            && !out.contains(&rel.target)
        {
            out.push(rel.target.clone());
        }
    }
    out
}

/// Reads the package's `styles.xml` using the library's own [`Styles::read`] and Strict-aware
/// [`parts::xml`] parser.
pub(super) fn read_styles(package: &Package, main_name: &str, limits: &XmlLimits) -> Styles {
    let Ok(rels) = parts::relationships(package, main_name, &mut Warnings::new()) else {
        return Styles::default();
    };
    let Some(styles_name) = Relationship::by_type(rels, ns::REL_STYLES)
        .filter(|rel| !rel.external)
        .map(|rel| rel.target.as_str())
    else {
        return Styles::default();
    };
    let Some(bytes) = package.part(styles_name) else {
        return Styles::default();
    };
    let Ok((doc, root)) = parse_part_xml(package, styles_name, bytes, limits) else {
        return Styles::default();
    };
    let ids = ParagraphIds::default();
    let mut reader = PartReader::of_part(&doc, styles_name, &ids);
    Styles::read(&mut reader, root)
}

/// Returns the 1-based heading level (`1..=9`) of `para` using the library's own paragraph
/// property reader and style inheritance rules (respecting `w:outlineLvl w:val="9"` body text).
fn paragraph_heading_level(doc: &Document, para: NodeId, styles: &Styles) -> Option<u8> {
    let ppr = doc.child(para, W, "pPr")?;
    let ids = ParagraphIds::default();
    let mut reader = PartReader::of_part(doc, "", &ids);
    let direct = ParaProps::read(&mut reader, ppr);
    let resolved = styles.paragraph_properties_without_list_level(&direct, None);
    resolved
        .outline_level
        .filter(|level| *level < BODY_TEXT_OUTLINE_LEVEL)
        .map(|level| level + 1)
}

fn collect_bookmarks(doc: &Document, separators: NumberSeparators) -> BookmarkContext {
    let Ok(root) = doc.root() else {
        return BookmarkContext::new();
    };
    let mut active: Vec<(String, String, String)> = Vec::new();
    let mut finished: Vec<(String, String)> = Vec::new();
    walk_bookmarks(doc, root, &mut active, &mut finished);
    let mut ctx = BookmarkContext::new();
    for (name, text) in finished {
        ctx.insert_text(&name, &text, separators);
    }
    ctx
}

fn walk_bookmarks(
    doc: &Document,
    node: NodeId,
    active: &mut Vec<(String, String, String)>,
    finished: &mut Vec<(String, String)>,
) {
    if doc.is(node, W, "del") || doc.is(node, W, "moveFrom") || doc.is(node, W, "instrText") {
        return;
    }
    if doc.is(node, W, "bookmarkStart") {
        if let (Some(id), Some(name)) = (
            doc.attribute(node, Some(W), "id"),
            doc.attribute(node, Some(W), "name"),
        ) {
            active.push((id.to_owned(), name.to_owned(), String::new()));
        }
        return;
    }
    if doc.is(node, W, "bookmarkEnd") {
        if let Some(id) = doc.attribute(node, Some(W), "id")
            && let Some(pos) = active.iter().position(|(open_id, _, _)| open_id == id)
        {
            let (_, name, text) = active.remove(pos);
            finished.push((name, text));
        }
        return;
    }
    if doc.is(node, W, "t") && !active.is_empty() {
        let text = collect_direct_text(doc, node);
        for (_, _, buf) in active.iter_mut() {
            buf.push_str(&text);
        }
        return;
    }
    for child in doc.child_elements(node) {
        walk_bookmarks(doc, child, active, finished);
    }
}

pub(super) fn collect_direct_text(doc: &Document, node: NodeId) -> String {
    let mut out = String::new();
    for &child in doc.children(node) {
        if let Some(text) = doc.text(child) {
            out.push_str(text);
        }
    }
    out
}

/// Where the new result of a field goes in its part.
#[derive(Clone, Debug)]
enum FieldTarget {
    /// The result of a complex field at `place`: the nodes between the run of its separator
    /// and the run of its end, or the place after the run of its separator when nothing stands
    /// between them; for a field without a separator (`separator` false), the place before the
    /// run of its end, where the run of a new separator goes first.
    Complex { place: Place, separator: bool },
    /// The content of the simple field (`w:fldSimple`).
    Simple { field: NodeKey },
}

#[derive(Clone, Debug)]
struct FoundField {
    instr: String,
    cached_text: String,
    rpr_xml: String,
    target: FieldTarget,
}

struct StoryContext<'a> {
    part: &'a XmlPart,
    doc: &'a Document,
    w_prefix: String,
    styles: &'a Styles,
    bookmarks: &'a BookmarkContext,
    seq: &'a mut SeqTracker,
    separators: NumberSeparators,
    is_main_body: bool,
    rewrites: Vec<Rewrite>,
    report: &'a mut FieldRefreshReport,
}

/// The prefix of the root element `root` with its colon, which the new elements of a refresh
/// take: none for a root without a prefix, whose part a refresh leaves alone.
pub(super) fn w_prefix_with_colon(doc: &Document, root: NodeId) -> Option<String> {
    let prefix = doc.element(root)?.name.prefix?;
    Some(format!("{prefix}:"))
}

/// The rewrites of the new results of the fields of the story of `part`: the body of the main
/// document part when `is_main_body` holds, else the whole part, such as a header.
fn refresh_story(
    part: &XmlPart,
    styles: &Styles,
    bookmarks: &BookmarkContext,
    seq: &mut SeqTracker,
    separators: NumberSeparators,
    is_main_body: bool,
    report: &mut FieldRefreshReport,
) -> Vec<Rewrite> {
    let doc = part.original();
    let Ok(root) = doc.root() else {
        return Vec::new();
    };
    let Some(w_prefix) = w_prefix_with_colon(doc, root) else {
        return Vec::new();
    };
    let container = if is_main_body {
        doc.child(root, W, "body")
    } else {
        Some(root)
    };
    let Some(container) = container else {
        return Vec::new();
    };
    let mut ctx = StoryContext {
        part,
        doc,
        w_prefix,
        styles,
        bookmarks,
        seq,
        separators,
        is_main_body,
        rewrites: Vec::new(),
        report,
    };
    ctx.walk_blocks(container);
    ctx.rewrites
}

impl StoryContext<'_> {
    fn walk_blocks(&mut self, container: NodeId) {
        for child in self.doc.child_elements(container) {
            if self.doc.is(child, W, "p") {
                self.process_paragraph(child);
            } else if self.doc.is(child, W, "tbl") {
                self.process_table(child);
            } else if self.doc.is(child, W, "sdt")
                && let Some(content) = self.doc.child(child, W, "sdtContent")
            {
                self.walk_blocks(content);
            }
        }
    }

    fn process_paragraph(&mut self, para: NodeId) {
        if self.is_main_body
            && let Some(level) = paragraph_heading_level(self.doc, para, self.styles)
        {
            self.seq.on_heading(level);
        }
        let fields = collect_paragraph_fields(self.part, para);
        for field in fields {
            self.evaluate_standalone_field(&field);
        }
    }

    fn evaluate_standalone_field(&mut self, field: &FoundField) {
        let instr = field.instr.trim();
        if let Some(new_text) = self.eval_seq(instr) {
            if new_text != field.cached_text {
                self.push_field_rewrite(field, &new_text);
                self.report.updated_seq += 1;
            }
            return;
        }
        if instr.starts_with('=') {
            let mut bm = self.bookmarks.clone();
            let new_text = match evaluate_formula(instr, &mut bm, self.separators) {
                Ok(res) => res.formatted,
                Err(err) => {
                    self.report.formula_errors += 1;
                    err.word_message()
                }
            };
            if new_text != field.cached_text {
                self.push_field_rewrite(field, &new_text);
                self.report.updated_formulas += 1;
            }
        }
    }

    fn eval_seq(&mut self, instr: &str) -> Option<String> {
        parse_seq_field(instr)?;
        if self.is_main_body {
            self.seq.evaluate(instr, self.separators)
        } else {
            self.seq.evaluate_readonly(instr, self.separators)
        }
    }

    fn process_table(&mut self, tbl: NodeId) {
        let (rows_grid, cell_targets) = self.collect_table_grid(tbl);
        if cell_targets.is_empty() {
            return;
        }
        let grid = TableFormulaGrid::new(rows_grid);
        let eval = evaluate_table_formulas(&grid, self.bookmarks, self.separators);
        self.report.formula_cycles += eval.cycles.len();

        for (addr, field) in cell_targets {
            let Some(outcome) = eval.results.get(&addr) else {
                continue;
            };
            let new_text = match outcome {
                Ok(res) => res.formatted.clone(),
                Err(err) => {
                    self.report.formula_errors += 1;
                    err.word_message()
                }
            };
            if new_text != field.cached_text {
                self.push_field_rewrite(&field, &new_text);
                self.report.updated_formulas += 1;
            }
        }
    }

    fn collect_table_grid(
        &mut self,
        tbl: NodeId,
    ) -> (Vec<Vec<TableFormulaCell>>, HashMap<CellAddr, FoundField>) {
        let mut rows_grid: Vec<Vec<TableFormulaCell>> = Vec::new();
        let mut cell_targets: HashMap<CellAddr, FoundField> = HashMap::new();
        for row_node in self.doc.child_elements(tbl) {
            if !self.doc.is(row_node, W, "tr") {
                continue;
            }
            let row_idx = rows_grid.len();
            let mut row_cells = Vec::new();
            for cell_node in self.doc.child_elements(row_node) {
                if !self.doc.is(cell_node, W, "tc") {
                    continue;
                }
                let col_idx = row_cells.len();
                let (cell_entry, formula_field) = self.scan_table_cell(cell_node);
                if let Some(field) = formula_field {
                    cell_targets.insert(
                        CellAddr {
                            row: row_idx,
                            col: col_idx,
                        },
                        field,
                    );
                }
                row_cells.push(cell_entry);
            }
            rows_grid.push(row_cells);
        }
        (rows_grid, cell_targets)
    }

    fn scan_table_cell(&mut self, cell_node: NodeId) -> (TableFormulaCell, Option<FoundField>) {
        let mut formula_field: Option<FoundField> = None;
        let mut visible_text = String::new();

        for child in self.doc.child_elements(cell_node) {
            if self.doc.is(child, W, "tbl") {
                self.process_table(child);
            } else if self.doc.is(child, W, "p") {
                self.scan_cell_paragraph(child, &mut formula_field, &mut visible_text);
            }
        }

        if let Some(field) = formula_field {
            let cell = TableFormulaCell::formula(field.instr.clone());
            (cell, Some(field))
        } else {
            (TableFormulaCell::text(visible_text), None)
        }
    }

    fn scan_cell_paragraph(
        &mut self,
        para: NodeId,
        formula_field: &mut Option<FoundField>,
        visible_text: &mut String,
    ) {
        if self.is_main_body
            && let Some(level) = paragraph_heading_level(self.doc, para, self.styles)
        {
            self.seq.on_heading(level);
        }
        for field in collect_paragraph_fields(self.part, para) {
            let instr = field.instr.trim();
            if let Some(seq_text) = self.eval_seq(instr) {
                if seq_text != field.cached_text {
                    self.push_field_rewrite(&field, &seq_text);
                    self.report.updated_seq += 1;
                }
            } else if instr.starts_with('=') && formula_field.is_none() {
                *formula_field = Some(field);
            }
        }
        if formula_field.is_none() {
            if !visible_text.is_empty() {
                visible_text.push(' ');
            }
            collect_visible_para_text(self.doc, para, visible_text);
        }
    }

    /// Adds the rewrite of the new result `new_text` of the field `field`: one run with the run
    /// properties of its cached result, after the run of a new separator for a complex field
    /// that has none.
    fn push_field_rewrite(&mut self, field: &FoundField, new_text: &str) {
        let run_xml = build_result_run(&self.w_prefix, &field.rpr_xml, new_text);
        let (place, xml) = match &field.target {
            FieldTarget::Complex { place, separator } => {
                let mut xml = String::new();
                if !*separator {
                    let p = &self.w_prefix;
                    let _ = write!(
                        xml,
                        "<{p}r>{}<{p}fldChar {p}fldCharType=\"separate\"/></{p}r>",
                        field.rpr_xml
                    );
                }
                xml.push_str(&run_xml);
                (place.clone(), xml)
            }
            FieldTarget::Simple { field } => (Place::Content(*field), run_xml),
        };
        let edit = self.rewrites.len();
        self.rewrites.push(Rewrite::new(edit, place, xml));
    }
}

fn build_result_run(w_prefix: &str, rpr_xml: &str, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let body = escaped(text);
    format!(
        "<{w_prefix}r>{rpr_xml}<{w_prefix}t xml:space=\"preserve\">{body}</{w_prefix}t></{w_prefix}r>"
    )
}

pub(super) fn collect_visible_para_text(doc: &Document, node: NodeId, out: &mut String) {
    if doc.is(node, W, "pPr")
        || doc.is(node, W, "rPr")
        || doc.is(node, W, "del")
        || doc.is(node, W, "moveFrom")
        || doc.is(node, W, "instrText")
    {
        return;
    }
    if doc.is(node, W, "t") {
        out.push_str(&collect_direct_text(doc, node));
        return;
    }
    for child in doc.child_elements(node) {
        collect_visible_para_text(doc, child, out);
    }
}

struct ActiveComplex {
    parent: NodeId,
    locked: bool,
    has_nested: bool,
    instr: String,
    cached_text: String,
    code_rpr: Option<String>,
    result_rpr: Option<String>,
    /// The run of the field's separator, once the walk passed it.
    separator: Option<NodeId>,
}

fn collect_paragraph_fields(part: &XmlPart, paragraph: NodeId) -> Vec<FoundField> {
    let mut found = Vec::new();
    let mut stack: Vec<ActiveComplex> = Vec::new();
    walk_inline_fields(part, paragraph, &mut stack, &mut found);
    found
}

fn walk_inline_fields(
    part: &XmlPart,
    parent: NodeId,
    stack: &mut Vec<ActiveComplex>,
    found: &mut Vec<FoundField>,
) {
    let doc = part.original();
    for child in doc.child_elements(parent) {
        if doc.is(child, W, "pPr") || doc.is(child, W, "del") || doc.is(child, W, "moveFrom") {
            continue;
        }
        if doc.is(child, W, "fldSimple") {
            if let Some(simple) = read_simple_field(part, child) {
                found.push(simple);
            }
            continue;
        }
        if doc.is(child, W, "r") {
            handle_run_field_parts(part, parent, child, stack, found);
            continue;
        }
        if doc.is(child, W, "hyperlink")
            || doc.is(child, W, "ins")
            || doc.is(child, W, "moveTo")
            || doc.is(child, W, "smartTag")
            || doc.is(child, W, "sdt")
            || doc.is(child, W, "sdtContent")
        {
            walk_inline_fields(part, child, stack, found);
        }
    }
}

fn handle_run_field_parts(
    part: &XmlPart,
    parent: NodeId,
    run: NodeId,
    stack: &mut Vec<ActiveComplex>,
    found: &mut Vec<FoundField>,
) {
    let doc = part.original();
    let rpr_xml = extract_rpr_xml(part, run);
    if let Some(fld_char) = doc.child(run, W, "fldChar") {
        handle_fld_char(part, fld_char, (parent, run), rpr_xml, stack, found);
    } else if let Some(top) = stack.last_mut() {
        append_run_field_text(doc, run, rpr_xml, top);
    }
}

/// Steps the open complex fields `stack` over the field character `fld_char` of the run `run`,
/// a child of `parent`.
fn handle_fld_char(
    part: &XmlPart,
    fld_char: NodeId,
    (parent, run): (NodeId, NodeId),
    rpr_xml: Option<String>,
    stack: &mut Vec<ActiveComplex>,
    found: &mut Vec<FoundField>,
) {
    let doc = part.original();
    let Some(kind) = fld_char_kind(doc, fld_char) else {
        return;
    };
    match kind {
        FldCharKind::Begin => {
            if let Some(top) = stack.last_mut() {
                top.has_nested = true;
            }
            let locked = doc
                .attribute(fld_char, Some(W), "fldLock")
                .is_some_and(|v| on_off::read(v) == Some(true));
            stack.push(ActiveComplex {
                parent,
                locked,
                has_nested: false,
                instr: String::new(),
                cached_text: String::new(),
                code_rpr: rpr_xml,
                result_rpr: None,
                separator: None,
            });
        }
        FldCharKind::Separate => {
            if let Some(top) = stack.last_mut()
                && top.parent == parent
                && top.separator.is_none()
            {
                top.separator = Some(run);
            }
        }
        FldCharKind::End => close_complex_field(part, (parent, run), stack, found),
    }
}

/// Closes the innermost open complex field at the run of its end `end`, a child of `parent`:
/// a field that is not locked, holds no other field and ends in the parent where it began is
/// found, with the place of its result.
fn close_complex_field(
    part: &XmlPart,
    (parent, end): (NodeId, NodeId),
    stack: &mut Vec<ActiveComplex>,
    found: &mut Vec<FoundField>,
) {
    let Some(active) = stack.pop() else {
        return;
    };
    if active.locked || active.has_nested || active.parent != parent {
        return;
    }
    let target = match active.separator {
        Some(separator) => {
            let Some(place) = result_place(part, parent, (separator, end)) else {
                return;
            };
            FieldTarget::Complex {
                place,
                separator: true,
            }
        }
        None => FieldTarget::Complex {
            place: Place::Before(part.key(end)),
            separator: false,
        },
    };
    found.push(FoundField {
        instr: active.instr,
        cached_text: active.cached_text,
        rpr_xml: active.result_rpr.or(active.code_rpr).unwrap_or_default(),
        target,
    });
}

/// The place of the cached result of a complex field among the children of `parent`: the
/// nodes between the run of its separator `separator` and the run of its end `end`, or the
/// place after the separator's run when nothing stands between them; none when the end does
/// not come after the separator there.
fn result_place(
    part: &XmlPart,
    parent: NodeId,
    (separator, end): (NodeId, NodeId),
) -> Option<Place> {
    let siblings = part.original().children(parent);
    let first = siblings.iter().position(|&node| node == separator)? + 1;
    let after = siblings.iter().position(|&node| node == end)?;
    let between = siblings.get(first..after)?;
    Some(match (between.first(), between.last()) {
        (Some(&first), Some(&last)) => Place::Nodes(part.key(first), part.key(last)),
        _ => Place::After(part.key(separator)),
    })
}

fn append_run_field_text(
    doc: &Document,
    run: NodeId,
    rpr_xml: Option<String>,
    top: &mut ActiveComplex,
) {
    if top.separator.is_none() {
        if top.code_rpr.is_none() && rpr_xml.is_some() {
            top.code_rpr = rpr_xml;
        }
        for child in doc.child_elements(run) {
            if doc.is(child, W, "instrText") {
                top.instr.push_str(&collect_direct_text(doc, child));
            }
        }
    } else {
        if top.result_rpr.is_none() && rpr_xml.is_some() {
            top.result_rpr = rpr_xml;
        }
        for child in doc.child_elements(run) {
            if doc.is(child, W, "t") {
                top.cached_text.push_str(&collect_direct_text(doc, child));
            }
        }
    }
}

fn read_simple_field(part: &XmlPart, node: NodeId) -> Option<FoundField> {
    let doc = part.original();
    if doc
        .attribute(node, Some(W), "fldLock")
        .is_some_and(|v| on_off::read(v) == Some(true))
    {
        return None;
    }
    let instr = doc.attribute(node, Some(W), "instr")?.to_owned();
    let mut rpr_xml = None;
    let mut cached_text = String::new();
    for child in doc.child_elements(node) {
        if doc.is(child, W, "r") {
            if rpr_xml.is_none() {
                rpr_xml = extract_rpr_xml(part, child);
            }
            for sub in doc.child_elements(child) {
                if doc.is(sub, W, "t") {
                    cached_text.push_str(&collect_direct_text(doc, sub));
                }
            }
        }
    }
    Some(FoundField {
        instr,
        cached_text,
        rpr_xml: rpr_xml.unwrap_or_default(),
        target: FieldTarget::Simple {
            field: part.key(node),
        },
    })
}

/// The run properties (`w:rPr`) of the run `run` as written in `part`.
fn extract_rpr_xml(part: &XmlPart, run: NodeId) -> Option<String> {
    let doc = part.original();
    let rpr = doc.child(run, W, "rPr")?;
    let span = doc.span(rpr).ok()?;
    let slice = part.original_bytes().get(span)?;
    Some(String::from_utf8_lossy(slice).into_owned())
}

#[cfg(test)]
mod tests;
