//! Styles, theme fonts and document settings.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use f_office_drawingml::color::SchemeColors;
use f_office_drawingml::theme::ShapeTheme;
use f_office_fonts::FamilyName;
use f_office_units::Length;
use f_office_xml::enumeration::{Values, another, own};
use f_office_xml::{Document, NodeId};

use crate::mode::{CompatibilityMode, ModeRules};
use crate::note_setup::{ByNoteKind, NoteSetup};
use crate::ns::{A, M, R, W};
use crate::numbers;
use crate::on_off;
use crate::params;
use crate::props::{
    Alignment, BidiFallback, Color, EastAsianScript, FontRef, HtmlAutoSpacing, LineSpacing,
    ListRef, ParaProps, RunProps, ThemeBidiScript, UNDERLINE, Underline, read_shading,
    theme_latin_script,
};
use crate::reader::PartReader;
use crate::table::{
    CELL_V_ALIGN, Cell, Margins, REGION, Region, Table, TableBorders, TableProps, VerticalAlign,
};

const MAX_CHAIN: usize = params::MAX_STYLE_CHAIN;

/// The kind of a style (`w:type` of `w:style`), of which a paragraph and a table style can be
/// the default one. A style without a kind is a paragraph style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StyleKind {
    #[default]
    Paragraph,
    Character,
    Table,
    Numbering,
}

/// `ST_StyleType`. A style without a kind is a paragraph style, and text outside the type
/// counts as missing, so a default style with it is the default paragraph style, where
/// F-Office made it the default of no kind before.
const STYLE_KIND: &Values<StyleKind> = &Values::new(&[
    own("paragraph", StyleKind::Paragraph),
    own("character", StyleKind::Character),
    own("table", StyleKind::Table),
    own("numbering", StyleKind::Numbering),
]);

/// The kind of the style `node`: a style without a kind, or with text outside `ST_StyleType`,
/// is a paragraph style.
pub(crate) fn style_kind(reader: &mut PartReader, node: NodeId) -> StyleKind {
    reader
        .enumeration(node, "type", STYLE_KIND)
        .unwrap_or(StyleKind::Paragraph)
}

/// Whether the style `node` is the default style of its kind (`w:default`), by the set of
/// values of [`on_off::on_only_for_1_or_true`].
pub(crate) fn is_default(doc: &Document, node: NodeId) -> bool {
    doc.attribute(node, Some(W), "default")
        .is_some_and(on_off::on_only_for_1_or_true)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Style {
    kind: StyleKind,
    /// The name (`w:name`), as the part writes it.
    name: Option<Box<str>>,
    based_on: Option<String>,
    para: ParaProps,
    run: RunProps,
    /// The kind of the style's underline, which tells apart the kinds that the run's underline
    /// flag shares.
    underline_kind: Option<Underline>,
    table: TableProps,
    /// The fill of a table style's cells.
    shading: Option<Color>,
    /// The vertical alignment of a table style's cells.
    align: Option<VerticalAlign>,
    /// The cell margins of a table style's `w:tcPr/w:tcMar`.
    cell_margins: Margins,
    regions: Vec<(Region, RegionStyle)>,
}

/// What a table style sets for one region of a table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionStyle {
    /// The paragraph properties.
    pub para: ParaProps,
    /// The run properties.
    pub run: RunProps,
    /// The cell borders.
    pub borders: TableBorders,
    /// The fill of the region's cells.
    pub shading: Option<Color>,
    /// The vertical alignment of the region's cells.
    pub align: Option<VerticalAlign>,
    /// The cell margins of the region's `w:tcPr/w:tcMar`.
    pub(crate) margins: Margins,
    /// The groups of properties that the region has.
    groups: RegionGroups,
    /// Whether any group of the region, also the table's or the row's, holds a property.
    filled: bool,
}

/// The groups of properties of a `w:tblStylePr`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RegionGroups {
    /// Whether it has a `w:pPr`.
    para: bool,
    /// Whether it has a `w:rPr`.
    run: bool,
    /// Whether it has a `w:tcPr`.
    cell: bool,
}

/// The cell margins of a `w:tcPr/w:tcMar` element.
fn cell_margins(reader: &mut PartReader, node: NodeId) -> Margins {
    let doc = reader.doc;
    doc.child(node, W, "tcPr")
        .and_then(|t| doc.child(t, W, "tcMar"))
        .map_or_default(|m| Margins::read(reader, m))
}

/// The fill of the cells of a `w:tcPr` element.
fn cell_shading(reader: &mut PartReader, node: NodeId) -> Option<Color> {
    let doc = reader.doc;
    doc.child(node, W, "tcPr")
        .and_then(|t| doc.child(t, W, "shd"))
        .and_then(|s| read_shading(reader, s))
}

/// The vertical alignment of the cells of a `w:tcPr` element, which a cell without its own
/// `w:vAlign` takes (ECMA-376 Part 1, 17.7.6).
fn cell_align(reader: &mut PartReader, node: NodeId) -> Option<VerticalAlign> {
    let doc = reader.doc;
    let align = doc
        .child(node, W, "tcPr")
        .and_then(|t| doc.child(t, W, "vAlign"))?;
    reader.enumeration(align, "val", CELL_V_ALIGN)
}

impl RegionStyle {
    /// Puts what a style based on this one's style gives the region over it. Word takes each group
    /// of properties as a whole: a `w:pPr`, `w:rPr` or `w:tcPr` of `other` hides all of this one's.
    fn apply(&mut self, other: &Self) {
        if other.groups.para {
            self.para = other.para.clone();
        }
        if other.groups.run {
            self.run = other.run.clone();
        }
        if other.groups.cell {
            self.borders = other.borders;
            self.shading = other.shading;
            self.align = other.align;
            self.margins = other.margins;
        }
        self.groups.para |= other.groups.para;
        self.groups.run |= other.groups.run;
        self.groups.cell |= other.groups.cell;
        self.filled |= other.filled;
    }

    fn read(reader: &mut PartReader, node: NodeId) -> Self {
        let doc = reader.doc;
        let has = |group| doc.child(node, W, group).is_some();
        let groups = RegionGroups {
            para: has("pPr"),
            run: has("rPr"),
            cell: has("tcPr"),
        };
        Self {
            groups,
            filled: doc
                .child_elements(node)
                .any(|group| doc.child_elements(group).next().is_some()),
            para: doc
                .child(node, W, "pPr")
                .map_or_default(|p| ParaProps::read(reader, p)),
            run: doc
                .child(node, W, "rPr")
                .map_or_default(|r| RunProps::read(reader, r)),
            borders: doc
                .child(node, W, "tcPr")
                .and_then(|t| doc.child(t, W, "tcBorders"))
                .map_or_default(|b| TableBorders::read(reader, b)),
            shading: cell_shading(reader, node),
            align: cell_align(reader, node),
            margins: cell_margins(reader, node),
        }
    }
}

/// A table style after the cascade: its table properties, the paragraph and run properties
/// that it gives the paragraphs in the table, and its formatting for regions of the table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableStyle {
    /// The table properties.
    pub table: TableProps,
    /// The paragraph properties.
    pub para: ParaProps,
    /// The run properties.
    pub run: RunProps,
    /// The fill of the table's cells.
    pub shading: Option<Color>,
    /// The vertical alignment of the table's cells.
    pub align: Option<VerticalAlign>,
    /// The cell margins set on the table style's `w:tcPr/w:tcMar` (and its active regions).
    pub(crate) cell_margins: Margins,
    /// The formatting of regions, one entry for each region that the style sets.
    pub regions: Vec<(Region, RegionStyle)>,
    /// The alignment set by a conditional region (`w:tblStylePr`) for a cell.
    pub(crate) region_alignment: Option<Alignment>,
    /// Whether this style resolved to a defined table style in `styles.xml`.
    pub(crate) resolved: bool,
}

impl TableStyle {
    /// What the style sets for a region.
    #[must_use]
    pub fn region(&self, region: Region) -> Option<&RegionStyle> {
        self.regions
            .iter()
            .find(|(r, _)| *r == region)
            .map(|(_, style)| style)
    }

    /// Whether the style gives a region a property of its own. An empty `w:tblStylePr` gives none.
    pub(crate) fn formats(&self, region: Region) -> bool {
        self.region(region).is_some_and(|style| style.filled)
    }

    /// The paragraph and run properties, the fill, the vertical alignment and the cell margins
    /// that the style gives a cell in `regions`, the regions that format the cell in the order in
    /// which they apply ([`crate::table::style_regions`]): the style's own, then each region's.
    pub(crate) fn for_regions(&self, regions: &[Region]) -> Self {
        let mut style = Self {
            para: self.para.clone(),
            run: self.run.clone(),
            shading: self.shading,
            align: self.align,
            cell_margins: self.cell_margins,
            ..Self::default()
        };
        for region in regions {
            if let Some(region) = self.region(*region) {
                style.para.apply(&region.para);
                style.run.apply(&region.run);
                if region.para.alignment.is_some() {
                    style.region_alignment = region.para.alignment;
                }
                if region.shading.is_some() {
                    style.shading = region.shading;
                }
                if region.align.is_some() {
                    style.align = region.align;
                }
                style.cell_margins.apply(&region.margins);
            }
        }
        style
    }

    /// The style that this table style gives each cell of `table`, for the regions that format
    /// the cell as the layout counts them: [`crate::table::style_regions`] on the table's
    /// properties after the cascade. Each entry holds the
    /// row's index, the cell's index in its row, the cell and its style, in the order of the
    /// rows and of the cells in each row.
    pub(crate) fn cell_styles<'t>(&self, table: &'t Table) -> Vec<(usize, usize, &'t Cell, Self)> {
        let mut props = self.table.clone();
        props.apply(&table.props);
        let rows = table.rows.len();
        let formats = |region| self.formats(region);
        let mut styles = Vec::new();
        for (row_index, row) in table.rows.iter().enumerate() {
            for (cell_index, cell) in row.cells.iter().enumerate() {
                let place = (cell_index, row.cells.len());
                let regions =
                    crate::table::style_regions(&props, formats, (row_index, rows), place);
                styles.push((row_index, cell_index, cell, self.for_regions(&regions)));
            }
        }
        styles
    }

    fn add_regions(&mut self, regions: &[(Region, RegionStyle)]) {
        for (region, style) in regions {
            if let Some((_, own)) = self.regions.iter_mut().find(|(r, _)| r == region) {
                own.apply(style);
            } else {
                self.regions.push((*region, style.clone()));
            }
        }
    }
}

/// The paragraph defaults of Word's own template, which Word takes without default paragraph
/// properties: 8 pt after and lines of 278/240. With `own`, the document defaults, the
/// template leaves out each value that `own` gives the same ([`Styles::take_template`]).
fn template_paragraph(own: Option<&ParaProps>) -> ParaProps {
    ParaProps {
        after: unless_own(
            Length::from_twips(params::DEFAULT_SPACE_AFTER),
            own.map(|p| &p.after),
        ),
        line: unless_own(
            Some(LineSpacing::Auto(params::DEFAULT_LINE_SPACING)),
            own.map(|p| &p.line),
        ),
        ..ParaProps::default()
    }
}

/// The run defaults of Word's own template, which Word takes without default run properties:
/// it kerns text from 1 pt and turns on standard ligatures, and draws Latin text in the
/// theme's minor font at 12 pt. With `own`, the document defaults, the template leaves out
/// each value that `own` gives the same ([`Styles::take_template`]).
fn template_run(own: Option<&RunProps>) -> RunProps {
    let minor = Some(FontRef::MinorLatin);
    let size = Some(params::TEMPLATE_FONT_SIZE);
    RunProps {
        kern: unless_own(Some(2), own.map(|r| &r.kern)),
        ligatures: unless_own(Some(true), own.map(|r| &r.ligatures)),
        font_ascii: unless_own(minor.clone(), own.map(|r| &r.font_ascii)),
        font_hansi: unless_own(minor, own.map(|r| &r.font_hansi)),
        size: unless_own(size, own.map(|r| &r.size)),
        size_cs: unless_own(size, own.map(|r| &r.size_cs)),
        ..RunProps::default()
    }
}

/// The template's value `template`, or none where the document's own value `own` is the
/// same.
fn unless_own<T: PartialEq>(template: Option<T>, own: Option<&Option<T>>) -> Option<T> {
    if own == Some(&template) {
        None
    } else {
        template
    }
}

/// The styles part with its document defaults.
#[derive(Clone, Debug)]
pub struct Styles {
    default_para: ParaProps,
    default_run: RunProps,
    by_id: HashMap<String, Style>,
    /// The style IDs by lowercase style name.
    names: HashMap<String, String>,
    default_paragraph_style: Option<String>,
    default_table_style: Option<String>,
    /// Whether a paragraph whose `w:pStyle` names no paragraph style takes the default
    /// paragraph style, rather than the chain of the style that it names.
    paragraph_kind_only: bool,
    /// Whether a run whose `w:rStyle` names no character style takes nothing from it, rather
    /// than the run properties of the chain of the style that it names.
    character_kind_only: bool,
    /// The rules of the document's compatibility mode, which the table styles follow.
    mode_rules: ModeRules,
    /// The document's setting `overrideTableStyleFontSizeAndJustification`.
    table_style_override: TableStyleOverride,
    /// Whether the run defaults are Word's own template's, as the part has no `w:rPrDefault`.
    template_run_defaults: bool,
    /// The style IDs and names that a lookup asked for and the part does not define.
    missed: RefCell<Missed>,
}

/// The style IDs and the names, in lowercase, that lookups in the styles asked for and did not
/// find: what the text read and laid out with the styles took for a missing style.
#[derive(Clone, Debug, Default)]
struct Missed {
    ids: HashSet<Box<str>>,
    names: HashSet<Box<str>>,
}

impl Missed {
    /// Notes `key` in `keys`, once.
    fn note(keys: &mut HashSet<Box<str>>, key: &str) {
        if !keys.contains(key) {
            keys.insert(Box::from(key));
        }
    }
}

impl Default for Styles {
    /// No styles and empty defaults, where a paragraph's or a run's style ID takes the chain of
    /// whatever style it names, until [`Styles::refer_only_paragraph_styles`] and
    /// [`Styles::refer_runs_only_to_character_styles`] say otherwise.
    fn default() -> Self {
        Self {
            default_para: ParaProps::default(),
            default_run: RunProps::default(),
            by_id: HashMap::new(),
            names: HashMap::new(),
            default_paragraph_style: None,
            default_table_style: None,
            paragraph_kind_only: false,
            character_kind_only: false,
            mode_rules: ModeRules::default(),
            // The default paragraph style yields nothing until `Styles::follow_mode` says so.
            table_style_override: TableStyleOverride::On,
            template_run_defaults: false,
            missed: RefCell::default(),
        }
    }
}

impl Styles {
    /// Reads `word/styles.xml`.
    pub(crate) fn read(reader: &mut PartReader, root: NodeId) -> Self {
        let doc = reader.doc;
        let mut styles = Self::default();
        let defaults = doc.child(root, W, "docDefaults");
        if let Some(defaults) = defaults {
            styles.read_defaults(reader, defaults);
        }
        let lacks = |name| defaults.and_then(|d| doc.child(d, W, name)).is_none();
        if lacks("pPrDefault") {
            styles.default_para = template_paragraph(None);
        }
        if lacks("rPrDefault") {
            styles.default_run = template_run(None);
            styles.template_run_defaults = true;
        }
        let mut normal_fallback = None;
        for node in doc.child_elements(root).filter(|n| doc.is(*n, W, "style")) {
            if let Some(id) = styles.read_style(reader, node) {
                normal_fallback = Some(id);
            }
        }
        if styles.default_paragraph_style.is_none() {
            styles.default_paragraph_style = normal_fallback;
        }
        styles
    }

    /// The styles of a package without a styles part: the paragraph and run defaults of
    /// Word's own template, and no styles.
    #[must_use]
    pub fn without_part() -> Self {
        Self {
            default_para: template_paragraph(None),
            default_run: template_run(None),
            template_run_defaults: true,
            ..Self::default()
        }
    }

    /// Takes the default paragraph style from Word's own template, as a target does that
    /// updates the styles of a document whose settings ask for it: the style loses the
    /// document's properties and has the paragraph and run defaults of the template, each
    /// only where it differs from the document defaults. The document defaults and every
    /// other style stay, so a style that is not based on the default paragraph style keeps the
    /// document defaults, and a table style wins over a value that the document defaults
    /// already give.
    pub fn take_template(&mut self) {
        let para = template_paragraph(Some(&self.default_para));
        let run = template_run(Some(&self.default_run));
        let normal = self.default_paragraph_style.clone();
        if let Some(style) = normal.and_then(|id| self.by_id.get_mut(&id)) {
            style.para = para;
            style.run = run;
        }
    }

    fn read_defaults(&mut self, reader: &mut PartReader, defaults: NodeId) {
        let doc = reader.doc;
        let inner = |outer, inner| {
            doc.child(defaults, W, outer)
                .and_then(|node| doc.child(node, W, inner))
        };
        if let Some(rpr) = inner("rPrDefault", "rPr") {
            self.default_run = RunProps::read(reader, rpr);
        }
        if let Some(ppr) = inner("pPrDefault", "pPr") {
            self.default_para = ParaProps::read(reader, ppr);
        }
    }

    fn read_style(&mut self, reader: &mut PartReader, node: NodeId) -> Option<String> {
        let doc = reader.doc;
        let id = doc.attribute(node, Some(W), "styleId")?;
        let kind = style_kind(reader, node);
        if is_default(doc, node) {
            match kind {
                StyleKind::Paragraph => self.default_paragraph_style = Some(id.to_owned()),
                StyleKind::Table => self.default_table_style = Some(id.to_owned()),
                StyleKind::Character | StyleKind::Numbering => {}
            }
        }
        let has_table_props = kind == StyleKind::Table
            && (["tblPr", "trPr", "tcPr"].into_iter().any(|tag| {
                doc.child(node, W, tag)
                    .is_some_and(|child| doc.child_elements(child).next().is_some())
            }) || doc.child(node, W, "tblStylePr").is_some());
        let based_on = doc
            .child(node, W, "basedOn")
            .and_then(|b| doc.attribute(b, Some(W), "val"))
            // A table style that carries its own table, row, cell, or region properties drops a
            // forward `w:basedOn` link whose target has not yet appeared in `styles.xml`.
            .filter(|base| !has_table_props || self.by_id.contains_key(*base))
            .map(str::to_owned);
        let name = doc
            .child(node, W, "name")
            .and_then(|n| doc.attribute(n, Some(W), "val"));
        let mut table = doc
            .child(node, W, "tblPr")
            .map_or_default(|t| TableProps::read(reader, t));
        // Word's immutable built-in `Normal Table` style (`sti = 11`, non-custom table style named
        // "Normal Table" or "Table Normal") always carries 108-twip side margins, 0 indent, and no
        // paragraph properties (ignoring any `w:pPr` written by third-party producers).
        let is_custom = doc
            .attribute(node, Some(W), "customStyle")
            .is_some_and(on_off::on_only_for_1_or_true);
        let is_normal_table = kind == StyleKind::Table
            && !is_custom
            && name.is_some_and(|n| {
                n.eq_ignore_ascii_case("normal table") || n.eq_ignore_ascii_case("table normal")
            });
        if is_normal_table {
            let side = Some(params::NORMAL_TABLE_SIDE_MARGIN);
            table.margins.left = side;
            table.margins.right = side;
            table.indent.get_or_insert(Length::ZERO);
        }
        let style = Style {
            kind,
            name: name.map(Box::from),
            // `RunProps::read` reads this `w:u` again through the part's reader and keeps the
            // warnings of its value.
            underline_kind: doc
                .child(node, W, "rPr")
                .and_then(|r| doc.child(r, W, "u"))
                .map(|u| {
                    reader
                        .again()
                        .enumeration(u, "val", UNDERLINE)
                        .unwrap_or(Underline::Single)
                }),
            based_on,
            para: if is_normal_table {
                ParaProps::default()
            } else {
                doc.child(node, W, "pPr")
                    .map_or_default(|p| ParaProps::read(reader, p))
            },
            run: doc
                .child(node, W, "rPr")
                .map_or_default(|r| RunProps::read(reader, r)),
            table,
            shading: cell_shading(reader, node),
            align: cell_align(reader, node),
            cell_margins: cell_margins(reader, node),
            regions: doc
                .child_elements(node)
                .filter(|n| doc.is(*n, W, "tblStylePr"))
                .filter_map(|n| {
                    let region = reader.enumeration(n, "type", REGION)?;
                    Some((region, RegionStyle::read(reader, n)))
                })
                .collect(),
        };
        self.by_id.insert(id.to_owned(), style);
        if let Some(name) = name {
            self.names.insert(name.to_lowercase(), id.to_owned());
            let aliases = doc
                .child(node, W, "aliases")
                .and_then(|n| doc.attribute(n, Some(W), "val"))
                .filter(|aliases| !aliases.is_empty());
            if let Some(aliases) = aliases {
                self.names
                    .entry(format!("{name},{aliases}").to_lowercase())
                    .or_insert_with(|| id.to_owned());
            }
        }
        (kind == StyleKind::Paragraph && name.is_some_and(|n| n.eq_ignore_ascii_case("normal")))
            .then(|| id.to_owned())
    }

    /// The ID of the style with this name, as a `STYLEREF` field names it, or of the style with
    /// this ID. Names match without regard to case, and a name followed by a comma and the
    /// style's aliases names the style too.
    #[must_use]
    pub fn id_of<'s>(&'s self, name: &'s str) -> &'s str {
        self.id_named(&name.to_lowercase())
            .map_or(name, String::as_str)
    }

    /// Returns a table style after the cascade. A missing or unknown style ID selects the
    /// default table style.
    #[must_use]
    pub fn table(&self, style: Option<&str>) -> TableStyle {
        let id = self.table_style_id(style);
        let mut out = TableStyle {
            resolved: id.is_some(),
            ..TableStyle::default()
        };
        for style in self.chain(id) {
            out.table.apply(&style.table);
            out.para.apply(&style.para);
            out.run.apply(&style.run);
            if style.shading.is_some() {
                out.shading = style.shading;
            }
            if style.align.is_some() {
                out.align = style.align;
            }
            out.cell_margins.apply(&style.cell_margins);
            out.add_regions(&style.regions);
        }
        if self.mode_rules.whole_table_align_wins() && out.align.is_some() {
            for (_, region) in &mut out.regions {
                region.align = None;
            }
        }
        out
    }

    /// The run properties of the document defaults (`w:rPrDefault`), or Word's own template's
    /// when the styles part has none.
    pub(crate) const fn default_run(&self) -> &RunProps {
        &self.default_run
    }

    /// Whether the run defaults are Word's own template's, as the styles part has no
    /// `w:rPrDefault`.
    pub(crate) const fn template_run_defaults(&self) -> bool {
        self.template_run_defaults
    }

    /// The ID of the default paragraph style, when the styles part names one.
    #[must_use]
    pub fn default_paragraph_style(&self) -> Option<&str> {
        self.default_paragraph_style.as_deref()
    }

    /// The resolved font size of the default paragraph style (`Normal`), falling back to
    /// `docDefaults` and then [`params::DEFAULT_FONT_SIZE`] (10 pt).
    pub(crate) fn default_font_size(&self) -> Length {
        let mut size = self.default_run.size;
        for style in self.chain(self.default_paragraph_style.as_deref()) {
            if let Some(s) = style.run.size {
                size = Some(s);
            }
        }
        let half_points = size
            .filter(|&value| value > 0)
            .unwrap_or(params::DEFAULT_FONT_SIZE);
        Length::from_units(half_points * (Length::UNITS_PER_POINT / 2))
    }

    /// The resolved run properties of the default paragraph style (`Normal`) over `docDefaults`.
    #[must_use]
    pub(crate) fn default_paragraph_run(&self) -> RunProps {
        let mut run = self.default_run.clone();
        let mut style_run = RunProps::default();
        for style in self.chain(self.default_paragraph_style.as_deref()) {
            style_run.apply(&style.run);
        }
        run.apply_style_layer(&style_run, &self.default_run);
        run
    }

    /// Makes a paragraph whose `w:pStyle` names no paragraph style of the part take the
    /// default paragraph style, as a target does that refers paragraphs to paragraph styles
    /// only.
    pub fn refer_only_paragraph_styles(&mut self) {
        self.paragraph_kind_only = true;
    }

    /// Makes a run or a paragraph mark whose `w:rStyle` names no character style of the part
    /// take nothing from it, as a target does that refers runs to character styles only.
    pub fn refer_runs_only_to_character_styles(&mut self) {
        self.character_kind_only = true;
    }

    /// Makes the table styles follow the document's compatibility mode and its setting
    /// `overrideTableStyleFontSizeAndJustification`.
    pub(crate) fn follow_mode(
        &mut self,
        rules: ModeRules,
        table_style_override: TableStyleOverride,
    ) {
        self.mode_rules = rules;
        self.table_style_override = table_style_override;
    }

    /// Whether a table style's font size and alignment win over the default paragraph style's
    /// where that style has Word's own default for them.
    fn default_style_yields(&self) -> bool {
        match self.table_style_override {
            TableStyleOverride::On => false,
            TableStyleOverride::Off => true,
            TableStyleOverride::Unset => self.mode_rules.default_style_yields_to_table_style(),
        }
    }

    /// The paragraph and run properties of `style`, one of a paragraph's style chain, as they
    /// apply over those of the table style `table`. Where the default paragraph style yields to
    /// the table style, its size of 12 pt and its left alignment count as unset if the table
    /// style gives its own; Word 16 kept every other size and alignment of the default style.
    fn over_table<'s>(
        &self,
        style: &'s Style,
        table: Option<&TableStyle>,
    ) -> (Cow<'s, ParaProps>, Cow<'s, RunProps>) {
        let mut para = Cow::Borrowed(&style.para);
        let mut run = Cow::Borrowed(&style.run);
        let default = || self.by_id.get(self.default_paragraph_style.as_deref()?);
        if let Some(table) = table
            && self.default_style_yields()
            && default().is_some_and(|default| std::ptr::eq(default, style))
        {
            if table.para.alignment.is_some() && para.alignment == Some(Alignment::Start) {
                para.to_mut().alignment = None;
            }
            if table.run.size.is_some() && run.size == Some(params::YIELDING_FONT_SIZE) {
                run.to_mut().size = None;
            }
        }
        (para, run)
    }

    /// The style ID whose chain a paragraph of the style ID `style` takes: that ID, or the
    /// default paragraph style when the paragraph names none, or names an ID that is no
    /// paragraph style of the part where the styles refer to paragraph styles only.
    pub(crate) fn paragraph_style_id<'s>(&'s self, style: Option<&'s str>) -> Option<&'s str> {
        let style = style.filter(|id| {
            !self.paragraph_kind_only
                || self
                    .style(id)
                    .is_some_and(|s| s.kind == StyleKind::Paragraph)
        });
        style.or(self.default_paragraph_style.as_deref())
    }

    /// Whether the document defaults or any style in the paragraph's own style chain sets
    /// `w:jc`.
    pub(crate) fn paragraph_style_sets_alignment(&self, style: Option<&str>) -> bool {
        self.default_para.alignment.is_some()
            || self
                .chain(self.paragraph_style_id(style))
                .iter()
                .any(|s| s.para.alignment.is_some())
    }

    /// Whether any style in the paragraph's style chain other than the default paragraph style
    /// (`Normal`) explicitly sets `w:sz`.
    pub(crate) fn paragraph_style_overrides_normal_size(&self, style: Option<&str>) -> bool {
        let normal = self
            .default_paragraph_style
            .as_deref()
            .and_then(|id| self.style(id));
        self.chain(self.paragraph_style_id(style))
            .into_iter()
            .any(|s| normal.is_none_or(|n| !std::ptr::eq(s, n)) && s.run.size.is_some())
    }

    /// The list that a paragraph style gives a paragraph (`w:numPr` of the style or of a style
    /// that it is based on, or of the document defaults), as [`Self::paragraph`] reads it;
    /// `None` selects the default paragraph style.
    pub(crate) fn list_of(&self, style: Option<&str>) -> Option<ListRef> {
        self.paragraph(style, None).0.numbering
    }

    /// Returns the paragraph and run properties of a paragraph style after the cascade from the
    /// document defaults. `None` selects the default paragraph style, and so does an ID that
    /// is no paragraph style of the part where [`Self::refer_only_paragraph_styles`] set that. In
    /// a table, the table style comes after the document defaults and before the paragraph
    /// style.
    #[must_use]
    pub fn paragraph(
        &self,
        style: Option<&str>,
        table: Option<&TableStyle>,
    ) -> (ParaProps, RunProps) {
        let mut para = self.default_para.clone();
        let mut run = self.default_run.clone();
        if let Some(table) = table {
            para.apply(&table.para);
            run.apply_style_layer(&table.run, &self.default_run);
        }
        let id = self.paragraph_style_id(style);
        let mut para_run = RunProps::default();
        for style in self.chain(id) {
            let (own_para, own_run) = self.over_table(style, table);
            para.apply(&own_para);
            para_run.apply(&own_run);
        }
        run.apply_style_layer(&para_run, &self.default_run);
        para.style = id.map(str::to_owned);
        (para, run)
    }

    /// Returns the paragraph properties of a paragraph whose own properties are `own`: the
    /// cascade of its style, after the table style `table` ([`Self::paragraph`]), and then
    /// `own`. It leaves out the paragraph properties of a list level, which the layout's
    /// cascade of a paragraph that it lays out puts between the style and `own`. The layout
    /// asks it where it needs a few properties of a paragraph: of the first paragraph of the
    /// next footnote, of a table or of a table row, of a footnote's paragraph for its widow
    /// control, and of a paragraph's properties before a tracked change, for their list.
    #[must_use]
    pub fn paragraph_properties_without_list_level(
        &self,
        own: &ParaProps,
        table: Option<&TableStyle>,
    ) -> ParaProps {
        let (mut para, _) = self.paragraph(own.style.as_deref(), table);
        para.apply(own);
        para
    }

    /// The name, as the part writes it, of the style of the ID `id`.
    pub(crate) fn name_of(&self, id: &str) -> Option<&str> {
        self.style(id)?.name.as_deref()
    }

    /// The name, as the part writes it, of the style whose chain a paragraph whose `w:pStyle`
    /// names `id` takes, as [`Self::paragraph_style_id`] chooses it.
    pub(crate) fn paragraph_style_name(&self, id: Option<&str>) -> Option<&str> {
        self.paragraph_style_id(id).and_then(|id| self.name_of(id))
    }

    /// The style ID whose chain a table whose `w:tblStyle` names `style` takes: that ID where
    /// the part defines it, and else the default table style.
    fn table_style_id<'s>(&'s self, style: Option<&'s str>) -> Option<&'s str> {
        style
            .filter(|id| self.style(id).is_some())
            .or(self.default_table_style.as_deref())
    }

    /// The name, as the part writes it, of the table style that a table whose `w:tblStyle`
    /// names `id` takes, as [`Self::table`] chooses it.
    pub(crate) fn table_style_name(&self, id: Option<&str>) -> Option<&str> {
        self.table_style_id(id).and_then(|id| self.name_of(id))
    }

    /// Returns the paragraph properties of a style with a list level's paragraph properties in
    /// the cascade: right below the youngest style of the chain that names a list, so that the
    /// styles it is based on lose to the level and it and the styles based on it win. The list
    /// of such a paragraph comes from its style.
    #[must_use]
    pub fn paragraph_with_level(
        &self,
        style: Option<&str>,
        table: Option<&TableStyle>,
        level: &ParaProps,
    ) -> ParaProps {
        let mut para = self.default_para.clone();
        if let Some(table) = table {
            para.apply(&table.para);
        }
        let id = self.paragraph_style_id(style);
        let chain = self.chain(id);
        let names_list = |style: &&Style| style.para.numbering.and_then(ListRef::id).is_some();
        let at = chain.iter().rposition(names_list).unwrap_or(chain.len());
        for (index, style) in chain.iter().enumerate() {
            if index == at {
                para.apply(level);
            }
            para.apply(&self.over_table(style, table).0);
        }
        if at == chain.len() {
            para.apply(level);
        }
        para.style = id.map(str::to_owned);
        para
    }

    /// Returns the run properties of a character style chain, without the defaults: none for
    /// an ID that is no character style of the part where
    /// [`Self::refer_runs_only_to_character_styles`] set that.
    #[must_use]
    pub fn character(&self, style: &str) -> RunProps {
        let mut run = RunProps::default();
        let named = (!self.character_kind_only
            || self
                .style(style)
                .is_some_and(|s| s.kind == StyleKind::Character))
        .then_some(style);
        for style in self.chain(named) {
            run.apply(&style.run);
        }
        run
    }

    /// Applies a character style chain onto `target` using ECMA-376 Part 1, 17.7.3 toggle
    /// combination relative to the document defaults.
    pub(crate) fn apply_character(&self, target: &mut RunProps, style: &str) {
        target.apply_style_layer(&self.character(style), &self.default_run);
    }

    /// Whether the directly selected style has one of the built-in link names.
    /// Derived custom styles do not take this identity.
    pub(crate) fn is_link_style(&self, id: &str) -> bool {
        ["hyperlink", "followedhyperlink"]
            .iter()
            .any(|name| self.id_named(name).is_some_and(|own| own == id))
    }

    /// The selected character style's full underline value after its style chain.
    pub(crate) fn character_underline(&self, id: &str) -> Option<Underline> {
        self.chain(Some(id))
            .iter()
            .rev()
            .find_map(|style| style.underline_kind)
    }

    /// Whether the styles part defines a style with this ID.
    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        self.style(id).is_some()
    }

    /// The style of the ID `id`, which notes the ID when the part does not define it.
    fn style(&self, id: &str) -> Option<&Style> {
        let style = self.by_id.get(id);
        if style.is_none() {
            Missed::note(&mut self.missed.borrow_mut().ids, id);
        }
        style
    }

    /// The ID of the style of the lowercase name `name`, which notes the name when no style of
    /// the part has it.
    fn id_named(&self, name: &str) -> Option<&String> {
        let id = self.names.get(name);
        if id.is_none() {
            Missed::note(&mut self.missed.borrow_mut().names, name);
        }
        id
    }

    /// Whether these styles only add styles to `earlier`, so that every lookup that asked
    /// `earlier` gets the same answer from them: the document defaults, the default styles and
    /// how paragraphs and runs refer to styles stay, every style of `earlier` stays as it is
    /// under its ID and its names, and no added style has an ID or a name that a lookup asked
    /// `earlier` for and did not find.
    pub(crate) fn only_add_to(&self, earlier: &Self) -> bool {
        let missed = earlier.missed.borrow();
        self.default_para == earlier.default_para
            && self.default_run == earlier.default_run
            && self.default_paragraph_style == earlier.default_paragraph_style
            && self.default_table_style == earlier.default_table_style
            && self.paragraph_kind_only == earlier.paragraph_kind_only
            && self.character_kind_only == earlier.character_kind_only
            && self.mode_rules == earlier.mode_rules
            && self.table_style_override == earlier.table_style_override
            && self.template_run_defaults == earlier.template_run_defaults
            && earlier
                .by_id
                .iter()
                .all(|(id, style)| self.by_id.get(id) == Some(style))
            && earlier
                .names
                .iter()
                .all(|(name, id)| self.names.get(name) == Some(id))
            && missed.ids.iter().all(|id| !self.by_id.contains_key(&**id))
            && missed
                .names
                .iter()
                .all(|name| !self.names.contains_key(&**name))
    }

    /// Takes the lookups that asked `earlier` and did not find, as lookups of these styles,
    /// which [`Self::only_add_to`] says answer them alike.
    pub(crate) fn take_missed(&self, earlier: &Self) {
        let earlier = earlier.missed.borrow();
        let mut missed = self.missed.borrow_mut();
        for id in &earlier.ids {
            Missed::note(&mut missed.ids, id);
        }
        for name in &earlier.names {
            Missed::note(&mut missed.names, name);
        }
    }

    /// Returns a style and its ancestors, the oldest ancestor first.
    fn chain(&self, id: Option<&str>) -> Vec<&Style> {
        let mut chain = Vec::new();
        let mut next = id;
        // A style ID that the part does not define stands for no style.
        let find = |id: &str| {
            self.style(id).or_else(|| {
                params::MISSING_STYLE_FALLBACK.and_then(|fallback| self.style(fallback))
            })
        };
        while let Some(style) = next.and_then(find) {
            if chain.len() == MAX_CHAIN {
                break;
            }
            chain.push(style);
            next = style.based_on.as_deref();
        }
        chain.reverse();
        chain
    }
}

/// One value for the minor (body) fonts of a theme (`a:minorFont`) and one for its major
/// (heading) fonts (`a:majorFont`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MinorMajor<T> {
    /// The value of the minor fonts.
    pub minor: T,
    /// The value of the major fonts.
    pub major: T,
}

impl<T> MinorMajor<T> {
    /// The value of each of the two font kinds through `f`, which takes the kind's element name.
    fn read(mut f: impl FnMut(&str) -> T) -> Self {
        Self {
            minor: f("minorFont"),
            major: f("majorFont"),
        }
    }
}

/// The theme fonts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Theme {
    /// The minor (body) and major (heading) Latin fonts (`a:latin`).
    pub latin: MinorMajor<Option<String>>,
    /// The minor (body) and major (heading) complex script fonts.
    pub bidi: MinorMajor<Option<String>>,
    /// The minor (body) and major (heading) East Asian fonts (`a:ea`), when they are set.
    pub east_asian: MinorMajor<Option<String>>,
    /// The minor and major fonts by script (`a:font`), such as `Jpan` and `Hans`.
    pub scripts: MinorMajor<Vec<(String, String)>>,
    /// The colors and line widths that shapes refer to.
    pub shapes: ShapeTheme,
    /// The Latin fonts of the theme of the target's default template, which the theme font
    /// references of a document without a theme part take.
    pub template: MinorMajor<Option<&'static str>>,
}

impl Theme {
    /// The theme of a document without a theme part, on a target whose default template has
    /// the minor (body) Latin font `minor`, the major (heading) Latin font `major` and the color
    /// scheme `colors`.
    #[must_use]
    pub fn of_template(minor: &'static str, major: &'static str, colors: SchemeColors) -> Self {
        let mut shapes = ShapeTheme::default();
        shapes.colors = colors;
        Self {
            template: MinorMajor {
                minor: Some(minor),
                major: Some(major),
            },
            shapes,
            ..Self::default()
        }
    }

    /// Reads `word/theme/theme1.xml`.
    pub(crate) fn read(reader: &mut PartReader, root: NodeId) -> Self {
        let doc = reader.doc;
        let scheme = doc
            .child(root, A, "themeElements")
            .and_then(|node| doc.child(node, A, "fontScheme"));
        let latin = |kind: &str| {
            scheme
                .and_then(|node| doc.child(node, A, kind))
                .and_then(|node| doc.child(node, A, "latin"))
                .and_then(|node| doc.attribute(node, None, "typeface"))
                .map(str::to_owned)
        };
        let bidi = |kind: &str| {
            let font = scheme.and_then(|node| doc.child(node, A, kind))?;
            doc.child(font, A, "cs")
                .and_then(|node| doc.attribute(node, None, "typeface"))
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        };
        let east_asian = |kind: &str| {
            let font = scheme.and_then(|node| doc.child(node, A, kind))?;
            doc.child(font, A, "ea")
                .and_then(|node| doc.attribute(node, None, "typeface"))
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        };
        let scripts = |kind: &str| -> Vec<(String, String)> {
            let Some(font) = scheme.and_then(|node| doc.child(node, A, kind)) else {
                return Vec::new();
            };
            doc.child_elements(font)
                .filter(|node| doc.is(*node, A, "font"))
                .filter_map(|node| {
                    let script = doc.attribute(node, None, "script")?;
                    let typeface = doc.attribute(node, None, "typeface")?;
                    Some((script.to_owned(), typeface.to_owned()))
                })
                .collect()
        };
        Self {
            latin: MinorMajor::read(latin),
            bidi: MinorMajor::read(bidi),
            east_asian: MinorMajor::read(east_asian),
            scripts: MinorMajor::read(scripts),
            shapes: ShapeTheme::read(doc, root, reader.drawing_warnings()),
            template: MinorMajor::default(),
        }
    }

    /// The non-empty typeface of `a:font` for `name` in `scripts`, if any.
    fn script_font<'a>(scripts: &'a [(String, String)], name: &str) -> Option<&'a str> {
        scripts
            .iter()
            .find(|(script, _)| script == name)
            .map(|(_, typeface)| typeface.as_str())
            .filter(|typeface| !typeface.is_empty())
    }

    /// The family name that a font reference stands for, for text whose East Asian language
    /// is `lang`. The theme's East Asian font is its `a:ea` typeface, or else its font for the
    /// script of that language.
    #[must_use]
    pub fn family_for<'a>(
        &'a self,
        font: &'a FontRef,
        script: Option<EastAsianScript>,
    ) -> Option<&'a str> {
        let (own, scripts) = match font {
            FontRef::MinorEastAsia => (&self.east_asian.minor, &self.scripts.minor),
            FontRef::MajorEastAsia => (&self.east_asian.major, &self.scripts.major),
            _ => return self.family(font),
        };
        own.as_deref()
            .or_else(|| Self::script_font(scripts, script?.theme_name()))
    }

    /// The family name that a `minorHAnsi` or `majorHAnsi` reference stands for under the
    /// document's `w:themeFontLang w:val` script: checks `a:font script="..."` first and falls
    /// back to `a:latin` (or the template default when no theme part is present).
    #[must_use]
    pub(crate) fn latin_family<'a>(
        &'a self,
        font: &'a FontRef,
        script: Option<&str>,
    ) -> Option<&'a str> {
        let scripts = match font {
            FontRef::MinorLatin => &self.scripts.minor,
            FontRef::MajorLatin => &self.scripts.major,
            _ => return None,
        };
        script
            .and_then(|tag| Self::script_font(scripts, tag))
            .or_else(|| self.family(font))
    }

    /// The family name that a `minorBidi` or `majorBidi` reference stands for under the document's
    /// `w:themeFontLang w:bidi` script.
    ///
    /// Without a settings bidi language (or with `x-none`), returns `None` (Word falls back to
    /// Times New Roman). With a Latin tag, returns the slot's `a:latin` font. With a complex
    /// script tag, checks `a:font script="..."` first, then `a:cs`, then the script's built-in
    /// fallback.
    #[must_use]
    pub(crate) fn bidi_family<'a>(
        &'a self,
        font: &'a FontRef,
        bidi: Option<ThemeBidiScript>,
    ) -> Option<&'a str> {
        let (own, scripts, latin) = match font {
            FontRef::MinorBidi => (
                &self.bidi.minor,
                &self.scripts.minor,
                self.family(&FontRef::MinorLatin),
            ),
            FontRef::MajorBidi => (
                &self.bidi.major,
                &self.scripts.major,
                self.family(&FontRef::MajorLatin),
            ),
            _ => return None,
        };
        match bidi? {
            ThemeBidiScript::Latin => latin,
            ThemeBidiScript::Complex(tag, fallback) => Self::script_font(scripts, tag)
                .or(own.as_deref())
                .or(match fallback {
                    BidiFallback::None => None,
                    BidiFallback::Latin => latin,
                    BidiFallback::Face(face) => Some(face),
                }),
        }
    }

    /// Returns the family name that a font reference stands for.
    #[must_use]
    pub fn family<'a>(&'a self, font: &'a FontRef) -> Option<&'a str> {
        match font {
            FontRef::Name(name) => Some(name),
            FontRef::MinorLatin => self.latin.minor.as_deref().or(self.template.minor),
            FontRef::MajorLatin => self.latin.major.as_deref().or(self.template.major),
            FontRef::MinorBidi => self
                .bidi
                .minor
                .as_deref()
                .or_else(|| Self::script_font(&self.scripts.minor, "Arab")),
            FontRef::MajorBidi => self
                .bidi
                .major
                .as_deref()
                .or_else(|| Self::script_font(&self.scripts.major, "Arab")),
            FontRef::MinorEastAsia => self.east_asian.minor.as_deref(),
            FontRef::MajorEastAsia => self.east_asian.major.as_deref(),
        }
    }
}

/// Alternate font names from the font table, and the East Asian character sets and the
/// character sets of suffixed font names that the fonts' entries name.
///
///
/// One embedded font face reference declared under `<w:font>` in `word/fontTable.xml`
/// (`w:embedRegular`, `w:embedBold`, `w:embedItalic`, or `w:embedBoldItalic`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EmbeddedFontRef {
    /// Relationship ID (`r:id`) in `word/_rels/fontTable.xml.rels`.
    pub(crate) rel_id: String,
    /// Optional obfuscation GUID (`w:fontKey`) for `.odttf` XOR de-obfuscation.
    pub(crate) font_key: Option<String>,
}

/// How a missing font whose last `w:charset` entry declares `02` (`SYMBOL_CHARSET`) classifies
/// under PANOSE (`w:panose1` family type byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SymbolCharset {
    /// Absent or `00` (Any) PANOSE family type: `Symbol` for `roman`, `Wingdings` otherwise
    /// (`Segoe UI Symbol` for `OpenSymbol` / `StarSymbol`).
    Any,
    /// `05` (Pictorial) PANOSE family type: `Symbol` (`Segoe UI Symbol` for `OpenSymbol` /
    /// `StarSymbol`).
    Pictorial,
}

/// Word finds an entry whose name differs from the run's font name in the case of ASCII
/// letters, as [`FamilyName`] compares names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontTable {
    alternates: HashMap<FamilyName, FamilyName>,
    charsets: HashMap<FamilyName, EntryCharset>,
    /// Families whose last `w:charset` entry in `word/fontTable.xml` declares `02`
    /// (`SYMBOL_CHARSET`) with an absent, `00`, or `05` PANOSE family type.
    symbol_charsets: HashMap<FamilyName, SymbolCharset>,
    /// The font class of each entry, `None` for an entry that names none.
    classes: HashMap<FamilyName, Option<FontClass>>,
    /// The complex script that each entry names, for the entries that name one.
    scripts: HashMap<FamilyName, EntryScript>,
    /// The complex script that each non-WGL4 entry names for Latin fallback (`w:charset` `B2`/`B1`
    /// or `w:csb0` Arabic/Hebrew without all four European code pages `1250`/`1251`/`1253`/`1254`).
    latin_scripts: HashMap<FamilyName, EntryScript>,
    /// The code pages of each entry's font signature (`w:csb0`), for the entries that have one.
    signatures: HashMap<FamilyName, i64>,
    /// The Unicode ranges 32 to 63 of each entry's font signature (`w:usb1`), for the entries
    /// that have them.
    ranges: HashMap<FamilyName, i64>,
    /// Embedded font parts declared in `word/fontTable.xml`, in document order.
    embedded: Vec<EmbeddedFontRef>,
}

/// The **font class** of a font table entry, its `w:family` (in the WordprocessingML schema of
/// ECMA-376, `wml.xsd`: a child of `CT_Font` whose `w:val` has the type `ST_FontFamily`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontClass {
    /// `decorative`: novelty fonts.
    Decorative,
    /// `modern`: fonts of one width for each character.
    Modern,
    /// `roman`: proportional fonts with serifs.
    Roman,
    /// `script`: fonts that look like handwriting.
    Script,
    /// `swiss`: proportional fonts without serifs.
    Swiss,
    /// `auto`: no class.
    Auto,
}

/// What a font table holds for a font name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontEntry {
    /// The table has no entry of the name.
    Absent,
    /// The entry names no font class, or one that `ST_FontFamily` lacks.
    NoClass,
    /// The entry's font class.
    Class(FontClass),
}

impl FontClass {
    /// The class of a `w:family` value, or `None` for a value that `ST_FontFamily` lacks.
    fn of(value: &str) -> Option<Self> {
        match value {
            "decorative" => Some(Self::Decorative),
            "modern" => Some(Self::Modern),
            "roman" => Some(Self::Roman),
            "script" => Some(Self::Script),
            "swiss" => Some(Self::Swiss),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

/// The East Asian set of a missing font, from its font table entry or its name, with what names
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EntrySet {
    /// The set.
    pub(crate) set: EastAsianCharset,
    /// What names it.
    pub(crate) source: SetSource,
}

/// What names the East Asian set of a font table entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SetSource {
    /// The entry's character set (`w:charset`), or a code page of its font signature (`w:csb0`).
    CodePage,
    /// The Unicode range of Bopomofo of its font signature (`w:usb1`), which names Big5.
    BopomofoRange,
    /// The name of a font without an entry, which Word knows as a name of a font of the set
    /// with this font class, or which holds a character of the East Asian font.
    Name(FontEntry),
}

/// An East Asian character set that a font table entry names in `w:charset` (ECMA-376
/// Part 1, 17.8.3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EastAsianCharset {
    /// Shift JIS, for Japanese (`80`).
    ShiftJis,
    /// Hangul, for Korean (`81`).
    Hangul,
    /// GB 2312, for Simplified Chinese (`86`).
    Gb2312,
    /// Big5, for Traditional Chinese (`88`).
    Big5,
}

impl EastAsianCharset {
    /// The character set of a `w:charset` value, a byte in hexadecimal.
    fn of(value: &str) -> Option<Self> {
        match value {
            "80" => Some(Self::ShiftJis),
            "81" => Some(Self::Hangul),
            "86" => Some(Self::Gb2312),
            "88" => Some(Self::Big5),
            _ => None,
        }
    }
}

/// A character set of a **suffixed font name**: a font name whose last word names a Windows
/// character set, such as `CYR` in `Times New Roman CYR`. A font table entry names the set in
/// `w:charset` (ECMA-376 Part 1, 17.8.3.2), as the character set values of a Windows `LOGFONT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuffixCharset {
    /// Central European, the suffix `CE` (`EE`).
    CentralEuropean,
    /// Cyrillic, the suffix `CYR` (`CC`).
    Cyrillic,
    /// Greek, the suffix `Greek` (`A1`).
    Greek,
    /// Baltic, the suffix `Baltic` (`BA`).
    Baltic,
    /// Turkish, the suffix `TUR` (`A2`).
    Turkish,
}

impl SuffixCharset {
    /// The suffixes of suffixed font names, each with the `w:charset` value of its character
    /// set and the set.
    const SUFFIXES: [(&'static str, &'static str, Self); 5] = [
        ("CE", "EE", Self::CentralEuropean),
        ("CYR", "CC", Self::Cyrillic),
        ("Greek", "A1", Self::Greek),
        ("Baltic", "BA", Self::Baltic),
        ("TUR", "A2", Self::Turkish),
    ];

    /// The character set of a `w:charset` value, a byte in hexadecimal that compares as
    /// [`numbers::hex`] reads it.
    fn of(value: &str) -> Option<Self> {
        let value = numbers::hex(value)?;
        Self::SUFFIXES
            .into_iter()
            .find(|(_, code, _)| numbers::hex(code) == Some(value))
            .map(|(_, _, set)| set)
    }

    /// The family name before the suffix of a suffixed font name, and the suffix's character
    /// set, or `None` for another name. The suffix compares as [`FamilyName`] compares names,
    /// without regard to the case of ASCII letters.
    #[must_use]
    pub fn split(name: &str) -> Option<(&str, Self)> {
        let (base, suffix) = name.trim().rsplit_once(' ')?;
        let suffix = FamilyName::new(suffix);
        let (_, _, set) = Self::SUFFIXES
            .into_iter()
            .find(|(written, _, _)| suffix.is(written))?;
        let base = base.trim_end();
        (!base.is_empty()).then_some((base, set))
    }
}

/// The complex or script-specific charset that a font table entry names: by its character set
/// (`w:charset`, ECMA-376 Part 1, 17.8.3.2), or else by a code page of its font signature
/// (`w:csb0` of `w:sig`, 17.8.3.16, whose bits are those of `ulCodePageRange1` in the OpenType
/// `OS/2` table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryScript {
    /// Arabic: the character set `B2`, or the code page 1256.
    Arabic,
    /// Hebrew: the character set `B1`, or the code page 1255.
    Hebrew,
    /// Thai: the character set `DE`, or the code page 874 (Latin fallback only).
    Thai,
    /// Vietnamese: the character set `A3` (Latin fallback only).
    Vietnamese,
}

impl EntryScript {
    /// The script of an entry's `w:charset` value and its signature's `w:csb0` value: that of
    /// the character set, or else that of the lowest code page of a complex script that the
    /// signature names, or `None` when neither names one. A signature that names the four
    /// pan-European code pages names no complex script.
    fn of(charset: Option<&str>, code_pages: Option<&str>) -> Option<Self> {
        use crate::params::{
            ARABIC_CHARSET, ARABIC_CODE_PAGE_BIT, HEBREW_CHARSET, HEBREW_CODE_PAGE_BIT,
        };
        match charset.and_then(numbers::hex) {
            Some(ARABIC_CHARSET) => return Some(Self::Arabic),
            Some(HEBREW_CHARSET) => return Some(Self::Hebrew),
            _ => {}
        }
        let pages = code_pages.and_then(numbers::hex)?;
        if names_pan_european(pages) {
            None
        } else if pages >> HEBREW_CODE_PAGE_BIT & 1 == 1 {
            Some(Self::Hebrew)
        } else if pages >> ARABIC_CODE_PAGE_BIT & 1 == 1 {
            Some(Self::Arabic)
        } else {
            None
        }
    }

    /// The script that governs Latin fallback for a missing font on Windows: explicit
    /// Arabic/Hebrew/Thai/Vietnamese `w:charset` (`B2`/`B1`/`DE`/`A3`), or `w:csb0`
    /// Hebrew/Arabic/Thai when the signature does not declare all four pan-European Windows
    /// code pages (`1250`, `1251`, `1253`, `1254`, bits `1..HEBREW_CODE_PAGE_BIT`).
    fn of_latin(charset: Option<&str>, code_pages: Option<&str>) -> Option<Self> {
        use crate::params::{ARABIC_CHARSET, HEBREW_CHARSET};
        let code = charset.and_then(numbers::hex);
        if code == Some(ARABIC_CHARSET) {
            return Some(Self::Arabic);
        }
        if code == Some(HEBREW_CHARSET) {
            return Some(Self::Hebrew);
        }
        if code.is_some() && code == numbers::hex("DE") {
            return Some(Self::Thai);
        }
        if code.is_some() && code == numbers::hex("A3") {
            return Some(Self::Vietnamese);
        }
        let pages = code_pages.and_then(numbers::hex)?;
        if names_pan_european(pages) {
            return None;
        }
        Self::of(charset, code_pages).or_else(|| {
            numbers::hex("00010000")
                .filter(|&thai| pages & thai != 0)
                .map(|_| Self::Thai)
        })
    }
}

/// Whether the code pages of a font signature (`w:csb0`) name the four pan-European Windows code
/// pages: 1250, 1251, 1253 and 1254, the bits from 1 up to the Hebrew one.
fn names_pan_european(pages: i64) -> bool {
    let pan_european = (1_i64 << crate::params::HEBREW_CODE_PAGE_BIT) - 2;
    pages & pan_european == pan_european
}

/// A character set that a font table entry names and that a rule reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryCharset {
    /// An East Asian character set.
    EastAsian(EastAsianCharset),
    /// The character set of a suffixed font name.
    Suffix(SuffixCharset),
    /// Any other explicit `w:charset` (such as `00` ANSI or `B2` Arabic).
    Other,
}

impl EntryCharset {
    /// The character set of a `w:charset` value.
    fn of(value: &str) -> Option<Self> {
        let _ = numbers::hex(value)?;
        Some(
            EastAsianCharset::of(value)
                .map(Self::EastAsian)
                .or_else(|| SuffixCharset::of(value).map(Self::Suffix))
                .unwrap_or(Self::Other),
        )
    }
}

impl FontTable {
    /// Reads `word/fontTable.xml`.
    ///
    /// Of entries whose names name one family, the first one counts and the others are left
    /// out, as the package reader keeps the first of equivalent entries.
    pub fn read(doc: &Document, root: NodeId) -> Self {
        let mut table = Self::default();
        let mut seen = HashSet::new();
        let fonts = doc
            .child_elements(root)
            .filter(|node| doc.is(*node, W, "font"));
        for node in fonts {
            let Some(name) = doc.attribute(node, Some(W), "name") else {
                continue;
            };
            let name = FamilyName::new(name);
            let charset = doc
                .child(node, W, "charset")
                .and_then(|set| doc.attribute(set, Some(W), "val"));
            table.record_symbol_charset(doc, node, &name, charset);
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(set) = charset.and_then(EntryCharset::of) {
                table.charsets.insert(name.clone(), set);
            }
            table.record_signature(doc, node, &name, charset);
            let class = doc
                .child(node, W, "family")
                .and_then(|family| doc.attribute(family, Some(W), "val"))
                .and_then(FontClass::of);
            table.classes.insert(name.clone(), class);
            let alternate = doc
                .child(node, W, "altName")
                .and_then(|alt| doc.attribute(alt, Some(W), "val"))
                .and_then(|alt| alt.split(',').next())
                .map(str::trim)
                .filter(|alt| !alt.is_empty());
            if let Some(alt) = alternate {
                table.alternates.insert(name, FamilyName::new(alt));
            }
            read_embedded_refs(doc, node, &mut table.embedded);
        }
        table
    }

    /// Records what an entry's character set and font signature (`w:sig`) say of its scripts,
    /// its code pages (`w:csb0`) and its Unicode ranges 32 to 63 (`w:usb1`).
    fn record_signature(
        &mut self,
        doc: &Document,
        node: NodeId,
        name: &FamilyName,
        charset: Option<&str>,
    ) {
        let signature = doc.child(node, W, "sig");
        let code_pages = signature.and_then(|sig| doc.attribute(sig, Some(W), "csb0"));
        if let Some(script) = EntryScript::of(charset, code_pages) {
            self.scripts.insert(name.clone(), script);
        }
        if let Some(script) = EntryScript::of_latin(charset, code_pages) {
            self.latin_scripts.insert(name.clone(), script);
        }
        if let Some(pages) = code_pages.and_then(numbers::hex) {
            self.signatures.insert(name.clone(), pages);
        }
        if let Some(ranges) = signature
            .and_then(|sig| doc.attribute(sig, Some(W), "usb1"))
            .and_then(numbers::hex)
        {
            self.ranges.insert(name.clone(), ranges);
        }
    }

    /// Embedded font face references declared in `word/fontTable.xml`.
    pub(crate) fn embedded_refs(&self) -> &[EmbeddedFontRef] {
        &self.embedded
    }

    /// Updates `self.symbol_charsets` from a font entry's `w:charset` and `w:panose1` elements.
    fn record_symbol_charset(
        &mut self,
        doc: &Document,
        node: NodeId,
        name: &FamilyName,
        charset: Option<&str>,
    ) {
        let Some(code) = charset.and_then(numbers::hex) else {
            return;
        };
        let panose_type = doc
            .child(node, W, "panose1")
            .and_then(|pan| doc.attribute(pan, Some(W), "val"))
            .and_then(|val| val.get(..2));
        match (code, panose_type) {
            (0x02, None | Some("00")) => {
                self.symbol_charsets
                    .insert(name.clone(), SymbolCharset::Any);
            }
            (0x02, Some("05")) => {
                self.symbol_charsets
                    .insert(name.clone(), SymbolCharset::Pictorial);
            }
            _ => {
                self.symbol_charsets.remove(name);
            }
        }
    }
}

fn read_embedded_refs(doc: &Document, node: NodeId, out: &mut Vec<EmbeddedFontRef>) {
    for tag in [
        "embedRegular",
        "embedBold",
        "embedItalic",
        "embedBoldItalic",
    ] {
        let Some(embed) = doc.child(node, W, tag) else {
            continue;
        };
        let Some(rel_id) = doc
            .attribute(embed, Some(R), "id")
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let font_key = doc
            .attribute(embed, Some(W), "fontKey")
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned);
        out.push(EmbeddedFontRef {
            rel_id: rel_id.to_owned(),
            font_key,
        });
    }
}

impl FontTable {
    /// Returns the alternate name that the font table gives for a font.
    #[must_use]
    pub fn alternate(&self, name: &FamilyName) -> Option<&FamilyName> {
        self.alternates.get(name)
    }

    /// The East Asian character set that the font table's entry for a font names.
    #[must_use]
    pub fn east_asian_charset(&self, name: &FamilyName) -> Option<EastAsianCharset> {
        match self.charsets.get(name) {
            Some(EntryCharset::EastAsian(set)) => Some(*set),
            Some(EntryCharset::Suffix(_) | EntryCharset::Other) | None => None,
        }
    }

    /// Whether the font table's entry for `name` explicitly declares an East Asian `w:charset`
    /// (`Some(true)`), a non-East-Asian `w:charset` (`Some(false)`), or no `w:charset` (`None`).
    #[must_use]
    pub(crate) fn declares_east_asian_charset(&self, name: &FamilyName) -> Option<bool> {
        match self.charsets.get(name) {
            Some(EntryCharset::EastAsian(_)) => Some(true),
            Some(EntryCharset::Suffix(_) | EntryCharset::Other) => Some(false),
            None => None,
        }
    }

    /// The character set of a suffixed font name that the font table's entry for a font names.
    #[must_use]
    pub fn suffix_charset(&self, name: &FamilyName) -> Option<SuffixCharset> {
        match self.charsets.get(name) {
            Some(EntryCharset::Suffix(set)) => Some(*set),
            Some(EntryCharset::EastAsian(_) | EntryCharset::Other) | None => None,
        }
    }

    /// The complex script that the font table's entry for a font names.
    #[must_use]
    pub fn complex_script(&self, name: &FamilyName) -> Option<EntryScript> {
        self.scripts.get(name).copied()
    }

    /// The complex script that governs Latin fallback for a missing font on Windows.
    #[must_use]
    pub(crate) fn latin_complex_script(&self, name: &FamilyName) -> Option<EntryScript> {
        self.latin_scripts.get(name).copied()
    }

    /// Whether the font table's entry for a font has a font signature that names no Latin code
    /// page: its `w:csb0` lacks the code page 1252. An entry without a signature gives `false`.
    #[must_use]
    pub(crate) fn names_no_latin_code_page(&self, name: &FamilyName) -> bool {
        self.signature_names(name, crate::params::LATIN_CODE_PAGE_BIT) == Some(false)
    }

    /// Whether the font table's entry for a font has a font signature whose `w:csb0` names the
    /// code page of the bit `bit`. An entry without a signature gives `false`.
    #[must_use]
    pub(crate) fn names_code_page(&self, name: &FamilyName, bit: u32) -> bool {
        self.signature_names(name, bit) == Some(true)
    }

    /// Whether the code pages of the font signature of the font table's entry for a font
    /// (`w:csb0`) have the bit `bit` set; `None` for an entry without a signature.
    fn signature_names(&self, name: &FamilyName, bit: u32) -> Option<bool> {
        self.signatures.get(name).map(|pages| pages >> bit & 1 == 1)
    }

    /// The East Asian set that the font signature of the font table's entry for a font names:
    /// the first of the code pages of Shift JIS, Wansung, Big5 and GB 2312 that its `w:csb0`
    /// names, in that order, or else Big5 where its `w:usb1` names the Unicode range of
    /// Bopomofo. Johab and the other ranges name none.
    #[must_use]
    pub(crate) fn signature_set(&self, name: &FamilyName) -> Option<EntrySet> {
        use crate::params::{
            BIG5_CODE_PAGE_BIT, BOPOMOFO_RANGE_BIT, GB2312_CODE_PAGE_BIT, SHIFT_JIS_CODE_PAGE_BIT,
            WANSUNG_CODE_PAGE_BIT,
        };
        [
            (SHIFT_JIS_CODE_PAGE_BIT, EastAsianCharset::ShiftJis),
            (WANSUNG_CODE_PAGE_BIT, EastAsianCharset::Hangul),
            (BIG5_CODE_PAGE_BIT, EastAsianCharset::Big5),
            (GB2312_CODE_PAGE_BIT, EastAsianCharset::Gb2312),
        ]
        .into_iter()
        .find(|&(bit, _)| self.names_code_page(name, bit))
        .map(|(_, set)| EntrySet {
            set,
            source: SetSource::CodePage,
        })
        .or_else(|| {
            self.ranges
                .get(name)
                .is_some_and(|ranges| ranges >> BOPOMOFO_RANGE_BIT & 1 == 1)
                .then_some(EntrySet {
                    set: EastAsianCharset::Big5,
                    source: SetSource::BopomofoRange,
                })
        })
    }

    /// What the font table's entry for a font says of its font class.
    #[must_use]
    pub fn entry(&self, name: &FamilyName) -> FontEntry {
        match self.classes.get(name) {
            None => FontEntry::Absent,
            Some(None) => FontEntry::NoClass,
            Some(Some(class)) => FontEntry::Class(*class),
        }
    }

    /// The symbol-charset classification of `name` when its last `w:charset` entry declares
    /// `02` (`SYMBOL_CHARSET`) without a non-pictorial Latin PANOSE family type.
    #[must_use]
    pub(crate) fn symbol_charset(&self, name: &FamilyName) -> Option<SymbolCharset> {
        self.symbol_charsets.get(name).copied()
    }
}

/// Document settings that layout needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The distance between default tab stops.
    pub default_tab_stop: Length,
    /// What the rules that depend on the compatibility mode do in this document, from the
    /// `compatibilityMode` compatibility setting.
    pub mode_rules: ModeRules,
    /// Whether `overrideTableStyleFontSizeAndJustification` is turned on in `w:compat`.
    pub(crate) table_style_override: TableStyleOverride,
    /// Whether even pages have their own headers and footers (`w:evenAndOddHeaders`).
    pub even_and_odd_headers: bool,
    /// How footnotes and endnotes are numbered and where they stand (`w:footnotePr`,
    /// `w:endnotePr`), which each section's own elements stand over.
    pub notes: ByNoteKind<NoteSetup>,
    /// Whether the left indent of a hanging indent is a tab stop for the tab after a list
    /// label. `w:doNotUseIndentAsNumberingTabStop` turns it off.
    pub indent_is_numbering_tab_stop: bool,
    /// Whether the gutter lies in the top margin (`w:gutterAtTop`) instead of the left one.
    pub gutter_at_top: bool,
    /// Which side margins the pages take (`w:mirrorMargins`).
    pub side_margins: SideMargins,
    /// Which separator stands above the footnotes of a page.
    pub footnote_separators: NoteSeparators,
    /// Special footnote IDs listed under `<w:settings><w:footnotePr><w:footnote w:id="..."/>`.
    pub(crate) listed_footnotes: ListedSpecialNotes,
    /// Special endnote IDs listed under `<w:settings><w:endnotePr><w:endnote w:id="..."/>`.
    pub(crate) listed_endnotes: ListedSpecialNotes,
    /// The script of the document's East Asian language (`w:themeFontLang w:eastAsia`), for
    /// text whose run properties name none.
    pub east_asian_script: Option<EastAsianScript>,
    /// How `w:themeFontLang w:bidi` resolves `minorBidi` and `majorBidi` theme fonts.
    pub(crate) bidi_theme_script: Option<ThemeBidiScript>,
    /// ISO 15924 script tag from `w:themeFontLang w:val` for resolving `minorHAnsi`/`majorHAnsi`.
    pub(crate) latin_theme_script: Option<&'static str>,
    /// Whether OpenType figure features (`w14:numSpacing`, `w14:numForm`) are enabled.
    pub(crate) open_type_figures: OpenTypeFigures,
    /// Whether kerned runs close up pairs of punctuation marks.
    pub punctuation_kerning: PunctuationKerning,
    /// Whether `w:noPunctuationKerning` explicitly disables punctuation kerning.
    pub(crate) no_punctuation_kerning: CompatFlag,
    /// What justified lines do with the blank halves of punctuation marks.
    pub punctuation: Punctuation,
    /// Raw `w:characterSpacingControl` compression state (`compressPunctuation` or
    /// `compressPunctuationAndJapaneseKana`), independent of `w:useFELayout`.
    pub character_spacing: Punctuation,
    /// Whether justified lines without spaces spread their room over the gaps between glyphs.
    pub gap_spread: GapSpread,
    /// How much of its run's character spacing a full-width character takes.
    pub full_width_spacing: FullWidthSpacing,
    /// How wide a space next to East Asian text is.
    pub space_balance: SpaceBalance,
    /// Whether the lines of table cells follow the section's line grid.
    pub cell_grid: CellGrid,
    /// Whether a justified paragraph justifies its lines that end in a soft line break.
    pub soft_break_lines: SoftBreakLines,
    /// Whose justification the settings ask for (`w:wpJustification`).
    pub justification: Justification,
    /// How the document reads automatic paragraph spacing.
    pub html_auto_spacing: HtmlAutoSpacing,
    /// Whether the settings ask for the styles of the template.
    pub template_styles: TemplateStyles,
    /// The document's automatic hyphenation (`w:autoHyphenation`), or `None` when it is off.
    pub hyphenation: Option<AutoHyphenation>,
    /// The page color of the main document (`w:background w:color`), or `None` when it has
    /// none. It fills every page under all else, also when the settings do not ask to show it
    /// (`w:displayBackgroundShape`), and it is the shading behind automatic text where no fill
    /// lies.
    pub page_color: Option<[u8; 3]>,
    /// Whether display fractions step down in size like inline fractions (`m:mathPr/m:smallFrac`).
    pub(crate) small_frac: crate::props::SmallFractions,
    /// Document-level display-equation defaults (`m:mathPr/m:dispDef`, `m:defJc`, `m:lMargin`,
    /// `m:rMargin`).
    pub(crate) math_display: crate::props::MathDisplaySettings,
    /// Whether `w:compat/w:spaceForUL` is set, which shifts the alignment box of exact lines
    /// under `w:textAlignment`.
    pub(crate) space_for_ul: CompatFlag,
    /// Whether `w:compat/w:splitPgBreakAndParaMark` is set, which keeps the trailing paragraph
    /// mark on its own line at the top of the next page below `SPLIT_MARK_IGNORED_MODE`.
    pub(crate) split_page_break_mark: CompatFlag,
    /// Whether `w:compat/w:useAltKinsokuLineBreakRules` is set (ECMA-376 Part 1, 17.15.3.57),
    /// which disables hanging punctuation (`w:overflowPunct`).
    pub(crate) alt_kinsoku: AltKinsoku,
    /// Whether `w:compat/w:shapeLayoutLikeWW8` is set (ECMA-376 Part 4, 2.15.3.41), which
    /// emulates Word 97 floating shape wrapping in compatibility modes below 15.
    pub(crate) shape_layout_like_ww8: ShapeLayoutLikeWw8,
    /// Whether `w:compat/w:wrapTrailSpaces` is set (ECMA-376 Part 4, 14.8.3.67), which wraps
    /// extra trailing spaces past the line width onto the next line below compatibility mode 15.
    pub(crate) wrap_trail_spaces: CompatFlag,
    /// Whether `w:compat/w:alignTablesRowByRow` is set (ECMA-376 Part 4, 14.8.3.2), which aligns
    /// each row's actual cell span independently of `w:gridBefore` and `w:gridAfter`.
    pub(crate) align_tables_row_by_row: CompatFlag,
    /// Whether `w:compat/w:noTabHangInd` is set (ECMA-376 Part 1, 17.15.3.1), which suppresses
    /// the implicit custom tab stop at the left indent of a hanging-indent paragraph in
    /// compatibility modes below 15.
    pub(crate) no_tab_hang_ind: CompatFlag,
}

/// Whether a binary compatibility flag under `w:compat` is set in `word/settings.xml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CompatFlag {
    /// Option absent or off.
    #[default]
    Off,
    /// Option set.
    On,
}

impl CompatFlag {
    const fn of(set: bool) -> Self {
        if set { Self::On } else { Self::Off }
    }
}

/// Whether `w:compat/w:shapeLayoutLikeWW8` is set in `word/settings.xml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ShapeLayoutLikeWw8 {
    /// Option absent or off.
    #[default]
    Off,
    /// Option set.
    On,
}

impl ShapeLayoutLikeWw8 {
    /// Reads `w:compat/w:shapeLayoutLikeWW8`.
    fn read(doc: &Document, compat: Option<NodeId>) -> Self {
        if compat
            .and_then(|c| doc.child(c, W, "shapeLayoutLikeWW8"))
            .is_some_and(|n| on_off::off_only_for_0_or_false(doc, n))
        {
            Self::On
        } else {
            Self::Off
        }
    }
}

/// Whether `w:compat/w:useAltKinsokuLineBreakRules` is set in `word/settings.xml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AltKinsoku {
    /// Standard kinsoku rules (option absent or off).
    #[default]
    Standard,
    /// Alternate kinsoku rules (option set; disables hanging punctuation).
    Alternate,
}

impl AltKinsoku {
    const fn of(alternate: bool) -> Self {
        if alternate {
            Self::Alternate
        } else {
            Self::Standard
        }
    }
}

impl Settings {
    /// Whether a paragraph ending with a page break keeps an empty trailing line for its mark
    /// at the top of the next page (`w:splitPgBreakAndParaMark` below `SPLIT_MARK_IGNORED_MODE`),
    /// or drops it.
    #[must_use]
    pub(crate) fn page_break_mark(&self) -> crate::lines::PageBreakMark {
        if self.split_page_break_mark == CompatFlag::On && self.mode_rules.splits_page_break_mark()
        {
            crate::lines::PageBreakMark::Kept
        } else {
            crate::lines::PageBreakMark::Dropped
        }
    }
}

/// The settings of a document's automatic hyphenation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoHyphenation {
    /// The hyphenation zone (`w:hyphenationZone`): in the compatibility modes where it holds, a
    /// word that does not fit is hyphenated only when the room that the line leaves for it is
    /// wider than the zone.
    pub zone: Length,
    /// The most lines in a row that may end with a hyphen (`w:consecutiveHyphenLimit`), or
    /// `None` for no limit, which 0 and a missing element give.
    pub limit: Option<std::num::NonZeroUsize>,
    /// Whether words in capitals are hyphenated (`w:doNotHyphenateCaps`).
    pub capitals: Capitals,
}

/// Whether automatic hyphenation hyphenates a word whose letters are all capitals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capitals {
    /// Words in capitals are hyphenated as other words.
    Hyphenated,
    /// Words in capitals stay whole (`w:doNotHyphenateCaps`).
    Kept,
}

/// Special footnote or endnote IDs listed under `<w:settings>` (`<w:footnotePr>` or `<w:endnotePr>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ListedSpecialNotes {
    ids: [Option<crate::body::NoteId>; 4],
}

impl ListedSpecialNotes {
    fn read(reader: &mut PartReader, root: NodeId, pr_name: &str, item_name: &str) -> Self {
        let doc = reader.doc;
        let mut ids = [None; 4];
        let Some(pr) = doc.child(root, W, pr_name) else {
            return Self { ids };
        };
        for (slot, id) in ids.iter_mut().zip(
            doc.child_elements(pr)
                .filter(|node| doc.is(*node, W, item_name))
                .filter_map(|node| crate::body::NoteId::read(reader, node)),
        ) {
            *slot = Some(id);
        }
        Self { ids }
    }

    pub(crate) fn contains(self, id: crate::body::NoteId) -> bool {
        self.ids.contains(&Some(id))
    }
}

/// Which separator stands above the footnotes of a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoteSeparators {
    /// The settings list no special footnotes, so the separator is the application's own
    /// and not the one that the footnotes part has.
    #[default]
    Own,
    /// The settings list special footnotes (`w:footnotePr` with `w:footnote`), which are the
    /// separators of the footnotes part.
    Listed,
}

impl NoteSeparators {
    /// Reads which separator the settings under `root` ask for.
    fn read(doc: &Document, root: NodeId) -> Self {
        let listed = doc
            .child(root, W, "footnotePr")
            .is_some_and(|list| doc.child(list, W, "footnote").is_some());
        if listed { Self::Listed } else { Self::Own }
    }
}

/// Whether a document's settings ask the application to update its styles from the template.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TemplateStyles {
    /// No `w:linkStyles`, or the settings name an attached template.
    #[default]
    Kept,
    /// `w:linkStyles` is on and the settings name no attached template, so the template is
    /// the application's own.
    Linked,
}

impl TemplateStyles {
    fn read(doc: &Document, root: NodeId) -> Self {
        if on_off::child_off_only_for_0_or_false(doc, root, "linkStyles")
            && doc.child(root, W, "attachedTemplate").is_none()
        {
            Self::Linked
        } else {
            Self::Kept
        }
    }
}

/// Whether the lines of table cells follow the section's line grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellGrid {
    /// A cell's lines keep their own heights, as without a grid.
    #[default]
    Own,
    /// A cell's lines follow the grid as the body's do: the compatibility option
    /// `w:adjustLineHeightInTable` is set.
    Follows,
}

/// Which side margins the pages of a document take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SideMargins {
    /// Every page takes the left and right margins of its section.
    #[default]
    Section,
    /// A mirrored page, one with an even number, swaps the left and right margins of its
    /// section (`w:mirrorMargins`).
    Mirrored,
    /// Book-fold printing (`w:bookFoldPrinting`): on landscape sections, `w:right + w:gutter`
    /// sits on the inside edge (left on odd pages, right on even pages) and `w:left` sits on the
    /// outside edge; on portrait sections, `w:gutter` is omitted from `w:left`.
    BookFold,
    /// Reverse book-fold printing (`w:bookFoldRevPrinting`): on landscape sections,
    /// `w:right + w:gutter` sits on the inside edge (right on odd pages, left on even pages) and
    /// `w:left` sits on the outside edge; on portrait sections, `w:gutter` is omitted from
    /// `w:left`.
    BookFoldReverse,
}

impl SideMargins {
    /// Reads side-margin settings (`w:mirrorMargins`, `w:bookFoldPrinting`, `w:bookFoldRevPrinting`).
    fn read(doc: &Document, root: NodeId) -> Self {
        if on_off::child_off_only_for_0_or_false(doc, root, "mirrorMargins") {
            Self::Mirrored
        } else if on_off::child_off_only_for_0_or_false(doc, root, "bookFoldPrinting") {
            Self::BookFold
        } else if on_off::child_off_only_for_0_or_false(doc, root, "bookFoldRevPrinting") {
            Self::BookFoldReverse
        } else {
            Self::Section
        }
    }
}

/// How wide a space (U+0020) next to East Asian text is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpaceBalance {
    /// Every space keeps its font's own width.
    #[default]
    Own,
    /// A space next to an East Asian character, and the spaces that it stands among, advance
    /// half an em of their font: the compatibility options
    /// `w:balanceSingleByteDoubleByteWidth` and `w:useFELayout` are both set.
    HalfEm,
}

/// How much of its run's character spacing a full-width character takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FullWidthSpacing {
    /// The spacing once, as every other character.
    #[default]
    Once,
    /// The spacing twice, once for each half cell: the compatibility option
    /// `w:balanceSingleByteDoubleByteWidth` is set.
    Twice,
}

/// Whether kerned runs close up pairs of East Asian punctuation marks by half an em.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PunctuationKerning {
    /// Every mark keeps its width.
    #[default]
    Off,
    /// Kerned runs close up the pairs: the compatibility option `w:useFELayout` is set and
    /// `w:noPunctuationKerning` is not.
    On,
}

/// `ST_CharacterSpacing` (`w:characterSpacingControl`), as whether punctuation is compressed:
/// the compression of Japanese kana too is drawn as that of punctuation only.
const CHARACTER_SPACING: &Values<bool> = &Values::new(&[
    own("doNotCompress", false),
    own("compressPunctuation", true),
    another("compressPunctuationAndJapaneseKana", true),
]);

/// What justified lines do with the blank halves of punctuation marks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Punctuation {
    /// They keep their width.
    #[default]
    Kept,
    /// They shrink so that more text fits: `w:characterSpacingControl` is
    /// `compressPunctuation` and the compatibility option `w:useFELayout` is set.
    Compressed,
}

impl Punctuation {
    /// Returns [`Self::Compressed`] when `compressed` holds, else [`Self::Kept`].
    #[must_use]
    pub const fn of(compressed: bool) -> Self {
        if compressed {
            Self::Compressed
        } else {
            Self::Kept
        }
    }
}

/// What a justified line without spaces does with the room that it has left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GapSpread {
    /// It keeps the room at its end.
    #[default]
    Kept,
    /// It spreads the room over the gaps between its glyphs in equal shares: the compatibility
    /// option `w:useFELayout` is set, whatever the punctuation does.
    Spread,
}

impl GapSpread {
    /// The gap spread of a document that sets `w:useFELayout` (`east_asian_layout`) or not.
    const fn of(east_asian_layout: bool) -> Self {
        if east_asian_layout {
            Self::Spread
        } else {
            Self::Kept
        }
    }
}

/// Whose justification the settings ask for: Word's own, or that of `WordPerfect`, which the
/// compatibility option `w:wpJustification` asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Justification {
    /// Word's own.
    #[default]
    Word,
    /// That of `WordPerfect`: the option is set.
    WordPerfect,
}

impl Justification {
    /// The justification where the option is set (`set`) or not.
    const fn of(set: bool) -> Self {
        if set { Self::WordPerfect } else { Self::Word }
    }
}

/// Whether a justified paragraph justifies its lines that end in a soft line break (a `w:br`
/// without a page or column type, or a `w:cr`), as the compatibility option
/// `w:doNotExpandShiftReturn` says (ECMA-376 Part 1, 17.15.3.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoftBreakLines {
    /// Justified, as every line of the paragraph but its last.
    #[default]
    Justified,
    /// Aligned as the paragraph's last line: the option is set.
    AsLastLine,
}

impl SoftBreakLines {
    /// The alignment of the lines where the option is set (`set`) or not.
    fn of(set: bool) -> Self {
        if set {
            Self::AsLastLine
        } else {
            Self::Justified
        }
    }
}

/// Whether OpenType figure features (`w14:numSpacing`, `w14:numForm`) are enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OpenTypeFigures {
    /// Disabled (explicit `enableOpenTypeFeatures="0"`, or absent before mode 15).
    #[default]
    Off,
    /// Enabled (explicit `enableOpenTypeFeatures="1"`, or absent from mode 15 onward).
    On,
}

impl OpenTypeFigures {
    fn read(mode_rules: ModeRules, open_type_setting: Option<bool>) -> Self {
        let on = open_type_setting.unwrap_or_else(|| {
            mode_rules.open_type_kerning() != crate::mode::OpenTypeKerning::Legacy
        });
        if on { Self::On } else { Self::Off }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_tab_stop: Length::from_units(
                params::DEFAULT_TAB_DISTANCE * Length::UNITS_PER_TWIP,
            ),
            mode_rules: ModeRules::default(),
            table_style_override: TableStyleOverride::Unset,
            even_and_odd_headers: false,
            notes: ByNoteKind::DEFAULT,
            indent_is_numbering_tab_stop: true,
            gutter_at_top: false,
            side_margins: SideMargins::Section,
            footnote_separators: NoteSeparators::Own,
            listed_footnotes: ListedSpecialNotes::default(),
            listed_endnotes: ListedSpecialNotes::default(),
            east_asian_script: None,
            bidi_theme_script: None,
            latin_theme_script: None,
            open_type_figures: OpenTypeFigures::Off,
            punctuation_kerning: PunctuationKerning::Off,
            no_punctuation_kerning: CompatFlag::Off,
            punctuation: Punctuation::Kept,
            character_spacing: Punctuation::Kept,
            gap_spread: GapSpread::Kept,
            full_width_spacing: FullWidthSpacing::Once,
            space_balance: SpaceBalance::Own,
            cell_grid: CellGrid::Own,
            soft_break_lines: SoftBreakLines::Justified,
            justification: Justification::Word,
            html_auto_spacing: HtmlAutoSpacing::Html,
            template_styles: TemplateStyles::Kept,
            hyphenation: None,
            page_color: None,
            small_frac: crate::props::SmallFractions::Off,
            math_display: crate::props::MathDisplaySettings::default(),
            space_for_ul: CompatFlag::Off,
            split_page_break_mark: CompatFlag::Off,
            alt_kinsoku: AltKinsoku::Standard,
            shape_layout_like_ww8: ShapeLayoutLikeWw8::Off,
            wrap_trail_spaces: CompatFlag::Off,
            align_tables_row_by_row: CompatFlag::Off,
            no_tab_hang_ind: CompatFlag::Off,
        }
    }
}

/// The automatic hyphenation that the settings `root` turn on (`w:autoHyphenation`, read as
/// `ST_OnOff`), with its zone, its limit and its rule for capitals, or `None` when it is off.
fn auto_hyphenation(reader: &mut PartReader, root: NodeId) -> Option<AutoHyphenation> {
    let doc = reader.doc;
    if !doc
        .child(root, W, "autoHyphenation")
        .is_some_and(|node| on_off::element(doc, node, W))
    {
        return None;
    }
    let zone = doc
        .child(root, W, "hyphenationZone")
        .and_then(|node| reader.twips(node, "val"))
        .filter(|zone| zone.units() >= 0)
        .unwrap_or(Length::from_units(
            params::DEFAULT_HYPHENATION_ZONE * Length::UNITS_PER_TWIP,
        ));
    let limit = doc
        .child(root, W, "consecutiveHyphenLimit")
        .and_then(|node| reader.number::<usize>(node, "val", numbers::NOT_NEGATIVE))
        .and_then(std::num::NonZeroUsize::new);
    let capitals = if doc
        .child(root, W, "doNotHyphenateCaps")
        .is_some_and(|node| on_off::element(doc, node, W))
    {
        Capitals::Kept
    } else {
        Capitals::Hyphenated
    };
    Some(AutoHyphenation {
        zone,
        limit,
        capitals,
    })
}

/// The setting `overrideTableStyleFontSizeAndJustification` of `word/settings.xml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TableStyleOverride {
    /// Setting absent, so that the compatibility mode decides.
    #[default]
    Unset,
    /// Setting turned off (`w:val="0"`).
    Off,
    /// Setting enabled (`w:val="1"`).
    On,
}

/// Finds a `<w:compatSetting w:name="name">` inside `w:compat` or directly under `root`.
fn find_compat_setting(
    doc: &f_office_xml::Document,
    compat: Option<NodeId>,
    root: NodeId,
    name: &str,
) -> Option<NodeId> {
    compat
        .into_iter()
        .flat_map(|c| doc.child_elements(c))
        .chain(doc.child_elements(root))
        .filter(|node| doc.is(*node, W, "compatSetting"))
        .find(|node| doc.attribute(*node, Some(W), "name") == Some(name))
}

impl Settings {
    /// Reads `word/settings.xml`.
    pub(crate) fn read(reader: &mut PartReader, root: NodeId) -> Self {
        let doc = reader.doc;
        let defaults = Self::default();
        // A distance of 0 leaves no default stops, so that a tab without a custom stop after
        // it takes no room.
        let default_tab_stop = doc
            .child(root, W, "defaultTabStop")
            .and_then(|node| reader.twips(node, "val"))
            .filter(|stop| stop.units() >= 0)
            .unwrap_or(defaults.default_tab_stop);
        let compat = doc.child(root, W, "compat");
        let compat_on = |name: &str| {
            compat
                .and_then(|c| doc.child(c, W, name))
                .is_some_and(|n| on_off::off_only_for_0_or_false(doc, n))
        };
        let use_fe_layout = compat_on("useFELayout");
        // Word also reads the mode outside `w:compat`.
        let compat_flag = |name: &str| read_compat_flag(doc, compat, root, name);
        let compatibility_mode = CompatibilityMode::read(
            find_compat_setting(doc, compat, root, "compatibilityMode")
                .and_then(|node| reader.number(node, "val", numbers::ANY)),
        );
        let open_type_setting = compat_flag("enableOpenTypeFeatures");
        let table_style_override = match compat_flag("overrideTableStyleFontSizeAndJustification") {
            Some(true) => TableStyleOverride::On,
            Some(false) => TableStyleOverride::Off,
            None => TableStyleOverride::Unset,
        };
        let mode_rules = ModeRules::of(compatibility_mode)
            .with_open_type_features(open_type_setting == Some(true));
        let open_type_figures = OpenTypeFigures::read(mode_rules, open_type_setting);
        let compressed = doc
            .child(root, W, "characterSpacingControl")
            .and_then(|node| reader.enumeration(node, "val", CHARACTER_SPACING))
            .unwrap_or(false);
        let (east_asian_script, bidi_theme_script, latin_theme_script) =
            read_theme_langs(doc, root);
        let no_punct_kern =
            on_off::child_off_only_for_0_or_false(doc, root, "noPunctuationKerning");
        let (small_frac, math_display) = math_settings(doc, root);
        Self {
            default_tab_stop,
            mode_rules,
            table_style_override,
            even_and_odd_headers: on_off::child_off_only_for_0_or_false(
                doc,
                root,
                "evenAndOddHeaders",
            ),
            notes: ByNoteKind::read(reader, root).over(defaults.notes),
            indent_is_numbering_tab_stop: !compat_on("doNotUseIndentAsNumberingTabStop"),
            gutter_at_top: on_off::child_off_only_for_0_or_false(doc, root, "gutterAtTop"),
            side_margins: SideMargins::read(doc, root),
            footnote_separators: NoteSeparators::read(doc, root),
            listed_footnotes: ListedSpecialNotes::read(reader, root, "footnotePr", "footnote"),
            listed_endnotes: ListedSpecialNotes::read(reader, root, "endnotePr", "endnote"),
            template_styles: TemplateStyles::read(doc, root),
            east_asian_script,
            bidi_theme_script,
            latin_theme_script,
            open_type_figures,
            punctuation_kerning: if use_fe_layout && !no_punct_kern {
                PunctuationKerning::On
            } else {
                PunctuationKerning::Off
            },
            no_punctuation_kerning: CompatFlag::of(no_punct_kern),
            punctuation: Punctuation::of(use_fe_layout && compressed),
            character_spacing: Punctuation::of(compressed),
            gap_spread: GapSpread::of(use_fe_layout),
            full_width_spacing: if compat_on("balanceSingleByteDoubleByteWidth") {
                FullWidthSpacing::Twice
            } else {
                FullWidthSpacing::Once
            },
            space_balance: if use_fe_layout && compat_on("balanceSingleByteDoubleByteWidth") {
                SpaceBalance::HalfEm
            } else {
                SpaceBalance::Own
            },
            cell_grid: if compat_on("adjustLineHeightInTable") {
                CellGrid::Follows
            } else {
                CellGrid::Own
            },
            soft_break_lines: SoftBreakLines::of(compat_on("doNotExpandShiftReturn")),
            justification: Justification::of(compat_on("wpJustification")),
            html_auto_spacing: HtmlAutoSpacing::of(compat_on("doNotUseHTMLParagraphAutoSpacing")),
            hyphenation: auto_hyphenation(reader, root),
            page_color: None,
            small_frac,
            math_display,
            space_for_ul: CompatFlag::of(compat_on("spaceForUL")),
            split_page_break_mark: CompatFlag::of(compat_on("splitPgBreakAndParaMark")),
            alt_kinsoku: AltKinsoku::of(compat_on("useAltKinsokuLineBreakRules")),
            shape_layout_like_ww8: ShapeLayoutLikeWw8::read(doc, compat),
            wrap_trail_spaces: CompatFlag::of(compat_on("wrapTrailSpaces")),
            align_tables_row_by_row: CompatFlag::of(compat_on("alignTablesRowByRow")),
            no_tab_hang_ind: CompatFlag::of(compat_on("noTabHangInd")),
        }
    }
}

fn read_theme_langs(
    doc: &Document,
    root: NodeId,
) -> (
    Option<EastAsianScript>,
    Option<ThemeBidiScript>,
    Option<&'static str>,
) {
    let attr = |name| {
        doc.child(root, W, "themeFontLang")
            .and_then(|node| doc.attribute(node, Some(W), name))
    };
    (
        attr("eastAsia").and_then(EastAsianScript::of),
        attr("bidi").and_then(ThemeBidiScript::of),
        attr("val").and_then(theme_latin_script),
    )
}

fn read_compat_flag(
    doc: &Document,
    compat: Option<NodeId>,
    root: NodeId,
    name: &str,
) -> Option<bool> {
    find_compat_setting(doc, compat, root, name)
        .and_then(|node| doc.attribute(node, Some(W), "val"))
        .and_then(on_off::read)
}

fn math_settings(
    doc: &Document,
    root: NodeId,
) -> (
    crate::props::SmallFractions,
    crate::props::MathDisplaySettings,
) {
    let Some(pr) = doc.child(root, M, "mathPr") else {
        return (
            crate::props::SmallFractions::Off,
            crate::props::MathDisplaySettings::default(),
        );
    };
    let small_frac = if doc
        .child(pr, M, "smallFrac")
        .is_some_and(|node| on_off::element(doc, node, M))
    {
        crate::props::SmallFractions::On
    } else {
        crate::props::SmallFractions::Off
    };
    let disp_def = doc
        .child(pr, M, "dispDef")
        .is_none_or(|node| on_off::element(doc, node, M));
    let def_jc = doc
        .child(pr, M, "defJc")
        .and_then(|node| doc.attribute(node, Some(M), "val"))
        .map_or(
            crate::props::DisplayLineAlign::CenterGroup,
            |val| match val {
                "left" => crate::props::DisplayLineAlign::Left,
                "right" => crate::props::DisplayLineAlign::Right,
                "center" => crate::props::DisplayLineAlign::Center,
                _ => crate::props::DisplayLineAlign::CenterGroup,
            },
        );
    let margin = |name: &str| {
        doc.child(pr, M, name)
            .and_then(|node| doc.attribute(node, Some(M), "val"))
            .and_then(crate::lengths::twips)
            .unwrap_or(Length::ZERO)
            .max(Length::ZERO)
    };
    (
        small_frac,
        crate::props::MathDisplaySettings {
            disp_def,
            def_jc,
            left_margin: margin("lMargin"),
            right_margin: margin("rMargin"),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{Settings, Styles, TemplateStyles, Theme};
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::ns::{A, M, W};
    use crate::numbering::Format;
    use crate::params;
    use crate::props::{Alignment, EastAsianScript, FontRef, LineSpacing, ParaProps};
    use crate::quirks::TemplateTheme;
    use crate::reader::PartReader;
    use crate::table::{Region, VerticalAlign};
    use f_office_drawingml::color::SchemeSlot;
    use f_office_fonts::FamilyName;
    use f_office_paint::Rgb;
    use f_office_units::Length;
    use f_office_xml::{Document, Limits};

    const STYLES: &str = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault>
      <w:pPrDefault><w:pPr><w:spacing w:after="160"/></w:pPr></w:pPrDefault></w:docDefaults>
      <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:pPr><w:jc w:val="left"/></w:pPr></w:style>
      <w:style w:type="paragraph" w:styleId="Title"><w:basedOn w:val="Normal"/><w:pPr><w:jc w:val="center"/></w:pPr><w:rPr><w:sz w:val="56"/></w:rPr></w:style>
      <w:style w:type="paragraph" w:styleId="Loop"><w:basedOn w:val="Loop"/></w:style>
      <w:style w:type="character" w:styleId="Strong"><w:rPr><w:b/></w:rPr></w:style>
    </w:styles>"#;

    fn parse(xml: &str) -> Document {
        Document::parse(xml.as_bytes(), &Limits::default()).unwrap()
    }

    #[test]
    fn reads_text_outside_the_kind_of_a_style_as_a_paragraph_style() {
        let default_style = |kind: &str| {
            let doc = parse(&format!(
                r#"<w:styles xmlns:w="{W}"><w:style w:type="{kind}" w:default="1" w:styleId="S"/></w:styles>"#
            ));
            let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
            styles.default_paragraph_style().map(str::to_owned)
        };
        let read = ["paragraph", "Paragraph", "", "list", "table"].map(default_style);
        let s = Some("S".to_owned());
        assert_eq!(read, [s.clone(), s.clone(), s.clone(), s, None]);
    }

    #[test]
    fn falls_back_to_normal_paragraph_style_when_no_style_marks_default() {
        let default_of = |inner: &str| {
            let doc = parse(&format!(r#"<w:styles xmlns:w="{W}">{inner}</w:styles>"#));
            let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
            styles.default_paragraph_style().map(str::to_owned)
        };
        // Matches by w:name="Normal" (case-insensitively), even with w:default="0" or a non-"Normal" styleId.
        assert_eq!(
            default_of(
                r#"<w:style w:type="paragraph" w:styleId="MyNorm"><w:name w:val="Normal"/></w:style>"#
            ),
            Some("MyNorm".to_owned())
        );
        assert_eq!(
            default_of(
                r#"<w:style w:type="paragraph" w:default="0" w:styleId="n"><w:name w:val="normal"/></w:style>"#
            ),
            Some("n".to_owned())
        );
        // styleId="Normal" without w:name="Normal" does not match.
        assert_eq!(
            default_of(
                r#"<w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Other"/></w:style>"#
            ),
            None
        );
        // Explicit w:default="1" wins over Normal.
        assert_eq!(
            default_of(
                r#"<w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:default="1" w:styleId="Custom"/>"#
            ),
            Some("Custom".to_owned())
        );
    }

    #[test]
    fn finds_a_style_by_its_name_by_its_name_and_aliases_and_by_its_id() {
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="H2"><w:name w:val="Head Two"/><w:aliases w:val="h2,Second"/></w:style></w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let found = ["head two", "HEAD TWO,h2,second", "H2", "h2", "Head Two,h2"]
            .map(|name| styles.id_of(name).to_owned());
        // An alias alone, or only some of the aliases, names no style.
        assert_eq!(found, ["H2", "H2", "H2", "h2", "Head Two,h2"]);
    }

    #[test]
    fn cascades_paragraph_styles() {
        let doc = parse(STYLES);
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let (para, run) = styles.paragraph(Some("Title"), None);
        assert_eq!(para.alignment, Some(Alignment::Center));
        assert_eq!(para.after, Length::from_twips(160));
        assert_eq!(run.size, Some(56));
    }

    #[test]
    fn puts_a_list_level_right_below_the_style_that_names_the_list() {
        // `Base` sets the left indent, `List` names a list and sets the hanging indent, and
        // `Item` is based on `List`.
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:pPrDefault/></w:docDefaults>
            <w:style w:type="paragraph" w:styleId="Base"><w:pPr><w:ind w:left="100"/></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="List"><w:basedOn w:val="Base"/><w:pPr><w:numPr><w:numId w:val="3"/></w:numPr><w:ind w:hanging="50"/></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="Item"><w:basedOn w:val="List"/><w:pPr><w:spacing w:after="20"/></w:pPr></w:style>
            </w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let twips = |t: i64| Length::from_twips(t);
        let level = crate::props::ParaProps {
            indent_left: twips(720),
            indent_first: twips(-360),
            after: twips(40),
            ..crate::props::ParaProps::default()
        };
        let props = styles.paragraph_with_level(Some("Item"), None, &level);
        // The level wins over `Base`, and `List` and `Item` win over the level.
        assert_eq!(
            (props.indent_left, props.indent_first, props.after),
            (twips(720), twips(-50), twips(20))
        );
        // Without a style that names a list, the level comes after all styles.
        let props = styles.paragraph_with_level(Some("Base"), None, &level);
        assert_eq!(
            (props.indent_left, props.indent_first),
            (twips(720), twips(-360))
        );
    }

    #[test]
    fn spaces_paragraphs_like_word_without_default_paragraph_properties() {
        let read = |defaults: &str| {
            let doc = parse(&format!(
                r#"<w:styles xmlns:w="{W}"><w:docDefaults>{defaults}</w:docDefaults></w:styles>"#
            ));
            let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
            let (para, _) = styles.paragraph(None, None);
            (para.after, para.line)
        };
        let word = (Length::from_twips(160), Some(LineSpacing::Auto(278)));
        assert_eq!(read(""), word);
        // A default that is present, even without spacing, keeps the defaults of ECMA-376.
        assert_eq!(read("<w:pPrDefault><w:pPr/></w:pPrDefault>"), (None, None));
    }

    #[test]
    fn kerns_and_joins_ligatures_like_word_without_default_run_properties() {
        let read = |styles: &str| {
            let doc = parse(&format!(r#"<w:styles xmlns:w="{W}">{styles}</w:styles>"#));
            let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
            let (_, run) = styles.paragraph(None, None);
            (run.kern, run.ligatures)
        };
        assert_eq!(read(""), (Some(2), Some(true)));
        assert_eq!(read("<w:docDefaults/>"), (Some(2), Some(true)));
        // A default that is present, even without these properties, keeps them off, and a
        // style can turn them off.
        let present = "<w:docDefaults><w:rPrDefault><w:rPr/></w:rPrDefault></w:docDefaults>";
        assert_eq!(read(present), (None, None));
        let normal = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:kern w:val="0"/></w:rPr></w:style>"#;
        assert_eq!(read(normal), (Some(0), Some(true)));
    }

    #[test]
    fn takes_the_template_font_and_size_without_default_run_properties() {
        let template = (Some(FontRef::MinorLatin), Some(params::TEMPLATE_FONT_SIZE));
        let read = |styles: &str| {
            let doc = parse(&format!(r#"<w:styles xmlns:w="{W}">{styles}</w:styles>"#));
            let (_, run) =
                Styles::read(&mut PartReader::new(&doc), doc.root().unwrap()).paragraph(None, None);
            (run.font_ascii, run.size)
        };
        assert_eq!(read(""), template);
        assert_eq!(
            read("<w:docDefaults><w:pPrDefault/></w:docDefaults>"),
            template
        );
        // Default run properties that name no font or size keep the defaults of ECMA-376.
        let present = "<w:docDefaults><w:rPrDefault><w:rPr/></w:rPrDefault></w:docDefaults>";
        assert_eq!(read(present), (None, None));
        let (para, run) = Styles::without_part().paragraph(None, None);
        assert_eq!((run.font_hansi, run.size), template);
        assert_eq!(para.after, Length::from_twips(params::DEFAULT_SPACE_AFTER));
    }

    /// The theme of a document without a theme part on a target whose template has `theme`.
    fn of_template(theme: TemplateTheme) -> Theme {
        Theme::of_template(theme.minor(), theme.major(), theme.colors())
    }

    /// The hyperlink color of `theme`'s color scheme.
    fn hyperlink(theme: &Theme) -> Option<Rgb> {
        theme.shapes.colors.get(SchemeSlot::Hyperlink)
    }

    #[test]
    fn gives_a_document_without_a_theme_part_the_office_2023_theme() {
        let theme = of_template(TemplateTheme::Office2023);
        assert_eq!(theme.family(&FontRef::MinorLatin), Some("Aptos"));
        assert_eq!(theme.family(&FontRef::MajorLatin), Some("Aptos Display"));
        assert_eq!(theme.latin.minor, None);
        let color = Rgb {
            r: 0x46,
            g: 0x78,
            b: 0x86,
        };
        assert_eq!(hyperlink(&theme), Some(color));
    }

    #[test]
    fn gives_a_document_without_a_theme_part_the_office_2013_theme() {
        let theme = of_template(TemplateTheme::Office2013);
        assert_eq!(theme.family(&FontRef::MinorLatin), Some("Calibri"));
        assert_eq!(theme.family(&FontRef::MajorLatin), Some("Calibri Light"));
        let color = Rgb {
            r: 0x05,
            g: 0x63,
            b: 0xC1,
        };
        assert_eq!(hyperlink(&theme), Some(color));
    }

    #[test]
    fn gives_a_theme_without_a_template_no_fonts_and_no_colors() {
        assert_eq!(Theme::default().family(&FontRef::MinorLatin), None);
        assert_eq!(hyperlink(&Theme::default()), None);
    }

    #[test]
    fn a_missing_style_gets_the_defaults() {
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:docDefaults/><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:pPr><w:spacing w:after="0"/></w:pPr></w:style></w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let (para, _) = styles.paragraph(Some("Heading1"), None);
        assert_eq!(
            (para.after, para.line, para.style),
            (
                Length::from_twips(160),
                Some(LineSpacing::Auto(278)),
                Some("Heading1".to_owned())
            )
        );
        assert_eq!(styles.paragraph(None, None).0.after, Length::from_twips(0));
    }

    #[test]
    fn gives_each_cell_the_regions_that_the_layout_counts_for_a_table_built_without_a_grid() {
        // A row counts its own cells for the style's regions, as the layout does: the last cell
        // of each row is in the last column, however long the other rows are.
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:style w:type="table" w:styleId="Last"><w:tblPr><w:tblLook w:lastColumn="1" w:noVBand="1" w:noHBand="1"/></w:tblPr><w:tblStylePr w:type="lastCol"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="4472C4"/></w:tcPr></w:tblStylePr></w:style></w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let style = styles.table(Some("Last"));
        let row = |cells: usize| crate::table::Row {
            cells: vec![crate::table::Cell::default(); cells],
            ..crate::table::Row::default()
        };
        let table = crate::table::Table {
            rows: vec![row(2), row(3)],
            ..crate::table::Table::default()
        };
        let shaded: Vec<(usize, usize, bool)> = (style.cell_styles(&table).into_iter())
            .map(|(row, cell, _, style)| (row, cell, style.shading.is_some()))
            .collect();
        assert_eq!(
            shaded,
            [
                (0, 0, false),
                (0, 1, true),
                (1, 0, false),
                (1, 1, false),
                (1, 2, true)
            ]
        );
    }

    #[test]
    fn counts_the_cells_of_a_row_and_not_its_grid_columns_for_the_column_bands() {
        // The rows and the bands that Word 16 showed, with the first and the last column
        // formatted: a cell of two columns, a row that starts and one that ends inside the
        // grid, and a row of one cell, which looks like the first column.
        let part = |kind: &str, fill: &str| {
            format!(
                r#"<w:tblStylePr w:type="{kind}"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="{fill}"/></w:tcPr></w:tblStylePr>"#
            )
        };
        let parts = [
            part("band1Vert", "000001"),
            part("band2Vert", "000002"),
            part("firstCol", "000003"),
            part("lastCol", "000004"),
        ]
        .concat();
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:style w:type="table" w:styleId="Bands"><w:tblPr><w:tblStyleColBandSize w:val="1"/><w:tblLook w:firstColumn="1" w:lastColumn="1" w:noVBand="0" w:noHBand="1"/></w:tblPr>{parts}</w:style></w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let style = styles.table(Some("Bands"));
        let row = |before: usize, spans: &[usize]| crate::table::Row {
            grid_before: before,
            cells: spans
                .iter()
                .map(|&span| crate::table::Cell {
                    span: std::num::NonZeroUsize::new(span).unwrap(),
                    ..crate::table::Cell::default()
                })
                .collect(),
            ..crate::table::Row::default()
        };
        let table = crate::table::Table {
            grid: vec![Length::from_twips(1000).unwrap(); 6],
            rows: vec![
                row(0, &[1; 6]),
                row(0, &[1, 2, 1, 1, 1]),
                row(1, &[1; 5]),
                row(0, &[1; 4]),
                row(0, &[6]),
            ],
            ..crate::table::Table::default()
        };
        let mut found = vec![String::new(); table.rows.len()];
        for (row, _, _, style) in style.cell_styles(&table) {
            let fill = format!("{:?}", style.shading);
            let part = (1..=4).find(|part| fill.contains(&format!("0, 0, {part}")));
            found[row] += &part.map_or("-".to_owned(), |part| part.to_string());
        }
        assert_eq!(found, ["312124", "31214", "31214", "3124", "3"]);
    }

    #[test]
    fn a_table_style_wins_over_a_template_value_that_the_defaults_give() {
        let size_in_table = |default_size: u32| {
            let doc = parse(&format!(
                r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="{default_size}"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="table" w:styleId="Grid"><w:rPr><w:sz w:val="18"/></w:rPr></w:style></w:styles>"#
            ));
            let mut styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
            styles.take_template();
            let table = styles.table(Some("Grid"));
            let (para, run) = styles.paragraph(None, Some(&table));
            (run.size, para.line)
        };
        assert_eq!(size_in_table(24), (Some(18), Some(LineSpacing::Auto(278))));
        assert_eq!(size_in_table(20), (Some(24), Some(LineSpacing::Auto(278))));
    }

    #[test]
    fn gives_a_paragraph_its_own_properties_over_its_style_and_its_table_style() {
        // Each level of the cascade sets one value that the level above it sets again: the
        // table style the defaults' space after, the paragraph style the table style's
        // alignment, and the paragraph its style's left indent. So a level that is missing, or
        // that comes in another order, gives another tuple. The helper takes no list level and
        // the styles hold no numbering, so its signature keeps it from a list level.
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:pPrDefault><w:pPr><w:spacing w:after="160"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"/><w:style w:type="paragraph" w:styleId="Kept"><w:pPr><w:keepNext/><w:jc w:val="both"/><w:ind w:left="720"/></w:pPr></w:style><w:style w:type="table" w:styleId="Grid"><w:pPr><w:spacing w:after="0"/><w:jc w:val="center"/></w:pPr></w:style></w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let grid = styles.table(Some("Grid"));
        let own = ParaProps {
            style: Some("Kept".to_owned()),
            indent_left: Length::from_twips(360),
            ..ParaProps::default()
        };
        // (table style, space after): the table style's space after wins over the defaults'.
        let cases = [
            (None, Length::from_twips(160)),
            (Some(&grid), Some(Length::ZERO)),
        ];
        for (table, after) in cases {
            let props = styles.paragraph_properties_without_list_level(&own, table);
            let read = (
                props.flags().keep_next,
                props.style.as_deref(),
                props.alignment,
                props.indent_left,
                props.after,
            );
            let (both, left) = (Some(Alignment::Both), Length::from_twips(360));
            assert_eq!(read, (true, Some("Kept"), both, left, after), "{table:?}");
        }
    }

    #[test]
    fn gives_a_reference_to_no_paragraph_style_the_default_paragraph_style() {
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:sz w:val="28"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Other"><w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="character" w:styleId="BigChar"><w:rPr><w:sz w:val="40"/></w:rPr></w:style><w:style w:type="table" w:styleId="BigTable"><w:rPr><w:sz w:val="36"/></w:rPr></w:style></w:styles>"#
        ));
        let mut styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let sizes = |styles: &Styles| {
            ["Other", "BigChar", "BigTable", "Absent"]
                .map(|id| styles.paragraph(Some(id), None).1.size)
        };
        // Each ID takes the chain of what it names; an undefined one only the defaults.
        assert_eq!(sizes(&styles), [Some(32), Some(40), Some(36), Some(20)]);
        styles.refer_only_paragraph_styles();
        // A character style, a table style and an undefined ID give the default paragraph
        // style's 14 pt; a paragraph style keeps its own.
        assert_eq!(sizes(&styles), [Some(32), Some(28), Some(28), Some(28)]);
        let level = ParaProps::default();
        let props = styles.paragraph_with_level(Some("BigChar"), None, &level);
        assert_eq!(props.style.as_deref(), Some("Normal"));
    }

    #[test]
    fn gives_a_run_reference_to_no_character_style_nothing() {
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:sz w:val="28"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Head"><w:basedOn w:val="Normal"/><w:link w:val="HeadChar"/><w:rPr><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="character" w:styleId="HeadChar"><w:link w:val="Head"/><w:rPr><w:sz w:val="40"/></w:rPr></w:style><w:style w:type="table" w:styleId="BigTable"><w:rPr><w:sz w:val="36"/></w:rPr></w:style><w:style w:type="numbering" w:styleId="SmallList"><w:rPr><w:sz w:val="24"/></w:rPr></w:style></w:styles>"#
        ));
        let mut styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let sizes = |styles: &Styles| {
            ["HeadChar", "Head", "BigTable", "SmallList", "Absent"].map(|id| {
                let (_, mut run) = styles.paragraph(None, None);
                styles.apply_character(&mut run, id);
                run.size
            })
        };
        // Each ID adds the run properties of the chain of what it names; an undefined one adds
        // nothing.
        assert_eq!(
            sizes(&styles),
            [Some(40), Some(32), Some(36), Some(24), Some(28)]
        );
        styles.refer_runs_only_to_character_styles();
        // A paragraph style, linked or not, a table style, a numbering style and an undefined
        // ID add nothing to the paragraph's 14 pt; a character style keeps its own.
        assert_eq!(
            sizes(&styles),
            [Some(40), Some(28), Some(28), Some(28), Some(28)]
        );
    }

    #[test]
    fn takes_the_default_style_of_the_template_and_keeps_the_defaults() {
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="0" w:line="240"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:pPr><w:spacing w:after="240"/><w:jc w:val="center"/></w:pPr><w:rPr><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Own"><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:after="60"/></w:pPr><w:rPr><w:sz w:val="40"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Free"/></w:styles>"#
        ));
        let mut styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        styles.take_template();
        let (free, free_run) = styles.paragraph(Some("Free"), None);
        assert_eq!(
            (free.after, free.line, free_run.size),
            (
                Length::from_twips(0),
                Some(LineSpacing::Auto(240)),
                Some(20)
            )
        );
        let (normal, normal_run) = styles.paragraph(None, None);
        assert_eq!(
            (normal.after, normal.line, normal.alignment),
            (Length::from_twips(160), Some(LineSpacing::Auto(278)), None)
        );
        assert_eq!(normal_run.size, Some(24));
        let (own, own_run) = styles.paragraph(Some("Own"), None);
        assert_eq!(
            (own.after, own.line, own_run.size),
            (
                Length::from_twips(60),
                Some(LineSpacing::Auto(278)),
                Some(40)
            )
        );
    }

    #[test]
    fn reads_whether_the_settings_link_the_styles_to_the_template() {
        let read = |inner: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}">{inner}</w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).template_styles
        };
        assert_eq!(read("<w:linkStyles/>"), TemplateStyles::Linked);
        assert_eq!(read(r#"<w:linkStyles w:val="0"/>"#), TemplateStyles::Kept);
        assert_eq!(read(""), TemplateStyles::Kept);
        assert_eq!(
            read("<w:attachedTemplate/><w:linkStyles/>"),
            TemplateStyles::Kept
        );
    }

    #[test]
    fn uses_the_default_style_and_stops_cycles() {
        let doc = parse(STYLES);
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let (normal, normal_run) = styles.paragraph(None, None);
        assert_eq!(normal.style.as_deref(), Some("Normal"));
        assert_eq!(normal.alignment, Some(Alignment::Start));
        assert_eq!(normal_run.size, Some(22));
        assert_eq!(styles.character("Strong").bold, Some(true));
        assert_eq!(styles.paragraph(Some("Loop"), None).1.size, Some(22));
    }

    const TABLE_STYLES: &str = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault>
      <w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259"/></w:pPr></w:pPrDefault></w:docDefaults>
      <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:pPr><w:spacing w:line="288"/></w:pPr></w:style>
      <w:style w:type="table" w:default="1" w:styleId="Plain"><w:tblPr><w:tblCellMar><w:left w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr>
        <w:tblStylePr w:type="firstRow"><w:rPr><w:i/></w:rPr></w:tblStylePr></w:style>
      <w:style w:type="table" w:styleId="Grid"><w:basedOn w:val="Plain"/><w:pPr><w:spacing w:after="0" w:line="240"/></w:pPr><w:rPr><w:sz w:val="20"/></w:rPr>
        <w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4"/></w:tblBorders></w:tblPr>
        <w:tblStylePr w:type="firstRow"><w:pPr><w:jc w:val="center"/></w:pPr><w:rPr><w:b/></w:rPr><w:tcPr><w:tcBorders><w:bottom w:val="single" w:sz="12"/></w:tcBorders></w:tcPr></w:tblStylePr>
        <w:tblStylePr w:type="lastRow"><w:rPr><w:b/></w:rPr></w:tblStylePr>
        <w:tblStylePr w:type="unknown"><w:rPr><w:b/></w:rPr></w:tblStylePr><w:tblStylePr/></w:style>
    </w:styles>"#;

    #[test]
    fn cascades_table_styles() {
        let doc = parse(TABLE_STYLES);
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let grid = styles.table(Some("Grid"));
        assert_eq!(grid.table.margins.left, Length::from_twips(108));
        assert!(grid.table.borders.top.is_some());
        assert_eq!(grid.run.size, Some(20));
        let fallback = styles.table(Some("Missing"));
        assert_eq!(fallback, styles.table(None));
        assert_eq!(fallback.table.margins.left, Length::from_twips(108));
        assert_eq!(fallback.table.borders.top, None);
    }

    #[test]
    fn builtin_normal_table_enforces_108_twip_side_margins_and_zero_indent() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="table" w:default="1" w:styleId="BareBuiltIn"><w:name w:val="Normal Table"/></w:style>
          <w:style w:type="table" w:styleId="OverriddenBuiltIn"><w:name w:val="Table Normal"/><w:pPr><w:ind w:leftChars="-1"/></w:pPr><w:tblPr><w:tblCellMar><w:left w:w="200" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>
          <w:style w:type="table" w:customStyle="1" w:styleId="CustomSameName"><w:name w:val="Table Normal"/><w:pPr><w:ind w:leftChars="200"/></w:pPr><w:tblPr><w:tblCellMar><w:left w:w="200" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>
          <w:style w:type="table" w:customStyle="1" w:styleId="CustomBare"><w:name w:val="Normal Table"/></w:style>
          <w:style w:type="table" w:styleId="TableNormal"><w:name w:val="Completely Other"/></w:style>
        </w:styles>"#;
        let doc = parse(xml);
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let side = Length::from_twips(108);
        let check = |id, expected| {
            let tbl = styles.table(id).table;
            assert_eq!((tbl.margins.left, tbl.margins.right, tbl.indent), expected);
        };
        check(None, (side, side, Some(Length::ZERO)));
        check(Some("BareBuiltIn"), (side, side, Some(Length::ZERO)));
        check(Some("OverriddenBuiltIn"), (side, side, Some(Length::ZERO)));
        check(
            Some("CustomSameName"),
            (Length::from_twips(200), None, None),
        );
        check(Some("CustomBare"), (None, None, None));
        check(Some("TableNormal"), (None, None, None));
        assert_eq!(
            styles.table(Some("OverriddenBuiltIn")).para,
            ParaProps::default()
        );
        assert_eq!(
            styles.table(Some("CustomSameName")).para.char_indents.left,
            Some(200)
        );
    }

    /// For each cell of a table of `rows` rows and three columns in the table style `D` of
    /// `styles`, one text for a row: `f` of the cell's style.
    fn region_map(
        styles: &str,
        look: &str,
        mode: CompatibilityMode,
        f: impl Fn(&super::TableStyle) -> char,
    ) -> Vec<String> {
        let doc = parse(&format!(r#"<w:styles xmlns:w="{W}">{styles}</w:styles>"#));
        let mut styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        styles.follow_mode(ModeRules::of(mode), super::TableStyleOverride::Unset);
        let doc = parse(&format!(
            r#"<w:tbl xmlns:w="{W}"><w:tblPr><w:tblLook {look}/></w:tblPr>{}</w:tbl>"#,
            format!("<w:tr>{}</w:tr>", "<w:tc><w:p/></w:tc>".repeat(3)).repeat(4)
        ));
        let table = crate::table::Table::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let mut rows = vec![String::new(); 4];
        for (row, _, _, style) in styles.table(Some("D")).cell_styles(&table) {
            rows[row].push(f(&style));
        }
        rows
    }

    fn fill(style: &super::TableStyle) -> char {
        match style.shading {
            Some(crate::props::Color::Rgb([0xAA, ..])) => 'a',
            Some(crate::props::Color::Rgb([0xBB, ..])) => 'b',
            Some(_) => '?',
            None => '.',
        }
    }

    const ALL_BANDS: &str = r#"w:firstRow="1" w:lastRow="1" w:firstColumn="1" w:lastColumn="1" w:noHBand="0" w:noVBand="0""#;

    fn band_style(sizes: &str, more: &str) -> String {
        let band = |kind: &str, fill: &str| {
            format!(
                r#"<w:tblStylePr w:type="{kind}"><w:tcPr><w:shd w:val="clear" w:fill="{fill}"/></w:tcPr></w:tblStylePr>"#
            )
        };
        format!(
            r#"<w:style w:type="table" w:styleId="D"><w:tblPr>{sizes}</w:tblPr>{}{}{more}</w:style>"#,
            band("band1Vert", "AA0000"),
            band("band1Horz", "BB0000"),
        )
    }

    #[test]
    fn puts_column_bands_over_row_bands() {
        let sizes = r#"<w:tblStyleRowBandSize w:val="1"/><w:tblStyleColBandSize w:val="1"/>"#;
        let map = region_map(
            &band_style(sizes, ""),
            ALL_BANDS,
            CompatibilityMode::Mode15,
            fill,
        );
        assert_eq!(map, ["aba", "a.a", "aba", "a.a"]);
    }

    #[test]
    fn starts_the_bands_at_a_first_row_without_formatting() {
        let size = r#"<w:tblStyleRowBandSize w:val="1"/>"#;
        let map = |more: &str| {
            region_map(
                &band_style(size, more),
                ALL_BANDS,
                CompatibilityMode::Mode15,
                fill,
            )
        };
        assert_eq!(map(""), ["bbb", "...", "bbb", "..."]);
        // An empty region formats nothing.
        let empty = r#"<w:tblStylePr w:type="firstRow"><w:tblPr/></w:tblStylePr>"#;
        assert_eq!(map(empty), ["bbb", "...", "bbb", "..."]);
        let bold = r#"<w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr></w:tblStylePr>"#;
        assert_eq!(map(bold), ["...", "bbb", "...", "bbb"]);
    }

    #[test]
    fn shows_no_bands_without_a_band_size() {
        let map =
            |styles: &str| region_map(styles, ALL_BANDS, CompatibilityMode::Mode15, fill).concat();
        assert_eq!(map(&band_style("", "")), "............");
        // A size of 0 turns off the bands of the base.
        let base = band_style(r#"<w:tblStyleRowBandSize w:val="1"/>"#, "")
            .replace(r#"w:styleId="D""#, r#"w:styleId="B""#);
        let derived = |size: u32| {
            format!(
                r#"{base}<w:style w:type="table" w:styleId="D"><w:basedOn w:val="B"/><w:tblPr><w:tblStyleRowBandSize w:val="{size}"/></w:tblPr></w:style>"#
            )
        };
        assert_eq!(map(&derived(0)), "............");
        assert_eq!(map(&derived(3)), "bbbbbbbbb...");
    }

    #[test]
    fn takes_the_groups_of_a_derived_region_as_a_whole() {
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}">
              <w:style w:type="table" w:styleId="B"><w:tblStylePr w:type="firstRow"><w:pPr><w:spacing w:before="240"/><w:jc w:val="center"/></w:pPr><w:rPr><w:b/></w:rPr><w:tcPr><w:vAlign w:val="center"/></w:tcPr></w:tblStylePr></w:style>
              <w:style w:type="table" w:styleId="D"><w:basedOn w:val="B"/><w:tblStylePr w:type="firstRow"><w:pPr><w:spacing w:before="120"/></w:pPr></w:tblStylePr></w:style>
            </w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let style = styles.table(Some("D"));
        let first = style.region(Region::FirstRow).unwrap();
        assert_eq!(first.para.before, Length::from_twips(120));
        assert_eq!(first.para.alignment, None);
        assert_eq!(first.run.bold, Some(true));
        assert_eq!(first.align, Some(VerticalAlign::Center));
    }

    #[test]
    fn whole_table_vertical_alignment_wins_from_mode_15() {
        let styles = r#"<w:style w:type="table" w:styleId="D"><w:tcPr><w:vAlign w:val="bottom"/></w:tcPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:vAlign w:val="center"/></w:tcPr></w:tblStylePr></w:style>"#;
        let map = |mode| {
            region_map(styles, ALL_BANDS, mode, |style| match style.align {
                Some(VerticalAlign::Bottom) => 'b',
                Some(VerticalAlign::Center) => 'c',
                _ => '.',
            })
        };
        assert_eq!(map(CompatibilityMode::Mode15), ["bbb"; 4]);
        assert_eq!(map(CompatibilityMode::Mode14), ["ccc", "bbb", "bbb", "bbb"]);
    }

    #[test]
    fn default_style_yields_its_own_defaults_to_a_table_style() {
        use super::TableStyleOverride::{Off, On, Unset};
        let result = |size: i64, align: &str, mode, setting| {
            let doc = parse(&format!(
                r#"<w:styles xmlns:w="{W}">
                  <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:pPr><w:jc w:val="{align}"/></w:pPr><w:rPr><w:sz w:val="{size}"/></w:rPr></w:style>
                  <w:style w:type="table" w:styleId="D"><w:pPr><w:jc w:val="right"/></w:pPr><w:rPr><w:sz w:val="18"/></w:rPr></w:style>
                  <w:style w:type="table" w:styleId="Bare"/>
                </w:styles>"#
            ));
            let mut styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
            styles.follow_mode(ModeRules::of(mode), setting);
            // A table style without a size or an alignment leaves the default style's.
            let (para, run) = styles.paragraph(None, Some(&styles.table(Some("Bare"))));
            assert_eq!(run.size, Some(size));
            assert!(para.alignment.is_some());
            let (para, run) = styles.paragraph(None, Some(&styles.table(Some("D"))));
            (run.size.unwrap(), para.alignment.unwrap())
        };
        let (old, new) = (CompatibilityMode::Below14, CompatibilityMode::Mode15);
        let table = (18, Alignment::End);
        assert_eq!(result(24, "left", old, Unset), table);
        assert_eq!(result(24, "left", CompatibilityMode::Mode14, Unset), table);
        assert_eq!(result(24, "left", new, Off), table);
        // The default style keeps every other value, and all of them in the newer mode.
        assert_eq!(result(22, "center", old, Unset), (22, Alignment::Center));
        assert_eq!(result(24, "left", new, Unset), (24, Alignment::Start));
        assert_eq!(result(24, "left", old, On), (24, Alignment::Start));
    }

    #[test]
    fn merges_the_regions_of_a_table_style_chain() {
        let doc = parse(TABLE_STYLES);
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let grid = styles.table(Some("Grid"));
        assert_eq!(grid.regions.len(), 2);
        let first = grid.region(Region::FirstRow).unwrap();
        // Word 16 takes the region's `w:rPr` of the derived style as a whole, so the base's italic
        // is gone.
        assert_eq!((first.run.italic, first.run.bold), (None, Some(true)));
        assert_eq!(first.para.alignment, Some(Alignment::Center));
        assert!(first.borders.bottom.is_some());
        assert_eq!(grid.region(Region::LastRow).unwrap().run.bold, Some(true));
        assert_eq!(grid.region(Region::FirstCol), None);
    }

    #[test]
    fn reads_the_cell_alignment_of_a_table_style_and_its_regions() {
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}">
              <w:style w:type="table" w:styleId="Base"><w:tcPr><w:vAlign w:val="center"/></w:tcPr>
                <w:tblStylePr w:type="firstRow"><w:tcPr><w:vAlign w:val="bottom"/></w:tcPr></w:tblStylePr></w:style>
              <w:style w:type="table" w:styleId="Own"><w:basedOn w:val="Base"/></w:style>
              <w:style w:type="table" w:styleId="Odd"><w:tcPr><w:vAlign w:val="middle"/></w:tcPr></w:style>
            </w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let own = styles.table(Some("Own"));
        assert_eq!(own.align, Some(VerticalAlign::Center));
        assert_eq!(
            own.region(Region::FirstRow).unwrap().align,
            Some(VerticalAlign::Bottom)
        );
        // A value outside `ST_VerticalJc` counts as missing.
        assert_eq!(styles.table(Some("Odd")).align, None);
    }

    #[test]
    fn reads_the_cell_margins_of_a_table_style_and_its_regions() {
        let doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}">
              <w:style w:type="table" w:styleId="Base">
                <w:tcPr><w:tcMar><w:top w:w="200" w:type="dxa"/><w:bottom w:w="160" w:type="dxa"/></w:tcMar></w:tcPr>
                <w:tblStylePr w:type="firstRow"><w:tcPr><w:tcMar><w:top w:w="300" w:type="dxa"/><w:left w:w="240" w:type="dxa"/></w:tcMar></w:tcPr></w:tblStylePr>
              </w:style>
              <w:style w:type="table" w:styleId="Child">
                <w:basedOn w:val="Base"/>
                <w:tcPr><w:tcMar><w:top w:w="100" w:type="dxa"/></w:tcMar></w:tcPr>
              </w:style>
            </w:styles>"#
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let child = styles.table(Some("Child"));
        assert_eq!(child.cell_margins.top, Length::from_twips(100));
        assert_eq!(child.cell_margins.bottom, Length::from_twips(160));
        assert_eq!(child.cell_margins.left, None);
        let first = child.region(Region::FirstRow).unwrap();
        assert_eq!(first.margins.top, Length::from_twips(300));
        assert_eq!(first.margins.left, Length::from_twips(240));
        assert_eq!(first.margins.bottom, None);
    }

    #[test]
    fn reads_the_cell_shading_of_a_table_style_and_its_regions() {
        let doc = parse(&TABLE_STYLES.replace(
            r#"<w:tblStylePr w:type="lastRow">"#,
            r#"<w:tcPr><w:shd w:val="clear" w:fill="DDDDDD"/></w:tcPr><w:tblStylePr w:type="lastRow"><w:tcPr><w:shd w:val="clear" w:fill="002060"/></w:tcPr>"#,
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let grid = styles.table(Some("Grid"));
        assert_eq!(
            grid.shading,
            Some(crate::props::Color::Rgb([221, 221, 221]))
        );
        let last = grid.region(Region::LastRow).unwrap();
        assert_eq!(last.shading, Some(crate::props::Color::Rgb([0, 32, 96])));
        assert_eq!(grid.region(Region::FirstRow).unwrap().shading, None);
        assert_eq!(styles.table(Some("Plain")).shading, None);
    }

    #[test]
    fn puts_the_table_style_between_the_defaults_and_the_paragraph_style() {
        let doc = parse(TABLE_STYLES);
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let grid = styles.table(Some("Grid"));
        let (para, run) = styles.paragraph(None, Some(&grid));
        assert_eq!(para.after, Some(Length::ZERO));
        assert_eq!(para.line, Some(LineSpacing::Auto(288)));
        assert_eq!(run.size, Some(20));
        let (para, run) = styles.paragraph(None, None);
        assert_eq!(para.after, Length::from_twips(160));
        assert_eq!(run.size, Some(22));
    }

    #[test]
    fn reads_theme_fonts() {
        let xml = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Calibri Light"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
        );
        let doc = parse(&xml);
        let theme = Theme::read(&mut PartReader::new(&doc), doc.root().unwrap());
        assert_eq!(theme.family(&FontRef::MinorLatin), Some("Calibri"));
        assert_eq!(theme.family(&FontRef::MajorLatin), Some("Calibri Light"));
        assert_eq!(theme.family(&FontRef::Name("Arial".into())), Some("Arial"));
        assert_eq!(theme.family(&FontRef::MinorBidi), None);
    }

    #[test]
    fn picks_the_east_asian_font_of_the_theme_by_language() {
        let xml = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Calibri Light"/><a:ea typeface="Yu Gothic"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:font script="Jpan" typeface="Yu Mincho"/><a:font script="Hans" typeface="DengXian"/><a:font script="Hant" typeface="PMingLiU"/><a:font script="Hang" typeface="Malgun Gothic"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
        );
        let doc = parse(&xml);
        let theme = Theme::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let minor = |lang| theme.family_for(&FontRef::MinorEastAsia, EastAsianScript::of(lang));
        assert_eq!(minor("ja-JP"), Some("Yu Mincho"));
        assert_eq!(minor("zh-CN"), Some("DengXian"));
        assert_eq!(minor("zh-TW"), Some("PMingLiU"));
        assert_eq!(minor("ko-KR"), Some("Malgun Gothic"));
        assert_eq!(minor("en-US"), None);
        // A set `a:ea` typeface wins over the script fonts.
        assert_eq!(
            theme.family_for(&FontRef::MajorEastAsia, EastAsianScript::of("ja-JP")),
            Some("Yu Gothic")
        );
        assert_eq!(
            theme.family_for(&FontRef::MinorLatin, None),
            Some("Calibri")
        );
    }

    #[test]
    fn reads_the_complex_script_fonts_of_the_theme() {
        let xml = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Calibri Light"/><a:cs typeface="Tahoma"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:cs typeface=""/><a:font script="Hebr" typeface="David"/><a:font script="Arab" typeface="Arial"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
        );
        let doc = parse(&xml);
        let theme = Theme::read(&mut PartReader::new(&doc), doc.root().unwrap());
        assert_eq!(theme.family(&FontRef::MajorBidi), Some("Tahoma"));
        // Without a complex script typeface, the font of the Arabic script stands in.
        assert_eq!(theme.family(&FontRef::MinorBidi), Some("Arial"));
    }

    #[test]
    fn resolves_bidi_theme_fonts_by_settings_language_and_precedence() {
        use super::ThemeBidiScript;
        let xml = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Cambria"/><a:cs typeface="Comic Sans MS"/><a:font script="Deva" typeface="Impact"/><a:font script="Arab" typeface="Georgia"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:cs typeface="Trebuchet MS"/><a:font script="Deva" typeface="Mangal"/><a:font script="Hebr" typeface="Verdana"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
        );
        let doc = parse(&xml);
        let theme = Theme::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let cases = [
            (FontRef::MinorBidi, Some("hi-IN"), Some("Mangal")),
            (FontRef::MajorBidi, Some("hi-IN"), Some("Impact")),
            (FontRef::MinorBidi, Some("he-IL"), Some("Verdana")),
            (FontRef::MajorBidi, Some("ar-SA"), Some("Georgia")),
            (FontRef::MinorBidi, Some("ar-SA"), Some("Trebuchet MS")),
            (FontRef::MinorBidi, Some("th-TH"), Some("Trebuchet MS")),
            (FontRef::MinorBidi, Some("en-US"), Some("Calibri")),
            (FontRef::MajorBidi, Some("fr-FR"), Some("Cambria")),
            (FontRef::MinorBidi, Some("x-none"), None),
            (FontRef::MinorBidi, None, None),
        ];
        for (slot, lang, expected) in cases {
            assert_eq!(
                theme.bidi_family(&slot, lang.and_then(ThemeBidiScript::of)),
                expected,
                "{slot:?} {lang:?}"
            );
        }
    }

    #[test]
    fn falls_back_to_built_in_script_faces_when_bidi_theme_entries_are_empty() {
        use super::ThemeBidiScript;
        let empty_cs = format!(
            r#"<a:theme xmlns:a="{A}"><a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Cambria"/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:cs typeface=""/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
        );
        let doc = parse(&empty_cs);
        let theme = Theme::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let cases = [
            ("hi-IN", Some("Mangal")),
            ("ml-IN", Some("Kartika")),
            ("vi-VN", Some("Calibri")),
            ("ar-SA", None),
        ];
        for (lang, expected) in cases {
            assert_eq!(
                theme.bidi_family(&FontRef::MinorBidi, ThemeBidiScript::of(lang)),
                expected,
                "{lang}"
            );
        }
    }

    #[test]
    fn resolves_latin_theme_fonts_by_theme_font_lang_val_script() {
        use super::theme_latin_script;
        let xml = format!(
            concat!(
                r#"<a:theme xmlns:a="{}"><a:themeElements><a:fontScheme>"#,
                r#"<a:majorFont><a:latin typeface="Calibri Light"/>"#,
                r#"<a:font script="Viet" typeface="Times New Roman"/>"#,
                r#"<a:font script="Geor" typeface="Sylfaen"/>"#,
                r#"<a:font script="Armn" typeface="Arial"/>"#,
                r#"<a:font script="Hans" typeface="DengXian Light"/>"#,
                r#"<a:font script="Cyrl" typeface="Georgia"/>"#,
                r#"<a:font script="Grek" typeface="Georgia"/>"#,
                r#"</a:majorFont><a:minorFont><a:latin typeface="Calibri"/>"#,
                r#"<a:font script="Viet" typeface="Arial"/>"#,
                "</a:minorFont></a:fontScheme></a:themeElements></a:theme>",
            ),
            A,
        );
        let doc = parse(&xml);
        let theme = Theme::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let cases = [
            (FontRef::MajorLatin, Some("vi-VN"), Some("Times New Roman")),
            (FontRef::MinorLatin, Some("vi-VN"), Some("Arial")),
            (FontRef::MajorLatin, Some("ka-GE"), Some("Sylfaen")),
            (FontRef::MajorLatin, Some("hy-AM"), Some("Arial")),
            (FontRef::MajorLatin, Some("zh-CN"), Some("DengXian Light")),
            (FontRef::MajorLatin, Some("ru-RU"), Some("Georgia")),
            (FontRef::MajorLatin, Some("el-GR"), Some("Georgia")),
            (FontRef::MinorLatin, Some("ru-RU"), Some("Calibri")),
            (FontRef::MajorLatin, Some("en-US"), Some("Calibri Light")),
            (FontRef::MajorLatin, None, Some("Calibri Light")),
        ];
        for (slot, lang, expected) in cases {
            assert_eq!(
                theme.latin_family(&slot, lang.and_then(theme_latin_script)),
                expected,
                "{slot:?} {lang:?}"
            );
        }
        // Without a theme part, `latin_family` falls back to template defaults just like `family`.
        let no_theme = Theme {
            template: super::MinorMajor {
                minor: Some("Aptos"),
                major: Some("Aptos Display"),
            },
            ..Theme::default()
        };
        assert_eq!(
            no_theme.latin_family(&FontRef::MinorLatin, None),
            Some("Aptos")
        );
        assert_eq!(
            no_theme.latin_family(&FontRef::MajorLatin, theme_latin_script("vi-VN")),
            Some("Aptos Display")
        );
    }

    #[test]
    fn reads_alternate_font_names() {
        let doc = parse(&format!(
            r#"<w:fonts xmlns:w="{W}"><w:font w:name="ArialMT"><w:altName w:val="Arial, Helvetica"/></w:font><w:font w:name="Calibri"/></w:fonts>"#
        ));
        let table = super::FontTable::read(&doc, doc.root().unwrap());
        let alternate = |name: &str| {
            table
                .alternate(&FamilyName::new(name))
                .map(FamilyName::as_str)
        };
        assert_eq!(alternate("ArialMT"), Some("Arial"));
        assert_eq!(alternate("Calibri"), None);
        // Word finds the entry of a name in another case.
        assert_eq!(alternate("arialmt"), Some("Arial"));
        assert_eq!(alternate("ARIALMT"), Some("Arial"));
    }

    #[test]
    fn keeps_the_first_of_entries_that_name_one_family() {
        use super::EastAsianCharset;
        let doc = parse(&format!(
            r#"<w:fonts xmlns:w="{W}"><w:font w:name="Probe"><w:altName w:val="Courier New"/><w:charset w:val="80"/></w:font><w:font w:name="PROBE"><w:altName w:val="Arial"/><w:charset w:val="86"/></w:font><w:font w:name="Other"/><w:font w:name="other"><w:altName w:val="Arial"/><w:charset w:val="81"/></w:font></w:fonts>"#
        ));
        let table = super::FontTable::read(&doc, doc.root().unwrap());
        let probe = FamilyName::new("probe");
        assert_eq!(
            table.alternate(&probe).map(FamilyName::as_str),
            Some("Courier New")
        );
        assert_eq!(
            table.east_asian_charset(&probe),
            Some(EastAsianCharset::ShiftJis)
        );
        // The first entry of a family counts even when it gives neither field.
        let other = FamilyName::new("Other");
        assert_eq!(table.alternate(&other), None);
        assert_eq!(table.east_asian_charset(&other), None);
    }

    #[test]
    fn declares_east_asian_charset_distinguishes_east_asian_other_and_absent() {
        let doc = parse(&format!(
            concat!(
                r#"<w:fonts xmlns:w="{W}">"#,
                r#"<w:font w:name="Yu Mincho"><w:charset w:val="80"/></w:font>"#,
                r#"<w:font w:name="SimSun"><w:charset w:val="00"/></w:font>"#,
                r#"<w:font w:name="Cyrillic"><w:charset w:val="CC"/></w:font>"#,
                r#"<w:font w:name="Plain"/>"#,
                r#"</w:fonts>"#,
            ),
            W = W,
        ));
        let table = super::FontTable::read(&doc, doc.root().unwrap());
        assert_eq!(
            table.declares_east_asian_charset(&FamilyName::new("Yu Mincho")),
            Some(true)
        );
        assert_eq!(
            table.declares_east_asian_charset(&FamilyName::new("SimSun")),
            Some(false)
        );
        assert_eq!(
            table.declares_east_asian_charset(&FamilyName::new("Cyrillic")),
            Some(false)
        );
        assert_eq!(
            table.declares_east_asian_charset(&FamilyName::new("Plain")),
            None
        );
    }

    #[test]
    fn tracks_symbol_charset_from_the_last_font_table_entry() {
        use super::SymbolCharset;
        let doc = parse(&format!(
            concat!(
                r#"<w:fonts xmlns:w="{W}">"#,
                r#"<w:font w:name="OpenSymbol"><w:altName w:val="Arial Unicode MS"/><w:charset w:val="01"/></w:font>"#,
                r#"<w:font w:name="OpenSymbol"><w:altName w:val="Arial Unicode MS"/><w:charset w:val="02"/></w:font>"#,
                r#"<w:font w:name="Cleared"><w:charset w:val="02"/></w:font>"#,
                r#"<w:font w:name="Cleared"><w:charset w:val="01"/></w:font>"#,
                r#"<w:font w:name="AnsiCleared"><w:charset w:val="02"/></w:font>"#,
                r#"<w:font w:name="AnsiCleared"><w:charset w:val="00"/></w:font>"#,
                r#"<w:font w:name="Pictorial"><w:panose1 w:val="05000000000000000000"/><w:charset w:val="02"/></w:font>"#,
                r#"<w:font w:name="LatinPanose"><w:panose1 w:val="020F0502020204030204"/><w:charset w:val="02"/></w:font>"#,
                r#"</w:fonts>"#,
            ),
            W = W
        ));
        let table = super::FontTable::read(&doc, doc.root().unwrap());
        assert_eq!(
            table.symbol_charset(&FamilyName::new("OpenSymbol")),
            Some(SymbolCharset::Any)
        );
        assert_eq!(table.symbol_charset(&FamilyName::new("Cleared")), None);
        assert_eq!(table.symbol_charset(&FamilyName::new("AnsiCleared")), None);
        assert_eq!(
            table.symbol_charset(&FamilyName::new("Pictorial")),
            Some(SymbolCharset::Pictorial)
        );
        assert_eq!(table.symbol_charset(&FamilyName::new("LatinPanose")), None);
    }

    #[test]
    fn knows_the_east_asian_character_sets_of_the_entries() {
        use super::EastAsianCharset;
        let doc = parse(&format!(
            r#"<w:fonts xmlns:w="{W}"><w:font w:name="仿宋_GB2312"><w:charset w:val="86"/></w:font><w:font w:name="標楷體"><w:charset w:val="88"/></w:font><w:font w:name="MS Mincho"><w:charset w:val="80"/></w:font><w:font w:name="Batang"><w:charset w:val="81"/></w:font><w:font w:name="Calibri"><w:charset w:val="00"/></w:font><w:font w:name="Arial"/></w:fonts>"#
        ));
        let table = super::FontTable::read(&doc, doc.root().unwrap());
        let cases = [
            ("仿宋_GB2312", Some(EastAsianCharset::Gb2312)),
            ("標楷體", Some(EastAsianCharset::Big5)),
            ("MS Mincho", Some(EastAsianCharset::ShiftJis)),
            ("Batang", Some(EastAsianCharset::Hangul)),
            ("ms mincho", Some(EastAsianCharset::ShiftJis)),
            ("Calibri", None),
            ("Arial", None),
            ("Missing", None),
        ];
        for (name, set) in cases {
            assert_eq!(
                table.east_asian_charset(&FamilyName::new(name)),
                set,
                "{name}"
            );
        }
    }

    #[test]
    fn reads_the_default_tab_stop() {
        let doc = parse(&format!(
            r#"<w:settings xmlns:w="{W}"><w:defaultTabStop w:val="708"/></w:settings>"#
        ));
        let settings = Settings::read(&mut PartReader::new(&doc), doc.root().unwrap());
        assert_eq!(Some(settings.default_tab_stop), Length::from_twips(708));
        let doc = parse(&format!(r#"<w:settings xmlns:w="{W}"/>"#));
        assert_eq!(
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()),
            Settings::default()
        );
    }

    #[test]
    fn kerns_punctuation_with_east_asian_layout_unless_the_setting_turns_it_off() {
        let read = |inner: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}">{inner}</w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).punctuation_kerning
        };
        let layout = "<w:compat><w:useFELayout/></w:compat>";
        assert_eq!(read(layout), super::PunctuationKerning::On);
        assert_eq!(
            read(&format!("<w:noPunctuationKerning/>{layout}")),
            super::PunctuationKerning::Off
        );
        assert_eq!(
            read("<w:compat><w:balanceSingleByteDoubleByteWidth/></w:compat>"),
            super::PunctuationKerning::Off
        );
    }

    #[test]
    fn lets_cells_follow_the_line_grid_only_with_adjust_line_height_in_table() {
        let read = |inner: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}">{inner}</w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).cell_grid
        };
        assert_eq!(read(""), super::CellGrid::Own);
        assert_eq!(
            read("<w:compat><w:adjustLineHeightInTable/></w:compat>"),
            super::CellGrid::Follows
        );
        assert_eq!(
            read(r#"<w:compat><w:adjustLineHeightInTable w:val="0"/></w:compat>"#),
            super::CellGrid::Own
        );
    }

    #[test]
    fn compresses_punctuation_only_with_east_asian_layout() {
        let read = |inner: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}">{inner}</w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).punctuation
        };
        let control = r#"<w:characterSpacingControl w:val="compressPunctuation"/>"#;
        assert_eq!(
            read(&format!("{control}<w:compat><w:useFELayout/></w:compat>")),
            super::Punctuation::Compressed
        );
        assert_eq!(read(control), super::Punctuation::Kept);
        assert_eq!(
            read(
                r#"<w:characterSpacingControl w:val="doNotCompress"/><w:compat><w:useFELayout/></w:compat>"#
            ),
            super::Punctuation::Kept
        );
    }

    #[test]
    fn spreads_gaps_with_east_asian_layout_whatever_the_punctuation() {
        let read = |inner: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}">{inner}</w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).gap_spread
        };
        assert_eq!(
            read(
                r#"<w:characterSpacingControl w:val="doNotCompress"/><w:compat><w:useFELayout/></w:compat>"#
            ),
            super::GapSpread::Spread
        );
        assert_eq!(
            read(r#"<w:characterSpacingControl w:val="compressPunctuation"/>"#),
            super::GapSpread::Kept
        );
    }

    #[test]
    fn balances_byte_widths_only_with_its_own_option() {
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).full_width_spacing
        };
        let twice = super::FullWidthSpacing::Twice;
        assert_eq!(read("<w:balanceSingleByteDoubleByteWidth/>"), twice);
        assert_ne!(
            read(r#"<w:balanceSingleByteDoubleByteWidth w:val="0"/>"#),
            twice
        );
        assert_ne!(read("<w:useFELayout/><w:doNotExpandShiftReturn/>"), twice);
    }

    #[test]
    fn keeps_soft_break_lines_unjustified_only_with_its_own_option() {
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).soft_break_lines
        };
        let kept = super::SoftBreakLines::AsLastLine;
        assert_eq!(read("<w:doNotExpandShiftReturn/>"), kept);
        assert_ne!(read(r#"<w:doNotExpandShiftReturn w:val="0"/>"#), kept);
        assert_ne!(
            read("<w:useFELayout/><w:balanceSingleByteDoubleByteWidth/>"),
            kept
        );
    }

    #[test]
    fn reads_fixed_automatic_spacing_only_with_its_own_option() {
        use crate::props::HtmlAutoSpacing;
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).html_auto_spacing
        };
        assert_eq!(
            read("<w:doNotUseHTMLParagraphAutoSpacing/>"),
            HtmlAutoSpacing::Fixed
        );
        assert_eq!(
            read(r#"<w:doNotUseHTMLParagraphAutoSpacing w:val="0"/>"#),
            HtmlAutoSpacing::Html
        );
        assert_eq!(read("<w:doNotExpandShiftReturn/>"), HtmlAutoSpacing::Html);
    }

    #[test]
    fn balances_spaces_only_with_both_options() {
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).space_balance
        };
        let half = super::SpaceBalance::HalfEm;
        assert_eq!(
            read("<w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>"),
            half
        );
        assert_ne!(read("<w:balanceSingleByteDoubleByteWidth/>"), half);
        assert_ne!(read("<w:useFELayout/><w:doNotExpandShiftReturn/>"), half);
        assert_ne!(
            read(r#"<w:balanceSingleByteDoubleByteWidth/><w:useFELayout w:val="0"/>"#),
            half
        );
    }

    #[test]
    fn reads_the_open_type_features_setting() {
        // As Word 2010 writes it, and turned off.
        for (value, on) in [("1", true), ("0", false)] {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat><w:compatSetting w:name="compatibilityMode" w:val="14"/><w:compatSetting w:name="enableOpenTypeFeatures" w:val="{value}"/></w:compat></w:settings>"#
            ));
            let rules = Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).mode_rules;
            let expected = ModeRules::of(CompatibilityMode::Mode14).with_open_type_features(on);
            assert_eq!(rules, expected);
        }
    }

    #[test]
    fn reads_the_compatibility_mode() {
        let doc = parse(&format!(
            r#"<w:settings xmlns:w="{W}"><w:compat><w:compatSetting w:name="other" w:val="1"/><w:compatSetting w:name="compatibilityMode" w:val="14"/></w:compat></w:settings>"#
        ));
        let settings = Settings::read(&mut PartReader::new(&doc), doc.root().unwrap());
        assert_eq!(
            settings.mode_rules,
            ModeRules::of(CompatibilityMode::Mode14)
        );
        assert!(!settings.even_and_odd_headers);
        // Word also reads the setting outside `w:compat`.
        let outside = parse(&format!(
            r#"<w:settings xmlns:w="{W}"><w:compatSetting w:name="compatibilityMode" w:val="16"/></w:settings>"#
        ));
        let rules =
            Settings::read(&mut PartReader::new(&outside), outside.root().unwrap()).mode_rules;
        assert_eq!(rules, ModeRules::of(CompatibilityMode::Mode15));
        let doc = parse(&format!(
            r#"<w:settings xmlns:w="{W}"><w:evenAndOddHeaders/></w:settings>"#
        ));
        assert!(
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).even_and_odd_headers
        );
        assert_eq!(settings.notes.endnotes.format, Format::LowerRoman);
        let doc = parse(&format!(
            r#"<w:settings xmlns:w="{W}"><w:endnotePr><w:numFmt w:val="decimal"/></w:endnotePr></w:settings>"#
        ));
        let settings = Settings::read(&mut PartReader::new(&doc), doc.root().unwrap());
        assert_eq!(settings.notes.endnotes.format, Format::Decimal);
    }

    #[test]
    fn reads_whether_the_indent_is_a_tab_stop_for_list_labels() {
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap())
                .indent_is_numbering_tab_stop
        };
        assert!(read(""));
        assert!(!read("<w:doNotUseIndentAsNumberingTabStop/>"));
        assert!(read(r#"<w:doNotUseIndentAsNumberingTabStop w:val="0"/>"#));
    }

    #[test]
    fn reads_no_tab_hang_ind_compat_flag() {
        use super::CompatFlag;
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).no_tab_hang_ind
        };
        assert_eq!(read(""), CompatFlag::Off);
        assert_eq!(read("<w:noTabHangInd/>"), CompatFlag::On);
        assert_eq!(read(r#"<w:noTabHangInd w:val="1"/>"#), CompatFlag::On);
        assert_eq!(read(r#"<w:noTabHangInd w:val="0"/>"#), CompatFlag::Off);
        assert_eq!(read(r#"<w:noTabHangInd w:val="false"/>"#), CompatFlag::Off);
    }

    #[test]
    fn reads_whether_math_settings_turn_on_small_fractions() {
        use crate::props::SmallFractions;
        let read = |inner: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}" xmlns:m="{M}">{inner}</w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).small_frac
        };
        assert_eq!(read(""), SmallFractions::Off);
        assert_eq!(
            read(r#"<m:mathPr><m:smallFrac m:val="0"/></m:mathPr>"#),
            SmallFractions::Off
        );
        assert_eq!(
            read(r#"<m:mathPr><m:smallFrac m:val="1"/></m:mathPr>"#),
            SmallFractions::On
        );
        assert_eq!(
            read("<m:mathPr><m:smallFrac/></m:mathPr>"),
            SmallFractions::On
        );
    }

    #[test]
    fn reads_math_display_defaults() {
        use crate::props::{DisplayLineAlign, MathDisplaySettings};
        let read = |inner: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}" xmlns:m="{M}">{inner}</w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).math_display
        };
        assert_eq!(read(""), MathDisplaySettings::default());
        assert_eq!(
            read(
                r#"<m:mathPr><m:dispDef m:val="0"/><m:lMargin m:val="720"/><m:rMargin m:val="360"/><m:defJc m:val="right"/></m:mathPr>"#
            ),
            MathDisplaySettings {
                disp_def: false,
                def_jc: DisplayLineAlign::Right,
                left_margin: Length::from_twips(720).unwrap(),
                right_margin: Length::from_twips(360).unwrap(),
            }
        );
        assert!(!read(r#"<m:mathPr><m:dispDef m:val="false"/></m:mathPr>"#).disp_def);
        assert!(!read(r#"<m:mathPr><m:dispDef m:val="off"/></m:mathPr>"#).disp_def);
        assert!(read("<m:mathPr><m:dispDef/></m:mathPr>").disp_def);
        assert_eq!(
            read(r#"<m:mathPr><m:defJc m:val="left"/></m:mathPr>"#).def_jc,
            DisplayLineAlign::Left
        );
        assert_eq!(
            read(r#"<m:mathPr><m:defJc m:val="center"/></m:mathPr>"#).def_jc,
            DisplayLineAlign::Center
        );
    }

    #[test]
    fn each_enumeration_table_holds_each_name_of_its_type() {
        // The names of each simple type in ISO/IEC 29500-4:2016 (Transitional), wml.xsd.
        // ST_StyleType
        crate::enumerations::assert_names(super::STYLE_KIND, "paragraph character table numbering");
        // ST_CharacterSpacing
        crate::enumerations::assert_names(
            super::CHARACTER_SPACING,
            "doNotCompress compressPunctuation compressPunctuationAndJapaneseKana",
        );
    }

    #[test]
    fn toggle_properties_xor_across_style_layers() {
        let doc = parse(&format!(
            concat!(
                r#"<w:styles xmlns:w="{W}">"#,
                r#"<w:style w:type="paragraph" w:styleId="PNoBold"/>"#,
                r#"<w:style w:type="paragraph" w:styleId="PBold"><w:rPr><w:b/></w:rPr></w:style>"#,
                r#"<w:style w:type="character" w:styleId="COn"><w:rPr><w:b/></w:rPr></w:style>"#,
                r#"<w:style w:type="character" w:styleId="COff"><w:rPr><w:b w:val="0"/></w:rPr></w:style>"#,
                r#"<w:style w:type="character" w:styleId="CChildOff"><w:basedOn w:val="COn"/><w:rPr><w:b w:val="0"/></w:rPr></w:style>"#,
                r#"<w:style w:type="character" w:styleId="CGrandOn"><w:basedOn w:val="COn"/><w:rPr><w:b/></w:rPr></w:style>"#,
                r#"<w:style w:type="table" w:styleId="TBold"><w:rPr><w:b/></w:rPr></w:style>"#,
                r#"</w:styles>"#,
            ),
            W = W,
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let table = styles.table(Some("TBold"));

        let cases = [
            ("PBold", false, None, true),
            ("PBold", false, Some("COn"), false),
            ("PBold", false, Some("COff"), true),
            ("PBold", false, Some("CChildOff"), true),
            ("PBold", false, Some("CGrandOn"), false),
            ("PNoBold", false, Some("COn"), true),
            ("PNoBold", true, None, true),
            ("PBold", true, None, false),
            ("PNoBold", true, Some("COn"), false),
            ("PBold", true, Some("COn"), true),
        ];
        let got: Vec<bool> = cases
            .iter()
            .map(|&(ps, use_tbl, cs, _)| {
                let (_, mut run) = styles.paragraph(Some(ps), use_tbl.then_some(&table));
                if let Some(cs) = cs {
                    styles.apply_character(&mut run, cs);
                }
                run.bold.unwrap_or(false)
            })
            .collect();
        let want: Vec<bool> = cases.iter().map(|c| c.3).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn toggle_properties_overlay_without_xor_when_doc_defaults_enable_them() {
        let dd_doc = parse(&format!(
            concat!(
                r#"<w:styles xmlns:w="{W}">"#,
                r#"<w:docDefaults><w:rPrDefault><w:rPr><w:b/></w:rPr></w:rPrDefault></w:docDefaults>"#,
                r#"<w:style w:type="paragraph" w:styleId="POn"><w:rPr><w:b/></w:rPr></w:style>"#,
                r#"<w:style w:type="paragraph" w:styleId="POff"><w:rPr><w:b w:val="0"/></w:rPr></w:style>"#,
                r#"<w:style w:type="character" w:styleId="COn"><w:rPr><w:b/></w:rPr></w:style>"#,
                r#"<w:style w:type="character" w:styleId="COff"><w:rPr><w:b w:val="0"/></w:rPr></w:style>"#,
                r#"</w:styles>"#,
            ),
            W = W,
        ));
        let dd_styles = Styles::read(&mut PartReader::new(&dd_doc), dd_doc.root().unwrap());
        let (_, mut r1) = dd_styles.paragraph(Some("POn"), None);
        dd_styles.apply_character(&mut r1, "COn");
        let (_, r2) = dd_styles.paragraph(Some("POff"), None);
        let (_, mut r3) = dd_styles.paragraph(None, None);
        dd_styles.apply_character(&mut r3, "COff");
        assert_eq!(
            (r1.bold, r2.bold, r3.bold),
            (Some(true), Some(false), Some(false))
        );
    }

    #[test]
    fn table_style_with_table_properties_drops_forward_based_on() {
        let doc = parse(&format!(
            concat!(
                r#"<w:styles xmlns:w="{W}">"#,
                r#"<w:style w:type="table" w:styleId="FNone"><w:basedOn w:val="Base"/></w:style>"#,
                r#"<w:style w:type="table" w:styleId="FEmptyTblPr"><w:basedOn w:val="Base"/><w:tblPr/></w:style>"#,
                r#"<w:style w:type="table" w:styleId="FPPr"><w:basedOn w:val="Base"/><w:pPr><w:jc w:val="left"/></w:pPr></w:style>"#,
                r#"<w:style w:type="table" w:styleId="FRPr"><w:basedOn w:val="Base"/><w:rPr><w:b/></w:rPr></w:style>"#,
                r#"<w:style w:type="table" w:styleId="FTblPr"><w:basedOn w:val="Base"/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/></w:tblPr></w:style>"#,
                r#"<w:style w:type="table" w:styleId="FTrPr"><w:basedOn w:val="Base"/><w:trPr><w:cantSplit/></w:trPr></w:style>"#,
                r#"<w:style w:type="table" w:styleId="FTcPr"><w:basedOn w:val="Base"/><w:tcPr><w:vAlign w:val="top"/></w:tcPr></w:style>"#,
                r#"<w:style w:type="table" w:styleId="FRegion"><w:basedOn w:val="Base"/><w:tblStylePr w:type="lastRow"><w:rPr><w:i/></w:rPr></w:tblStylePr></w:style>"#,
                r#"<w:style w:type="table" w:styleId="Base"><w:rPr><w:sz w:val="32"/></w:rPr><w:tblPr><w:tblCellMar><w:left w:w="240" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>"#,
                r#"<w:style w:type="table" w:styleId="BTblPr"><w:basedOn w:val="Base"/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/></w:tblPr></w:style>"#,
                r#"<w:style w:type="paragraph" w:styleId="PChild"><w:basedOn w:val="PBase"/><w:pPr><w:spacing w:after="0"/></w:pPr></w:style>"#,
                r#"<w:style w:type="paragraph" w:styleId="PBase"><w:pPr><w:ind w:left="720"/></w:pPr></w:style>"#,
                r#"<w:style w:type="character" w:styleId="CChild"><w:basedOn w:val="CBase"/><w:rPr><w:b/></w:rPr></w:style>"#,
                r#"<w:style w:type="character" w:styleId="CBase"><w:rPr><w:sz w:val="36"/></w:rPr></w:style>"#,
                r#"</w:styles>"#,
            ),
            W = W,
        ));
        let styles = Styles::read(&mut PartReader::new(&doc), doc.root().unwrap());
        let left = Length::from_twips(240);
        let got: Vec<_> = [
            "FNone",
            "FEmptyTblPr",
            "FPPr",
            "FRPr",
            "BTblPr",
            "FTblPr",
            "FTrPr",
            "FTcPr",
            "FRegion",
        ]
        .into_iter()
        .map(|id| {
            let t = styles.table(Some(id));
            (t.resolved, t.table.margins.left, t.run.size)
        })
        .collect();
        let want = [
            (true, left, Some(32)),
            (true, left, Some(32)),
            (true, left, Some(32)),
            (true, left, Some(32)),
            (true, left, Some(32)),
            (true, None, None),
            (true, None, None),
            (true, None, None),
            (true, None, None),
        ];
        assert_eq!(got, want);
        assert_eq!(
            (
                styles.table(None).resolved,
                styles.table(Some("Missing")).resolved,
                styles.paragraph(Some("PChild"), None).0.indent_left,
                styles.character("CChild").size,
            ),
            (false, false, Length::from_twips(720), Some(36))
        );
    }

    #[test]
    fn reads_use_alt_kinsoku_line_break_rules_compat_flag() {
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).alt_kinsoku
        };
        assert_eq!(read(""), super::AltKinsoku::Standard);
        assert_eq!(
            read(r#"<w:useAltKinsokuLineBreakRules w:val="0"/>"#),
            super::AltKinsoku::Standard
        );
        assert_eq!(
            read("<w:useAltKinsokuLineBreakRules/>"),
            super::AltKinsoku::Alternate
        );
    }

    #[test]
    fn reads_shape_layout_like_ww8_compat_flag() {
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).shape_layout_like_ww8
        };
        assert_eq!(read(""), super::ShapeLayoutLikeWw8::Off);
        assert_eq!(
            read(r#"<w:shapeLayoutLikeWW8 w:val="0"/>"#),
            super::ShapeLayoutLikeWw8::Off
        );
        assert_eq!(
            read("<w:shapeLayoutLikeWW8/>"),
            super::ShapeLayoutLikeWw8::On
        );
    }

    #[test]
    fn reads_wrap_trail_spaces_compat_flag() {
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).wrap_trail_spaces
        };
        assert_eq!(read(""), super::CompatFlag::Off);
        assert_eq!(
            read(r#"<w:wrapTrailSpaces w:val="0"/>"#),
            super::CompatFlag::Off
        );
        assert_eq!(read("<w:wrapTrailSpaces/>"), super::CompatFlag::On);
    }

    #[test]
    fn reads_align_tables_row_by_row_compat_flag() {
        let read = |compat: &str| {
            let doc = parse(&format!(
                r#"<w:settings xmlns:w="{W}"><w:compat>{compat}</w:compat></w:settings>"#
            ));
            Settings::read(&mut PartReader::new(&doc), doc.root().unwrap()).align_tables_row_by_row
        };
        assert_eq!(read(""), super::CompatFlag::Off);
        assert_eq!(
            read(r#"<w:alignTablesRowByRow w:val="0"/>"#),
            super::CompatFlag::Off
        );
        assert_eq!(read("<w:alignTablesRowByRow/>"), super::CompatFlag::On);
    }
}
