//! The reading of the main part's body again from a version of the document's source, through
//! the reader that read the body first, with the document's other parts as that reading gave
//! them: the children of the body that a change names, one at a time, as the reader reads a body
//! whose children read alone, or the whole body as the reader reads a body that needs its tree.

use std::collections::HashMap;

use f_office_opc::{Package, Relationship};
use f_office_xml::{Document, NodeKey, XmlPart};

use crate::body::{Block, Body, ChildBlocks, SectionPart, Sections};
use crate::layout::SectionLayout;
use crate::parts::{self, Reading};
use crate::revisions::WaitingDeletion;
use crate::transaction::{EditDefinitions, Formats, SourceDocument, SourceParts};
use crate::{
    Error, ParsedDocx, StoryParts, Warnings, attach_parts, build_sections, comments, note_setup,
    ns, revisions,
};

/// Blocks that children of the body gave when they were read again
/// ([`ParsedDocx::read_children_again`]).
pub(crate) struct ChildrenAgain {
    /// The blocks, in order.
    pub(crate) blocks: Vec<Block>,
    /// For each block, the index of the child that gave it.
    pub(crate) children: Vec<usize>,
    /// The sections that paragraphs of the blocks end, each with the number of the blocks
    /// through its last one.
    pub(crate) ended: Vec<SectionPart>,
    /// Whether no bookmark and no mark of a content control waits after the last child for a
    /// block after it.
    pub(crate) settled: bool,
}

/// The body of the main part read again as a tree, with what the reading of its tree gives
/// besides ([`ParsedDocx::read_body_again`]).
pub(crate) struct BodyAgain {
    pub(crate) body: Body,
    pub(crate) comments: comments::Comments,
    pub(crate) raw_comments: Vec<comments::RawComment>,
    pub(crate) revisions: Vec<revisions::RawRevision>,
    /// The version as the reader read it: with its tracked changes as the reader's markup mode
    /// shows them.
    pub(crate) doc: Document,
}

/// Blocks that a window of children of a body that the reader reads as a tree gave when they
/// were read again ([`ParsedDocx::read_window_again`]).
pub(crate) struct WindowAgain {
    pub(crate) blocks: Vec<Block>,
    /// For each block, the index among the children read of the child that gave it.
    pub(crate) children: Vec<usize>,
    /// The sections that paragraphs of the blocks end, each with the number of the blocks
    /// through its last one.
    pub(crate) ended: Vec<SectionPart>,
    /// Whether no bookmark and no mark of a content control waits after the last child for a
    /// block after it.
    pub(crate) settled: bool,
    /// Whether the value of a field of the blocks depended on which bookmarks the body has.
    pub(crate) asked: bool,
    /// The window as the reader read it: with its tracked changes as the reader's markup mode
    /// shows them.
    pub(crate) doc: Document,
}

impl ParsedDocx {
    /// The reading with which the main part's body was read, with the parts read before it,
    /// for reading the body again.
    fn reading_again<'a>(&'a self, warnings: &'a mut Warnings) -> Reading<'a> {
        let mut reading = Reading::new(warnings, &self.paragraph_ids, self.reader);
        reading.notes = Some(note_setup::ByNoteKind {
            footnotes: self.notes.ids(),
            endnotes: self.endnotes.ids(),
        });
        reading.colors = self.theme.shapes.colors;
        reading.styles = Some(&self.styles);
        reading.small_frac = self.settings.small_frac;
        reading.math_display = self.settings.math_display;
        reading.authors = Some(&self.authors);
        reading.metafiles = Some(&self.metafile_inspections);
        reading
    }

    /// Gives the picture bullets of `numbering`, which the numbering part `name` of `package`
    /// defines, their images through `image_loader`, as the reading of the document did.
    ///
    /// # Errors
    ///
    /// When the part's relationships part does not read and the policy stops the document.
    pub(crate) fn bullet_images_again(
        &self,
        (package, image_loader): (
            &Package,
            &std::sync::Arc<crate::image_loader::PackageImageLoader>,
        ),
        name: &str,
        numbering: &mut crate::numbering::Numbering,
    ) -> Result<(), Error> {
        let mut warnings = Warnings::new();
        let mut reading = self.reading_again(&mut warnings);
        crate::attach_bullet_images(package, (image_loader, name), numbering, &mut reading)
    }

    /// The main part of `package`, which this document was read from, as an editable part.
    ///
    /// # Errors
    ///
    /// Returns an error when the main part cannot be read or is not in UTF-8.
    pub(crate) fn main_part(&self, package: &Package) -> Result<XmlPart, Error> {
        let bytes = package
            .read_part(&self.main)
            .map_err(Error::Package)?
            .ok_or_else(|| Error::MissingPart(self.main.clone()))?;
        XmlPart::parse(
            std::sync::Arc::from(bytes),
            &package.limits().xml,
            ns::STRICT_ALIASES,
        )
        .map_err(Error::Xml)
    }

    /// The editable source of the document of `package`: its main part as
    /// [`Self::main_part`] makes it, whose text is read in the markup mode of the reader, with
    /// what its edits take from its styles part, and the parts beside it that its edits read and
    /// change.
    ///
    /// # Errors
    ///
    /// Returns an error when the main part cannot be read or is not in UTF-8.
    pub(crate) fn source_document(&self, package: &Package) -> Result<SourceDocument, Error> {
        let main = self.main_part(package)?;
        let markup = self.reader.effective_markup_mode();
        Ok(
            SourceDocument::new(main, markup, self.edit_definitions(package))
                .with_parts(self.source_parts(package))
                .with_formats(Formats::of(self)),
        )
    }

    /// The parts beside the main part that the edits of its source read and change: the
    /// content types part, the main part's relationships, and the parts of its styles, its
    /// numbering and its other stories, with the names of every part of the package and the
    /// conformance of its relationship types.
    fn source_parts(&self, package: &Package) -> SourceParts {
        /// The relationship types, after their last `/`, of the parts that the edits read.
        const READ: [&str; 7] = [
            "/styles",
            "/numbering",
            "/header",
            "/footer",
            "/footnotes",
            "/endnotes",
            "/comments",
        ];
        let types = package
            .relationships("")
            .ok()
            .and_then(|read| Relationship::by_type(&read.relationships, "/officeDocument"))
            .and_then(|relationship| relationship.rel_type.strip_suffix("officeDocument"))
            .map(str::to_owned);
        let mut parts =
            SourceParts::new(&self.main, package.limits().xml).with_names(package.part_names());
        if let Some(types) = types {
            parts = parts.with_types(&types);
        }
        let mut names = vec![
            f_office_opc::CONTENT_TYPES_PART.to_owned(),
            parts.relationships_name(),
        ];
        if let Ok(read) = package.relationships(&self.main) {
            names.extend(
                read.relationships
                    .iter()
                    .filter(|relationship| {
                        !relationship.external
                            && READ
                                .iter()
                                .any(|kind| relationship.rel_type.ends_with(kind))
                    })
                    .map(|relationship| relationship.target.clone()),
            );
        }
        for name in names {
            if let Ok(Some(bytes)) = package.read_part(&name) {
                parts.read(&name, std::sync::Arc::from(bytes));
            }
        }
        parts
    }

    /// What the edits of the document take from its styles part: none when the part is missing
    /// or does not read, as the reader skips such a part.
    fn edit_definitions(&self, package: &Package) -> EditDefinitions {
        let styles = package
            .relationships(&self.main)
            .ok()
            .and_then(|read| Relationship::by_type(&read.relationships, ns::REL_STYLES))
            .map(|relationship| relationship.target.clone());
        let bytes = styles.and_then(|name| package.read_part(&name).ok().flatten());
        bytes
            .and_then(|bytes| {
                Document::parse_with_aliases(&bytes, &package.limits().xml, ns::STRICT_ALIASES).ok()
            })
            .map_or_else(EditDefinitions::default, |styles| {
                crate::transaction::styles::read(&styles)
            })
    }

    /// The blocks of `children`, each a child of the body of a version of the main part as a
    /// document of its own, read in order as the reader reads the children of a body that it
    /// reads one child at a time, from a place of the body where no bookmark and no mark of a
    /// content control waits, with their pictures, charts and diagrams. The children hold no
    /// field, so the passes of the body over its fields change none of their blocks.
    ///
    /// `None` when one of them is the body's own `w:sectPr`.
    ///
    /// # Errors
    ///
    /// Returns an error when the main part's relationships do not read.
    pub(crate) fn read_children_again(
        &self,
        package: &Package,
        children: Vec<Document>,
    ) -> Result<Option<ChildrenAgain>, Error> {
        let mut warnings = Warnings::new();
        let mut reading = self.reading_again(&mut warnings);
        let mut read = ChildBlocks::new(&self.main);
        let mut owners = Vec::new();
        for (index, mut doc) in children.into_iter().enumerate() {
            doc.strip_namespace_attributes(ns::NOTE);
            let root = doc.root().map_err(Error::Xml)?;
            parts::read_with(&doc, (&self.main, root), &mut reading, |reader, node| {
                read.read_child(reader, node);
            });
            owners.resize(read.block_count(), index);
        }
        let settled = read.settled();
        let Some((mut blocks, ended)) = read.into_ended() else {
            return Ok(None);
        };
        self.attach_parts_again(package, &mut blocks, &mut reading)?;
        Ok(Some(ChildrenAgain {
            blocks,
            children: owners,
            ended,
            settled,
        }))
    }

    /// The blocks of the children `children` of the body of `doc`, a window of a version of the
    /// main part whose root element is the body, read in order as the reader reads the children
    /// of a body that it reads as a tree, from a place where the comments `open` are open, the
    /// deleted characters `waiting` wait for a run and no field, bookmark or mark of a content
    /// control waits: with the tracked changes as the reader's markup mode shows them, the
    /// links of tables of contents, the fields of the blocks resolved, and their pictures,
    /// charts and diagrams. The other elements of the body of `doc`, such as the VML shape types of the
    /// part, are there for the reader to look up.
    ///
    /// `None` when one of them is the body's own `w:sectPr`.
    ///
    /// # Errors
    ///
    /// Returns an error when the main part's relationships do not read.
    pub(crate) fn read_window_again(
        &self,
        package: &Package,
        (mut doc, children): (Document, &[NodeKey]),
        (open, waiting): (&[String], WaitingDeletion),
    ) -> Result<Option<WindowAgain>, Error> {
        doc.strip_namespace_attributes(ns::NOTE);
        self.reader.accept_revisions_from(&mut doc, waiting);
        self.reader
            .prepare_toc_links(&mut doc, (&self.main, &self.paragraph_ids), &self.styles);
        let root = doc.root().map_err(Error::Xml)?;
        let index: HashMap<NodeKey, usize> = children
            .iter()
            .enumerate()
            .map(|(at, key)| (*key, at))
            .collect();
        let nodes: Vec<_> = doc
            .child_elements(root)
            .filter_map(|node| Some((node, *index.get(&doc.key(node)?)?)))
            .collect();
        let mut warnings = Warnings::new();
        let mut reading = self.reading_again(&mut warnings);
        let mut read = ChildBlocks::new(&self.main);
        let mut owners = Vec::new();
        let asked = parts::read_with(&doc, (&self.main, root), &mut reading, |reader, _| {
            reader.open_comment_ranges(open);
            for (node, at) in nodes {
                read.read_child(reader, node);
                owners.resize(read.block_count(), at);
            }
            read.resolve_fields(reader, self.reader)
        });
        let settled = read.settled();
        let Some((mut blocks, ended)) = read.into_ended() else {
            return Ok(None);
        };
        self.attach_parts_again(package, &mut blocks, &mut reading)?;
        Ok(Some(WindowAgain {
            blocks,
            children: owners,
            ended,
            settled,
            asked,
            doc,
        }))
    }

    /// The body of `doc`, a version of the main part as a document of its own, read as the
    /// reader reads a body that it reads as a tree: with its tracked changes as the reader's
    /// markup mode shows them, the links of its table of contents, the comments whose ranges it
    /// holds, its pages placed as the target prints them, and its pictures, charts and
    /// diagrams.
    ///
    /// # Errors
    ///
    /// Returns an error when the version has no body, or the relationships or the comments of
    /// the main part do not read.
    pub(crate) fn read_body_again(
        &self,
        package: &Package,
        mut doc: Document,
    ) -> Result<BodyAgain, Error> {
        doc.strip_namespace_attributes(ns::NOTE);
        let root = doc.root().map_err(Error::Xml)?;
        let revisions = revisions::collect(&doc, root);
        self.reader.accept_revisions(&mut doc);
        self.reader
            .prepare_toc_links(&mut doc, (&self.main, &self.paragraph_ids), &self.styles);
        let mut warnings = Warnings::new();
        let mut reading = self.reading_again(&mut warnings);
        let relationships = parts::relationships(package, &self.main, reading.warnings)?;
        let related = parts::related(relationships);
        let image_loader = &self.image_loader;
        let mut read = crate::read_dom_body(
            package,
            image_loader,
            (&self.main, &doc, root),
            &related,
            (&self.theme, self.settings.mode_rules),
            &mut reading,
        )?;
        read.body
            .place_pages(self.reader, self.settings.gutter_at_top);
        attach_parts(
            package,
            image_loader,
            (&self.main, relationships),
            &self.theme,
            &mut [&mut read.body.blocks],
            &mut reading,
        );
        Ok(BodyAgain {
            body: read.body,
            comments: read.comments,
            raw_comments: read.raw_comments,
            revisions,
            doc,
        })
    }

    /// The sections of the body whose parts are `parts`, read again, with their headers and
    /// footers read again from their parts in the order of the sections.
    ///
    /// # Errors
    ///
    /// Returns an error when the main part's relationships or a header or a footer that stops
    /// the document do not read.
    pub(crate) fn sections_again(
        &self,
        package: &Package,
        parts: &Sections<SectionPart>,
    ) -> Result<Sections<SectionLayout>, Error> {
        let mut warnings = Warnings::new();
        let relationships = parts::relationships(package, &self.main, &mut warnings)?;
        let image_loader = &self.image_loader;
        let mut stories = StoryParts::new(
            package,
            image_loader,
            relationships,
            (
                self.reader,
                &self.styles,
                &self.theme,
                self.settings.small_frac,
            ),
            &self.paragraph_ids,
        )
        .with_math_display(self.settings.math_display)
        .with_authors(&self.authors);
        build_sections(parts, &mut stories, &self.settings, &mut warnings)
    }

    /// Gives `blocks` of the body the pictures, charts and diagrams of the main part's
    /// relationships.
    fn attach_parts_again(
        &self,
        package: &Package,
        blocks: &mut [Block],
        reading: &mut Reading<'_>,
    ) -> Result<(), Error> {
        let relationships = parts::relationships(package, &self.main, reading.warnings)?;
        let image_loader = &self.image_loader;
        attach_parts(
            package,
            image_loader,
            (&self.main, relationships),
            &self.theme,
            &mut [blocks],
            reading,
        );
        Ok(())
    }
}
