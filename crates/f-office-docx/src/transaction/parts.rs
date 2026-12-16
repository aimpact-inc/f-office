//! The parts of a document's source beside its main part (**Source parts**): the relationships
//! of the main part, the content types part, and the parts that the edits read and change, such
//! as the numbering, the styles and the pictures. They are the main part's view of the staged
//! package that holds them ([`StagedPackage`]). A version of the source keeps its parts as it
//! keeps its main part: a copy costs a few references, and the versions share every part that
//! neither changed, so that an undo makes the parts of an earlier version current again as they
//! were.

use std::collections::BTreeSet;
use std::sync::Arc;

use f_office_opc::Package;
use f_office_xml::{Limits, XmlPart};

use super::Refusal;
use super::staged::{StagedPackage, StagedPartChange};
use crate::part_names::key;

/// The parts of a document's source beside its main part, in one version.
#[derive(Clone, Debug)]
pub(crate) struct SourceParts {
    /// The name of the main part, whose relationships and folder the parts are found by.
    main: String,
    /// The parts that the edits read, changed, added and removed.
    staged: StagedPackage,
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

impl SourceParts {
    /// The parts of the source whose main part is `main`, read within `limits`, before any
    /// part is added.
    pub(crate) fn new(main: &str, limits: Limits) -> Self {
        Self {
            main: main.trim_start_matches('/').to_owned(),
            staged: StagedPackage::new(limits),
            released: Arc::new(BTreeSet::new()),
        }
    }

    /// The parts of a package whose parts have the names `names`, which new parts do not take.
    pub(crate) fn with_names<'n>(mut self, names: impl IntoIterator<Item = &'n str>) -> Self {
        self.staged = self.staged.with_names(names);
        self
    }

    /// The parts with the relationship types that start with `types`, as the package's own
    /// relationship to its main part names them: of the strict conformance when they start
    /// with its URI.
    pub(crate) fn with_types(mut self, types: &str) -> Self {
        self.staged = self.staged.with_types(types);
        self
    }

    /// The URI of the namespace `namespace` of the transitional conformance as the package
    /// writes it: the strict one when the package is of the strict conformance.
    pub(crate) fn namespace(&self, namespace: &'static str) -> &'static str {
        self.staged.namespace(namespace)
    }

    /// Reads the part `name` from `package`, clean, when the parts do not hold it yet.
    pub(crate) fn read_from(&mut self, package: &Package, name: &str) {
        self.staged.read_from(package, name);
    }

    /// The XML parts of the source beside its main part.
    pub(crate) fn xml_parts(&self) -> impl Iterator<Item = &XmlPart> {
        self.staged.xml_parts()
    }

    /// The current version of the main part's styles part as a document of its own: none when
    /// the source has no styles part or its bytes do not read.
    pub(crate) fn styles(&self) -> Option<f_office_xml::Document> {
        let part = self.xml(&self.part_by_type(crate::ns::REL_STYLES)?)?;
        f_office_xml::Document::parse_with_aliases(
            &part.to_bytes(),
            self.limits(),
            crate::ns::STRICT_ALIASES,
        )
        .ok()
    }

    /// The name of the main part, without a leading `/`.
    pub(crate) fn main(&self) -> &str {
        &self.main
    }

    /// The XML reader limits used for the parts of this source.
    pub(crate) const fn limits(&self) -> &Limits {
        self.staged.limits()
    }

    /// The raw bytes of the part `name`, whether stored as bytes or as an XML part.
    pub(crate) fn bytes(&self, name: &str) -> Option<Arc<[u8]>> {
        self.staged.bytes(name)
    }

    /// Whether the source holds the part `name`: as one of its parts, or as a part of the
    /// package that it did not read.
    pub(crate) fn holds(&self, name: &str) -> bool {
        self.staged.holds(name)
    }

    /// The XML part `name`, to read: it stays clean.
    pub(crate) fn xml(&self, name: &str) -> Option<&XmlPart> {
        self.staged.xml(name)
    }

    /// The XML part `name`, to change: the part counts as changed from now on.
    pub(crate) fn xml_mut(&mut self, name: &str) -> Option<&mut XmlPart> {
        self.staged.xml_mut(name)
    }

    /// Adds the new XML part `name` with the markup `xml`, and gives it to change.
    ///
    /// # Errors
    ///
    /// Returns the error of the XML reader for markup that does not read.
    pub(crate) fn add_xml(&mut self, name: &str, xml: &str) -> Result<&mut XmlPart, Refusal> {
        self.staged.add_xml(name, xml)
    }

    /// Adds the new part `name` of the bytes `bytes`.
    pub(crate) fn add_bytes(&mut self, name: &str, bytes: Arc<[u8]>) {
        self.staged.add_bytes(name, bytes);
    }

    /// The names of the parts that the edits changed or added since the last call, in order,
    /// which it forgets.
    pub(crate) fn take_touched(&mut self) -> Vec<String> {
        self.staged.take_touched()
    }

    /// The parts that the edits changed or added, with their bytes, in the order of their
    /// names.
    pub(crate) fn changed(&self) -> Vec<ChangedPart> {
        self.staged
            .changes()
            .iter()
            .filter_map(StagedPartChange::changed_part)
            .collect()
    }

    /// The bytes of the parts that this version adds and `earlier` does not hold, such as new
    /// pictures: what the history keeps for this version beside its XML.
    pub(crate) fn added_bytes(&self, earlier: &Self) -> usize {
        self.staged.added_bytes(&earlier.staged)
    }

    /// The name of the relationships part of the main part.
    pub(crate) fn relationships_name(&self) -> String {
        f_office_opc::relationships_part(&self.main)
    }

    /// The relationship `id` of the main part: its type URI, its target (resolved relative to
    /// the main part when internal, or verbatim when external), and whether it is external.
    pub(crate) fn relationship(&self, id: &str) -> Option<(String, String, bool)> {
        self.staged.relationship(&self.main, id)
    }

    /// The name of the numbering part, which the main part's first numbering relationship
    /// names.
    pub(crate) fn numbering_name(&self) -> Option<String> {
        self.part_by_type(crate::ns::REL_NUMBERING)
    }

    /// The name of the part that the first relationship of the main part whose type ends in
    /// `suffix` names, such as `/numbering`.
    pub(crate) fn part_by_type(&self, suffix: &str) -> Option<String> {
        self.staged.part_by_type(&self.main, suffix)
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
        self.staged
            .add_relationship(&self.main, (kind, target), external)
    }

    /// Records that an edit stopped naming the relationship `id` of the main part in one place.
    /// The relationships part keeps it, so that no new relationship takes its ID, and the
    /// parts as written leave it out when no attribute of the main part names it
    /// ([`Self::written`]).
    pub(crate) fn release_relationship(&mut self, id: &str) {
        Arc::make_mut(&mut self.released).insert(id.to_owned());
    }

    /// The changes of the parts that the edits changed, added or removed, but the main part's
    /// relationships part without each released relationship whose ID is not among `named`,
    /// which gives the IDs that the attributes of the main part name and is called only when
    /// an edit released one.
    pub(crate) fn written(
        &self,
        named: impl FnOnce() -> BTreeSet<String>,
    ) -> Vec<StagedPartChange> {
        let mut changes = self.staged.changes();
        if self.released.is_empty() {
            return changes;
        }
        let named = named();
        let unused: BTreeSet<&str> = self
            .released
            .iter()
            .filter(|id| !named.contains(*id))
            .map(String::as_str)
            .collect();
        let Some(relationships) = self
            .staged
            .without_relationships(&self.relationships_name(), &unused)
        else {
            return changes;
        };
        let written = key(relationships.name());
        changes.retain(|change| key(change.name()) != written);
        let at = changes.partition_point(|change| key(change.name()) < written);
        changes.insert(at, relationships);
        changes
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
        self.staged.ensure_default(extension, content_type)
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
        self.staged.ensure_override(name, content_type)
    }

    /// A free name for a new part in the folder `folder` of the form `<stem><number>.<extension>`,
    /// with the first number from 1 that no part of the source has.
    pub(crate) fn free_name(&self, folder: &str, stem: &str, extension: &str) -> String {
        self.staged.free_name(folder, stem, extension)
    }
}
