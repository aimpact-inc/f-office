//! The parts beside the main part that a step of the source changed or added, such as a new
//! picture, a hyperlink's relationship or the styles: the engine reads its package again with
//! them. A step that adds pictures or changes only the main part's relationships or the content
//! types keeps the store of the pictures, so that the pictures that both versions show stay
//! equal; a step that changes a picture that the engine read, or another part, such as the
//! styles, the numbering, the theme, the settings or a header, reads the whole document again
//! and lays it out again.

use std::collections::HashMap;
use std::sync::Arc;

use f_office_fonts::FontDb;
use f_office_opc::{Package, relationships_part};

use super::states::ReadingStates;
use crate::editable_layout::{
    DocFeatureFlags, EditableLayoutEngine, IncrementalEditUpdate, compute_buffer_fills,
    read_rel_target_lens,
};
use crate::image_loader::PackageImageLoader;
use crate::layout::ReflowReason;
use crate::{ArtPictures, Error, ParsedDocx};

/// The parts beside the main part of the current version of the source, after one of its
/// steps.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PartsChange<'a> {
    /// Each part that the current version changed or added against the package that the engine
    /// opened, by its name, with its bytes.
    pub(crate) parts: &'a [(&'a str, &'a [u8])],
    /// The names of the parts that the step changed or added.
    pub(crate) changed: &'a [&'a str],
}

/// What a change of the parts beside the main part asks the engine to read again.
pub(super) enum PartsRead {
    /// No part beside the main part changed.
    Same,
    /// Pictures, the main part's relationships or the content types changed.
    Pictures(Pictures),
    /// Another part changed: the whole document, read again.
    Whole(Box<Reparsed>),
}

/// The package of a version, with the loader of its pictures and the lengths of the targets
/// of the main part's relationships.
pub(super) struct Pictures {
    package: Package,
    loader: Arc<PackageImageLoader>,
    lens: HashMap<String, usize>,
}

/// The whole document of a version, read again from its package.
pub(super) struct Reparsed {
    package: Package,
    parsed: ParsedDocx,
    lens: HashMap<String, usize>,
    fills: Vec<usize>,
    owners: Option<Vec<f_office_xml::NodeKey>>,
    states: Option<ReadingStates>,
}

impl EditableLayoutEngine {
    /// Reads the package of the current version again with the parts of `change`, and changes
    /// nothing.
    pub(super) fn read_parts(&self, change: &PartsChange<'_>) -> Result<PartsRead, Error> {
        if change.changed.is_empty() {
            return Ok(PartsRead::Same);
        }
        let package = self
            .opened
            .with_parts(change.parts.iter().copied())
            .map_err(Error::Package)?;
        let alone = change
            .changed
            .iter()
            .all(|name| self.reads_alone(&package, name));
        if !alone {
            return Ok(PartsRead::Whole(Box::new(self.reparse(&package)?)));
        }
        let loader = self.parsed.image_loader.with_package(&package);
        let lens = read_rel_target_lens(&package, &self.parsed.main)?;
        Ok(PartsRead::Pictures(Pictures {
            package,
            loader,
            lens,
        }))
    }

    /// Whether the part `name`, which a step changed, is read again with the blocks that show
    /// it: a picture of the main part in `package` or in the engine's package that the engine
    /// did not read, the main part's relationships, or the content types.
    fn reads_alone(&self, package: &Package, name: &str) -> bool {
        let name = name.trim_start_matches('/');
        if self.parsed.image_loader.holds(name) {
            return false;
        }
        let main = &self.parsed.main;
        let picture = |package: &Package| {
            package.relationships(main).is_ok_and(|read| {
                read.relationships.iter().any(|relationship| {
                    relationship.rel_type.ends_with("/image")
                        && relationship.target.eq_ignore_ascii_case(name)
                })
            })
        };
        name.eq_ignore_ascii_case(&relationships_part(main))
            || name.eq_ignore_ascii_case("[Content_Types].xml")
            || picture(package)
            || picture(&self.package)
    }

    /// The whole document of the current version, read again from `package` with the source's
    /// main part, with where its blocks come from in the source.
    fn reparse(&self, package: &Package) -> Result<Reparsed, Error> {
        let main = self.projection.source.main().to_bytes();
        let package = package
            .with_parts([(self.parsed.main.as_str(), main.as_slice())])
            .map_err(Error::Package)?;
        let mut parsed = ParsedDocx::parse(&package, &self.options, &self.profile)?;
        let lens = read_rel_target_lens(&package, &parsed.main)?;
        let fills = compute_buffer_fills(&mut parsed.body.blocks, parsed.reader, &lens);
        let (owners, states) = self.projection.windows_of(&parsed);
        Ok(Reparsed {
            package,
            parsed,
            lens,
            fills,
            owners,
            states,
        })
    }

    /// Puts the package `pictures` in place, and gives back the one that it replaced.
    pub(super) fn swap_pictures(&mut self, pictures: Pictures) -> Pictures {
        Pictures {
            package: std::mem::replace(&mut self.package, pictures.package),
            loader: std::mem::replace(&mut self.parsed.image_loader, pictures.loader),
            lens: std::mem::replace(&mut self.rel_target_lens, pictures.lens),
        }
    }

    /// Puts the whole document read again, `whole`, in place, and lays it out again.
    pub(super) fn put_reparsed(
        &mut self,
        whole: Reparsed,
        (fonts, art): (&FontDb, &ArtPictures),
    ) -> IncrementalEditUpdate {
        self.package = whole.package;
        self.doc_flags = DocFeatureFlags::of(&whole.parsed, &[&whole.parsed.body.blocks]);
        self.parsed = whole.parsed;
        self.rel_target_lens = whole.lens;
        self.buffer_fills = whole.fills;
        self.projection.owners = whole.owners;
        self.projection.states = whole.states;
        self.html_divs_cache = None;
        self.run_full_layout(ReflowReason::Document, (fonts, art))
    }
}
