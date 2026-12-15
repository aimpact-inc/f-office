//! Clipboard copy and paste for a document's source:
//!
//! - [`SourceDocument::copy`] extracts the paragraphs and runs of an [`EditRange`] with their own
//!   properties plus the styles, lists, external hyperlinks, and pictures that they reference,
//!   producing a [`Fragment`] carrying self-contained OOXML, sanitized HTML, and plain text.
//! - [`Edit::Paste`](crate::transaction::Edit::Paste) (`Work::paste`) replaces an
//!   [`EditRange`] with a [`Fragment`]: either plain text using the target place's formatting
//!   (`text_only`), or rich paragraphs and runs inserted through [`XmlPart::copy_node`] after
//!   merging any missing styles, lists, hyperlinks, and pictures into
//!   [`SourceParts`](crate::transaction::SourceParts).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use f_office_paint::ImageFormat;
use f_office_xml::{NodeKey, XmlPart, escaped};

use super::super::markup::{check_unlocked, index_in_parent, is_marker, w_child};
use super::super::{BlockChange, EditPosition, EditRange, Refusal, SourceDocument};
use super::{REMOVED_STOPS, Work, check_range, first_key, is_empty};
use crate::ns::{A, ASVG, PIC, R, REL_NUMBERING, REL_STYLES, W, W14, WP};
use crate::text::OBJECT_REPLACEMENT;
use crate::text_source::Affinity;

/// Private namespace URI for the self-contained clipboard XML envelope.
const CLIPBOARD_NS: &str = "urn:f-office:clipboard";

/// Range and annotation markers stripped from copied clipboard subtrees so pasted fragments never
/// introduce orphaned or duplicate bookmark/comment anchors.
const STRIPPED_MARKERS: [&str; 6] = [
    "bookmarkStart",
    "bookmarkEnd",
    "commentRangeStart",
    "commentRangeEnd",
    "commentReference",
    "proofErr",
];

/// Elements whose `w:id` attribute identifies a tracked change and must be re-minted on paste.
const ANNOTATION_ELEMENTS: [&str; 4] = ["ins", "del", "moveTo", "moveFrom"];

/// A copied piece of a document's source (**Clipboard fragment**): the paragraphs and runs of a
/// range with their own properties plus referenced styles, lists, hyperlinks, and pictures, as
/// WordprocessingML, HTML, and plain text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Fragment {
    /// Self-contained OOXML fragment (`<fo:clipboard>` envelope or raw WordprocessingML).
    pub ooxml: String,
    /// Sanitized HTML representation for external clipboard compatibility.
    pub html: String,
    /// Plain text representation, paragraphs separated by `\n`.
    pub plain_text: String,
}

impl Fragment {
    /// Builds a clipboard fragment from its three representations.
    #[must_use]
    pub const fn new(ooxml: String, html: String, plain_text: String) -> Self {
        Self {
            ooxml,
            html,
            plain_text,
        }
    }

    /// Builds a plain-text-only clipboard fragment.
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            ooxml: String::new(),
            html: String::new(),
            plain_text: text.into(),
        }
    }
}

/// Extracted parts of a parsed clipboard fragment ready for merging and pasting.
struct ParsedFragment {
    /// Serialized `<fo:body ...><w:p>...</w:p></fo:body>` element to stage into `self.part`.
    body_xml: String,
    /// Optional `<w:styles ...>...</w:styles>` element carrying referenced style definitions.
    styles_xml: Option<String>,
    /// Optional `<w:numbering ...>...</w:numbering>` element carrying referenced list definitions.
    numbering_xml: Option<String>,
    /// External hyperlink relationships `(old_rid, url)`.
    external_rels: Vec<(String, String)>,
    /// Embedded picture media `(old_rid, extension, content_type, bytes)`.
    media: Vec<(String, String, String, Vec<u8>)>,
}

/// References collected from copied paragraphs so their definitions travel with the fragment.
#[derive(Default)]
struct CopiedRefs {
    styles: BTreeSet<String>,
    nums: BTreeSet<String>,
    hyperlinks: BTreeSet<String>,
    images: BTreeSet<String>,
}

impl SourceDocument {
    /// Copies `range` into a self-contained [`Fragment`] holding WordprocessingML (paragraphs and
    /// runs with their own properties plus referenced styles, lists, hyperlinks, and pictures),
    /// sanitized HTML, and plain text.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchParagraph`], [`Refusal::OffText`], or [`Refusal::Backward`] when
    /// `range` does not name a valid forward span of the current version's text.
    pub fn copy(&self, range: EditRange) -> Result<Fragment, Refusal> {
        let mut work = Work::new(
            (self.main.clone(), self.parts.clone()),
            (self.markup_mode, &self.definitions),
            self.next_annotation,
        );
        let paragraphs = work.range_paragraphs(range)?;
        validate_endpoints(&work, range)?;
        if range.start.paragraph == range.end.paragraph && range.start.offset == range.end.offset {
            return Ok(Fragment::default());
        }

        let (plain_text, fo_body) = work.extract_range_into_body(&paragraphs, range)?;
        let mut refs = CopiedRefs::default();
        collect_subtree_refs(&work.part, fo_body, &mut refs);
        let html = render_body_html(&work.part, &self.parts, fo_body);
        let body_xml = serialize_child_element(&work.part, fo_body, "fo:body")?;
        let styles_xml = extract_referenced_styles(&self.parts, &mut refs);
        let numbering_xml = extract_referenced_numbering(&self.parts, &refs.nums);
        let rels_xml = serialize_external_rels(&self.parts, &refs.hyperlinks);
        let media_xml = serialize_media_items(&self.parts, &refs.images);

        let mut ooxml = format!(r#"<fo:clipboard xmlns:fo="{CLIPBOARD_NS}">"#);
        ooxml.push_str(&body_xml);
        if let Some(styles) = styles_xml {
            ooxml.push_str(&styles);
        }
        if let Some(numbering) = numbering_xml {
            ooxml.push_str(&numbering);
        }
        ooxml.push_str(&rels_xml);
        ooxml.push_str(&media_xml);
        ooxml.push_str("</fo:clipboard>");

        Ok(Fragment {
            ooxml,
            html,
            plain_text,
        })
    }
}

/// Checks that both endpoints of `range` lie on valid character boundaries of their paragraphs.
fn validate_endpoints(work: &Work<'_>, range: EditRange) -> Result<(), Refusal> {
    let start_map = work.text_map(range.start.paragraph)?;
    check_range(&start_map, &(range.start.offset..range.start.offset))?;
    let end_map = work.text_map(range.end.paragraph)?;
    check_range(&end_map, &(range.end.offset..range.end.offset))?;
    Ok(())
}

impl Work<'_> {
    /// Slices `paragraphs` to `range` on this throwaway work copy, copies the selected paragraphs
    /// and runs into a temporary `<fo:body>` element on the root, and returns `(plain_text,
    /// fo_body)`.
    fn extract_range_into_body(
        &mut self,
        paragraphs: &[NodeKey],
        range: EditRange,
    ) -> Result<(String, NodeKey), Refusal> {
        let root = self.part.root_element()?;
        let fo_body = append_fo_body(&mut self.part, root)?;
        let last_idx = paragraphs.len().saturating_sub(1);
        let mut plain_lines = Vec::with_capacity(paragraphs.len());

        for (idx, &paragraph) in paragraphs.iter().enumerate() {
            let local = self.local_range(range, paragraph)?;
            let is_interior = idx > 0 && idx < last_idx;
            if idx == last_idx {
                self.split_copy_boundary(paragraph, local.end, Affinity::Before)?;
            }
            if idx == 0 {
                self.split_copy_boundary(paragraph, local.start, Affinity::After)?;
            }
            let map = self.text_map(paragraph)?;
            let slice = map.text().get(local.clone()).ok_or(Refusal::OffText)?;
            // The plain text leaves out the objects in their text lines, such as pictures.
            plain_lines.push(slice.replace(OBJECT_REPLACEMENT, ""));
            let selected =
                select_paragraph_children(&self.part, paragraph, &map, &local, is_interior);
            self.copy_paragraph_into(paragraph, &selected, fo_body)?;
        }
        Ok((plain_lines.join("\n"), fo_body))
    }

    /// Splits runs/containers at `offset` inside `paragraph` on a throwaway copy; falls back to
    /// splitting only the run when a non-splittable wrapper (e.g. a content control) encloses it.
    fn split_copy_boundary(
        &mut self,
        paragraph: NodeKey,
        offset: usize,
        affinity: Affinity,
    ) -> Result<(), Refusal> {
        let map = self.text_map(paragraph)?;
        if offset == 0 || offset >= map.text().len() {
            return Ok(());
        }
        let pos = EditPosition::new(paragraph, offset, affinity);
        if self.boundary(paragraph, &map, pos).is_err() {
            let _ = self.split_run_at(paragraph, offset);
        }
        Ok(())
    }

    /// Appends a cleaned copy of `paragraph` with its `<w:pPr>` (minus `w:sectPr`/`w:pPrChange`)
    /// and `selected` direct content children into `fo_body`.
    fn copy_paragraph_into(
        &mut self,
        paragraph: NodeKey,
        selected: &[NodeKey],
        fo_body: NodeKey,
    ) -> Result<(), Refusal> {
        let at = self.part.child_count(fo_body);
        let copy_p = self.part.copy_node(paragraph, false, fo_body, at)?;
        self.part.remove_attribute(copy_p, Some(W14), "paraId")?;
        self.part.remove_attribute(copy_p, Some(W14), "textId")?;
        if let Some(ppr) = w_child(&self.part, paragraph, "pPr") {
            let copy_ppr = self.part.copy_node(ppr, true, copy_p, 0)?;
            self.remove_children(copy_ppr, &["sectPr", "pPrChange"])?;
            self.remove_if_empty(copy_ppr)?;
        }
        for &child in selected {
            let end = self.part.child_count(copy_p);
            let copied = self.part.copy_node(child, true, copy_p, end)?;
            self.strip_markers_within(copied)?;
        }
        Ok(())
    }

    /// Recursively removes bookmark, comment, and proofing markers inside `node`.
    fn strip_markers_within(&mut self, node: NodeKey) -> Result<(), Refusal> {
        if STRIPPED_MARKERS
            .iter()
            .any(|local| self.part.is(node, W, local))
        {
            return self.remove(node);
        }
        let children: Vec<NodeKey> = self.part.children(node).collect();
        for child in children {
            self.strip_markers_within(child)?;
        }
        Ok(())
    }

    /// Lowers [`Edit::Paste`](crate::transaction::Edit::Paste) onto this transaction, replacing `range` with `fragment`.
    pub(super) fn paste(
        &mut self,
        range: EditRange,
        fragment: &Fragment,
        text_only: bool,
    ) -> Result<EditRange, Refusal> {
        validate_endpoints(self, range)?;
        let single = range.start.paragraph == range.end.paragraph;
        if single && range.start.offset > range.end.offset {
            return Err(Refusal::Backward);
        }
        if !single {
            self.between(range.start.paragraph, range.end.paragraph)?;
        }
        check_unlocked(&self.part, range.start.paragraph)?;
        check_unlocked(&self.part, range.end.paragraph)?;

        let use_plain =
            text_only || (fragment.ooxml.trim().is_empty() && fragment.html.trim().is_empty());
        if use_plain {
            return self.paste_plain(range, &fragment.plain_text);
        }
        let parsed = parse_fragment_input(fragment, self.parts.limits())?;
        self.paste_rich(range, &parsed)
    }

    /// Pastes plain text (splitting on `\r\n` / `\n` into paragraphs) in place of `range`,
    /// preserving the formatting of the target place.
    fn paste_plain(&mut self, range: EditRange, raw: &str) -> Result<EditRange, Refusal> {
        let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
        let mut lines = normalized.split('\n');
        let first = lines.next().unwrap_or("");
        let mut caret = self.replace(range, first)?;
        for line in lines {
            caret = self.split_keeping_list(caret)?;
            if !line.is_empty() {
                caret = self.insert(caret, line)?;
            }
        }
        Ok(EditRange::caret(caret))
    }

    /// Pastes a parsed rich fragment in place of `range`: merges referenced styles, lists,
    /// hyperlinks, and pictures, then inserts paragraphs and runs via [`XmlPart::copy_node`].
    fn paste_rich(
        &mut self,
        range: EditRange,
        parsed: &ParsedFragment,
    ) -> Result<EditRange, Refusal> {
        self.merge_styles(parsed.styles_xml.as_deref())?;
        let num_map = self.merge_numbering(parsed.numbering_xml.as_deref())?;
        let rel_map = self.merge_rels_and_media(&parsed.external_rels, &parsed.media)?;

        let at = self.delete_paste_range(range)?;
        let root = self.part.root_element()?;
        let stage_idx = self.part.child_count(root);
        let keys = self
            .part
            .replace_children(root, stage_idx..stage_idx, &parsed.body_xml)?;
        let staged = first_key(&keys)?;

        self.rewrite_staged_subtree(staged, &num_map, &rel_map)?;
        let frag_paras: Vec<NodeKey> = self
            .part
            .children(staged)
            .filter(|child| self.part.is(*child, W, "p"))
            .collect();

        let caret = match frag_paras.as_slice() {
            [] => at,
            [only] => self.paste_single_paragraph(at, *only)?,
            [first, rest @ ..] => self.paste_multiple_paragraphs(at, *first, rest)?,
        };
        self.remove(staged)?;
        Ok(EditRange::caret(caret))
    }

    /// Deletes a non-empty `range` before rich paste and returns the resulting insertion caret.
    fn delete_paste_range(&mut self, range: EditRange) -> Result<EditPosition, Refusal> {
        let single = range.start.paragraph == range.end.paragraph;
        if single && range.start.offset == range.end.offset {
            return Ok(range.start);
        }
        if single {
            self.delete_in(range.start.paragraph, range.start.offset..range.end.offset)?;
        } else {
            self.delete_across(
                (range.start.paragraph, range.start.offset),
                (range.end.paragraph, range.end.offset),
            )?;
        }
        Ok(EditPosition::new(
            range.start.paragraph,
            range.start.offset,
            Affinity::After,
        ))
    }

    /// Inserts the runs/content of a single-paragraph fragment `source_p` at `at` via
    /// [`XmlPart::copy_node`]. Adopts `source_p`'s `<w:pPr>` only when `at.paragraph` is empty.
    fn paste_single_paragraph(
        &mut self,
        at: EditPosition,
        source_p: NodeKey,
    ) -> Result<EditPosition, Refusal> {
        let before_map = self.text_map(at.paragraph)?;
        let before_empty = is_empty(&before_map);
        let before_len = before_map.text().len();
        if before_empty {
            self.adopt_ppr_preserving_sect(at.paragraph, source_p)?;
        }
        let map = self.text_map(at.paragraph)?;
        let insert_idx = self.boundary(at.paragraph, &map, at)?;
        self.copy_paragraph_content(source_p, at.paragraph, insert_idx)?;
        let after_len = self.text_map(at.paragraph)?.text().len();
        let inserted = after_len.saturating_sub(before_len);
        self.text_changed(at.paragraph, at.offset..at.offset, inserted);
        Ok(EditPosition::new(
            at.paragraph,
            at.offset + inserted,
            Affinity::Before,
        ))
    }

    /// Inserts a multi-paragraph fragment `[first, rest..]` at `at` via [`XmlPart::copy_node`].
    fn paste_multiple_paragraphs(
        &mut self,
        at: EditPosition,
        first: NodeKey,
        rest: &[NodeKey],
    ) -> Result<EditPosition, Refusal> {
        let (last, middle) = rest.split_last().ok_or(Refusal::InvalidValue)?;
        let head_empty = at.offset == 0 && self.text_map(at.paragraph)?.walk().stops.is_empty();
        let tail_caret = self.split_keeping_list(at)?;
        let tail_para = tail_caret.paragraph;

        // First fragment paragraph appends to `at.paragraph`.
        let head_before = self.text_map(at.paragraph)?.text().len();
        if head_empty {
            self.adopt_ppr_preserving_sect(at.paragraph, first)?;
        }
        let head_end = self.part.child_count(at.paragraph);
        self.copy_paragraph_content(first, at.paragraph, head_end)?;
        let head_after = self.text_map(at.paragraph)?.text().len();
        self.text_changed(
            at.paragraph,
            at.offset..at.offset,
            head_after.saturating_sub(head_before),
        );

        // Middle fragment paragraphs are deep-copied before `tail_para`.
        let parent = self
            .part
            .parent(tail_para)
            .ok_or(Refusal::NoSuchParagraph)?;
        for &mid in middle {
            let tail_idx =
                index_in_parent(&self.part, tail_para).ok_or(Refusal::NoSuchParagraph)?;
            let copied = self.part.copy_node(mid, true, parent, tail_idx)?;
            self.changes.record(BlockChange::Inserted { node: copied });
        }

        // Last fragment paragraph prepends before any existing tail content in `tail_para`.
        let tail_before_map = self.text_map(tail_para)?;
        let tail_empty = is_empty(&tail_before_map);
        let tail_before_len = tail_before_map.text().len();
        if tail_empty {
            self.adopt_ppr_preserving_sect(tail_para, *last)?;
        }
        let insert_idx = self.properties_count(tail_para);
        self.copy_paragraph_content(*last, tail_para, insert_idx)?;
        let tail_after_len = self.text_map(tail_para)?.text().len();
        let added_last = tail_after_len.saturating_sub(tail_before_len);
        self.text_changed(tail_para, 0..0, added_last);
        Ok(EditPosition::new(tail_para, added_last, Affinity::Before))
    }

    /// Deep-copies all non-`w:pPr` children of `source_p` into `target_p` starting at `index` via
    /// [`XmlPart::copy_node`].
    fn copy_paragraph_content(
        &mut self,
        source_p: NodeKey,
        target_p: NodeKey,
        mut index: usize,
    ) -> Result<(), Refusal> {
        let children: Vec<NodeKey> = self
            .part
            .children(source_p)
            .filter(|child| !self.part.is(*child, W, "pPr"))
            .collect();
        for child in children {
            self.part.copy_node(child, true, target_p, index)?;
            index += 1;
        }
        Ok(())
    }

    /// Replaces `target_p`'s `<w:pPr>` with a copy of `source_p`'s `<w:pPr>` when `source_p` has
    /// one, preserving any existing `<w:sectPr>` on `target_p`.
    fn adopt_ppr_preserving_sect(
        &mut self,
        target_p: NodeKey,
        source_p: NodeKey,
    ) -> Result<(), Refusal> {
        let Some(src_ppr) = w_child(&self.part, source_p, "pPr") else {
            return Ok(());
        };
        let saved_sect =
            w_child(&self.part, target_p, "pPr").and_then(|ppr| w_child(&self.part, ppr, "sectPr"));
        if let Some(old_ppr) = w_child(&self.part, target_p, "pPr") {
            let copy = self.part.copy_node(src_ppr, true, target_p, 0)?;
            if let Some(sect) = saved_sect {
                let at = self.before_change_record(copy);
                self.part.move_node(sect, copy, at)?;
            }
            self.remove(old_ppr)?;
        } else {
            self.part.copy_node(src_ppr, true, target_p, 0)?;
        }
        Ok(())
    }

    /// Merges missing `<w:style>` definitions from `styles_xml` into the target document's styles
    /// part. Existing styles with the same `w:styleId` are kept untouched.
    fn merge_styles(&mut self, styles_xml: Option<&str>) -> Result<(), Refusal> {
        let Some(xml) = styles_xml else {
            return Ok(());
        };
        let name = match self.parts.part_by_type(REL_STYLES) {
            Some(name) => name,
            None => self.add_styles_part()?,
        };
        let target = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        let root = target.root_element()?;
        let existing_ids: BTreeSet<String> = target
            .children(root)
            .filter(|child| target.is(*child, W, "style"))
            .filter_map(|child| {
                target
                    .attribute(child, Some(W), "styleId")
                    .map(str::to_owned)
            })
            .collect();
        let existing_defaults: BTreeSet<String> = target
            .children(root)
            .filter(|child| {
                target.is(*child, W, "style")
                    && target
                        .attribute(*child, Some(W), "default")
                        .is_some_and(crate::on_off::on_only_for_1_or_true)
            })
            .map(|child| {
                target
                    .attribute(child, Some(W), "type")
                    .unwrap_or("paragraph")
                    .to_owned()
            })
            .collect();

        let stage_at = target.child_count(root);
        let staged_keys = target.replace_children(root, stage_at..stage_at, xml)?;
        let staged = first_key(&staged_keys)?;
        let incoming: Vec<NodeKey> = target
            .children(staged)
            .filter(|child| target.is(*child, W, "style"))
            .collect();

        for style in incoming {
            let Some(id) = target
                .attribute(style, Some(W), "styleId")
                .map(str::to_owned)
            else {
                continue;
            };
            if existing_ids.contains(&id) {
                continue;
            }
            let kind = target
                .attribute(style, Some(W), "type")
                .unwrap_or("paragraph")
                .to_owned();
            let insert_at = index_in_parent(target, staged).unwrap_or(stage_at);
            let copied = target.copy_node(style, true, root, insert_at)?;
            if existing_defaults.contains(&kind) {
                target.remove_attribute(copied, Some(W), "default")?;
            }
        }
        let staged_now = index_in_parent(target, staged).ok_or(Refusal::NoSuchElement)?;
        target.replace_children(root, staged_now..staged_now + 1, "")?;
        Ok(())
    }

    /// Merges referenced `<w:abstractNum>` and `<w:num>` definitions from `numbering_xml` into
    /// the target document's numbering part, returning a map from fragment `numId` to target
    /// `numId`. Reuses an existing `numId` when its abstract definition already matches.
    fn merge_numbering(
        &mut self,
        numbering_xml: Option<&str>,
    ) -> Result<HashMap<String, String>, Refusal> {
        let Some(xml) = numbering_xml else {
            return Ok(HashMap::new());
        };
        let name = match self.parts.part_by_type(REL_NUMBERING) {
            Some(name) => name,
            None => self.add_numbering()?,
        };
        let target = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        let root = target.root_element()?;
        let mut next_abs = largest_numbering_id(target, root, "abstractNum", "abstractNumId")
            .map_or(0, |id| id + 1);
        let mut next_num =
            largest_numbering_id(target, root, "num", "numId").map_or(1, |id| id + 1);

        let stage_at = target.child_count(root);
        let staged_keys = target.replace_children(root, stage_at..stage_at, xml)?;
        let staged = first_key(&staged_keys)?;

        let incoming_nums: Vec<(NodeKey, String, String)> = target
            .children(staged)
            .filter(|child| target.is(*child, W, "num"))
            .filter_map(|num| {
                let num_id = target.attribute(num, Some(W), "numId")?.trim().to_owned();
                let abs_id = w_child(target, num, "abstractNumId")
                    .and_then(|child| target.attribute(child, Some(W), "val"))?
                    .trim()
                    .to_owned();
                Some((num, num_id, abs_id))
            })
            .collect();

        let mut num_map = HashMap::new();
        let mut abs_map: HashMap<String, String> = HashMap::new();
        for (num_node, old_num, old_abs) in incoming_nums {
            let incoming_abs =
                find_child_by_attr(target, staged, "abstractNum", "abstractNumId", &old_abs);
            if let Some(inc_abs) = incoming_abs
                && existing_num_matches(target, root, &old_num, inc_abs)
            {
                num_map.insert(old_num.clone(), old_num);
                continue;
            }
            let new_abs = if let Some(mapped) = abs_map.get(&old_abs) {
                mapped.clone()
            } else {
                let allocated = next_abs.to_string();
                next_abs += 1;
                if let Some(inc_abs) = incoming_abs {
                    let abs_pos = first_child_position(target, root, &["num", "numIdMacAtCleanup"]);
                    let copied_abs = target.copy_node(inc_abs, true, root, abs_pos)?;
                    target.set_attribute(copied_abs, Some(W), "abstractNumId", &allocated)?;
                }
                abs_map.insert(old_abs.clone(), allocated.clone());
                allocated
            };
            let new_num = next_num.to_string();
            next_num += 1;
            let num_pos = first_child_position(target, root, &["numIdMacAtCleanup"]);
            let staged_idx = index_in_parent(target, staged).unwrap_or(num_pos);
            let insert_at = num_pos.min(staged_idx);
            let copied_num = target.copy_node(num_node, true, root, insert_at)?;
            target.set_attribute(copied_num, Some(W), "numId", &new_num)?;
            if let Some(abs_ref) = w_child(target, copied_num, "abstractNumId") {
                target.set_attribute(abs_ref, Some(W), "val", &new_abs)?;
            }
            num_map.insert(old_num, new_num);
        }

        let staged_now = index_in_parent(target, staged).ok_or(Refusal::NoSuchElement)?;
        target.replace_children(root, staged_now..staged_now + 1, "")?;
        Ok(num_map)
    }

    /// Adds referenced external hyperlink relationships and picture media parts to `self.parts`,
    /// returning a map from fragment `rId` to newly allocated target `rId`.
    fn merge_rels_and_media(
        &mut self,
        external_rels: &[(String, String)],
        media: &[(String, String, String, Vec<u8>)],
    ) -> Result<HashMap<String, String>, Refusal> {
        let mut rel_map = HashMap::new();
        for (old_rid, target_url) in external_rels {
            let new_rid = self.parts.add_relationship("hyperlink", target_url, true)?;
            rel_map.insert(old_rid.clone(), new_rid);
        }
        for (old_rid, ext, content_type, bytes) in media {
            let part_name = self.add_media(bytes, ext, content_type)?;
            let new_rid = self.parts.add_relationship("image", &part_name, false)?;
            rel_map.insert(old_rid.clone(), new_rid);
        }
        Ok(rel_map)
    }

    /// Rewrites remapped list IDs, relationship IDs, drawing IDs, and annotation IDs inside the
    /// staged `<fo:body>` subtree and strips any raw `w14:paraId`/`w14:textId`/`w:sectPr`.
    fn rewrite_staged_subtree(
        &mut self,
        staged: NodeKey,
        num_map: &HashMap<String, String>,
        rel_map: &HashMap<String, String>,
    ) -> Result<(), Refusal> {
        let mut next_drawing = self.next_drawing();
        let mut stack = vec![staged];
        while let Some(node) = stack.pop() {
            self.rewrite_one_staged_node(node, num_map, rel_map, &mut next_drawing)?;
            stack.extend(self.part.children(node));
        }
        Ok(())
    }

    /// Applies ID and attribute rewrites on a single node of the staged clipboard body.
    fn rewrite_one_staged_node(
        &mut self,
        node: NodeKey,
        num_map: &HashMap<String, String>,
        rel_map: &HashMap<String, String>,
        next_drawing: &mut u64,
    ) -> Result<(), Refusal> {
        if self.part.is(node, W, "p") {
            self.part.remove_attribute(node, Some(W14), "paraId")?;
            self.part.remove_attribute(node, Some(W14), "textId")?;
        } else if self.part.is(node, W, "pPr") {
            self.remove_children(node, &["sectPr", "pPrChange"])?;
        } else if self.part.is(node, W, "numId")
            && let Some(old) = self.part.attribute(node, Some(W), "val").map(str::to_owned)
            && let Some(new) = num_map.get(&old)
        {
            self.part.set_attribute(node, Some(W), "val", new)?;
        } else if self.part.is(node, W, "hyperlink")
            && let Some(old) = self.part.attribute(node, Some(R), "id").map(str::to_owned)
            && let Some(new) = rel_map.get(&old)
        {
            self.part.set_attribute(node, Some(R), "id", new)?;
        } else if (self.part.is(node, A, "blip") || self.part.is(node, ASVG, "svgBlip"))
            && let Some(old) = self
                .part
                .attribute(node, Some(R), "embed")
                .map(str::to_owned)
            && let Some(new) = rel_map.get(&old)
        {
            self.part.set_attribute(node, Some(R), "embed", new)?;
        } else if self.part.is(node, WP, "docPr") || self.part.is(node, PIC, "cNvPr") {
            let id = (*next_drawing).to_string();
            *next_drawing = next_drawing.saturating_add(1);
            self.part.set_attribute(node, None, "id", &id)?;
        } else if ANNOTATION_ELEMENTS
            .iter()
            .any(|local| self.part.is(node, W, local))
            && self.part.attribute(node, Some(W), "id").is_some()
        {
            let id = self.next_annotation().to_string();
            self.part.set_attribute(node, Some(W), "id", &id)?;
        }
        Ok(())
    }
}

/// Appends an empty `<fo:body>` carrying every namespace binding in scope on `root`.
fn append_fo_body(part: &mut XmlPart, root: NodeKey) -> Result<NodeKey, Refusal> {
    let mut open = format!(r#"<fo:body xmlns:fo="{CLIPBOARD_NS}""#);
    for (prefix, uri) in part.namespaces_in_scope(root) {
        if prefix == "fo" {
            continue;
        }
        if prefix.is_empty() {
            let _ = write!(open, r#" xmlns="{}""#, escaped(&uri));
        } else {
            let _ = write!(open, r#" xmlns:{prefix}="{}""#, escaped(&uri));
        }
    }
    open.push_str("/>");
    let end = part.child_count(root);
    let keys = part.replace_children(root, end..end, &open)?;
    first_key(&keys)
}

/// Collects the direct non-`w:pPr` children of `paragraph` covered by `local` (or all content
/// children for interior paragraphs of a multi-paragraph copy).
fn select_paragraph_children(
    part: &XmlPart,
    paragraph: NodeKey,
    map: &crate::text_source::TextSourceMap,
    local: &Range<usize>,
    is_interior: bool,
) -> Vec<NodeKey> {
    if is_interior {
        return part
            .children(paragraph)
            .filter(|&child| {
                part.name(child).is_some() && !part.is(child, W, "pPr") && !is_marker(part, child)
            })
            .collect();
    }
    let mut picked_set = Vec::new();
    let walk = map.walk();
    for piece in &walk.pieces {
        if piece.start < local.end
            && local.start < piece.end()
            && let Some(top) = direct_child_of(part, paragraph, piece.node)
            && !picked_set.contains(&top)
        {
            picked_set.push(top);
        }
    }
    for stop in &walk.stops {
        let inside = if stop.width > 0 {
            local.start <= stop.at && stop.at + stop.width <= local.end
        } else {
            REMOVED_STOPS.contains(&stop.element) && local.start <= stop.at && stop.at <= local.end
        };
        if inside
            && let Some(top) = direct_child_of(part, paragraph, stop.node)
            && !picked_set.contains(&top)
        {
            picked_set.push(top);
        }
    }
    // Preserve exact document child order.
    part.children(paragraph)
        .filter(|child| picked_set.contains(child))
        .collect()
}

/// Walks up from `node` until the direct child of `ancestor` is reached.
fn direct_child_of(part: &XmlPart, ancestor: NodeKey, mut node: NodeKey) -> Option<NodeKey> {
    loop {
        let parent = part.parent(node)?;
        if parent == ancestor {
            return Some(node);
        }
        node = parent;
    }
}

/// Scans `root` recursively for referenced styles, list IDs, hyperlink relationships, and picture
/// media relationships.
fn collect_subtree_refs(part: &XmlPart, root: NodeKey, refs: &mut CopiedRefs) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if (part.is(node, W, "pStyle") || part.is(node, W, "rStyle"))
            && let Some(val) = part.attribute(node, Some(W), "val")
            && !val.trim().is_empty()
        {
            refs.styles.insert(val.trim().to_owned());
        } else if part.is(node, W, "numId")
            && let Some(val) = part.attribute(node, Some(W), "val")
            && !matches!(val.trim(), "" | "0")
        {
            refs.nums.insert(val.trim().to_owned());
        } else if part.is(node, W, "hyperlink")
            && let Some(id) = part.attribute(node, Some(R), "id")
            && !id.trim().is_empty()
        {
            refs.hyperlinks.insert(id.trim().to_owned());
        } else if (part.is(node, A, "blip") || part.is(node, ASVG, "svgBlip"))
            && let Some(id) = part.attribute(node, Some(R), "embed")
            && !id.trim().is_empty()
        {
            refs.images.insert(id.trim().to_owned());
        }
        stack.extend(part.children(node));
    }
}

/// Serializes `element` (a direct child of `part`'s root) by isolating it on a cloned `XmlPart`
/// and extracting `<tag ...>...</tag>`.
fn serialize_child_element(
    part: &XmlPart,
    element: NodeKey,
    tag_name: &str,
) -> Result<String, Refusal> {
    let mut clone = part.clone();
    let root = clone.root_element()?;
    let others: Vec<NodeKey> = clone
        .children(root)
        .filter(|&child| child != element)
        .collect();
    for other in others.into_iter().rev() {
        if let Some(idx) = index_in_parent(&clone, other) {
            clone.replace_children(root, idx..idx + 1, "")?;
        }
    }
    let xml = String::from_utf8(clone.to_bytes())
        .map_err(|_| Refusal::Xml(f_office_xml::Error::NotUtf8("UTF-8".to_owned())))?;
    let start_pat = format!("<{tag_name}");
    let start = xml.find(&start_pat).ok_or(Refusal::NoSuchElement)?;
    let close_pat = format!("</{tag_name}>");
    if let Some(close) = xml.rfind(&close_pat) {
        return Ok(xml[start..close + close_pat.len()].to_owned());
    }
    let self_close = xml[start..].find("/>").ok_or(Refusal::NoSuchElement)?;
    Ok(xml[start..start + self_close + 2].to_owned())
}

/// Extracts `<w:styles ...>...</w:styles>` containing all styles referenced by `refs.styles`
/// (expanded transitively through `w:basedOn`, `w:next`, `w:link`), adding any `w:numId`
/// referenced by those styles to `refs.nums`.
fn extract_referenced_styles(
    parts: &super::super::SourceParts,
    refs: &mut CopiedRefs,
) -> Option<String> {
    if refs.styles.is_empty() {
        return None;
    }
    let styles_name = parts.part_by_type(REL_STYLES)?;
    let styles_part = parts.xml(&styles_name)?;
    let root = styles_part.root_element().ok()?;
    let needed = expand_style_closure(styles_part, root, refs);
    prune_root_children(styles_part, |part, child| {
        part.is(child, W, "style")
            && part
                .attribute(child, Some(W), "styleId")
                .is_some_and(|id| needed.contains(id.trim()))
    })
}

/// Computes the transitive closure of referenced style IDs and records any list IDs they reference.
fn expand_style_closure(
    styles_part: &XmlPart,
    root: NodeKey,
    refs: &mut CopiedRefs,
) -> BTreeSet<String> {
    let mut needed = refs.styles.clone();
    let mut queue: Vec<String> = refs.styles.iter().cloned().collect();
    while let Some(id) = queue.pop() {
        let Some(style_node) = find_child_by_attr(styles_part, root, "style", "styleId", &id)
        else {
            continue;
        };
        enqueue_linked_styles(styles_part, style_node, &mut needed, &mut queue);
        collect_subtree_refs(styles_part, style_node, refs);
    }
    needed
}

/// Adds `basedOn`, `next`, and `link` targets of `style_node` to `needed` and `queue`.
fn enqueue_linked_styles(
    styles_part: &XmlPart,
    style_node: NodeKey,
    needed: &mut BTreeSet<String>,
    queue: &mut Vec<String>,
) {
    for link_tag in ["basedOn", "next", "link"] {
        if let Some(val) = w_child(styles_part, style_node, link_tag)
            .and_then(|node| styles_part.attribute(node, Some(W), "val"))
            .map(str::trim)
            .filter(|v| !v.is_empty())
            && needed.insert(val.to_owned())
        {
            queue.push(val.to_owned());
        }
    }
}

/// Extracts `<w:numbering ...>...</w:numbering>` containing `<w:abstractNum>` and `<w:num>`
/// elements referenced by `num_ids`.
fn extract_referenced_numbering(
    parts: &super::super::SourceParts,
    num_ids: &BTreeSet<String>,
) -> Option<String> {
    if num_ids.is_empty() {
        return None;
    }
    let name = parts.part_by_type(REL_NUMBERING)?;
    let part = parts.xml(&name)?;
    let root = part.root_element().ok()?;
    let abs_ids = referenced_abstract_num_ids(part, root, num_ids);
    if abs_ids.is_empty() {
        return None;
    }
    prune_root_children(part, |clone, child| {
        (clone.is(child, W, "abstractNum")
            && clone
                .attribute(child, Some(W), "abstractNumId")
                .is_some_and(|id| abs_ids.contains(id.trim())))
            || (clone.is(child, W, "num")
                && clone
                    .attribute(child, Some(W), "numId")
                    .is_some_and(|id| num_ids.contains(id.trim())))
    })
}

/// Collects the `w:abstractNumId` values referenced by `<w:num>` entries in `num_ids`.
fn referenced_abstract_num_ids(
    part: &XmlPart,
    root: NodeKey,
    num_ids: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut abs_ids = BTreeSet::new();
    for child in part.children(root) {
        if part.is(child, W, "num")
            && part
                .attribute(child, Some(W), "numId")
                .is_some_and(|id| num_ids.contains(id.trim()))
            && let Some(abs) = w_child(part, child, "abstractNumId")
                .and_then(|node| part.attribute(node, Some(W), "val"))
        {
            abs_ids.insert(abs.trim().to_owned());
        }
    }
    abs_ids
}

/// Clones `part`, removes root children failing `keep`, and returns the serialized element (without
/// XML declaration) if at least one child was kept.
fn prune_root_children(part: &XmlPart, keep: impl Fn(&XmlPart, NodeKey) -> bool) -> Option<String> {
    let mut clone = part.clone();
    let clone_root = clone.root_element().ok()?;
    let mut kept = 0_usize;
    let children: Vec<NodeKey> = clone.children(clone_root).collect();
    for (idx, child) in children.into_iter().enumerate().rev() {
        if keep(&clone, child) {
            kept += 1;
        } else {
            clone.replace_children(clone_root, idx..idx + 1, "").ok()?;
        }
    }
    if kept == 0 {
        return None;
    }
    strip_xml_declaration(&String::from_utf8(clone.to_bytes()).ok()?)
}

/// Serializes referenced external hyperlink relationships into `<fo:relationships>...</fo:relationships>`.
fn serialize_external_rels(parts: &super::super::SourceParts, ids: &BTreeSet<String>) -> String {
    let mut items = String::new();
    for id in ids {
        if let Some((_, target, true)) = parts.relationship(id) {
            let _ = write!(
                items,
                r#"<fo:rel id="{}" target="{}"/>"#,
                escaped(id),
                escaped(&target)
            );
        }
    }
    if items.is_empty() {
        items
    } else {
        format!("<fo:relationships>{items}</fo:relationships>")
    }
}

/// Serializes referenced picture media parts into `<fo:mediaList>...</fo:mediaList>`.
fn serialize_media_items(parts: &super::super::SourceParts, ids: &BTreeSet<String>) -> String {
    let mut items = String::new();
    for id in ids {
        let Some((_, target, false)) = parts.relationship(id) else {
            continue;
        };
        let Some(bytes) = parts.bytes(&target) else {
            continue;
        };
        let (ext, content_type) = media_extension_and_type(&target, &bytes);
        let encoded = BASE64.encode(&bytes);
        let _ = write!(
            items,
            r#"<fo:media id="{}" ext="{}" contentType="{}">{encoded}</fo:media>"#,
            escaped(id),
            escaped(&ext),
            escaped(content_type)
        );
    }
    if items.is_empty() {
        items
    } else {
        format!("<fo:mediaList>{items}</fo:mediaList>")
    }
}

/// Determines the file extension and MIME content type of an embedded media part.
fn media_extension_and_type(part_name: &str, bytes: &[u8]) -> (String, &'static str) {
    let ext = part_name
        .rsplit('.')
        .next()
        .filter(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase);
    match ImageFormat::detect(bytes) {
        ImageFormat::Png => ("png".to_owned(), "image/png"),
        ImageFormat::Jpeg => ("jpg".to_owned(), "image/jpeg"),
        ImageFormat::Gif => ("gif".to_owned(), "image/gif"),
        ImageFormat::Bmp => ("bmp".to_owned(), "image/bmp"),
        ImageFormat::Tiff => ("tiff".to_owned(), "image/tiff"),
        ImageFormat::Emf => ("emf".to_owned(), "image/x-emf"),
        ImageFormat::Wmf => ("wmf".to_owned(), "image/x-wmf"),
        ImageFormat::Svg => ("svg".to_owned(), "image/svg+xml"),
        ImageFormat::EffectPicture | ImageFormat::Unknown => match ext.as_deref() {
            Some("svg") => ("svg".to_owned(), "image/svg+xml"),
            Some("png") => ("png".to_owned(), "image/png"),
            Some("jpg" | "jpeg") => ("jpg".to_owned(), "image/jpeg"),
            Some("webp") => ("webp".to_owned(), "image/webp"),
            Some(other) => (other.to_owned(), "application/octet-stream"),
            None => ("bin".to_owned(), "application/octet-stream"),
        },
    }
}

/// Strips a leading XML declaration (`<?xml ...?>`) and surrounding whitespace.
fn strip_xml_declaration(xml: &str) -> Option<String> {
    let trimmed = xml.trim_start();
    let rest = if let Some(after) = trimmed.strip_prefix("<?xml") {
        let end = after.find("?>")?;
        after[end + 2..].trim()
    } else {
        trimmed.trim()
    };
    (!rest.is_empty()).then(|| rest.to_owned())
}

/// Parses `fragment`'s `ooxml` (falling back to sanitized `html`) into a [`ParsedFragment`].
fn parse_fragment_input(
    fragment: &Fragment,
    limits: &f_office_xml::Limits,
) -> Result<ParsedFragment, Refusal> {
    let raw = fragment.ooxml.trim();
    if raw.is_empty() {
        let html_body = html_to_fo_body(&fragment.html);
        return Ok(ParsedFragment {
            body_xml: html_body,
            styles_xml: None,
            numbering_xml: None,
            external_rels: Vec::new(),
            media: Vec::new(),
        });
    }
    let parsed_part =
        match XmlPart::parse(Arc::from(raw.as_bytes()), limits, crate::ns::STRICT_ALIASES) {
            Ok(part) if has_recognized_root(&part) => part,
            _ => {
                // Accept bare `<w:p>...</w:p>` fragments with or without `xmlns:w` declarations.
                let wrapped =
                    format!(r#"<fo:body xmlns:fo="{CLIPBOARD_NS}" xmlns:w="{W}">{raw}</fo:body>"#);
                XmlPart::parse(
                    Arc::from(wrapped.into_bytes()),
                    limits,
                    crate::ns::STRICT_ALIASES,
                )
                .map_err(|_| Refusal::InvalidValue)?
            }
        };
    let root = parsed_part
        .root_element()
        .map_err(|_| Refusal::InvalidValue)?;
    if parsed_part.is(root, CLIPBOARD_NS, "clipboard") {
        return extract_clipboard_envelope(&parsed_part, root);
    }
    if parsed_part.is(root, CLIPBOARD_NS, "body") {
        let body_xml = strip_xml_declaration(
            &String::from_utf8(parsed_part.to_bytes()).map_err(|_| Refusal::InvalidValue)?,
        )
        .ok_or(Refusal::InvalidValue)?;
        return Ok(ParsedFragment {
            body_xml,
            styles_xml: None,
            numbering_xml: None,
            external_rels: Vec::new(),
            media: Vec::new(),
        });
    }
    // Standard `<w:document><w:body>...</w:body></w:document>` or single `<w:p>`.
    extract_raw_wml(&parsed_part)
}

/// Returns whether `part`'s root element is a recognized clipboard or WordprocessingML element.
fn has_recognized_root(part: &XmlPart) -> bool {
    let Ok(root) = part.root_element() else {
        return false;
    };
    part.is(root, CLIPBOARD_NS, "clipboard")
        || part.is(root, CLIPBOARD_NS, "body")
        || part.is(root, W, "document")
        || part.is(root, W, "p")
}

/// Extracts all sections from a `<fo:clipboard>` envelope.
fn extract_clipboard_envelope(part: &XmlPart, root: NodeKey) -> Result<ParsedFragment, Refusal> {
    let mut body_xml = None;
    let mut styles_xml = None;
    let mut numbering_xml = None;
    let mut external_rels = Vec::new();
    let mut media = Vec::new();

    for child in part.children(root) {
        if part.is(child, CLIPBOARD_NS, "body") {
            body_xml = Some(serialize_child_element(part, child, "fo:body")?);
        } else if part.is(child, W, "styles") {
            let tag = element_qualified_tag(part, child, "w:styles");
            styles_xml = Some(serialize_child_element(part, child, &tag)?);
        } else if part.is(child, W, "numbering") {
            let tag = element_qualified_tag(part, child, "w:numbering");
            numbering_xml = Some(serialize_child_element(part, child, &tag)?);
        } else if part.is(child, CLIPBOARD_NS, "relationships") {
            read_external_rels(part, child, &mut external_rels);
        } else if part.is(child, CLIPBOARD_NS, "mediaList") {
            read_media_list(part, child, &mut media)?;
        }
    }
    Ok(ParsedFragment {
        body_xml: body_xml.unwrap_or_else(|| format!(r#"<fo:body xmlns:fo="{CLIPBOARD_NS}"/>"#)),
        styles_xml,
        numbering_xml,
        external_rels,
        media,
    })
}

/// Wraps raw `<w:document>` or `<w:p>` input into a `<fo:body>` payload.
fn extract_raw_wml(part: &XmlPart) -> Result<ParsedFragment, Refusal> {
    let mut clone = part.clone();
    let clone_root = clone.root_element()?;
    let fo_body = append_fo_body(&mut clone, clone_root)?;
    if clone.is(clone_root, W, "p") {
        // Wrap single `<w:p>` directly inside `<fo:body>`.
        let raw = strip_xml_declaration(
            &String::from_utf8(part.to_bytes()).map_err(|_| Refusal::InvalidValue)?,
        )
        .ok_or(Refusal::InvalidValue)?;
        let body_xml = format!(r#"<fo:body xmlns:fo="{CLIPBOARD_NS}">{raw}</fo:body>"#);
        return Ok(ParsedFragment {
            body_xml,
            styles_xml: None,
            numbering_xml: None,
            external_rels: Vec::new(),
            media: Vec::new(),
        });
    }
    let container = w_child(&clone, clone_root, "body").unwrap_or(clone_root);
    let paragraphs: Vec<NodeKey> = clone
        .children(container)
        .filter(|child| clone.is(*child, W, "p"))
        .collect();
    for para in paragraphs {
        let end = clone.child_count(fo_body);
        clone.copy_node(para, true, fo_body, end)?;
    }
    let body_xml = serialize_child_element(&clone, fo_body, "fo:body")?;
    Ok(ParsedFragment {
        body_xml,
        styles_xml: None,
        numbering_xml: None,
        external_rels: Vec::new(),
        media: Vec::new(),
    })
}

/// Returns the written start-tag name of `node`, falling back to `fallback`.
fn element_qualified_tag(part: &XmlPart, node: NodeKey, fallback: &str) -> String {
    let Some(name) = part.name(node) else {
        return fallback.to_owned();
    };
    let Some(namespace) = name.namespace else {
        return name.local.to_owned();
    };
    part.qualified_name(node, namespace, name.local)
        .unwrap_or_else(|| fallback.to_owned())
}

/// Reads `<fo:rel id="..." target="..."/>` entries from `<fo:relationships>`.
fn read_external_rels(part: &XmlPart, rels_node: NodeKey, out: &mut Vec<(String, String)>) {
    for child in part.children(rels_node) {
        if part.is(child, CLIPBOARD_NS, "rel")
            && let (Some(id), Some(target)) = (
                part.attribute(child, None, "id"),
                part.attribute(child, None, "target"),
            )
            && !id.is_empty()
            && !target.trim().is_empty()
        {
            out.push((id.to_owned(), target.to_owned()));
        }
    }
}

/// Reads and decodes `<fo:media id="..." ext="..." contentType="...">base64</fo:media>` entries.
fn read_media_list(
    part: &XmlPart,
    list_node: NodeKey,
    out: &mut Vec<(String, String, String, Vec<u8>)>,
) -> Result<(), Refusal> {
    for child in part.children(list_node) {
        if !part.is(child, CLIPBOARD_NS, "media") {
            continue;
        }
        let id = part
            .attribute(child, None, "id")
            .ok_or(Refusal::InvalidValue)?
            .to_owned();
        let ext = part
            .attribute(child, None, "ext")
            .filter(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()))
            .ok_or(Refusal::InvalidValue)?
            .to_owned();
        let content_type = part
            .attribute(child, None, "contentType")
            .ok_or(Refusal::InvalidValue)?
            .to_owned();
        let mut encoded = String::new();
        for text_node in part.children(child) {
            if let Some(text) = part.text(text_node) {
                encoded.push_str(&text);
            }
        }
        let bytes = decode_base64(&encoded).ok_or(Refusal::InvalidValue)?;
        out.push((id, ext, content_type, bytes));
    }
    Ok(())
}

/// Finds the first `w:{local}` child of `parent` whose `w:{attr}` equals `wanted` (trimmed).
fn find_child_by_attr(
    part: &XmlPart,
    parent: NodeKey,
    local: &str,
    attr: &str,
    wanted: &str,
) -> Option<NodeKey> {
    part.children(parent).find(|&child| {
        part.is(child, W, local)
            && part
                .attribute(child, Some(W), attr)
                .is_some_and(|val| val.trim() == wanted)
    })
}

/// Largest numeric `w:{attr}` among `w:{local}` children of `root`.
fn largest_numbering_id(part: &XmlPart, root: NodeKey, local: &str, attr: &str) -> Option<u32> {
    part.children(root)
        .filter(|&child| part.is(child, W, local))
        .filter_map(|child| {
            part.attribute(child, Some(W), attr)?
                .trim()
                .parse::<u32>()
                .ok()
        })
        .max()
}

/// First child index of `root` matching any of `locals`, or `child_count(root)`.
fn first_child_position(part: &XmlPart, root: NodeKey, locals: &[&str]) -> usize {
    part.children(root)
        .position(|child| locals.iter().any(|local| part.is(child, W, local)))
        .unwrap_or_else(|| part.child_count(root))
}

/// Returns whether target `numbering.xml` already defines `w:numId == old_num` with the same
/// level formats and texts as `incoming_abs` (e.g. same-document copy/paste).
fn existing_num_matches(
    part: &XmlPart,
    root: NodeKey,
    old_num: &str,
    incoming_abs: NodeKey,
) -> bool {
    let Some(existing_num) = find_child_by_attr(part, root, "num", "numId", old_num) else {
        return false;
    };
    let Some(existing_abs_id) = w_child(part, existing_num, "abstractNumId")
        .and_then(|node| part.attribute(node, Some(W), "val"))
        .map(str::trim)
    else {
        return false;
    };
    let Some(existing_abs) =
        find_child_by_attr(part, root, "abstractNum", "abstractNumId", existing_abs_id)
    else {
        return false;
    };
    abstract_num_signature(part, existing_abs) == abstract_num_signature(part, incoming_abs)
}

/// Level signature `(ilvl -> (numFmt, lvlText))` of a `w:abstractNum` for equivalence comparison.
fn abstract_num_signature(
    part: &XmlPart,
    abs: NodeKey,
) -> BTreeMap<String, (Option<String>, Option<String>)> {
    let mut sig = BTreeMap::new();
    for child in part.children(abs) {
        if !part.is(child, W, "lvl") {
            continue;
        }
        let Some(ilvl) = part.attribute(child, Some(W), "ilvl") else {
            continue;
        };
        let fmt = w_child(part, child, "numFmt")
            .and_then(|n| part.attribute(n, Some(W), "val"))
            .map(str::to_owned);
        let text = w_child(part, child, "lvlText")
            .and_then(|n| part.attribute(n, Some(W), "val"))
            .map(str::to_owned);
        sig.insert(ilvl.trim().to_owned(), (fmt, text));
    }
    sig
}

/// Renders the paragraphs inside `fo_body` to sanitized HTML (`<p>`, `<strong>`, `<em>`, `<u>`,
/// `<s>`, `<sup>`, `<sub>`, `<br>`, `<a href="...">`).
fn render_body_html(
    part: &XmlPart,
    source_parts: &super::super::SourceParts,
    fo_body: NodeKey,
) -> String {
    let mut out = String::new();
    for child in part.children(fo_body) {
        if !part.is(child, W, "p") {
            continue;
        }
        out.push_str("<p>");
        render_paragraph_children_html(part, source_parts, child, &mut out);
        out.push_str("</p>");
    }
    out
}

/// Renders the inline children of `container` (`w:p`, `w:hyperlink`, `w:ins`, etc.) to HTML.
fn render_paragraph_children_html(
    part: &XmlPart,
    source_parts: &super::super::SourceParts,
    container: NodeKey,
    out: &mut String,
) {
    for child in part.children(container) {
        if part.is(child, W, "pPr") || part.is(child, W, "del") || part.is(child, W, "moveFrom") {
            continue;
        }
        if part.is(child, W, "r") {
            render_run_node_html(part, child, out);
        } else if part.is(child, W, "hyperlink") {
            let href = part
                .attribute(child, Some(R), "id")
                .and_then(|id| source_parts.relationship(id))
                .and_then(|(_, target, external)| external.then_some(target));
            if let Some(href) = &href {
                let _ = write!(out, r#"<a href="{}">"#, escaped(href));
            }
            render_paragraph_children_html(part, source_parts, child, out);
            if href.is_some() {
                out.push_str("</a>");
            }
        } else if part.name(child).is_some() {
            render_paragraph_children_html(part, source_parts, child, out);
        }
    }
}

/// Renders a single `w:r` element to HTML using its direct `<w:rPr>` flags.
fn render_run_node_html(part: &XmlPart, run: NodeKey, out: &mut String) {
    let tags = run_html_tags(part, w_child(part, run, "rPr"));
    for tag in &tags {
        let _ = write!(out, "<{tag}>");
    }
    for child in part.children(run) {
        render_run_child_html(part, child, out);
    }
    for tag in tags.iter().rev() {
        let _ = write!(out, "</{tag}>");
    }
}

/// Renders one content child of a `w:r` element into HTML.
fn render_run_child_html(part: &XmlPart, child: NodeKey, out: &mut String) {
    if part.is(child, W, "t") {
        for text_node in part.children(child) {
            if let Some(text) = part.text(text_node) {
                out.push_str(&escaped(&text));
            }
        }
    } else if part.is(child, W, "tab") {
        out.push('\t');
    } else if part.is(child, W, "br") || part.is(child, W, "cr") {
        out.push_str("<br>");
    }
}

/// Active semantic HTML tags for a `w:rPr` element.
fn run_html_tags(part: &XmlPart, rpr: Option<NodeKey>) -> Vec<&'static str> {
    let Some(rpr) = rpr else {
        return Vec::new();
    };
    let on = |local: &str| {
        w_child(part, rpr, local).is_some_and(|node| {
            crate::on_off::on_unless_off_or_none(part.attribute(node, Some(W), "val"))
        })
    };
    let mut tags = Vec::new();
    if on("b") {
        tags.push("strong");
    }
    if on("i") {
        tags.push("em");
    }
    if w_child(part, rpr, "u")
        .is_some_and(|node| part.attribute(node, Some(W), "val") != Some("none"))
    {
        tags.push("u");
    }
    if on("strike") || on("dstrike") {
        tags.push("s");
    }
    match w_child(part, rpr, "vertAlign").and_then(|node| part.attribute(node, Some(W), "val")) {
        Some("superscript") => tags.push("sup"),
        Some("subscript") => tags.push("sub"),
        _ => {}
    }
    tags
}

/// Minimal inline style stack for converting external sanitized HTML into OOXML `<fo:body>`.
#[derive(Default)]
struct HtmlStyle {
    bold: u16,
    italic: u16,
    underline: u16,
    strike: u16,
    sup: u16,
    sub: u16,
    skip: u16,
}

impl HtmlStyle {
    fn rpr_xml(&self) -> String {
        let mut inner = String::new();
        if self.bold > 0 {
            inner.push_str("<w:b/>");
        }
        if self.italic > 0 {
            inner.push_str("<w:i/>");
        }
        if self.underline > 0 {
            inner.push_str(r#"<w:u w:val="single"/>"#);
        }
        if self.strike > 0 {
            inner.push_str("<w:strike/>");
        }
        if self.sup > 0 {
            inner.push_str(r#"<w:vertAlign w:val="superscript"/>"#);
        } else if self.sub > 0 {
            inner.push_str(r#"<w:vertAlign w:val="subscript"/>"#);
        }
        if inner.is_empty() {
            inner
        } else {
            format!("<w:rPr>{inner}</w:rPr>")
        }
    }

    fn apply_tag(
        &mut self,
        tag: &str,
        closing: bool,
        paragraphs: &mut Vec<String>,
        current: &mut String,
    ) {
        let delta = |counter: &mut u16| {
            if closing {
                *counter = counter.saturating_sub(1);
            } else {
                *counter = counter.saturating_add(1);
            }
        };
        match tag {
            "script" | "style" | "head" => delta(&mut self.skip),
            "b" | "strong" => delta(&mut self.bold),
            "i" | "em" => delta(&mut self.italic),
            "u" => delta(&mut self.underline),
            "s" | "del" | "strike" => delta(&mut self.strike),
            "sup" => delta(&mut self.sup),
            "sub" => delta(&mut self.sub),
            "br" if !closing && self.skip == 0 => current.push_str("<w:r><w:br/></w:r>"),
            "p" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                if self.skip == 0 && (closing || !current.is_empty()) =>
            {
                paragraphs.push(std::mem::take(current));
            }
            _ => {}
        }
    }
}

/// Converts sanitized external clipboard HTML into a `<fo:body>` XML element.
fn html_to_fo_body(html: &str) -> String {
    let mut style = HtmlStyle::default();
    let mut paragraphs: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut rest = html;

    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            push_html_text(&style, rest, &mut current);
            break;
        };
        push_html_text(&style, &rest[..lt], &mut current);
        let after_lt = &rest[lt + 1..];
        let Some(gt) = after_lt.find('>') else {
            break;
        };
        let raw_tag = after_lt[..gt].trim();
        if !raw_tag.starts_with('!') && !raw_tag.starts_with('?') {
            let (closing, body) = match raw_tag.strip_prefix('/') {
                Some(stripped) => (true, stripped.trim()),
                None => (false, raw_tag),
            };
            let name = body
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            style.apply_tag(&name, closing, &mut paragraphs, &mut current);
        }
        rest = &after_lt[gt + 1..];
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }

    let mut out = format!(r#"<fo:body xmlns:fo="{CLIPBOARD_NS}" xmlns:w="{W}">"#);
    for para in paragraphs {
        let _ = write!(out, "<w:p>{para}</w:p>");
    }
    out.push_str("</fo:body>");
    out
}

/// Decodes common HTML entities and appends a `<w:r>` to `current` when `style.skip == 0`.
fn push_html_text(style: &HtmlStyle, raw: &str, current: &mut String) {
    if style.skip > 0 || raw.is_empty() {
        return;
    }
    let decoded = decode_html_entities(raw);
    if decoded.is_empty() {
        return;
    }
    let rpr = style.rpr_xml();
    let _ = write!(
        current,
        r#"<w:r>{rpr}<w:t xml:space="preserve">{}</w:t></w:r>"#,
        escaped(&decoded)
    );
}

/// Decodes basic named and numeric HTML character references.
fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            if let Some(ch) = resolve_entity(entity) {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn resolve_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00A0}'),
        _ => {
            let num = entity.strip_prefix('#')?;
            let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
                u32::from_str_radix(hex, crate::params::HEX_RADIX).ok()?
            } else {
                num.parse::<u32>().ok()?
            };
            char::from_u32(code)
        }
    }
}

/// Decodes standard RFC 4648 base64, ignoring ASCII whitespace.
fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    BASE64.decode(clean).ok()
}
