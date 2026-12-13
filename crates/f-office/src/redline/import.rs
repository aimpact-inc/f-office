//! The relationships that the content of the revised document carries into a redline.
//!
//! A redline inserts content copied from the revised document's main part into the original
//! package. That content names relationships of the revised main part by their IDs (`r:id` of a
//! hyperlink, `r:embed` of a picture, `r:id` of a chart), and the original package has no such
//! relationships, or has other ones under the same IDs. Each relationship that the inserted
//! content names comes into the original package: an equal relationship of the original main
//! part when it has one, else a new relationship under a new ID, with a copy of its target part
//! (its content type, its own relationships and their parts) when the target is a part. The
//! inserted content then names the relationship's ID in the original.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use f_office_opc::{
    CONTENT_TYPES_PART, ContentTypes, Package, PartChange, RELATIONSHIPS_NAMESPACE, Relationship,
    relationships_part, write_package,
};
use f_office_xml::{Document as XmlDoc, empty_element, qualified};

use super::markup::{
    PlacedAttribute, fragment_attributes, placed_attributes, with_last_children, with_values,
};
use super::{W_NS, W_STRICT_NS, package_error};
use crate::edit::{EditError, EditFault, EditLimits, Operation, PatchFault, Payload};

/// `WordprocessingDrawing` namespaces (transitional and strict) for `wp:docPr/@id`.
const WP_NAMESPACES: [&str; 2] = [
    "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
    "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing",
];

/// The namespaces of the attributes that name a relationship of their part, transitional and
/// strict (ECMA-376 Part 1, 22.8).
pub(super) const RELATIONSHIP_ATTRIBUTES: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];

/// The start of the ID of a new relationship.
const RELATIONSHIP_ID: &str = "rId";

/// The packages of a redline: the original, which the redline changes, and the revised, from
/// which its inserted content comes, each with the name of its main part.
pub(super) struct Packages<'a> {
    pub(super) original_docx: &'a [u8],
    pub(super) original: &'a Package,
    pub(super) original_main: &'a str,
    pub(super) revised: &'a Package,
    pub(super) revised_main: &'a str,
}

/// Makes the XML payloads of `ops`, copied from the revised main part, name relationships of
/// the original main part, and brings the relationships that they need into the original
/// package. `namespaces` are the namespace declarations in scope where the payloads go, which
/// a payload may use without declaring them. Returns the original package with the new
/// relationships and parts, or `None` when the original package needs none.
///
/// # Errors
///
/// Returns [`EditError`] when a part of either package does not read, or when the original
/// package cannot be written with the new parts.
pub(super) fn relationships(
    packages: &Packages<'_>,
    ops: &mut [Operation],
    namespaces: &[(String, String)],
    limits: &EditLimits,
) -> Result<Option<Vec<u8>>, EditError> {
    let named: Vec<Vec<Named>> = ops
        .iter()
        .map(|op| {
            xml_payload(op)
                .map_or_default(|xml| named_relationships(xml, namespaces, &limits.package.xml))
        })
        .collect();
    if named.iter().all(Vec::is_empty) {
        return Ok(None);
    }
    let revised = &packages
        .revised
        .relationships(packages.revised_main)
        .map_err(package_error)?
        .relationships;
    let mut import = Import::new(packages)?;
    let mut new_ids = HashMap::new();
    for one in named.iter().flatten() {
        if new_ids.contains_key(&one.id) {
            continue;
        }
        if let Some(rel) = revised.iter().find(|rel| rel.id == one.id) {
            new_ids.insert(one.id.clone(), import.main_relationship(rel)?);
        }
    }
    for (op, named) in ops.iter_mut().zip(&named) {
        if let Some(Payload::Value(xml)) = &mut op.payload
            && named
                .iter()
                .any(|one| new_ids.get(&one.id).is_some_and(|new| new != &one.id))
        {
            *xml = renamed(xml, named, &new_ids).ok_or_else(unplaced)?;
        }
    }
    if import.adds_nothing() {
        return Ok(None);
    }
    let changes = import.changes()?;
    let parts: Vec<PartChange<'_>> = changes.iter().map(Change::part).collect();
    write_package(packages.original_docx, &parts, &limits.package)
        .map(Some)
        .map_err(|error| EditError {
            edit: None,
            fault: EditFault::Write(error),
        })
}

/// Reassigns colliding document-wide unique IDs (`w:bookmarkStart`/`w:bookmarkEnd` `w:id`, and
/// `wp:docPr` `id`) inside XML payloads copied from the revised document so redlining never
/// introduces duplicate bookmark or drawing IDs alongside retained deleted content.
///
/// # Errors
///
/// Returns [`EditError`] when a rewritten attribute span cannot be spliced back into its XML.
pub(super) fn rekey_ids(
    original_doc: &XmlDoc,
    ops: &mut [Operation],
    namespaces: &[(String, String)],
    limits: &EditLimits,
) -> Result<(), EditError> {
    let mut bookmarks = IdPool::default();
    let mut drawings = IdPool::default();
    if let Ok(root) = original_doc.root() {
        for attr in placed_attributes(original_doc, root) {
            if is_bookmark_id(&attr) {
                bookmarks.record(&attr.value);
            } else if is_drawing_id(&attr) {
                drawings.record(&attr.value);
            }
        }
    }
    for op in ops.iter_mut() {
        let Some(xml) = xml_payload(op) else {
            continue;
        };
        let attrs = fragment_attributes(xml, namespaces, &limits.package.xml);
        let replacements = collect_id_replacements(&attrs, &mut bookmarks, &mut drawings);
        if !replacements.is_empty()
            && let Some(Payload::Value(slot)) = &mut op.payload
        {
            *slot = with_values(slot, &replacements).ok_or_else(unplaced)?;
        }
    }
    Ok(())
}

/// Tracks document-wide numeric IDs already present in the original document or previously
/// assigned to inserted payloads.
#[derive(Default)]
struct IdPool {
    used: HashSet<String>,
    next: u64,
}

impl IdPool {
    fn record(&mut self, value: &str) {
        self.used.insert(value.to_owned());
        if let Ok(num) = value.parse::<u64>() {
            self.next = self.next.max(num.saturating_add(1));
        }
    }

    fn alloc(&mut self) -> String {
        let mut candidate = self.next.max(1);
        while self.used.contains(&candidate.to_string()) {
            candidate = candidate.saturating_add(1);
        }
        self.next = candidate.saturating_add(1);
        let id = candidate.to_string();
        self.used.insert(id.clone());
        id
    }
}

fn is_w_namespace(ns: Option<&str>) -> bool {
    matches!(ns, Some(W_NS | W_STRICT_NS))
}

fn is_bookmark_id(attr: &PlacedAttribute) -> bool {
    is_w_namespace(attr.element_namespace.as_deref())
        && matches!(attr.element_local.as_str(), "bookmarkStart" | "bookmarkEnd")
        && is_w_namespace(attr.namespace.as_deref())
        && attr.local == "id"
}

fn is_drawing_id(attr: &PlacedAttribute) -> bool {
    attr.element_namespace
        .as_deref()
        .is_some_and(|ns| WP_NAMESPACES.contains(&ns))
        && attr.element_local == "docPr"
        && attr.namespace.is_none()
        && attr.local == "id"
}

fn collect_id_replacements(
    attrs: &[PlacedAttribute],
    bookmarks: &mut IdPool,
    drawings: &mut IdPool,
) -> Vec<(Range<usize>, String)> {
    let mut bookmark_map: HashMap<String, String> = HashMap::new();
    let mut replacements = Vec::new();
    for attr in attrs {
        if is_bookmark_id(attr) {
            let mapped = bookmark_map
                .entry(attr.value.clone())
                .or_insert_with(|| {
                    if bookmarks.used.contains(&attr.value) {
                        bookmarks.alloc()
                    } else {
                        bookmarks.record(&attr.value);
                        attr.value.clone()
                    }
                })
                .clone();
            if mapped != attr.value {
                replacements.push((attr.place.clone(), mapped));
            }
        } else if is_drawing_id(attr) {
            if drawings.used.contains(&attr.value) {
                replacements.push((attr.place.clone(), drawings.alloc()));
            } else {
                drawings.record(&attr.value);
            }
        }
    }
    replacements
}

/// The fault of markup of which its parse gives no place that the redline writes at.
pub(super) fn unplaced() -> EditError {
    EditError {
        edit: None,
        fault: EditFault::Patch(PatchFault::PartNotXml(f_office_xml::Error::NoSuchNode)),
    }
}

/// An attribute of a payload that names a relationship: the place of its value in the payload,
/// and the ID that it names.
struct Named {
    place: Range<usize>,
    id: String,
}

/// The XML of an operation's payload: an element or a paragraph's content, not the text of an
/// operation that narrows its paragraph to a range of text.
fn xml_payload(op: &Operation) -> Option<&str> {
    match &op.payload {
        Some(Payload::Value(xml)) if op.text.is_none() && xml.trim_start().starts_with('<') => {
            Some(xml)
        }
        _ => None,
    }
}

/// The attributes of the XML fragment `xml` that name a relationship; none when the fragment
/// does not read with the declarations `namespaces` within `limits`.
fn named_relationships(
    xml: &str,
    namespaces: &[(String, String)],
    limits: &f_office_xml::Limits,
) -> Vec<Named> {
    fragment_attributes(xml, namespaces, limits)
        .into_iter()
        .filter(|attribute| {
            (attribute.namespace.as_deref()).is_some_and(|ns| RELATIONSHIP_ATTRIBUTES.contains(&ns))
        })
        .map(|attribute| Named {
            place: attribute.place,
            id: attribute.value,
        })
        .collect()
}

/// `xml` with the value of each attribute of `named` replaced by the new ID of the ID that it
/// names; none when a place of `named` is not in `xml`.
fn renamed(xml: &str, named: &[Named], new_ids: &HashMap<String, String>) -> Option<String> {
    let values: Vec<(Range<usize>, String)> = named
        .iter()
        .filter_map(|one| Some((one.place.clone(), new_ids.get(&one.id)?.clone())))
        .collect();
    with_values(xml, &values)
}

/// What the relationships of parts of the revised package add to the original package.
pub(super) struct Import<'a> {
    packages: &'a Packages<'a>,
    /// The relationships of each part of the original package that gains one, by the part's
    /// name.
    relations: BTreeMap<String, Relations>,
    /// The name in the original package of each part of the revised package that the new
    /// relationships name.
    copied: HashMap<String, String>,
    /// The names, in lower case, that a new part may not take: those of the original's parts
    /// and content type overrides, and of the copies.
    taken: HashSet<String>,
    /// The copies, each with its relationships.
    parts: Vec<CopiedPart>,
    /// The new content type defaults: extension and content type.
    defaults: Vec<(String, String)>,
    /// The new content type overrides: part name and content type.
    overrides: Vec<(String, String)>,
    /// The content types of the original package.
    original_types: ContentTypes,
    /// The content types of the revised package.
    revised_types: ContentTypes,
}

/// The relationships of one part of the original package: those that it holds and the new
/// ones.
struct Relations {
    held: Vec<Relationship>,
    /// The IDs of the held relationships and of the new ones.
    ids: HashSet<String>,
    /// The number of the next new ID.
    next_id: u64,
    added: Vec<NewRelationship>,
}

impl Relations {
    fn of(package: &Package, part: &str) -> Result<Self, EditError> {
        let held = (package.relationships(part))
            .map_err(package_error)?
            .relationships
            .clone();
        let ids: HashSet<String> = held.iter().map(|rel| rel.id.clone()).collect();
        let next_id = (ids.iter())
            .filter_map(|id| id.strip_prefix(RELATIONSHIP_ID)?.parse::<u64>().ok())
            .max()
            .map_or(1, |largest| largest.saturating_add(1));
        Ok(Self {
            held,
            ids,
            next_id,
            added: Vec::new(),
        })
    }

    /// An ID that no relationship of the part has.
    fn new_id(&mut self) -> String {
        loop {
            let id = format!("{RELATIONSHIP_ID}{}", self.next_id);
            self.next_id = self.next_id.saturating_add(1);
            if self.ids.insert(id.clone()) {
                return id;
            }
        }
    }
}

/// A new relationship: its ID, type and target, a part name or an external URI.
struct NewRelationship {
    id: String,
    rel_type: String,
    target: String,
    external: bool,
}

/// A copied part: its name in the original package, its bytes and its own relationships.
struct CopiedPart {
    name: String,
    data: Vec<u8>,
    relationships: Vec<NewRelationship>,
}

/// One change of the original package, with its bytes.
pub(super) enum Change {
    Replace(String, Vec<u8>),
    Add(String, Vec<u8>),
}

impl Change {
    pub(super) fn part(&self) -> PartChange<'_> {
        match self {
            Self::Replace(name, data) => PartChange::Replace { name, data },
            Self::Add(name, data) => PartChange::Add { name, data },
        }
    }
}

impl<'a> Import<'a> {
    /// The import into the original package of `packages`, which reads the content types of
    /// both packages.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] when the content types part of either package does not read
    /// within the package's limits.
    pub(super) fn new(packages: &'a Packages<'a>) -> Result<Self, EditError> {
        let types = |package: &Package| {
            (package.content_types())
                .map(Option::unwrap_or_default)
                .map_err(package_error)
        };
        let original_types = types(packages.original)?;
        let revised_types = types(packages.revised)?;
        let taken = (packages.original.part_names())
            .map(str::to_ascii_lowercase)
            .chain(original_types.overridden().map(str::to_owned))
            .collect();
        Ok(Self {
            packages,
            relations: BTreeMap::new(),
            copied: HashMap::new(),
            taken,
            parts: Vec::new(),
            defaults: Vec::new(),
            overrides: Vec::new(),
            original_types,
            revised_types,
        })
    }

    /// Whether the import adds no relationship to the original package.
    pub(super) fn adds_nothing(&self) -> bool {
        self.relations
            .values()
            .all(|relations| relations.added.is_empty())
    }

    /// The relationships of the original package's part `part`.
    fn relations(&mut self, part: &str) -> Result<&mut Relations, EditError> {
        Ok(match self.relations.entry(part.to_owned()) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(new) => new.insert(Relations::of(self.packages.original, part)?),
        })
    }

    /// The ID in the original main part of the revised main part's relationship `rel`.
    fn main_relationship(&mut self, rel: &Relationship) -> Result<String, EditError> {
        self.relationship(self.packages.original_main, rel)
    }

    /// The ID in the original package's part `part` of the relationship `rel` of a part of
    /// the revised package: the ID of an equal relationship of `part`, or of a new one, whose
    /// target part comes into the original package when it is a part.
    pub(super) fn relationship(
        &mut self,
        part: &str,
        rel: &Relationship,
    ) -> Result<String, EditError> {
        let target = if rel.external {
            rel.target.clone()
        } else {
            self.copy(&rel.target)?
        };
        let relations = self.relations(part)?;
        let same = relations.held.iter().find(|held| {
            held.rel_type == rel.rel_type && held.external == rel.external && held.target == target
        });
        if let Some(same) = same {
            return Ok(same.id.clone());
        }
        let id = relations.new_id();
        relations.added.push(NewRelationship {
            id: id.clone(),
            rel_type: rel.rel_type.clone(),
            target,
            external: rel.external,
        });
        Ok(id)
    }

    /// A new part of the original package with the bytes `data` and the content type of the
    /// revised package's part `like`, and a new relationship of the type `rel_type` to it from
    /// the original package's part `source`. Returns the new part's name.
    pub(super) fn add_part(
        &mut self,
        source: &str,
        rel_type: &str,
        like: &str,
        data: Vec<u8>,
    ) -> Result<String, EditError> {
        let name = self.free_name(like);
        self.give_type(like, &name);
        self.parts.push(CopiedPart {
            name: name.clone(),
            data,
            relationships: Vec::new(),
        });
        let relations = self.relations(source)?;
        let id = relations.new_id();
        relations.added.push(NewRelationship {
            id,
            rel_type: rel_type.to_owned(),
            target: name.clone(),
            external: false,
        });
        Ok(name)
    }

    /// The name in the original package of the revised package's part `name`: the original's
    /// part of that name when it holds the same bytes, or a copy, with its content type, its
    /// own relationships and their parts.
    fn copy(&mut self, name: &str) -> Result<String, EditError> {
        if let Some(copied) = self.copied.get(name) {
            return Ok(copied.clone());
        }
        let data = (self.packages.revised.read_part(name))
            .map_err(package_error)?
            .unwrap_or_default();
        let held = self
            .packages
            .original
            .read_part(name)
            .map_err(package_error)?;
        if held.as_deref() == Some(data.as_slice()) {
            self.copied.insert(name.to_owned(), name.to_owned());
            return Ok(name.to_owned());
        }
        let new_name = self.free_name(name);
        self.copied.insert(name.to_owned(), new_name.clone());
        self.give_type(name, &new_name);
        let own = (self.packages.revised.relationships(name))
            .map_err(package_error)?
            .relationships
            .clone();
        let mut relationships = Vec::with_capacity(own.len());
        for rel in &own {
            let target = if rel.external {
                rel.target.clone()
            } else {
                self.copy(&rel.target)?
            };
            relationships.push(NewRelationship {
                id: rel.id.clone(),
                rel_type: rel.rel_type.clone(),
                target,
                external: rel.external,
            });
        }
        self.parts.push(CopiedPart {
            name: new_name.clone(),
            data,
            relationships,
        });
        Ok(new_name)
    }

    /// Gives the new part `name` of [`Import::add_part`] the bytes `data`.
    pub(super) fn fill_part(&mut self, name: &str, data: Vec<u8>) {
        if let Some(part) = self.parts.iter_mut().find(|part| part.name == name) {
            part.data = data;
        }
    }

    /// `name`, or `name` with a number before its extension, that no part of the original
    /// package or copy has.
    fn free_name(&mut self, name: &str) -> String {
        let file_start = name.rfind('/').map_or(0, |slash| slash + 1);
        let (stem, extension) = match name[file_start..].rfind('.') {
            Some(dot) => name.split_at(file_start + dot),
            None => (name, ""),
        };
        let mut candidate = name.to_owned();
        let mut number = 2_u32;
        while self.taken.contains(&candidate.to_ascii_lowercase()) {
            candidate = format!("{stem}{number}{extension}");
            number = number.saturating_add(1);
        }
        self.taken.insert(candidate.to_ascii_lowercase());
        candidate
    }

    /// Gives the copy `new_name` the content type of the revised package's part `name`: by
    /// the default of its extension when the original package has that default, or when the
    /// revised package gives it by a default that the original lacks; else by an override.
    fn give_type(&mut self, name: &str, new_name: &str) {
        let revised = &self.revised_types;
        let by_override = (revised.of_override(name)).map(|content_type| (content_type, false));
        let Some((content_type, by_default)) = by_override.or_else(|| {
            let content_type = revised.of_extension(&extension(name)?)?;
            Some((content_type, true))
        }) else {
            return;
        };
        let content_type = content_type.to_owned();
        let extension = extension(new_name);
        let held = extension.as_ref().and_then(|extension| {
            (self.original_types.of_extension(extension)).or_else(|| {
                (self.defaults.iter())
                    .find(|(added, _)| added == extension)
                    .map(|(_, content_type)| content_type.as_str())
            })
        });
        match (held, extension) {
            (Some(held), _) if held.eq_ignore_ascii_case(&content_type) => {}
            (None, Some(extension)) if by_default => {
                self.defaults.push((extension, content_type));
            }
            _ => self.overrides.push((new_name.to_owned(), content_type)),
        }
    }

    /// The changes of the original package: the relationships of its parts that gain some,
    /// its content types, and the copies with their relationships parts.
    pub(super) fn changes(self) -> Result<Vec<Change>, EditError> {
        let original = self.packages.original;
        let limits = &original.limits().xml;
        let mut changes = Vec::new();
        for (part, relations) in &self.relations {
            if relations.added.is_empty() {
                continue;
            }
            let name = relationships_part(part);
            let entries =
                |prefix: Option<&str>| relationship_elements(prefix, part, &relations.added);
            changes.push(match original.read_part(&name).map_err(package_error)? {
                Some(bytes) => Change::Replace(name, with_entries(&bytes, entries, limits)?),
                None => Change::Add(name, relationships_xml(&entries(None))),
            });
        }
        if !(self.defaults.is_empty() && self.overrides.is_empty())
            && let Some(bytes) = original
                .read_part(CONTENT_TYPES_PART)
                .map_err(package_error)?
        {
            let types = |prefix: Option<&str>| {
                let default = qualified(prefix, "Default");
                let overriding = qualified(prefix, "Override");
                (self.defaults.iter())
                    .map(|(extension, content_type)| {
                        let attributes = [
                            ("Extension", extension.as_str()),
                            ("ContentType", content_type),
                        ];
                        empty_element(&default, &attributes)
                    })
                    .chain(self.overrides.iter().map(|(name, content_type)| {
                        let name = format!("/{name}");
                        let attributes =
                            [("PartName", name.as_str()), ("ContentType", content_type)];
                        empty_element(&overriding, &attributes)
                    }))
                    .collect()
            };
            changes.push(Change::Replace(
                CONTENT_TYPES_PART.to_owned(),
                with_entries(&bytes, types, limits)?,
            ));
        }
        for part in self.parts {
            if !part.relationships.is_empty() {
                let entries = relationship_elements(None, &part.name, &part.relationships);
                changes.push(Change::Add(
                    relationships_part(&part.name),
                    relationships_xml(&entries),
                ));
            }
            changes.push(Change::Add(part.name, part.data));
        }
        Ok(changes)
    }
}

/// The extension of the part `name`, in lower case.
fn extension(name: &str) -> Option<String> {
    let file = name.rsplit('/').next()?;
    let (_, extension) = file.rsplit_once('.')?;
    Some(extension.to_ascii_lowercase())
}

/// The `Relationship` elements of `relationships` of the part `source`, with the prefix `prefix`
/// of the relationships part's root, each part target written relative to the source's folder
/// when it lies in that folder, else from the root.
fn relationship_elements(
    prefix: Option<&str>,
    source: &str,
    relationships: &[NewRelationship],
) -> String {
    let name = qualified(prefix, "Relationship");
    let folder = source.rfind('/').map_or("", |slash| &source[..=slash]);
    (relationships.iter())
        .map(|rel| {
            let target = if rel.external {
                rel.target.clone()
            } else {
                (rel.target.strip_prefix(folder))
                    .map_or_else(|| format!("/{}", rel.target), str::to_owned)
            };
            let mut attributes = vec![
                ("Id", rel.id.as_str()),
                ("Type", rel.rel_type.as_str()),
                ("Target", target.as_str()),
            ];
            if rel.external {
                attributes.push(("TargetMode", "External"));
            }
            empty_element(&name, &attributes)
        })
        .collect()
}

/// A relationships part of the `Relationship` elements `entries`, in its default namespace.
fn relationships_xml(entries: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{RELATIONSHIPS_NAMESPACE}">{entries}</Relationships>"#
    )
    .into_bytes()
}

/// The XML part `bytes` with the entries that `entries` writes for the prefix of its root as
/// the root's last children ([`with_last_children`]).
fn with_entries(
    bytes: &[u8],
    entries: impl FnOnce(Option<&str>) -> String,
    limits: &f_office_xml::Limits,
) -> Result<Vec<u8>, EditError> {
    let part_error = |error| EditError {
        edit: None,
        fault: EditFault::Patch(PatchFault::PartNotXml(error)),
    };
    let xml = std::str::from_utf8(bytes)
        .map_err(|error| part_error(f_office_xml::Error::Syntax(error.to_string())))?;
    let doc = XmlDoc::parse(bytes, limits).map_err(part_error)?;
    let written = with_last_children(&doc, xml, entries).ok_or_else(unplaced)?;
    Ok(written.into_bytes())
}
