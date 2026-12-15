//! The edits of lists: paragraphs put in a list at a level and taken out of their list, moved
//! between the levels of their list, and a new list added to the numbering part, with the part,
//! its relationship and its content type when the source has none. A paragraph's list
//! reference (`w:numPr`) keeps the children that the edit does not name.

use std::fmt::Write as _;

use f_office_xml::{NodeKey, escaped};

use super::super::markup::{check_unlocked, w_child};
use super::super::{BlockChange, Edit, EditRange, Refusal};
use super::Work;
use super::order::{LIST_REFERENCE, PARAGRAPH, w_prefix};
use crate::ns::W;
use crate::params::LIST_LEVELS;

/// The content type of a numbering part (ECMA-376 Part 1, 11.3.11).
const NUMBERING_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";

/// A list of the numbering part and a level of it (**List place**): the list's ID (`w:numId`)
/// and the level, from 0 to 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ListPlace {
    /// The list's ID in the numbering part (`w:num/@w:numId`).
    pub list: u32,
    /// The level, from 0 to 8.
    pub level: u8,
}

impl ListPlace {
    /// The level `level` of the list `list`.
    #[must_use]
    pub const fn new(list: u32, level: u8) -> Self {
        Self { list, level }
    }
}

/// One level of a new list (`w:lvl`, ECMA-376 Part 1, 17.9.6).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LevelDefinition {
    /// The format of its numbers, as `ST_NumberFormat` names it, such as `decimal` or
    /// `bullet` (`w:numFmt`).
    pub format: String,
    /// The text of its numbers, with `%1` to `%9` for the numbers of the levels (`w:lvlText`).
    pub text: String,
    /// Its first number (`w:start`).
    pub start: u32,
    /// The indent of its paragraphs' start side in twips (`w:ind/@w:left`).
    pub indent: u32,
    /// How far its numbers hang before the text in twips (`w:ind/@w:hanging`).
    pub hanging: u32,
    /// The font of its numbers, such as a font of bullets.
    pub font: Option<String>,
}

impl LevelDefinition {
    /// A level whose numbers have the format `format` and the text `text`, from `start`,
    /// whose paragraphs start `indent` twips in with their numbers hanging `hanging` twips.
    #[must_use]
    pub fn new(format: &str, text: &str, start: u32, (indent, hanging): (u32, u32)) -> Self {
        Self {
            format: format.to_owned(),
            text: text.to_owned(),
            start,
            indent,
            hanging,
            font: None,
        }
    }

    /// The level with its numbers in the font `font`.
    #[must_use]
    pub fn with_font(mut self, font: &str) -> Self {
        self.font = Some(font.to_owned());
        self
    }
}

/// The definition of a new list: its levels, from the first, at most nine.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListDefinition {
    /// Its levels.
    pub levels: Vec<LevelDefinition>,
}

impl ListDefinition {
    /// The list of the levels `levels`.
    #[must_use]
    pub const fn new(levels: Vec<LevelDefinition>) -> Self {
        Self { levels }
    }
}

/// Checks that `list` has from one to nine levels, each with a format.
fn check_definition(list: &ListDefinition) -> Result<(), Refusal> {
    let levels = list.levels.len();
    let formats = list.levels.iter().all(|level| {
        !level.format.is_empty()
            && level
                .format
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
    });
    if levels == 0 || levels > LIST_LEVELS || !formats {
        return Err(Refusal::InvalidValue);
    }
    Ok(())
}

impl Work<'_> {
    /// Makes one edit of lists, and gives the selection after it: its range.
    pub(super) fn list(&mut self, edit: &Edit) -> Result<EditRange, Refusal> {
        match edit {
            Edit::SetList { range, list } => {
                let range = self.positions.map_range(*range);
                if let Some(place) = list {
                    self.check_list(*place)?;
                }
                for paragraph in self.range_paragraphs(range)? {
                    self.set_list(paragraph, *list)?;
                }
                Ok(range)
            }
            Edit::ChangeListLevel { range, levels } => {
                let range = self.positions.map_range(*range);
                for paragraph in self.range_paragraphs(range)? {
                    self.change_level(paragraph, *levels)?;
                }
                Ok(range)
            }
            Edit::NewList { range, list } => {
                let range = self.positions.map_range(*range);
                check_definition(list)?;
                let paragraphs = self.range_paragraphs(range)?;
                let id = self.new_list(list)?;
                for paragraph in paragraphs {
                    self.set_list(paragraph, Some(ListPlace::new(id, 0)))?;
                }
                Ok(range)
            }
            _ => Err(Refusal::NoSuchElement),
        }
    }

    /// The name of the numbering part.
    fn numbering_name(&self) -> Option<String> {
        self.parts.part_by_type(crate::ns::REL_NUMBERING)
    }

    /// Checks that `place` names a level of a list of the numbering part.
    fn check_list(&self, place: ListPlace) -> Result<(), Refusal> {
        if usize::from(place.level) >= LIST_LEVELS || place.list == 0 {
            return Err(Refusal::InvalidValue);
        }
        let name = self.numbering_name().ok_or(Refusal::NoSuchPart)?;
        let part = self.parts.xml(&name).ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        let id = place.list.to_string();
        let known = part.children(root).any(|child| {
            part.is(child, W, "num") && part.attribute(child, Some(W), "numId") == Some(&id)
        });
        if known {
            Ok(())
        } else {
            Err(Refusal::NoSuchElement)
        }
    }

    /// The level of the list that the style of `paragraph` puts it in, when it does.
    fn style_list(&self, paragraph: NodeKey) -> Option<u8> {
        let style = w_child(&self.part, paragraph, "pPr")
            .and_then(|properties| w_child(&self.part, properties, "pStyle"))
            .and_then(|style| self.part.attribute(style, Some(W), "val"))
            .map(str::to_owned)
            .or_else(|| self.definitions.default_paragraph.clone())?;
        self.definitions.listed.get(&style).copied()
    }

    /// The list reference of the paragraph `paragraph` (`w:pPr/w:numPr`).
    fn list_reference(&self, paragraph: NodeKey) -> Option<NodeKey> {
        w_child(&self.part, paragraph, "pPr")
            .and_then(|properties| w_child(&self.part, properties, "numPr"))
    }

    /// The value of the child `w:{local}` of the list reference `reference`.
    fn reference_value(&self, reference: Option<NodeKey>, local: &str) -> Option<&str> {
        reference
            .and_then(|reference| w_child(&self.part, reference, local))
            .and_then(|child| self.part.attribute(child, Some(W), "val"))
    }

    /// The level of the list of `paragraph`, by its own list reference and its style; `None`
    /// for a paragraph in no list.
    fn list_level(&self, paragraph: NodeKey) -> Option<u8> {
        let reference = self.list_reference(paragraph);
        let own_level = self
            .reference_value(reference, "ilvl")
            .and_then(|level| level.parse::<u8>().ok());
        match self.reference_value(reference, "numId") {
            Some("0") => None,
            Some(_) => Some(
                own_level
                    .or_else(|| self.style_list(paragraph))
                    .unwrap_or(0),
            ),
            None => self
                .style_list(paragraph)
                .map(|level| own_level.unwrap_or(level)),
        }
    }

    /// Puts `paragraph` at the level of the list of `list`, or takes it out of its list for
    /// `None`: a paragraph whose style puts it in a list takes the list `0`, which is none.
    fn set_list(&mut self, paragraph: NodeKey, list: Option<ListPlace>) -> Result<(), Refusal> {
        check_unlocked(&self.part, paragraph)?;
        match list {
            Some(place) => {
                let properties = self.paragraph_properties(paragraph)?;
                let reference = self.ensure_child(properties, PARAGRAPH, "numPr")?;
                let (level, id) = (place.level.to_string(), place.list.to_string());
                self.set_child(reference, LIST_REFERENCE, "ilvl", &[("val", &level)])?;
                self.set_child(reference, LIST_REFERENCE, "numId", &[("val", &id)])?;
            }
            None if self.style_list(paragraph).is_some() => {
                let properties = self.paragraph_properties(paragraph)?;
                let reference = self.ensure_child(properties, PARAGRAPH, "numPr")?;
                self.remove_children(reference, &["ilvl"])?;
                self.set_child(reference, LIST_REFERENCE, "numId", &[("val", "0")])?;
            }
            None => {
                if let Some(reference) = self.list_reference(paragraph) {
                    self.remove(reference)?;
                }
                self.remove_empty_paragraph_properties(paragraph)?;
            }
        }
        self.changes
            .record(BlockChange::Changed { node: paragraph });
        Ok(())
    }

    /// Moves `paragraph`, when it is in a list, by `levels` levels within the levels of a list.
    fn change_level(&mut self, paragraph: NodeKey, levels: i8) -> Result<(), Refusal> {
        let Some(level) = self.list_level(paragraph) else {
            return Ok(());
        };
        let moved = usize::from(level)
            .saturating_add_signed(isize::from(levels))
            .min(LIST_LEVELS - 1);
        let moved = u8::try_from(moved).unwrap_or(level);
        if moved == level {
            return Ok(());
        }
        check_unlocked(&self.part, paragraph)?;
        let properties = self.paragraph_properties(paragraph)?;
        let reference = self.ensure_child(properties, PARAGRAPH, "numPr")?;
        let value = moved.to_string();
        self.set_child(reference, LIST_REFERENCE, "ilvl", &[("val", &value)])?;
        self.changes
            .record(BlockChange::Changed { node: paragraph });
        Ok(())
    }

    /// Adds the numbering part beside the main part, with its relationship and its content
    /// type, and gives its name.
    pub(super) fn add_numbering(&mut self) -> Result<String, Refusal> {
        let folder = self
            .parts
            .main()
            .rsplit_once('/')
            .map_or("", |(folder, _)| folder)
            .to_owned();
        let name = if folder.is_empty() {
            "numbering.xml".to_owned()
        } else {
            format!("{folder}/numbering.xml")
        };
        let name = if self.parts.holds(&name) {
            self.parts.free_name(&folder, "numbering", "xml")
        } else {
            name
        };
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<w:numbering xmlns:w=\"{W}\"></w:numbering>"
        );
        self.parts.add_xml(&name, &xml)?;
        self.parts.ensure_override(&name, NUMBERING_TYPE)?;
        self.parts.add_relationship("numbering", &name, false)?;
        Ok(name)
    }

    /// Adds the list `list` to the numbering part, made when the source has none: an abstract
    /// list after the last one and a list of it after the last list, each with the first ID
    /// above those of its kind. Gives the new list's ID.
    fn new_list(&mut self, list: &ListDefinition) -> Result<u32, Refusal> {
        let name = match self.numbering_name() {
            Some(name) => name,
            None => self.add_numbering()?,
        };
        let part = self.parts.xml(&name).ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        let largest = |local: &str, attribute: &str| {
            part.children(root)
                .filter(|child| part.is(*child, W, local))
                .filter_map(|child| {
                    part.attribute(child, Some(W), attribute)?
                        .parse::<u32>()
                        .ok()
                })
                .max()
        };
        let abstract_id = largest("abstractNum", "abstractNumId").map_or(0, |id| id + 1);
        let id = largest("num", "numId").map_or(1, |id| id + 1);
        let name_of_list = part
            .qualified_name(root, W, "abstractNum")
            .ok_or_else(|| Refusal::Xml(f_office_xml::Error::UnboundNamespace(W.to_owned())))?;
        let w = w_prefix(&name_of_list)?;
        let abstract_markup = abstract_list(&w, abstract_id, list);
        let list_markup = format!(
            r#"<{w}num {w}numId="{id}"><{w}abstractNumId {w}val="{abstract_id}"/></{w}num>"#
        );
        let part = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        let place = |part: &f_office_xml::XmlPart, locals: &[&str]| {
            part.children(root)
                .position(|child| locals.iter().any(|local| part.is(child, W, local)))
                .unwrap_or_else(|| part.child_count(root))
        };
        let at = place(part, &["num", "numIdMacAtCleanup"]);
        part.replace_children(root, at..at, &abstract_markup)?;
        let at = place(part, &["numIdMacAtCleanup"]);
        part.replace_children(root, at..at, &list_markup)?;
        Ok(id)
    }
}

/// The markup of the abstract list `id` of the levels of `list`, whose elements and attributes
/// take the prefix `w` (with its colon).
fn abstract_list(w: &str, id: u32, list: &ListDefinition) -> String {
    let mut markup = format!(
        r#"<{w}abstractNum {w}abstractNumId="{id}"><{w}multiLevelType {w}val="hybridMultilevel"/>"#
    );
    for (index, level) in list.levels.iter().enumerate() {
        let font = level.font.as_deref().map_or_else(String::new, |font| {
            let font = escaped(font);
            format!(
                r#"<{w}rPr><{w}rFonts {w}ascii="{font}" {w}hAnsi="{font}" {w}hint="default"/></{w}rPr>"#
            )
        });
        let _ = write!(
            markup,
            concat!(
                r#"<{w}lvl {w}ilvl="{index}"><{w}start {w}val="{start}"/><{w}numFmt {w}val="{format}"/>"#,
                r#"<{w}lvlText {w}val="{text}"/><{w}lvlJc {w}val="left"/>"#,
                r#"<{w}pPr><{w}ind {w}left="{indent}" {w}hanging="{hanging}"/></{w}pPr>{font}</{w}lvl>"#
            ),
            w = w,
            index = index,
            start = level.start,
            format = escaped(&level.format),
            text = escaped(&level.text),
            indent = level.indent,
            hanging = level.hanging,
            font = font,
        );
    }
    let _ = write!(markup, "</{w}abstractNum>");
    markup
}
