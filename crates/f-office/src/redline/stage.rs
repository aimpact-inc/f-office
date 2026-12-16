//! The parts of a package that one pass of the redline edits and adds, written into the package
//! at once: each XML part that the pass edits as an editable XML part, read from the package
//! once, and each new part as its bytes, in the order in which the pass adds them.

use std::borrow::Cow;
use std::sync::Arc;

use f_office_opc::{Package, PartChange, write_package};
use f_office_xml::XmlPart;

use super::{package_error, part_error};
use crate::edit::{EditError, EditFault};

/// A part of a stage.
enum Staged {
    /// A part of the package, as the pass edits it.
    Edited(XmlPart),
    /// A new part, with its bytes.
    Added(Vec<u8>),
}

/// The parts of the package `docx`, read as `package`, that one pass of the redline edits and
/// adds.
pub(super) struct Stage<'p> {
    docx: &'p [u8],
    package: &'p Package,
    /// The staged parts by name, in the order in which the pass staged them.
    parts: Vec<(String, Staged)>,
}

impl<'p> Stage<'p> {
    pub(super) const fn new(docx: &'p [u8], package: &'p Package) -> Self {
        Self {
            docx,
            package,
            parts: Vec::new(),
        }
    }

    /// The XML part `name` as the pass edits it: read from the package the first time, each
    /// namespace URI of an alias pair of `aliases` read as its pair; `None` when the package has
    /// no part of that name.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] when the part does not read from the package, or does not read as
    /// XML within the package's limits.
    pub(super) fn xml(
        &mut self,
        name: &str,
        aliases: &[(&str, &str)],
    ) -> Result<Option<&mut XmlPart>, EditError> {
        if !self.parts.iter().any(|(staged, _)| staged == name) {
            let Some(bytes) = self.package.read_part(name).map_err(package_error)? else {
                return Ok(None);
            };
            let part = XmlPart::parse(Arc::from(bytes), &self.package.limits().xml, aliases)
                .map_err(part_error)?;
            self.parts.push((name.to_owned(), Staged::Edited(part)));
        }
        Ok((self.parts.iter_mut())
            .find(|(staged, _)| staged == name)
            .and_then(|(_, staged)| match staged {
                Staged::Edited(part) => Some(part),
                Staged::Added(_) => None,
            }))
    }

    /// Stages `part` as the version of the package's part `name` that the pass writes.
    pub(super) fn edited(&mut self, name: &str, part: XmlPart) {
        self.put(name, Staged::Edited(part));
    }

    /// Stages the new part `name` with the bytes `data`.
    pub(super) fn add(&mut self, name: &str, data: Vec<u8>) {
        self.put(name, Staged::Added(data));
    }

    fn put(&mut self, name: &str, staged: Staged) {
        match self.parts.iter_mut().find(|(held, _)| held == name) {
            Some((_, held)) => *held = staged,
            None => self.parts.push((name.to_owned(), staged)),
        }
    }

    /// The package with the staged parts: each edited part whose bytes changed in place of the
    /// package's part, and each new part after the package's parts, in the order staged; `None`
    /// when no part changes.
    ///
    /// # Errors
    ///
    /// Returns [`EditError`] when the package cannot be written with the parts within its
    /// limits.
    pub(super) fn written(&self) -> Result<Option<Vec<u8>>, EditError> {
        let parts: Vec<(&str, Cow<'_, [u8]>, bool)> = (self.parts.iter())
            .filter_map(|(name, staged)| match staged {
                Staged::Edited(part) => {
                    let bytes = part.to_bytes();
                    let changed = bytes.as_slice() != part.original_bytes();
                    changed.then_some((name.as_str(), Cow::Owned(bytes), false))
                }
                Staged::Added(data) => Some((name.as_str(), Cow::Borrowed(data.as_slice()), true)),
            })
            .collect();
        if parts.is_empty() {
            return Ok(None);
        }
        let changes: Vec<PartChange<'_>> = (parts.iter())
            .map(|(name, data, added)| {
                if *added {
                    PartChange::Add { name, data }
                } else {
                    PartChange::Replace { name, data }
                }
            })
            .collect();
        write_package(self.docx, &changes, self.package.limits())
            .map(Some)
            .map_err(|error| EditError {
                edit: None,
                fault: EditFault::Write(error),
            })
    }
}
