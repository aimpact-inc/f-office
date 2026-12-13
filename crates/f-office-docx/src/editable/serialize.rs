//! Selective lossless OOXML serializer and ZIP passthrough for [`super::EditableDoc`].
//!
//! Untouched paragraphs, opaque blocks, and untouched package parts stay byte-for-byte identical
//! to the source archive. Transient revision IDs (`w:id`) and new hyperlink relationship IDs
//! (`rIdN`) are minted deterministically only during export.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use f_office_opc::{Limits, PartChange, RELATIONSHIPS_NAMESPACE, write_package};
use f_office_xml::escaped;

use super::nodes::{
    BlockNode, BreakKind, HyperlinkNode, InlineNode, LineSpacing, PageOrientation, PageSetup,
    ParagraphNode, ParagraphProps, PropertyChange, RunNode, RunProps, TrackedRunNode,
    VerticalAlign,
};
use super::{EditableDoc, EditableError, StoryTree};
use crate::ns::R;

/// Relationship type URI for external hyperlinks.
const HYPERLINK_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

/// Export state for minting transient revision IDs and hyperlink relationship IDs on demand.
struct ExportCtx {
    next_rev_id: u64,
    used_rel_ids: BTreeSet<String>,
    new_rels: Vec<(String, String)>,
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

    fn alloc_hyperlink_rel(&mut self, url: &str) -> String {
        if let Some((existing_id, _)) = self.new_rels.iter().find(|(_, target)| target == url) {
            return existing_id.clone();
        }
        let mut n = 1_u64;
        loop {
            let candidate = format!("rId{n}");
            if self.used_rel_ids.insert(candidate.clone()) {
                self.new_rels.push((candidate.clone(), url.to_owned()));
                return candidate;
            }
            n += 1;
        }
    }
}

/// Scans preserved raw XML blocks in `story` for the largest existing `w:id="..."` integer so
/// newly minted tracked-revision IDs never collide with untouched revisions.
fn max_existing_revision_id(story: &StoryTree) -> Option<u64> {
    let mut max_id: Option<u64> = None;
    for block in &story.blocks {
        let raw = match block {
            BlockNode::Paragraph(p) if !p.dirty => p.raw_xml.as_deref(),
            BlockNode::Opaque(o) => Some(o.raw_xml.as_str()),
            BlockNode::Paragraph(_) => None,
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
    for story in doc.stories.values() {
        let story_dirty = story.is_dirty() || (story.is_main_body && doc.section_dirty);
        if !story_dirty {
            continue;
        }
        let mut ctx = ExportCtx::for_story(story);
        let xml = serialize_story(story, doc.section_dirty, &doc.page_setup, &mut ctx);
        owned_parts.push((story.part_name.clone(), xml.into_bytes(), false));
        if !ctx.new_rels.is_empty() {
            let (rels_name, rels_bytes, is_new) = build_updated_rels(story, &ctx.new_rels);
            owned_parts.push((rels_name, rels_bytes, is_new));
        }
    }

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

/// Appends new external hyperlink `<Relationship>` entries to the story's `.rels` part.
fn build_updated_rels(story: &StoryTree, new_rels: &[(String, String)]) -> (String, Vec<u8>, bool) {
    let mut entries = String::new();
    for (id, url) in new_rels {
        let escaped_url = escaped(url);
        let _ = write!(
            entries,
            r#"<Relationship Id="{id}" Type="{HYPERLINK_REL_TYPE}" Target="{escaped_url}" TargetMode="External"/>"#
        );
    }
    if let (Some(name), Some(raw)) = (&story.rels_part_name, &story.raw_rels_xml)
        && let Some(close) = raw.rfind("</Relationships>")
    {
        let head = raw.get(..close).unwrap_or(raw);
        let tail = raw.get(close..).unwrap_or("</Relationships>");
        let updated = format!("{head}{entries}{tail}");
        return (name.clone(), updated.into_bytes(), false);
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

/// Serializes `<w:pPr>` in strict `CT_PPr` XSD element sequence.
fn write_para_props(props: &ParagraphProps, ctx: &mut ExportCtx, out: &mut String) {
    if props.is_empty() {
        return;
    }
    out.push_str("<w:pPr>");
    if let Some(style) = &props.style_id {
        let _ = write!(out, r#"<w:pStyle w:val="{}"/>"#, escaped(style));
    }
    write_para_pagination(props, out);
    write_para_num_pr(props, out);
    write_para_tabs(props, out);
    write_para_spacing(props, out);
    write_para_indents(props, out);
    if let Some(align) = props.alignment {
        let _ = write!(out, r#"<w:jc w:val="{}"/>"#, align.xml_val());
    }
    if let Some(mark_rpr) = &props.mark_run_props {
        write_run_props(mark_rpr, ctx, out);
    }
    if let Some(change) = &props.ppr_change {
        write_prop_change("w:pPrChange", change, ctx, out);
    }
    out.push_str("</w:pPr>");
}

/// Writes pagination control flags inside `<w:pPr>`.
fn write_para_pagination(props: &ParagraphProps, out: &mut String) {
    if props.keep_with_next {
        out.push_str("<w:keepNext/>");
    }
    if props.keep_lines_together {
        out.push_str("<w:keepLines/>");
    }
    if props.page_break_before {
        out.push_str("<w:pageBreakBefore/>");
    }
    if let Some(widow) = props.widow_control {
        if widow {
            out.push_str("<w:widowControl/>");
        } else {
            out.push_str(r#"<w:widowControl w:val="0"/>"#);
        }
    }
}

/// Writes `<w:numPr>` inside `<w:pPr>`.
fn write_para_num_pr(props: &ParagraphProps, out: &mut String) {
    if let Some(num_id) = props.num_id {
        let level = props
            .num_level
            .unwrap_or(0)
            .min(super::nodes::max_list_level());
        let _ = write!(
            out,
            r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num_id}"/></w:numPr>"#
        );
    }
}

/// Writes `<w:tabs>` inside `<w:pPr>`.
fn write_para_tabs(props: &ParagraphProps, out: &mut String) {
    if props.tab_stops.is_empty() {
        return;
    }
    out.push_str("<w:tabs>");
    for tab in &props.tab_stops {
        let _ = write!(
            out,
            r#"<w:tab w:val="{}" w:pos="{}"/>"#,
            tab.kind.xml_val(),
            tab.position_twips
        );
    }
    out.push_str("</w:tabs>");
}

/// Writes `<w:spacing>` inside `<w:pPr>`.
fn write_para_spacing(props: &ParagraphProps, out: &mut String) {
    if props.space_before_twips.is_none()
        && props.space_after_twips.is_none()
        && props.line_spacing.is_none()
    {
        return;
    }
    out.push_str("<w:spacing");
    if let Some(before) = props.space_before_twips {
        let _ = write!(out, r#" w:before="{before}""#);
    }
    if let Some(after) = props.space_after_twips {
        let _ = write!(out, r#" w:after="{after}""#);
    }
    if let Some(spacing) = props.line_spacing {
        let (line, rule) = match spacing {
            LineSpacing::Auto { lines_240 } => (lines_240, "auto"),
            LineSpacing::AtLeast { twips } => (twips, "atLeast"),
            LineSpacing::Exact { twips } => (twips, "exact"),
        };
        let _ = write!(out, r#" w:line="{line}" w:lineRule="{rule}""#);
    }
    out.push_str("/>");
}

/// Writes `<w:ind>` inside `<w:pPr>`.
fn write_para_indents(props: &ParagraphProps, out: &mut String) {
    if props.indent_left_twips.is_none()
        && props.indent_right_twips.is_none()
        && props.indent_first_line_twips.is_none()
    {
        return;
    }
    out.push_str("<w:ind");
    if let Some(left) = props.indent_left_twips {
        let _ = write!(out, r#" w:left="{left}""#);
    }
    if let Some(right) = props.indent_right_twips {
        let _ = write!(out, r#" w:right="{right}""#);
    }
    if let Some(first) = props.indent_first_line_twips {
        if first >= 0 {
            let _ = write!(out, r#" w:firstLine="{first}""#);
        } else {
            let _ = write!(out, r#" w:hanging="{}""#, first.unsigned_abs());
        }
    }
    out.push_str("/>");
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

/// Serializes a break or tab run (`<w:br/>`, `<w:br w:type="page"/>`, `<w:tab/>`).
fn write_break(kind: BreakKind, props: &RunProps, ctx: &mut ExportCtx, out: &mut String) {
    out.push_str("<w:r>");
    write_run_props(props, ctx, out);
    match kind {
        BreakKind::Line => out.push_str("<w:br/>"),
        BreakKind::Page => out.push_str(r#"<w:br w:type="page"/>"#),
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

/// Serializes `<w:ins>` or `<w:del>`, minting a transient sequential `w:id`.
fn write_tracked(
    tag: &str,
    tr: &TrackedRunNode,
    is_delete: bool,
    ctx: &mut ExportCtx,
    out: &mut String,
) {
    let id = ctx.mint_rev_id();
    let _ = write!(
        out,
        r#"<{tag} w:id="{id}" w:author="{}" w:date="{}">"#,
        escaped(&tr.author),
        escaped(&tr.date)
    );
    for run in &tr.runs {
        write_run(run, is_delete, ctx, out);
    }
    let _ = write!(out, "</{tag}>");
}

/// Serializes `<w:rPr>` in strict `CT_RPr` XSD element sequence.
fn write_run_props(props: &RunProps, ctx: &mut ExportCtx, out: &mut String) {
    if props.is_empty() {
        return;
    }
    out.push_str("<w:rPr>");
    write_run_font_and_emphasis(props, out);
    write_run_color_size_and_script(props, out);
    if let Some(change) = &props.rpr_change {
        write_prop_change("w:rPrChange", change, ctx, out);
    }
    out.push_str("</w:rPr>");
}

/// Writes style, font, bold, italic, and strikethrough children of `<w:rPr>`.
fn write_run_font_and_emphasis(props: &RunProps, out: &mut String) {
    if let Some(style) = &props.style_id {
        let _ = write!(out, r#"<w:rStyle w:val="{}"/>"#, escaped(style));
    }
    if let Some(font) = &props.font_family {
        let f = escaped(font);
        let _ = write!(out, r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:cs="{f}"/>"#);
    }
    write_on_off_pair("w:b", "w:bCs", props.bold, out);
    write_on_off_pair("w:i", "w:iCs", props.italic, out);
    write_on_off("w:strike", props.strike, out);
}

/// Writes color, size, highlight, underline, and vertical alignment children of `<w:rPr>`.
fn write_run_color_size_and_script(props: &RunProps, out: &mut String) {
    if let Some(color) = &props.color_hex {
        let _ = write!(out, r#"<w:color w:val="{}"/>"#, escaped(color));
    }
    if let Some(sz) = props.font_size_half_pt {
        let _ = write!(out, r#"<w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/>"#);
    }
    if let Some(hl) = props.highlight {
        let _ = write!(out, r#"<w:highlight w:val="{}"/>"#, hl.xml_val());
    }
    if let Some(u) = props.underline {
        let val = if u { "single" } else { "none" };
        let _ = write!(out, r#"<w:u w:val="{val}"/>"#);
    }
    if let Some(va) = props.vertical_align {
        let val = match va {
            VerticalAlign::Baseline => "baseline",
            VerticalAlign::Superscript => "superscript",
            VerticalAlign::Subscript => "subscript",
        };
        let _ = write!(out, r#"<w:vertAlign w:val="{val}"/>"#);
    }
}

/// Writes an on/off toggle element (`<w:strike/>` or `<w:strike w:val="0"/>`).
fn write_on_off(tag: &str, value: Option<bool>, out: &mut String) {
    if let Some(on) = value {
        if on {
            let _ = write!(out, "<{tag}/>");
        } else {
            let _ = write!(out, r#"<{tag} w:val="0"/>"#);
        }
    }
}

/// Writes a Latin + Complex-Script on/off pair (`w:b` + `w:bCs`, `w:i` + `w:iCs`).
fn write_on_off_pair(tag: &str, cs_tag: &str, value: Option<bool>, out: &mut String) {
    write_on_off(tag, value, out);
    write_on_off(cs_tag, value, out);
}

/// Writes `<w:rPrChange>` or `<w:pPrChange>` with a freshly minted transient `w:id`.
fn write_prop_change(tag: &str, change: &PropertyChange, ctx: &mut ExportCtx, out: &mut String) {
    let id = ctx.mint_rev_id();
    let _ = write!(
        out,
        r#"<{tag} w:id="{id}" w:author="{}" w:date="{}">{}</{tag}>"#,
        escaped(&change.author),
        escaped(&change.date),
        change.prior_xml
    );
}

/// Serializes `<w:sectPr>`, keeping untouched XML byte-identical or preserving child order.
fn write_sect_pr(setup: &PageSetup, section_dirty: bool, out: &mut String) {
    if !section_dirty {
        if let Some(raw) = &setup.raw_xml {
            out.push_str(raw);
        }
        return;
    }
    out.push_str("<w:sectPr>");
    for extra in &setup.raw_extras {
        if is_pre_pgsz_sect_child(extra) {
            out.push_str(extra);
        }
    }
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
    for extra in &setup.raw_extras {
        if !is_pre_pgsz_sect_child(extra) {
            out.push_str(extra);
        }
    }
    out.push_str("</w:sectPr>");
}

/// Returns whether a preserved `<w:sectPr>` child must appear before `<w:pgSz>` in `CT_SectPr`.
fn is_pre_pgsz_sect_child(xml: &str) -> bool {
    let trimmed = xml.trim_start();
    trimmed.starts_with("<w:headerReference")
        || trimmed.starts_with("<w:footerReference")
        || trimmed.starts_with("<w:footnotePr")
        || trimmed.starts_with("<w:endnotePr")
        || trimmed.starts_with("<w:type")
}
