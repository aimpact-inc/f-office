//! OOXML parser for [`super::EditableDoc`].
//!
//! Reads WordprocessingML stories (`word/document.xml`, headers, footers, footnotes, endnotes,
//! comments) into typed editable nodes while capturing exact raw XML slices for lossless
//! round-tripping of untouched paragraphs and preserved opaque constructs.

use std::collections::BTreeMap;

use f_office_opc::{Limits, Package, Relationship};
use f_office_xml::{Document, NodeId as XmlNodeId};

use super::nodes::{
    Alignment, BlockNode, BreakKind, HighlightColor, HyperlinkNode, InlineNode, LineSpacing,
    NodeId, OpaqueBlockNode, OpaqueInlineNode, OpaqueKind, PageOrientation, PageSetup,
    ParagraphNode, ParagraphProps, PropertyChange, RunNode, RunProps, StoryId, TabKind, TabStop,
    TrackedRunNode, VerticalAlign,
};
use super::{
    EditableDoc, EditableError, ParagraphSpacing, StoryTree, StyleRunDefaults, StyleSpacingEntry,
    StyleSpacingTable,
};
use crate::ns::{C, DGM, M, R, STRICT_ALIASES, W};

/// Parses a DOCX package byte slice into an [`EditableDoc`].
pub(super) fn parse_docx(bytes: &[u8]) -> Result<EditableDoc, EditableError> {
    let package = Package::open(bytes, &Limits::default()).map_err(EditableError::Package)?;
    let main_part = package.main_document().map_err(EditableError::Package)?;
    let mut next_id = 1_u64;
    let mut stories = BTreeMap::new();

    let (body_story, page_setup) = parse_main_body(&package, &main_part, &mut next_id)?;
    stories.insert(StoryId::Body, body_story);

    parse_linked_stories(&package, &main_part, &mut stories, &mut next_id)?;
    let style_spacing = std::sync::Arc::new(parse_style_spacing(&package, &main_part));
    let numbering_xml = numbering_part_bytes(&package, &main_part);

    Ok(EditableDoc {
        original_bytes: std::sync::Arc::<[u8]>::from(bytes),
        stories,
        page_setup,
        style_spacing,
        numbering_xml,
        section_dirty: false,
        next_node_id: next_id,
        revision: 0,
        track_changes: None,
    })
}

/// Parses paragraph-spacing inheritance chains from `word/styles.xml` (if present).
fn parse_style_spacing(package: &Package, main_part: &str) -> StyleSpacingTable {
    let mut table = StyleSpacingTable::default();
    let styles_part = related_part_path(package, main_part, "/styles", "word/styles.xml");
    let Some(bytes) = package.part(&styles_part) else {
        return table;
    };
    let Ok(doc) = Document::parse_with_aliases(bytes, &package.limits().xml, STRICT_ALIASES) else {
        return table;
    };
    let Ok(root) = doc.root() else {
        return table;
    };
    table.doc_defaults = read_doc_defaults_spacing(&doc, root);
    table.doc_defaults_run = read_doc_defaults_run(&doc, root);
    for style in doc.child_elements(root) {
        insert_paragraph_style_spacing(&doc, style, &mut table);
    }
    table
}

fn read_doc_defaults_run(doc: &Document, root: XmlNodeId) -> StyleRunDefaults {
    doc.child(root, W, "docDefaults")
        .and_then(|defaults| doc.child(defaults, W, "rPrDefault"))
        .and_then(|rpr_def| doc.child(rpr_def, W, "rPr"))
        .map_or_default(|rpr| read_style_run_defaults(doc, rpr))
}

fn read_style_run_defaults(doc: &Document, rpr: XmlNodeId) -> StyleRunDefaults {
    let parsed = parse_run_props(doc, "", rpr);
    StyleRunDefaults {
        font_family: parsed.font_family,
        font_size_half_pt: parsed.font_size_half_pt,
    }
}

fn numbering_part_bytes(package: &Package, main_part: &str) -> Option<std::sync::Arc<[u8]>> {
    let path = related_part_path(package, main_part, "/numbering", "word/numbering.xml");
    package.part(&path).map(std::sync::Arc::<[u8]>::from)
}

fn related_part_path(package: &Package, main_part: &str, suffix: &str, fallback: &str) -> String {
    package
        .relationships(main_part)
        .ok()
        .and_then(|rels| {
            rels.relationships
                .iter()
                .find(|rel| !rel.external && rel.rel_type.ends_with(suffix))
                .map(|rel| rel.target.clone())
        })
        .unwrap_or_else(|| fallback.to_owned())
}

fn read_doc_defaults_spacing(doc: &Document, root: XmlNodeId) -> ParagraphSpacing {
    doc.child(root, W, "docDefaults")
        .and_then(|defaults| doc.child(defaults, W, "pPrDefault"))
        .and_then(|ppr_def| doc.child(ppr_def, W, "pPr"))
        .and_then(|ppr| doc.child(ppr, W, "spacing"))
        .map_or_default(|spacing| read_spacing_element(doc, spacing))
}

fn insert_paragraph_style_spacing(doc: &Document, style: XmlNodeId, table: &mut StyleSpacingTable) {
    if !doc.is(style, W, "style") || doc.attribute(style, Some(W), "type") != Some("paragraph") {
        return;
    }
    let Some(style_id) = doc.attribute(style, Some(W), "styleId") else {
        return;
    };
    if doc
        .attribute(style, Some(W), "default")
        .is_some_and(crate::on_off::on_only_for_1_or_true)
    {
        table.default_para_style = Some(style_id.to_owned());
    }
    let based_on = doc
        .child(style, W, "basedOn")
        .and_then(|el| doc.attribute(el, Some(W), "val"))
        .map(str::to_owned);
    let spacing = doc
        .child(style, W, "pPr")
        .and_then(|ppr| doc.child(ppr, W, "spacing"))
        .map_or_default(|el| read_spacing_element(doc, el));
    let run_defaults = doc
        .child(style, W, "rPr")
        .map_or_default(|el| read_style_run_defaults(doc, el));
    table.styles.insert(
        style_id.to_owned(),
        StyleSpacingEntry {
            based_on,
            spacing,
            run_defaults,
        },
    );
}

/// Parses an OOXML paragraph fragment (`<w:p>...</w:p>`) for internal clipboard import.
pub(super) fn parse_ooxml_fragment(xml: &str) -> Vec<ParagraphNode> {
    let wrapped = format!(r#"<w:body xmlns:w="{W}" xmlns:r="{R}" xmlns:m="{M}">{xml}</w:body>"#);
    let Ok(doc) = Document::parse_with_aliases(
        wrapped.as_bytes(),
        &f_office_xml::Limits::default(),
        STRICT_ALIASES,
    ) else {
        return Vec::new();
    };
    let Ok(root) = doc.root() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut next_id = 1_u64;
    for child in doc.child_elements(root) {
        if doc.is(child, W, "p") {
            let mut para = parse_paragraph(&doc, &wrapped, child, &[], &mut next_id);
            para.raw_xml = None;
            para.dirty = true;
            out.push(para);
        }
    }
    out
}

/// Parses `word/document.xml` into the `Body` story and section `PageSetup`.
fn parse_main_body(
    package: &Package,
    part_name: &str,
    next_id: &mut u64,
) -> Result<(StoryTree, PageSetup), EditableError> {
    let bytes = package
        .part(part_name)
        .ok_or_else(|| EditableError::MissingPart(part_name.to_owned()))?;
    let raw = std::str::from_utf8(bytes)
        .map_err(|_| EditableError::Xml(f_office_xml::Error::NotUtf8("non-UTF-8".to_owned())))?;
    let doc = Document::parse_with_aliases(bytes, &package.limits().xml, STRICT_ALIASES)
        .map_err(EditableError::Xml)?;
    let root = doc.root().map_err(EditableError::Xml)?;
    let body = doc.child(root, W, "body").ok_or(EditableError::NoBody)?;
    let rels = package
        .relationships(part_name)
        .map_err(EditableError::Package)?;
    let (prefix_xml, suffix_xml) = split_container_xml(&doc, raw, body, "w:body")?;

    let mut blocks = Vec::new();
    let mut page_setup = PageSetup::default();
    for child in doc.child_elements(body) {
        if doc.is(child, W, "sectPr") {
            page_setup = parse_sect_pr(&doc, raw, child);
        } else {
            blocks.push(parse_block(&doc, raw, child, &rels.relationships, next_id));
        }
    }
    if blocks.is_empty() {
        let id = alloc_id(next_id);
        blocks.push(BlockNode::Paragraph(ParagraphNode {
            id,
            props: ParagraphProps::default(),
            children: Vec::new(),
            raw_xml: Some("<w:p/>".to_owned()),
            dirty: false,
        }));
    }

    let rels_part_name = (!rels.name.is_empty()).then(|| rels.name.clone());
    let raw_rels_xml = rels_part_name
        .as_deref()
        .and_then(|name| package.part(name))
        .and_then(|data| std::str::from_utf8(data).ok())
        .map(str::to_owned);

    Ok((
        StoryTree {
            story: StoryId::Body,
            part_name: part_name.to_owned(),
            prefix_xml,
            suffix_xml,
            blocks,
            dirty: false,
            is_main_body: true,
            rels_part_name,
            raw_rels_xml,
            existing_rel_ids: rels.relationships.iter().map(|r| r.id.clone()).collect(),
        },
        page_setup,
    ))
}

/// Loads header, footer, footnote, endnote, and comment stories referenced by the main document.
fn parse_linked_stories(
    package: &Package,
    main_part: &str,
    stories: &mut BTreeMap<StoryId, StoryTree>,
    next_id: &mut u64,
) -> Result<(), EditableError> {
    let rels = package
        .relationships(main_part)
        .map_err(EditableError::Package)?;
    let mut header_idx = 0usize;
    let mut footer_idx = 0usize;
    for rel in &rels.relationships {
        if rel.external {
            continue;
        }
        let Some((story_id, fallback_tag)) =
            classify_linked_story(&rel.rel_type, &mut header_idx, &mut footer_idx)
        else {
            continue;
        };
        if let Some(tree) =
            try_parse_simple_story(package, story_id, &rel.target, fallback_tag, next_id)?
        {
            stories.insert(story_id, tree);
        }
    }
    Ok(())
}

/// Maps a document relationship type suffix to its [`StoryId`] and fallback root element name.
fn classify_linked_story(
    rel_type: &str,
    header_idx: &mut usize,
    footer_idx: &mut usize,
) -> Option<(StoryId, &'static str)> {
    if rel_type.ends_with("/header") {
        let id = StoryId::Header(*header_idx);
        *header_idx += 1;
        Some((id, "w:hdr"))
    } else if rel_type.ends_with("/footer") {
        let id = StoryId::Footer(*footer_idx);
        *footer_idx += 1;
        Some((id, "w:ftr"))
    } else if rel_type.ends_with("/footnotes") {
        Some((StoryId::Footnotes, "w:footnotes"))
    } else if rel_type.ends_with("/endnotes") {
        Some((StoryId::Endnotes, "w:endnotes"))
    } else if rel_type.ends_with("/comments") {
        Some((StoryId::Comments, "w:comments"))
    } else {
        None
    }
}

/// Parses a secondary story part (`hdr`, `ftr`, `footnotes`, `endnotes`, `comments`).
fn try_parse_simple_story(
    package: &Package,
    story: StoryId,
    part_name: &str,
    fallback_tag: &str,
    next_id: &mut u64,
) -> Result<Option<StoryTree>, EditableError> {
    let Some(bytes) = package.part(part_name) else {
        return Ok(None);
    };
    let Ok(raw) = std::str::from_utf8(bytes) else {
        return Ok(None);
    };
    let doc = Document::parse_with_aliases(bytes, &package.limits().xml, STRICT_ALIASES)
        .map_err(EditableError::Xml)?;
    let root = doc.root().map_err(EditableError::Xml)?;
    let rels = package
        .relationships(part_name)
        .map_err(EditableError::Package)?;
    let (prefix_xml, suffix_xml) = split_container_xml(&doc, raw, root, fallback_tag)?;

    let mut blocks = Vec::new();
    for child in doc.child_elements(root) {
        blocks.push(parse_block(&doc, raw, child, &rels.relationships, next_id));
    }
    let rels_part_name = (!rels.name.is_empty()).then(|| rels.name.clone());
    let raw_rels_xml = rels_part_name
        .as_deref()
        .and_then(|name| package.part(name))
        .and_then(|data| std::str::from_utf8(data).ok())
        .map(str::to_owned);

    Ok(Some(StoryTree {
        story,
        part_name: part_name.to_owned(),
        prefix_xml,
        suffix_xml,
        blocks,
        dirty: false,
        is_main_body: false,
        rels_part_name,
        raw_rels_xml,
        existing_rel_ids: rels.relationships.iter().map(|r| r.id.clone()).collect(),
    }))
}

/// Splits a container element (`w:body`, `w:hdr`, `w:ftr`) into its exact prefix and suffix XML.
fn split_container_xml(
    doc: &Document,
    raw: &str,
    container: XmlNodeId,
    fallback_tag: &str,
) -> Result<(String, String), EditableError> {
    let whole = doc.span(container).map_err(EditableError::Xml)?;
    let start_tag = doc.start_tag_span(container).map_err(EditableError::Xml)?;
    let start_slice = raw.get(start_tag.clone()).unwrap_or("");
    if start_slice.ends_with("/>") {
        let open = start_slice.strip_suffix("/>").unwrap_or(start_slice);
        let prefix = format!("{}{open}>", raw.get(..start_tag.start).unwrap_or(""));
        let suffix = format!("</{fallback_tag}>{}", raw.get(whole.end..).unwrap_or(""));
        return Ok((prefix, suffix));
    }
    let prefix = raw.get(..start_tag.end).unwrap_or("").to_owned();
    let inner = raw.get(start_tag.end..whole.end).unwrap_or("");
    let close_rel = inner.rfind("</").unwrap_or(inner.len());
    let close_abs = start_tag.end.saturating_add(close_rel);
    let suffix = raw.get(close_abs..).unwrap_or("").to_owned();
    Ok((prefix, suffix))
}

/// Parses one direct child element of a story container into a [`BlockNode`].
fn parse_block(
    doc: &Document,
    raw: &str,
    node: XmlNodeId,
    rels: &[Relationship],
    next_id: &mut u64,
) -> BlockNode {
    if doc.is(node, W, "p") {
        return BlockNode::Paragraph(parse_paragraph(doc, raw, node, rels, next_id));
    }
    let id = alloc_id(next_id);
    let kind = classify_opaque_block(doc, node);
    let raw_xml = node_raw_xml(doc, raw, node);
    BlockNode::Opaque(OpaqueBlockNode { id, kind, raw_xml })
}

/// Classifies a non-paragraph block element for typed refusal reporting.
fn classify_opaque_block(doc: &Document, node: XmlNodeId) -> OpaqueKind {
    if doc.is(node, W, "tbl") {
        return OpaqueKind::Table;
    }
    if doc.is(node, W, "sdt") {
        return classify_sdt(doc, node);
    }
    if doc.is(node, M, "oMathPara") || doc.is(node, M, "oMath") {
        return OpaqueKind::Equation;
    }
    OpaqueKind::Other
}

/// Checks whether a `<w:sdt>` element has content or SDT locking enabled.
fn classify_sdt(doc: &Document, node: XmlNodeId) -> OpaqueKind {
    if let Some(sdt_pr) = doc.child(node, W, "sdtPr")
        && let Some(lock) = doc.child(sdt_pr, W, "lock")
    {
        let val = doc.attribute(lock, Some(W), "val").unwrap_or("");
        if matches!(val, "contentLocked" | "sdtContentLocked") {
            return OpaqueKind::LockedSdt;
        }
    }
    OpaqueKind::Sdt
}

/// Parses a `<w:p>` element into a [`ParagraphNode`].
fn parse_paragraph(
    doc: &Document,
    raw: &str,
    node: XmlNodeId,
    rels: &[Relationship],
    next_id: &mut u64,
) -> ParagraphNode {
    let id = alloc_id(next_id);
    let raw_xml = Some(node_raw_xml(doc, raw, node));
    let mut props = ParagraphProps::default();
    let mut children = Vec::new();

    for child in doc.child_elements(node) {
        if doc.is(child, W, "pPr") {
            props = parse_paragraph_props(doc, raw, child);
        } else {
            parse_paragraph_child(doc, raw, child, rels, &mut children);
        }
    }

    ParagraphNode {
        id,
        props,
        children,
        raw_xml,
        dirty: false,
    }
}

/// Parses one inline child element of `<w:p>` and appends resulting [`InlineNode`]s.
fn parse_paragraph_child(
    doc: &Document,
    raw: &str,
    child: XmlNodeId,
    rels: &[Relationship],
    out: &mut Vec<InlineNode>,
) {
    if doc.is(child, W, "r") {
        parse_run_element(doc, raw, child, out);
        return;
    }
    if let Some(node) = parse_non_run_inline(doc, raw, child, rels) {
        out.push(node);
    }
}

/// Parses a non-`<w:r>` inline child of `<w:p>`.
fn parse_non_run_inline(
    doc: &Document,
    raw: &str,
    child: XmlNodeId,
    rels: &[Relationship],
) -> Option<InlineNode> {
    if doc.is(child, W, "hyperlink") {
        Some(InlineNode::Hyperlink(parse_hyperlink(doc, child, rels)))
    } else if doc.is(child, W, "ins") {
        Some(InlineNode::TrackedInsert(parse_tracked_runs(
            doc, child, false,
        )))
    } else if doc.is(child, W, "del") {
        Some(InlineNode::TrackedDelete(parse_tracked_runs(
            doc, child, true,
        )))
    } else if doc.is(child, W, "fldSimple") {
        Some(opaque_inline(doc, raw, child, OpaqueKind::ComplexField))
    } else if doc.is(child, W, "sdt") {
        Some(opaque_inline(doc, raw, child, classify_sdt(doc, child)))
    } else if doc.is(child, M, "oMath") || doc.is(child, M, "oMathPara") {
        Some(opaque_inline(doc, raw, child, OpaqueKind::Equation))
    } else if is_ignorable_paragraph_marker(doc, child) {
        None
    } else {
        Some(opaque_inline(doc, raw, child, OpaqueKind::Other))
    }
}

/// Returns true for zero-width editorial markers that do not block text editing.
fn is_ignorable_paragraph_marker(doc: &Document, node: XmlNodeId) -> bool {
    doc.is(node, W, "proofErr")
        || doc.is(node, W, "bookmarkStart")
        || doc.is(node, W, "bookmarkEnd")
        || doc.is(node, W, "commentRangeStart")
        || doc.is(node, W, "commentRangeEnd")
}

/// Builds an [`InlineNode::Opaque`] from an XML node.
fn opaque_inline(doc: &Document, raw: &str, node: XmlNodeId, kind: OpaqueKind) -> InlineNode {
    InlineNode::Opaque(OpaqueInlineNode {
        kind,
        raw_xml: node_raw_xml(doc, raw, node),
    })
}

/// Parses a `<w:r>` element into runs, breaks, or opaque inline constructs.
fn parse_run_element(doc: &Document, raw: &str, run_el: XmlNodeId, out: &mut Vec<InlineNode>) {
    if let Some(kind) = run_opaque_kind(doc, run_el) {
        out.push(opaque_inline(doc, raw, run_el, kind));
        return;
    }
    let props = doc
        .child(run_el, W, "rPr")
        .map_or_default(|el| parse_run_props(doc, raw, el));
    let before_len = out.len();
    for child in doc.child_elements(run_el) {
        if let Some(node) = parse_run_child(doc, child, &props) {
            out.push(node);
        }
    }
    if out.len() == before_len && !props.is_empty() {
        out.push(InlineNode::Run(RunNode {
            text: String::new(),
            props,
        }));
    }
}

/// Parses one child element (`w:t`, `w:br`, `w:cr`, `w:tab`) inside `<w:r>`.
fn parse_run_child(doc: &Document, child: XmlNodeId, props: &RunProps) -> Option<InlineNode> {
    if doc.is(child, W, "t") {
        let text = doc.text_content(child);
        return (!text.is_empty()).then(|| {
            InlineNode::Run(RunNode {
                text,
                props: props.clone(),
            })
        });
    }
    if doc.is(child, W, "br") || doc.is(child, W, "cr") {
        let kind = if doc.attribute(child, Some(W), "type") == Some("page") {
            BreakKind::Page
        } else {
            BreakKind::Line
        };
        return Some(InlineNode::Break {
            kind,
            props: props.clone(),
        });
    }
    if doc.is(child, W, "tab") {
        return Some(InlineNode::Break {
            kind: BreakKind::Tab,
            props: props.clone(),
        });
    }
    None
}

/// Detects whether a `<w:r>` carries an opaque construct (field, drawing, chart, SmartArt).
fn run_opaque_kind(doc: &Document, run_el: XmlNodeId) -> Option<OpaqueKind> {
    for child in doc.child_elements(run_el) {
        if doc.is(child, W, "fldChar") || doc.is(child, W, "instrText") {
            return Some(OpaqueKind::ComplexField);
        }
        if doc.is(child, W, "drawing") || doc.is(child, W, "pict") || doc.is(child, W, "object") {
            return Some(classify_drawing_descendants(doc, child));
        }
    }
    None
}

/// Distinguishes charts and SmartArt diagrams inside a drawing element.
fn classify_drawing_descendants(doc: &Document, root: XmlNodeId) -> OpaqueKind {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if doc.is(id, C, "chart") {
            return OpaqueKind::Chart;
        }
        if doc.is(id, DGM, "relIds") {
            return OpaqueKind::SmartArt;
        }
        for child in doc.child_elements(id) {
            stack.push(child);
        }
    }
    OpaqueKind::Drawing
}

/// Parses `<w:hyperlink>` into a [`HyperlinkNode`].
fn parse_hyperlink(doc: &Document, node: XmlNodeId, rels: &[Relationship]) -> HyperlinkNode {
    let rel_id = doc.attribute(node, Some(R), "id").map(str::to_owned);
    let url = rel_id
        .as_deref()
        .and_then(|id| rels.iter().find(|rel| rel.id == id))
        .map(|rel| rel.target.clone())
        .or_else(|| {
            doc.attribute(node, Some(W), "anchor")
                .map(|anchor| format!("#{anchor}"))
        })
        .unwrap_or_default();
    let tooltip = doc.attribute(node, Some(W), "tooltip").map(str::to_owned);
    let runs = collect_plain_runs(doc, node, false);
    HyperlinkNode {
        rel_id,
        url,
        tooltip,
        runs,
    }
}

/// Parses `<w:ins>` or `<w:del>` into a [`TrackedRunNode`].
fn parse_tracked_runs(doc: &Document, node: XmlNodeId, is_delete: bool) -> TrackedRunNode {
    let author = doc
        .attribute(node, Some(W), "author")
        .unwrap_or("Author")
        .to_owned();
    let date = doc
        .attribute(node, Some(W), "date")
        .unwrap_or("2026-01-01T00:00:00Z")
        .to_owned();
    let runs = collect_plain_runs(doc, node, is_delete);
    TrackedRunNode { author, date, runs }
}

/// Collects `<w:r>` children inside a hyperlink or tracked revision wrapper.
fn collect_plain_runs(doc: &Document, parent: XmlNodeId, is_delete: bool) -> Vec<RunNode> {
    let text_tag = if is_delete { "delText" } else { "t" };
    let mut runs = Vec::new();
    for child in doc.child_elements(parent) {
        if !doc.is(child, W, "r") {
            continue;
        }
        let props = doc
            .child(child, W, "rPr")
            .map_or_default(|el| parse_run_props(doc, "", el));
        let mut text = String::new();
        for inner in doc.child_elements(child) {
            if doc.is(inner, W, text_tag) {
                text.push_str(&doc.text_content(inner));
            }
        }
        if !text.is_empty() {
            runs.push(RunNode { text, props });
        }
    }
    runs
}

/// Parses `<w:rPr>` into [`RunProps`].
fn parse_run_props(doc: &Document, raw: &str, rpr: XmlNodeId) -> RunProps {
    let mut props = RunProps::default();
    for child in doc.child_elements(rpr) {
        apply_rpr_child(doc, raw, child, &mut props);
    }
    props
}

/// Applies one child element of `<w:rPr>` to [`RunProps`].
fn apply_rpr_child(doc: &Document, raw: &str, child: XmlNodeId, props: &mut RunProps) {
    let Some(el) = doc.element(child) else {
        return;
    };
    if !doc.is(child, W, el.name.local) {
        return;
    }
    match el.name.local {
        "rStyle" => props.style_id = doc.attribute(child, Some(W), "val").map(str::to_owned),
        "rFonts" => props.font_family = parse_rfonts(doc, child),
        "sz" => {
            props.font_size_half_pt = doc
                .attribute(child, Some(W), "val")
                .and_then(|v| v.parse::<u32>().ok());
        }
        "b" => props.bold = Some(parse_on_off(doc, child)),
        "i" => props.italic = Some(parse_on_off(doc, child)),
        "strike" => props.strike = Some(parse_on_off(doc, child)),
        "u" => props.underline = Some(doc.attribute(child, Some(W), "val") != Some("none")),
        "vertAlign" => props.vertical_align = parse_vert_align(doc, child),
        "color" => props.color_hex = parse_color_val(doc, child),
        "highlight" => {
            props.highlight = doc
                .attribute(child, Some(W), "val")
                .and_then(HighlightColor::from_xml);
        }
        "rPrChange" => props.rpr_change = parse_prop_change(doc, raw, child, "rPr"),
        _ => {}
    }
}

/// Extracts the primary font family from `<w:rFonts>`.
fn parse_rfonts(doc: &Document, node: XmlNodeId) -> Option<String> {
    doc.attribute(node, Some(W), "ascii")
        .or_else(|| doc.attribute(node, Some(W), "hAnsi"))
        .or_else(|| doc.attribute(node, Some(W), "cs"))
        .map(str::to_owned)
}

/// Parses `<w:vertAlign w:val="..."/>`.
fn parse_vert_align(doc: &Document, node: XmlNodeId) -> Option<VerticalAlign> {
    match doc.attribute(node, Some(W), "val")? {
        "superscript" => Some(VerticalAlign::Superscript),
        "subscript" => Some(VerticalAlign::Subscript),
        "baseline" => Some(VerticalAlign::Baseline),
        _ => None,
    }
}

/// Parses `<w:color w:val="..."/>`, normalizing `"auto"` to `None`.
fn parse_color_val(doc: &Document, node: XmlNodeId) -> Option<String> {
    let val = doc.attribute(node, Some(W), "val")?;
    if val.eq_ignore_ascii_case("auto") {
        None
    } else {
        Some(val.to_ascii_uppercase())
    }
}

/// Parses `<w:rPrChange>` or `<w:pPrChange>`.
fn parse_prop_change(
    doc: &Document,
    raw: &str,
    node: XmlNodeId,
    inner_local: &str,
) -> Option<Box<PropertyChange>> {
    let author = doc.attribute(node, Some(W), "author")?.to_owned();
    let date = doc
        .attribute(node, Some(W), "date")
        .unwrap_or("2026-01-01T00:00:00Z")
        .to_owned();
    let prior_xml = doc.child(node, W, inner_local).map_or_else(
        || format!("<w:{inner_local}/>"),
        |inner| node_raw_xml(doc, raw, inner),
    );
    Some(Box::new(PropertyChange {
        author,
        date,
        prior_xml,
    }))
}

/// Parses `<w:pPr>` into [`ParagraphProps`].
fn parse_paragraph_props(doc: &Document, raw: &str, ppr: XmlNodeId) -> ParagraphProps {
    let mut props = ParagraphProps::default();
    for child in doc.child_elements(ppr) {
        apply_ppr_child(doc, raw, child, &mut props);
    }
    props
}

/// Applies one child element of `<w:pPr>` to [`ParagraphProps`].
fn apply_ppr_child(doc: &Document, raw: &str, child: XmlNodeId, props: &mut ParagraphProps) {
    let Some(el) = doc.element(child) else {
        return;
    };
    if !doc.is(child, W, el.name.local) {
        return;
    }
    match el.name.local {
        "pStyle" => props.style_id = doc.attribute(child, Some(W), "val").map(str::to_owned),
        "jc" => {
            props.alignment = doc
                .attribute(child, Some(W), "val")
                .and_then(Alignment::from_xml);
        }
        "spacing" => parse_spacing(doc, child, props),
        "ind" => parse_indents(doc, child, props),
        "tabs" => props.tab_stops = parse_tab_stops(doc, child),
        "numPr" => parse_num_pr(doc, child, props),
        "keepNext" => props.keep_with_next = parse_on_off(doc, child),
        "keepLines" => props.keep_lines_together = parse_on_off(doc, child),
        "widowControl" => props.widow_control = Some(parse_on_off(doc, child)),
        "pageBreakBefore" => props.page_break_before = parse_on_off(doc, child),
        "rPr" => {
            let run_props = parse_run_props(doc, raw, child);
            if !run_props.is_empty() {
                props.mark_run_props = Some(Box::new(run_props));
            }
        }
        "pPrChange" => props.ppr_change = parse_prop_change(doc, raw, child, "pPr"),
        _ => {}
    }
}

/// Parses `<w:spacing>` attributes into a [`ParagraphSpacing`] record.
fn read_spacing_element(doc: &Document, node: XmlNodeId) -> ParagraphSpacing {
    let space_before_twips = doc
        .attribute(node, Some(W), "before")
        .and_then(|v| v.parse::<u32>().ok());
    let space_after_twips = doc
        .attribute(node, Some(W), "after")
        .and_then(|v| v.parse::<u32>().ok());
    let line_spacing = doc
        .attribute(node, Some(W), "line")
        .and_then(|v| v.parse::<u32>().ok())
        .map(|line| match doc.attribute(node, Some(W), "lineRule") {
            Some("exact") => LineSpacing::Exact { twips: line },
            Some("atLeast") => LineSpacing::AtLeast { twips: line },
            _ => LineSpacing::Auto { lines_240: line },
        });
    ParagraphSpacing {
        line_spacing,
        space_before_twips,
        space_after_twips,
    }
}

/// Parses `<w:spacing>` attributes.
fn parse_spacing(doc: &Document, node: XmlNodeId, props: &mut ParagraphProps) {
    let parsed = read_spacing_element(doc, node);
    props.space_before_twips = parsed.space_before_twips;
    props.space_after_twips = parsed.space_after_twips;
    props.line_spacing = parsed.line_spacing;
}

/// Parses `<w:ind>` attributes.
fn parse_indents(doc: &Document, node: XmlNodeId, props: &mut ParagraphProps) {
    props.indent_left_twips = doc
        .attribute(node, Some(W), "left")
        .or_else(|| doc.attribute(node, Some(W), "start"))
        .and_then(|v| v.parse::<i32>().ok());
    props.indent_right_twips = doc
        .attribute(node, Some(W), "right")
        .or_else(|| doc.attribute(node, Some(W), "end"))
        .and_then(|v| v.parse::<i32>().ok());
    if let Some(first) = doc
        .attribute(node, Some(W), "firstLine")
        .and_then(|v| v.parse::<i32>().ok())
    {
        props.indent_first_line_twips = Some(first);
    } else if let Some(hanging) = doc
        .attribute(node, Some(W), "hanging")
        .and_then(|v| v.parse::<i32>().ok())
    {
        props.indent_first_line_twips = Some(-hanging);
    }
}

/// Parses `<w:tabs>` child `<w:tab>` elements.
fn parse_tab_stops(doc: &Document, node: XmlNodeId) -> Vec<TabStop> {
    let mut tabs = Vec::new();
    for child in doc.child_elements(node) {
        if !doc.is(child, W, "tab") {
            continue;
        }
        let Some(kind) = doc
            .attribute(child, Some(W), "val")
            .and_then(TabKind::from_xml)
        else {
            continue;
        };
        let Some(pos) = doc
            .attribute(child, Some(W), "pos")
            .and_then(|v| v.parse::<i32>().ok())
        else {
            continue;
        };
        tabs.push(TabStop {
            kind,
            position_twips: pos,
        });
    }
    tabs
}

/// Parses `<w:numPr>`.
fn parse_num_pr(doc: &Document, node: XmlNodeId, props: &mut ParagraphProps) {
    if let Some(ilvl) = doc.child(node, W, "ilvl") {
        props.num_level = doc
            .attribute(ilvl, Some(W), "val")
            .and_then(|v| v.parse::<u8>().ok());
    }
    if let Some(num_id) = doc.child(node, W, "numId") {
        props.num_id = doc
            .attribute(num_id, Some(W), "val")
            .and_then(|v| v.parse::<u32>().ok());
    }
}

/// Parses `<w:sectPr>` into [`PageSetup`].
fn parse_sect_pr(doc: &Document, raw: &str, sect_pr: XmlNodeId) -> PageSetup {
    let mut setup = PageSetup {
        raw_xml: Some(node_raw_xml(doc, raw, sect_pr)),
        ..PageSetup::default()
    };
    for child in doc.child_elements(sect_pr) {
        if doc.is(child, W, "pgSz") {
            parse_pg_sz(doc, child, &mut setup);
        } else if doc.is(child, W, "pgMar") {
            parse_pg_mar(doc, child, &mut setup);
        } else {
            let xml = node_raw_xml(doc, raw, child);
            if !xml.is_empty() {
                setup.raw_extras.push(xml);
            }
        }
    }
    setup
}

/// Parses `<w:pgSz>` into [`PageSetup`].
fn parse_pg_sz(doc: &Document, node: XmlNodeId, setup: &mut PageSetup) {
    if let Some(w) = doc
        .attribute(node, Some(W), "w")
        .and_then(|v| v.parse::<i32>().ok())
    {
        setup.width_twips = w;
    }
    if let Some(h) = doc
        .attribute(node, Some(W), "h")
        .and_then(|v| v.parse::<i32>().ok())
    {
        setup.height_twips = h;
    }
    setup.orientation = if doc.attribute(node, Some(W), "orient") == Some("landscape") {
        PageOrientation::Landscape
    } else {
        PageOrientation::Portrait
    };
}

/// Parses `<w:pgMar>` into [`PageSetup`].
fn parse_pg_mar(doc: &Document, node: XmlNodeId, setup: &mut PageSetup) {
    let parse_attr = |name: &str, dst: &mut i32| {
        if let Some(v) = doc
            .attribute(node, Some(W), name)
            .and_then(|s| s.parse::<i32>().ok())
        {
            *dst = v;
        }
    };
    parse_attr("top", &mut setup.margin_top_twips);
    parse_attr("bottom", &mut setup.margin_bottom_twips);
    parse_attr("left", &mut setup.margin_left_twips);
    parse_attr("right", &mut setup.margin_right_twips);
    parse_attr("header", &mut setup.header_twips);
    parse_attr("footer", &mut setup.footer_twips);
}

/// Parses a WordprocessingML on/off toggle element (`<w:b/>`, `<w:b w:val="0"/>`, etc.).
fn parse_on_off(doc: &Document, node: XmlNodeId) -> bool {
    crate::on_off::element(doc, node, W)
}

/// Returns the exact raw XML bytes of `node` inside `raw`.
fn node_raw_xml(doc: &Document, raw: &str, node: XmlNodeId) -> String {
    doc.span(node)
        .ok()
        .and_then(|span| raw.get(span))
        .unwrap_or("")
        .to_owned()
}

/// Allocates the next monotonic [`NodeId`].
const fn alloc_id(next_id: &mut u64) -> NodeId {
    let id = *next_id;
    *next_id += 1;
    NodeId(id)
}
