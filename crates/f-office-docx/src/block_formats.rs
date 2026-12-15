//! The formatting of the text blocks (**Block format**): for each paragraph and table of the
//! body and of the header and footer parts, what Word's formatting panes report of it, after
//! the cascade of the styles, the list levels and the direct properties that the layout uses,
//! without the layout: the paragraph's alignment, indents, spacing and breaks, the font of its
//! text and of each run, its list and label, and a table's style, borders, merges and fills.

use std::num::NonZeroUsize;

use f_office_fonts::SymbolFont;
use f_office_opc::Package;
use f_office_units::Length;
use f_office_xml::Document as Xml;

use crate::body::{Block, Content, Paragraph};
use crate::cascade::{self, Cascaded};
use crate::numbering::{Label, Numbering};
use crate::props::{
    Alignment, Border, BorderStyle, Borders, Color, FirstLineChars, Highlight, HighlightColor,
    LineSpacing, ParaProps, RunProps, Strike, Underline, VerticalAlign,
};
use crate::quirks::Quirks;
use crate::styles::{Settings, Styles, TableStyle, Theme};
use crate::table::{Merge, Table, TableBorders};
use crate::text::{ShaperSettings, requested_family};
use crate::text_blocks::{
    Address, AddressStep, PICTURE_MARKER, TextBlock, number, push_content_text, story_text_blocks,
};
use crate::{Error, Options, ParsedDocx};

/// The formatting of the text blocks of a document, with the look of a paragraph that has no
/// properties of its own, against which a reader can tell what a paragraph sets.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BlockFormats {
    /// The ID of the default paragraph style, which a paragraph without a style of its own
    /// takes, if the styles part names one.
    pub default_style: Option<String>,
    /// The format of a paragraph of the default paragraph style with no properties of its own:
    /// the document defaults and that style. It has no spans and no list.
    pub defaults: ParagraphFormat,
    /// The paragraphs and tables of the body, then those of each header part and of each footer
    /// part that a section names, in the order of their stories (`h1`, `h2`, ..., `f1`, ...),
    /// each in the order of its story.
    pub blocks: Vec<FormattedBlock>,
}

/// A paragraph or a table with its format.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FormattedBlock {
    /// The block: its address, its kind with its style and text, and its source span in its
    /// part, with no pages.
    pub block: TextBlock,
    /// The name of the part that holds it, such as `word/document.xml` or `word/header1.xml`.
    pub part: String,
    /// The path of its element in that part, such as `w:hdr/w:p[2]`, as a patch operation
    /// takes it; none for a block without a source span and for an element whose namespace the
    /// part's root element declares no prefix for.
    pub path: Option<String>,
    /// Its format.
    pub format: BlockFormat,
}

/// The format of a paragraph or of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlockFormat {
    /// A paragraph's.
    Paragraph(Box<ParagraphFormat>),
    /// A table's. The paragraphs of its cells follow it as blocks of their own.
    Table(TableFormat),
}

/// The format of a paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParagraphFormat {
    /// The name, as the styles part writes it (`w:name`), such as `heading 1`, of the style
    /// whose formatting it takes: the style that its `w:pStyle` names, or the default paragraph
    /// style where it names none or where the target takes that one for the ID that it names,
    /// such as an ID of no paragraph style.
    pub style_name: Option<String>,
    /// Its paragraph formatting.
    pub look: ParagraphLook,
    /// The font that its styles give its text, before the properties of a run.
    pub font: FontLook,
    /// Its text in spans of one font each, in order: their texts joined are the paragraph's
    /// text. A field that shows a value, such as `PAGE`, is a span of its own.
    pub spans: Vec<TextSpan>,
    /// The list that numbers it, if any.
    pub list: Option<ListItem>,
}

/// A paragraph's formatting as Word's Paragraph dialog shows it (**Paragraph look**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean is one check box of Word's Paragraph dialog"
)]
pub struct ParagraphLook {
    /// Its alignment as its properties give it (`w:jc`), from the start of its lines, which is
    /// the right side of a right-to-left paragraph: [`Self::alignment_name`] names it on the
    /// page.
    pub alignment: Alignment,
    /// Whether its lines are distributed (`w:jc="distribute"`): justified, the last line too,
    /// with its alignment [`Alignment::Both`].
    pub distributed: bool,
    /// Whether it runs from right to left (`w:bidi`).
    pub right_to_left: bool,
    /// The left indent: the start of its first line where it has a hanging indent, as Word
    /// reports it.
    pub left: Indent,
    /// The right indent.
    pub right: Indent,
    /// The first line's indent from the left indent: below zero for a hanging indent.
    pub first_line: Indent,
    /// The space above it.
    pub before: Spacing,
    /// The space below it.
    pub after: Spacing,
    /// Its line spacing.
    pub line: LineSpacing,
    /// Whether it starts on a new page (`w:pageBreakBefore`).
    pub page_break_before: bool,
    /// Whether it stays on the page of the next paragraph (`w:keepNext`).
    pub keep_with_next: bool,
    /// Whether its lines stay on one page (`w:keepLines`).
    pub keep_lines_together: bool,
    /// Whether its first and last lines never stand alone on a page (`w:widowControl`).
    pub widow_control: bool,
    /// Whether the space between it and a paragraph of the same style is left out
    /// (`w:contextualSpacing`).
    pub contextual_spacing: bool,
    /// The fill behind it, or none.
    pub shading: Option<[u8; 3]>,
    /// The sides of its borders that its properties set (top, left, bottom, right or between),
    /// each with its line, or none for a side set to no line.
    pub borders: Vec<(BorderSide, Option<BorderLine>)>,
}

impl ParagraphLook {
    /// The alignment as Word's Paragraph dialog names it, by the side of the page that the
    /// lines align to: `left`, `centered`, `right`, `justified`, `distributed` or
    /// `thai distributed`. The start of a right-to-left paragraph is its right side.
    #[must_use]
    pub const fn alignment_name(&self) -> &'static str {
        if self.distributed {
            return "distributed";
        }
        let (start, end) = if self.right_to_left {
            ("right", "left")
        } else {
            ("left", "right")
        };
        match self.alignment {
            Alignment::Start => start,
            Alignment::Center => "centered",
            Alignment::End => end,
            Alignment::Both => "justified",
            Alignment::ThaiDistribute => "thai distributed",
        }
    }
}

/// An indent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Indent {
    /// A length.
    Length(Length),
    /// A number of characters, in hundredths (`w:leftChars` and the others), whose length
    /// depends on the size of the text.
    Characters(i32),
}

/// The space above or below a paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Spacing {
    /// A length.
    Length(Length),
    /// A number of lines, in hundredths (`w:beforeLines`, `w:afterLines`).
    Lines(i32),
    /// The space that Word chooses, as for HTML (`w:beforeAutospacing`).
    Auto,
}

/// The font of some text as Word's Font dialog shows it (**Font look**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean is one check box of Word's Font dialog"
)]
pub struct FontLook {
    /// The font that the properties name for Latin text (`w:ascii`, or the theme's font that
    /// it names), or none where they name none. The face that draws it depends on the fonts
    /// that the host has.
    pub name: Option<String>,
    /// The size.
    pub size: Length,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// The underline.
    pub underline: Underline,
    /// The line through the text.
    pub strike: Strike,
    /// The color, or none for automatic.
    pub color: Option<[u8; 3]>,
    /// The highlight's color, or none.
    pub highlight: Option<HighlightColor>,
    /// The place of the text: on the baseline, superscript or subscript.
    pub vertical: VerticalAlign,
    /// All capitals (`w:caps`).
    pub caps: bool,
    /// Small capitals (`w:smallCaps`).
    pub small_caps: bool,
    /// Hidden (`w:vanish`).
    pub hidden: bool,
}

/// A part of a paragraph's text in one font (**Text span**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextSpan {
    /// The text, as the paragraph's text gives it.
    pub text: String,
    /// Its font: its paragraph's, with its run's character style and properties.
    pub font: FontLook,
    /// For the value of a field, the field's kind.
    pub field: Option<FieldKind>,
}

/// The kind of a field whose value a text span shows: the first word of its code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FieldKind {
    /// `PAGE`, the number of the page.
    Page,
    /// `NUMPAGES`, the number of pages.
    NumPages,
    /// `DATE`, and `TIME` too: a date or a time.
    Date,
    /// `DOCPROPERTY`, a property of the document.
    DocProperty,
    /// `FILENAME`, the name of the file.
    FileName,
    /// `STYLEREF`, the text of the nearest paragraph of a style.
    StyleRef,
    /// `PAGEREF`, the page of a bookmark.
    PageRef,
    /// `REF`, the text or the number of a bookmark.
    Ref,
    /// `IF`, the text of a comparison's branch.
    If,
}

impl FieldKind {
    /// The kind's name as the field's code writes it, such as `PAGE` or `NUMPAGES`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Page => "PAGE",
            Self::NumPages => "NUMPAGES",
            Self::Date => "DATE",
            Self::DocProperty => "DOCPROPERTY",
            Self::FileName => "FILENAME",
            Self::StyleRef => "STYLEREF",
            Self::PageRef => "PAGEREF",
            Self::Ref => "REF",
            Self::If => "IF",
        }
    }
}

/// The list of a numbered paragraph and its label.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListItem {
    /// The list's ID (`w:numId`).
    pub list: std::num::NonZeroU32,
    /// The level, from 0 (`w:ilvl`).
    pub level: usize,
    /// The label as Word shows it, such as `1.` or `•`, the character that a symbol font's
    /// code stands for, and `{PICTURE}` for a picture bullet. None in a header or a footer,
    /// whose labels count on from the body's text on the page that shows them, which only the
    /// layout gives.
    pub label: Option<String>,
}

/// The format of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TableFormat {
    /// The ID of its table style, as its `w:tblStyle` names it, if it names one.
    pub style: Option<String>,
    /// The name of its table style as the styles part writes it: of the style that its
    /// `w:tblStyle` names where the part defines it, and else of the default table style.
    pub style_name: Option<String>,
    /// The sides of its borders that its style and its own properties set (top, left, bottom,
    /// right, inside horizontal or inside vertical), each with its line, or none for a side set
    /// to no line.
    pub borders: Vec<(BorderSide, Option<BorderLine>)>,
    /// Its cells, row by row.
    pub cells: Vec<CellFormat>,
}

/// The format of a table cell.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CellFormat {
    /// Its address, such as `t1/r2/c3`.
    pub address: Address,
    /// The number of grid columns that it spans (`w:gridSpan`).
    pub columns: NonZeroUsize,
    /// Its vertical merge (`w:vMerge`), or none.
    pub merge: Option<Merge>,
    /// Its fill: its own, or else that of its table style's regions, or none.
    pub shading: Option<[u8; 3]>,
    /// The sides of its borders that it sets itself (`w:tcBorders`), as
    /// [`TableFormat::borders`] gives them.
    pub borders: Vec<(BorderSide, Option<BorderLine>)>,
}

/// A side of a paragraph's borders (`w:pBdr`), or of a table's or a cell's (`w:tblBorders`,
/// `w:tcBorders`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BorderSide {
    /// The top side.
    Top,
    /// The left side.
    Left,
    /// The bottom side.
    Bottom,
    /// The right side.
    Right,
    /// The line between paragraphs of a group with the same borders (`w:between`).
    Between,
    /// The lines between a table's rows (`w:insideH`).
    InsideHorizontal,
    /// The lines between a table's columns (`w:insideV`).
    InsideVertical,
}

impl BorderSide {
    /// The side's name in snake case: `top`, `left`, `bottom`, `right`, `between`, `inside_h`
    /// or `inside_v`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Left => "left",
            Self::Bottom => "bottom",
            Self::Right => "right",
            Self::Between => "between",
            Self::InsideHorizontal => "inside_h",
            Self::InsideVertical => "inside_v",
        }
    }
}

/// The line of a border's side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BorderLine {
    /// Its style.
    pub style: BorderStyle,
    /// Its width (`w:sz`).
    pub width: Length,
    /// Its distance from the text (`w:space`).
    pub space: Length,
    /// Its color, or none for automatic.
    pub color: Option<[u8; 3]>,
}

impl BorderLine {
    /// A line of the style `style`, `width` wide, `space` from the text, of the color `color`,
    /// or automatic for `None`.
    #[must_use]
    pub const fn new(
        style: BorderStyle,
        width: Length,
        space: Length,
        color: Option<[u8; 3]>,
    ) -> Self {
        Self {
            style,
            width,
            space,
            color,
        }
    }
}

/// Reads the formatting of the text blocks of the DOCX `package` for the target of `options`,
/// without the layout, so without fonts.
///
/// # Errors
///
/// When the package names no main document part, a part does not read or is not XML, or the
/// configuration or the target's profile does not read.
pub fn read_block_formats(package: &Package, options: &Options) -> Result<BlockFormats, Error> {
    let profile = options.profile().map_err(Error::Configuration)?;
    let parsed = ParsedDocx::parse(package, options, &profile)?;
    let mut walk = Walk {
        styles: &parsed.styles,
        settings: &parsed.settings,
        quirks: &parsed.quirks,
        theme: &parsed.theme,
        shaper: ShaperSettings::of(
            &parsed.settings,
            &parsed.quirks,
            profile.device().dot_size(),
        ),
        numbering: parsed.numbering.as_ref().clone(),
        labels: true,
        formats: Vec::new(),
    };
    let toc = parsed.body.table_of_contents.as_ref();
    let body = crate::text_blocks::text_blocks(&parsed.body.blocks, &[], (&parsed.styles, toc));
    let mut out = walk.story(&parsed.body.blocks, &body);
    let mut blocks = with_paths(package, &parsed.main, body, &mut out)?;
    // A header's or a footer's list labels count on from the body on its page.
    walk.labels = false;
    let stories = [
        (
            crate::text_addresses::named_parts(&parsed.sections, |section| &section.headers),
            AddressStep::Header as fn(NonZeroUsize) -> AddressStep,
        ),
        (
            crate::text_addresses::named_parts(&parsed.sections, |section| &section.footers),
            AddressStep::Footer,
        ),
    ];
    for (parts, step) in stories {
        for (index, part) in parts.iter().enumerate() {
            let story = story_text_blocks(&part.blocks, step(number(index + 1)), &parsed.styles);
            let mut formats = walk.story(&part.blocks, &story);
            blocks.extend(with_paths(package, &part.part, story, &mut formats)?);
        }
    }
    let defaults = walk.paragraph_format(&ParaProps::default(), None);
    Ok(BlockFormats {
        default_style: parsed.styles.default_paragraph_style().map(str::to_owned),
        defaults: ParagraphFormat {
            spans: Vec::new(),
            list: None,
            ..defaults
        },
        blocks,
    })
}

/// The blocks `blocks` of the part `part` of `package` with their formats `formats`, which
/// follow them one for one, and the paths of their elements in the part.
fn with_paths(
    package: &Package,
    part: &str,
    blocks: Vec<TextBlock>,
    formats: &mut Vec<BlockFormat>,
) -> Result<Vec<FormattedBlock>, Error> {
    let paths = element_paths(package, part, &blocks)?;
    Ok(blocks
        .into_iter()
        .zip(paths)
        .zip(formats.drain(..))
        .map(|((block, path), format)| FormattedBlock {
            block,
            part: part.to_owned(),
            path,
            format,
        })
        .collect())
}

/// The path of the element of each block of `blocks` in the part `part` of `package`, as
/// [`FormattedBlock::path`] says.
fn element_paths(
    package: &Package,
    part: &str,
    blocks: &[TextBlock],
) -> Result<Vec<Option<String>>, Error> {
    if blocks.iter().all(|block| block.source.is_none()) {
        return Ok(vec![None; blocks.len()]);
    }
    let bytes = package
        .read_part(part)
        .map_err(Error::Package)?
        .ok_or_else(|| Error::MissingPart(part.to_owned()))?;
    let xml = Xml::parse(&bytes, &package.limits().xml).map_err(Error::Xml)?;
    let root = xml.root().map_err(Error::Xml)?;
    let mut paths = crate::patch::ElementPaths::new(&xml, root);
    Ok(blocks
        .iter()
        .map(|block| paths.path(&xml.steps_to(block.source.as_ref()?.start)?))
        .collect())
}

/// The walk of the blocks of a story that gives each its format, in the order of
/// [`crate::text_blocks::text_blocks`]: a paragraph, or a table and then the blocks of its
/// cells, row by row.
struct Walk<'d> {
    styles: &'d Styles,
    settings: &'d Settings,
    quirks: &'d Quirks,
    theme: &'d Theme,
    /// The document's settings and the target's quirks that choose the family that a font
    /// slot of text asks for.
    shaper: ShaperSettings,
    /// The numbering, which counts the paragraphs of the lists in the order of the walk.
    numbering: Numbering,
    /// Whether the story's lists show their labels without the layout, as the body's do.
    labels: bool,
    /// The formats so far.
    formats: Vec<BlockFormat>,
}

impl Walk<'_> {
    /// The formats of the blocks `blocks` of a story, whose text blocks, which the formats
    /// follow one for one, are `text_blocks`.
    fn story(&mut self, blocks: &[Block], text_blocks: &[TextBlock]) -> Vec<BlockFormat> {
        self.blocks_of(blocks, None, text_blocks);
        std::mem::take(&mut self.formats)
    }

    /// Adds the formats of `blocks`, of a story or of a cell whose table style gives `cell`, in
    /// the story whose text blocks are `text_blocks`.
    fn blocks_of(
        &mut self,
        blocks: &[Block],
        cell: Option<&TableStyle>,
        text_blocks: &[TextBlock],
    ) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    let format = self.paragraph(paragraph, cell);
                    self.formats.push(BlockFormat::Paragraph(Box::new(format)));
                }
                Block::Table(table) => self.table(table, text_blocks),
            }
        }
    }

    /// The format of `paragraph`, in a cell whose table style gives `cell`, with its label,
    /// which counts it in its list.
    fn paragraph(&mut self, paragraph: &Paragraph, cell: Option<&TableStyle>) -> ParagraphFormat {
        let cascaded = cascade::paragraph(
            (self.styles, self.settings, &self.numbering),
            &paragraph.props,
            cell,
        );
        let (new, original) = cascade::counted_lists(self.styles, paragraph, cell, cascaded.list);
        let label = self.numbering.next_label(new, original);
        let list = self.list_item(&cascaded, label.as_ref());
        let spans = self.spans(paragraph, &cascaded.run);
        ParagraphFormat {
            spans,
            list,
            ..self.look_of(cascaded, paragraph.props.style.as_deref())
        }
    }

    /// The format of a paragraph whose own properties are `own`, in a cell whose table style
    /// gives `cell`, without its spans and its list, which counts nothing.
    fn paragraph_format(&self, own: &ParaProps, cell: Option<&TableStyle>) -> ParagraphFormat {
        let cascaded = cascade::paragraph((self.styles, self.settings, &self.numbering), own, cell);
        self.look_of(cascaded, own.style.as_deref())
    }

    /// The format of a paragraph with the properties `cascaded` after the cascade, whose
    /// `w:pStyle` names `style`, without its spans and its list.
    fn look_of(&self, cascaded: Cascaded, style: Option<&str>) -> ParagraphFormat {
        let Cascaded { mut props, run, .. } = cascaded;
        crate::layout::take_border_sides(self.quirks, &mut props);
        ParagraphFormat {
            style_name: self.styles.paragraph_style_name(style).map(str::to_owned),
            look: paragraph_look(&props),
            font: font_look(self.theme, &self.shaper, &run),
            spans: Vec::new(),
            list: None,
        }
    }

    /// The list item of a paragraph with the properties `cascaded`, whose label is `label`:
    /// none where its list has no level of its level, which shows no number.
    fn list_item(&self, cascaded: &Cascaded, label: Option<&Label>) -> Option<ListItem> {
        let (list, level) = cascaded.list?;
        let defined = self.numbering.level(list, level).is_some();
        let label = match label {
            Some(label) if self.labels => Some(self.label_text(label, cascaded)),
            _ if defined => None,
            _ => return None,
        };
        Some(ListItem { list, level, label })
    }

    /// The text of `label` as Word shows it: a picture bullet's marker, or its text with each
    /// code of a symbol font as the character that it stands for.
    fn label_text(&self, label: &Label, cascaded: &Cascaded) -> String {
        if label.picture {
            return PICTURE_MARKER.to_owned();
        }
        let mut props = crate::layout::mark_run_props(self.styles, &cascaded.run, &cascaded.props);
        props.apply(&label.run);
        let symbols = font_look(self.theme, &self.shaper, &props)
            .name
            .as_deref()
            .and_then(SymbolFont::of);
        match symbols {
            Some(font) => (label.text.chars())
                .map(|code| font.character(code).unwrap_or(code))
                .collect(),
            None => label.text.clone(),
        }
    }

    /// The spans of the text of `paragraph`, whose styles give its runs `base`: one for each
    /// field's value, and one for each piece of the rest in one font.
    fn spans(&self, paragraph: &Paragraph, base: &RunProps) -> Vec<TextSpan> {
        let mut spans: Vec<TextSpan> = Vec::new();
        for run in &paragraph.runs {
            let font = font_look(
                self.theme,
                &self.shaper,
                &cascade::run(self.styles, self.quirks, run, base),
            );
            for content in &run.content {
                let mut text = String::new();
                push_content_text(&mut text, content);
                if text.is_empty() {
                    continue;
                }
                let field = field_kind(content);
                match spans.last_mut() {
                    Some(last) if field.is_none() && last.field.is_none() && last.font == font => {
                        last.text.push_str(&text);
                    }
                    _ => spans.push(TextSpan {
                        text,
                        font: font.clone(),
                        field,
                    }),
                }
            }
        }
        spans
    }

    /// Adds the format of `table` and of the blocks of its cells, each cell's paragraphs with
    /// what the regions of the table style that format the cell give them, in the story whose
    /// text blocks are `text_blocks`.
    fn table(&mut self, table: &Table, text_blocks: &[TextBlock]) {
        let style = self.styles.table(table.props.style.as_deref());
        let mut borders = style.table.borders;
        borders.apply(&table.props.borders);
        let address = (text_blocks.get(self.formats.len())).map(|block| block.address.clone());
        let at = self.formats.len();
        self.formats.push(BlockFormat::Table(TableFormat {
            style: table.props.style.clone(),
            style_name: (self.styles)
                .table_style_name(table.props.style.as_deref())
                .map(str::to_owned),
            borders: table_sides(&borders),
            cells: Vec::new(),
        }));
        let mut cells = Vec::new();
        for (row_index, cell_index, cell, cell_style) in style.cell_styles(table) {
            if let Some(address) = &address {
                let address = address
                    .then(AddressStep::Row(number(row_index + 1)))
                    .then(AddressStep::Cell(number(cell_index + 1)));
                cells.push(cell_format(cell, address, &cell_style));
            }
            self.blocks_of(&cell.blocks, Some(&cell_style), text_blocks);
        }
        if let Some(BlockFormat::Table(format)) = self.formats.get_mut(at) {
            format.cells = cells;
        }
    }
}

/// The font look of text with the run properties `props` after the cascade, in a document whose
/// theme is `theme`, with the requested family of its Latin slot (`w:ascii`) that `shaper`
/// chooses.
pub(crate) fn font_look(theme: &Theme, shaper: &ShaperSettings, props: &RunProps) -> FontLook {
    let half_points = props.drawn_half_points();
    let family = |slot: Option<&crate::props::FontRef>| {
        slot.and_then(|font| requested_family(theme, shaper, font, props.east_asian_script()))
            .map(str::to_owned)
    };
    FontLook {
        name: family(props.font_ascii.as_ref()),
        size: Length::from_units(half_points * (Length::UNITS_PER_POINT / 2)),
        bold: props.bold.unwrap_or(false),
        italic: props.italic.unwrap_or(false),
        underline: props.underline.unwrap_or_default(),
        strike: props.strike.unwrap_or_default(),
        color: props.color.and_then(rgb),
        highlight: props.highlight.and_then(Highlight::color),
        vertical: props.vertical.unwrap_or(VerticalAlign::Baseline),
        caps: props.caps.unwrap_or(false),
        small_caps: props.small_caps.unwrap_or(false),
        hidden: props.hidden.unwrap_or(false),
    }
}

/// The format of the cell `cell` at `address`, whose table style gives it `style`.
fn cell_format(cell: &crate::table::Cell, address: Address, style: &TableStyle) -> CellFormat {
    use crate::props::CellShading;
    let shading = match cell.shading {
        Some(CellShading::Fill(color)) => rgb(color),
        Some(CellShading::NoFill | CellShading::AutomaticFill) => None,
        None => style.shading.and_then(rgb),
    };
    CellFormat {
        address,
        columns: cell.span,
        merge: cell.merge,
        shading,
        borders: table_sides(&cell.borders),
    }
}

/// The look of a paragraph with the properties `props` after the cascade.
fn paragraph_look(props: &ParaProps) -> ParagraphLook {
    let flags = props.flags();
    let chars = props.char_indents;
    let first = props.indent_first.unwrap_or(Length::ZERO);
    // Word reports the start of the first line of a paragraph with a hanging indent as its
    // left indent.
    let left = props.indent_left.unwrap_or(Length::ZERO) + first.min(Length::ZERO);
    let first_line = match chars.first {
        Some(FirstLineChars::FirstLine(count)) => Indent::Characters(count),
        Some(FirstLineChars::Hanging(count)) => Indent::Characters(-count),
        Some(FirstLineChars::Clear) | None => Indent::Length(first),
    };
    ParagraphLook {
        alignment: props.alignment.unwrap_or(Alignment::Start),
        distributed: props.is_distributed(),
        right_to_left: flags.bidi,
        left: characters_or(chars.left, left),
        right: characters_or(chars.right, props.indent_right.unwrap_or(Length::ZERO)),
        first_line,
        before: spacing(
            props.before,
            props.before_lines.positive(),
            flags.before_auto,
        ),
        after: spacing(props.after, props.after_lines.positive(), flags.after_auto),
        line: props.line.unwrap_or(LineSpacing::SINGLE),
        page_break_before: flags.page_break_before,
        keep_with_next: flags.keep_next,
        keep_lines_together: flags.keep_lines,
        widow_control: flags.widow_control,
        contextual_spacing: flags.contextual_spacing,
        shading: props.shading.and_then(rgb),
        borders: props
            .borders
            .as_deref()
            .map_or_else(Vec::new, paragraph_sides),
    }
}

/// An indent of `count` hundredths of a character where the count is set and not zero, and
/// else of `length`.
fn characters_or(count: Option<i32>, length: Length) -> Indent {
    match count {
        Some(count) if count != 0 => Indent::Characters(count),
        _ => Indent::Length(length),
    }
}

/// The space above or below a paragraph: of `lines` hundredths of a line where they are set,
/// else Word's choice where `auto` holds, else `length`.
fn spacing(length: Option<Length>, lines: Option<i32>, auto: bool) -> Spacing {
    match lines {
        Some(lines) => Spacing::Lines(lines),
        None if auto => Spacing::Auto,
        None => Spacing::Length(length.unwrap_or(Length::ZERO)),
    }
}

/// The sides of a paragraph's borders that are set.
fn paragraph_sides(borders: &Borders) -> Vec<(BorderSide, Option<BorderLine>)> {
    [
        (BorderSide::Top, borders.top),
        (BorderSide::Left, borders.left),
        (BorderSide::Bottom, borders.bottom),
        (BorderSide::Right, borders.right),
        (BorderSide::Between, borders.between),
    ]
    .into_iter()
    .filter_map(|(name, side)| Some((name, border_line(side?))))
    .collect()
}

/// The sides of a table's or a cell's borders that are set.
fn table_sides(borders: &TableBorders) -> Vec<(BorderSide, Option<BorderLine>)> {
    [
        (BorderSide::Top, borders.top),
        (BorderSide::Left, borders.left),
        (BorderSide::Bottom, borders.bottom),
        (BorderSide::Right, borders.right),
        (BorderSide::InsideHorizontal, borders.inside_h),
        (BorderSide::InsideVertical, borders.inside_v),
    ]
    .into_iter()
    .filter_map(|(name, side)| Some((name, side?.line().and_then(border_line))))
    .collect()
}

/// The line of `border`, or none for a side that draws no line.
fn border_line(border: Border) -> Option<BorderLine> {
    (!border.is_none()).then(|| BorderLine {
        style: border.style(),
        width: border.line_width(),
        space: border.space,
        color: rgb(border.color),
    })
}

/// The red, green and blue of `color`, or none for automatic.
const fn rgb(color: Color) -> Option<[u8; 3]> {
    match color {
        Color::Auto => None,
        Color::Rgb(rgb) => Some(rgb),
    }
}

/// The kind of the field whose value `content` shows, if it shows one.
const fn field_kind(content: &Content) -> Option<FieldKind> {
    Some(match content {
        Content::PageNumber => FieldKind::Page,
        Content::PageCount => FieldKind::NumPages,
        Content::Date(_) => FieldKind::Date,
        Content::DocProperty(_) => FieldKind::DocProperty,
        Content::FileName(_) => FieldKind::FileName,
        Content::StyleRef(_) => FieldKind::StyleRef,
        Content::PageRef(_) => FieldKind::PageRef,
        Content::NumberRef(_) => FieldKind::Ref,
        Content::If(_) => FieldKind::If,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
