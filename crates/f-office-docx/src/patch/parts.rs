//! The parts besides the one that an operation names, which comments, pictures and whole
//! parts change or add: the relationships parts, the content types, the settings, the comments
//! part and the picture files, with the IDs that the new comments and drawings take.
//!
//! The parts go through the staged package of the list: a new relationship goes last in its
//! source's relationships part with the ID `rId` and one more than the largest number of those
//! IDs, a new part comes with its content type and, when the operation gives one, its
//! relationship, and a removed part takes the relationships to it, its own relationships part
//! and its content type override along. The relationship types take the base of the package's
//! own relationship of the main document, Transitional or Strict (ECMA-376 Part 1, 9.1, and the
//! Strict namespaces of Part 1, 8.1).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use f_office_opc::{CONTENT_TYPES_PART, Package, Relationship, relationships_part};
use f_office_xml::{Document, Limits as XmlLimits, NodeId, XmlPart};

use super::comments_ops::{self, CommentExSpec};
use super::{Comment, ImageFile, NewRelationship, PatchError, PatchFault, WholePartFault};
use crate::kinds::Kind;
use crate::ns::{self, MC, W, W14, W15};
use crate::part_names::{first_free, key};
use crate::transaction::Refusal;
use crate::transaction::lower::numbers::NextNumbers;
use crate::transaction::lower::rewrite::{Place, Rewrite};
use crate::transaction::staged::{StagedPackage, StagedPartChange};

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

/// The relationship type of a comments part, after the base.
const COMMENTS: &str = "comments";

/// The relationship type of an image, after the base.
const IMAGE: &str = "image";

/// The fault of a part that the package lacks.
const NOT_HELD: &str = "the package does not hold it";

/// A new comment: the index of its operation, its ID, its `w14:paraId`, and the comment.
struct NewComment {
    edit: usize,
    id: u64,
    para_id: String,
    comment: Comment,
}

/// The settings part that `w:trackRevisions` goes into: the index of the operation that asks
/// for it, the part's name, and whether the package holds the part.
struct TrackRevisions {
    edit: usize,
    name: String,
    held: bool,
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
    /// The parts that the list changes besides those whose nodes its operations name, as it
    /// changes them.
    stage: StagedPackage,
    /// Each part that the stage changed, by its name in ASCII lower case, with the operation
    /// that changed it, in the order of the changes.
    changed: Vec<(String, usize)>,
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
    /// The annotation numbers, drawing IDs and paragraph IDs that the list gives, found at the
    /// first that it takes.
    numbers: Option<NextNumbers>,
    /// The next annotation number of a bookmark of the TOC refresh, found at its first.
    toc_w_id: Option<i64>,
    track_revisions: Option<TrackRevisions>,
    /// The names of the parts that the list adds as a whole.
    reserved: Vec<String>,
}

impl<'a> Additions<'a> {
    /// The additions of a list whose main document part is `main`.
    pub(super) fn new(package: &'a Package, main: &'a str, limits: &'a XmlLimits) -> Self {
        let types = package
            .relationships("")
            .ok()
            .and_then(|part| Relationship::by_type(&part.relationships, "/officeDocument"))
            .and_then(|rel| rel.rel_type.strip_suffix(OFFICE_DOCUMENT))
            .unwrap_or(TRANSITIONAL_TYPES);
        let stage = StagedPackage::new(*limits)
            .with_names(package.part_names())
            .with_types(types);
        Self {
            package,
            limits,
            main,
            stage,
            changed: Vec::new(),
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
            numbers: None,
            toc_w_id: None,
            track_revisions: None,
            reserved: Vec::new(),
        }
    }

    /// The namespace URI that new XML of the package writes for the Transitional namespace
    /// `namespace`: its Strict spelling in a Strict package.
    pub(super) fn namespace(&self, namespace: &'static str) -> &'static str {
        self.stage.namespace(namespace)
    }

    /// Keeps the name `name` of a part that the list adds as a whole from the names that new
    /// pictures and comments parts take.
    pub(super) fn reserve_name(&mut self, name: &str) {
        self.reserved.push(name.to_owned());
    }

    /// The next annotation number (`w:id`) of a bookmark of the TOC refresh: one above the
    /// largest of the main document part `main`, of the part `extra` and of the XML parts that
    /// the main document part's relationships name, from a walk of its own.
    pub(super) fn next_w_id(
        &mut self,
        main: &Document,
        extra: Option<&Document>,
    ) -> Result<i64, PatchFault> {
        let id = match self.toc_w_id {
            Some(id) => id,
            None => self.first_w_id(main, extra)?,
        };
        self.toc_w_id = Some(id.checked_add(1).ok_or(PatchFault::NoFreeId("revision"))?);
        Ok(id)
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
        for name in related_xml_parts(self.package, self.main) {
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

    /// The next annotation number (`w:id`) of a revision: above those of the main document
    /// part `main`, of the part `extra` that the operation names, and of the XML parts that the
    /// main document part's relationships name.
    pub(super) fn next_annotation(
        &mut self,
        main: &XmlPart,
        extra: Option<&XmlPart>,
    ) -> Result<u64, PatchFault> {
        let numbers = self.numbers(main, extra);
        numbers
            .take_annotation()
            .ok_or(PatchFault::NoFreeId("revision"))
    }

    /// The numbers of the list, found at the first number that it takes: above those of the
    /// main document part `main`, of the part `extra` that the operation names, and of the XML
    /// parts that the main document part's relationships name.
    fn numbers(&mut self, main: &XmlPart, extra: Option<&XmlPart>) -> &mut NextNumbers {
        let (package, source, limits) = (self.package, self.main, self.limits);
        (self.numbers).get_or_insert_with(|| first_numbers(package, (source, limits), main, extra))
    }

    /// Requests that `<w:trackRevisions/>` be present in `word/settings.xml`, creating the
    /// settings part and its relationship/content type if absent.
    pub(super) fn enable_track_revisions(&mut self, edit: usize) -> Result<(), PatchFault> {
        if self.track_revisions.is_some() {
            return Ok(());
        }
        let held = self
            .package
            .relationships(self.main)
            .ok()
            .and_then(|part| Relationship::by_type(&part.relationships, ns::REL_SETTINGS))
            .filter(|rel| !rel.external)
            .map(|rel| rel.target.clone());
        if let Some(name) = held {
            self.track_revisions = Some(TrackRevisions {
                edit,
                name,
                held: true,
            });
            return Ok(());
        }
        let name = self.unused_name("settings", ".xml");
        let main = self.main.to_owned();
        self.relationship(edit, &main, SETTINGS, &name, None)?;
        self.override_type(edit, &name, SETTINGS_TYPE)?;
        self.track_revisions = Some(TrackRevisions {
            edit,
            name,
            held: false,
        });
        Ok(())
    }

    /// Adds the comment `comment` of the operation `edit`, and gives its ID: one more than the
    /// largest `w:id` of the document, its comments part, and related story parts.
    pub(super) fn comment(
        &mut self,
        edit: usize,
        main: &XmlPart,
        comment: &Comment,
    ) -> Result<u64, PatchFault> {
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
        main: &XmlPart,
        parent_id: &str,
        comment: &Comment,
    ) -> Result<u64, PatchFault> {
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
        main: &XmlPart,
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
    /// deleted comment IDs so that their marks in `main` go too.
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

    /// The next annotation number (`w:id`) of a comment.
    fn alloc_comment_w_id(&mut self, main: &XmlPart) -> Result<u64, PatchFault> {
        let numbers = self.numbers(main, None);
        numbers
            .take_annotation()
            .ok_or(PatchFault::NoFreeId("comment"))
    }

    /// The next paragraph ID (`w14:paraId`) of a comment's paragraph.
    fn alloc_para_id(&mut self, main: &XmlPart) -> Result<String, PatchFault> {
        let numbers = self.numbers(main, None);
        numbers
            .take_paragraph_id()
            .ok_or(PatchFault::NoFreeId("paraId"))
    }

    fn ensure_existing_comment_para_id(
        &mut self,
        edit: usize,
        main: &XmlPart,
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
        if let Some(part) = &self.comments_ex_part {
            return self.check_reads(part);
        }
        let name = self.unused_name("commentsExtended", ".xml");
        let main = self.main.to_owned();
        self.relationship(edit, &main, COMMENTS_EXTENDED_REL, &name, None)?;
        self.override_type(edit, &name, COMMENTS_EXTENDED_TYPE)?;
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
            self.check_reads(&held)?;
            return Ok(held);
        }
        let name = self.unused_name("comments", ".xml");
        let main = self.main.to_owned();
        self.relationship(edit, &main, COMMENTS, &name, None)?;
        self.override_type(edit, &name, COMMENTS_TYPE)?;
        Ok(CommentsPart::New { name })
    }

    /// Whether the comments or commentsExtended part `part` reads: the fault of a part of the
    /// package that does not.
    fn check_reads(&self, part: &CommentsPart) -> Result<(), PatchFault> {
        match part {
            CommentsPart::Held { name, bytes } => self.parse(name, bytes).map(drop),
            CommentsPart::New { .. } => Ok(()),
        }
    }

    /// Adds the picture file(s) of the operation `edit`, with their relationships and content
    /// types, returning `(primary_rId, optional_svg_rId, drawing_id, display_file_name)`.
    pub(super) fn picture(
        &mut self,
        edit: usize,
        main: &XmlPart,
        image: &ImageFile,
    ) -> Result<(String, Option<String>, u64, String), PatchFault> {
        let (extension, content_type) = image.extension_and_type();
        let name = self.unused_name("media/image", &format!(".{extension}"));
        let source = self.main.to_owned();
        let id = self.relationship(edit, &source, IMAGE, &name, None)?;
        self.part_type(edit, &name, content_type)?;
        let numbers = self.numbers(main, None);
        let drawing = (numbers.take_drawing()).ok_or(PatchFault::NoFreeId("drawing"))?;
        let file = name.rsplit('/').next().unwrap_or(&name).to_owned();
        self.add_part(edit, &name, image.data());
        let svg_id = if let Some(svg_bytes) = image.svg_data() {
            let svg_name = self.unused_name("media/image", ".svg");
            let svg_rel = self.relationship(edit, &source, IMAGE, &svg_name, None)?;
            self.part_type(edit, &svg_name, "image/svg+xml")?;
            self.add_part(edit, &svg_name, svg_bytes);
            Some(svg_rel)
        } else {
            None
        };
        Ok((id, svg_id, drawing, file))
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
            return self.part_type(edit, name, kind.content_type);
        }
        self.override_type(edit, name, kind.content_type)
    }

    /// Gives the new binary part `name` the content type `content_type`, for the operation
    /// `edit`: by the default of its extension when the content types have it or can take it,
    /// else by an override.
    fn part_type(&mut self, edit: usize, name: &str, content_type: &str) -> Result<(), PatchFault> {
        self.read_types()?;
        let types = self.stage.ensure_type(name, content_type);
        types.map_err(|refusal| refused(CONTENT_TYPES_PART, refusal))?;
        self.note(edit);
        Ok(())
    }

    /// Gives the new part `name` the content type `content_type` by an override, for the
    /// operation `edit`.
    fn override_type(
        &mut self,
        edit: usize,
        name: &str,
        content_type: &str,
    ) -> Result<(), PatchFault> {
        self.read_types()?;
        let types = self.stage.ensure_override(name, content_type);
        types.map_err(|refusal| refused(CONTENT_TYPES_PART, refusal))?;
        self.note(edit);
        Ok(())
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
    /// type `kind` after the base (or a whole URI) to the part `name`, for the operation
    /// `edit`, and gives its ID: `id` when it is given, or else `rId` and one more than the
    /// largest number of the source's IDs of that form.
    fn relationship(
        &mut self,
        edit: usize,
        source: &str,
        kind: &'static str,
        name: &str,
        id: Option<&str>,
    ) -> Result<String, PatchFault> {
        let relationships = relationships_part(source);
        self.read(&relationships)?;
        self.read_types()?;
        let refusal = |refusal| refused(&relationships, refusal);
        let id = match id {
            Some(id) => {
                if id.is_empty() || self.stage.has_relationship(source, id) {
                    return Err(PatchFault::WholePart(WholePartFault::RelationshipIdTaken(
                        id.to_owned(),
                    )));
                }
                let added = self.stage.add_relationship_as(source, id, (kind, name));
                added.map_err(refusal)?;
                id.to_owned()
            }
            None => (self.stage.add_relationship(source, (kind, name), false)).map_err(refusal)?,
        };
        self.note(edit);
        Ok(id)
    }

    /// Removes the part `name` for the operation `edit`, with the relationships to it, its own
    /// relationships part and its content type override, and gives the names of the parts that
    /// the removal changed or removed, in ASCII lower case.
    pub(super) fn remove_part(
        &mut self,
        edit: usize,
        name: &str,
    ) -> Result<Vec<String>, PatchFault> {
        let removed = self.stage.remove(self.package, name);
        removed.map_err(|refusal| refused(name, refusal))?;
        let touched: Vec<String> = (self.stage.take_touched().iter())
            .map(|name| key(name))
            .collect();
        self.changed
            .extend(touched.iter().map(|name| (name.clone(), edit)));
        Ok(touched)
    }

    /// Puts the part `name` with the bytes `bytes` into the stage: a new part, or the new bytes
    /// of a part of the package.
    pub(super) fn put_part(&mut self, name: &str, bytes: Vec<u8>) {
        self.stage.add_bytes(name, Arc::from(bytes));
    }

    /// The part `name` of the stage to change, when an operation changed it there.
    pub(super) fn staged_part(&mut self, name: &str) -> Option<&mut XmlPart> {
        let name = key(name);
        if !self.changed.iter().any(|(changed, _)| *changed == name) {
            return None;
        }
        self.stage.xml_mut(&name)
    }

    /// The first operation other than `edit` that changed the part `name` in the stage.
    pub(super) fn changed_by_other(&self, name: &str, edit: usize) -> Option<usize> {
        let name = key(name);
        (self.changed.iter())
            .filter(|(changed, by)| *changed == name && *by != edit)
            .map(|(_, by)| *by)
            .min()
    }

    /// The changes of the parts of the stage, in the order of their names.
    pub(super) fn changes(&self) -> Vec<StagedPartChange> {
        self.stage.changes()
    }

    /// Adds the new part `name` of the bytes `bytes`, for the operation `edit`.
    fn add_part(&mut self, edit: usize, name: &str, bytes: &[u8]) {
        self.stage.add_bytes(name, Arc::from(bytes));
        self.note(edit);
    }

    /// Notes that the operation `edit` changed the parts that the stage changed since the last
    /// note.
    fn note(&mut self, edit: usize) {
        for name in self.stage.take_touched() {
            self.changed.push((key(&name), edit));
        }
    }

    /// Reads the part `name` of the package into the stage when the stage does not hold it yet:
    /// the fault of an XML part that does not read.
    fn read(&mut self, name: &str) -> Result<(), PatchFault> {
        if !self.stage.read_from(self.package, name) || self.stage.xml(name).is_some() {
            return Ok(());
        }
        let bytes = self.stage.bytes(name).unwrap_or_else(|| Arc::from(&[][..]));
        let error = XmlPart::parse(bytes, self.limits, ns::STRICT_ALIASES).err();
        Err(PatchFault::Part {
            part: name.to_owned(),
            why: error.map_or_else(|| "it is not XML".to_owned(), |error| error.to_string()),
        })
    }

    /// Reads the content types part into the stage: the fault of a package without one, or of
    /// one that does not read.
    fn read_types(&mut self) -> Result<(), PatchFault> {
        self.read(CONTENT_TYPES_PART)?;
        if self.stage.holds(CONTENT_TYPES_PART) {
            return Ok(());
        }
        Err(PatchFault::Part {
            part: CONTENT_TYPES_PART.to_owned(),
            why: NOT_HELD.to_owned(),
        })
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
                || self.stage.holds(name)
                || self
                    .reserved
                    .iter()
                    .any(|reserved| reserved.eq_ignore_ascii_case(name))
        };
        let plain = format!("{folder}{stem}{extension}");
        if matches!(stem, "comments" | "commentsExtended" | "settings") && !taken(&plain) {
            return plain;
        }
        let names = self.package.part_names().count() + self.changed.len() + self.reserved.len();
        first_free((&format!("{folder}{stem}"), extension), names, taken).unwrap_or(plain)
    }

    /// The part `name` of the bytes `bytes` as an editable part, read as written, as
    /// [`Additions::parse`] reads it.
    fn editable(&self, name: &str, bytes: &[u8]) -> Result<XmlPart, PatchFault> {
        XmlPart::parse(Arc::from(bytes), self.limits, &[]).map_err(|error| part_fault(name, &error))
    }

    /// The part `name`, parsed.
    fn parse(&self, name: &str, bytes: &[u8]) -> Result<Document, PatchFault> {
        Document::parse(bytes, self.limits).map_err(|error| PatchFault::Part {
            part: name.to_owned(),
            why: error.to_string(),
        })
    }

    /// Writes what the list adds to the related parts into the stage, and gives the rewrites of
    /// the comments parts that the package holds, each with its part's name.
    pub(super) fn finish(&mut self) -> Result<Vec<(String, Rewrite)>, PatchError> {
        let mut rewrites = Vec::new();
        self.finish_comments(&mut rewrites)?;
        self.finish_comments_extended(&mut rewrites)?;
        self.finish_settings()?;
        Ok(rewrites)
    }

    /// Puts `<w:trackRevisions/>` into the settings part when the list asks for it: a new
    /// settings part, or the element after the elements that come before it in the settings.
    fn finish_settings(&mut self) -> Result<(), PatchError> {
        let Some(track) = self.track_revisions.take() else {
            return Ok(());
        };
        let at = super::at_edit(track.edit);
        if !track.held {
            let data = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<w:settings xmlns:w="{}"><w:trackRevisions/></w:settings>"#,
                "\r\n",
                self.namespace(W)
            );
            self.add_part(track.edit, &track.name, data.as_bytes());
            return Ok(());
        }
        self.read(&track.name).map_err(at)?;
        let refusal = |refusal| at(refused(&track.name, refusal));
        let Some(part) = self.stage.xml(&track.name) else {
            return Err(at(PatchFault::Part {
                part: track.name.clone(),
                why: NOT_HELD.to_owned(),
            }));
        };
        let root = part.root_element().map_err(Refusal::Xml).map_err(refusal)?;
        if part
            .children(root)
            .any(|child| part.is(child, W, "trackRevisions"))
        {
            return Ok(());
        }
        let element = (part.qualified_name(root, W, "trackRevisions"))
            .ok_or(PatchFault::NoPrefix)
            .map_err(at)?;
        let index = (part.children(root).enumerate())
            .filter(|(_, child)| {
                BEFORE_TRACK_REVISIONS
                    .iter()
                    .any(|local| part.is(*child, W, local))
            })
            .last()
            .map_or(0, |(index, _)| index + 1);
        let part = self.stage.xml_mut(&track.name).ok_or_else(|| {
            at(PatchFault::Part {
                part: track.name.clone(),
                why: NOT_HELD.to_owned(),
            })
        })?;
        let written = part.replace_children(root, index..index, &format!("<{element}/>"));
        written.map_err(Refusal::Xml).map_err(refusal)?;
        self.note(track.edit);
        Ok(())
    }

    fn finish_comments(&mut self, rewrites: &mut Vec<(String, Rewrite)>) -> Result<(), PatchError> {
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
                self.finish_held_comments(name, bytes, first, rewrites)
                    .map_err(at)?;
            }
            Some(CommentsPart::New { name }) => {
                let xml: String = self
                    .comments
                    .iter()
                    .map(|c| comments_ops::comment_xml("w", c.id, &c.comment, &c.para_id, false))
                    .collect();
                let data = format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<w:comments xmlns:w="{}" xmlns:w14="{W14}" xmlns:mc="{MC}" mc:Ignorable="w14">{xml}</w:comments>"#,
                    "\r\n",
                    self.namespace(W)
                );
                let name = name.clone();
                self.add_part(first, &name, data.as_bytes());
            }
            None => {}
        }
        Ok(())
    }

    /// The rewrites of the comments part `name` that the package holds, whose bytes are
    /// `bytes`: the deleted comments go, an existing comment that a reply or a resolve names
    /// takes its `w14:paraId`, and the new comments go last.
    fn finish_held_comments(
        &self,
        name: &str,
        bytes: &[u8],
        first: usize,
        rewrites: &mut Vec<(String, Rewrite)>,
    ) -> Result<(), PatchFault> {
        let part = self.editable(name, bytes)?;
        let doc = part.original();
        let (root, w) = root_and_prefix(doc, name)?;
        let w = w.ok_or(PatchFault::NoPrefix)?;
        let declare_w14 = !comments_ops::root_has_w14_ignorable(doc, root);
        let mut add = |rewrite| rewrites.push((name.to_owned(), rewrite));
        if !self.deleted_comments.is_empty() {
            let ids: HashSet<String> = self.deleted_comments.keys().cloned().collect();
            for rewrite in comments_ops::delete_comments_rewrites(&part, root, first, &ids) {
                add(rewrite);
            }
        }
        for (edit, id, para_id) in &self.para_id_injections {
            if self.deleted_comments.contains_key(id) {
                continue;
            }
            if let Some(comment_node) = comments_ops::find_comment_node(doc, root, id)
                && let Some((para_node, None)) =
                    comments_ops::last_para_of_comment(doc, comment_node)
                && let Some(rewrite) =
                    comments_ops::para_id_rewrite(&part, (*edit, para_node), para_id, declare_w14)
            {
                add(rewrite);
            }
        }
        if !self.comments.is_empty() {
            let xml: String = self
                .comments
                .iter()
                .map(|c| comments_ops::comment_xml(&w, c.id, &c.comment, &c.para_id, declare_w14))
                .collect();
            add(Rewrite::new(first, Place::Last(part.key(root)), xml));
        }
        Ok(())
    }

    fn finish_comments_extended(
        &mut self,
        rewrites: &mut Vec<(String, Rewrite)>,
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
                self.finish_held_comments_ex(name, bytes, first, rewrites)
                    .map_err(at)?;
            }
            Some(CommentsPart::New { name }) => {
                let xml = self.new_comments_ex_entries(&HashSet::new(), "w15");
                let data = format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<w15:commentsEx xmlns:w15="{W15}" xmlns:mc="{MC}" mc:Ignorable="w15">{xml}</w15:commentsEx>"#,
                    "\r\n"
                );
                let name = name.clone();
                self.add_part(first, &name, data.as_bytes());
            }
            None => {}
        }
        Ok(())
    }

    /// The rewrites of the commentsExtended part `name` that the package holds, whose bytes are
    /// `bytes`: the entries of deleted comments go, a resolved or reopened entry is written
    /// again, and the new entries go last.
    fn finish_held_comments_ex(
        &self,
        name: &str,
        bytes: &[u8],
        first: usize,
        rewrites: &mut Vec<(String, Rewrite)>,
    ) -> Result<(), PatchFault> {
        let part = self.editable(name, bytes)?;
        let doc = part.original();
        let (root, w15_opt) = root_and_prefix(doc, name)?;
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
            let key = part.key(node);
            if let Some(&edit) = self.deleted_para_ids.get(&pid) {
                rewrites.push((name.to_owned(), Rewrite::node(edit, key, String::new())));
            } else if let Some(&(edit, resolved)) = self.comment_resolves.get(&pid) {
                let xml = comments_ops::rewrite_comment_ex_done(doc, node, w15, &pid, resolved);
                rewrites.push((name.to_owned(), Rewrite::node(edit, key, xml)));
            }
        }
        let xml = self.new_comments_ex_entries(&seen_held, w15);
        if !xml.is_empty() {
            let last = Rewrite::new(first, Place::Last(part.key(root)), xml);
            rewrites.push((name.to_owned(), last));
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
}

/// The root element of the part `name` and its prefix.
fn root_and_prefix(doc: &Document, name: &str) -> Result<(NodeId, Option<String>), PatchFault> {
    let root = doc.root().map_err(|error| part_fault(name, &error))?;
    let prefix = doc
        .element(root)
        .and_then(|element| element.name.prefix.map(str::to_owned));
    Ok((root, prefix))
}

/// The fault of the part `name` whose change the stage refused.
fn refused(name: &str, refusal: Refusal) -> PatchFault {
    let why = match refusal {
        Refusal::NoSuchPart => NOT_HELD.to_owned(),
        Refusal::Xml(error) => error.to_string(),
        other => other.to_string(),
    };
    PatchFault::Part {
        part: name.to_owned(),
        why,
    }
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

/// The numbers above those of `main`, of `extra` and of each XML part that the relationships of
/// the main document part `source` of `package` name, read with the limits `limits`; a part
/// that does not read holds none.
fn first_numbers(
    package: &Package,
    (source, limits): (&str, &XmlLimits),
    main: &XmlPart,
    extra: Option<&XmlPart>,
) -> NextNumbers {
    let mut numbers = NextNumbers::of_main(main);
    if let Some(extra) = extra {
        numbers = numbers.with_part(extra);
    }
    for name in related_xml_parts(package, source) {
        let parsed = package
            .part(&name)
            .and_then(|bytes| XmlPart::parse(Arc::from(bytes), limits, ns::STRICT_ALIASES).ok());
        if let Some(part) = parsed {
            numbers = numbers.with_part(&part);
        }
    }
    numbers
}

/// The names of the XML parts that the relationships of the part `source` of `package` name.
fn related_xml_parts(package: &Package, source: &str) -> Vec<String> {
    package.relationships(source).map_or_default(|part| {
        part.relationships
            .iter()
            .filter(|rel| !rel.external && is_xml_name(&rel.target))
            .map(|rel| rel.target.clone())
            .collect()
    })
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
