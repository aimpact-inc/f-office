//! The parts of a document's source beside its main part (**Source parts**): the relationships
//! of the main part, the content types part, and the parts that the edits read and change, such
//! as the numbering, the styles and the pictures. A version of the source keeps its parts as it
//! keeps its main part: a copy costs a few references, and the versions share every part that
//! neither changed, so that an undo makes the parts of an earlier version current again as they
//! were.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use f_office_opc::{CONTENT_TYPES_NAMESPACE, CONTENT_TYPES_PART, RELATIONSHIPS_NAMESPACE};
use f_office_xml::{Limits, NodeKey, XmlPart, escaped};

use super::Refusal;

/// The start of the type of each relationship that an edit adds (ECMA-376 Part 1, 15).
const RELATIONSHIP_TYPES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

/// The start of the namespaces and the relationship types of the strict conformance
/// (ECMA-376 Part 1, 8.1).
const STRICT: &str = "http://purl.oclc.org/ooxml/";

/// The content type of a relationships part (ECMA-376 Part 2, 9.3).
const RELATIONSHIPS_CONTENT_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";

/// A part of a document's source beside its main part.
#[derive(Clone, Debug)]
enum Stored {
    /// An XML part, which edits change as they change the main part.
    Xml(XmlPart),
    /// A part of other bytes, such as a picture.
    Bytes(Arc<[u8]>),
}

/// One part with the name that it is written under.
#[derive(Clone, Debug)]
struct Entry {
    name: String,
    part: Stored,
    /// Whether the package as read held the part.
    read: bool,
    /// Whether an edit changed or added the part.
    changed: bool,
}

/// The parts of a document's source beside its main part, in one version.
#[derive(Clone, Debug)]
pub(crate) struct SourceParts {
    /// The name of the main part, whose relationships and folder the parts are found by.
    main: String,
    limits: Limits,
    /// The parts by the key of their names: the name without a leading `/`, with its ASCII
    /// letters in lower case, as part names compare (ECMA-376 Part 2, 6.2.2.3).
    parts: Arc<BTreeMap<String, Entry>>,
    /// The names of the parts that the edits changed or added since the last
    /// [`SourceParts::take_touched`].
    touched: Vec<String>,
    /// The start of the URIs of the package's relationship types, with its closing `/`: of
    /// the transitional or the strict conformance.
    types: String,
    /// The keys of the names of every part of the package as read, which a new part's name
    /// must not take.
    package: Arc<BTreeSet<String>>,
    /// The IDs of the main part's relationships that an edit stopped naming in one place, such
    /// as the relationship of a removed hyperlink's address. The relationships part keeps them,
    /// and the parts as written leave out each that no attribute of the main part names.
    released: Arc<BTreeSet<String>>,
}

/// A part of a document's source that its edits changed or added, with its new bytes
/// (**Changed part**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChangedPart {
    /// The part's name, without a leading `/`.
    pub name: String,
    /// The part's bytes.
    pub bytes: Arc<[u8]>,
    /// Whether the package as read lacked the part.
    pub added: bool,
}

/// The key of the part name `name`.
fn key(name: &str) -> String {
    name.trim_start_matches('/').to_ascii_lowercase()
}

/// Whether the part `name` is read as XML: a part whose extension is `xml` or `rels`.
fn is_xml(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("xml") || extension.eq_ignore_ascii_case("rels")
        })
}

/// The reference from the part `source` to the part `name` in the same package, relative to
/// the folder of `source` when `name` lies in it.
fn relative(source: &str, name: &str) -> String {
    match source.rsplit_once('/') {
        Some((folder, _)) => name
            .strip_prefix(folder)
            .and_then(|rest| rest.strip_prefix('/'))
            .map_or_else(|| format!("/{name}"), str::to_owned),
        None => name.to_owned(),
    }
}

impl SourceParts {
    /// The parts of the source whose main part is `main`, read within `limits`, before any
    /// part is added.
    pub(crate) fn new(main: &str, limits: Limits) -> Self {
        Self {
            main: main.trim_start_matches('/').to_owned(),
            limits,
            parts: Arc::new(BTreeMap::new()),
            touched: Vec::new(),
            types: RELATIONSHIP_TYPES.to_owned(),
            package: Arc::new(BTreeSet::new()),
            released: Arc::new(BTreeSet::new()),
        }
    }

    /// The name of the main part, without a leading `/`.
    pub(crate) fn main_name(&self) -> &str {
        &self.main
    }

    /// The parts of a package whose parts have the names `names`, which new parts do not take.
    pub(crate) fn with_names<'n>(mut self, names: impl IntoIterator<Item = &'n str>) -> Self {
        self.package = Arc::new(names.into_iter().map(key).collect());
        self
    }

    /// The parts with the relationship types that start with `types`, as the package's own
    /// relationship to its main part names them: of the strict conformance when they start
    /// with its URI.
    pub(crate) fn with_types(mut self, types: &str) -> Self {
        types.clone_into(&mut self.types);
        self
    }

    /// The URI of the namespace `namespace` of the transitional conformance as the package
    /// writes it: the strict one when the package is of the strict conformance.
    pub(crate) fn namespace(&self, namespace: &'static str) -> &'static str {
        if !self.types.starts_with(STRICT) {
            return namespace;
        }
        crate::ns::STRICT_ALIASES
            .iter()
            .find(|(_, transitional)| *transitional == namespace)
            .map_or(namespace, |(strict, _)| strict)
    }

    /// Adds the part `name` as the package holds it, with its bytes `bytes`: an XML part that
    /// does not read is kept as its bytes, which no edit changes.
    pub(crate) fn read(&mut self, name: &str, bytes: Arc<[u8]>) {
        let xml = is_xml(name)
            .then(|| XmlPart::parse(Arc::clone(&bytes), &self.limits, crate::ns::STRICT_ALIASES))
            .and_then(Result::ok);
        let part = xml.map_or(Stored::Bytes(bytes), Stored::Xml);
        Arc::make_mut(&mut self.parts).insert(
            key(name),
            Entry {
                name: name.trim_start_matches('/').to_owned(),
                part,
                read: true,
                changed: false,
            },
        );
    }

    /// The XML parts of the source beside its main part.
    pub(crate) fn xml_parts(&self) -> impl Iterator<Item = &XmlPart> {
        self.parts.values().filter_map(|entry| match &entry.part {
            Stored::Xml(part) => Some(part),
            Stored::Bytes(_) => None,
        })
    }

    /// The current version of the main part's styles part as a document of its own: none when
    /// the source has no styles part or its bytes do not read.
    pub(crate) fn styles(&self) -> Option<f_office_xml::Document> {
        let part = self.xml(&self.part_by_type(crate::ns::REL_STYLES)?)?;
        f_office_xml::Document::parse_with_aliases(
            &part.to_bytes(),
            &self.limits,
            crate::ns::STRICT_ALIASES,
        )
        .ok()
    }

    /// The name of the main part.
    pub(crate) fn main(&self) -> &str {
        &self.main
    }

    /// The XML reader limits used for the parts of this source.
    pub(crate) const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The raw bytes of the part `name`, whether stored as bytes or as an XML part.
    pub(crate) fn bytes(&self, name: &str) -> Option<Arc<[u8]>> {
        match &self.parts.get(&key(name))?.part {
            Stored::Bytes(bytes) => Some(Arc::clone(bytes)),
            Stored::Xml(part) => Some(Arc::from(part.to_bytes())),
        }
    }

    /// Whether the source holds the part `name`: as one of its parts, or as a part of the
    /// package that it did not read.
    pub(crate) fn holds(&self, name: &str) -> bool {
        let name = key(name);
        self.parts.contains_key(&name) || self.package.contains(&name)
    }

    /// The XML part `name`.
    pub(crate) fn xml(&self, name: &str) -> Option<&XmlPart> {
        match &self.parts.get(&key(name))?.part {
            Stored::Xml(part) => Some(part),
            Stored::Bytes(_) => None,
        }
    }

    /// The XML part `name`, to change: the part counts as changed from now on.
    pub(crate) fn xml_mut(&mut self, name: &str) -> Option<&mut XmlPart> {
        let entry = Arc::make_mut(&mut self.parts).get_mut(&key(name))?;
        entry.changed = true;
        if !self.touched.contains(&entry.name) {
            self.touched.push(entry.name.clone());
        }
        match &mut entry.part {
            Stored::Xml(part) => Some(part),
            Stored::Bytes(_) => None,
        }
    }

    /// Adds the new XML part `name` with the markup `xml`, and gives it to change.
    ///
    /// # Errors
    ///
    /// Returns the error of the XML reader for markup that does not read.
    pub(crate) fn add_xml(&mut self, name: &str, xml: &str) -> Result<&mut XmlPart, Refusal> {
        let bytes: Arc<[u8]> = Arc::from(xml.as_bytes());
        let part = XmlPart::parse(bytes, &self.limits, crate::ns::STRICT_ALIASES)?;
        self.add(name, Stored::Xml(part));
        self.xml_mut(name).ok_or(Refusal::NoSuchPart)
    }

    /// Adds the new part `name` of the bytes `bytes`.
    pub(crate) fn add_bytes(&mut self, name: &str, bytes: Arc<[u8]>) {
        self.add(name, Stored::Bytes(bytes));
    }

    fn add(&mut self, name: &str, part: Stored) {
        let written = name.trim_start_matches('/').to_owned();
        if !self.touched.contains(&written) {
            self.touched.push(written);
        }
        Arc::make_mut(&mut self.parts).insert(
            key(name),
            Entry {
                name: name.trim_start_matches('/').to_owned(),
                part,
                read: false,
                changed: true,
            },
        );
    }

    /// The names of the parts that the edits changed or added since the last call, in order,
    /// which it forgets.
    pub(crate) fn take_touched(&mut self) -> Vec<String> {
        let mut touched = std::mem::take(&mut self.touched);
        touched.sort();
        touched
    }

    /// The parts that the edits changed or added, with their bytes, in the order of their
    /// names.
    pub(crate) fn changed(&self) -> Vec<ChangedPart> {
        self.parts
            .values()
            .filter(|entry| entry.changed)
            .map(|entry| ChangedPart {
                name: entry.name.clone(),
                bytes: match &entry.part {
                    Stored::Xml(part) => Arc::from(part.to_bytes()),
                    Stored::Bytes(bytes) => Arc::clone(bytes),
                },
                added: !entry.read,
            })
            .collect()
    }

    /// The bytes of the parts of other bytes than XML that this version adds and `earlier` does
    /// not hold, such as new pictures: what the history keeps for this version beside its XML.
    pub(crate) fn added_bytes(&self, earlier: &Self) -> usize {
        self.parts
            .iter()
            .filter(|(name, _)| !earlier.parts.contains_key(*name))
            .map(|(_, entry)| match &entry.part {
                Stored::Bytes(bytes) => bytes.len(),
                Stored::Xml(part) => part.original_bytes().len(),
            })
            .sum()
    }

    /// The name of the relationships part of the main part.
    pub(crate) fn relationships_name(&self) -> String {
        f_office_opc::relationships_part(&self.main)
    }

    /// The relationship elements of the main part's relationships part.
    fn relationship_elements(&self) -> Vec<NodeKey> {
        let Some(part) = self.xml(&self.relationships_name()) else {
            return Vec::new();
        };
        let Ok(root) = part.root_element() else {
            return Vec::new();
        };
        part.children(root)
            .filter(|child| part.is(*child, RELATIONSHIPS_NAMESPACE, "Relationship"))
            .collect()
    }

    /// The relationship `id` of the main part: its type URI, its target (resolved relative to
    /// the main part when internal, or verbatim when external), and whether it is external.
    pub(crate) fn relationship(&self, id: &str) -> Option<(String, String, bool)> {
        let part = self.xml(&self.relationships_name())?;
        self.relationship_elements()
            .into_iter()
            .find_map(|element| {
                if part.attribute(element, None, "Id") != Some(id) {
                    return None;
                }
                let kind = part.attribute(element, None, "Type")?.to_owned();
                let external = part.attribute(element, None, "TargetMode") == Some("External");
                let raw_target = part.attribute(element, None, "Target")?;
                let target = if external {
                    raw_target.to_owned()
                } else {
                    f_office_opc::resolve_target(&self.main, raw_target)
                };
                Some((kind, target, external))
            })
    }

    /// The name of the numbering part, which the main part's first numbering relationship
    /// names.
    pub(crate) fn numbering_name(&self) -> Option<String> {
        self.part_by_type(crate::ns::REL_NUMBERING)
    }

    /// The name of the part that the first relationship of the main part whose type ends in
    /// `suffix` names, such as `/numbering`.
    pub(crate) fn part_by_type(&self, suffix: &str) -> Option<String> {
        let part = self.xml(&self.relationships_name())?;
        self.relationship_elements()
            .into_iter()
            .find_map(|element| {
                let kind = part.attribute(element, None, "Type")?;
                let external = part.attribute(element, None, "TargetMode") == Some("External");
                (kind.ends_with(suffix) && !external)
                    .then(|| part.attribute(element, None, "Target"))
                    .flatten()
                    .map(|target| f_office_opc::resolve_target(&self.main, target))
            })
    }

    /// Adds a relationship of the main part of the type `kind` (the last segment of its URI,
    /// such as `hyperlink`) to `target`, a part's name, or an outside address when `external`,
    /// and gives its ID: `rId` with the first number above those of the IDs of that form.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::Xml`] when the relationships part does not take the relationship.
    pub(crate) fn add_relationship(
        &mut self,
        kind: &str,
        target: &str,
        external: bool,
    ) -> Result<String, Refusal> {
        let name = self.relationships_name();
        if !self.holds(&name) {
            self.add_xml(
                &name,
                &format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<Relationships xmlns="{RELATIONSHIPS_NAMESPACE}"></Relationships>"#,
                    "\r\n"
                ),
            )?;
            self.ensure_default("rels", RELATIONSHIPS_CONTENT_TYPE)?;
        }
        let number = self.next_relationship_number();
        let id = format!("rId{number}");
        let types = self.types.clone();
        let target = if external {
            target.to_owned()
        } else {
            relative(&self.main, target)
        };
        let mode = if external {
            r#" TargetMode="External""#
        } else {
            ""
        };
        let part = self.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        let element = part
            .qualified_name(root, RELATIONSHIPS_NAMESPACE, "Relationship")
            .ok_or_else(|| {
                Refusal::Xml(f_office_xml::Error::UnboundNamespace(
                    RELATIONSHIPS_NAMESPACE.to_owned(),
                ))
            })?;
        let count = part.child_count(root);
        part.replace_children(
            root,
            count..count,
            &format!(
                r#"<{element} Id="{id}" Type="{types}{kind}" Target="{}"{mode}/>"#,
                escaped(&target)
            ),
        )?;
        Ok(id)
    }

    /// The first number above those of the IDs `rId<number>` of the main part's relationships.
    fn next_relationship_number(&self) -> u64 {
        let Some(part) = self.xml(&self.relationships_name()) else {
            return 1;
        };
        self.relationship_elements()
            .into_iter()
            .filter_map(|element| part.attribute(element, None, "Id"))
            .filter_map(|id| id.strip_prefix("rId")?.parse::<u64>().ok())
            .max()
            .map_or(1, |largest| largest.saturating_add(1))
    }

    /// Records that an edit stopped naming the relationship `id` of the main part in one place.
    /// The relationships part keeps it, so that no new relationship takes its ID, and the
    /// parts as written leave it out when no attribute of the main part names it
    /// ([`Self::written`]).
    pub(crate) fn release_relationship(&mut self, id: &str) {
        Arc::make_mut(&mut self.released).insert(id.to_owned());
    }

    /// The parts that the edits changed or added, as [`Self::changed`] gives them, but the
    /// relationships part without each released relationship whose ID is not among `named`,
    /// which gives the IDs that the attributes of the main part name and is called only when
    /// an edit released one.
    pub(crate) fn written(&self, named: impl FnOnce() -> BTreeSet<String>) -> Vec<ChangedPart> {
        let mut parts = self.changed();
        if self.released.is_empty() {
            return parts;
        }
        let named = named();
        let unused: BTreeSet<&str> = self
            .released
            .iter()
            .filter(|id| !named.contains(*id))
            .map(String::as_str)
            .collect();
        let Some(relationships) = self.relationships_without(&unused) else {
            return parts;
        };
        parts.retain(|part| key(&part.name) != key(&relationships.name));
        let at = parts.partition_point(|part| key(&part.name) < key(&relationships.name));
        parts.insert(at, relationships);
        parts
    }

    /// The relationships part of the main part without the relationships whose IDs are among
    /// `ids`; none when it holds none of them.
    fn relationships_without(&self, ids: &BTreeSet<&str>) -> Option<ChangedPart> {
        let name = self.relationships_name();
        let entry = self.parts.get(&key(&name))?;
        let Stored::Xml(part) = &entry.part else {
            return None;
        };
        let root = part.root_element().ok()?;
        let left_out: Vec<usize> = part
            .children(root)
            .enumerate()
            .filter(|(_, child)| {
                part.is(*child, RELATIONSHIPS_NAMESPACE, "Relationship")
                    && part
                        .attribute(*child, None, "Id")
                        .is_some_and(|id| ids.contains(id))
            })
            .map(|(index, _)| index)
            .collect();
        if left_out.is_empty() {
            return None;
        }
        let mut written = part.clone();
        for index in left_out.into_iter().rev() {
            // A child of the root of the current version, at an index among its children,
            // which its removal cannot refuse.
            let removed = written.replace_children(root, index..index + 1, "");
            debug_assert!(removed.is_ok());
        }
        Some(ChangedPart {
            name: entry.name.clone(),
            bytes: Arc::from(written.to_bytes()),
            added: !entry.read,
        })
    }

    /// Gives the extension `extension` the content type `content_type` in the content types
    /// part, when no `Default` gives it one.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchPart`] when the source holds no content types part, and
    /// [`Refusal::Xml`] when the part refuses the change.
    pub(crate) fn ensure_default(
        &mut self,
        extension: &str,
        content_type: &str,
    ) -> Result<(), Refusal> {
        let has = self.content_types_have("Default", "Extension", extension, |given, wanted| {
            given.eq_ignore_ascii_case(wanted)
        })?;
        if has {
            return Ok(());
        }
        self.add_content_type(&format!(
            r#"Default Extension="{}" ContentType="{}""#,
            escaped(extension),
            escaped(content_type)
        ))
    }

    /// Gives the part `name` the content type `content_type` by an `Override` of the content
    /// types part, when none gives it one.
    ///
    /// # Errors
    ///
    /// As [`Self::ensure_default`].
    pub(crate) fn ensure_override(
        &mut self,
        name: &str,
        content_type: &str,
    ) -> Result<(), Refusal> {
        let wanted = format!("/{}", name.trim_start_matches('/'));
        let has = self.content_types_have("Override", "PartName", &wanted, |given, wanted| {
            given.eq_ignore_ascii_case(wanted)
        })?;
        if has {
            return Ok(());
        }
        self.add_content_type(&format!(
            r#"Override PartName="{}" ContentType="{}""#,
            escaped(&wanted),
            escaped(content_type)
        ))
    }

    /// Whether an element `local` of the content types part has the attribute `attribute`
    /// that `matches` the value `value`.
    fn content_types_have(
        &self,
        local: &str,
        attribute: &str,
        value: &str,
        matches: impl Fn(&str, &str) -> bool,
    ) -> Result<bool, Refusal> {
        let part = self.xml(CONTENT_TYPES_PART).ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        Ok(part.children(root).any(|child| {
            part.is(child, CONTENT_TYPES_NAMESPACE, local)
                && part
                    .attribute(child, None, attribute)
                    .is_some_and(|given| matches(given, value))
        }))
    }

    /// Adds the element whose start tag, without its `<` and its name's prefix, is `tag` to the
    /// content types part, after its last element.
    fn add_content_type(&mut self, tag: &str) -> Result<(), Refusal> {
        let part = self
            .xml_mut(CONTENT_TYPES_PART)
            .ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        let (local, rest) = tag.split_once(' ').unwrap_or((tag, ""));
        let element = part
            .qualified_name(root, CONTENT_TYPES_NAMESPACE, local)
            .ok_or_else(|| {
                Refusal::Xml(f_office_xml::Error::UnboundNamespace(
                    CONTENT_TYPES_NAMESPACE.to_owned(),
                ))
            })?;
        let count = part.child_count(root);
        part.replace_children(root, count..count, &format!("<{element} {rest}/>"))?;
        Ok(())
    }

    /// A free name for a new part in the folder `folder` of the form `<stem><number>.<extension>`,
    /// with the first number from 1 that no part of the source has.
    pub(crate) fn free_name(&self, folder: &str, stem: &str, extension: &str) -> String {
        let taken = self.parts.len() + self.package.len();
        (1..=taken + 1)
            .map(|number| format!("{folder}/{stem}{number}.{extension}"))
            .find(|name| !self.holds(name))
            .unwrap_or_default()
    }
}
