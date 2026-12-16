//! The formatting of a document's source that an editor shows (**Selection format**): the
//! formatting at the caret or of a selection, the tab stops of a paragraph, and the theme's
//! fonts and colors, read with the styles, the theme, the numbering and the settings that the
//! reader read (**Format context**), through the cascade that the layout uses.

use std::rc::Rc;

use f_office_opc::RELATIONSHIPS_NAMESPACE;
use f_office_units::Length;
use f_office_xml::{Document, NodeId, NodeKey, XmlPart};

use super::super::{
    Affinity, BuiltInStyle, ChangeSet, EditPosition, EditRange, FirstLine, Refusal, SourceDocument,
    SourceParts, TabStopKind,
};
use super::whole_twips;
use crate::block_formats::{FontLook, font_look};
use crate::body::ParagraphIds;
use crate::cascade::{self, Cascaded};
use crate::ns::{R, REL_NUMBERING, REL_STYLES, W};
use crate::numbering::{Format, Numbering};
use crate::parts::{self, Reading};
use crate::props::{FontRef, ParaProps, RunProps, Strike, TabKind, Underline};
use crate::reader::PartReader;
use crate::reader::settings::ReaderSettings;
use crate::styles::{Settings, Styles, TableStyle, Theme};
use crate::table::Table;
use crate::text::{ShaperSettings, requested_family};
use crate::{Alignment, HighlightColor, LineSpacing, VerticalAlign, Warnings};

/// Whether a format is on across the text of a selection (**Tri-state**): on for all of it, off
/// for all of it, or on for some and off for the rest, which a toolbar shows as off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TriState {
    /// Off across the selection.
    #[default]
    Off,
    /// On across the selection.
    On,
    /// On for some of the selection and off for the rest.
    Mixed,
}

impl TriState {
    /// The state of a format that is on for each of `values` that is true.
    fn of(values: impl IntoIterator<Item = bool>) -> Self {
        let (mut on, mut off) = (false, false);
        for value in values {
            if value {
                on = true;
            } else {
                off = true;
            }
        }
        match (on, off) {
            (true, false) => Self::On,
            (true, true) => Self::Mixed,
            (false, _) => Self::Off,
        }
    }
}

/// The kind of the list that numbers a paragraph (**List kind**): a list of bullets, or of
/// numbers of any format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ListKind {
    /// Its level's numbers are bullets (`w:numFmt w:val="bullet"`).
    Bulleted,
    /// Its level's numbers have another format.
    Numbered,
}

/// A tab stop of a paragraph after the cascade of its style and its own tabs (**Tab stop**): its
/// place in twips from the start indent's side of the text, and how text lines up at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TabStop {
    /// The place of the stop in twips.
    pub position_twips: i32,
    /// How text lines up at it.
    pub kind: TabStopKind,
}

impl TabStop {
    /// The stop of the kind `kind` at `position_twips`.
    #[must_use]
    pub const fn new(position_twips: i32, kind: TabStopKind) -> Self {
        Self {
            position_twips,
            kind,
        }
    }
}

/// The formatting at the caret or of a selection that the toolbar and the menus show, with
/// `None` or [`TriState::Mixed`] where the selection holds more than one value. A selection
/// holds its characters and the mark of each paragraph that it crosses, as Word's selection
/// does; a caret shows the formatting that text typed there takes, that of the text before it,
/// or at the start of its paragraph that of the text after it, or in an empty paragraph that of
/// the paragraph's mark.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the flags are independent paragraph properties that the menus show one by one"
)]
pub struct SelectionFormat {
    /// Bold.
    pub bold: TriState,
    /// Italic.
    pub italic: TriState,
    /// An underline of any kind.
    pub underline: TriState,
    /// One or two lines through the text.
    pub strike: TriState,
    /// Superscript, subscript or the baseline (`None` when mixed).
    pub vertical_align: Option<VerticalAlign>,
    /// The requested family of the Latin font slot (`w:ascii`, or the theme font that it
    /// names), as Word's font box shows it: the font that the document asks for, not a face
    /// that the host draws in its place (`None` when mixed or unset).
    pub font_family: Option<String>,
    /// The requested family of the East Asian font slot, as Word's Font dialog shows it for Asian
    /// text (`None` when mixed or unset).
    pub east_asian_font_family: Option<String>,
    /// The requested family of the complex script font slot, as Word's Font dialog shows it for
    /// complex scripts (`None` when mixed or unset).
    pub complex_font_family: Option<String>,
    /// The font size in half points (`None` when mixed).
    pub font_size_half_pt: Option<u32>,
    /// The text's color as six hexadecimal digits (`None` when automatic or mixed).
    pub text_color_hex: Option<String>,
    /// The highlight (`None` when none or mixed).
    pub highlight: Option<HighlightColor>,
    /// The built-in style of the paragraphs (`None` when mixed or another style).
    pub style: Option<BuiltInStyle>,
    /// The ID of the paragraphs' style, the default paragraph style's for a paragraph that
    /// names none (`None` when mixed or when the document has no styles).
    pub style_id: Option<String>,
    /// The alignment (`None` when mixed).
    pub alignment: Option<Alignment>,
    /// The spacing of the lines (`None` when mixed).
    pub line_spacing: Option<LineSpacing>,
    /// Whether the first paragraph has space before it.
    pub has_space_before: bool,
    /// Whether the first paragraph has space after it.
    pub has_space_after: bool,
    /// The space before the paragraphs in twips (`None` when mixed).
    pub space_before_twips: Option<u32>,
    /// The space after the paragraphs in twips (`None` when mixed).
    pub space_after_twips: Option<u32>,
    /// The kind of the list that numbers the paragraphs (`None` when not in a list or mixed).
    pub list_kind: Option<ListKind>,
    /// The level, from 0 to 8, of the paragraphs in their lists (`None` when not in a list or
    /// mixed).
    pub list_level: Option<u8>,
    /// The indent of the start side in twips (`None` when mixed).
    pub indent_start_twips: Option<i32>,
    /// The indent of the end side in twips (`None` when mixed).
    pub indent_end_twips: Option<i32>,
    /// The indent of the first line (`None` when mixed).
    pub first_line: Option<FirstLine>,
    /// The tab stops of the paragraphs, by place (empty when none or mixed).
    pub tab_stops: Vec<TabStop>,
    /// The address of the first hyperlink of the selection, or of the one at the caret.
    pub active_link_url: Option<String>,
    /// The tip of that hyperlink.
    pub link_tooltip: Option<String>,
    /// Whether the first paragraph keeps with the next.
    pub keep_with_next: bool,
    /// Whether the first paragraph keeps its lines together.
    pub keep_lines_together: bool,
    /// Whether the first paragraph has widow and orphan control.
    pub widow_control: bool,
    /// Whether the first paragraph starts on a new page.
    pub page_break_before: bool,
}

/// The styles, the theme, the numbering and the settings of a document, with the reader's
/// settings of its target and the shaper's settings that choose the requested family of a font
/// slot, with which the source reads the formatting of its text (**Format context**).
#[derive(Debug)]
pub(crate) struct FormatContext {
    reader: ReaderSettings,
    styles: Styles,
    theme: Theme,
    numbering: Numbering,
    settings: Settings,
    shaper: ShaperSettings,
}

/// The format context of a source, which the versions of its parts share until an edit changes
/// its styles or its numbering; none for a source made without its reader.
#[derive(Clone, Debug, Default)]
pub(crate) struct Formats(Option<Rc<FormatContext>>);

impl Formats {
    /// The format context of the document that `parsed` holds, as its reader read it.
    pub(crate) fn of(parsed: &crate::ParsedDocx) -> Self {
        Self(Some(Rc::new(FormatContext {
            reader: parsed.reader,
            styles: parsed.styles.clone(),
            theme: parsed.theme.clone(),
            numbering: (*parsed.numbering).clone(),
            settings: parsed.settings,
            shaper: ShaperSettings::of(&parsed.settings, &parsed.quirks, parsed.device.dot_size()),
        })))
    }

    /// The formats after `changes`, the step from the parts `before` to the parts `now`: the
    /// styles and the numbering read again from `now` when the step changed, added or removed
    /// their part, without the pictures of picture bullets, which the formatting does not show.
    pub(crate) fn again(
        &self,
        (before, now): (&SourceParts, &SourceParts),
        changes: &ChangeSet,
    ) -> Self {
        let Some(context) = &self.0 else {
            return Self(None);
        };
        let part_changed = |suffix: &str| {
            [before, now]
                .into_iter()
                .filter_map(|parts| parts.part_by_type(suffix))
                .any(|name| {
                    let name = name.trim_start_matches('/');
                    changes
                        .parts
                        .iter()
                        .any(|part| part.eq_ignore_ascii_case(name))
                })
        };
        let (styles_changed, numbering_changed) =
            (part_changed(REL_STYLES), part_changed(REL_NUMBERING));
        if !styles_changed && !numbering_changed {
            return self.clone();
        }
        let mut warnings = Warnings::new();
        let ids = ParagraphIds::default();
        let mut reading = Reading::new(&mut warnings, &ids, context.reader);
        reading.colors = context.theme.shapes.colors;
        let styles = if styles_changed {
            let mut styles = part_document(now, REL_STYLES).map_or_else(
                Styles::without_part,
                |(name, doc, root)| {
                    parts::read_with(&doc, (&name, root), &mut reading, Styles::read)
                },
            );
            crate::link_and_refer_styles(context.reader, &context.settings, &mut styles);
            styles
        } else {
            context.styles.clone()
        };
        let numbering = if numbering_changed {
            part_document(now, REL_NUMBERING).map_or_else(
                || Numbering::without_part(context.reader),
                |(name, doc, root)| {
                    parts::read_with(&doc, (&name, root), &mut reading, |reader, root| {
                        Numbering::read(reader, root, context.reader)
                    })
                },
            )
        } else {
            context.numbering.clone()
        };
        Self(Some(Rc::new(FormatContext {
            reader: context.reader,
            styles,
            theme: context.theme.clone(),
            numbering,
            settings: context.settings,
            shaper: context.shaper,
        })))
    }
}

/// The part of `parts` that the first relationship of the main part whose type ends in `suffix`
/// names, as a document of its own with its name and its root element.
fn part_document(parts: &SourceParts, suffix: &str) -> Option<(String, Document, NodeId)> {
    let name = parts.part_by_type(suffix)?;
    let part = parts.xml(&name)?;
    let doc = part.document_of(part.root_element().ok()?).ok()?;
    let root = doc.root().ok()?;
    Some((name, doc, root))
}

/// The text of a selection whose formatting it shows: the text of a run, the run's element, or
/// the mark of its paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sample {
    /// The text of the run `w:r`, or text outside a run.
    Run(Option<NodeKey>),
    /// The paragraph's mark.
    Mark,
}

/// The formatting of sampled text after the cascade: its font look, and the requested families
/// of its East Asian and complex script slots.
struct ShownText {
    look: FontLook,
    east_asian_family: Option<String>,
    complex_family: Option<String>,
}

/// A paragraph's formatting after the cascade: its style's ID, its properties, and the kind and
/// level of the list that numbers it.
struct ShownParagraph {
    style_id: Option<String>,
    props: ParaProps,
    list: Option<(ListKind, u8)>,
}

impl SourceDocument {
    /// The source with the format context `formats`, before any transaction.
    #[must_use]
    pub(crate) fn with_formats(mut self, formats: Formats) -> Self {
        self.formats = formats;
        self
    }

    /// The styles of the current version, as the reader of the source's target reads its
    /// styles part; none for a source made without its reader.
    pub(crate) fn styles(&self) -> Option<&Styles> {
        self.formats.0.as_ref().map(|context| &context.styles)
    }

    /// The list definitions of the current version, as the reader of the source's target reads
    /// its numbering part, without the images of its picture bullets; none for a source made
    /// without its reader.
    pub(crate) fn numbering(&self) -> Option<&Numbering> {
        self.formats.0.as_ref().map(|context| &context.numbering)
    }

    /// The formatting at the caret `range` or of the selection `range` of the body's
    /// paragraphs, as the toolbar and the menus show it ([`SelectionFormat`]).
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchParagraph`] when an end names no paragraph of the body,
    /// [`Refusal::Backward`] when the range ends before it starts, [`Refusal::OffText`] when an
    /// end lies outside its paragraph's text or inside a character, and [`Refusal::NoSuchPart`]
    /// for a source made without its reader, which knows no styles of its target.
    pub fn selection_format(&self, range: EditRange) -> Result<SelectionFormat, Refusal> {
        let context = self.formats.0.as_deref().ok_or(Refusal::NoSuchPart)?;
        let trailing_zero = range.ends_at_paragraph_start();
        let paragraphs = self.formatted_paragraphs_of(range)?;
        if trailing_zero {
            let _ = self.text(range.end.paragraph)?;
        }
        let last = paragraphs.len().saturating_sub(1);
        let caret = !trailing_zero && last == 0 && range.start.offset == range.end.offset;
        let part = self.main();
        let mut texts = Vec::new();
        let mut shown = Vec::new();
        let mut link = None;
        for (at, &paragraph) in paragraphs.iter().enumerate() {
            let from = if at == 0 { range.start.offset } else { 0 };
            let to = (at == last && !trailing_zero).then_some(range.end.offset);
            let samples =
                self.paragraph_samples(paragraph, from, to, caret, at < last || trailing_zero)?;
            let cascaded = context.paragraph(part, paragraph);
            for sample in samples {
                if let (None, Sample::Run(Some(run))) = (&link, sample) {
                    link = self.hyperlink_of(part, run);
                }
                texts.push(context.text(part, &cascaded, sample));
            }
            shown.push(
                context.shown_paragraph(cascaded, self.definitions.default_paragraph.as_deref()),
            );
        }
        Ok(selection_format(&texts, &shown, link))
    }

    /// Collects the character/run/mark samples of `paragraph` for bytes `from..to` (or to the end
    /// of the paragraph when `to` is `None`).
    fn paragraph_samples(
        &self,
        paragraph: NodeKey,
        from: usize,
        to: Option<usize>,
        caret: bool,
        include_mark: bool,
    ) -> Result<Vec<Sample>, Refusal> {
        let map = self.text(paragraph)?;
        let text = map.text();
        let to = to.unwrap_or(text.len());
        if from > to || !text.is_char_boundary(from) || !text.is_char_boundary(to) {
            return Err(Refusal::OffText);
        }
        let part = self.main();
        let mut samples = if caret {
            vec![caret_sample(part, &map, from)]
        } else {
            range_samples(part, &map, from, to)
        };
        if !caret && include_mark {
            samples.push(Sample::Mark);
        }
        Ok(samples)
    }

    /// The tab stops of the paragraph `paragraph` after the cascade of its style and its own
    /// tabs, by place: none for an element that is no paragraph of the body, and for a source
    /// made without its reader.
    #[must_use]
    pub fn tab_stops(&self, paragraph: NodeKey) -> Vec<TabStop> {
        let Some(context) = self.formats.0.as_deref() else {
            return Vec::new();
        };
        if !self.is_paragraph(paragraph) {
            return Vec::new();
        }
        tab_stops(&context.paragraph(self.main(), paragraph).props)
    }

    /// The theme's fonts of headings and of the body, the Latin typefaces of its major and its
    /// minor font (`a:majorFont`, `a:minorFont`): none for a theme without them, and for a
    /// source made without its reader.
    #[must_use]
    pub fn theme_fonts(&self) -> (Option<String>, Option<String>) {
        let Some(context) = self.formats.0.as_deref() else {
            return (None, None);
        };
        let family = |font| context.theme.family_for(&font, None).map(str::to_owned);
        (family(FontRef::MajorLatin), family(FontRef::MinorLatin))
    }

    /// The theme's colors in the order of Word's palette: the first light and dark colors, the
    /// second light and dark colors, and the six accents; none for a color that the theme lacks,
    /// and for each in a source made without its reader.
    #[must_use]
    pub fn theme_colors(&self) -> [Option<[u8; 3]>; 10] {
        use f_office_drawingml::color::SchemeSlot as Slot;
        let Some(context) = self.formats.0.as_deref() else {
            return [None; 10];
        };
        let colors = &context.theme.shapes.colors;
        [
            Slot::Light1,
            Slot::Dark1,
            Slot::Light2,
            Slot::Dark2,
            Slot::Accent1,
            Slot::Accent2,
            Slot::Accent3,
            Slot::Accent4,
            Slot::Accent5,
            Slot::Accent6,
        ]
        .map(|slot| colors.get(slot).map(|rgb| [rgb.r, rgb.g, rgb.b]))
    }

    /// The address and the tip of the hyperlink (`w:hyperlink`) that holds the run `run`: its
    /// relationship's target, or `#` and its bookmark.
    fn hyperlink_of(&self, part: &XmlPart, run: NodeKey) -> Option<(String, Option<String>)> {
        let node = hyperlink_element(part, run)?;
        let url = part
            .attribute(node, Some(R), "id")
            .and_then(|id| self.relationship_target(id))
            .or_else(|| {
                part.attribute(node, Some(W), "anchor")
                    .map(|anchor| format!("#{anchor}"))
            })?;
        let tooltip = part.attribute(node, Some(W), "tooltip").map(str::to_owned);
        Some((url, tooltip))
    }

    /// The text of the hyperlink (`w:hyperlink`) at the caret `at`: the first hyperlink of the
    /// caret's paragraph whose text holds the caret or ends or starts at it. None beside no
    /// hyperlink, and for a place that names no paragraph of the body.
    #[must_use]
    pub fn link_range(&self, at: EditPosition) -> Option<EditRange> {
        if !self.is_paragraph(at.paragraph) {
            return None;
        }
        let part = self.main();
        let map = self.text(at.paragraph).ok()?;
        let mut links: Vec<(usize, usize, NodeKey)> = text_runs(part, &map)
            .into_iter()
            .filter_map(|(start, end, run)| Some((start, end, hyperlink_element(part, run?)?)))
            .collect();
        links.sort_by_key(|&(start, _, _)| start);
        let (_, _, link) = *links
            .iter()
            .find(|&&(start, end, _)| start <= at.offset && at.offset <= end)?;
        let mut pieces = links.iter().filter(|&&(_, _, node)| node == link);
        let first = pieces.next()?;
        let (start, end) = pieces.fold((first.0, first.1), |(start, end), piece| {
            (start.min(piece.0), end.max(piece.1))
        });
        Some(EditRange::new(
            EditPosition::new(at.paragraph, start, Affinity::After),
            EditPosition::new(at.paragraph, end, Affinity::Before),
        ))
    }

    /// The target of the main part's relationship `id`.
    fn relationship_target(&self, id: &str) -> Option<String> {
        let part = self.parts.xml(&self.parts.relationships_name())?;
        let root = part.root_element().ok()?;
        part.children(root)
            .filter(|&child| part.is(child, RELATIONSHIPS_NAMESPACE, "Relationship"))
            .find(|&child| part.attribute(child, None, "Id") == Some(id))
            .and_then(|child| part.attribute(child, None, "Target"))
            .map(str::to_owned)
    }
}

impl FormatContext {
    /// The cascade of the paragraph `paragraph` of `part`: the document defaults, the style of
    /// the table cell that holds it, its style, its list level and its own properties.
    fn paragraph(&self, part: &XmlPart, paragraph: NodeKey) -> Cascaded {
        let own = self.read(part, child(part, paragraph, "pPr"), ParaProps::read);
        let cell = self.cell_style(part, paragraph);
        cascade::paragraph(
            (&self.styles, &self.settings, &self.numbering),
            &own,
            cell.as_ref(),
        )
    }

    /// The style that its table's style gives the table cell (`w:tc`) that holds `paragraph`,
    /// for the regions that format the cell as the layout counts them; none outside a table.
    fn cell_style(&self, part: &XmlPart, paragraph: NodeKey) -> Option<TableStyle> {
        let cell = ancestor(part, paragraph, "tc")?;
        let table: Table = self.read(part, ancestor(part, cell, "tbl"), Table::read);
        let style = self.styles.table(table.props.style.as_deref());
        style
            .cell_styles(&table)
            .into_iter()
            .find(|(_, _, read, _)| read.source.key(part) == Some(cell))
            .map(|(.., style)| style)
    }

    /// The formatting of `sample`, text of a paragraph whose cascade is `paragraph`: for a run,
    /// its character style and then its own properties over the paragraph's run properties; for
    /// the mark, the mark's.
    fn text(&self, part: &XmlPart, paragraph: &Cascaded, sample: Sample) -> ShownText {
        let props = match sample {
            Sample::Run(run) => {
                let properties = run.and_then(|run| child(part, run, "rPr"));
                let style = properties
                    .and_then(|properties| child(part, properties, "rStyle"))
                    .and_then(|style| part.attribute(style, Some(W), "val"));
                let own = self.read(part, properties, RunProps::read);
                cascade::character(&self.styles, &paragraph.run, style, &own)
            }
            Sample::Mark => {
                crate::layout::mark_run_props(&self.styles, &paragraph.run, &paragraph.props)
            }
        };
        let family = |slot: Option<&FontRef>| {
            slot.and_then(|font| {
                requested_family(&self.theme, &self.shaper, font, props.east_asian_script())
            })
            .map(str::to_owned)
        };
        ShownText {
            east_asian_family: family(props.font_east_asia.as_deref()),
            complex_family: family(props.font_cs.as_deref()),
            look: font_look(&self.theme, &self.shaper, &props),
        }
    }

    /// The formatting of a paragraph whose cascade is `cascaded`, whose style is the default
    /// paragraph style `default` where it names none.
    fn shown_paragraph(&self, cascaded: Cascaded, default: Option<&str>) -> ShownParagraph {
        let list = cascaded.list.and_then(|(list, level)| {
            let kind = match self.numbering.level(list, level)?.format {
                Format::Bullet => ListKind::Bulleted,
                Format::Nothing => return None,
                _ => ListKind::Numbered,
            };
            Some((kind, u8::try_from(level).ok()?))
        });
        ShownParagraph {
            style_id: cascaded
                .props
                .style
                .clone()
                .or_else(|| default.map(str::to_owned)),
            props: cascaded.props,
            list,
        }
    }

    /// What `read` reads from the element `element` of `part`, with the theme's colors and the
    /// styles; the default where there is no element.
    fn read<T: Default>(
        &self,
        part: &XmlPart,
        element: Option<NodeKey>,
        read: impl FnOnce(&mut PartReader, NodeId) -> T,
    ) -> T {
        let Some(doc) = element.and_then(|element| part.document_of(element).ok()) else {
            return T::default();
        };
        let Ok(root) = doc.root() else {
            return T::default();
        };
        let mut warnings = Warnings::new();
        let ids = ParagraphIds::default();
        let mut reading = Reading::new(&mut warnings, &ids, self.reader);
        reading.colors = self.theme.shapes.colors;
        reading.styles = Some(&self.styles);
        parts::read_with(&doc, ("", root), &mut reading, read)
    }
}

/// The first child `w:<local>` of `node`.
fn child(part: &XmlPart, node: NodeKey, local: &str) -> Option<NodeKey> {
    part.children(node).find(|&child| part.is(child, W, local))
}

/// The nearest element `w:<local>` that holds `node`, inside the body.
fn ancestor(part: &XmlPart, node: NodeKey, local: &str) -> Option<NodeKey> {
    let mut at = part.parent(node);
    while let Some(key) = at {
        if part.is(key, W, "body") {
            return None;
        }
        if part.is(key, W, local) {
            return Some(key);
        }
        at = part.parent(key);
    }
    None
}

/// The run of each run's text, tab and break that holds a character of `[from, to)` of the
/// paragraph's text that `map` reads, in the order of the text, each run once in a row.
fn range_samples(
    part: &XmlPart,
    map: &crate::text_source::TextSourceMap,
    from: usize,
    to: usize,
) -> Vec<Sample> {
    let mut runs: Vec<(usize, Option<NodeKey>)> = text_runs(part, map)
        .into_iter()
        .filter(|&(start, end, _)| start < to && end > from)
        .map(|(start, _, run)| (start, run))
        .collect();
    runs.sort_by_key(|&(start, _)| start);
    runs.dedup_by_key(|&mut (_, run)| run);
    runs.into_iter().map(|(_, run)| Sample::Run(run)).collect()
}

/// The text that text typed at `at` takes its formatting from: the run of the character before
/// it, of the first character at the start of the paragraph, or the paragraph's mark in a
/// paragraph without text.
fn caret_sample(part: &XmlPart, map: &crate::text_source::TextSourceMap, at: usize) -> Sample {
    let mut runs = text_runs(part, map);
    runs.sort_by_key(|&(start, _, _)| start);
    let before = if at == 0 {
        runs.first()
    } else {
        runs.iter()
            .find(|&&(start, end, _)| start < at && at <= end)
            .or_else(|| runs.iter().rev().find(|&&(start, _, _)| start < at))
    };
    before.map_or(Sample::Mark, |&(_, _, run)| Sample::Run(run))
}

/// The hyperlink (`w:hyperlink`) of the paragraph that holds the run `run`.
fn hyperlink_element(part: &XmlPart, run: NodeKey) -> Option<NodeKey> {
    let mut at = part.parent(run);
    while let Some(node) = at {
        if part.is(node, W, "p") {
            return None;
        }
        if part.is(node, W, "hyperlink") {
            return Some(node);
        }
        at = part.parent(node);
    }
    None
}

/// The byte range of each run's text, tab and break in the paragraph's text that `map` reads,
/// with the run (`w:r`) that holds it.
fn text_runs(
    part: &XmlPart,
    map: &crate::text_source::TextSourceMap,
) -> Vec<(usize, usize, Option<NodeKey>)> {
    let walk = map.walk();
    let pieces = walk
        .pieces
        .iter()
        .map(|piece| (piece.start, piece.end(), piece.run));
    let stops = walk.stops.iter().filter(|stop| stop.width > 0).map(|stop| {
        let run = part.parent(stop.node).filter(|&run| part.is(run, W, "r"));
        (stop.at, stop.at + stop.width, run)
    });
    pieces.chain(stops).collect()
}

/// The selection format of the text `texts` and the paragraphs `paragraphs` of a selection,
/// with the hyperlink `link` that it holds.
fn selection_format(
    texts: &[ShownText],
    paragraphs: &[ShownParagraph],
    link: Option<(String, Option<String>)>,
) -> SelectionFormat {
    let (active_link_url, link_tooltip) = link.map_or((None, None), |(url, tip)| (Some(url), tip));
    let first = paragraphs.first().map(|paragraph| &paragraph.props);
    let on = |test: fn(&FontLook) -> bool| TriState::of(texts.iter().map(|text| test(&text.look)));
    SelectionFormat {
        bold: on(|look| look.bold),
        italic: on(|look| look.italic),
        underline: on(|look| look.underline != Underline::None),
        strike: on(|look| look.strike != Strike::None),
        vertical_align: uniform(texts, |text| Some(text.look.vertical)),
        font_family: uniform(texts, |text| text.look.name.clone()),
        east_asian_font_family: uniform(texts, |text| text.east_asian_family.clone()),
        complex_font_family: uniform(texts, |text| text.complex_family.clone()),
        font_size_half_pt: uniform(texts, |text| half_points(text.look.size)),
        text_color_hex: uniform(texts, |text| {
            text.look
                .color
                .map(|[r, g, b]| format!("{r:02X}{g:02X}{b:02X}"))
        }),
        highlight: uniform(texts, |text| text.look.highlight),
        style: uniform(paragraphs, |paragraph| {
            paragraph
                .style_id
                .as_deref()
                .map_or(Some(BuiltInStyle::Normal), built_in_style)
        }),
        style_id: uniform(paragraphs, |paragraph| paragraph.style_id.clone()),
        alignment: uniform(paragraphs, |paragraph| {
            Some(paragraph.props.alignment.unwrap_or(Alignment::Start))
        }),
        line_spacing: uniform(paragraphs, |paragraph| {
            Some(paragraph.props.line.unwrap_or(LineSpacing::SINGLE))
        }),
        has_space_before: first.is_some_and(|props| space(props.before) > 0),
        has_space_after: first.is_some_and(|props| space(props.after) > 0),
        space_before_twips: uniform(paragraphs, |paragraph| Some(space(paragraph.props.before))),
        space_after_twips: uniform(paragraphs, |paragraph| Some(space(paragraph.props.after))),
        list_kind: uniform(paragraphs, |paragraph| paragraph.list.map(|(kind, _)| kind)),
        list_level: uniform(paragraphs, |paragraph| {
            paragraph.list.map(|(_, level)| level)
        }),
        indent_start_twips: uniform(paragraphs, |paragraph| {
            Some(indent(paragraph.props.indent_left))
        }),
        indent_end_twips: uniform(paragraphs, |paragraph| {
            Some(indent(paragraph.props.indent_right))
        }),
        first_line: uniform(paragraphs, |paragraph| {
            Some(first_line(paragraph.props.indent_first))
        }),
        tab_stops: uniform(paragraphs, |paragraph| Some(tab_stops(&paragraph.props)))
            .unwrap_or_default(),
        active_link_url,
        link_tooltip,
        keep_with_next: first.is_some_and(|props| props.keep_next.unwrap_or(false)),
        keep_lines_together: first.is_some_and(|props| props.keep_lines.unwrap_or(false)),
        widow_control: first.is_none_or(|props| props.widow_control.unwrap_or(true)),
        page_break_before: first.is_some_and(|props| props.page_break_before.unwrap_or(false)),
    }
}

/// The built-in style whose ID is `id`.
fn built_in_style(id: &str) -> Option<BuiltInStyle> {
    [
        BuiltInStyle::Normal,
        BuiltInStyle::Title,
        BuiltInStyle::Subtitle,
        BuiltInStyle::ListBullet,
    ]
    .into_iter()
    .chain(BuiltInStyle::headings())
    .find(|style| style.id().as_deref() == Some(id))
}

/// The tab stops of a paragraph with the properties `props`, by place.
fn tab_stops(props: &ParaProps) -> Vec<TabStop> {
    let mut stops: Vec<TabStop> = props
        .tab_stops()
        .map(|stop| TabStop {
            position_twips: indent(Some(stop.position)),
            kind: match stop.kind {
                TabKind::Left => TabStopKind::Left,
                TabKind::Center => TabStopKind::Center,
                TabKind::Right => TabStopKind::Right,
                TabKind::Decimal => TabStopKind::Decimal,
            },
        })
        .collect();
    stops.sort_by_key(|stop| stop.position_twips);
    stops
}

/// The indent of a first line `length` from the other lines: hanging when below zero.
fn first_line(length: Option<Length>) -> FirstLine {
    let twips = indent(length);
    let size = twips.unsigned_abs();
    if twips < 0 {
        FirstLine::Hanging(size)
    } else {
        FirstLine::Indent(size)
    }
}

/// A space in twips, none and below zero as zero.
fn space(length: Option<Length>) -> u32 {
    u32::try_from(indent(length)).unwrap_or(0)
}

/// An indent in twips, none as zero.
fn indent(length: Option<Length>) -> i32 {
    length.and_then(whole_twips).unwrap_or(0)
}

/// A font size in half points.
pub(crate) fn half_points(size: Length) -> Option<u32> {
    u32::try_from(size.units() / (Length::UNITS_PER_POINT / 2)).ok()
}

/// The value that `value` gives every one of `items`; none when one gives none, when two
/// differ, or when there are no items.
pub(crate) fn uniform<T, V: PartialEq>(items: &[T], value: impl Fn(&T) -> Option<V>) -> Option<V> {
    let mut items = items.iter();
    let first = value(items.next()?)?;
    items
        .all(|item| value(item).as_ref() == Some(&first))
        .then_some(first)
}
