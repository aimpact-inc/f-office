//! OOXML parser for [`super::EditableDoc`].
//!
//! Reads WordprocessingML stories (`word/document.xml`, headers, footers, footnotes, endnotes,
//! comments) into typed editable nodes while capturing exact raw XML slices for lossless
//! round-tripping of untouched paragraphs and preserved opaque constructs.

use std::collections::{BTreeMap, HashMap};

use f_office_opc::{Limits, Package, Relationship};
use f_office_xml::{Document, NodeId as XmlNodeId};

use super::laid_out::{BlockReading, BlockReadings};
use super::nodes::{
    Alignment, BlockNode, BreakKind, HighlightColor, HyperlinkNode, IndentSnapshot, InlineNode,
    LineSpacing, NodeId, NumPrSnapshot, OpaqueBlockNode, OpaqueInlineNode, OpaqueKind,
    PageOrientation, PageSetup, ParagraphNode, ParagraphProps, PreservedParaXml, PreservedRunXml,
    PropertyChange, RunNode, RunProps, SpacingSnapshot, StoryId, TabKind, TabStop, TrackedRunNode,
    VerticalAlign,
};
use super::{EditableDoc, EditableError, StoryTree, StyleContext};
use crate::body::BlockSteps;
use crate::ns::{C, DGM, M, R, STRICT_ALIASES, W};
use crate::reader::settings::ReaderSettings;

/// Parses a DOCX package byte slice into an [`EditableDoc`].
pub(super) fn parse_docx(bytes: &[u8]) -> Result<EditableDoc, EditableError> {
    let package = Package::open(bytes, &Limits::default()).map_err(EditableError::Package)?;
    let main_part = package.main_document().map_err(EditableError::Package)?;
    let reader_settings = crate::Options::default()
        .profile()
        .map_err(EditableError::Configuration)?
        .reader_settings();
    let mut next_id = 1_u64;
    let mut stories = BTreeMap::new();

    let (body_story, page_setup) =
        parse_main_body(&package, &main_part, reader_settings, &mut next_id)?;
    stories.insert(StoryId::Body, body_story);

    parse_linked_stories(
        &package,
        &main_part,
        reader_settings,
        &mut stories,
        &mut next_id,
    )?;
    let style_context =
        std::rc::Rc::new(parse_style_context(&package, &main_part, reader_settings));
    let styles_part = super::defs::AuxXmlPart::load(&package, &main_part, "/styles", "styles.xml");
    let numbering_part =
        super::defs::AuxXmlPart::load(&package, &main_part, "/numbering", "numbering.xml");

    Ok(EditableDoc {
        original_bytes: std::sync::Arc::<[u8]>::from(bytes),
        stories,
        page_setup,
        style_context,
        styles_part,
        numbering_part,
        media_parts: std::rc::Rc::new(Vec::new()),
        section_dirty: false,
        next_node_id: next_id,
        revision: 0,
        track_changes: None,
    })
}

/// Parses styles, theme, settings, and numbering through the main reader so [`EditableDoc`]
/// resolves every formatting property identically to layout.
fn parse_style_context(
    package: &Package,
    main_part: &str,
    reader_settings: ReaderSettings,
) -> StyleContext {
    let mut warnings = crate::Warnings::new();
    let ids = crate::body::ParagraphIds::default();
    let mut reading = crate::parts::Reading::new(&mut warnings, &ids, reader_settings);
    let rels = package
        .relationships(main_part)
        .map_or_default(|r| r.relationships.as_slice());
    let related = |rel_type: &str| -> Option<String> {
        Relationship::by_type(rels, rel_type).map(|rel| rel.target.clone())
    };
    let settings = crate::parts::read(
        package,
        (
            crate::parts::Role::Settings,
            related(crate::ns::REL_SETTINGS),
        ),
        &mut reading,
        crate::styles::Settings::read,
    )
    .unwrap_or_default();
    let (styles, theme) = crate::read_styles_and_theme(package, &related, &settings, &mut reading)
        .unwrap_or_else(|_| {
            (
                crate::styles::Styles::without_part(),
                reader_settings.template_theme(),
            )
        });
    let numbering = match related(crate::ns::REL_NUMBERING) {
        Some(name) => crate::parts::read(
            package,
            (crate::parts::Role::Numbering, Some(name)),
            &mut reading,
            |reader, root| crate::numbering::Numbering::read(reader, root, reader_settings),
        )
        .unwrap_or_else(|_| crate::numbering::Numbering::without_part(reader_settings)),
        None => crate::numbering::Numbering::without_part(reader_settings),
    };
    StyleContext {
        styles,
        theme,
        numbering,
        latin_theme_script: settings.latin_theme_script,
        page_break_mark: settings.page_break_mark(),
        mode_rules: settings.mode_rules,
        template_styles: settings.template_styles,
    }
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
    reader_settings: ReaderSettings,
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
    let read = block_readings(&doc, (part_name, body), reader_settings);

    let mut blocks = Vec::new();
    let mut readings = BlockReadings::new();
    let mut page_setup = PageSetup::default();
    for (child, reading) in doc.child_elements(body).zip(read) {
        if doc.is(child, W, "sectPr") {
            page_setup = parse_sect_pr(&doc, raw, child);
        } else {
            let block = parse_block(&doc, raw, child, &rels.relationships, next_id);
            keep_reading(&mut readings, &block, reading);
            blocks.push(block);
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

    let id_index = StoryTree::build_id_index(&blocks);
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
            id_index,
            readings,
        },
        page_setup,
    ))
}

/// Loads header, footer, footnote, endnote, and comment stories referenced by the main document.
fn parse_linked_stories(
    package: &Package,
    main_part: &str,
    reader_settings: ReaderSettings,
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
        let story = (story_id, rel.target.as_str(), fallback_tag);
        if let Some(tree) = try_parse_simple_story(package, story, reader_settings, next_id)? {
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
    (story, part_name, fallback_tag): (StoryId, &str, &str),
    reader_settings: ReaderSettings,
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
    let read = block_readings(&doc, (part_name, root), reader_settings);

    let mut blocks = Vec::new();
    let mut readings = BlockReadings::new();
    for (child, reading) in doc.child_elements(root).zip(read) {
        let block = parse_block(&doc, raw, child, &rels.relationships, next_id);
        keep_reading(&mut readings, &block, reading);
        blocks.push(block);
    }
    let rels_part_name = (!rels.name.is_empty()).then(|| rels.name.clone());
    let raw_rels_xml = rels_part_name
        .as_deref()
        .and_then(|name| package.part(name))
        .and_then(|data| std::str::from_utf8(data).ok())
        .map(str::to_owned);

    let id_index = StoryTree::build_id_index(&blocks);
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
        id_index,
        readings,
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

/// One paragraph step: the reading of a paragraph that the layout's reader reads as itself.
const ONE_PARAGRAPH: BlockReading = BlockReading::Steps(BlockSteps {
    paragraphs: 1,
    tables: 0,
    note: None,
});

/// Keeps in `readings` the reading `reading` of `block` when it is not the reading of its kind:
/// one paragraph step for a paragraph.
fn keep_reading(readings: &mut BlockReadings, block: &BlockNode, reading: BlockReading) {
    if !(matches!(block, BlockNode::Paragraph(_)) && reading == ONE_PARAGRAPH) {
        readings.insert(block.id(), reading);
    }
}

/// What the layout's reader makes of each child of the story container `container` of the part
/// `doc`, named `part_name`, in the order of the children. The reader, with the settings
/// `reader_settings`, takes the part's tracked changes as those settings say and reads what is
/// left (`ReaderSettings::accept_revisions`):
///
/// - a paragraph (`w:p`) that is left takes one paragraph step, without a read;
/// - another child that is left takes the steps that the reader gives the blocks in it, as do
///   the children that take the place of a wrapper that the changes take away;
/// - a paragraph that is not left joins the next paragraph (**Joined paragraph**) when the next
///   block that is left is a paragraph, and else takes no step;
/// - a normal note gets the number of its ID among the IDs of the part's normal notes, in the
///   order in which the part first gives each; of two normal notes of one ID, the one whose
///   story the reader keeps.
fn block_readings(
    doc: &Document,
    (part_name, container): (&str, XmlNodeId),
    reader_settings: ReaderSettings,
) -> Vec<BlockReading> {
    let children: Vec<XmlNodeId> = doc.child_elements(container).collect();
    let mut accepted = doc.clone();
    reader_settings.accept_revisions(&mut accepted);
    let owners = owners(doc, &children, &accepted, container);
    let left: Vec<(usize, XmlNodeId)> = accepted
        .child_elements(container)
        .filter_map(|child| Some((*owners.get(&child)?, child)))
        .collect();
    let mut steps = vec![None::<BlockSteps>; children.len()];
    let mut warnings = crate::Warnings::new();
    let ids = crate::body::ParagraphIds::default();
    let mut reading = crate::parts::Reading::new(&mut warnings, &ids, reader_settings);
    crate::parts::read_with(
        &accepted,
        (part_name, container),
        &mut reading,
        |reader, _| {
            let mut numbers = HashMap::new();
            let mut kept = HashMap::new();
            for &(index, child) in &left {
                let own = if reader.doc.is(child, W, "p") {
                    BlockSteps {
                        paragraphs: 1,
                        ..BlockSteps::default()
                    }
                } else {
                    crate::body::element_steps(reader, child)
                };
                if let Some(slot) = steps.get_mut(index) {
                    let sum = slot.get_or_insert_with(BlockSteps::default);
                    sum.paragraphs += own.paragraphs;
                    sum.tables += own.tables;
                }
                if let Some(id) = crate::body::normal_note_id(reader, child) {
                    let next = crate::text_blocks::number(numbers.len() + 1);
                    numbers.entry(id).or_insert(next);
                    reader_settings.file_note(&mut kept, id, index);
                }
            }
            for (id, index) in kept {
                if let Some(Some(child)) = steps.get_mut(index) {
                    child.note = numbers.get(&id).copied();
                }
            }
        },
    );
    children
        .iter()
        .enumerate()
        .map(
            |(index, &child)| match steps.get(index).copied().flatten() {
                Some(own) => BlockReading::Steps(own),
                None if doc.is(child, W, "p") && joins_next(&accepted, &left, index) => {
                    BlockReading::Joins
                }
                None => BlockReading::Steps(BlockSteps::default()),
            },
        )
        .collect()
}

/// The index among `children`, the children of the story container `container` of a part, of
/// the child that holds each child of the container in `accepted`, the part with its tracked
/// changes taken as the reader takes them: the child itself, or the wrapper that the changes
/// took away and whose children took its place. The descendants of the children are read
/// only when such a wrapper is there.
fn owners(
    doc: &Document,
    children: &[XmlNodeId],
    accepted: &Document,
    container: XmlNodeId,
) -> HashMap<XmlNodeId, usize> {
    let mut owners: HashMap<XmlNodeId, usize> = children
        .iter()
        .enumerate()
        .map(|(index, &child)| (child, index))
        .collect();
    if accepted
        .child_elements(container)
        .all(|child| owners.contains_key(&child))
    {
        return owners;
    }
    for (index, &child) in children.iter().enumerate() {
        let mut stack: Vec<XmlNodeId> = doc.child_elements(child).collect();
        while let Some(node) = stack.pop() {
            owners.insert(node, index);
            stack.extend(doc.child_elements(node));
        }
    }
    owners
}

/// Whether the paragraph that is the child `index` of its story container, which `accepted`
/// leaves out, joins the next paragraph: whether the first block among `left`, the children of
/// the container in `accepted` with the index of the child that holds each, after the
/// paragraph is a paragraph.
fn joins_next(accepted: &Document, left: &[(usize, XmlNodeId)], index: usize) -> bool {
    left.iter()
        .filter(|&&(owner, _)| owner > index)
        .map(|&(_, child)| child)
        .find(|&child| crate::revisions::is_block(accepted, child))
        .is_some_and(|child| accepted.is(child, W, "p"))
}

/// Parses one direct child element of a story container, `node`, into a [`BlockNode`].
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
    out.push(parse_non_run_inline(doc, raw, child, rels));
}

/// Parses a non-`<w:r>` inline child of `<w:p>`.
fn parse_non_run_inline(
    doc: &Document,
    raw: &str,
    child: XmlNodeId,
    rels: &[Relationship],
) -> InlineNode {
    if doc.is(child, W, "hyperlink") {
        parse_hyperlink(doc, raw, child, rels)
    } else if doc.is(child, W, "ins") {
        parse_tracked_runs(doc, raw, child, false)
    } else if doc.is(child, W, "del") {
        parse_tracked_runs(doc, raw, child, true)
    } else if doc.is(child, W, "fldSimple") {
        opaque_inline(doc, raw, child, OpaqueKind::ComplexField)
    } else if doc.is(child, W, "sdt") {
        opaque_inline(doc, raw, child, classify_sdt(doc, child))
    } else if doc.is(child, M, "oMath") || doc.is(child, M, "oMathPara") {
        opaque_inline(doc, raw, child, OpaqueKind::Equation)
    } else if is_zero_width_paragraph_marker(doc, child) {
        opaque_inline_zero_width(doc, raw, child, OpaqueKind::Other)
    } else {
        opaque_inline(doc, raw, child, OpaqueKind::Other)
    }
}

/// Returns true for zero-width editorial markers kept verbatim in place without blocking edits.
fn is_zero_width_paragraph_marker(doc: &Document, node: XmlNodeId) -> bool {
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
        zero_width: false,
    })
}

/// Builds a zero-width [`InlineNode::Opaque`] preserved verbatim in place across edits.
fn opaque_inline_zero_width(
    doc: &Document,
    raw: &str,
    node: XmlNodeId,
    kind: OpaqueKind,
) -> InlineNode {
    InlineNode::Opaque(OpaqueInlineNode {
        kind,
        raw_xml: node_raw_xml(doc, raw, node),
        zero_width: true,
    })
}

/// Returns true if a child element of `<w:r>` is modeled as a typed text/break/tab inline node.
fn is_modeled_run_child(doc: &Document, child: XmlNodeId) -> bool {
    if doc.is(child, W, "t") || doc.is(child, W, "cr") || doc.is(child, W, "tab") {
        return true;
    }
    if doc.is(child, W, "br") {
        let br_type = doc.attribute(child, Some(W), "type");
        let clear = doc.attribute(child, Some(W), "clear");
        return clear.is_none()
            && matches!(br_type, None | Some("textWrapping" | "page" | "column"));
    }
    false
}

/// Parses a `<w:r>` element into runs, breaks, or opaque inline constructs.
fn parse_run_element(doc: &Document, raw: &str, run_el: XmlNodeId, out: &mut Vec<InlineNode>) {
    if let Some(kind) = run_opaque_kind(doc, run_el) {
        out.push(opaque_inline(doc, raw, run_el, kind));
        return;
    }
    let rpr_node = doc.child(run_el, W, "rPr");
    let has_modeled = doc
        .child_elements(run_el)
        .any(|c| is_modeled_run_child(doc, c));
    let has_unmodeled = doc
        .child_elements(run_el)
        .any(|c| !doc.is(c, W, "rPr") && !is_modeled_run_child(doc, c));
    if !has_modeled && has_unmodeled {
        out.push(opaque_inline_zero_width(
            doc,
            raw,
            run_el,
            OpaqueKind::Other,
        ));
        return;
    }
    let props = rpr_node.map_or_default(|el| parse_run_props(doc, raw, el));
    let raw_rpr = rpr_node.map_or_default(|el| node_raw_xml(doc, raw, el));
    let before_len = out.len();
    for child in doc.child_elements(run_el) {
        if doc.is(child, W, "rPr") {
            continue;
        }
        if let Some(node) = parse_run_child(doc, raw, &raw_rpr, child, &props) {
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

/// Parses one child element inside `<w:r>`, preserving any unmodeled child verbatim in place.
fn parse_run_child(
    doc: &Document,
    raw: &str,
    raw_rpr: &str,
    child: XmlNodeId,
    props: &RunProps,
) -> Option<InlineNode> {
    if doc.is(child, W, "t") {
        let text = doc.text_content(child);
        return (!text.is_empty()).then(|| {
            InlineNode::Run(RunNode {
                text,
                props: props.clone(),
            })
        });
    }
    if is_modeled_run_child(doc, child) {
        if doc.is(child, W, "tab") {
            return Some(InlineNode::Break {
                kind: BreakKind::Tab,
                props: props.clone(),
            });
        }
        let kind = match doc.attribute(child, Some(W), "type") {
            Some("page") => BreakKind::Page,
            Some("column") => BreakKind::Column,
            _ => BreakKind::Line,
        };
        return Some(InlineNode::Break {
            kind,
            props: props.clone(),
        });
    }
    let child_xml = node_raw_xml(doc, raw, child);
    if child_xml.is_empty() {
        return None;
    }
    Some(InlineNode::Opaque(OpaqueInlineNode {
        kind: OpaqueKind::Other,
        raw_xml: format!("<w:r>{raw_rpr}{child_xml}</w:r>"),
        zero_width: true,
    }))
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

/// Parses `<w:hyperlink>` into a [`HyperlinkNode`], falling back to an opaque inline node when
/// the hyperlink holds tabs, breaks, fields, bookmarks, or other unmodeled children.
fn parse_hyperlink(
    doc: &Document,
    raw: &str,
    node: XmlNodeId,
    rels: &[Relationship],
) -> InlineNode {
    let Some(runs) = collect_plain_runs(doc, raw, node, false) else {
        return opaque_inline(doc, raw, node, OpaqueKind::Other);
    };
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
    InlineNode::Hyperlink(HyperlinkNode {
        rel_id,
        url,
        tooltip,
        runs,
    })
}

/// Parses `<w:ins>` or `<w:del>` into a [`TrackedRunNode`], falling back to an opaque inline
/// node when the revision holds tabs, breaks, fields, or other unmodeled children.
fn parse_tracked_runs(doc: &Document, raw: &str, node: XmlNodeId, is_delete: bool) -> InlineNode {
    let Some(runs) = collect_plain_runs(doc, raw, node, is_delete) else {
        return InlineNode::Opaque(OpaqueInlineNode {
            kind: OpaqueKind::Other,
            raw_xml: node_raw_xml(doc, raw, node),
            zero_width: is_delete,
        });
    };
    let author = doc
        .attribute(node, Some(W), "author")
        .unwrap_or("")
        .to_owned();
    let date = doc
        .attribute(node, Some(W), "date")
        .unwrap_or("")
        .to_owned();
    let tracked = TrackedRunNode { author, date, runs };
    if is_delete {
        InlineNode::TrackedDelete(tracked)
    } else {
        InlineNode::TrackedInsert(tracked)
    }
}

/// Collects plain-text `<w:r>` children inside a hyperlink or tracked revision wrapper.
///
/// Returns `None` if any child element cannot be represented losslessly as plain text runs.
fn collect_plain_runs(
    doc: &Document,
    raw: &str,
    parent: XmlNodeId,
    is_delete: bool,
) -> Option<Vec<RunNode>> {
    let text_tag = if is_delete { "delText" } else { "t" };
    let mut runs = Vec::new();
    for child in doc.child_elements(parent) {
        if !doc.is(child, W, "r") {
            return None;
        }
        let props = doc
            .child(child, W, "rPr")
            .map_or_default(|el| parse_run_props(doc, raw, el));
        let mut text = String::new();
        for inner in doc.child_elements(child) {
            if doc.is(inner, W, "rPr") {
                continue;
            }
            if doc.is(inner, W, text_tag) {
                text.push_str(&doc.text_content(inner));
            } else {
                return None;
            }
        }
        if !text.is_empty() {
            runs.push(RunNode { text, props });
        }
    }
    Some(runs)
}

/// Parses `<w:rPr>` into [`RunProps`], preserving unknown children and raw modeled-element XML.
fn parse_run_props(doc: &Document, raw: &str, rpr: XmlNodeId) -> RunProps {
    let mut props = RunProps::default();
    let mut preserved = PreservedRunXml::default();
    for child in doc.child_elements(rpr) {
        apply_rpr_child(doc, raw, child, &mut props, &mut preserved);
    }
    if !preserved.is_empty() {
        props.preserved = Some(Box::new(preserved));
    }
    props
}

/// Stores `(snapshot, raw_child)` into `slot` when `raw_child` is non-empty.
fn save_preserved<T>(slot: &mut Option<(T, String)>, value: T, raw_child: String) {
    if !raw_child.is_empty() {
        *slot = Some((value, raw_child));
    }
}

/// Appends `raw_child` to `extras` when non-empty.
fn push_extra(extras: &mut Vec<String>, raw_child: String) {
    if !raw_child.is_empty() {
        extras.push(raw_child);
    }
}

/// Applies one child element of `<w:rPr>` to [`RunProps`], preserving unmodeled markup verbatim.
fn apply_rpr_child(
    doc: &Document,
    raw: &str,
    child: XmlNodeId,
    props: &mut RunProps,
    preserved: &mut PreservedRunXml,
) {
    let Some(el) = doc.element(child) else {
        return;
    };
    let raw_child = node_raw_xml(doc, raw, child);
    if !doc.is(child, W, el.name.local) {
        push_extra(&mut props.raw_extras, raw_child);
        return;
    }
    match el.name.local {
        "rStyle" => props.style_id = doc.attribute(child, Some(W), "val").map(str::to_owned),
        "rFonts" => {
            props.font_family = parse_rfonts(doc, child);
            save_preserved(&mut preserved.rfonts, props.font_family.clone(), raw_child);
        }
        "sz" => {
            props.font_size_half_pt = doc
                .attribute(child, Some(W), "val")
                .and_then(|v| v.parse::<u32>().ok());
            save_preserved(&mut preserved.sz, props.font_size_half_pt, raw_child);
        }
        "b" => {
            props.bold = Some(parse_on_off(doc, child));
            save_preserved(&mut preserved.bold, props.bold, raw_child);
        }
        "i" => {
            props.italic = Some(parse_on_off(doc, child));
            save_preserved(&mut preserved.italic, props.italic, raw_child);
        }
        "strike" => {
            props.strike = Some(parse_on_off(doc, child));
            save_preserved(&mut preserved.strike, props.strike, raw_child);
        }
        "u" => {
            props.underline = Some(doc.attribute(child, Some(W), "val") != Some("none"));
            save_preserved(&mut preserved.underline, props.underline, raw_child);
        }
        "vertAlign" => props.vertical_align = parse_vert_align(doc, child),
        "color" => {
            props.color_hex = parse_color_val(doc, child);
            save_preserved(&mut preserved.color, props.color_hex.clone(), raw_child);
        }
        "highlight" => {
            props.highlight = doc
                .attribute(child, Some(W), "val")
                .and_then(HighlightColor::from_xml);
            save_preserved(&mut preserved.highlight, props.highlight, raw_child);
        }
        "rPrChange" => props.rpr_change = Some(Box::new(parse_prop_change(doc, raw, child, "rPr"))),
        _ => push_extra(&mut props.raw_extras, raw_child),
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

/// Parses `<w:rPrChange>` or `<w:pPrChange>`, keeping absent `w:author`/`w:date` empty.
fn parse_prop_change(
    doc: &Document,
    raw: &str,
    node: XmlNodeId,
    inner_local: &str,
) -> PropertyChange {
    let author = doc
        .attribute(node, Some(W), "author")
        .unwrap_or("")
        .to_owned();
    let date = doc
        .attribute(node, Some(W), "date")
        .unwrap_or("")
        .to_owned();
    let prior_xml = doc.child(node, W, inner_local).map_or_else(
        || format!("<w:{inner_local}/>"),
        |inner| node_raw_xml(doc, raw, inner),
    );
    PropertyChange {
        author,
        date,
        prior_xml,
    }
}

/// Parses `<w:pPr>` into [`ParagraphProps`], preserving unknown children and raw element XML.
fn parse_paragraph_props(doc: &Document, raw: &str, ppr: XmlNodeId) -> ParagraphProps {
    let mut props = ParagraphProps::default();
    let mut preserved = PreservedParaXml::default();
    for child in doc.child_elements(ppr) {
        apply_ppr_child(doc, raw, child, &mut props, &mut preserved);
    }
    if !preserved.is_empty() {
        props.preserved = Some(Box::new(preserved));
    }
    props
}

/// Sets a boolean paragraph flag and preserves an explicit off element (`w:val="0"`) in `extras`.
fn parse_ppr_flag(
    doc: &Document,
    child: XmlNodeId,
    flag: &mut bool,
    extras: &mut Vec<String>,
    raw_child: String,
) {
    *flag = parse_on_off(doc, child);
    if !*flag {
        push_extra(extras, raw_child);
    }
}

/// Applies one child element of `<w:pPr>` to [`ParagraphProps`], preserving unmodeled children.
fn apply_ppr_child(
    doc: &Document,
    raw: &str,
    child: XmlNodeId,
    props: &mut ParagraphProps,
    preserved: &mut PreservedParaXml,
) {
    let Some(el) = doc.element(child) else {
        return;
    };
    let raw_child = node_raw_xml(doc, raw, child);
    if !doc.is(child, W, el.name.local) {
        push_extra(&mut props.raw_extras, raw_child);
        return;
    }
    match el.name.local {
        "pStyle" => props.style_id = doc.attribute(child, Some(W), "val").map(str::to_owned),
        "jc" => {
            props.alignment = doc
                .attribute(child, Some(W), "val")
                .and_then(Alignment::from_xml);
            save_preserved(&mut preserved.jc, props.alignment, raw_child);
        }
        "spacing" => {
            parse_spacing(doc, child, props);
            let snap = SpacingSnapshot {
                before: props.space_before_twips,
                after: props.space_after_twips,
                line: props.line_spacing,
            };
            save_preserved(&mut preserved.spacing, snap, raw_child);
        }
        "ind" => {
            parse_indents(doc, child, props);
            let snap = IndentSnapshot {
                left: props.indent_left_twips,
                right: props.indent_right_twips,
                first_line: props.indent_first_line_twips,
            };
            save_preserved(&mut preserved.ind, snap, raw_child);
        }
        "tabs" => {
            props.tab_stops = parse_tab_stops(doc, child);
            save_preserved(&mut preserved.tabs, props.tab_stops.clone(), raw_child);
        }
        "numPr" => {
            parse_num_pr(doc, child, props);
            let snap = NumPrSnapshot {
                num_id: props.num_id,
                num_level: props.num_level,
            };
            save_preserved(&mut preserved.num_pr, snap, raw_child);
        }
        "keepNext" => {
            parse_ppr_flag(
                doc,
                child,
                &mut props.keep_with_next,
                &mut props.raw_extras,
                raw_child,
            );
        }
        "keepLines" => {
            parse_ppr_flag(
                doc,
                child,
                &mut props.keep_lines_together,
                &mut props.raw_extras,
                raw_child,
            );
        }
        "widowControl" => props.widow_control = Some(parse_on_off(doc, child)),
        "pageBreakBefore" => {
            parse_ppr_flag(
                doc,
                child,
                &mut props.page_break_before,
                &mut props.raw_extras,
                raw_child,
            );
        }
        "rPr" => {
            let run_props = parse_run_props(doc, raw, child);
            props.mark_run_props = (!run_props.is_empty()).then(|| Box::new(run_props));
        }
        "pPrChange" => props.ppr_change = Some(Box::new(parse_prop_change(doc, raw, child, "pPr"))),
        _ => push_extra(&mut props.raw_extras, raw_child),
    }
}

/// Parses `<w:spacing>` attributes into `props`.
fn parse_spacing(doc: &Document, node: XmlNodeId, props: &mut ParagraphProps) {
    props.space_before_twips = doc
        .attribute(node, Some(W), "before")
        .and_then(|v| v.parse::<u32>().ok());
    props.space_after_twips = doc
        .attribute(node, Some(W), "after")
        .and_then(|v| v.parse::<u32>().ok());
    props.line_spacing = doc
        .attribute(node, Some(W), "line")
        .and_then(|v| v.parse::<u32>().ok())
        .map(|line| match doc.attribute(node, Some(W), "lineRule") {
            Some("exact") => LineSpacing::Exact { twips: line },
            Some("atLeast") => LineSpacing::AtLeast { twips: line },
            _ => LineSpacing::Auto { lines_240: line },
        });
}

/// Parses `<w:ind>` attributes, giving `hanging` precedence over `firstLine` (matching
/// `crate::props::ParaProps::read_indent`).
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
    }
    if let Some(hanging) = doc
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
        } else if doc.is(child, W, "cols") {
            parse_cols(doc, raw, child, &mut setup);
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

/// Parses `<w:cols>` into [`PageSetup`], preserving custom column specs in `raw_extras`.
fn parse_cols(doc: &Document, raw: &str, node: XmlNodeId, setup: &mut PageSetup) {
    let explicit_cols: Vec<XmlNodeId> = doc
        .child_elements(node)
        .filter(|&c| doc.is(c, W, "col"))
        .collect();
    if let Some(num) = doc
        .attribute(node, Some(W), "num")
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|&n| n >= 1)
    {
        setup.columns = num;
    } else if !explicit_cols.is_empty() {
        setup.columns = u8::try_from(explicit_cols.len()).unwrap_or(u8::MAX).max(1);
    }
    if let Some(space) = doc
        .attribute(node, Some(W), "space")
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|&s| s >= 0)
    {
        setup.column_space_twips = space;
    }
    let xml = node_raw_xml(doc, raw, node);
    if !xml.is_empty() {
        setup.raw_extras.push(xml);
    }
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
