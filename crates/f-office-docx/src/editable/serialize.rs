//! Selective lossless OOXML serializer and ZIP passthrough for [`super::EditableDoc`].
//!
//! Untouched paragraphs, opaque blocks, and untouched package parts stay byte-for-byte identical
//! to the source archive. Transient revision IDs (`w:id`) and new hyperlink relationship IDs
//! (`rIdN`) are minted deterministically only during export.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use f_office_opc::{
    CONTENT_TYPES_PART, Limits, Package, PartChange, RELATIONSHIPS_NAMESPACE, write_package,
};
use f_office_xml::{Document, Limits as XmlLimits, escaped};

use super::defs::{
    NUMBERING_CONTENT_TYPE, STYLES_CONTENT_TYPE, split_before_root_close, update_content_types_xml,
};
use super::image_ops::{AddedMedia, IMAGE_REL_TYPE};
use super::nodes::{
    BlockNode, BreakKind, HyperlinkNode, IndentSnapshot, InlineNode, LineSpacing, NumPrSnapshot,
    PageOrientation, PageSetup, ParagraphNode, ParagraphProps, PropertyChange, RunNode, RunProps,
    SpacingSnapshot, TableNode, TrackedRunNode, VerticalAlign, length_to_twips_i32,
};
use super::{EditableDoc, EditableError, StoryTree};
use crate::ns::{R, STRICT_ALIASES};

/// Relationship type URI for external hyperlinks.
const HYPERLINK_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
/// Relationship type URI for `word/styles.xml`.
const STYLES_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
/// Relationship type URI for `word/numbering.xml`.
const NUMBERING_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";

/// One newly minted relationship to append to a story's `.rels` part.
struct NewRel {
    id: String,
    rel_type: &'static str,
    target: String,
    external: bool,
}

/// Export state for minting transient revision IDs and relationship IDs on demand.
struct ExportCtx {
    next_rev_id: u64,
    used_rel_ids: BTreeSet<String>,
    new_rels: Vec<NewRel>,
}

impl ExportCtx {
    fn for_story(story: &StoryTree) -> Self {
        let used_rel_ids = story.existing_rel_ids.iter().cloned().collect();
        let next_rev_id = max_existing_revision_id(story).map_or(0, |m| m.saturating_add(1));
        Self {
            next_rev_id,
            used_rel_ids,
            new_rels: Vec::new(),
        }
    }

    fn mint_rev_id(&mut self) -> u64 {
        let id = self.next_rev_id;
        self.next_rev_id += 1;
        id
    }

    fn alloc_rel(&mut self, rel_type: &'static str, target: &str, external: bool) -> String {
        if let Some(existing) = self.new_rels.iter().find(|rel| {
            rel.rel_type == rel_type && rel.target == target && rel.external == external
        }) {
            return existing.id.clone();
        }
        let mut n = 1_u64;
        loop {
            let candidate = format!("rId{n}");
            if self.used_rel_ids.insert(candidate.clone()) {
                self.new_rels.push(NewRel {
                    id: candidate.clone(),
                    rel_type,
                    target: target.to_owned(),
                    external,
                });
                return candidate;
            }
            n += 1;
        }
    }

    fn reserve_rel_ids(&mut self, media_parts: &[AddedMedia], story: super::StoryId) {
        for media in media_parts {
            if media.story == story {
                self.used_rel_ids.insert(media.rel_id.clone());
            }
        }
    }

    fn push_fixed_rel(&mut self, id: String, rel_type: &'static str, target: String) {
        self.used_rel_ids.insert(id.clone());
        self.new_rels.push(NewRel {
            id,
            rel_type,
            target,
            external: false,
        });
    }

    fn alloc_hyperlink_rel(&mut self, url: &str) -> String {
        self.alloc_rel(HYPERLINK_REL_TYPE, url, true)
    }
}

/// Scans preserved raw XML blocks in `story` for the largest existing `w:id="..."` integer so
/// newly minted tracked-revision IDs never collide with untouched revisions.
fn max_existing_revision_id(story: &StoryTree) -> Option<u64> {
    let mut max_id: Option<u64> = None;
    for block in &story.blocks {
        let raw = match block {
            BlockNode::Paragraph(p) if !p.dirty => p.raw_xml.as_deref(),
            BlockNode::Table(t) if !t.is_dirty() => t.raw_xml.as_deref(),
            BlockNode::Opaque(o) => Some(o.raw_xml.as_str()),
            BlockNode::Paragraph(_) | BlockNode::Table(_) => None,
        };
        if let Some(xml) = raw {
            scan_xml_w_ids(xml, &mut max_id);
        }
    }
    max_id
}

fn scan_xml_w_ids(mut xml: &str, max_id: &mut Option<u64>) {
    const NEEDLE: &str = "w:id=\"";
    while let Some(pos) = xml.find(NEEDLE) {
        let Some(rest) = xml.get(pos + NEEDLE.len()..) else {
            break;
        };
        let Some(end) = rest.find('"') else {
            break;
        };
        if let Some(digits) = rest.get(..end)
            && let Ok(val) = digits.parse::<u64>()
        {
            *max_id = Some(max_id.map_or(val, |prev| prev.max(val)));
        }
        xml = rest.get(end + 1..).unwrap_or("");
    }
}

/// Serializes an [`EditableDoc`] to a DOCX package, preserving untouched parts and untouched XML
/// byte-for-byte.
pub(super) fn serialize_docx(doc: &EditableDoc) -> Result<Vec<u8>, EditableError> {
    if !doc.is_dirty() {
        return Ok(doc.original_bytes.to_vec());
    }

    let mut owned_parts: Vec<(String, Vec<u8>, bool)> = Vec::new();
    let mut ct_defaults: Vec<(&'static str, &'static str)> = Vec::new();
    let added_new_rels = collect_story_parts(doc, &mut owned_parts, &mut ct_defaults);
    collect_aux_and_content_type_parts(doc, &ct_defaults, added_new_rels, &mut owned_parts)?;

    if owned_parts.is_empty() {
        return Ok(doc.original_bytes.to_vec());
    }

    let changes: Vec<PartChange<'_>> = owned_parts
        .iter()
        .map(|(name, data, is_new)| {
            if *is_new {
                PartChange::Add {
                    name: name.as_str(),
                    data: data.as_slice(),
                }
            } else {
                PartChange::Replace {
                    name: name.as_str(),
                    data: data.as_slice(),
                }
            }
        })
        .collect();

    write_package(&doc.original_bytes, &changes, &Limits::default()).map_err(EditableError::Write)
}

/// Serializes every dirty story and any updated `.rels` / media parts, returning whether any
/// brand-new `.rels` part was added to the package.
fn collect_story_parts(
    doc: &EditableDoc,
    owned_parts: &mut Vec<(String, Vec<u8>, bool)>,
    ct_defaults: &mut Vec<(&'static str, &'static str)>,
) -> bool {
    let need_styles_rel = doc.styles_part.dirty && !doc.styles_part.has_rel_in_package;
    let need_numbering_rel = doc.numbering_part.dirty && !doc.numbering_part.has_rel_in_package;
    let mut added_new_rels = false;

    for story in doc.stories.values() {
        let story_dirty = story.is_dirty() || (story.is_main_body && doc.section_dirty);
        let story_needs_aux_rels = story.is_main_body && (need_styles_rel || need_numbering_rel);
        if !story_dirty && !story_needs_aux_rels {
            continue;
        }
        let mut ctx = ExportCtx::for_story(story);
        ctx.reserve_rel_ids(&doc.media_parts, story.story);
        if story_dirty {
            let xml = serialize_story(story, doc.section_dirty, &doc.page_setup, &mut ctx);
            collect_story_media(
                &doc.media_parts,
                story.story,
                &xml,
                &mut ctx,
                owned_parts,
                ct_defaults,
            );
            owned_parts.push((story.part_name.clone(), xml.into_bytes(), false));
        }
        if story.is_main_body {
            if need_styles_rel {
                ctx.alloc_rel(STYLES_REL_TYPE, &doc.styles_part.rel_target, false);
            }
            if need_numbering_rel {
                ctx.alloc_rel(NUMBERING_REL_TYPE, &doc.numbering_part.rel_target, false);
            }
        }
        if !ctx.new_rels.is_empty() {
            let (rels_name, rels_bytes, is_new) = build_updated_rels(story, &ctx.new_rels);
            added_new_rels |= is_new;
            owned_parts.push((rels_name, rels_bytes, is_new));
        }
    }
    added_new_rels
}

/// Emits referenced media parts and their `.rels` / `[Content_Types].xml` entries for `story`.
fn collect_story_media(
    media_parts: &[AddedMedia],
    story: super::StoryId,
    story_xml: &str,
    ctx: &mut ExportCtx,
    owned_parts: &mut Vec<(String, Vec<u8>, bool)>,
    ct_defaults: &mut Vec<(&'static str, &'static str)>,
) {
    for media in media_parts {
        if media.story != story {
            continue;
        }
        let needle = format!(r#"r:embed="{}""#, media.rel_id);
        if story_xml.contains(&needle) {
            ctx.push_fixed_rel(
                media.rel_id.clone(),
                IMAGE_REL_TYPE,
                media.rel_target.clone(),
            );
            owned_parts.push((media.part_name.clone(), media.data.to_vec(), true));
            ct_defaults.push((media.ext, media.content_type));
        }
    }
}

/// Emits dirty `word/styles.xml` / `word/numbering.xml` parts and updates `[Content_Types].xml`
/// when any brand-new part, media extension, or `.rels` part is added.
fn collect_aux_and_content_type_parts(
    doc: &EditableDoc,
    ct_defaults: &[(&str, &str)],
    added_new_rels: bool,
    owned_parts: &mut Vec<(String, Vec<u8>, bool)>,
) -> Result<(), EditableError> {
    let mut ct_overrides: Vec<(&str, &str)> = Vec::new();
    for (part, content_type) in [
        (&doc.styles_part, STYLES_CONTENT_TYPE),
        (&doc.numbering_part, NUMBERING_CONTENT_TYPE),
    ] {
        if part.dirty
            && let Some(bytes) = part.xml.as_deref()
        {
            let is_new = !part.existed_in_package;
            owned_parts.push((part.part_name.clone(), bytes.to_vec(), is_new));
            if is_new {
                ct_overrides.push((part.part_name.as_str(), content_type));
            }
        }
    }

    if !ct_defaults.is_empty() || !ct_overrides.is_empty() || added_new_rels {
        let pkg = Package::open(&doc.original_bytes, &Limits::default())
            .map_err(EditableError::Package)?;
        if let Some((ct_bytes, is_new)) = update_content_types_xml(
            pkg.part(CONTENT_TYPES_PART),
            ct_defaults,
            &ct_overrides,
            added_new_rels,
        ) {
            owned_parts.push((CONTENT_TYPES_PART.to_owned(), ct_bytes, is_new));
        }
    }
    Ok(())
}

/// Serializes a single paragraph node into `<w:p>...</w:p>` XML for incremental layout updates.
pub(super) fn serialize_single_paragraph(story: &StoryTree, para: &ParagraphNode) -> String {
    if !para.dirty
        && let Some(raw) = &para.raw_xml
    {
        return raw.clone();
    }
    let mut ctx = ExportCtx::for_story(story);
    let mut out = String::new();
    write_paragraph(para, &mut ctx, &mut out);
    out
}

/// Serializes a single table node into `<w:tbl>...</w:tbl>` XML for incremental layout updates,
/// as the story's part holds it.
pub(super) fn serialize_single_table(story: &StoryTree, table: &TableNode) -> String {
    if !table.is_dirty()
        && let Some(raw) = &table.raw_xml
    {
        return raw.clone();
    }
    let mut ctx = ExportCtx::for_story(story);
    let mut out = String::new();
    write_table(table, &mut ctx, &mut out);
    out
}

/// Serializes paragraphs as a standalone OOXML fragment for internal clipboard export.
pub(super) fn serialize_ooxml_fragment(paragraphs: &[ParagraphNode]) -> String {
    let mut ctx = ExportCtx {
        next_rev_id: 0,
        used_rel_ids: BTreeSet::new(),
        new_rels: Vec::new(),
    };
    let mut out = String::new();
    for para in paragraphs {
        write_paragraph(para, &mut ctx, &mut out);
    }
    out
}

/// Serializes `<w:rPr>` for tracked property-change snapshots.
pub(super) fn serialize_run_props_xml(props: &RunProps) -> String {
    let mut ctx = ExportCtx {
        next_rev_id: 0,
        used_rel_ids: BTreeSet::new(),
        new_rels: Vec::new(),
    };
    let mut out = String::new();
    write_run_props(props, &mut ctx, &mut out);
    if out.is_empty() {
        "<w:rPr/>".to_owned()
    } else {
        out
    }
}

/// Serializes `<w:pPr>` for tracked property-change snapshots.
pub(super) fn serialize_para_props_xml(props: &ParagraphProps) -> String {
    let mut ctx = ExportCtx {
        next_rev_id: 0,
        used_rel_ids: BTreeSet::new(),
        new_rels: Vec::new(),
    };
    let mut out = String::new();
    write_para_props(props, &mut ctx, &mut out);
    if out.is_empty() {
        "<w:pPr/>".to_owned()
    } else {
        out
    }
}

/// Serializes one dirty story part (`word/document.xml`, header, or footer).
fn serialize_story(
    story: &StoryTree,
    section_dirty: bool,
    page_setup: &PageSetup,
    ctx: &mut ExportCtx,
) -> String {
    let mut body_xml = String::new();
    for block in &story.blocks {
        match block {
            BlockNode::Paragraph(para) => {
                if !para.dirty
                    && let Some(raw) = &para.raw_xml
                {
                    body_xml.push_str(raw);
                } else {
                    write_paragraph(para, ctx, &mut body_xml);
                }
            }
            BlockNode::Table(table) => {
                if !table.is_dirty()
                    && let Some(raw) = &table.raw_xml
                {
                    body_xml.push_str(raw);
                } else {
                    write_table(table, ctx, &mut body_xml);
                }
            }
            BlockNode::Opaque(opaque) => body_xml.push_str(&opaque.raw_xml),
        }
    }
    if story.is_main_body {
        write_sect_pr(page_setup, section_dirty, &mut body_xml);
    }
    let prefix = if !ctx.new_rels.is_empty() && !story.prefix_xml.contains("xmlns:r=") {
        inject_rel_namespace(&story.prefix_xml)
    } else {
        story.prefix_xml.clone()
    };
    format!("{prefix}{body_xml}{}", story.suffix_xml)
}

/// Ensures the root element declares `xmlns:r` when newly minted hyperlinks use `r:id`.
fn inject_rel_namespace(prefix: &str) -> String {
    if let Some(pos) = prefix.find("<w:document")
        && let Some(rel_end) = prefix.get(pos..).and_then(|s| s.find('>'))
    {
        let insert_at = pos + rel_end;
        let head = prefix.get(..insert_at).unwrap_or("");
        let tail = prefix.get(insert_at..).unwrap_or("");
        return format!(r#"{head} xmlns:r="{R}"{tail}"#);
    }
    prefix.to_owned()
}

/// Appends new `<Relationship>` entries (hyperlinks, styles, numbering) to the story's `.rels`
/// part.
fn build_updated_rels(story: &StoryTree, new_rels: &[NewRel]) -> (String, Vec<u8>, bool) {
    let mut entries = String::new();
    for rel in new_rels {
        let target = escaped(&rel.target);
        let mode = if rel.external {
            r#" TargetMode="External""#
        } else {
            ""
        };
        let _ = write!(
            entries,
            r#"<Relationship Id="{}" Type="{}" Target="{target}"{mode}/>"#,
            rel.id, rel.rel_type
        );
    }
    if let (Some(name), Some(raw)) = (&story.rels_part_name, &story.raw_rels_xml) {
        if let Ok(doc) =
            Document::parse_with_aliases(raw.as_bytes(), &XmlLimits::default(), STRICT_ALIASES)
            && let Ok(root) = doc.root()
            && let Some((prefix, suffix)) = split_before_root_close(&doc, raw, root)
        {
            return (
                name.clone(),
                format!("{prefix}{entries}{suffix}").into_bytes(),
                false,
            );
        }
        if let Some(close) = raw.rfind("</Relationships>") {
            let head = raw.get(..close).unwrap_or(raw);
            let tail = raw.get(close..).unwrap_or("</Relationships>");
            let updated = format!("{head}{entries}{tail}");
            return (name.clone(), updated.into_bytes(), false);
        }
    }
    let rels_name = default_rels_part_name(&story.part_name);
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{RELATIONSHIPS_NAMESPACE}">{entries}</Relationships>"#
    );
    (rels_name, xml.into_bytes(), true)
}

/// Computes the OPC `.rels` path for a part (e.g. `word/document.xml` -> `word/_rels/document.xml.rels`).
fn default_rels_part_name(part_name: &str) -> String {
    if let Some((dir, file)) = part_name.rsplit_once('/') {
        format!("{dir}/_rels/{file}.rels")
    } else {
        format!("_rels/{part_name}.rels")
    }
}

/// Serializes an editable [`TableNode`] in strict ECMA-376 `CT_Tbl` / `CT_TblPr` child order.
fn write_table(table: &TableNode, ctx: &mut ExportCtx, out: &mut String) {
    let total_width: i32 = table.col_widths_twips.iter().copied().sum();
    let border_sz = crate::params::EDITOR_TABLE_BORDER_SZ_EIGHTHS;
    let margin_v = crate::params::EDITOR_TABLE_CELL_MARGIN_VERTICAL_TWIPS;
    let margin_h = length_to_twips_i32(crate::params::NORMAL_TABLE_SIDE_MARGIN);
    let _ = write!(
        out,
        concat!(
            r#"<w:tbl><w:tblPr>"#,
            r#"<w:tblW w:w="{total_width}" w:type="dxa"/>"#,
            r#"<w:tblBorders>"#,
            r#"<w:top w:val="single" w:sz="{border_sz}" w:space="0" w:color="BFBFBF"/>"#,
            r#"<w:left w:val="single" w:sz="{border_sz}" w:space="0" w:color="BFBFBF"/>"#,
            r#"<w:bottom w:val="single" w:sz="{border_sz}" w:space="0" w:color="BFBFBF"/>"#,
            r#"<w:right w:val="single" w:sz="{border_sz}" w:space="0" w:color="BFBFBF"/>"#,
            r#"<w:insideH w:val="single" w:sz="{border_sz}" w:space="0" w:color="BFBFBF"/>"#,
            r#"<w:insideV w:val="single" w:sz="{border_sz}" w:space="0" w:color="BFBFBF"/>"#,
            r#"</w:tblBorders>"#,
            r#"<w:tblCellMar>"#,
            r#"<w:top w:w="{margin_v}" w:type="dxa"/>"#,
            r#"<w:left w:w="{margin_h}" w:type="dxa"/>"#,
            r#"<w:bottom w:w="{margin_v}" w:type="dxa"/>"#,
            r#"<w:right w:w="{margin_h}" w:type="dxa"/>"#,
            r#"</w:tblCellMar>"#,
            r#"</w:tblPr><w:tblGrid>"#,
        ),
        total_width = total_width,
        border_sz = border_sz,
        margin_v = margin_v,
        margin_h = margin_h,
    );
    for &w in &table.col_widths_twips {
        let _ = write!(out, r#"<w:gridCol w:w="{w}"/>"#);
    }
    out.push_str("</w:tblGrid>");
    for row in &table.rows {
        out.push_str("<w:tr>");
        for cell in &row.cells {
            let _ = write!(
                out,
                r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/></w:tcPr>"#,
                cell.width_twips
            );
            if cell.paragraphs.is_empty() {
                out.push_str("<w:p/>");
            } else {
                for para in &cell.paragraphs {
                    if !para.dirty
                        && let Some(raw) = &para.raw_xml
                    {
                        out.push_str(raw);
                    } else {
                        write_paragraph(para, ctx, out);
                    }
                }
            }
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
}

/// Serializes a dirty [`ParagraphNode`] in strict OOXML XSD child order.
fn write_paragraph(para: &ParagraphNode, ctx: &mut ExportCtx, out: &mut String) {
    if para.props.is_empty() && para.children.is_empty() {
        out.push_str("<w:p/>");
        return;
    }
    out.push_str("<w:p>");
    write_para_props(&para.props, ctx, out);
    for child in &para.children {
        write_inline(child, ctx, out);
    }
    out.push_str("</w:p>");
}

/// Serializes `<w:pPr>` in strict `CT_PPr` XSD element sequence, interleaving preserved
/// unmodeled child elements in schema order.
fn write_para_props(props: &ParagraphProps, ctx: &mut ExportCtx, out: &mut String) {
    if props.is_empty() {
        return;
    }
    let preserved = props.preserved.as_deref();
    let mut items: Vec<(usize, String)> = Vec::new();
    if let Some(style) = &props.style_id {
        items.push((
            ct_ppr_rank("pStyle"),
            format!(r#"<w:pStyle w:val="{}"/>"#, escaped(style)),
        ));
    }
    collect_para_pagination(props, &mut items);
    collect_para_num_pr(props, preserved, &mut items);
    collect_para_tabs(props, preserved, &mut items);
    collect_para_spacing(props, preserved, &mut items);
    collect_para_indents(props, preserved, &mut items);
    collect_para_alignment_and_tail(props, preserved, ctx, &mut items);
    for extra in &props.raw_extras {
        items.push((ct_ppr_rank(xml_local_name(extra)), extra.clone()));
    }
    write_ranked_block("w:pPr", items, out);
}

/// Emits `<tag>...</tag>` sorted by ECMA-376 XSD child rank when `items` is non-empty.
fn write_ranked_block(tag: &str, mut items: Vec<(usize, String)>, out: &mut String) {
    if items.is_empty() {
        return;
    }
    items.sort_by_key(|(rank, _)| *rank);
    let _ = write!(out, "<{tag}>");
    for (_, xml) in items {
        out.push_str(&xml);
    }
    let _ = write!(out, "</{tag}>");
}

/// Collects `<w:jc>`, paragraph-mark `<w:rPr>`, and `<w:pPrChange>` inside `<w:pPr>`.
fn collect_para_alignment_and_tail(
    props: &ParagraphProps,
    preserved: Option<&super::nodes::PreservedParaXml>,
    ctx: &mut ExportCtx,
    items: &mut Vec<(usize, String)>,
) {
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.jc.as_ref())
        && *saved == props.alignment
    {
        items.push((ct_ppr_rank("jc"), raw_xml.clone()));
    } else if let Some(align) = props.alignment {
        items.push((
            ct_ppr_rank("jc"),
            format!(r#"<w:jc w:val="{}"/>"#, align.xml_val()),
        ));
    }
    if let Some(mark_rpr) = &props.mark_run_props {
        let mut buf = String::new();
        write_run_props(mark_rpr, ctx, &mut buf);
        if !buf.is_empty() {
            items.push((ct_ppr_rank("rPr"), buf));
        }
    }
    if let Some(change) = &props.ppr_change {
        let mut buf = String::new();
        write_prop_change("w:pPrChange", change, ctx, &mut buf);
        items.push((ct_ppr_rank("pPrChange"), buf));
    }
}

/// Collects pagination control elements inside `<w:pPr>`.
fn collect_para_pagination(props: &ParagraphProps, items: &mut Vec<(usize, String)>) {
    if props.keep_with_next {
        items.push((ct_ppr_rank("keepNext"), "<w:keepNext/>".to_owned()));
    }
    if props.keep_lines_together {
        items.push((ct_ppr_rank("keepLines"), "<w:keepLines/>".to_owned()));
    }
    if props.page_break_before {
        items.push((
            ct_ppr_rank("pageBreakBefore"),
            "<w:pageBreakBefore/>".to_owned(),
        ));
    }
    if let Some(widow) = props.widow_control {
        let xml = if widow {
            "<w:widowControl/>"
        } else {
            r#"<w:widowControl w:val="0"/>"#
        };
        items.push((ct_ppr_rank("widowControl"), xml.to_owned()));
    }
}

/// Collects `<w:numPr>` inside `<w:pPr>`, reusing raw XML when untouched.
fn collect_para_num_pr(
    props: &ParagraphProps,
    preserved: Option<&super::nodes::PreservedParaXml>,
    items: &mut Vec<(usize, String)>,
) {
    let cur = NumPrSnapshot {
        num_id: props.num_id,
        num_level: props.num_level,
    };
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.num_pr.as_ref())
        && *saved == cur
    {
        items.push((ct_ppr_rank("numPr"), raw_xml.clone()));
        return;
    }
    if let Some(num_id) = props.num_id {
        let level = props
            .num_level
            .unwrap_or(0)
            .min(super::nodes::max_list_level());
        items.push((
            ct_ppr_rank("numPr"),
            format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num_id}"/></w:numPr>"#),
        ));
    }
}

/// Collects `<w:tabs>` inside `<w:pPr>`, reusing raw XML when untouched.
fn collect_para_tabs(
    props: &ParagraphProps,
    preserved: Option<&super::nodes::PreservedParaXml>,
    items: &mut Vec<(usize, String)>,
) {
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.tabs.as_ref())
        && *saved == props.tab_stops
    {
        items.push((ct_ppr_rank("tabs"), raw_xml.clone()));
        return;
    }
    if props.tab_stops.is_empty() {
        return;
    }
    let mut buf = String::from("<w:tabs>");
    for tab in &props.tab_stops {
        let _ = write!(
            buf,
            r#"<w:tab w:val="{}" w:pos="{}"/>"#,
            tab.kind.xml_val(),
            tab.position_twips
        );
    }
    buf.push_str("</w:tabs>");
    items.push((ct_ppr_rank("tabs"), buf));
}

/// Collects `<w:spacing>` inside `<w:pPr>`, reusing raw XML when untouched.
fn collect_para_spacing(
    props: &ParagraphProps,
    preserved: Option<&super::nodes::PreservedParaXml>,
    items: &mut Vec<(usize, String)>,
) {
    let cur = SpacingSnapshot {
        before: props.space_before_twips,
        after: props.space_after_twips,
        line: props.line_spacing,
    };
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.spacing.as_ref())
        && *saved == cur
    {
        items.push((ct_ppr_rank("spacing"), raw_xml.clone()));
        return;
    }
    if props.space_before_twips.is_none()
        && props.space_after_twips.is_none()
        && props.line_spacing.is_none()
    {
        return;
    }
    let mut buf = String::from("<w:spacing");
    if let Some(before) = props.space_before_twips {
        let _ = write!(buf, r#" w:before="{before}""#);
    }
    if let Some(after) = props.space_after_twips {
        let _ = write!(buf, r#" w:after="{after}""#);
    }
    if let Some(spacing) = props.line_spacing {
        let (line, rule) = match spacing {
            LineSpacing::Auto { lines_240 } => (lines_240, "auto"),
            LineSpacing::AtLeast { twips } => (twips, "atLeast"),
            LineSpacing::Exact { twips } => (twips, "exact"),
        };
        let _ = write!(buf, r#" w:line="{line}" w:lineRule="{rule}""#);
    }
    buf.push_str("/>");
    items.push((ct_ppr_rank("spacing"), buf));
}

/// Collects `<w:ind>` inside `<w:pPr>`, reusing raw XML when untouched.
fn collect_para_indents(
    props: &ParagraphProps,
    preserved: Option<&super::nodes::PreservedParaXml>,
    items: &mut Vec<(usize, String)>,
) {
    let cur = IndentSnapshot {
        left: props.indent_left_twips,
        right: props.indent_right_twips,
        first_line: props.indent_first_line_twips,
    };
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.ind.as_ref())
        && *saved == cur
    {
        items.push((ct_ppr_rank("ind"), raw_xml.clone()));
        return;
    }
    if props.indent_left_twips.is_none()
        && props.indent_right_twips.is_none()
        && props.indent_first_line_twips.is_none()
    {
        return;
    }
    let mut buf = String::from("<w:ind");
    if let Some(left) = props.indent_left_twips {
        let _ = write!(buf, r#" w:left="{left}""#);
    }
    if let Some(right) = props.indent_right_twips {
        let _ = write!(buf, r#" w:right="{right}""#);
    }
    if let Some(first) = props.indent_first_line_twips {
        if first >= 0 {
            let _ = write!(buf, r#" w:firstLine="{first}""#);
        } else {
            let _ = write!(buf, r#" w:hanging="{}""#, first.unsigned_abs());
        }
    }
    buf.push_str("/>");
    items.push((ct_ppr_rank("ind"), buf));
}

/// Serializes one [`InlineNode`].
fn write_inline(node: &InlineNode, ctx: &mut ExportCtx, out: &mut String) {
    match node {
        InlineNode::Run(run) => write_run(run, false, ctx, out),
        InlineNode::Break { kind, props } => write_break(*kind, props, ctx, out),
        InlineNode::Hyperlink(link) => write_hyperlink(link, ctx, out),
        InlineNode::TrackedInsert(tr) => write_tracked("w:ins", tr, false, ctx, out),
        InlineNode::TrackedDelete(tr) => write_tracked("w:del", tr, true, ctx, out),
        InlineNode::Opaque(opaque) => out.push_str(&opaque.raw_xml),
    }
}

/// Serializes `<w:r>` with `<w:t>` or `<w:delText>`.
fn write_run(run: &RunNode, is_delete: bool, ctx: &mut ExportCtx, out: &mut String) {
    out.push_str("<w:r>");
    write_run_props(&run.props, ctx, out);
    if !run.text.is_empty() {
        let tag = if is_delete { "w:delText" } else { "w:t" };
        let _ = write!(
            out,
            r#"<{tag} xml:space="preserve">{}</{tag}>"#,
            escaped(&run.text)
        );
    }
    out.push_str("</w:r>");
}

/// Serializes a break or tab run (`<w:br/>`, `<w:br w:type="page"/>`, `<w:br w:type="column"/>`,
/// `<w:tab/>`).
fn write_break(kind: BreakKind, props: &RunProps, ctx: &mut ExportCtx, out: &mut String) {
    out.push_str("<w:r>");
    write_run_props(props, ctx, out);
    match kind {
        BreakKind::Line => out.push_str("<w:br/>"),
        BreakKind::Page => out.push_str(r#"<w:br w:type="page"/>"#),
        BreakKind::Column => out.push_str(r#"<w:br w:type="column"/>"#),
        BreakKind::Tab => out.push_str("<w:tab/>"),
    }
    out.push_str("</w:r>");
}

/// Serializes `<w:hyperlink>` (external URL via `r:id` or internal bookmark via `w:anchor`).
fn write_hyperlink(link: &HyperlinkNode, ctx: &mut ExportCtx, out: &mut String) {
    out.push_str("<w:hyperlink");
    if let Some(anchor) = link.url.strip_prefix('#') {
        let _ = write!(out, r#" w:anchor="{}""#, escaped(anchor));
    } else {
        let rel_id = link
            .rel_id
            .clone()
            .unwrap_or_else(|| ctx.alloc_hyperlink_rel(&link.url));
        let _ = write!(out, r#" r:id="{}""#, escaped(&rel_id));
    }
    if let Some(tooltip) = &link.tooltip {
        let _ = write!(out, r#" w:tooltip="{}""#, escaped(tooltip));
    }
    out.push('>');
    for run in &link.runs {
        write_run(run, false, ctx, out);
    }
    out.push_str("</w:hyperlink>");
}

/// Serializes `<w:ins>` or `<w:del>`, minting a transient sequential `w:id` and omitting
/// absent `w:author`/`w:date` attributes.
fn write_tracked(
    tag: &str,
    tr: &TrackedRunNode,
    is_delete: bool,
    ctx: &mut ExportCtx,
    out: &mut String,
) {
    let id = ctx.mint_rev_id();
    let _ = write!(out, r#"<{tag} w:id="{id}""#);
    if !tr.author.is_empty() {
        let _ = write!(out, r#" w:author="{}""#, escaped(&tr.author));
    }
    if !tr.date.is_empty() {
        let _ = write!(out, r#" w:date="{}""#, escaped(&tr.date));
    }
    out.push('>');
    for run in &tr.runs {
        write_run(run, is_delete, ctx, out);
    }
    let _ = write!(out, "</{tag}>");
}

/// Serializes `<w:rPr>` in strict `CT_RPr` XSD element sequence, interleaving preserved
/// unmodeled child elements in schema order.
fn write_run_props(props: &RunProps, ctx: &mut ExportCtx, out: &mut String) {
    if props.is_empty() {
        return;
    }
    let preserved = props.preserved.as_deref();
    let mut items: Vec<(usize, String)> = Vec::new();
    collect_run_font_and_emphasis(props, preserved, &mut items);
    collect_run_color_and_size(props, preserved, &mut items);
    collect_run_highlight_and_script(props, preserved, &mut items);
    if let Some(change) = &props.rpr_change {
        let mut buf = String::new();
        write_prop_change("w:rPrChange", change, ctx, &mut buf);
        items.push((ct_rpr_rank("rPrChange"), buf));
    }
    for extra in &props.raw_extras {
        items.push((ct_rpr_rank(xml_local_name(extra)), extra.clone()));
    }
    write_ranked_block("w:rPr", items, out);
}

/// Collects style, font, bold, italic, and strikethrough children of `<w:rPr>`.
fn collect_run_font_and_emphasis(
    props: &RunProps,
    preserved: Option<&super::nodes::PreservedRunXml>,
    items: &mut Vec<(usize, String)>,
) {
    if let Some(style) = &props.style_id {
        items.push((
            ct_rpr_rank("rStyle"),
            format!(r#"<w:rStyle w:val="{}"/>"#, escaped(style)),
        ));
    }
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.rfonts.as_ref())
        && *saved == props.font_family
    {
        items.push((ct_rpr_rank("rFonts"), raw_xml.clone()));
    } else if let Some(font) = &props.font_family {
        let f = escaped(font);
        items.push((
            ct_rpr_rank("rFonts"),
            format!(r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:cs="{f}"/>"#),
        ));
    }
    collect_on_off(
        "b",
        "w:b",
        props.bold,
        preserved.and_then(|p| p.bold.as_ref()),
        items,
    );
    collect_on_off(
        "i",
        "w:i",
        props.italic,
        preserved.and_then(|p| p.italic.as_ref()),
        items,
    );
    collect_on_off(
        "strike",
        "w:strike",
        props.strike,
        preserved.and_then(|p| p.strike.as_ref()),
        items,
    );
}

/// Collects color and font-size children of `<w:rPr>`.
fn collect_run_color_and_size(
    props: &RunProps,
    preserved: Option<&super::nodes::PreservedRunXml>,
    items: &mut Vec<(usize, String)>,
) {
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.color.as_ref())
        && *saved == props.color_hex
    {
        items.push((ct_rpr_rank("color"), raw_xml.clone()));
    } else if let Some(color) = &props.color_hex {
        items.push((
            ct_rpr_rank("color"),
            format!(r#"<w:color w:val="{}"/>"#, escaped(color)),
        ));
    }
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.sz.as_ref())
        && *saved == props.font_size_half_pt
    {
        items.push((ct_rpr_rank("sz"), raw_xml.clone()));
    } else if let Some(sz) = props.font_size_half_pt {
        items.push((ct_rpr_rank("sz"), format!(r#"<w:sz w:val="{sz}"/>"#)));
    }
}

/// Collects highlight, underline, and vertical alignment children of `<w:rPr>`.
fn collect_run_highlight_and_script(
    props: &RunProps,
    preserved: Option<&super::nodes::PreservedRunXml>,
    items: &mut Vec<(usize, String)>,
) {
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.highlight.as_ref())
        && *saved == props.highlight
    {
        items.push((ct_rpr_rank("highlight"), raw_xml.clone()));
    } else if let Some(hl) = props.highlight {
        items.push((
            ct_rpr_rank("highlight"),
            format!(r#"<w:highlight w:val="{}"/>"#, hl.xml_val()),
        ));
    }
    if let Some((saved, raw_xml)) = preserved.and_then(|p| p.underline.as_ref())
        && *saved == props.underline
    {
        items.push((ct_rpr_rank("u"), raw_xml.clone()));
    } else if let Some(u) = props.underline {
        let val = if u { "single" } else { "none" };
        items.push((ct_rpr_rank("u"), format!(r#"<w:u w:val="{val}"/>"#)));
    }
    if let Some(va) = props.vertical_align {
        let val = match va {
            VerticalAlign::Baseline => "baseline",
            VerticalAlign::Superscript => "superscript",
            VerticalAlign::Subscript => "subscript",
        };
        items.push((
            ct_rpr_rank("vertAlign"),
            format!(r#"<w:vertAlign w:val="{val}"/>"#),
        ));
    }
}

/// Collects an on/off toggle element (`<w:b/>` or `<w:b w:val="0"/>`), reusing raw XML if unchanged.
fn collect_on_off(
    local: &str,
    tag: &str,
    value: Option<bool>,
    preserved: Option<&(Option<bool>, String)>,
    items: &mut Vec<(usize, String)>,
) {
    if let Some((saved, raw_xml)) = preserved
        && *saved == value
    {
        items.push((ct_rpr_rank(local), raw_xml.clone()));
        return;
    }
    if let Some(on) = value {
        let xml = if on {
            format!("<{tag}/>")
        } else {
            format!(r#"<{tag} w:val="0"/>"#)
        };
        items.push((ct_rpr_rank(local), xml));
    }
}

/// Extracts the local element name from a serialized XML element string (`<w:lang .../>` -> `"lang"`).
pub(super) fn xml_local_name(xml: &str) -> &str {
    let rest = xml.trim_start().strip_prefix('<').unwrap_or("");
    let name_end = rest
        .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        .unwrap_or(rest.len());
    let qname = rest.get(..name_end).unwrap_or("");
    qname.rsplit_once(':').map_or(qname, |(_, local)| local)
}

/// ECMA-376 Part 1 `CT_PPr` child elements before trailing `rPr`/`sectPr`/`pPrChange` (17.3.1.26).
const CT_PPR_BASE_ORDER: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
];

/// Trailing `CT_PPr` elements emitted after any unknown base extensions.
const CT_PPR_TAIL_ORDER: &[&str] = &["rPr", "sectPr", "pPrChange"];

/// ECMA-376 Part 1 `CT_PPr` child element sequence rank (17.3.1.26).
fn ct_ppr_rank(local: &str) -> usize {
    if let Some(pos) = CT_PPR_BASE_ORDER.iter().position(|&name| name == local) {
        return pos;
    }
    if let Some(pos) = CT_PPR_TAIL_ORDER.iter().position(|&name| name == local) {
        return CT_PPR_BASE_ORDER.len() + 1 + pos;
    }
    CT_PPR_BASE_ORDER.len()
}

/// ECMA-376 Part 1 `CT_RPr` child elements before trailing `rPrChange` (17.3.2.28).
const CT_RPR_BASE_ORDER: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
];

/// ECMA-376 Part 1 `CT_RPr` child element sequence rank (17.3.2.28).
fn ct_rpr_rank(local: &str) -> usize {
    if let Some(pos) = CT_RPR_BASE_ORDER.iter().position(|&name| name == local) {
        return pos;
    }
    if local == "rPrChange" {
        return CT_RPR_BASE_ORDER.len() + 1;
    }
    CT_RPR_BASE_ORDER.len()
}

/// Writes `<w:rPrChange>` or `<w:pPrChange>` with a freshly minted transient `w:id`.
fn write_prop_change(tag: &str, change: &PropertyChange, ctx: &mut ExportCtx, out: &mut String) {
    let id = ctx.mint_rev_id();
    let _ = write!(out, r#"<{tag} w:id="{id}""#);
    if !change.author.is_empty() {
        let _ = write!(out, r#" w:author="{}""#, escaped(&change.author));
    }
    if !change.date.is_empty() {
        let _ = write!(out, r#" w:date="{}""#, escaped(&change.date));
    }
    let _ = write!(out, ">{}</{tag}>", change.prior_xml);
}

/// Partition of preserved `<w:sectPr>` children in ECMA-376 `CT_SectPr` order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SectPrGroup {
    BeforePgSz,
    BeforeCols,
    Cols,
    AfterCols,
}

/// Writes all preserved `<w:sectPr>` extras matching schema partition `group`.
fn write_sect_extras(extras: &[String], group: SectPrGroup, out: &mut String) {
    for extra in extras {
        if sect_pr_group(extra) == group {
            out.push_str(extra);
        }
    }
}

/// Writes `<w:cols>` from preserved untouched extras or `PageSetup::columns`.
fn write_sect_cols(setup: &PageSetup, out: &mut String) {
    if let Some(cols_xml) = setup
        .raw_extras
        .iter()
        .find(|extra| xml_local_name(extra) == "cols")
    {
        out.push_str(cols_xml);
    } else if setup.columns > 1 {
        let _ = write!(
            out,
            r#"<w:cols w:num="{}" w:space="{}"/>"#,
            setup.columns, setup.column_space_twips
        );
    } else {
        let _ = write!(out, r#"<w:cols w:space="{}"/>"#, setup.column_space_twips);
    }
}

/// Serializes `<w:sectPr>`, keeping untouched XML byte-identical or preserving `CT_SectPr` order.
fn write_sect_pr(setup: &PageSetup, section_dirty: bool, out: &mut String) {
    if !section_dirty {
        if let Some(raw) = &setup.raw_xml {
            out.push_str(raw);
        }
        return;
    }
    out.push_str("<w:sectPr>");
    write_sect_extras(&setup.raw_extras, SectPrGroup::BeforePgSz, out);
    let orient = if setup.orientation == PageOrientation::Landscape {
        r#" w:orient="landscape""#
    } else {
        ""
    };
    let _ = write!(
        out,
        r#"<w:pgSz w:w="{}" w:h="{}"{orient}/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="{}" w:footer="{}" w:gutter="0"/>"#,
        setup.width_twips,
        setup.height_twips,
        setup.margin_top_twips,
        setup.margin_right_twips,
        setup.margin_bottom_twips,
        setup.margin_left_twips,
        setup.header_twips,
        setup.footer_twips,
    );
    write_sect_extras(&setup.raw_extras, SectPrGroup::BeforeCols, out);
    write_sect_cols(setup, out);
    write_sect_extras(&setup.raw_extras, SectPrGroup::AfterCols, out);
    out.push_str("</w:sectPr>");
}

fn sect_pr_group(xml: &str) -> SectPrGroup {
    match xml_local_name(xml) {
        "headerReference" | "footerReference" | "footnotePr" | "endnotePr" | "type" => {
            SectPrGroup::BeforePgSz
        }
        "paperSrc" | "pgBorders" | "lnNumType" | "pgNumType" => SectPrGroup::BeforeCols,
        "cols" => SectPrGroup::Cols,
        _ => SectPrGroup::AfterCols,
    }
}
