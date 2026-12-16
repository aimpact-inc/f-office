//! The parts besides the one that an operation names, which comments, pictures and whole
//! parts change or add: the relationships parts, the content types, the comments part and the
//! picture files, with the IDs that the new comments, relationships and drawings take.
//!
//! A new element goes last in its part's root element, so that it changes no byte of the part
//! before it; a new part comes with its content type and, when the operation gives one, its
//! relationship; a removed part takes its content type override and the relationships to it
//! along. The relationship types take the base of the package's own relationship of the main
//! document, Transitional or Strict (ECMA-376 Part 1, 9.1, and the Strict namespaces of Part 1,
//! 8.1).

use std::collections::{HashMap, HashSet};

use f_office_opc::{
    CONTENT_TYPES_PART, ContentTypes, Package, RELATIONSHIPS_NAMESPACE, Relationship,
    relationships_part,
};
use f_office_xml::{Document, Limits as XmlLimits, NodeId, empty_element, qualified};

use super::build::{insert_last, wrap_empty};
use super::comments_ops::{self, CommentExSpec};
use super::{Comment, ImageFile, NewRelationship, PatchError, PatchFault, Splice, WholePartFault};
use crate::kinds::Kind;
use crate::ns::{self, MC, W, W14, W15, WP};
use crate::part_names::{first_free, source_of_relationships};
use crate::transaction::lower::tags::start_tag_end;

/// The content type of a relationships part (ECMA-376 Part 2, 9.3).
const RELATIONSHIPS_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";

/// The content type of a comments part (ECMA-376 Part 1, 11.3.2).
const COMMENTS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";

/// The content type of a commentsExtended part (MS-DOCX 2.5.3.2).
const COMMENTS_EXTENDED_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml";

/// The full relationship type URI of `word/commentsExtended.xml` (MS-DOCX).
const COMMENTS_EXTENDED_REL: &str =
    "http://schemas.microsoft.com/office/2011/relationships/commentsExtended";

/// The content type of a settings part (ECMA-376 Part 1, 11.3.10).
const SETTINGS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml";

/// The relationship type of a settings part, after the base.
const SETTINGS: &str = "settings";

/// Elements of `CT_Settings` that precede `w:trackRevisions` in ECMA-376 Transitional XSD order.
const BEFORE_TRACK_REVISIONS: [&str; 31] = [
    "writeProtection",
    "view",
    "zoom",
    "removePersonalInformation",
    "removeDateAndTime",
    "doNotDisplayPageBoundaries",
    "displayBackgroundShape",
    "printPostScriptOverText",
    "printFractionalCharacterWidth",
    "printFormsData",
    "embedTrueTypeFonts",
    "embedSystemFonts",
    "saveSubsetFonts",
    "saveFormsData",
    "mirrorMargins",
    "alignBordersAndEdges",
    "bordersDoNotSurroundHeader",
    "bordersDoNotSurroundFooter",
    "gutterAtTop",
    "hideSpellingErrors",
    "hideGrammaticalErrors",
    "activeWritingStyle",
    "proofState",
    "formsDesign",
    "attachedTemplate",
    "linkStyles",
    "stylePaneFormatFilter",
    "stylePaneSortMethod",
    "documentType",
    "mailMerge",
    "revisionView",
];

/// The end of the type of the package relationship of the main document part, after the base
/// that the other relationship types share.
const OFFICE_DOCUMENT: &str = "officeDocument";

/// The base of the Transitional relationship types (ECMA-376 Part 1, 15.2).
const TRANSITIONAL_TYPES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

/// The start of the Strict namespaces and relationship types.
const STRICT: &str = "http://purl.oclc.org/ooxml/";

/// The relationship type of a comments part, after the base.
const COMMENTS: &str = "comments";

/// The relationship type of an image, after the base.
const IMAGE: &str = "image";

/// The start of the name of a new relationship ID.
const RELATIONSHIP_ID: &str = "rId";

/// A new part that comments and pictures add: the index of the operation that first needs it,
/// its name and its bytes.
pub(super) struct NewPart {
    pub(super) edit: usize,
    pub(super) name: String,
    pub(super) data: Vec<u8>,
}

/// A new comment: the index of its operation, its ID, its `w14:paraId`, and the comment.
struct NewComment {
    edit: usize,
    id: i64,
    para_id: String,
    comment: Comment,
}

/// A new relationship: the index of its operation, its source part (empty for the package), its
/// ID, its type after the base (or a full URI when it contains `://`), and its target relative
/// to the source's folder.
struct Added {
    edit: usize,
    source: String,
    id: String,
    kind: &'static str,
    target: String,
}

/// An existing comment or extended part: held in the package or created fresh.
enum CommentsPart {
    /// The part that the main document part's relationship names, with its bytes.
    Held { name: String, bytes: Vec<u8> },
    /// A new part of this name.
    New { name: String },
}

/// What the comments, the pictures and the whole parts of a list change in other parts.
pub(super) struct Additions<'a> {
    package: &'a Package,
    limits: &'a XmlLimits,
    /// The main document part's name.
    main: &'a str,
    /// The base of the package's relationship types.
    types: String,
    /// Whether the package is Strict, whose new XML takes the Strict namespaces.
    strict: bool,
    relationships: Vec<Added>,
    /// The relationship IDs that each source part takes, by the source, read on first use.
    taken_ids: HashMap<String, HashSet<String>>,
    /// The new defaults of the content types: the index of the operation, the extension and
    /// the type.
    defaults: Vec<(usize, String, &'static str)>,
    /// The new overrides of the content types: the index of the operation, the part and the
    /// type.
    overrides: Vec<(usize, String, &'static str)>,
    /// The content types of the package, read on first use.
    held_types: Option<ContentTypes>,
    comments: Vec<NewComment>,
    comments_part: Option<CommentsPart>,
    comments_ex_part: Option<CommentsPart>,
    comment_ex_adds: Vec<CommentExSpec>,
    comment_resolves: HashMap<String, (usize, bool)>,
    para_id_injections: Vec<(usize, String, String)>,
    assigned_para_ids: HashMap<String, String>,
    deleted_comments: HashMap<String, usize>,
    deleted_para_ids: HashMap<String, usize>,
    touched_comments: HashMap<String, usize>,
    used_para_ids: Option<HashSet<u32>>,
    next_para_id: u32,
    next_w_id: Option<i64>,
    next_drawing: Option<u64>,
    enable_track_revisions: Option<usize>,
    pictures: Vec<NewPart>,
    /// The names of the parts that the list adds as a whole.
    reserved: Vec<String>,
    /// The splices that removed parts make in other parts.
    removals: Vec<(String, Splice)>,
}

impl<'a> Additions<'a> {
    /// The additions of a list whose main document part is `main`.
    pub(super) fn new(package: &'a Package, main: &'a str, limits: &'a XmlLimits) -> Self {
        let types = package
            .relationships("")
            .ok()
            .and_then(|part| Relationship::by_type(&part.relationships, "/officeDocument"))
            .and_then(|rel| rel.rel_type.strip_suffix(OFFICE_DOCUMENT))
            .unwrap_or(TRANSITIONAL_TYPES)
            .to_owned();
        Self {
            package,
            limits,
            main,
            strict: types.starts_with(STRICT),
            types,
            relationships: Vec::new(),
            taken_ids: HashMap::new(),
            defaults: Vec::new(),
            overrides: Vec::new(),
            held_types: None,
            comments: Vec::new(),
            comments_part: None,
            comments_ex_part: None,
            comment_ex_adds: Vec::new(),
            comment_resolves: HashMap::new(),
            para_id_injections: Vec::new(),
            assigned_para_ids: HashMap::new(),
            deleted_comments: HashMap::new(),
            deleted_para_ids: HashMap::new(),
            touched_comments: HashMap::new(),
            used_para_ids: None,
            next_para_id: 1,
            next_w_id: None,
            next_drawing: None,
            enable_track_revisions: None,
            pictures: Vec::new(),
            reserved: Vec::new(),
            removals: Vec::new(),
        }
    }

    /// The namespace URI that new XML of the package writes for the Transitional namespace
    /// `namespace`: its Strict spelling in a Strict package.
    pub(super) fn namespace(&self, namespace: &'static str) -> &'static str {
        if !self.strict {
            return namespace;
        }
        ns::STRICT_ALIASES
            .iter()
            .find(|(_, transitional)| *transitional == namespace)
            .map_or(namespace, |(strict, _)| strict)
    }

    /// Keeps the name `name` of a part that the list adds as a whole from the names that new
    /// pictures and comments parts take.
    pub(super) fn reserve_name(&mut self, name: &str) {
        self.reserved.push(name.to_owned());
    }

    /// Allocates the next globally unique integer `w:id` across `main`, optional `extra` part,
    /// the comments part, and related XML parts (headers, footers, footnotes, endnotes).
    pub(super) fn next_w_id(
        &mut self,
        main: &Document,
        extra: Option<&Document>,
    ) -> Result<i64, PatchFault> {
        let id = match self.next_w_id {
            Some(id) => id,
            None => self.first_w_id(main, extra)?,
        };
        self.next_w_id = Some(id.checked_add(1).ok_or(PatchFault::NoFreeId("revision"))?);
        Ok(id)
    }

    /// Requests that `<w:trackRevisions/>` be present in `word/settings.xml`, creating the
    /// settings part and its relationship/content type if absent.
    pub(super) fn enable_track_revisions(&mut self, edit: usize) -> Result<(), PatchFault> {
        if self.enable_track_revisions.is_some() {
            return Ok(());
        }
        self.enable_track_revisions = Some(edit);
        let held = self
            .package
            .relationships(self.main)
            .ok()
            .and_then(|part| Relationship::by_type(&part.relationships, ns::REL_SETTINGS))
            .filter(|rel| !rel.external)
            .map(|rel| rel.target.clone());
        if held.is_none() {
            let name = self.unused_name("settings", ".xml");
            let main = self.main.to_owned();
            self.relationship(edit, &main, SETTINGS, &name, None)?;
            self.overrides
                .push((edit, format!("/{name}"), SETTINGS_TYPE));
        }
        Ok(())
    }

    /// Adds the comment `comment` of the operation `edit`, and gives its ID: one more than the
    /// largest `w:id` of the document, its comments part, and related story parts.
    pub(super) fn comment(
        &mut self,
        edit: usize,
        main: &Document,
        comment: &Comment,
    ) -> Result<i64, PatchFault> {
        self.ensure_comments_part(edit)?;
        self.ensure_comments_ex_part(edit)?;
        let id = self.alloc_comment_w_id(main)?;
        let para_id = self.alloc_para_id(main)?;
        self.comments.push(NewComment {
            edit,
            id,
            para_id: para_id.clone(),
            comment: comment.clone(),
        });
        self.comment_ex_adds.push(CommentExSpec {
            edit,
            para_id,
            parent_para_id: None,
            resolved: false,
        });
        Ok(id)
    }

    /// Adds a reply to existing comment `parent_id`, returning the new reply's `w:id`.
    pub(super) fn reply_comment(
        &mut self,
        edit: usize,
        main: &Document,
        parent_id: &str,
        comment: &Comment,
    ) -> Result<i64, PatchFault> {
        self.check_not_deleted(parent_id)?;
        let parent_para = self.ensure_existing_comment_para_id(edit, main, parent_id)?;
        self.ensure_comments_ex_part(edit)?;
        self.ensure_parent_ex_entry(edit, &parent_para)?;
        self.touched_comments
            .entry(parent_id.to_owned())
            .or_insert(edit);
        let id = self.alloc_comment_w_id(main)?;
        let para_id = self.alloc_para_id(main)?;
        self.comments.push(NewComment {
            edit,
            id,
            para_id: para_id.clone(),
            comment: comment.clone(),
        });
        self.comment_ex_adds.push(CommentExSpec {
            edit,
            para_id,
            parent_para_id: Some(parent_para),
            resolved: false,
        });
        Ok(id)
    }

    /// Sets the resolved (`w15:done`) state of existing comment `id`.
    pub(super) fn resolve_comment(
        &mut self,
        edit: usize,
        main: &Document,
        id: &str,
        resolved: bool,
    ) -> Result<(), PatchFault> {
        self.check_not_deleted(id)?;
        let para_id = self.ensure_existing_comment_para_id(edit, main, id)?;
        self.ensure_comments_ex_part(edit)?;
        self.touched_comments.entry(id.to_owned()).or_insert(edit);
        self.comment_resolves.insert(para_id, (edit, resolved));
        Ok(())
    }

    /// Queues deletion of existing comment `id` and all its transitive replies, returning the
    /// deleted comment IDs so `main` marks can be spliced out.
    pub(super) fn delete_comment(
        &mut self,
        edit: usize,
        id: &str,
    ) -> Result<HashSet<String>, PatchFault> {
        self.load_held_comments_part()?;
        self.load_held_comments_ex_part()?;
        let Some(CommentsPart::Held { name, bytes }) = &self.comments_part else {
            return Err(PatchFault::NoComment(id.to_owned()));
        };
        let doc = self.parse(name, bytes)?;
        let root = doc.root().map_err(|error| part_fault(name, &error))?;
        let extended = self.read_held_extended()?;
        let (ids, paras) = comments_ops::cascade_comment_ids(&doc, root, &extended, id)?;
        for target in &ids {
            if let Some(&other) = self.touched_comments.get(target) {
                return Err(PatchFault::Overlap { other });
            }
            if let Some(&other) = self.deleted_comments.get(target) {
                return Err(PatchFault::Overlap { other });
            }
        }
        for target in &ids {
            self.deleted_comments.insert(target.clone(), edit);
        }
        for para in paras {
            self.deleted_para_ids.insert(para, edit);
        }
        Ok(ids)
    }

    fn check_not_deleted(&self, id: &str) -> Result<(), PatchFault> {
        if let Some(&other) = self.deleted_comments.get(id) {
            return Err(PatchFault::Overlap { other });
        }
        Ok(())
    }

    fn alloc_comment_w_id(&mut self, main: &Document) -> Result<i64, PatchFault> {
        let id = match self.next_w_id {
            Some(id) => id,
            None => self.first_w_id(main, None)?,
        };
        self.next_w_id = Some(id.checked_add(1).ok_or(PatchFault::NoFreeId("comment"))?);
        Ok(id)
    }

    fn alloc_para_id(&mut self, main: &Document) -> Result<String, PatchFault> {
        if self.used_para_ids.is_none() {
            let comments_doc = match &self.comments_part {
                Some(CommentsPart::Held { name, bytes }) => Some(self.parse(name, bytes)?),
                _ => None,
            };
            let extended_doc = match &self.comments_ex_part {
                Some(CommentsPart::Held { name, bytes }) => Some(self.parse(name, bytes)?),
                _ => None,
            };
            self.used_para_ids = Some(comments_ops::collect_used_para_ids(
                main,
                comments_doc.as_ref(),
                extended_doc.as_ref(),
            ));
        }
        let used = self
            .used_para_ids
            .as_mut()
            .ok_or(PatchFault::NoFreeId("paraId"))?;
        comments_ops::alloc_para_id(used, &mut self.next_para_id)
    }

    fn ensure_existing_comment_para_id(
        &mut self,
        edit: usize,
        main: &Document,
        id: &str,
    ) -> Result<String, PatchFault> {
        if let Some(assigned) = self.assigned_para_ids.get(id) {
            return Ok(assigned.clone());
        }
        self.load_held_comments_part()?;
        self.load_held_comments_ex_part()?;
        let Some(CommentsPart::Held { name, bytes }) = &self.comments_part else {
            return Err(PatchFault::NoComment(id.to_owned()));
        };
        let doc = self.parse(name, bytes)?;
        let root = doc.root().map_err(|error| part_fault(name, &error))?;
        let comment_node = comments_ops::find_comment_node(&doc, root, id)
            .ok_or_else(|| PatchFault::NoComment(id.to_owned()))?;
        let existing =
            comments_ops::last_para_of_comment(&doc, comment_node).and_then(|(_, para_id)| para_id);
        if let Some(para_id) = existing {
            self.assigned_para_ids
                .insert(id.to_owned(), para_id.clone());
            return Ok(para_id);
        }
        let para_id = self.alloc_para_id(main)?;
        self.assigned_para_ids
            .insert(id.to_owned(), para_id.clone());
        self.para_id_injections
            .push((edit, id.to_owned(), para_id.clone()));
        Ok(para_id)
    }

    fn ensure_parent_ex_entry(&mut self, edit: usize, parent_para: &str) -> Result<(), PatchFault> {
        let held = self.read_held_extended()?;
        let already_held = held.contains_key(parent_para);
        let already_queued = self
            .comment_ex_adds
            .iter()
            .any(|spec| spec.para_id == parent_para);
        if !already_held && !already_queued {
            self.comment_ex_adds.push(CommentExSpec {
                edit,
                para_id: parent_para.to_owned(),
                parent_para_id: None,
                resolved: false,
            });
        }
        Ok(())
    }

    fn read_held_extended(
        &self,
    ) -> Result<HashMap<String, crate::comments::CommentExEntry>, PatchFault> {
        let Some(CommentsPart::Held { name, bytes }) = &self.comments_ex_part else {
            return Ok(HashMap::new());
        };
        let doc = self.parse(name, bytes)?;
        let root = doc.root().map_err(|error| part_fault(name, &error))?;
        Ok(crate::comments::read_extended(&doc, root))
    }

    fn ensure_comments_part(&mut self, edit: usize) -> Result<(), PatchFault> {
        if self.comments_part.is_none() {
            self.comments_part = Some(self.find_comments_part(edit)?);
        }
        Ok(())
    }

    fn load_held_comments_part(&mut self) -> Result<(), PatchFault> {
        if self.comments_part.is_some() {
            return Ok(());
        }
        if let Some(part) = self.held_related_part(ns::REL_COMMENTS)? {
            self.comments_part = Some(part);
        }
        Ok(())
    }

    fn load_held_comments_ex_part(&mut self) -> Result<(), PatchFault> {
        if self.comments_ex_part.is_some() {
            return Ok(());
        }
        if let Some(part) = self.held_related_part(ns::REL_COMMENTS_EXTENDED)? {
            self.comments_ex_part = Some(part);
        }
        Ok(())
    }

    fn ensure_comments_ex_part(&mut self, edit: usize) -> Result<(), PatchFault> {
        self.load_held_comments_ex_part()?;
        if self.comments_ex_part.is_some() {
            return Ok(());
        }
        let name = self.unused_name("commentsExtended", ".xml");
        let main = self.main.to_owned();
        self.relationship(edit, &main, COMMENTS_EXTENDED_REL, &name, None)?;
        self.overrides
            .push((edit, format!("/{name}"), COMMENTS_EXTENDED_TYPE));
        self.comments_ex_part = Some(CommentsPart::New { name });
        Ok(())
    }

    fn held_related_part(&self, suffix: &str) -> Result<Option<CommentsPart>, PatchFault> {
        let held = self
            .package
            .relationships(self.main)
            .ok()
            .and_then(|part| Relationship::by_type(&part.relationships, suffix))
            .filter(|rel| !rel.external)
            .map(|rel| rel.target.clone());
        let Some(name) = held else {
            return Ok(None);
        };
        let bytes = self
            .package
            .part(&name)
            .ok_or_else(|| PatchFault::Part {
                part: name.clone(),
                why: "the package does not hold it".to_owned(),
            })?
            .to_vec();
        Ok(Some(CommentsPart::Held { name, bytes }))
    }

    /// The comments part that the main document part has, or a new one with its relationship
    /// and its content type, for the operation `edit`.
    fn find_comments_part(&mut self, edit: usize) -> Result<CommentsPart, PatchFault> {
        if let Some(held) = self.held_related_part(ns::REL_COMMENTS)? {
            return Ok(held);
        }
        let name = self.unused_name("comments", ".xml");
        let main = self.main.to_owned();
        self.relationship(edit, &main, COMMENTS, &name, None)?;
        self.overrides
            .push((edit, format!("/{name}"), COMMENTS_TYPE));
        Ok(CommentsPart::New { name })
    }

    /// One more than the largest `w:id` across `main`, optional `extra`, the comments part, and
    /// related XML parts (headers, footers, footnotes, endnotes), or 0 when none exists.
    fn first_w_id(&self, main: &Document, extra: Option<&Document>) -> Result<i64, PatchFault> {
        let mut largest: Option<i64> = None;
        let mut scan_doc = |doc: &Document| {
            for node in elements(doc) {
                if let Some(id) = doc
                    .attribute(node, Some(W), "id")
                    .and_then(|id| id.trim().parse::<i64>().ok())
                {
                    largest = Some(largest.map_or(id, |seen| seen.max(id)));
                }
            }
        };
        scan_doc(main);
        if let Some(extra) = extra {
            scan_doc(extra);
        }
        if let Some(CommentsPart::Held { name, bytes }) = &self.comments_part {
            let doc = self.parse(name, bytes)?;
            scan_doc(&doc);
        }
        let related: Vec<String> = self
            .package
            .relationships(self.main)
            .map_or_default(|part| {
                part.relationships
                    .iter()
                    .filter(|rel| !rel.external && is_xml_name(&rel.target))
                    .map(|rel| rel.target.clone())
                    .collect()
            });
        for name in related {
            if let Some(bytes) = self.package.part(&name)
                && let Ok(doc) =
                    Document::parse_with_aliases(bytes, self.limits, ns::STRICT_ALIASES)
            {
                scan_doc(&doc);
            }
        }
        largest.map_or(Ok(0), |id| {
            id.checked_add(1).ok_or(PatchFault::NoFreeId("comment"))
        })
    }

    /// Adds the picture file(s) of the operation `edit`, with their relationships and content
    /// types, returning `(primary_rId, optional_svg_rId, drawing_id, display_file_name)`.
    pub(super) fn picture(
        &mut self,
        edit: usize,
        main: &Document,
        image: &ImageFile,
    ) -> Result<(String, Option<String>, u64, String), PatchFault> {
        let (extension, content_type) = image.extension_and_type();
        let name = self.unused_name("media/image", &format!(".{extension}"));
        let source = self.main.to_owned();
        let id = self.relationship(edit, &source, IMAGE, &name, None)?;
        self.default_type(edit, &name, content_type)?;
        let drawing = match self.next_drawing {
            Some(id) => id,
            None => self.first_drawing_id(main),
        };
        self.next_drawing = Some(
            drawing
                .checked_add(1)
                .ok_or(PatchFault::NoFreeId("drawing"))?,
        );
        let file = name.rsplit('/').next().unwrap_or(&name).to_owned();
        self.pictures.push(NewPart {
            edit,
            name,
            data: image.data().to_vec(),
        });
        let svg_id = if let Some(svg_bytes) = image.svg_data() {
            let svg_name = self.unused_name("media/image", ".svg");
            let svg_rel = self.relationship(edit, &source, IMAGE, &svg_name, None)?;
            self.default_type(edit, &svg_name, "image/svg+xml")?;
            self.pictures.push(NewPart {
                edit,
                name: svg_name,
                data: svg_bytes.to_vec(),
            });
            Some(svg_rel)
        } else {
            None
        };
        Ok((id, svg_id, drawing, file))
    }

    /// One more than the largest drawing ID (`wp:docPr`) of the main document part `main` and
    /// of the parts that its relationships name, or 1.
    fn first_drawing_id(&self, main: &Document) -> u64 {
        let mut largest = drawing_ids(main).max();
        let related: Vec<String> = self
            .package
            .relationships(self.main)
            .map_or_default(|part| {
                part.relationships
                    .iter()
                    .filter(|rel| !rel.external && is_xml_name(&rel.target))
                    .map(|rel| rel.target.clone())
                    .collect()
            });
        for name in related {
            let parsed = self.package.part(&name).and_then(|bytes| {
                Document::parse_with_aliases(bytes, self.limits, ns::STRICT_ALIASES).ok()
            });
            if let Some(doc) = parsed {
                largest = largest.max(drawing_ids(&doc).max());
            }
        }
        largest.map_or(1, |id| id.saturating_add(1))
    }

    /// Adds the content type of the new part `name` of the kind `kind`, for the operation
    /// `edit`.
    pub(super) fn content_type(
        &mut self,
        edit: usize,
        name: &str,
        kind: Kind,
    ) -> Result<(), PatchFault> {
        if kind.binary {
            return self.default_type(edit, name, kind.content_type);
        }
        self.overrides
            .push((edit, format!("/{name}"), kind.content_type));
        Ok(())
    }

    /// Gives the new binary part `name` the content type `content_type`: by the default of its
    /// extension when the content types have it or can take it, else by an override.
    fn default_type(
        &mut self,
        edit: usize,
        name: &str,
        content_type: &'static str,
    ) -> Result<(), PatchFault> {
        let extension = name
            .rsplit('/')
            .next()
            .and_then(|file| file.rsplit_once('.'))
            .map_or_default(|(_, extension)| extension.to_ascii_lowercase());
        if extension.is_empty() {
            self.overrides
                .push((edit, format!("/{name}"), content_type));
            return Ok(());
        }
        let held = (self.held_types()?.of_extension(&extension)).map(str::to_owned);
        let added = self
            .defaults
            .iter()
            .find(|(_, known, _)| *known == extension)
            .map(|(_, _, added)| (*added).to_owned());
        match held.or(added) {
            Some(known) if known.eq_ignore_ascii_case(content_type) => {}
            Some(_) => self
                .overrides
                .push((edit, format!("/{name}"), content_type)),
            None => self.defaults.push((edit, extension, content_type)),
        }
        Ok(())
    }

    /// The content types of the package, read on first use within the package's limits: none
    /// for a package without a content types part.
    fn held_types(&mut self) -> Result<&ContentTypes, PatchFault> {
        if self.held_types.is_none() {
            let read = self
                .package
                .content_types()
                .map_err(|error| PatchFault::Part {
                    part: CONTENT_TYPES_PART.to_owned(),
                    why: error.to_string(),
                })?;
            self.held_types = Some(read.unwrap_or_default());
        }
        Ok(self.held_types.get_or_insert_default())
    }

    /// Adds the relationship `rel` of the operation `edit` to the new part `name`, whose type
    /// ends in `kind`.
    pub(super) fn relationship_of_part(
        &mut self,
        edit: usize,
        rel: &NewRelationship,
        kind: &'static str,
        name: &str,
    ) -> Result<(), PatchFault> {
        let from = rel.from.strip_prefix('/').unwrap_or(&rel.from);
        let source = if from.is_empty() {
            String::new()
        } else {
            self.package
                .part_name(from)
                .map(str::to_owned)
                .ok_or_else(|| {
                    PatchFault::WholePart(WholePartFault::NoRelationshipSource(rel.from.clone()))
                })?
        };
        self.relationship(edit, &source, kind, name, Some(&rel.id))?;
        Ok(())
    }

    /// Adds a relationship of the part `source`, or of the package when it is empty, of the
    /// type `kind` after the base to the part `name`, for the operation `edit`, and gives its
    /// ID: `id` when it is given, or else `rId` and the first number from one more than the
    /// count of the IDs that the part and the list take that no ID takes.
    fn relationship(
        &mut self,
        edit: usize,
        source: &str,
        kind: &'static str,
        name: &str,
        id: Option<&str>,
    ) -> Result<String, PatchFault> {
        let package = self.package;
        let taken = self.taken_ids.entry(source.to_owned()).or_insert_with(|| {
            package.relationships(source).map_or_default(|part| {
                part.relationships
                    .iter()
                    .map(|rel| rel.id.clone())
                    .collect()
            })
        });
        let id = if let Some(id) = id {
            if id.is_empty() || taken.contains(id) {
                return Err(PatchFault::WholePart(WholePartFault::RelationshipIdTaken(
                    id.to_owned(),
                )));
            }
            id.to_owned()
        } else {
            let mut number = taken.len() + 1;
            loop {
                let id = format!("{RELATIONSHIP_ID}{number}");
                if !taken.contains(&id) {
                    break id;
                }
                number += 1;
            }
        };
        taken.insert(id.clone());
        let folder = source
            .rfind('/')
            .map_or("", |at| source.get(..=at).unwrap_or_default());
        let target = name
            .strip_prefix(folder)
            .map_or_else(|| format!("/{name}"), str::to_owned);
        self.relationships.push(Added {
            edit,
            source: source.to_owned(),
            id: id.clone(),
            kind,
            target,
        });
        Ok(id)
    }

    /// Takes the content type override of the part `name` and the relationships to it out of
    /// the package, for the operation `edit` that removes it.
    pub(super) fn remove_part(&mut self, edit: usize, name: &str) -> Result<(), PatchFault> {
        if let Some(types) = self.package.part_name(CONTENT_TYPES_PART) {
            let bytes = self.package.part(types).unwrap_or_default();
            let doc = self.parse(types, bytes)?;
            let (root, _) = root_and_prefix(&doc, types)?;
            let part_name = format!("/{name}");
            for node in doc.child_elements(root) {
                if doc
                    .attribute(node, None, "PartName")
                    .is_some_and(|held| held.eq_ignore_ascii_case(&part_name))
                {
                    let span = doc.span(node).map_err(|error| part_fault(types, &error))?;
                    self.removals
                        .push((types.to_owned(), Splice::new(edit, span, String::new())));
                }
            }
        }
        let own = relationships_part(name);
        let sources: Vec<String> = self
            .package
            .part_names()
            .filter_map(source_of_relationships)
            .filter(|source| !source.eq_ignore_ascii_case(name))
            .collect();
        for source in sources {
            let Ok(relationships) = self.package.relationships(&source) else {
                continue;
            };
            let ids: Vec<String> = relationships
                .relationships
                .iter()
                .filter(|rel| !rel.external && rel.target.eq_ignore_ascii_case(name))
                .map(|rel| rel.id.clone())
                .collect();
            if ids.is_empty() || relationships.name.eq_ignore_ascii_case(&own) {
                continue;
            }
            let held = relationships.name.clone();
            let bytes = self.package.part(&held).unwrap_or_default();
            let doc = self.parse(&held, bytes)?;
            let (root, _) = root_and_prefix(&doc, &held)?;
            for node in doc.child_elements(root) {
                if doc
                    .attribute(node, None, "Id")
                    .is_some_and(|id| ids.iter().any(|gone| gone == id))
                {
                    let span = doc.span(node).map_err(|error| part_fault(&held, &error))?;
                    self.removals
                        .push((held.clone(), Splice::new(edit, span, String::new())));
                }
            }
        }
        Ok(())
    }

    /// The first name `{folder}{stem}{N}{extension}`, or `{folder}{stem}{extension}` for a
    /// comments part, in the folder of the main document part, that the package does not hold
    /// and that no new part of the list takes. The package and the list hold fewer parts than
    /// numbers, so one is free.
    fn unused_name(&self, stem: &str, extension: &str) -> String {
        let folder = self
            .main
            .rfind('/')
            .map_or("", |at| self.main.get(..=at).unwrap_or_default());
        let taken = |name: &str| {
            self.package.part_name(name).is_some()
                || self
                    .pictures
                    .iter()
                    .any(|part| part.name.eq_ignore_ascii_case(name))
                || self
                    .reserved
                    .iter()
                    .any(|reserved| reserved.eq_ignore_ascii_case(name))
        };
        let plain = format!("{folder}{stem}{extension}");
        if matches!(stem, "comments" | "commentsExtended" | "settings") && !taken(&plain) {
            return plain;
        }
        let names = self.package.part_names().count() + self.pictures.len() + self.reserved.len();
        first_free((&format!("{folder}{stem}"), extension), names, taken).unwrap_or(plain)
    }

    /// The part `name`, parsed.
    fn parse(&self, name: &str, bytes: &[u8]) -> Result<Document, PatchFault> {
        Document::parse(bytes, self.limits).map_err(|error| PatchFault::Part {
            part: name.to_owned(),
            why: error.to_string(),
        })
    }

    /// The splices of the other parts, and the new parts.
    pub(super) fn finish(&mut self) -> Result<Changes, PatchError> {
        let mut splices = self.removals.clone();
        let mut parts = Vec::new();
        self.finish_comments(&mut splices, &mut parts)?;
        self.finish_comments_extended(&mut splices, &mut parts)?;
        self.finish_settings(&mut splices, &mut parts)?;
        let new_relationships = self.finish_relationships(&mut splices, &mut parts)?;
        self.finish_content_types(&mut splices, new_relationships)?;
        parts.append(&mut self.pictures);
        Ok((splices, parts))
    }

    /// Ensures `<w:trackRevisions/>` is present in `word/settings.xml` when requested.
    fn finish_settings(
        &self,
        splices: &mut Vec<(String, Splice)>,
        parts: &mut Vec<NewPart>,
    ) -> Result<(), PatchError> {
        let Some(edit) = self.enable_track_revisions else {
            return Ok(());
        };
        let at = super::at_edit(edit);
        let held = self
            .package
            .relationships(self.main)
            .ok()
            .and_then(|part| Relationship::by_type(&part.relationships, ns::REL_SETTINGS))
            .filter(|rel| !rel.external)
            .map(|rel| rel.target.clone());
        let Some(name) = held else {
            let name = self.unused_name("settings", ".xml");
            parts.push(NewPart {
                edit,
                name,
                data: format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<w:settings xmlns:w="{}"><w:trackRevisions/></w:settings>"#,
                    "\r\n",
                    self.namespace(W)
                )
                .into_bytes(),
            });
            return Ok(());
        };
        let bytes = self.package.part(&name).ok_or_else(|| {
            at(PatchFault::Part {
                part: name.clone(),
                why: "the package does not hold it".to_owned(),
            })
        })?;
        let doc = self.parse(&name, bytes).map_err(at)?;
        let (root, w) = root_and_prefix(&doc, &name).map_err(at)?;
        let w = w.ok_or(PatchFault::NoPrefix).map_err(at)?;
        if doc.child(root, W, "trackRevisions").is_some() {
            return Ok(());
        }
        let xml = format!("<{w}:trackRevisions/>");
        let root_span = doc
            .span(root)
            .map_err(|error| at(part_fault(&name, &error)))?;
        if let Some(wrapped) = wrap_empty(bytes, &root_span, &xml) {
            splices.push((name, Splice::new(edit, root_span, wrapped)));
            return Ok(());
        }
        let mut insert_at = start_tag_end(bytes, root_span.start);
        for child in doc.child_elements(root) {
            let local = doc.element(child).map_or("", |e| e.name.local);
            if BEFORE_TRACK_REVISIONS.contains(&local)
                && doc
                    .element(child)
                    .and_then(|e| e.name.namespace)
                    .is_some_and(|ns| doc.namespace_uri(ns) == W)
                && let Ok(sp) = doc.span(child)
            {
                insert_at = sp.end;
            }
        }
        splices.push((name, Splice::new(edit, insert_at..insert_at, xml)));
        Ok(())
    }

    fn finish_comments(
        &self,
        splices: &mut Vec<(String, Splice)>,
        parts: &mut Vec<NewPart>,
    ) -> Result<(), PatchError> {
        let first = self
            .comments
            .iter()
            .map(|c| c.edit)
            .chain(self.para_id_injections.iter().map(|(e, _, _)| *e))
            .chain(self.deleted_comments.values().copied())
            .min();
        let Some(first) = first else {
            return Ok(());
        };
        let at = super::at_edit(first);
        match &self.comments_part {
            Some(CommentsPart::Held { name, bytes }) => {
                self.finish_held_comments(name, bytes, first, splices)
                    .map_err(at)?;
            }
            Some(CommentsPart::New { name }) => {
                let xml: String = self
                    .comments
                    .iter()
                    .map(|c| comments_ops::comment_xml("w", c.id, &c.comment, &c.para_id, false))
                    .collect();
                parts.push(NewPart {
                    edit: first,
                    name: name.clone(),
                    data: format!(
                        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<w:comments xmlns:w="{}" xmlns:w14="{W14}" xmlns:mc="{MC}" mc:Ignorable="w14">{xml}</w:comments>"#,
                        "\r\n",
                        self.namespace(W)
                    )
                    .into_bytes(),
                });
            }
            None => {}
        }
        Ok(())
    }

    fn finish_held_comments(
        &self,
        name: &str,
        bytes: &[u8],
        first: usize,
        splices: &mut Vec<(String, Splice)>,
    ) -> Result<(), PatchFault> {
        let doc = self.parse(name, bytes)?;
        let (root, w) = root_and_prefix(&doc, name)?;
        let w = w.ok_or(PatchFault::NoPrefix)?;
        let declare_w14 = !comments_ops::root_has_w14_ignorable(&doc, root);
        if !self.deleted_comments.is_empty() {
            let ids: HashSet<String> = self.deleted_comments.keys().cloned().collect();
            for splice in comments_ops::delete_comments_splices(&doc, root, first, &ids) {
                splices.push((name.to_owned(), splice));
            }
        }
        for (edit, id, para_id) in &self.para_id_injections {
            if self.deleted_comments.contains_key(id) {
                continue;
            }
            if let Some(comment_node) = comments_ops::find_comment_node(&doc, root, id)
                && let Some((para_node, None)) =
                    comments_ops::last_para_of_comment(&doc, comment_node)
                && let Ok(span) = doc.span(para_node)
            {
                let (range, xml) =
                    comments_ops::inject_para_id_splice(bytes, &span, para_id, declare_w14);
                splices.push((name.to_owned(), Splice::new(*edit, range, xml)));
            }
        }
        if !self.comments.is_empty() {
            let xml: String = self
                .comments
                .iter()
                .map(|c| comments_ops::comment_xml(&w, c.id, &c.comment, &c.para_id, declare_w14))
                .collect();
            let span = doc.span(root).map_err(|error| part_fault(name, &error))?;
            let (range, xml) = insert_last(bytes, span, &xml);
            splices.push((name.to_owned(), Splice::new(first, range, xml)));
        }
        Ok(())
    }

    fn finish_comments_extended(
        &self,
        splices: &mut Vec<(String, Splice)>,
        parts: &mut Vec<NewPart>,
    ) -> Result<(), PatchError> {
        let first = self
            .comment_ex_adds
            .iter()
            .map(|c| c.edit)
            .chain(self.comment_resolves.values().map(|(e, _)| *e))
            .chain(self.deleted_para_ids.values().copied())
            .min();
        let Some(first) = first else {
            return Ok(());
        };
        let at = super::at_edit(first);
        match &self.comments_ex_part {
            Some(CommentsPart::Held { name, bytes }) => {
                self.finish_held_comments_ex(name, bytes, first, splices)
                    .map_err(at)?;
            }
            Some(CommentsPart::New { name }) => {
                let xml = self.new_comments_ex_entries(&HashSet::new(), "w15");
                parts.push(NewPart {
                    edit: first,
                    name: name.clone(),
                    data: format!(
                        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<w15:commentsEx xmlns:w15="{W15}" xmlns:mc="{MC}" mc:Ignorable="w15">{xml}</w15:commentsEx>"#,
                        "\r\n"
                    )
                    .into_bytes(),
                });
            }
            None => {}
        }
        Ok(())
    }

    fn finish_held_comments_ex(
        &self,
        name: &str,
        bytes: &[u8],
        first: usize,
        splices: &mut Vec<(String, Splice)>,
    ) -> Result<(), PatchFault> {
        let doc = self.parse(name, bytes)?;
        let (root, w15_opt) = root_and_prefix(&doc, name)?;
        let w15 = w15_opt.as_deref().unwrap_or("w15");
        let mut seen_held: HashSet<String> = HashSet::new();
        for node in doc
            .child_elements(root)
            .filter(|&n| doc.is(n, W15, "commentEx"))
        {
            let Some(pid) = doc.attribute(node, Some(W15), "paraId").map(str::to_owned) else {
                continue;
            };
            seen_held.insert(pid.clone());
            if let Some(&edit) = self.deleted_para_ids.get(&pid) {
                if let Ok(span) = doc.span(node) {
                    splices.push((name.to_owned(), Splice::new(edit, span, String::new())));
                }
            } else if let Some(&(edit, resolved)) = self.comment_resolves.get(&pid)
                && let Some((span, xml)) =
                    comments_ops::rewrite_comment_ex_done(&doc, node, w15, &pid, resolved)
            {
                splices.push((name.to_owned(), Splice::new(edit, span, xml)));
            }
        }
        let xml = self.new_comments_ex_entries(&seen_held, w15);
        if !xml.is_empty() {
            let span = doc.span(root).map_err(|error| part_fault(name, &error))?;
            let (range, xml) = insert_last(bytes, span, &xml);
            splices.push((name.to_owned(), Splice::new(first, range, xml)));
        }
        Ok(())
    }

    fn new_comments_ex_entries(&self, already_held: &HashSet<String>, w15: &str) -> String {
        let mut out = String::new();
        let mut emitted: HashSet<&str> = HashSet::new();
        for spec in &self.comment_ex_adds {
            if already_held.contains(&spec.para_id)
                || self.deleted_para_ids.contains_key(&spec.para_id)
                || !emitted.insert(spec.para_id.as_str())
            {
                continue;
            }
            let mut resolved_spec = spec.clone();
            if let Some(&(_, resolved)) = self.comment_resolves.get(&spec.para_id) {
                resolved_spec.resolved = resolved;
            }
            out.push_str(&comments_ops::comment_ex_xml(w15, &resolved_spec));
        }
        let mut extra_resolves: Vec<(&String, &(usize, bool))> = self
            .comment_resolves
            .iter()
            .filter(|(pid, _)| {
                !already_held.contains(*pid)
                    && !self.deleted_para_ids.contains_key(*pid)
                    && !emitted.contains(pid.as_str())
            })
            .collect();
        extra_resolves.sort_by_key(|(pid, _)| *pid);
        for (pid, &(edit, resolved)) in extra_resolves {
            let spec = CommentExSpec {
                edit,
                para_id: pid.clone(),
                parent_para_id: None,
                resolved,
            };
            out.push_str(&comments_ops::comment_ex_xml(w15, &spec));
        }
        out
    }

    /// Adds the new relationships, each to the relationships part of its source, and gives the
    /// index of the first operation that made a new relationships part, if one did.
    fn finish_relationships(
        &self,
        splices: &mut Vec<(String, Splice)>,
        parts: &mut Vec<NewPart>,
    ) -> Result<Option<usize>, PatchError> {
        let mut sources: Vec<&str> = Vec::new();
        for rel in &self.relationships {
            if !sources.contains(&rel.source.as_str()) {
                sources.push(&rel.source);
            }
        }
        let mut new_part = None;
        for source in sources {
            let added: Vec<&Added> = self
                .relationships
                .iter()
                .filter(|rel| rel.source == source)
                .collect();
            let Some(first) = added.first().map(|rel| rel.edit) else {
                continue;
            };
            let at = super::at_edit(first);
            let held = self
                .package
                .relationships(source)
                .map_or_default(|part| part.name.clone());
            let element = |prefix: &Option<String>, rel: &Added| {
                let name = qualified(prefix.as_deref(), "Relationship");
                let rel_type = if rel.kind.contains("://") {
                    rel.kind.to_owned()
                } else {
                    format!("{}{}", self.types, rel.kind)
                };
                let attributes = [
                    ("Id", rel.id.as_str()),
                    ("Type", rel_type.as_str()),
                    ("Target", rel.target.as_str()),
                ];
                empty_element(&name, &attributes)
            };
            if held.is_empty() {
                let xml: String = added.iter().map(|rel| element(&None, rel)).collect();
                parts.push(NewPart {
                    edit: first,
                    name: relationships_part(source),
                    data: format!(
                        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<Relationships xmlns="{RELATIONSHIPS_NAMESPACE}">{xml}</Relationships>"#,
                        "\r\n"
                    )
                    .into_bytes(),
                });
                new_part = Some(new_part.map_or(first, |seen: usize| seen.min(first)));
                continue;
            }
            let bytes = self.package.part(&held).ok_or_else(|| {
                at(PatchFault::Part {
                    part: held.clone(),
                    why: "the package does not hold it".to_owned(),
                })
            })?;
            let doc = self.parse(&held, bytes).map_err(at)?;
            let (root, prefix) = root_and_prefix(&doc, &held).map_err(at)?;
            let xml: String = added.iter().map(|rel| element(&prefix, rel)).collect();
            let span = doc
                .span(root)
                .map_err(|error| at(part_fault(&held, &error)))?;
            let (range, xml) = insert_last(bytes, span, &xml);
            splices.push((held, Splice::new(first, range, xml)));
        }
        Ok(new_part)
    }

    /// Adds the new content types: a default for each new extension, and for a new
    /// relationships part, of the operation `new_relationships`; an override for each new part
    /// that needs one.
    fn finish_content_types(
        &self,
        splices: &mut Vec<(String, Splice)>,
        new_relationships: Option<usize>,
    ) -> Result<(), PatchError> {
        let first = self
            .defaults
            .iter()
            .map(|(edit, _, _)| *edit)
            .chain(self.overrides.iter().map(|(edit, _, _)| *edit))
            .chain(new_relationships)
            .min();
        let Some(first) = first else {
            return Ok(());
        };
        let at = super::at_edit(first);
        let name = self
            .package
            .part_name(CONTENT_TYPES_PART)
            .ok_or_else(|| {
                at(PatchFault::Part {
                    part: CONTENT_TYPES_PART.to_owned(),
                    why: "the package does not hold it".to_owned(),
                })
            })?
            .to_owned();
        let bytes = self.package.part(&name).unwrap_or_default();
        let doc = self.parse(&name, bytes).map_err(at)?;
        let (root, prefix) = root_and_prefix(&doc, &name).map_err(at)?;
        let held: Vec<String> = doc
            .child_elements(root)
            .filter_map(|node| doc.attribute(node, None, "Extension"))
            .map(str::to_ascii_lowercase)
            .collect();
        let mut defaults: Vec<(&str, &str)> = self
            .defaults
            .iter()
            .map(|(_, extension, kind)| (extension.as_str(), *kind))
            .collect();
        if new_relationships.is_some() {
            defaults.push(("rels", RELATIONSHIPS_TYPE));
        }
        let default = qualified(prefix.as_deref(), "Default");
        let mut xml = String::new();
        let mut written: Vec<&str> = Vec::new();
        for (extension, kind) in defaults
            .iter()
            .filter(|(extension, _)| !held.iter().any(|known| known == extension))
        {
            if written.contains(extension) {
                continue;
            }
            written.push(extension);
            xml.push_str(&empty_element(
                &default,
                &[("Extension", extension), ("ContentType", kind)],
            ));
        }
        let overriding = qualified(prefix.as_deref(), "Override");
        for (_, part, kind) in &self.overrides {
            xml.push_str(&empty_element(
                &overriding,
                &[("PartName", part), ("ContentType", kind)],
            ));
        }
        if xml.is_empty() {
            return Ok(());
        }
        let span = doc
            .span(root)
            .map_err(|error| at(part_fault(&name, &error)))?;
        let (range, xml) = insert_last(bytes, span, &xml);
        splices.push((name, Splice::new(first, range, xml)));
        Ok(())
    }
}

/// The splices of the other parts, each with its part's name, and the new parts.
type Changes = (Vec<(String, Splice)>, Vec<NewPart>);

/// The root element of the part `name` and its prefix.
fn root_and_prefix(doc: &Document, name: &str) -> Result<(NodeId, Option<String>), PatchFault> {
    let root = doc.root().map_err(|error| part_fault(name, &error))?;
    let prefix = doc
        .element(root)
        .and_then(|element| element.name.prefix.map(str::to_owned));
    Ok((root, prefix))
}

/// The fault of the part `name` that does not read.
fn part_fault(name: &str, error: &f_office_xml::Error) -> PatchFault {
    PatchFault::Part {
        part: name.to_owned(),
        why: error.to_string(),
    }
}

/// Whether the part `name` is an XML part by its extension.
fn is_xml_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("xml"))
}

/// Every element of `doc`.
fn elements(doc: &Document) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut stack: Vec<NodeId> = doc.root().into_iter().collect();
    while let Some(node) = stack.pop() {
        found.push(node);
        stack.extend(doc.child_elements(node));
    }
    found
}

/// The IDs of the drawings (`wp:docPr`) of `doc`.
fn drawing_ids(doc: &Document) -> impl Iterator<Item = u64> + '_ {
    elements(doc)
        .into_iter()
        .filter(|&node| doc.is(node, WP, "docPr"))
        .filter_map(|node| doc.attribute(node, None, "id"))
        .filter_map(|id| id.trim().parse::<u64>().ok())
}
