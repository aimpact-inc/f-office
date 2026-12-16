//! The comments parts of a redline: the revised document's comments copied into the
//! redline's comments part under new IDs, the part in the order of the references, the links
//! of the copied replies, and the parts that Word keeps beside the comments.
//!
//! A copied comment keeps its content. Its paragraph IDs (`w14:paraId`) stay unless another
//! paragraph of the redline has one of them, and then take new ones; the relationships that it
//! names come into the redline's comments part. The part that links replies to their comments
//! (`commentsExtended`) gains the copied comments' entries. A part of the comments' durable
//! IDs, extensions or people comes from the revised document when the redline has none.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use f_office_opc::{Package, Relationship};
use f_office_xml::{Document as XmlDoc, NodeId, XmlPart};

use super::super::import::{Import, Packages, RELATIONSHIP_ATTRIBUTES};
use super::super::markup::{
    attributes, element_range, slice, undeclared, with_declarations, with_last_children,
};
use super::super::stage::Stage;
use super::super::{W_NS, W_STRICT_NS, XML_ALIASES, package_error, part_error};
use super::{Comment, Source};
use crate::edit::{EditError, EditLimits};

/// The namespace of a paragraph's ID, `w14:paraId`.
const W14_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

/// The namespace of the part that links replies to their comments.
const W15_NS: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

/// The last segment of the relationship type of the comments part.
const COMMENTS: &str = "/comments";

/// The last segment of the relationship type of the part that links replies to their
/// comments.
const EXTENDED: &str = "/commentsExtended";

/// The last segments of the relationship types of the parts beside the comments: their
/// durable IDs, their extensions and the people who wrote them.
const BESIDE: [&str; 3] = ["/commentsIds", "/commentsExtensible", "/people"];

/// The largest paragraph ID (ECMA-376 Part 1 does not define it; Word's paragraph IDs are
/// below 0x80000000).
const PARAGRAPH_ID_LIMIT: u32 = 0x8000_0000;

/// A part that a main part names by a relationship, with its XML.
struct Related {
    rel: Relationship,
    xml: String,
}

/// The plan of the comments of a redline.
pub(super) struct Merge {
    /// The redline's comments part.
    target: Option<Related>,
    /// The revised document's comments part.
    source: Option<Related>,
    /// The new ID of each revised comment that the redline holds, by its ID in the revised
    /// document, in the order of the revised comments part.
    ids: Vec<(String, String)>,
    /// The new paragraph ID of each paragraph ID of a copied comment that another paragraph
    /// of the redline has.
    paragraph_ids: HashMap<String, String>,
}

impl Merge {
    /// The plan for the revised comments with the IDs `anchored`, whose anchors the redline
    /// holds, and the redline whose main part reads as `main`.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] when a comments part or its relationships do not read.
    pub(super) fn plan(
        packages: &Packages<'_>,
        anchored: &[&str],
        main: &XmlDoc,
        limits: &EditLimits,
    ) -> Result<Self, EditError> {
        let source = related(packages.revised, packages.revised_main, COMMENTS)?;
        let target = related(packages.original, packages.original_main, COMMENTS)?;
        let mut merge = Self {
            target,
            source,
            ids: Vec::new(),
            paragraph_ids: HashMap::new(),
        };
        let Some(source) = &merge.source else {
            return Ok(merge);
        };
        let source_part = comments_xml(&source.xml, limits)?;
        let source_doc = source_part.original();
        let mut taken = paragraph_ids(main, root(main));
        let mut next = 0_i64;
        if let Some(target) = &merge.target {
            let target_part = comments_xml(&target.xml, limits)?;
            let target_doc = target_part.original();
            taken.extend(paragraph_ids(target_doc, root(target_doc)));
            next = (comments(target_doc).iter())
                .filter_map(|&(id, _)| id.parse::<i64>().ok())
                .max()
                .map_or(0, |largest| largest.saturating_add(1));
        }
        let mut fresh = 1_u32;
        for (id, node) in comments(source_doc) {
            if !anchored.contains(&id) || merge.ids.iter().any(|(old, _)| old == id) {
                continue;
            }
            merge.ids.push((id.to_owned(), next.to_string()));
            next = next.saturating_add(1);
            for paragraph_id in paragraph_ids(source_doc, Some(node)) {
                if taken.insert(paragraph_id.clone()) {
                    continue;
                }
                while fresh < PARAGRAPH_ID_LIMIT && taken.contains(&format!("{fresh:08X}")) {
                    fresh += 1;
                }
                let new = format!("{fresh:08X}");
                taken.insert(new.clone());
                merge.paragraph_ids.insert(paragraph_id, new);
            }
        }
        Ok(merge)
    }

    /// The new ID of the revised comment `id`; none when the redline does not hold it.
    pub(super) fn new_id(&self, id: &str) -> Option<&str> {
        (self.ids.iter())
            .find(|(old, _)| old == id)
            .map(|(_, new)| new.as_str())
    }

    /// Stages the redline's comments parts in `stage`, with the comments in the order of
    /// `references`, and the relationships and parts that they need in `import`: a comments
    /// part that the redline holds as an edited part, a new one as a new part of `import`.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] when a part or its relationships do not read, or when the
    /// comments cannot be put in their part.
    pub(super) fn stage(
        &self,
        packages: &Packages<'_>,
        import: &mut Import<'_>,
        stage: &mut Stage<'_>,
        references: &[Comment],
        limits: &EditLimits,
    ) -> Result<(), EditError> {
        let Some(source) = self.source.as_ref().filter(|_| !self.ids.is_empty()) else {
            return Ok(());
        };
        let source_part = comments_xml(&source.xml, limits)?;
        let target_part = (self.target.as_ref())
            .map(|target| comments_xml(&target.xml, limits))
            .transpose()?;
        let target_name = match &self.target {
            Some(target) => target.rel.target.clone(),
            None => import.add_part(
                packages.original_main,
                &source.rel.rel_type,
                &source.rel.target,
                Vec::new(),
            )?,
        };
        let in_scope = (target_part.as_ref())
            .and_then(|part| Some(part.original().namespaces_in_scope(root(part.original())?)))
            .unwrap_or_default();
        let copied = self.copies(
            packages,
            import,
            (source, &source_part),
            &in_scope,
            &target_name,
            limits,
        )?;
        if let Some(part) = self.part(target_part.as_ref(), &source_part, &copied, references)? {
            if self.target.is_some() {
                stage.edited(&target_name, part);
            } else {
                import.fill_part(&target_name, part.to_bytes());
            }
        }
        self.extended(packages, import, stage, &source_part, limits)?;
        beside(packages, import)?;
        Ok(())
    }

    /// The markup of each copied comment of `source`, read as its part, by its ID in the
    /// revised document, with the relationships that it names brought into the redline's
    /// comments part `target_name` and the namespaces that the scope `in_scope` lacks.
    fn copies(
        &self,
        packages: &Packages<'_>,
        import: &mut Import<'_>,
        (source, source_part): (&Related, &XmlPart),
        in_scope: &[(String, String)],
        target_name: &str,
        limits: &EditLimits,
    ) -> Result<HashMap<String, String>, EditError> {
        let held = (packages.revised.relationships(&source.rel.target))
            .map_err(package_error)?
            .relationships
            .clone();
        let source_comments = comments(source_part.original());
        let mut copied = HashMap::new();
        for (old, new) in &self.ids {
            let Some(&(_, node)) = source_comments.iter().find(|(id, _)| id == old) else {
                continue;
            };
            let markup = self.copy(source_part, node, new, in_scope, limits, |rel| {
                (held.iter())
                    .find(|one| one.id == rel)
                    .map(|one| import.relationship(target_name, one))
                    .transpose()
            })?;
            if let Some(markup) = markup {
                copied.insert(old.clone(), markup);
            }
        }
        Ok(copied)
    }

    /// The redline's comments part: the comments of the part `held` and the copies `copied`,
    /// in the order of `references`, then those that no reference orders, in their parts'
    /// order, in place of the child elements of the root of `held`, else of the revised
    /// document's part `source`; none for a part without a root element.
    fn part(
        &self,
        held: Option<&XmlPart>,
        source: &XmlPart,
        copied: &HashMap<String, String>,
        references: &[Comment],
    ) -> Result<Option<XmlPart>, EditError> {
        let held_comments: Vec<(Comment, String)> = held.map_or_else(Vec::new, |part| {
            (comments(part.original()).into_iter())
                .filter_map(|(id, node)| {
                    Some(((Source::Original, id.to_owned()), slice(part, node)?))
                })
                .collect()
        });
        let all: Vec<(Comment, &str)> = (held_comments.iter())
            .map(|(comment, markup)| (comment.clone(), markup.as_str()))
            .chain(self.ids.iter().filter_map(|(old, _)| {
                Some(((Source::Revised, old.clone()), copied.get(old)?.as_str()))
            }))
            .collect();
        let mut body = String::new();
        let mut written: HashSet<&Comment> = HashSet::new();
        for comment in references
            .iter()
            .chain(all.iter().map(|(comment, _)| comment))
        {
            if let Some((_, markup)) = all.iter().find(|(one, _)| one == comment)
                && written.insert(comment)
            {
                body.push_str(markup);
            }
        }
        with_body(held.unwrap_or(source), &body)
    }

    /// The markup of the revised comment `node` of `source` under the new ID `id`, with its
    /// new paragraph IDs, the relationships that `relationship` gives for the IDs that it
    /// names, and declarations of the namespaces that it uses and the scope `in_scope` lacks.
    fn copy(
        &self,
        source: &XmlPart,
        node: NodeId,
        id: &str,
        in_scope: &[(String, String)],
        limits: &EditLimits,
        mut relationship: impl FnMut(&str) -> Result<Option<String>, EditError>,
    ) -> Result<Option<String>, EditError> {
        let doc = source.original();
        let mut copy = source.clone();
        let mut own = true;
        for attribute in attributes(doc, node) {
            let namespace = attribute.namespace.as_deref().unwrap_or_default();
            let new = match attribute.local.as_str() {
                "id" if own && (namespace == W_NS || namespace == W_STRICT_NS) => {
                    own = false;
                    Some(id.to_owned())
                }
                "paraId" if namespace == W14_NS => {
                    self.paragraph_ids.get(&attribute.value).cloned()
                }
                _ if RELATIONSHIP_ATTRIBUTES.contains(&namespace) => {
                    relationship(&attribute.value)?
                }
                _ => None,
            };
            if let Some(new) = new {
                attribute.set(&mut copy, &new).map_err(part_error)?;
            }
        }
        let Some(markup) = slice(&copy, node) else {
            return Ok(None);
        };
        Ok(with_declarations(
            markup,
            &doc.namespaces_in_scope(node),
            &undeclared(doc, node, in_scope),
            &limits.package.xml,
        ))
    }

    /// Stages the part that links replies to their comments with the entries of the copied
    /// comments, by the paragraph IDs of their last paragraphs: in the redline's part, else in
    /// a new part of `import` in the frame of the revised document's part.
    fn extended(
        &self,
        packages: &Packages<'_>,
        import: &mut Import<'_>,
        stage: &mut Stage<'_>,
        source_part: &XmlPart,
        limits: &EditLimits,
    ) -> Result<(), EditError> {
        let Some(source) = related(packages.revised, packages.revised_main, EXTENDED)? else {
            return Ok(());
        };
        let extended = comments_xml(&source.xml, limits)?;
        let extended_doc = extended.original();
        let source_doc = source_part.original();
        let lasts: HashSet<String> = (comments(source_doc).into_iter())
            .filter(|(id, _)| self.new_id(id).is_some())
            .filter_map(|(_, node)| last_paragraph_id(source_doc, node))
            .collect();
        let target = match related(packages.original, packages.original_main, EXTENDED)? {
            Some(target) => Some((comments_xml(&target.xml, limits)?, target)),
            None => None,
        };
        let target_scope = target.as_ref().map_or_else(Vec::new, |(part, _)| {
            let doc = part.original();
            root(doc).map_or_default(|root| doc.namespaces_in_scope(root))
        });
        let mut copy = extended.clone();
        let mut entries = String::new();
        for &child in root(extended_doc).map_or(&[][..], |root| extended_doc.children(root)) {
            let in_copy = extended_doc
                .attribute(child, Some(W15_NS), "paraId")
                .is_some_and(|paragraph_id| lasts.contains(paragraph_id));
            if !in_copy {
                continue;
            }
            for attribute in attributes(extended_doc, child) {
                if attribute.namespace.as_deref() == Some(W15_NS)
                    && let Some(new) = self.paragraph_ids.get(&attribute.value)
                {
                    attribute.set(&mut copy, new).map_err(part_error)?;
                }
            }
            let Some(markup) = slice(&copy, child) else {
                continue;
            };
            let declarations = match &target {
                Some(_) => undeclared(extended_doc, child, &target_scope),
                None => Vec::new(),
            };
            if let Some(markup) = with_declarations(
                markup,
                &extended_doc.namespaces_in_scope(child),
                &declarations,
                &limits.package.xml,
            ) {
                entries.push_str(&markup);
            }
        }
        if entries.is_empty() {
            return Ok(());
        }
        if let Some((mut part, target)) = target {
            with_last_children(&mut part, |_| entries).map_err(part_error)?;
            stage.edited(&target.rel.target, part);
            return Ok(());
        }
        let Some(part) = with_body(&extended, &entries)? else {
            return Ok(());
        };
        import.add_part(
            packages.original_main,
            &source.rel.rel_type,
            &source.rel.target,
            part.to_bytes(),
        )?;
        Ok(())
    }
}

/// Brings each part beside the comments that the revised document has and the redline lacks
/// into the redline, as it is.
fn beside(packages: &Packages<'_>, import: &mut Import<'_>) -> Result<(), EditError> {
    for suffix in BESIDE {
        if related(packages.original, packages.original_main, suffix)?.is_none()
            && let Some(beside) = related(packages.revised, packages.revised_main, suffix)?
        {
            import.relationship(packages.original_main, &beside.rel)?;
        }
    }
    Ok(())
}

/// The part that the part `source` of `package` names by its first relationship whose type
/// ends with `suffix`, with its XML; none when there is none or it is not UTF-8 text.
fn related(package: &Package, source: &str, suffix: &str) -> Result<Option<Related>, EditError> {
    let relationships = package.relationships(source).map_err(package_error)?;
    let Some(rel) = (relationships.relationships.iter())
        .find(|rel| !rel.external && rel.rel_type.ends_with(suffix))
    else {
        return Ok(None);
    };
    let Some(bytes) = package.read_part(&rel.target).map_err(package_error)? else {
        return Ok(None);
    };
    Ok(String::from_utf8(bytes).ok().map(|xml| Related {
        rel: rel.clone(),
        xml,
    }))
}

fn root(doc: &XmlDoc) -> Option<NodeId> {
    doc.root().ok()
}

/// The comments of a comments part: each `w:comment` child of its root with its `w:id`.
fn comments(doc: &XmlDoc) -> Vec<(&str, NodeId)> {
    root(doc).map_or_else(Vec::new, |root| {
        (doc.child_elements(root))
            .filter(|&child| doc.is(child, W_NS, "comment"))
            .filter_map(|child| Some((doc.attribute(child, Some(W_NS), "id")?, child)))
            .collect()
    })
}

/// The paragraph IDs (`w14:paraId`) of the elements in `node` and below it.
fn paragraph_ids(doc: &XmlDoc, node: Option<NodeId>) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut stack: Vec<NodeId> = node.into_iter().collect();
    while let Some(next) = stack.pop() {
        if let Some(paragraph_id) = doc.attribute(next, Some(W14_NS), "paraId") {
            found.insert(paragraph_id.to_owned());
        }
        stack.extend(doc.child_elements(next));
    }
    found
}

/// The paragraph ID of the last paragraph of the comment `node`, which names the comment in
/// the part that links replies.
fn last_paragraph_id(doc: &XmlDoc, node: NodeId) -> Option<String> {
    (doc.child_elements(node))
        .filter(|&child| doc.is(child, W_NS, "p"))
        .last()
        .and_then(|paragraph| doc.attribute(paragraph, Some(W14_NS), "paraId"))
        .map(str::to_owned)
}

/// The part `part` with `body` in place of the child elements of its root, from the first to
/// the last; at the start of a root without child elements. None for a part without a root
/// element.
///
/// # Errors
///
/// Returns [`EditError`] when `body` does not read in the root.
fn with_body(part: &XmlPart, body: &str) -> Result<Option<XmlPart>, EditError> {
    let mut part = part.clone();
    let Ok(root) = part.root_element() else {
        return Ok(None);
    };
    let range = element_range(&part, root);
    part.replace_children(root, range, body)
        .map_err(part_error)?;
    Ok(Some(part))
}

/// The XML `xml` of a comments part, or of the part that links replies to their comments,
/// read for editing within `limits`, each Strict namespace read as its Transitional one.
///
/// # Errors
///
/// Returns [`EditError`] when the part does not read as XML.
fn comments_xml(xml: &str, limits: &EditLimits) -> Result<XmlPart, EditError> {
    XmlPart::parse(Arc::from(xml.as_bytes()), &limits.package.xml, XML_ALIASES).map_err(part_error)
}
