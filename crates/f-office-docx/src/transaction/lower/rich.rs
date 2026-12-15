//! The edits of breaks, hyperlinks, pictures and sections: a line break in the run of its place
//! and a page or a column break in a run of its own; a hyperlink made of a range, given a new
//! target or removed, with the relationship of its address added and released; an inline
//! picture in a run of its own, with its file, relationship and content type added to the
//! package; and the page size, margins, columns and start of the sections of a range.

use std::sync::Arc;

use f_office_xml::{NodeKey, XmlPart, escaped};

use super::super::markup::{check_unlocked, index_in_parent, w_child, w_name};
use super::super::{BlockChange, Edit, EditPosition, EditRange, Refusal};
use super::order::{RUN, SECTION, w_prefix};
use super::{MARK_ONLY, Work, check_range, first_key, piece_of};
use crate::LinkTarget;
use crate::ns::{A, PIC, R, W, WP};
use crate::params;
use crate::patch::Inline;
use crate::patch::image::{self, Drawing, DrawingNamespaces};
use crate::text::OBJECT_REPLACEMENT;
use crate::text_source::{Affinity, SourcePosition, TextSourceMap};

/// The kind of a break that an edit inserts (`w:br/@w:type`, ECMA-376 Part 1, 17.3.3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BreakKind {
    /// A line break (`textWrapping`).
    Line,
    /// A page break.
    Page,
    /// A column break.
    Column,
}

/// The orientation of a section's pages (`w:pgSz/@w:orient`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PageOrientation {
    /// Portrait.
    Portrait,
    /// Landscape.
    Landscape,
}

/// Where a section starts (`w:type`, ECMA-376 Part 1, 17.6.22).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SectionStart {
    /// On a new page.
    NextPage,
    /// On the same page.
    Continuous,
    /// In the next column.
    NextColumn,
    /// On the next even page.
    EvenPage,
    /// On the next odd page.
    OddPage,
}

impl SectionStart {
    /// Its name in `ST_SectionMark`.
    const fn name(self) -> &'static str {
        match self {
            Self::NextPage => "nextPage",
            Self::Continuous => "continuous",
            Self::NextColumn => "nextColumn",
            Self::EvenPage => "evenPage",
            Self::OddPage => "oddPage",
        }
    }
}

/// A property of sections that an edit sets: the element of `CT_SectPr` (ECMA-376 Part 1,
/// 17.6.17) that it names, written whole. All lengths are in twips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SectionProperty {
    /// The size and the orientation of the pages (`w:pgSz`).
    PageSize {
        /// The width.
        width: u32,
        /// The height.
        height: u32,
        /// The orientation.
        orientation: PageOrientation,
    },
    /// The margins of the pages (`w:pgMar`); a negative top or bottom margin is one that the
    /// text does not move away from its header or footer.
    Margins {
        /// The top margin.
        top: i32,
        /// The right margin.
        right: u32,
        /// The bottom margin.
        bottom: i32,
        /// The left margin.
        left: u32,
        /// The distance of the header from the top edge.
        header: u32,
        /// The distance of the footer from the bottom edge.
        footer: u32,
        /// The gutter.
        gutter: u32,
    },
    /// Columns of equal width (`w:cols`): their number and the space between two.
    Columns {
        /// The number, from 1 to 45.
        count: u16,
        /// The space between two columns.
        space: u32,
    },
    /// Where the section starts (`w:type`).
    Start(SectionStart),
}

/// Checks that each property of `properties` has values that Word takes.
fn check_section(properties: &[SectionProperty]) -> Result<(), Refusal> {
    for property in properties {
        let valid = match property {
            SectionProperty::PageSize { width, height, .. } => *width > 0 && *height > 0,
            SectionProperty::Columns { count, .. } => {
                (1..=params::MAX_COLUMN_COUNT).contains(&usize::from(*count))
            }
            SectionProperty::Margins { .. } | SectionProperty::Start(_) => true,
        };
        if !valid {
            return Err(Refusal::InvalidValue);
        }
    }
    Ok(())
}

/// Checks that `target` names an address or a bookmark.
fn check_target(target: &LinkTarget) -> Result<(), Refusal> {
    let empty = match target {
        LinkTarget::External(address) => address.trim().is_empty(),
        LinkTarget::Bookmark(name) => name.trim().is_empty(),
    };
    if empty {
        Err(Refusal::InvalidValue)
    } else {
        Ok(())
    }
}

/// The largest drawing ID (`wp:docPr/@id`) of `part`.
fn largest_drawing(part: &XmlPart) -> u64 {
    let Ok(root) = part.root_element() else {
        return 0;
    };
    let mut largest = 0;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if part.is(node, WP, "docPr") {
            let id = part
                .attribute(node, None, "id")
                .and_then(|id| id.trim().parse::<u64>().ok())
                .unwrap_or(0);
            largest = largest.max(id);
        }
        stack.extend(
            part.children(node)
                .filter(|child| part.name(*child).is_some()),
        );
    }
    largest
}

impl Work<'_> {
    /// Makes one edit of breaks, hyperlinks, pictures or sections, and gives the selection
    /// after it.
    pub(super) fn rich(&mut self, edit: &Edit) -> Result<EditRange, Refusal> {
        match edit {
            Edit::InsertBreak { at, kind } => {
                let at = self.positions.map(*at);
                self.insert_break(at, *kind).map(EditRange::caret)
            }
            Edit::SetHyperlink {
                range,
                target,
                style,
                tooltip,
            } => {
                let range = self.positions.map_range(*range);
                self.set_hyperlink(range, target, style.as_deref(), tooltip.as_deref())?;
                Ok(range)
            }
            Edit::RemoveHyperlink { range, style } => {
                let range = self.positions.map_range(*range);
                for paragraph in self.range_paragraphs(range)? {
                    let local = self.local_range(range, paragraph)?;
                    self.remove_hyperlinks(paragraph, &local, style.as_deref())?;
                }
                Ok(range)
            }
            Edit::InsertPicture { at, picture } => {
                let at = self.positions.map(*at);
                self.insert_picture(at, picture).map(EditRange::caret)
            }
            Edit::SetSectionProperties { range, properties } => {
                let range = self.positions.map_range(*range);
                check_section(properties)?;
                let mut sections = Vec::new();
                for paragraph in self.range_paragraphs(range)? {
                    let section = self.section_of(paragraph)?;
                    if !sections.contains(&section) {
                        sections.push(section);
                    }
                }
                for section in sections {
                    self.set_section(section, properties)?;
                }
                Ok(range)
            }
            _ => Err(Refusal::NoSuchElement),
        }
    }

    /// Inserts a break of the kind `kind` at `at`, and gives the place after it.
    fn insert_break(&mut self, at: EditPosition, kind: BreakKind) -> Result<EditPosition, Refusal> {
        let name = match kind {
            BreakKind::Line => return self.insert(at, "\n"),
            BreakKind::Page => "page",
            BreakKind::Column => "column",
        };
        self.insert_own_run(at, &|w| format!(r#"<{w}br {w}type="{name}"/>"#))?;
        self.text_changed(at.paragraph, at.offset..at.offset, 1);
        Ok(EditPosition::new(
            at.paragraph,
            at.offset + 1,
            Affinity::Before,
        ))
    }

    /// Inserts a new run at `at` whose content is the markup that `content` gives for the
    /// prefix of WordprocessingML with its colon, with the properties of the run of the place,
    /// or of the paragraph's mark in an empty paragraph, but their record of earlier
    /// properties. The run of the place is split there, and the containers of runs stay whole.
    /// Gives the new run.
    fn insert_own_run(
        &mut self,
        at: EditPosition,
        content: &dyn Fn(&str) -> String,
    ) -> Result<NodeKey, Refusal> {
        let map = self.text_map(at.paragraph)?;
        check_range(&map, &(at.offset..at.offset))?;
        let (parent, index, source) = match self.insertion_place(&map, at)? {
            SourcePosition::Text { node, .. } => {
                let (piece_index, piece) = piece_of(&map, node)?;
                let run = self.part.parent(piece.node).ok_or(Refusal::NotEditable)?;
                let outer = self.part.parent(run).ok_or(Refusal::NotEditable)?;
                let inner = self.split_piece(&map, piece_index, at.offset - piece.start)?;
                let index = self.split_up(run, inner, outer)?;
                (outer, index, Some(run))
            }
            SourcePosition::Beside { element, after } => {
                let container = self.part.parent(element).ok_or(Refusal::NotEditable)?;
                let index = index_in_parent(&self.part, element).ok_or(Refusal::NotEditable)?
                    + usize::from(after);
                if self.part.is(container, W, "r") {
                    let outer = self.part.parent(container).ok_or(Refusal::NotEditable)?;
                    let index = self.split_up(container, index, outer)?;
                    (outer, index, Some(container))
                } else {
                    (container, index, None)
                }
            }
            SourcePosition::Empty { paragraph } => {
                (paragraph, self.part.child_count(paragraph), None)
            }
        };
        let name = w_name(&self.part, parent, "r")?;
        let w = w_prefix(&name)?;
        let markup = format!("<{name}>{}</{name}>", content(&w));
        let keys = self.part.replace_children(parent, index..index, &markup)?;
        let run = first_key(&keys)?;
        let properties = match source {
            Some(source) => {
                w_child(&self.part, source, "rPr").map(|properties| (properties, false))
            }
            None => w_child(&self.part, at.paragraph, "pPr")
                .and_then(|properties| w_child(&self.part, properties, "rPr"))
                .map(|properties| (properties, true)),
        };
        if let Some((properties, mark)) = properties {
            let copy = self.part.copy_node(properties, true, run, 0)?;
            let dropped: &[&str] = if mark { &MARK_ONLY } else { &["rPrChange"] };
            self.remove_children(copy, dropped)?;
            self.remove_if_empty(copy)?;
        }
        Ok(run)
    }

    /// Inserts the picture `picture` at `at` in a run of its own that Word's proofing leaves
    /// out (`w:noProof`), with its file, the file's relationship and content type added, and
    /// gives the place after it: the picture stands in its text line as one object.
    fn insert_picture(
        &mut self,
        at: EditPosition,
        picture: &Inline,
    ) -> Result<EditPosition, Refusal> {
        if picture.descr.trim().is_empty() {
            return Err(Refusal::InvalidValue);
        }
        let size = image::drawn_size(&picture.file, (picture.cx, picture.cy), None)
            .map_err(|_| Refusal::InvalidValue)?;
        let map = self.text_map(at.paragraph)?;
        check_range(&map, &(at.offset..at.offset))?;
        let id = self.next_drawing();
        let (extension, content_type) = picture.file.extension_and_type();
        let name = self.add_media(picture.file.data(), extension, content_type)?;
        let relationship = self.parts.add_relationship("image", &name, false)?;
        let svg_relationship = match picture.file.svg_data() {
            Some(svg) => {
                let svg_name = self.add_media(svg, "svg", "image/svg+xml")?;
                Some(self.parts.add_relationship("image", &svg_name, false)?)
            }
            None => None,
        };
        let namespaces = DrawingNamespaces {
            wp: self.parts.namespace(WP),
            a: self.parts.namespace(A),
            pic: self.parts.namespace(PIC),
            r: self.parts.namespace(R),
        };
        let file = name.rsplit('/').next().unwrap_or(&name).to_owned();
        let drawing = Drawing {
            id,
            relationship: &relationship,
            svg_relationship: svg_relationship.as_deref(),
            file: &file,
            alt: &picture.descr,
            size,
        };
        let run = self.insert_own_run(at, &|w| {
            image::drawing(w.trim_end_matches(':'), &namespaces, &drawing)
        })?;
        let properties = self.run_properties(run)?;
        self.set_child(properties, RUN, "noProof", &[])?;
        let width = OBJECT_REPLACEMENT.len_utf8();
        self.text_changed(at.paragraph, at.offset..at.offset, width);
        Ok(EditPosition::new(
            at.paragraph,
            at.offset + width,
            Affinity::Before,
        ))
    }

    /// The first drawing ID above those of the main part and of the other XML parts of the
    /// source.
    pub(super) fn next_drawing(&self) -> u64 {
        let others = self
            .parts
            .xml_parts()
            .map(largest_drawing)
            .max()
            .unwrap_or(0);
        largest_drawing(&self.part).max(others).saturating_add(1)
    }

    /// Adds the file `bytes` to the media folder beside the main part under a free name of the
    /// extension `extension`, which gets the content type `content_type` when it has none, and
    /// gives its name.
    pub(super) fn add_media(
        &mut self,
        bytes: &[u8],
        extension: &str,
        content_type: &str,
    ) -> Result<String, Refusal> {
        let folder = match self.parts.main().rsplit_once('/') {
            Some((folder, _)) => format!("{folder}/media"),
            None => "media".to_owned(),
        };
        let name = self.parts.free_name(&folder, "image", extension);
        self.parts.add_bytes(&name, Arc::from(bytes));
        self.parts.ensure_default(extension, content_type)?;
        Ok(name)
    }

    /// The hyperlink that holds `node` within its paragraph.
    fn link_of(&self, node: NodeKey) -> Option<NodeKey> {
        let mut at = self.part.parent(node);
        while let Some(element) = at {
            if self.part.is(element, W, "hyperlink") {
                return Some(element);
            }
            if self.part.is(element, W, "p") {
                return None;
            }
            at = self.part.parent(element);
        }
        None
    }

    /// The element of the source at the place `place` of `map`: the `w:t` element of text or
    /// the element beside the place.
    fn element_at(map: &TextSourceMap, place: SourcePosition) -> Option<NodeKey> {
        match place {
            SourcePosition::Text { node, .. } => {
                piece_of(map, node).ok().map(|(_, piece)| piece.node)
            }
            SourcePosition::Beside { element, .. } => Some(element),
            SourcePosition::Empty { .. } => None,
        }
    }

    /// The hyperlinks of `paragraph` that the bytes `range` of its text touch: those that hold
    /// its runs, or for an empty range those on either side of its place.
    fn links_touched(
        &self,
        paragraph: NodeKey,
        range: &std::ops::Range<usize>,
    ) -> Result<Vec<NodeKey>, Refusal> {
        let map = self.text_map(paragraph)?;
        let mut nodes = self.runs_in(&map, range);
        if range.is_empty() {
            for affinity in [Affinity::Before, Affinity::After] {
                nodes.extend(
                    map.position(range.start, affinity)
                        .and_then(|place| Self::element_at(&map, place)),
                );
            }
        }
        let mut links = Vec::new();
        for node in nodes {
            if let Some(link) = self.link_of(node)
                && !links.contains(&link)
            {
                links.push(link);
            }
        }
        Ok(links)
    }

    /// Makes the text of `range`, in one paragraph, a hyperlink to `target`, with the runs of
    /// the character style `style`.
    fn set_hyperlink(
        &mut self,
        range: EditRange,
        target: &LinkTarget,
        style: Option<&str>,
        tooltip: Option<&str>,
    ) -> Result<(), Refusal> {
        check_target(target)?;
        let paragraph = range.start.paragraph;
        if paragraph != range.end.paragraph {
            return Err(Refusal::AcrossContainers);
        }
        if range.start.offset >= range.end.offset {
            return Err(Refusal::InvalidValue);
        }
        check_unlocked(&self.part, paragraph)?;
        let local = range.start.offset..range.end.offset;
        let map = self.text_map(paragraph)?;
        check_range(&map, &local)?;
        let runs = self.runs_in(&map, &local);
        let links: Vec<Option<NodeKey>> = runs.iter().map(|run| self.link_of(*run)).collect();
        let link = if let Some(Some(link)) = links.first()
            && links.iter().all(|other| *other == Some(*link))
        {
            self.retarget(*link, target)?;
            *link
        } else {
            self.new_link(paragraph, &local, target)?
        };
        match tooltip {
            Some(tip) => self.part.set_attribute(link, Some(W), "tooltip", tip)?,
            None => self.part.remove_attribute(link, Some(W), "tooltip")?,
        }
        if let Some(style) = style {
            let map = self.text_map(paragraph)?;
            for run in self.runs_in(&map, &local) {
                let properties = self.run_properties(run)?;
                self.set_value(properties, RUN, "rStyle", Some(style))?;
            }
        }
        self.changes
            .record(BlockChange::Changed { node: paragraph });
        Ok(())
    }

    /// Gives the hyperlink `link` the target `target`, releasing the relationship of its old
    /// address.
    fn retarget(&mut self, link: NodeKey, target: &LinkTarget) -> Result<(), Refusal> {
        let old = self.part.attribute(link, Some(R), "id").map(str::to_owned);
        match target {
            LinkTarget::External(address) => {
                let id = self.parts.add_relationship("hyperlink", address, true)?;
                self.part.set_attribute(link, Some(R), "id", &id)?;
                self.part.remove_attribute(link, Some(W), "anchor")?;
            }
            LinkTarget::Bookmark(name) => {
                self.part.set_attribute(link, Some(W), "anchor", name)?;
                self.part.remove_attribute(link, Some(R), "id")?;
            }
        }
        if let Some(old) = old {
            self.release_relationship(&old)?;
        }
        Ok(())
    }

    /// The markup of the attributes of a new hyperlink to `target` among the children of
    /// `parent`, with the relationship that it names added for an address.
    fn link_attributes(&mut self, parent: NodeKey, target: &LinkTarget) -> Result<String, Refusal> {
        let name = w_name(&self.part, parent, "hyperlink")?;
        let w = w_prefix(&name)?;
        Ok(match target {
            LinkTarget::External(address) => {
                let id = self.parts.add_relationship("hyperlink", address, true)?;
                let attribute = match self.part.qualified_name(parent, R, "id") {
                    Some(attribute) => attribute,
                    None => format!(r#"xmlns:r="{}" r:id"#, self.parts.namespace(R)),
                };
                format!(r#"{attribute}="{id}" {w}history="1""#)
            }
            LinkTarget::Bookmark(bookmark) => {
                format!(r#"{w}anchor="{}" {w}history="1""#, escaped(bookmark))
            }
        })
    }

    /// Makes the bytes `range` of the text of `paragraph` one new hyperlink to `target`, and
    /// gives it: the runs and their containers are split at its ends, and the hyperlinks within
    /// it give their content to the new one.
    fn new_link(
        &mut self,
        paragraph: NodeKey,
        range: &std::ops::Range<usize>,
        target: &LinkTarget,
    ) -> Result<NodeKey, Refusal> {
        let map = self.text_map(paragraph)?;
        let end = EditPosition::new(paragraph, range.end, Affinity::Before);
        let mut last = self.boundary(paragraph, &map, end)?;
        let count = self.part.child_count(paragraph);
        let map = self.text_map(paragraph)?;
        let start = EditPosition::new(paragraph, range.start, Affinity::After);
        let first = self.boundary(paragraph, &map, start)?;
        last += self.part.child_count(paragraph) - count;
        let mut index = first;
        while index < last {
            let child = self
                .part
                .child(paragraph, index)
                .ok_or(Refusal::NoSuchElement)?;
            if self.part.is(child, W, "hyperlink") {
                let moved = self.unwrap_link(child)?;
                last = last + moved - 1;
                index += moved;
            } else {
                index += 1;
            }
        }
        let name = w_name(&self.part, paragraph, "hyperlink")?;
        let attributes = self.link_attributes(paragraph, target)?;
        let keys = self.part.replace_children(
            paragraph,
            first..first,
            &format!("<{name} {attributes}/>"),
        )?;
        let link = first_key(&keys)?;
        for place in 0..last - first {
            let child = self
                .part
                .child(paragraph, first + 1)
                .ok_or(Refusal::NoSuchElement)?;
            self.part.move_node(child, link, place)?;
        }
        Ok(link)
    }

    /// Puts the content of the hyperlink `link` in its place, releasing the relationship of
    /// its address, and gives the number of its children.
    fn unwrap_link(&mut self, link: NodeKey) -> Result<usize, Refusal> {
        check_unlocked(&self.part, link)?;
        let parent = self.part.parent(link).ok_or(Refusal::NoSuchElement)?;
        let index = index_in_parent(&self.part, link).ok_or(Refusal::NoSuchElement)?;
        let relationship = self.part.attribute(link, Some(R), "id").map(str::to_owned);
        let children: Vec<NodeKey> = self.part.children(link).collect();
        let moved = children.len();
        for (offset, child) in children.into_iter().enumerate() {
            self.part.move_node(child, parent, index + offset)?;
        }
        self.remove(link)?;
        if let Some(relationship) = relationship {
            self.release_relationship(&relationship)?;
        }
        Ok(moved)
    }

    /// Removes the hyperlinks that the bytes `range` of the text of `paragraph` touch, keeping
    /// their content, whose runs lose the character style `style`.
    fn remove_hyperlinks(
        &mut self,
        paragraph: NodeKey,
        range: &std::ops::Range<usize>,
        style: Option<&str>,
    ) -> Result<(), Refusal> {
        let links = self.links_touched(paragraph, range)?;
        if links.is_empty() {
            return Ok(());
        }
        for link in links {
            let runs = self.runs_within(link);
            self.unwrap_link(link)?;
            let Some(style) = style else {
                continue;
            };
            for run in runs {
                let Some(properties) = w_child(&self.part, run, "rPr") else {
                    continue;
                };
                let styled = w_child(&self.part, properties, "rStyle")
                    .and_then(|own| self.part.attribute(own, Some(W), "val"))
                    == Some(style);
                if styled {
                    self.remove_children(properties, &["rStyle"])?;
                    self.remove_if_empty(properties)?;
                }
            }
        }
        self.changes
            .record(BlockChange::Changed { node: paragraph });
        Ok(())
    }

    /// The runs within `node`, outside the elements of other stories.
    fn runs_within(&self, node: NodeKey) -> Vec<NodeKey> {
        let mut runs = Vec::new();
        let mut stack: Vec<NodeKey> = self.part.children(node).collect();
        stack.reverse();
        while let Some(at) = stack.pop() {
            if self.part.is(at, W, "r") {
                runs.push(at);
            } else if self.part.name(at).is_some()
                && !crate::text_source::is_other_story(&self.part, at)
            {
                let mut inner: Vec<NodeKey> = self.part.children(at).collect();
                inner.reverse();
                stack.extend(inner);
            }
        }
        runs
    }

    /// Removes the relationship `id` of the main part when no attribute of the main part in
    /// the namespace of the relationships names it any more.
    fn release_relationship(&mut self, id: &str) -> Result<(), Refusal> {
        let Ok(root) = self.part.root_element() else {
            return Ok(());
        };
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            let named = self
                .part
                .attributes(node)
                .iter()
                .any(|attribute| attribute.name.namespace == Some(R) && attribute.value == id);
            if named {
                return Ok(());
            }
            stack.extend(
                self.part
                    .children(node)
                    .filter(|child| self.part.name(*child).is_some()),
            );
        }
        self.parts.remove_relationship(id)
    }

    /// The properties of the section of `paragraph` (`w:sectPr`): those of the first paragraph
    /// of the body from the body's block that holds it on that ends a section, else the
    /// body's own, which are added when the body has none.
    fn section_of(&mut self, paragraph: NodeKey) -> Result<NodeKey, Refusal> {
        let mut block = paragraph;
        let body = loop {
            let parent = self.part.parent(block).ok_or(Refusal::NoSuchElement)?;
            if self.part.is(parent, W, "body") {
                break parent;
            }
            block = parent;
        };
        let index = index_in_parent(&self.part, block).ok_or(Refusal::NoSuchElement)?;
        let ending = self.part.children(body).skip(index).find_map(|sibling| {
            if !self.part.is(sibling, W, "p") {
                return None;
            }
            w_child(&self.part, sibling, "pPr")
                .and_then(|properties| w_child(&self.part, properties, "sectPr"))
        });
        if let Some(section) = ending {
            return Ok(section);
        }
        if let Some(section) = w_child(&self.part, body, "sectPr") {
            return Ok(section);
        }
        let markup = format!("<{}/>", w_name(&self.part, body, "sectPr")?);
        let count = self.part.child_count(body);
        let keys = self.part.replace_children(body, count..count, &markup)?;
        first_key(&keys)
    }

    /// Sets the properties `properties` of the section of the properties `section`.
    fn set_section(
        &mut self,
        section: NodeKey,
        properties: &[SectionProperty],
    ) -> Result<(), Refusal> {
        for property in properties {
            match *property {
                SectionProperty::PageSize {
                    width,
                    height,
                    orientation,
                } => {
                    let (width, height) = (width.to_string(), height.to_string());
                    let mut attributes = vec![("w", width.as_str()), ("h", height.as_str())];
                    if orientation == PageOrientation::Landscape {
                        attributes.push(("orient", "landscape"));
                    }
                    self.set_child(section, SECTION, "pgSz", &attributes)?;
                }
                SectionProperty::Margins {
                    top,
                    right,
                    bottom,
                    left,
                    header,
                    footer,
                    gutter,
                } => {
                    let values = [
                        top.to_string(),
                        right.to_string(),
                        bottom.to_string(),
                        left.to_string(),
                        header.to_string(),
                        footer.to_string(),
                        gutter.to_string(),
                    ];
                    let names = [
                        "top", "right", "bottom", "left", "header", "footer", "gutter",
                    ];
                    let attributes: Vec<(&str, &str)> = names
                        .iter()
                        .zip(&values)
                        .map(|(name, value)| (*name, value.as_str()))
                        .collect();
                    self.set_child(section, SECTION, "pgMar", &attributes)?;
                }
                SectionProperty::Columns { count, space } => {
                    let separator = w_child(&self.part, section, "cols")
                        .and_then(|columns| self.part.attribute(columns, Some(W), "sep"))
                        .map(str::to_owned);
                    let (count, space) = (count.to_string(), space.to_string());
                    let mut attributes = Vec::new();
                    if count != "1" {
                        attributes.push(("num", count.as_str()));
                    }
                    if let Some(separator) = separator.as_deref() {
                        attributes.push(("sep", separator));
                    }
                    attributes.push(("space", space.as_str()));
                    self.set_child(section, SECTION, "cols", &attributes)?;
                }
                SectionProperty::Start(start) => {
                    let name = (start != SectionStart::NextPage).then(|| start.name());
                    self.set_value(section, SECTION, "type", name)?;
                }
            }
        }
        self.changes.record(BlockChange::Changed { node: section });
        Ok(())
    }
}
