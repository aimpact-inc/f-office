//! The edits of formatting: direct properties of runs and of paragraph marks set and removed,
//! direct properties of paragraphs set and removed, and the properties of one place copied to
//! a range, as the Format Painter copies them. Each writes the children of the properties in
//! the order of the schemas, keeps the children that it does not name, and removes an element
//! of properties that it leaves empty.

use f_office_units::Length;
use f_office_xml::{NodeKey, XmlPart};

use super::super::markup::{check_unlocked, w_child};
use super::super::{BlockChange, Edit, EditPosition, EditRange, Refusal};
use super::Work;
use super::order::{PARAGRAPH, PARAGRAPH_BORDERS, RUN, is_color};
use crate::ns::W;
use crate::params;
use crate::text_source::{Affinity, SourcePosition};
use crate::{
    Alignment, BorderLine, BorderSide, HighlightColor, LineSpacing, Underline, VerticalAlign,
};

/// A slot of a run's fonts (`w:rFonts`, ECMA-376 Part 1, 17.3.2.26): the font of the
/// characters of one class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FontSlot {
    /// The characters of ASCII (`w:ascii`).
    Ascii,
    /// The other characters that no other slot takes (`w:hAnsi`).
    HighAnsi,
    /// East Asian characters (`w:eastAsia`).
    EastAsian,
    /// Complex script characters (`w:cs`).
    ComplexScript,
}

impl FontSlot {
    /// The slot's attribute and the attribute of its theme font.
    const fn attributes(self) -> (&'static str, &'static str) {
        match self {
            Self::Ascii => ("ascii", "asciiTheme"),
            Self::HighAnsi => ("hAnsi", "hAnsiTheme"),
            Self::EastAsian => ("eastAsia", "eastAsiaTheme"),
            Self::ComplexScript => ("cs", "cstheme"),
        }
    }
}

/// The attributes of a run's fonts that name a font.
const FONT_ATTRIBUTES: [&str; 8] = [
    "ascii",
    "asciiTheme",
    "hAnsi",
    "hAnsiTheme",
    "eastAsia",
    "eastAsiaTheme",
    "cs",
    "cstheme",
];

/// A direct property of runs that an edit sets, or removes for `None`: the element of
/// `EG_RPrBase` (ECMA-376 Part 1, 17.3.2) that it names. An on and off property is written on
/// or off, and off overrides a style that sets it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunProperty {
    /// The character style (`w:rStyle`), by style ID.
    Style(Option<String>),
    /// The font of one slot (`w:rFonts`): a font removes the slot's theme font.
    Font(FontSlot, Option<String>),
    /// Bold (`w:b`).
    Bold(Option<bool>),
    /// Bold of complex script text (`w:bCs`).
    BoldComplexScript(Option<bool>),
    /// Italic (`w:i`).
    Italic(Option<bool>),
    /// Italic of complex script text (`w:iCs`).
    ItalicComplexScript(Option<bool>),
    /// All capitals (`w:caps`).
    Caps(Option<bool>),
    /// Small capitals (`w:smallCaps`).
    SmallCaps(Option<bool>),
    /// One line through the text (`w:strike`).
    Strike(Option<bool>),
    /// Two lines through the text (`w:dstrike`).
    DoubleStrike(Option<bool>),
    /// Hidden text (`w:vanish`).
    Hidden(Option<bool>),
    /// The color of the text (`w:color`): six hexadecimal digits of red, green and blue, or
    /// `auto`. A color removes the theme color that the element had.
    Color(Option<String>),
    /// The space after each character in twips, less than zero to condense (`w:spacing`).
    Spacing(Option<i32>),
    /// The size in half points (`w:sz`).
    Size(Option<u32>),
    /// The size of complex script text in half points (`w:szCs`).
    SizeComplexScript(Option<u32>),
    /// The highlight (`w:highlight`).
    Highlight(Option<HighlightColor>),
    /// The underline (`w:u`).
    Underline(Option<Underline>),
    /// The fill of a clear shading (`w:shd`): six hexadecimal digits, or `auto`.
    Shading(Option<String>),
    /// Superscript, subscript or the baseline (`w:vertAlign`).
    VerticalAlign(Option<VerticalAlign>),
}

/// The indent of a paragraph's first line against its other lines (`w:ind`, ECMA-376 Part 1,
/// 17.3.1.12).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FirstLine {
    /// The first line starts further in by this many twips (`w:firstLine`).
    Indent(u32),
    /// The other lines start further in than the first by this many twips (`w:hanging`).
    Hanging(u32),
}

/// A direct property of paragraphs that an edit sets, or removes for `None`: the element of
/// `CT_PPrBase` (ECMA-376 Part 1, 17.3.1) that it names, or for spacing and indents the
/// attributes of the element that it names, which keeps its other attributes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParagraphProperty {
    /// The paragraph style (`w:pStyle`), by style ID, such as a heading's style.
    Style(Option<String>),
    /// The alignment (`w:jc`).
    Alignment(Option<Alignment>),
    /// The space before the paragraph in twips (`w:spacing/@w:before`), in place of space in
    /// lines and of automatic space.
    SpaceBefore(Option<u32>),
    /// The space after the paragraph in twips (`w:spacing/@w:after`), in place of space in
    /// lines and of automatic space.
    SpaceAfter(Option<u32>),
    /// The spacing of the lines (`w:spacing/@w:line` and `@w:lineRule`).
    LineSpacing(Option<LineSpacing>),
    /// The indent of the start side in twips (`w:ind/@w:left`), in place of an indent in
    /// characters.
    IndentStart(Option<i32>),
    /// The indent of the end side in twips (`w:ind/@w:right`), in place of an indent in
    /// characters.
    IndentEnd(Option<i32>),
    /// The indent of the first line (`w:ind/@w:firstLine` or `@w:hanging`).
    FirstLine(Option<FirstLine>),
    /// Kept on one page with the next paragraph (`w:keepNext`).
    KeepNext(Option<bool>),
    /// Its lines kept on one page (`w:keepLines`).
    KeepLines(Option<bool>),
    /// Starts on a new page (`w:pageBreakBefore`).
    PageBreakBefore(Option<bool>),
    /// Widow and orphan control (`w:widowControl`).
    WidowControl(Option<bool>),
    /// No space between paragraphs of one style (`w:contextualSpacing`).
    ContextualSpacing(Option<bool>),
    /// The outline level, from 0 to 8, or 9 for body text (`w:outlineLvl`).
    OutlineLevel(Option<u8>),
    /// The border of one side (`w:pBdr`): of the top, the left, the bottom or the right side,
    /// or between paragraphs of one border. A rule under a paragraph, as Word writes a
    /// horizontal line that its border button draws, is a border of the bottom side.
    Border(BorderSide, Option<BorderLine>),
    /// The fill of a clear shading (`w:shd`): six hexadecimal digits, or `auto`.
    Shading(Option<String>),
    /// The paragraph's own tab stop (`w:tabs/w:tab`) at a place in twips from the start
    /// indent's side of the text: of a kind, which takes the place of its own stop there, or
    /// none, which removes its own stop there. A clear hides the stop that its style sets there.
    Tab(i32, Option<TabStopKind>),
}

/// The kind of a tab stop of a paragraph (`ST_TabJc`): how text lines up at it, a bar, or a
/// clear of the stop of the paragraph's style at its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TabStopKind {
    /// Text starts at the stop (`left`).
    Left,
    /// Text is centered on the stop (`center`).
    Center,
    /// Text ends at the stop (`right`).
    Right,
    /// The decimal separator sits at the stop (`decimal`).
    Decimal,
    /// A vertical line at the place, which makes no stop (`bar`).
    Bar,
    /// No stop at the place, where the paragraph's style sets one (`clear`).
    Clear,
}

impl TabStopKind {
    /// Its value of `w:tab/@w:val`.
    const fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Decimal => "decimal",
            Self::Bar => "bar",
            Self::Clear => "clear",
        }
    }
}

/// The children of a run's properties that a clear keeps: the style and the record of earlier
/// properties.
const RUN_KEPT: [&str; 2] = ["rStyle", "rPrChange"];

/// The children of a mark's properties that a clear keeps: the tracked changes of the mark,
/// its style and its record of earlier properties.
const MARK_KEPT: [&str; 6] = ["ins", "del", "moveFrom", "moveTo", "rStyle", "rPrChange"];

/// The children of a run's properties that a copy of properties keeps of its own and does not
/// take: the tracked changes of a mark and the record of earlier properties.
const RUN_OWN: [&str; 5] = ["ins", "del", "moveFrom", "moveTo", "rPrChange"];

/// The children of a paragraph's properties that a clear keeps: its style, its mark's
/// properties, its section end and its record of earlier properties.
const PARAGRAPH_KEPT: [&str; 4] = ["pStyle", "rPr", "sectPr", "pPrChange"];

/// The children of a paragraph's properties that a copy of properties keeps of its own and does
/// not take.
const PARAGRAPH_OWN: [&str; 3] = ["rPr", "sectPr", "pPrChange"];

/// The name of an alignment in `ST_Jc` as Word writes it in a transitional document.
const fn alignment_name(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::Start => "left",
        Alignment::Center => "center",
        Alignment::End => "right",
        Alignment::Both => "both",
        Alignment::ThaiDistribute => "thaiDistribute",
    }
}

/// The local name of the element of a paragraph's border of `side`; `None` for a side that a
/// paragraph has not.
const fn paragraph_side(side: BorderSide) -> Option<&'static str> {
    match side {
        BorderSide::Top => Some("top"),
        BorderSide::Left => Some("left"),
        BorderSide::Bottom => Some("bottom"),
        BorderSide::Right => Some("right"),
        BorderSide::Between => Some("between"),
        BorderSide::InsideHorizontal | BorderSide::InsideVertical => None,
    }
}

/// The color `color` as `ST_HexColor` writes it: six hexadecimal digits, or `auto`.
pub(super) fn color_name(color: Option<[u8; 3]>) -> String {
    color.map_or_else(
        || "auto".to_owned(),
        |[red, green, blue]| format!("{red:02X}{green:02X}{blue:02X}"),
    )
}

/// The attributes of the element of a border's side that draws the line `border` (`CT_Border`,
/// ECMA-376 Part 1, 17.18.2): its style, its width in eighths of a point, its distance from the
/// text in points and its color.
pub(super) fn border_attributes(border: &BorderLine) -> [(&'static str, String); 4] {
    let width = border.width.div_round(Length::UNITS_PER_EIGHTH_POINT);
    let space = border.space.div_round(Length::UNITS_PER_POINT);
    [
        ("val", border.style.name().to_owned()),
        ("sz", width.units().to_string()),
        ("space", space.units().to_string()),
        ("color", color_name(border.color)),
    ]
}

/// The length `length` in whole twips, rounded to the nearest.
const fn twips(length: Length) -> i64 {
    length.div_round(Length::UNITS_PER_TWIP).units()
}

/// Checks that each property of `properties` takes its value.
fn check_run(properties: &[RunProperty]) -> Result<(), Refusal> {
    for property in properties {
        let valid = match property {
            RunProperty::Color(Some(color)) | RunProperty::Shading(Some(color)) => is_color(color),
            RunProperty::Style(Some(name)) | RunProperty::Font(_, Some(name)) => !name.is_empty(),
            _ => true,
        };
        if !valid {
            return Err(Refusal::InvalidValue);
        }
    }
    Ok(())
}

/// Checks that each property of `properties` takes its value.
fn check_paragraph(properties: &[ParagraphProperty]) -> Result<(), Refusal> {
    for property in properties {
        let valid = match property {
            ParagraphProperty::Style(Some(name)) => !name.is_empty(),
            ParagraphProperty::OutlineLevel(Some(level)) => {
                *level <= params::BODY_TEXT_OUTLINE_LEVEL
            }
            ParagraphProperty::Tab(position, _) => position.abs() <= params::MAX_TAB_STOP_POSITION,
            ParagraphProperty::Shading(Some(fill)) => is_color(fill),
            ParagraphProperty::Border(side, line) => {
                paragraph_side(*side).is_some()
                    && line
                        .is_none_or(|line| line.width >= Length::ZERO && line.space >= Length::ZERO)
            }
            _ => true,
        };
        if !valid {
            return Err(Refusal::InvalidValue);
        }
    }
    Ok(())
}

/// Where the direct run properties of a place come from: a run's properties, or a paragraph
/// mark's, each `None` when it has none.
#[derive(Clone, Copy)]
struct Source {
    properties: Option<NodeKey>,
}

impl Work<'_> {
    /// Makes one edit of formatting, and gives the selection after it: its range.
    pub(super) fn format(&mut self, edit: &Edit) -> Result<EditRange, Refusal> {
        match edit {
            Edit::SetRunProperties { range, properties } => {
                let range = self.positions.map_range(*range);
                check_run(properties)?;
                self.each_run(range, |work, properties_of, _| {
                    for property in properties {
                        work.set_run_property(properties_of, property)?;
                    }
                    Ok(())
                })?;
                Ok(range)
            }
            Edit::ClearRunProperties { range } => {
                let range = self.positions.map_range(*range);
                self.each_run(range, |work, properties_of, mark| {
                    work.keep_children(properties_of, if mark { &MARK_KEPT } else { &RUN_KEPT })
                })?;
                Ok(range)
            }
            Edit::SetParagraphProperties { range, properties } => {
                let range = self.positions.map_range(*range);
                check_paragraph(properties)?;
                self.each_paragraph(range, |work, properties_of| {
                    for property in properties {
                        work.set_paragraph_property(properties_of, property)?;
                    }
                    Ok(())
                })?;
                Ok(range)
            }
            Edit::ClearParagraphProperties { range } => {
                let range = self.positions.map_range(*range);
                self.each_paragraph(range, |work, properties_of| {
                    work.keep_children(properties_of, &PARAGRAPH_KEPT)
                })?;
                Ok(range)
            }
            Edit::CopyFormatting {
                from,
                to,
                paragraphs,
            } => {
                let from = self.positions.map(*from);
                let to = self.positions.map_range(*to);
                self.copy_formatting(from, to, *paragraphs)?;
                Ok(to)
            }
            _ => Err(Refusal::NoSuchElement),
        }
    }

    /// Calls `change` with the properties of each run of `range` and of each mark that it
    /// holds, made when missing, and whether they are a mark's, then removes those that it
    /// leaves empty.
    fn each_run(
        &mut self,
        range: EditRange,
        mut change: impl FnMut(&mut Self, NodeKey, bool) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        for (paragraph, runs, mark) in self.range_runs(range)? {
            check_unlocked(&self.part, paragraph)?;
            for run in runs {
                check_unlocked(&self.part, run)?;
                let properties = self.run_properties(run)?;
                change(self, properties, false)?;
                self.remove_if_empty(properties)?;
            }
            if mark {
                let properties = self.mark_properties(paragraph)?;
                change(self, properties, true)?;
                self.remove_if_empty(properties)?;
                self.remove_empty_paragraph_properties(paragraph)?;
            }
            self.changes
                .record(BlockChange::Changed { node: paragraph });
        }
        Ok(())
    }

    /// Calls `change` with the properties of each paragraph of `range`, made when missing,
    /// then removes them when it leaves them empty.
    fn each_paragraph(
        &mut self,
        range: EditRange,
        mut change: impl FnMut(&mut Self, NodeKey) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        for paragraph in self.formatted_paragraphs(range)? {
            check_unlocked(&self.part, paragraph)?;
            let properties = self.paragraph_properties(paragraph)?;
            change(self, properties)?;
            self.remove_if_empty(properties)?;
            self.changes
                .record(BlockChange::Changed { node: paragraph });
        }
        Ok(())
    }

    /// Removes the properties of `paragraph` when they hold no element.
    pub(super) fn remove_empty_paragraph_properties(
        &mut self,
        paragraph: NodeKey,
    ) -> Result<(), Refusal> {
        match w_child(&self.part, paragraph, "pPr") {
            Some(properties) => self.remove_if_empty(properties),
            None => Ok(()),
        }
    }

    /// Removes each element among the children of `node` other than the WordprocessingML
    /// elements `kept`.
    fn keep_children(&mut self, node: NodeKey, kept: &[&str]) -> Result<(), Refusal> {
        let gone: Vec<NodeKey> = self
            .part
            .children(node)
            .filter(|child| {
                self.part.name(*child).is_some()
                    && !kept.iter().any(|local| self.part.is(*child, W, local))
            })
            .collect();
        for child in gone {
            self.remove(child)?;
        }
        Ok(())
    }

    /// Sets or removes the run property `property` in the run properties `properties`.
    fn set_run_property(
        &mut self,
        properties: NodeKey,
        property: &RunProperty,
    ) -> Result<(), Refusal> {
        let number = |value: Option<u32>| value.map(|value| value.to_string());
        match property {
            RunProperty::Style(style) => {
                self.set_value(properties, RUN, "rStyle", style.as_deref())
            }
            RunProperty::Font(slot, font) => self.set_font(properties, *slot, font.as_deref()),
            RunProperty::Bold(on) => self.set_toggle(properties, RUN, "b", *on),
            RunProperty::BoldComplexScript(on) => self.set_toggle(properties, RUN, "bCs", *on),
            RunProperty::Italic(on) => self.set_toggle(properties, RUN, "i", *on),
            RunProperty::ItalicComplexScript(on) => self.set_toggle(properties, RUN, "iCs", *on),
            RunProperty::Caps(on) => self.set_toggle(properties, RUN, "caps", *on),
            RunProperty::SmallCaps(on) => self.set_toggle(properties, RUN, "smallCaps", *on),
            RunProperty::Strike(on) => self.set_toggle(properties, RUN, "strike", *on),
            RunProperty::DoubleStrike(on) => self.set_toggle(properties, RUN, "dstrike", *on),
            RunProperty::Hidden(on) => self.set_toggle(properties, RUN, "vanish", *on),
            RunProperty::Color(color) => self.set_value(properties, RUN, "color", color.as_deref()),
            RunProperty::Spacing(twips) => {
                let value = twips.map(|twips| twips.to_string());
                self.set_value(properties, RUN, "spacing", value.as_deref())
            }
            RunProperty::Size(size) => {
                self.set_value(properties, RUN, "sz", number(*size).as_deref())
            }
            RunProperty::SizeComplexScript(size) => {
                self.set_value(properties, RUN, "szCs", number(*size).as_deref())
            }
            RunProperty::Highlight(color) => {
                let name = color.map(HighlightColor::name);
                self.set_value(properties, RUN, "highlight", name)
            }
            RunProperty::Underline(underline) => {
                let name = underline.map(Underline::name);
                self.set_value(properties, RUN, "u", name)
            }
            RunProperty::Shading(fill) => self.set_shading(properties, RUN, fill.as_deref()),
            RunProperty::VerticalAlign(place) => {
                let name = place.map(VerticalAlign::name);
                self.set_value(properties, RUN, "vertAlign", name)
            }
        }
    }

    /// Sets the font of the slot `slot` of the run properties `properties`, or removes it for
    /// `None`, with the slot's theme font; removes the fonts when they name none.
    fn set_font(
        &mut self,
        properties: NodeKey,
        slot: FontSlot,
        font: Option<&str>,
    ) -> Result<(), Refusal> {
        let (own, theme) = slot.attributes();
        if font.is_none() && w_child(&self.part, properties, "rFonts").is_none() {
            return Ok(());
        }
        let fonts = self.ensure_child(properties, RUN, "rFonts")?;
        self.part.remove_attribute(fonts, Some(W), theme)?;
        match font {
            Some(font) => self.part.set_attribute(fonts, Some(W), own, font)?,
            None => self.part.remove_attribute(fonts, Some(W), own)?,
        }
        let names_none = FONT_ATTRIBUTES
            .iter()
            .all(|local| self.part.attribute(fonts, Some(W), local).is_none());
        if names_none {
            self.remove(fonts)?;
        }
        Ok(())
    }

    /// Sets a clear shading of the fill `fill` among the properties `properties`, or removes
    /// the shading for `None`.
    pub(super) fn set_shading(
        &mut self,
        properties: NodeKey,
        order: &[&str],
        fill: Option<&str>,
    ) -> Result<(), Refusal> {
        match fill {
            Some(fill) => self
                .set_child(
                    properties,
                    order,
                    "shd",
                    &[("val", "clear"), ("color", "auto"), ("fill", fill)],
                )
                .map(drop),
            None => self.remove_children(properties, &["shd"]),
        }
    }

    /// Sets or removes the paragraph property `property` in the paragraph properties
    /// `properties`.
    fn set_paragraph_property(
        &mut self,
        properties: NodeKey,
        property: &ParagraphProperty,
    ) -> Result<(), Refusal> {
        match property {
            ParagraphProperty::Style(style) => {
                self.set_value(properties, PARAGRAPH, "pStyle", style.as_deref())
            }
            ParagraphProperty::Alignment(alignment) => {
                let name = alignment.map(alignment_name);
                self.set_value(properties, PARAGRAPH, "jc", name)
            }
            ParagraphProperty::SpaceBefore(twips) => self.set_spacing_side(
                properties,
                ["before", "beforeLines", "beforeAutospacing"],
                *twips,
            ),
            ParagraphProperty::SpaceAfter(twips) => self.set_spacing_side(
                properties,
                ["after", "afterLines", "afterAutospacing"],
                *twips,
            ),
            ParagraphProperty::LineSpacing(spacing) => self.set_line_spacing(properties, *spacing),
            ParagraphProperty::IndentStart(twips) => self.set_indent(
                properties,
                &["left", "start", "leftChars", "startChars"],
                twips.map(|twips| ("left", i64::from(twips))),
            ),
            ParagraphProperty::IndentEnd(twips) => self.set_indent(
                properties,
                &["right", "end", "rightChars", "endChars"],
                twips.map(|twips| ("right", i64::from(twips))),
            ),
            ParagraphProperty::FirstLine(first) => self.set_indent(
                properties,
                &["firstLine", "hanging", "firstLineChars", "hangingChars"],
                first.map(|first| match first {
                    FirstLine::Indent(twips) => ("firstLine", i64::from(twips)),
                    FirstLine::Hanging(twips) => ("hanging", i64::from(twips)),
                }),
            ),
            ParagraphProperty::KeepNext(on) => {
                self.set_toggle(properties, PARAGRAPH, "keepNext", *on)
            }
            ParagraphProperty::KeepLines(on) => {
                self.set_toggle(properties, PARAGRAPH, "keepLines", *on)
            }
            ParagraphProperty::PageBreakBefore(on) => {
                self.set_toggle(properties, PARAGRAPH, "pageBreakBefore", *on)
            }
            ParagraphProperty::WidowControl(on) => {
                self.set_toggle(properties, PARAGRAPH, "widowControl", *on)
            }
            ParagraphProperty::ContextualSpacing(on) => {
                self.set_toggle(properties, PARAGRAPH, "contextualSpacing", *on)
            }
            ParagraphProperty::OutlineLevel(level) => {
                let value = level.map(|level| level.to_string());
                self.set_value(properties, PARAGRAPH, "outlineLvl", value.as_deref())
            }
            ParagraphProperty::Border(side, border) => {
                self.set_paragraph_border(properties, *side, border.as_ref())
            }
            ParagraphProperty::Shading(fill) => {
                self.set_shading(properties, PARAGRAPH, fill.as_deref())
            }
            ParagraphProperty::Tab(position, kind) => self.set_tab(properties, *position, *kind),
        }
    }

    /// Sets the paragraph's own tab stop at `position` to `kind`, or removes it for `None`,
    /// keeping the stops in the order of their places, and removes the stops when none is
    /// left.
    fn set_tab(
        &mut self,
        properties: NodeKey,
        position: i32,
        kind: Option<TabStopKind>,
    ) -> Result<(), Refusal> {
        let tabs = match (w_child(&self.part, properties, "tabs"), kind) {
            (Some(tabs), _) => tabs,
            (None, Some(_)) => self.ensure_child(properties, PARAGRAPH, "tabs")?,
            (None, None) => return Ok(()),
        };
        let place = |part: &XmlPart, tab: NodeKey| {
            part.attribute(tab, Some(W), "pos")
                .and_then(|value| value.trim().parse::<i64>().ok())
        };
        let own: Vec<NodeKey> = self
            .part
            .children(tabs)
            .filter(|tab| {
                self.part.is(*tab, W, "tab") && place(&self.part, *tab) == Some(i64::from(position))
            })
            .collect();
        for tab in own {
            self.remove(tab)?;
        }
        if let Some(kind) = kind {
            let index = self
                .part
                .children(tabs)
                .position(|tab| place(&self.part, tab).is_some_and(|at| at > i64::from(position)))
                .unwrap_or_else(|| self.part.child_count(tabs));
            let markup = self.w_element(
                tabs,
                "tab",
                &[("val", kind.name()), ("pos", &position.to_string())],
            )?;
            self.part.replace_children(tabs, index..index, &markup)?;
        }
        self.remove_if_empty(tabs)
    }

    /// Sets the first of the attributes `attributes` of the paragraph's spacing to `twips`, or
    /// removes it for `None`, and removes the others, which would take its place.
    fn set_spacing_side(
        &mut self,
        properties: NodeKey,
        attributes: [&str; 3],
        twips: Option<u32>,
    ) -> Result<(), Refusal> {
        let [own, ..] = attributes;
        let value = twips.map(|twips| (own, i64::from(twips)));
        self.set_attributes_of(properties, "spacing", &attributes, value)
    }

    /// Sets the spacing of the lines in the paragraph's spacing, or removes it for `None`.
    fn set_line_spacing(
        &mut self,
        properties: NodeKey,
        spacing: Option<LineSpacing>,
    ) -> Result<(), Refusal> {
        let (line, rule) = match spacing {
            Some(LineSpacing::Auto(lines)) => (Some(lines), "auto"),
            Some(LineSpacing::Exact(height)) => (Some(twips(height)), "exact"),
            Some(LineSpacing::AtLeast(height)) => (Some(twips(height)), "atLeast"),
            None => (None, ""),
        };
        self.set_attributes_of(
            properties,
            "spacing",
            &["line", "lineRule"],
            line.map(|line| ("line", line)),
        )?;
        if let (Some(_), Some(spacing)) = (line, w_child(&self.part, properties, "spacing")) {
            self.part
                .set_attribute(spacing, Some(W), "lineRule", rule)?;
        }
        Ok(())
    }

    /// Sets the attributes of the paragraph's indents.
    fn set_indent(
        &mut self,
        properties: NodeKey,
        attributes: &[&str],
        value: Option<(&str, i64)>,
    ) -> Result<(), Refusal> {
        self.set_attributes_of(properties, "ind", attributes, value)
    }

    /// Removes the attributes `attributes` of the child `w:{local}` of the paragraph
    /// properties `properties`, then sets the attribute and value `value`, making the child
    /// when it is missing; removes the child when it is left without attributes.
    fn set_attributes_of(
        &mut self,
        properties: NodeKey,
        local: &str,
        attributes: &[&str],
        value: Option<(&str, i64)>,
    ) -> Result<(), Refusal> {
        let element = match (w_child(&self.part, properties, local), value) {
            (Some(element), _) => element,
            (None, Some(_)) => self.ensure_child(properties, PARAGRAPH, local)?,
            (None, None) => return Ok(()),
        };
        for attribute in attributes {
            self.part.remove_attribute(element, Some(W), attribute)?;
        }
        if let Some((attribute, value)) = value {
            self.part
                .set_attribute(element, Some(W), attribute, &value.to_string())?;
        }
        if self.part.attributes(element).is_empty() {
            self.remove(element)?;
        }
        Ok(())
    }

    /// Sets the border of the side `side` of the paragraph properties `properties`, or
    /// removes it for `None`, with the borders when none is left.
    fn set_paragraph_border(
        &mut self,
        properties: NodeKey,
        side: BorderSide,
        border: Option<&BorderLine>,
    ) -> Result<(), Refusal> {
        let local = paragraph_side(side).ok_or(Refusal::InvalidValue)?;
        let borders = match (w_child(&self.part, properties, "pBdr"), border) {
            (Some(borders), _) => borders,
            (None, Some(_)) => self.ensure_child(properties, PARAGRAPH, "pBdr")?,
            (None, None) => return Ok(()),
        };
        match border {
            Some(border) => {
                let attributes = border_attributes(border);
                let attributes = attributes.each_ref().map(|(name, value)| (*name, &**value));
                self.set_child(borders, PARAGRAPH_BORDERS, local, &attributes)?;
            }
            None => self.remove_children(borders, &[local])?,
        }
        self.remove_if_empty(borders)
    }

    /// Gives the runs of `to`, and the marks that it holds, the direct run properties of the
    /// text at `from`, and when `paragraphs` each paragraph of `to` the direct paragraph
    /// properties of the paragraph of `from`.
    fn copy_formatting(
        &mut self,
        from: EditPosition,
        to: EditRange,
        paragraphs: bool,
    ) -> Result<(), Refusal> {
        let source = self.source_properties(from)?;
        let paragraph_source = w_child(&self.part, from.paragraph, "pPr");
        self.each_run(to, |work, target, mark| {
            if source.properties == Some(target) {
                return Ok(());
            }
            let kept: &[&str] = if mark { &RUN_OWN } else { &["rPrChange"] };
            work.copy_children(source.properties, target, RUN, (kept, &RUN_OWN))
        })?;
        if paragraphs {
            self.each_paragraph(to, |work, target| {
                if paragraph_source == Some(target) {
                    return Ok(());
                }
                work.copy_children(
                    paragraph_source,
                    target,
                    PARAGRAPH,
                    (&PARAGRAPH_OWN, &PARAGRAPH_OWN),
                )
            })?;
        }
        Ok(())
    }

    /// The run properties of the text at `from`: of the run of the character after it, else
    /// of the character before it, else of the paragraph's mark.
    fn source_properties(&self, from: EditPosition) -> Result<Source, Refusal> {
        let map = self.text_map(from.paragraph)?;
        let mut run = None;
        for affinity in [Affinity::After, Affinity::Before] {
            let element = match map.position(from.offset, affinity) {
                Some(SourcePosition::Text { node, .. }) => {
                    Some(super::piece_of(&map, node)?.1.node)
                }
                Some(SourcePosition::Beside { element, .. }) => Some(element),
                Some(SourcePosition::Empty { .. }) | None => None,
            };
            run = element.and_then(|element| self.run_of(element));
            if run.is_some() {
                break;
            }
        }
        let properties = match run {
            Some(run) => w_child(&self.part, run, "rPr"),
            None => w_child(&self.part, from.paragraph, "pPr")
                .and_then(|properties| w_child(&self.part, properties, "rPr")),
        };
        Ok(Source { properties })
    }

    /// Gives the properties `target` copies of the children of `source`, in the order `order`:
    /// its own children go but those of `kept`, and the copy takes no child of `not_taken`.
    /// A child of another namespace goes before the record of earlier properties.
    fn copy_children(
        &mut self,
        source: Option<NodeKey>,
        target: NodeKey,
        order: &[&str],
        (kept, not_taken): (&[&str], &[&str]),
    ) -> Result<(), Refusal> {
        self.keep_children(target, kept)?;
        let Some(source) = source else {
            return Ok(());
        };
        let copied: Vec<NodeKey> = self
            .part
            .children(source)
            .filter(|child| {
                self.part.name(*child).is_some()
                    && !not_taken.iter().any(|local| self.part.is(*child, W, local))
            })
            .collect();
        let record = order.last().copied().unwrap_or_default();
        for child in copied {
            let index = match self.part.name(child) {
                Some(name) if name.namespace == Some(W) => {
                    let local = name.local.to_owned();
                    self.ordered_index(target, order, &local)
                }
                _ => w_child(&self.part, target, record)
                    .and_then(|child| super::super::markup::index_in_parent(&self.part, child))
                    .unwrap_or_else(|| self.part.child_count(target)),
            };
            self.part.copy_node(child, true, target, index)?;
        }
        Ok(())
    }
}
