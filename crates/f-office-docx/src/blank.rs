//! The blank document (**Blank document**): the parts of a new DOCX file with one empty
//! paragraph and one section with its page and its margins, and the styles, settings, font
//! table and lists that a new document starts from. These are F-Office's own starting values,
//! as a template has them, and not numbers of Word's layout.

use std::fmt::{self, Write as _};

use f_office_opc::{
    CONTENT_TYPES_NAMESPACE, CONTENT_TYPES_PART, RELATIONSHIPS_NAMESPACE, WriteError,
};
use f_office_units::Length;

use crate::ns::{A, PIC, R, W, WP};

/// The font of the text of a blank document.
const FONT: &str = "Arial";

/// The XML declaration that starts each XML part.
pub(crate) const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

/// The start of the content type of each WordprocessingML part, before its kind.
pub(crate) const WORD_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

/// The main document part.
const DOCUMENT: &str = "word/document.xml";

/// The parts that the main document part names besides itself, each with the kind that its
/// content type and its relationship type end with, and its relationship ID.
const WORD_PARTS: [(&str, &str, &str); 4] = [
    ("styles.xml", "styles", "rId1"),
    ("settings.xml", "settings", "rId2"),
    ("fontTable.xml", "fontTable", "rId3"),
    ("numbering.xml", "numbering", "rId4"),
];

/// The cell margins of the default table style, each side with its width in twips.
const TABLE_CELL_MARGINS: [(&str, &str); 4] = [
    ("top", "0"),
    ("left", "108"),
    ("bottom", "0"),
    ("right", "108"),
];

/// The borders of the style `TableGrid`, each a single line of half a point.
const TABLE_GRID_BORDERS: [&str; 6] = ["top", "left", "bottom", "right", "insideH", "insideV"];

/// The three heading styles, each with its level, its outline level and its font size in half
/// points.
const HEADINGS: [(&str, &str, &str); 3] = [("1", "0", "32"), ("2", "1", "26"), ("3", "2", "24")];

/// The nine levels of the lists, from the first, each with the bullet of the bullet list, the
/// number format of the numbered list, and the left indent in twips, half an inch more at each
/// level. The first line of each level hangs out by [`LIST_HANGING`].
pub(crate) const LIST_LEVELS: [(&str, &str, &str); 9] = [
    ("\u{2022}", "decimal", "720"),
    ("\u{25E6}", "lowerLetter", "1440"),
    ("\u{25AA}", "lowerRoman", "2160"),
    ("\u{2022}", "decimal", "2880"),
    ("\u{25E6}", "lowerLetter", "3600"),
    ("\u{25AA}", "lowerRoman", "4320"),
    ("\u{2022}", "decimal", "5040"),
    ("\u{25E6}", "lowerLetter", "5760"),
    ("\u{25AA}", "lowerRoman", "6480"),
];

/// How far the first line of each list level hangs out, in twips: a quarter of an inch.
pub(crate) const LIST_HANGING: &str = "360";

/// The size of the paper of a blank document, upright.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PageSize {
    /// A4 of ISO 216, 210 by 297 mm.
    #[default]
    A4,
    /// US Letter, 8.5 by 11 in.
    Letter,
}

impl PageSize {
    /// The width and the height of the upright page, as universal measures.
    const fn measures(self) -> [&'static str; 2] {
        match self {
            Self::A4 => ["210mm", "297mm"],
            Self::Letter => ["8.5in", "11in"],
        }
    }

    /// The width and the height of the upright page, in whole twips.
    fn twips(self) -> [i64; 2] {
        self.measures().map(|measure| {
            // Each measure of the table reads; a width of 0 would leave no room for text.
            measure
                .parse::<Length>()
                .map_or(0, |length| length.div_round(Length::UNITS_PER_TWIP).units())
        })
    }
}

/// What a blank document has: its page, whether the page lies on its side, and the margins on
/// its four sides. The default is an upright A4 page with margins of 1 in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BlankDocument {
    /// The size of the paper.
    pub page: PageSize,
    /// Whether the page lies on its side, wider than it is tall.
    pub landscape: bool,
    /// The margin on each side of the page, which the section writes in whole twips.
    pub margins: Length,
}

impl Default for BlankDocument {
    fn default() -> Self {
        Self {
            page: PageSize::A4,
            landscape: false,
            margins: Length::from_units(Length::UNITS_PER_INCH),
        }
    }
}

/// Why a blank document could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlankError {
    /// The margins are below zero, or leave no room for text on the page.
    Margins,
    /// The package could not be written.
    Write(WriteError),
}

impl fmt::Display for BlankError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Margins => {
                "the margins are below zero or leave no room for text: give margins from 0 to \
                 less than half the width and the height of the page"
            }
            Self::Write(_) => "the package could not be written",
        })
    }
}

impl std::error::Error for BlankError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Margins => None,
            Self::Write(error) => Some(error),
        }
    }
}

impl BlankDocument {
    /// The parts of the package, each with its name, in the order of the package: the content
    /// types, the package's relationships, the main document part with one empty paragraph and
    /// its section, the main document part's relationships, and the styles, settings, font table
    /// and numbering parts.
    ///
    /// # Errors
    ///
    /// Returns [`BlankError::Margins`] when the margins are below zero or leave no room for text.
    pub fn parts(&self) -> Result<Vec<(&'static str, String)>, BlankError> {
        let [width, height] = self.page.twips();
        let (width, height) = if self.landscape {
            (height, width)
        } else {
            (width, height)
        };
        let margin = self.margins.div_round(Length::UNITS_PER_TWIP).units();
        let room = |side: i64| margin.checked_mul(2).is_some_and(|both| both < side);
        if margin < 0 || !room(width) || !room(height) {
            return Err(BlankError::Margins);
        }
        let orient = if self.landscape {
            r#" w:orient="landscape""#
        } else {
            ""
        };
        let section = format!(
            r#"<w:sectPr><w:pgSz w:w="{width}" w:h="{height}"{orient}/><w:pgMar w:top="{margin}" w:right="{margin}" w:bottom="{margin}" w:left="{margin}" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:space="720"/><w:docGrid w:linePitch="360"/></w:sectPr>"#
        );
        let document = format!(
            r#"{DECLARATION}<w:document xmlns:w="{W}" xmlns:r="{R}" xmlns:wp="{WP}" xmlns:a="{A}" xmlns:pic="{PIC}"><w:body><w:p/>{section}</w:body></w:document>"#
        );
        let mut parts = vec![
            (CONTENT_TYPES_PART, content_types()),
            (
                "_rels/.rels",
                relationships(&[("rId1", "officeDocument", DOCUMENT)]),
            ),
            (DOCUMENT, document),
        ];
        let named: Vec<(&str, &str, &str)> = WORD_PARTS
            .iter()
            .map(|&(target, kind, id)| (id, kind, target))
            .collect();
        parts.push(("word/_rels/document.xml.rels", relationships(&named)));
        parts.push(("word/styles.xml", styles()));
        parts.push(("word/settings.xml", settings()));
        parts.push(("word/fontTable.xml", font_table()));
        parts.push(("word/numbering.xml", numbering()));
        Ok(parts)
    }
}

/// The content types part: the defaults of relationships parts and of XML parts, and the main
/// document part and each part that it names.
fn content_types() -> String {
    let mut overrides = format!(
        r#"<Override PartName="/{DOCUMENT}" ContentType="{WORD_TYPE}.document.main+xml"/>"#
    );
    for (target, kind, _) in WORD_PARTS {
        let _ = write!(
            overrides,
            r#"<Override PartName="/word/{target}" ContentType="{WORD_TYPE}.{kind}+xml"/>"#
        );
    }
    format!(
        r#"{DECLARATION}<Types xmlns="{CONTENT_TYPES_NAMESPACE}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{overrides}</Types>"#
    )
}

/// A relationships part of `relationships`, each its ID, the kind that its type ends with, and
/// its target.
fn relationships(relationships: &[(&str, &str, &str)]) -> String {
    let mut elements = String::new();
    for (id, kind, target) in relationships {
        let _ = write!(
            elements,
            r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#
        );
    }
    format!(
        r#"{DECLARATION}<Relationships xmlns="{RELATIONSHIPS_NAMESPACE}">{elements}</Relationships>"#
    )
}

/// Formats a `<w:style>` element with optional `w:default="1"` and optional extra attributes
/// (such as ` xmlns:w="..."` when splicing into a part that uses a default namespace).
pub(crate) fn format_style_element(
    kind: &str,
    id: &str,
    name: &str,
    default: bool,
    ns_attr: &str,
    content: &str,
) -> String {
    let default_attr = if default { r#" w:default="1""# } else { "" };
    format!(
        r#"<w:style{ns_attr} w:type="{kind}"{default_attr} w:styleId="{id}"><w:name w:val="{name}"/>{content}</w:style>"#
    )
}

/// Inner XML of the built-in `Title` paragraph style.
pub(crate) fn title_style_content() -> &'static str {
    r#"<w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="10"/><w:qFormat/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr><w:rPr><w:kern w:val="28"/><w:sz w:val="56"/><w:szCs w:val="56"/></w:rPr>"#
}

/// Inner XML of the built-in `Subtitle` paragraph style.
pub(crate) fn subtitle_style_content() -> &'static str {
    r#"<w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="11"/><w:qFormat/><w:pPr><w:spacing w:after="160"/></w:pPr><w:rPr><w:sz w:val="28"/><w:szCs w:val="28"/></w:rPr>"#
}

/// Inner XML of the built-in `ListBullet` paragraph style.
pub(crate) fn list_bullet_style_content() -> &'static str {
    r#"<w:basedOn w:val="Normal"/><w:uiPriority w:val="34"/><w:qFormat/><w:pPr><w:ind w:left="720" w:hanging="360"/><w:contextualSpacing/></w:pPr>"#
}

/// Inner XML of the built-in `DefaultParagraphFont` character style, the default character
/// style.
pub(crate) const fn default_paragraph_font_content() -> &'static str {
    r#"<w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/>"#
}

/// Inner XML of the built-in `Hyperlink` character style: underlined text of the theme's color
/// of hyperlinks.
pub(crate) const fn hyperlink_style_content() -> &'static str {
    r#"<w:basedOn w:val="DefaultParagraphFont"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr><w:color w:val="0563C1" w:themeColor="hyperlink"/><w:u w:val="single"/></w:rPr>"#
}

/// Inner XML of the built-in `TableNormal` table style, the default table style.
pub(crate) fn table_normal_style_content() -> String {
    let mut margins = String::new();
    for (side, width) in TABLE_CELL_MARGINS {
        let _ = write!(margins, r#"<w:{side} w:w="{width}" w:type="dxa"/>"#);
    }
    format!(
        r#"<w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar>{margins}</w:tblCellMar></w:tblPr>"#
    )
}

/// Inner XML of the built-in `TableGrid` table style: single lines of half a point around
/// each cell, and single line spacing with no space after a paragraph.
pub(crate) fn table_grid_style_content() -> String {
    let mut borders = String::new();
    for side in TABLE_GRID_BORDERS {
        let _ = write!(
            borders,
            r#"<w:{side} w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#
        );
    }
    format!(
        r#"<w:basedOn w:val="TableNormal"/><w:uiPriority w:val="39"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:tblPr><w:tblBorders>{borders}</w:tblBorders></w:tblPr>"#
    )
}

/// Inner XML of a built-in `Heading{N}` paragraph style.
pub(crate) fn heading_style_content(outline: &str, size: &str) -> String {
    format!(
        r#"<w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="{outline}"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr>"#
    )
}

/// Formats a 9-level `<w:abstractNum>` element for either bullets (`bullet = true`) or decimal
/// numbering (`bullet = false`).
pub(crate) fn format_abstract_num(id: u32, bullet: bool, ns_attr: &str) -> String {
    let mut levels = String::new();
    for (at, (glyph, num_fmt, left)) in LIST_LEVELS.into_iter().enumerate() {
        if bullet {
            let _ = write!(
                levels,
                r#"<w:lvl w:ilvl="{at}"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="{glyph}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{left}" w:hanging="{LIST_HANGING}"/></w:pPr></w:lvl>"#
            );
        } else {
            let _ = write!(
                levels,
                r#"<w:lvl w:ilvl="{at}"><w:start w:val="1"/><w:numFmt w:val="{num_fmt}"/><w:lvlText w:val="%{}."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{left}" w:hanging="{LIST_HANGING}"/></w:pPr></w:lvl>"#,
                at + 1
            );
        }
    }
    format!(
        r#"<w:abstractNum{ns_attr} w:abstractNumId="{id}"><w:multiLevelType w:val="hybridMultilevel"/>{levels}</w:abstractNum>"#
    )
}

/// The styles part: the document defaults of 11 pt text in [`FONT`], and the styles `Normal`,
/// `Title`, `Heading1` to `Heading3`, `Caption`, `ListParagraph` and `TableGrid`, with the
/// default character, table and numbering styles. The first style of each type is the default
/// of its type.
fn styles() -> String {
    let mut styles = format!(
        r#"{DECLARATION}<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{FONT}" w:eastAsia="{FONT}" w:hAnsi="{FONT}" w:cs="{FONT}"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>"#
    );
    let mut types: Vec<&str> = Vec::new();
    let mut add = |kind: &'static str, id: &str, name: &str, content: &str| {
        let is_default = !types.contains(&kind);
        if is_default {
            types.push(kind);
        }
        styles.push_str(&format_style_element(
            kind, id, name, is_default, "", content,
        ));
    };
    let after_normal = r#"<w:basedOn w:val="Normal"/><w:next w:val="Normal"/>"#;
    let hidden = "<w:semiHidden/><w:unhideWhenUsed/>";
    add("paragraph", "Normal", "Normal", "<w:qFormat/>");
    add("paragraph", "Title", "Title", title_style_content());
    for (level, outline, size) in HEADINGS {
        add(
            "paragraph",
            &format!("Heading{level}"),
            &format!("heading {level}"),
            &heading_style_content(outline, size),
        );
    }
    add(
        "paragraph",
        "Caption",
        "caption",
        &format!(
            r#"{after_normal}<w:uiPriority w:val="35"/><w:qFormat/><w:pPr><w:spacing w:after="200" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:i/><w:iCs/><w:sz w:val="18"/><w:szCs w:val="18"/></w:rPr>"#
        ),
    );
    add(
        "paragraph",
        "ListParagraph",
        "List Paragraph",
        r#"<w:basedOn w:val="Normal"/><w:uiPriority w:val="34"/><w:qFormat/><w:pPr><w:ind w:left="720"/><w:contextualSpacing/></w:pPr>"#,
    );
    add(
        "character",
        "DefaultParagraphFont",
        "Default Paragraph Font",
        default_paragraph_font_content(),
    );
    add(
        "table",
        "TableNormal",
        "Normal Table",
        &table_normal_style_content(),
    );
    add(
        "table",
        "TableGrid",
        "Table Grid",
        &table_grid_style_content(),
    );
    add(
        "numbering",
        "NoList",
        "No List",
        &format!(r#"<w:uiPriority w:val="99"/>{hidden}"#),
    );
    styles.push_str("</w:styles>");
    styles
}

/// The settings part: the default tab stops every half inch, and compatibility mode 15.
fn settings() -> String {
    format!(
        r#"{DECLARATION}<w:settings xmlns:w="{W}"><w:zoom w:percent="100"/><w:defaultTabStop w:val="720"/><w:characterSpacingControl w:val="doNotCompress"/><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
    )
}

/// The font table part, which describes [`FONT`].
fn font_table() -> String {
    format!(
        r#"{DECLARATION}<w:fonts xmlns:w="{W}"><w:font w:name="{FONT}"><w:panose1 w:val="020B0604020202020204"/><w:charset w:val="00"/><w:family w:val="swiss"/><w:pitch w:val="variable"/></w:font></w:fonts>"#
    )
}

/// The numbering part: the bullet list, `w:numId` 1, and the numbered list, `w:numId` 2, each
/// an abstract list of the levels of [`LIST_LEVELS`].
fn numbering() -> String {
    format!(
        r#"{DECLARATION}<w:numbering xmlns:w="{W}">{}{}<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#,
        format_abstract_num(0, true, ""),
        format_abstract_num(1, false, "")
    )
}
