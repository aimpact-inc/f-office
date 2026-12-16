//! The definitions that an edit adds to a document's parts when the document lacks them: the
//! built-in styles, and the bulleted and the numbered list of a blank document, which the source
//! finds again in its numbering part before a new list is added.

use f_office_xml::NodeKey;

use super::super::{Refusal, SourceDocument};
use super::Work;
use super::lists::{LevelDefinition, ListDefinition};
use crate::blank::{
    LIST_HANGING, LIST_LEVELS, default_paragraph_font_content, format_style_element,
    heading_style_content, hyperlink_style_content, list_bullet_style_content,
    subtitle_style_content, table_grid_style_content, table_normal_style_content,
    title_style_content,
};
use crate::kinds;
use crate::ns::{REL_NUMBERING, REL_STYLES, W};

/// A style that Word defines for every document, which an edit adds to the styles part when the
/// document lacks it: a paragraph style, the character style of hyperlinks or the table style of
/// a new table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BuiltInStyle {
    /// `Normal`, the style of a paragraph that names none.
    Normal,
    /// `Title`.
    Title,
    /// `Subtitle`.
    Subtitle,
    /// `Heading1` to `Heading6`, by the heading's level from 1 to 6.
    Heading(u8),
    /// `ListBullet`.
    ListBullet,
    /// `Hyperlink`, the character style of the text of a hyperlink.
    Hyperlink,
    /// `TableGrid`, the table style of a table that Word inserts.
    TableGrid,
}

/// The outline level and the font size in half points of each heading style, from `Heading1`.
const HEADINGS: [(&str, &str); 6] = [
    ("0", "32"),
    ("1", "26"),
    ("2", "24"),
    ("3", "22"),
    ("4", "22"),
    ("5", "20"),
];

/// The definition of a style: its type (`w:type`), its ID, its name and the content of its
/// `w:style` element.
struct Definition {
    kind: &'static str,
    id: String,
    name: String,
    content: String,
}

impl Definition {
    /// The style's `w:style` element, whose prefix `w` the attributes `declaration` bind, the
    /// default style of its type when `default` holds.
    fn markup(&self, declaration: &str, default: bool) -> String {
        format_style_element(
            self.kind,
            &self.id,
            &self.name,
            default,
            declaration,
            &self.content,
        )
    }
}

impl BuiltInStyle {
    /// The style's ID (`w:styleId`), which a paragraph names in `w:pStyle`, a run in
    /// `w:rStyle` and a table in `w:tblStyle`; none for a heading level outside 1 to 6.
    #[must_use]
    pub fn id(self) -> Option<String> {
        Some(match self {
            Self::Normal => "Normal".to_owned(),
            Self::Title => "Title".to_owned(),
            Self::Subtitle => "Subtitle".to_owned(),
            Self::Heading(level) => {
                heading(level)?;
                format!("Heading{level}")
            }
            Self::ListBullet => "ListBullet".to_owned(),
            Self::Hyperlink => "Hyperlink".to_owned(),
            Self::TableGrid => "TableGrid".to_owned(),
        })
    }

    /// The heading styles, from `Heading1`.
    pub(crate) fn headings() -> impl Iterator<Item = Self> {
        (1..=HEADINGS.len())
            .filter_map(|level| u8::try_from(level).ok())
            .map(Self::Heading)
    }

    /// The style's definition.
    fn definition(self) -> Option<Definition> {
        let id = self.id()?;
        let (kind, name, content) = match self {
            Self::Normal => ("paragraph", "Normal".to_owned(), "<w:qFormat/>".to_owned()),
            Self::Title => (
                "paragraph",
                "Title".to_owned(),
                title_style_content().to_owned(),
            ),
            Self::Subtitle => (
                "paragraph",
                "Subtitle".to_owned(),
                subtitle_style_content().to_owned(),
            ),
            Self::Heading(level) => {
                let (outline, size) = heading(level)?;
                (
                    "paragraph",
                    format!("heading {level}"),
                    heading_style_content(outline, size),
                )
            }
            Self::ListBullet => (
                "paragraph",
                "List Bullet".to_owned(),
                list_bullet_style_content().to_owned(),
            ),
            Self::Hyperlink => (
                "character",
                "Hyperlink".to_owned(),
                hyperlink_style_content().to_owned(),
            ),
            Self::TableGrid => ("table", "Table Grid".to_owned(), table_grid_style_content()),
        };
        Some(Definition {
            kind,
            id,
            name,
            content,
        })
    }

    /// The definition of the style that the style is based on, which an edit adds with it when
    /// the document lacks it: `Normal` for a paragraph style, the default character style for
    /// `Hyperlink` and the default table style for `TableGrid`.
    fn base(self) -> Option<Definition> {
        match self {
            Self::Normal => None,
            Self::Title | Self::Subtitle | Self::Heading(_) | Self::ListBullet => {
                Self::Normal.definition()
            }
            Self::Hyperlink => Some(Definition {
                kind: "character",
                id: "DefaultParagraphFont".to_owned(),
                name: "Default Paragraph Font".to_owned(),
                content: default_paragraph_font_content().to_owned(),
            }),
            Self::TableGrid => Some(Definition {
                kind: "table",
                id: "TableNormal".to_owned(),
                name: "Normal Table".to_owned(),
                content: table_normal_style_content(),
            }),
        }
    }
}

/// The outline level and the font size of the heading style of `level`, from 1 to 6.
fn heading(level: u8) -> Option<(&'static str, &'static str)> {
    HEADINGS.get(usize::from(level).checked_sub(1)?).copied()
}

impl ListDefinition {
    /// The bulleted list of a blank document: a round, a hollow and a square bullet in turn at
    /// its nine levels, each level half an inch further in with its first line hanging out a
    /// quarter of an inch.
    #[must_use]
    pub fn bullets() -> Self {
        Self::of_levels(|(bullet, _, _)| ("bullet", bullet.to_owned()))
    }

    /// The numbered list of a blank document: `1.`, `a.` and `i.` in turn at its nine levels,
    /// each level half an inch further in with its first line hanging out a quarter of an
    /// inch.
    #[must_use]
    pub fn numbers() -> Self {
        let mut level = 0;
        Self::of_levels(|(_, format, _)| {
            level += 1;
            (format, format!("%{level}."))
        })
    }

    /// The nine levels of the library's lists, each of the format and the text that `of` gives.
    fn of_levels(
        mut of: impl FnMut((&'static str, &'static str, &'static str)) -> (&'static str, String),
    ) -> Self {
        let hanging = LIST_HANGING.parse().unwrap_or_default();
        Self::new(
            LIST_LEVELS
                .into_iter()
                .map(|level| {
                    let indent = level.2.parse().unwrap_or_default();
                    let (format, text) = of(level);
                    LevelDefinition::new(format, &text, 1, (indent, hanging))
                })
                .collect(),
        )
    }
}

impl SourceDocument {
    /// The ID of the first list of the numbering part whose levels nothing overrides and whose
    /// first level has the format and the text of the first level of `list`: the list that a
    /// paragraph joins before a new list of the same definition is added. `None` when no list
    /// has them.
    #[must_use]
    pub fn list_like(&self, list: &ListDefinition) -> Option<u32> {
        let first = list.levels.first()?;
        let part = self.parts.xml(&self.parts.part_by_type(REL_NUMBERING)?)?;
        let root = part.root_element().ok()?;
        let children: Vec<NodeKey> = part.children(root).collect();
        let value = |node: NodeKey, local: &str| {
            part.children(node)
                .find(|child| part.is(*child, W, local))
                .and_then(|child| part.attribute(child, Some(W), "val"))
        };
        let alike = |abstract_id: &str| {
            children.iter().any(|node| {
                part.is(*node, W, "abstractNum")
                    && part
                        .attribute(*node, Some(W), "abstractNumId")
                        .map(str::trim)
                        == Some(abstract_id)
                    && part
                        .children(*node)
                        .find(|level| {
                            part.is(*level, W, "lvl")
                                && part.attribute(*level, Some(W), "ilvl").map(str::trim)
                                    == Some("0")
                        })
                        .is_some_and(|level| {
                            value(level, "numFmt") == Some(first.format.as_str())
                                && value(level, "lvlText") == Some(first.text.as_str())
                        })
            })
        };
        children
            .iter()
            .filter(|node| part.is(**node, W, "num"))
            .filter(|node| {
                !part
                    .children(**node)
                    .any(|child| part.is(child, W, "lvlOverride"))
            })
            .find_map(|node| {
                let id = part
                    .attribute(*node, Some(W), "numId")?
                    .trim()
                    .parse()
                    .ok()?;
                alike(value(*node, "abstractNumId")?.trim()).then_some(id)
            })
    }
}

impl Work<'_> {
    /// Adds the definition of `style` to the styles part when no style there has its ID, with
    /// the style that it is based on when that is missing too, the default style of its type
    /// when no style is; makes the styles part, with its relationship and its content type,
    /// when the source has none.
    pub(super) fn add_style(&mut self, style: BuiltInStyle) -> Result<(), Refusal> {
        let own = style.definition().ok_or(Refusal::InvalidValue)?;
        let name = match self.parts.part_by_type(REL_STYLES) {
            Some(name) => name,
            None => self.add_word_part(kinds::STYLES)?,
        };
        let part = self.parts.xml(&name).ok_or(Refusal::NoSuchPart)?;
        let root = part.root_element()?;
        let styles: Vec<_> = part
            .children(root)
            .filter(|child| part.is(*child, W, "style"))
            .collect();
        let has = |wanted: &str| {
            styles
                .iter()
                .any(|style| part.attribute(*style, Some(W), "styleId") == Some(wanted))
        };
        if has(&own.id) {
            return Ok(());
        }
        let has_default = |wanted: &str| {
            styles.iter().any(|style| {
                part.attribute(*style, Some(W), "type")
                    .unwrap_or("paragraph")
                    == wanted
                    && part
                        .attribute(*style, Some(W), "default")
                        .is_some_and(crate::on_off::on_only_for_1_or_true)
            })
        };
        let declaration = if part.qualified_name(root, W, "style").as_deref() == Some("w:style") {
            String::new()
        } else {
            format!(r#" xmlns:w="{}""#, self.parts.namespace(W))
        };
        let mut markup = String::new();
        if let Some(base) = style.base().filter(|base| !has(&base.id)) {
            markup.push_str(&base.markup(&declaration, !has_default(base.kind)));
        }
        let default = style == BuiltInStyle::Normal && !has_default(own.kind);
        markup.push_str(&own.markup(&declaration, default));
        let end = part.child_count(root);
        let part = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        part.replace_children(root, end..end, &markup)?;
        Ok(())
    }

    /// Adds an empty part of the kind `kind`, such as the styles or the settings part, beside
    /// the main part, with its relationship and its content type, and gives its name: its root
    /// element and its file take the name of its relationship type, as in Word's packages.
    pub(super) fn add_word_part(&mut self, kind: kinds::Kind) -> Result<String, Refusal> {
        let local = kind.relationship;
        let folder = self
            .parts
            .main()
            .rsplit_once('/')
            .map_or("", |(folder, _)| folder)
            .to_owned();
        let name = if folder.is_empty() {
            format!("{local}.xml")
        } else {
            format!("{folder}/{local}.xml")
        };
        let name = if self.parts.holds(&name) {
            self.parts.free_name(&folder, local, "xml")
        } else {
            name
        };
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<w:{local} xmlns:w=\"{}\"></w:{local}>",
            self.parts.namespace(W)
        );
        self.parts.add_xml(&name, &xml)?;
        self.parts.ensure_override(&name, kind.content_type)?;
        self.parts.add_relationship(local, &name, false)?;
        Ok(name)
    }
}
