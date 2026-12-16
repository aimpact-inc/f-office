//! The parts of a package that edits read and change (**Staged package**): each part that an
//! edit reads, read from the package once and kept clean until an edit changes it, each part
//! that an edit adds, and each part of the package that an edit removes, with what the package
//! needs around them: the content types part and the relationships part of each source part. A
//! read never makes a part changed. The changes come out as owned additions, replacements and
//! removals, in the order of the parts' names, which the package's writer and the public
//! changed parts take. Copies share every part, so that the versions of a source share the
//! parts that neither changed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use f_office_opc::{
    CONTENT_TYPES_NAMESPACE, CONTENT_TYPES_PART, Package, PartChange, RELATIONSHIPS_NAMESPACE,
};
use f_office_xml::{Limits, NodeKey, XmlPart, escaped};

use super::{ChangedPart, Refusal};
use crate::part_names::{first_free, key, source_of_relationships};

/// The start of the type of each relationship that an edit adds (ECMA-376 Part 1, 15).
const RELATIONSHIP_TYPES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

/// The start of the namespaces and the relationship types of the strict conformance
/// (ECMA-376 Part 1, 8.1).
const STRICT: &str = "http://purl.oclc.org/ooxml/";

/// The content type of a relationships part (ECMA-376 Part 2, 9.3).
pub(super) const RELATIONSHIPS_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-package.relationships+xml";

/// The extension of a relationships part (ECMA-376 Part 2, 9.3).
const RELATIONSHIPS_EXTENSION: &str = "rels";

/// A change of one part of a package that edits staged, with the part's own name and bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StagedPartChange {
    /// A part that the package lacked, with its bytes.
    Add { name: String, bytes: Arc<[u8]> },
    /// A part of the package with its new bytes.
    Replace { name: String, bytes: Arc<[u8]> },
    /// A part of the package that edits removed.
    Remove { name: String },
}

/// The changes `changes` as the package's writer takes them, in their order.
pub(crate) fn part_changes(changes: &[StagedPartChange]) -> Vec<PartChange<'_>> {
    changes.iter().map(StagedPartChange::part_change).collect()
}

impl StagedPartChange {
    /// The name of the part, without a leading `/`.
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Add { name, .. } | Self::Replace { name, .. } | Self::Remove { name } => name,
        }
    }

    /// The change as the package's writer takes it.
    pub(crate) fn part_change(&self) -> PartChange<'_> {
        match self {
            Self::Add { name, bytes } => PartChange::Add { name, data: bytes },
            Self::Replace { name, bytes } => PartChange::Replace { name, data: bytes },
            Self::Remove { name } => PartChange::Remove { name },
        }
    }

    /// The part with its new bytes, for an addition or a replacement; none for a removal.
    pub(crate) fn changed_part(&self) -> Option<ChangedPart> {
        let (name, bytes, added) = match self {
            Self::Add { name, bytes } => (name, bytes, true),
            Self::Replace { name, bytes } => (name, bytes, false),
            Self::Remove { .. } => return None,
        };
        Some(ChangedPart {
            name: name.clone(),
            bytes: Arc::clone(bytes),
            added,
        })
    }
}

/// A part that a stage holds.
#[derive(Clone, Debug)]
enum Stored {
    /// An XML part, which edits change as they change the main part.
    Xml(XmlPart),
    /// A part of other bytes, such as a picture, or an XML part that does not read.
    Bytes(Arc<[u8]>),
}

/// Whether edits changed a part that a stage holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// A part of the package as read, which no edit changed.
    Clean,
    /// A part of the package as read, which an edit changed.
    Changed,
    /// A part that an edit added.
    Added,
}

/// One part of a stage with the name that it is written under.
#[derive(Clone, Debug)]
struct Entry {
    name: String,
    part: Stored,
    state: State,
}

impl Entry {
    /// The part's bytes as the stage holds them.
    fn bytes(&self) -> Arc<[u8]> {
        match &self.part {
            Stored::Bytes(bytes) => Arc::clone(bytes),
            Stored::Xml(part) => Arc::from(part.to_bytes()),
        }
    }

    /// The change that the part makes, if any.
    fn change(&self) -> Option<StagedPartChange> {
        let name = self.name.clone();
        match self.state {
            State::Clean => None,
            State::Changed => Some(StagedPartChange::Replace {
                name,
                bytes: self.bytes(),
            }),
            State::Added => Some(StagedPartChange::Add {
                name,
                bytes: self.bytes(),
            }),
        }
    }
}

/// The parts of a package that edits read, changed, added and removed, in one version.
#[derive(Clone, Debug)]
pub(crate) struct StagedPackage {
    limits: Limits,
    /// The parts that the stage holds, by the key of their names ([`key`]).
    parts: Arc<BTreeMap<String, Entry>>,
    /// The keys of the names of every part of the package as read, which a new part's name
    /// must not take.
    package: Arc<BTreeSet<String>>,
    /// The parts of the package as read that edits removed, by the keys of their names.
    removed: Arc<BTreeMap<String, String>>,
    /// The names of the parts that edits changed, added or removed since the last
    /// [`StagedPackage::take_touched`].
    touched: Vec<String>,
    /// The start of the URIs of the package's relationship types, with its closing `/`: of the
    /// transitional or the strict conformance.
    types: String,
}

/// Whether the part `name` is read as XML: a part whose extension is `xml` or `rels`, also the
/// package's own relationships part, whose file name `.rels` is all extension.
fn is_xml(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        extension.eq_ignore_ascii_case("xml")
            || extension.eq_ignore_ascii_case(RELATIONSHIPS_EXTENSION)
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

/// The markup of an empty relationships part.
fn empty_relationships() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{}<Relationships xmlns="{RELATIONSHIPS_NAMESPACE}"></Relationships>"#,
        "\r\n"
    )
}

impl StagedPackage {
    /// A stage of a package of no parts, whose XML parts read within `limits`.
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            limits,
            parts: Arc::new(BTreeMap::new()),
            package: Arc::new(BTreeSet::new()),
            removed: Arc::new(BTreeMap::new()),
            touched: Vec::new(),
            types: RELATIONSHIP_TYPES.to_owned(),
        }
    }

    /// The stage of a package whose parts have the names `names`, which new parts do not take.
    pub(crate) fn with_names<'n>(mut self, names: impl IntoIterator<Item = &'n str>) -> Self {
        self.package = Arc::new(names.into_iter().map(key).collect());
        self
    }

    /// The stage with the relationship types that start with `types`, as the package's own
    /// relationship to its main part names them: of the strict conformance when they start
    /// with its URI.
    pub(crate) fn with_types(mut self, types: &str) -> Self {
        types.clone_into(&mut self.types);
        self
    }

    /// The XML reader limits of the parts of the stage.
    pub(crate) const fn limits(&self) -> &Limits {
        &self.limits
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

    /// Holds the part `name` of the package with its bytes `bytes`, clean: an XML part that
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
                state: State::Clean,
            },
        );
    }

    /// Reads the part `name` from `package` when the stage does not hold it yet and no edit
    /// removed it, clean, and says whether the stage holds it now.
    pub(crate) fn read_from(&mut self, package: &Package, name: &str) -> bool {
        let part = key(name);
        if self.parts.contains_key(&part) {
            return true;
        }
        if self.removed.contains_key(&part) {
            return false;
        }
        match package.read_part(name) {
            Ok(Some(bytes)) => {
                self.read(name, Arc::from(bytes));
                true
            }
            Ok(None) | Err(_) => false,
        }
    }

    /// The XML parts that the stage holds.
    pub(crate) fn xml_parts(&self) -> impl Iterator<Item = &XmlPart> {
        self.parts.values().filter_map(|entry| match &entry.part {
            Stored::Xml(part) => Some(part),
            Stored::Bytes(_) => None,
        })
    }

    /// Whether the package holds the part `name`: a part that the stage holds or added, or a
    /// part of the package as read that no edit removed.
    pub(crate) fn holds(&self, name: &str) -> bool {
        let name = key(name);
        self.parts.contains_key(&name)
            || (self.package.contains(&name) && !self.removed.contains_key(&name))
    }

    /// The bytes of the part `name` as the stage holds it.
    pub(crate) fn bytes(&self, name: &str) -> Option<Arc<[u8]>> {
        self.parts.get(&key(name)).map(Entry::bytes)
    }

    /// The XML part `name`, to read: it stays clean.
    pub(crate) fn xml(&self, name: &str) -> Option<&XmlPart> {
        match &self.parts.get(&key(name))?.part {
            Stored::Xml(part) => Some(part),
            Stored::Bytes(_) => None,
        }
    }

    /// The XML part `name`, to change: the part counts as changed from now on.
    pub(crate) fn xml_mut(&mut self, name: &str) -> Option<&mut XmlPart> {
        let entry = Arc::make_mut(&mut self.parts).get_mut(&key(name))?;
        let Stored::Xml(part) = &mut entry.part else {
            return None;
        };
        if entry.state == State::Clean {
            entry.state = State::Changed;
        }
        if !self.touched.contains(&entry.name) {
            self.touched.push(entry.name.clone());
        }
        Some(part)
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

    /// Adds the part `name`: a part of the package as read, also one that an edit removed
    /// before, comes back as a replacement of it.
    fn add(&mut self, name: &str, part: Stored) {
        let written = name.trim_start_matches('/').to_owned();
        let part_key = key(name);
        let removed = Arc::make_mut(&mut self.removed).remove(&part_key).is_some();
        let held = self
            .parts
            .get(&part_key)
            .is_some_and(|entry| entry.state != State::Added);
        let state = if removed || held || self.package.contains(&part_key) {
            State::Changed
        } else {
            State::Added
        };
        self.touch(&written);
        Arc::make_mut(&mut self.parts).insert(
            part_key,
            Entry {
                name: written,
                part,
                state,
            },
        );
    }

    /// Notes that an edit changed, added or removed the part `name`.
    fn touch(&mut self, name: &str) {
        if !self.touched.iter().any(|touched| touched == name) {
            self.touched.push(name.to_owned());
        }
    }

    /// Removes the part `name` with the relationships part of its own, the internal
    /// relationships to it of every relationships part of the package and of the stage, the
    /// package's own (`_rels/.rels`) among them, and its `Override` in the content types part.
    /// It reads the parts that it changes from `package`.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchPart`] when the package does not hold the part, and
    /// [`Refusal::Xml`] when a part refuses the change.
    pub(crate) fn remove(&mut self, package: &Package, name: &str) -> Result<(), Refusal> {
        if !self.holds(name) || key(name) == key(CONTENT_TYPES_PART) {
            return Err(Refusal::NoSuchPart);
        }
        let own = key(&f_office_opc::relationships_part(
            name.trim_start_matches('/'),
        ));
        let mut sources: BTreeSet<String> = package
            .part_names()
            .filter(|part| key(part) != own && source_of_relationships(part).is_some())
            .map(str::to_owned)
            .collect();
        sources.extend(
            self.parts
                .values()
                .filter(|entry| key(&entry.name) != own)
                .filter(|entry| source_of_relationships(&entry.name).is_some())
                .map(|entry| entry.name.clone()),
        );
        for relationships in sources {
            if self.read_from(package, &relationships) {
                self.remove_relationships_to(&relationships, name)?;
            }
        }
        if self.read_from(package, CONTENT_TYPES_PART) {
            self.remove_override(name)?;
        }
        self.unstage(name);
        if self.holds(&own) {
            self.unstage(&own);
        }
        Ok(())
    }

    /// Takes the part `name` out of the stage: a part of the package as read counts as
    /// removed, and a part that an edit added is gone.
    fn unstage(&mut self, name: &str) {
        let part = key(name);
        let entry = Arc::make_mut(&mut self.parts).remove(&part);
        let added = entry
            .as_ref()
            .is_some_and(|entry| entry.state == State::Added);
        let written = entry.map_or_else(
            || name.trim_start_matches('/').to_owned(),
            |entry| entry.name,
        );
        if !added && self.package.contains(&part) {
            Arc::make_mut(&mut self.removed).insert(part, written.clone());
        }
        self.touch(&written);
    }

    /// Removes from the relationships part `relationships` each internal relationship whose
    /// target is the part `target`.
    fn remove_relationships_to(
        &mut self,
        relationships: &str,
        target: &str,
    ) -> Result<(), Refusal> {
        let Some(source) = source_of_relationships(relationships) else {
            return Ok(());
        };
        let gone: Vec<usize> = self
            .relationship_elements(relationships)
            .into_iter()
            .enumerate()
            .filter(|(_, (_, element))| {
                self.internal_target(relationships, &source, *element)
                    .is_some_and(|resolved| key(&resolved) == key(target))
            })
            .map(|(_, (index, _))| index)
            .collect();
        if gone.is_empty() {
            return Ok(());
        }
        let part = self.xml_mut(relationships).ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        for index in gone.into_iter().rev() {
            part.replace_children(root, index..index + 1, "")?;
        }
        Ok(())
    }

    /// The name of the part that the internal relationship `element` of the relationships part
    /// `relationships` of the part `source` names; none for an external one.
    fn internal_target(
        &self,
        relationships: &str,
        source: &str,
        element: NodeKey,
    ) -> Option<String> {
        let part = self.xml(relationships)?;
        if part.attribute(element, None, "TargetMode") == Some("External") {
            return None;
        }
        let target = part.attribute(element, None, "Target")?;
        Some(f_office_opc::resolve_target(source, target))
    }

    /// The relationship elements of the relationships part `relationships`, each with its
    /// index among the children of the part's root element.
    fn relationship_elements(&self, relationships: &str) -> Vec<(usize, NodeKey)> {
        let Some(part) = self.xml(relationships) else {
            return Vec::new();
        };
        let Ok(root) = part.root_element() else {
            return Vec::new();
        };
        part.children(root)
            .enumerate()
            .filter(|(_, child)| part.is(*child, RELATIONSHIPS_NAMESPACE, "Relationship"))
            .collect()
    }

    /// The change of the relationships part `relationships` without the relationships whose
    /// IDs are among `ids`: an addition when an edit added the part, else a replacement. None
    /// when the stage does not hold the part or the part holds none of them.
    pub(crate) fn without_relationships(
        &self,
        relationships: &str,
        ids: &BTreeSet<&str>,
    ) -> Option<StagedPartChange> {
        let entry = self.parts.get(&key(relationships))?;
        let Stored::Xml(part) = &entry.part else {
            return None;
        };
        let left_out: Vec<usize> = self
            .relationship_elements(relationships)
            .into_iter()
            .filter(|(_, element)| {
                part.attribute(*element, None, "Id")
                    .is_some_and(|id| ids.contains(id))
            })
            .map(|(index, _)| index)
            .collect();
        if left_out.is_empty() {
            return None;
        }
        let root = part.root_element().ok()?;
        let mut written = part.clone();
        for index in left_out.into_iter().rev() {
            // A child of the root of the current version, at an index among its children,
            // which its removal cannot refuse.
            let removed = written.replace_children(root, index..index + 1, "");
            debug_assert!(removed.is_ok());
        }
        let (name, bytes) = (entry.name.clone(), Arc::from(written.to_bytes()));
        Some(match entry.state {
            State::Added => StagedPartChange::Add { name, bytes },
            State::Clean | State::Changed => StagedPartChange::Replace { name, bytes },
        })
    }

    /// The relationship `id` of the part `source`: its type URI, its target (resolved relative
    /// to `source` when internal, or verbatim when external), and whether it is external.
    pub(crate) fn relationship(&self, source: &str, id: &str) -> Option<(String, String, bool)> {
        let relationships = f_office_opc::relationships_part(source);
        let part = self.xml(&relationships)?;
        self.relationship_elements(&relationships)
            .into_iter()
            .find_map(|(_, element)| {
                if part.attribute(element, None, "Id") != Some(id) {
                    return None;
                }
                let kind = part.attribute(element, None, "Type")?.to_owned();
                let external = part.attribute(element, None, "TargetMode") == Some("External");
                let raw_target = part.attribute(element, None, "Target")?;
                let target = if external {
                    raw_target.to_owned()
                } else {
                    f_office_opc::resolve_target(source, raw_target)
                };
                Some((kind, target, external))
            })
    }

    /// Whether a relationship of the part `source` has the ID `id`.
    pub(crate) fn has_relationship(&self, source: &str, id: &str) -> bool {
        let relationships = f_office_opc::relationships_part(source);
        let Some(part) = self.xml(&relationships) else {
            return false;
        };
        self.relationship_elements(&relationships)
            .into_iter()
            .any(|(_, element)| part.attribute(element, None, "Id") == Some(id))
    }

    /// The name of the part that the first internal relationship of the part `source` whose
    /// type ends in `suffix`, such as `/numbering`, names.
    pub(crate) fn part_by_type(&self, source: &str, suffix: &str) -> Option<String> {
        let relationships = f_office_opc::relationships_part(source);
        let part = self.xml(&relationships)?;
        self.relationship_elements(&relationships)
            .into_iter()
            .find_map(|(_, element)| {
                let kind = part.attribute(element, None, "Type")?;
                let external = part.attribute(element, None, "TargetMode") == Some("External");
                (kind.ends_with(suffix) && !external)
                    .then(|| part.attribute(element, None, "Target"))
                    .flatten()
                    .map(|target| f_office_opc::resolve_target(source, target))
            })
    }

    /// Adds a relationship of the part `source` of the type `kind` (the last segment of its
    /// URI, such as `hyperlink`, or a whole URI) to `target`, a part's name, or an outside
    /// address when `external`, and gives its ID: `rId` with the first number above those of
    /// the IDs of that form of the part's relationships. A source whose relationships part the
    /// package lacks gets a new one.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchPart`] when the package holds the source's relationships part
    /// and the stage did not read it, and [`Refusal::Xml`] when the relationships part does
    /// not take the relationship.
    pub(crate) fn add_relationship(
        &mut self,
        source: &str,
        (kind, target): (&str, &str),
        external: bool,
    ) -> Result<String, Refusal> {
        let name = f_office_opc::relationships_part(source);
        self.ensure_relationships(&name)?;
        let id = format!("rId{}", self.next_relationship_number(&name));
        self.write_relationship(source, &id, (kind, target), external)?;
        Ok(id)
    }

    /// Adds an internal relationship of the part `source` with the ID `id`, which no
    /// relationship of the source has, of the type `kind` to the part `target`, as
    /// [`Self::add_relationship`] does.
    ///
    /// # Errors
    ///
    /// As [`Self::add_relationship`].
    pub(crate) fn add_relationship_as(
        &mut self,
        source: &str,
        id: &str,
        (kind, target): (&str, &str),
    ) -> Result<(), Refusal> {
        self.ensure_relationships(&f_office_opc::relationships_part(source))?;
        self.write_relationship(source, id, (kind, target), false)
    }

    /// Adds the relationships part `name` with its content type when the package lacks it.
    fn ensure_relationships(&mut self, name: &str) -> Result<(), Refusal> {
        if !self.holds(name) {
            self.add_xml(name, &empty_relationships())?;
            self.ensure_default(RELATIONSHIPS_EXTENSION, RELATIONSHIPS_CONTENT_TYPE)?;
        }
        Ok(())
    }

    /// Writes the relationship `id` of the part `source`, of the type `kind` to `target`, after
    /// the last relationship of the source's relationships part.
    fn write_relationship(
        &mut self,
        source: &str,
        id: &str,
        (kind, target): (&str, &str),
        external: bool,
    ) -> Result<(), Refusal> {
        let name = f_office_opc::relationships_part(source);
        let types = if kind.contains("://") {
            String::new()
        } else {
            self.types.clone()
        };
        let target = if external {
            target.to_owned()
        } else {
            relative(source, target)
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
                r#"<{element} Id="{}" Type="{types}{kind}" Target="{}"{mode}/>"#,
                escaped(id),
                escaped(&target)
            ),
        )?;
        Ok(())
    }

    /// The first number above those of the IDs `rId<number>` of the relationships part
    /// `relationships`.
    fn next_relationship_number(&self, relationships: &str) -> u64 {
        let Some(part) = self.xml(relationships) else {
            return 1;
        };
        self.relationship_elements(relationships)
            .into_iter()
            .filter_map(|(_, element)| part.attribute(element, None, "Id"))
            .filter_map(|id| id.strip_prefix("rId")?.parse::<u64>().ok())
            .max()
            .map_or(1, |largest| largest.saturating_add(1))
    }

    /// Gives the extension `extension` the content type `content_type` in the content types
    /// part, when no `Default` gives it one.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchPart`] when the stage holds no content types part, and
    /// [`Refusal::Xml`] when the part refuses the change.
    pub(crate) fn ensure_default(
        &mut self,
        extension: &str,
        content_type: &str,
    ) -> Result<(), Refusal> {
        if self
            .content_types_element("Default", "Extension", extension)?
            .is_some()
        {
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
        if self
            .content_types_element("Override", "PartName", &wanted)?
            .is_some()
        {
            return Ok(());
        }
        self.add_content_type(&format!(
            r#"Override PartName="{}" ContentType="{}""#,
            escaped(&wanted),
            escaped(content_type)
        ))
    }

    /// Gives the new part `name` the content type `content_type`: by the `Default` of its
    /// extension, in lower case, when the content types part has none for the extension or one
    /// of that type, else, and for a name without an extension, by an `Override`.
    ///
    /// # Errors
    ///
    /// As [`Self::ensure_default`].
    pub(crate) fn ensure_type(&mut self, name: &str, content_type: &str) -> Result<(), Refusal> {
        let extension = (name.rsplit('/').next())
            .and_then(|file| file.rsplit_once('.'))
            .map_or_else(String::new, |(_, extension)| extension.to_ascii_lowercase());
        if extension.is_empty() {
            return self.ensure_override(name, content_type);
        }
        match self.default_type(&extension)? {
            Some(held) if held.eq_ignore_ascii_case(content_type) => Ok(()),
            Some(_) => self.ensure_override(name, content_type),
            None => self.ensure_default(&extension, content_type),
        }
    }

    /// The content type that the `Default` of the extension `extension` gives, if one does.
    fn default_type(&self, extension: &str) -> Result<Option<String>, Refusal> {
        let index = self.content_types_element("Default", "Extension", extension)?;
        let part = self.xml(CONTENT_TYPES_PART).ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        Ok(index
            .and_then(|index| part.children(root).nth(index))
            .and_then(|element| part.attribute(element, None, "ContentType"))
            .map(str::to_owned))
    }

    /// Removes each `Override` of the content types part that gives the part `name` its
    /// content type.
    fn remove_override(&mut self, name: &str) -> Result<(), Refusal> {
        let wanted = format!("/{}", name.trim_start_matches('/'));
        while let Some(index) = self.content_types_element("Override", "PartName", &wanted)? {
            let part = self
                .xml_mut(CONTENT_TYPES_PART)
                .ok_or(Refusal::NoSuchPart)?;
            let root = part.root_element()?;
            part.replace_children(root, index..index + 1, "")?;
        }
        Ok(())
    }

    /// The index among the root's children of the first element `local` of the content types
    /// part whose attribute `attribute` is `value`, in ASCII letters of either case.
    fn content_types_element(
        &self,
        local: &str,
        attribute: &str,
        value: &str,
    ) -> Result<Option<usize>, Refusal> {
        let part = self.xml(CONTENT_TYPES_PART).ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        Ok(part.children(root).position(|child| {
            part.is(child, CONTENT_TYPES_NAMESPACE, local)
                && part
                    .attribute(child, None, attribute)
                    .is_some_and(|given| given.eq_ignore_ascii_case(value))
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
    /// with the first number from 1 that no part of the package as read or of the stage has.
    pub(crate) fn free_name(&self, folder: &str, stem: &str, extension: &str) -> String {
        let taken = |name: &str| {
            let name = key(name);
            self.parts.contains_key(&name) || self.package.contains(&name)
        };
        let prefix = format!("{folder}/{stem}");
        let count = self.parts.len() + self.package.len();
        first_free((&prefix, &format!(".{extension}")), count, taken).unwrap_or_default()
    }

    /// The names of the parts that edits changed, added or removed since the last call, in
    /// order, which it forgets.
    pub(crate) fn take_touched(&mut self) -> Vec<String> {
        let mut touched = std::mem::take(&mut self.touched);
        touched.sort();
        touched
    }

    /// The changes of the parts that edits changed, added or removed, in the order of the keys
    /// of their names.
    pub(crate) fn changes(&self) -> Vec<StagedPartChange> {
        let mut changes: Vec<(String, StagedPartChange)> = self
            .parts
            .iter()
            .filter_map(|(part, entry)| Some((part.clone(), entry.change()?)))
            .chain(self.removed.iter().map(|(part, name)| {
                (
                    part.clone(),
                    StagedPartChange::Remove { name: name.clone() },
                )
            }))
            .collect();
        changes.sort_by(|(left, _), (right, _)| left.cmp(right));
        changes.into_iter().map(|(_, change)| change).collect()
    }

    /// The bytes of the parts that this version holds and `earlier` does not, such as new
    /// pictures: what the history keeps for this version beside its XML.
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
}
