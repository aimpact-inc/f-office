//! Staged single-parse preparation (`PreparedDocx`) and resumable Page-1-first layout
//! (`IncrementalLayout`) for interactive browser/app viewers.

use std::ops::RangeInclusive;
use std::rc::Rc;

use f_office_fonts::{FaceStyle, FontDb};
use f_office_opc::Package;
use f_office_paint::{DisplayList, Page};
use f_office_units::count_factor;

use crate::body::{Block, Content, Paragraph};
use crate::font_choice::FontChoice;
use crate::layout::markup::{BalloonKinds, balloon_text_props};
use crate::layout::{
    Budget, Context, EarlierPass, Layout, LayoutCursor, LayoutState, Pass, chart_text_looks,
    label_space_props, list_label_props, mark_run_props, metafile_props,
};
use crate::numbering::{Numbering, Suffix};
use crate::pass_loop::{PassDecision, PassLoop};
use crate::picture::Picture;
use crate::props::{ListLevel, ListRef, RunProps};
use crate::quirks::Quirks;
use crate::revisions::RevisionKind;
use crate::sources::SourceIndex;
use crate::styles::{Styles, TableStyle};
use crate::table::Table;
use crate::text::{ScannedNeed, Shaper, ShaperSettings};
use crate::text_addresses::StoryParagraphs;
use crate::text_blocks::{IncrementalTextBlocks, TextBlock};
use crate::text_map::{TextMap, TextMapDelta};
use crate::transaction::SourceDocument;
use crate::web_settings::{HtmlDivs, HtmlDivsCache};
use crate::{ArtPictures, Error, LaidOut, Options, ParsedDocx, Warned, profile, text_addresses};
use f_office_xml::XmlPart;

/// A DOCX package parsed once and ready for fast font discovery and incremental layout.
pub struct PreparedDocx {
    package: Package,
    profile: profile::Profile,
    pub(crate) parsed: ParsedDocx,
}

impl std::fmt::Debug for PreparedDocx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedDocx")
            .field("main", &self.parsed.main)
            .field("blocks", &self.parsed.body.blocks.len())
            .finish_non_exhaustive()
    }
}

impl PreparedDocx {
    /// Opens and parses a DOCX `package` once with `options`, ready for font discovery and
    /// incremental pagination without re-reading the archive.
    ///
    /// # Errors
    ///
    /// Returns an error when the configuration does not resolve or the package/XML cannot be read.
    pub fn open(package: Package, options: &Options) -> Result<Self, Error> {
        let profile = options.profile().map_err(Error::Configuration)?;
        let parsed = ParsedDocx::parse(&package, options, &profile)?;
        Ok(Self {
            package,
            profile,
            parsed,
        })
    }

    /// The main document part as an editable part, read with the limits of the package and the
    /// namespaces that the reader reads, whose nodes the [`SourceIndex`] of this document names.
    ///
    /// # Errors
    ///
    /// Returns an error when the main part cannot be read or is not in UTF-8.
    pub fn main_part(&self) -> Result<XmlPart, Error> {
        self.parsed.main_part(&self.package)
    }

    /// The editable source of the document: its main part as [`Self::main_part`] makes it, whose
    /// text is read in the markup mode of the reader, with what its edits take from its styles
    /// part, and the parts beside it that its edits read and change.
    ///
    /// # Errors
    ///
    /// Returns an error when the main part cannot be read or is not in UTF-8.
    pub fn source_document(&self) -> Result<SourceDocument, Error> {
        self.parsed.source_document(&self.package)
    }

    /// Where the reader read each paragraph, table, row, cell and run of the body from, in
    /// `main`, the editable part of the main document part that [`Self::main_part`] makes.
    #[must_use]
    pub fn sources(&self, main: &XmlPart) -> SourceIndex {
        let markup = self.parsed.reader.effective_markup_mode();
        SourceIndex::of_body(main, &self.parsed.body.blocks, markup)
    }

    /// Number of top-level blocks in the document body.
    #[must_use]
    pub fn block_count(&self) -> usize {
        self.parsed.body.blocks.len()
    }

    /// Returns the document's body text blocks without running page layout (page spans are `None`).
    #[must_use]
    pub fn text_blocks(&self) -> Vec<TextBlock> {
        self.parsed.text_blocks()
    }

    /// Quickly scans the parsed document for `(asked, tried)` font needs without running a dummy
    /// full-document layout pass: the fonts of its text, also that of its comments, and of the
    /// text that the layout writes itself into the balloons of its comments, deleted table cells
    /// and changes of formatting, such as the labels that Word for Windows writes in Segoe UI.
    /// The balloons show with all markup only, but their font is a need in every markup mode
    /// when the document has comments or changes of formatting: a viewer switches to all markup,
    /// and a host lays out a call with all markup, with the fonts that it fetched once.
    ///
    /// Fonts asked for by visible text are ordered ahead of fonts asked for only by paragraph
    /// marks or empty runs, matching full-layout font warnings. Each font comes once, with the
    /// styles of the faces that its runs and marks ask for, in the order of [`FaceStyle::ALL`].
    #[must_use]
    pub fn font_needs(&self) -> Vec<(Option<String>, Vec<String>, Vec<FaceStyle>)> {
        self.font_needs_with(&FontDb::default())
    }

    /// The font needs of the scan ([`Self::font_needs`]) with the caller's fonts `fonts`
    /// beside the document's embedded fonts: the faces that the text asks for and the caller
    /// lacks, and, for a character that the face of its slot lacks, the fonts in which the
    /// layout looks for it and that the caller lacks, up to the first that has it. A caller that
    /// adds the faces of these needs and scans again, until the needs name no face that it has
    /// not tried, holds every face that the layout of the document looks for.
    #[must_use]
    pub fn font_needs_with(
        &self,
        fonts: &FontDb,
    ) -> Vec<(Option<String>, Vec<String>, Vec<FaceStyle>)> {
        scan_parsed_font_needs(&self.parsed, &self.profile, fonts)
    }

    /// Consumes the prepared document and starts an incremental Page-1-first layout.
    #[must_use]
    pub fn into_incremental(self) -> IncrementalLayout {
        IncrementalLayout::new(self)
    }
}

/// Scans `parsed` under `profile` and `fonts` for all missing font faces (body, headers, footers,
/// notes, comments, balloons, and character-fallback stand-ins).
pub(crate) fn scan_parsed_font_needs(
    parsed: &ParsedDocx,
    profile: &profile::Profile,
    fonts: &FontDb,
) -> Vec<(Option<String>, Vec<String>, Vec<FaceStyle>)> {
    let merged = parsed
        .embedded_fonts
        .as_ref()
        .map(|embedded| fonts.with_embedded(embedded));
    let db = merged.as_ref().unwrap_or(fonts);
    let font_choice = FontChoice::of(db, profile);
    let shaper_settings =
        ShaperSettings::of(&parsed.settings, &parsed.quirks, parsed.device.dot_size())
            .with_template_run_defaults(parsed.styles.template_run_defaults());
    let shaper = Shaper::new(&font_choice, &parsed.theme, &parsed.table, &shaper_settings);
    let scan = Scan {
        styles: &parsed.styles,
        shaper: &shaper,
        quirks: &parsed.quirks,
        metafiles: &parsed.metafile_inspections,
    };
    let mut collected = CollectedNeeds::default();
    let mut numbering = (*parsed.numbering).clone();
    scan_blocks(
        &parsed.body.blocks,
        &scan,
        None,
        &mut numbering,
        &mut collected,
    );
    for index in 0..parsed.sections.count() {
        if let Some(section) = parsed.sections.get(index) {
            for story in [
                section.headers.default.as_ref(),
                section.headers.first.as_ref(),
                section.headers.even.as_ref(),
                section.footers.default.as_ref(),
                section.footers.first.as_ref(),
                section.footers.even.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                scan_blocks(&story.blocks, &scan, None, &mut numbering, &mut collected);
            }
        }
    }
    for notes in [&parsed.notes, &parsed.endnotes] {
        if notes.by_id.is_empty() {
            continue;
        }
        scan_blocks(
            &notes.separator,
            &scan,
            None,
            &mut numbering,
            &mut collected,
        );
        scan_blocks(
            &notes.continuation,
            &scan,
            None,
            &mut numbering,
            &mut collected,
        );
        for blocks in notes.by_id.values() {
            scan_blocks(blocks, &scan, None, &mut numbering, &mut collected);
        }
    }
    for comment in parsed.comments.by_id.values() {
        scan_blocks(&comment.blocks, &scan, None, &mut numbering, &mut collected);
    }
    collect_balloon_needs(parsed, &shaper, &mut collected.text);
    collected.into_ordered()
}

/// Adds to `needs` the fonts, as `shaper` finds them, of the text that the layout writes
/// itself into the balloons that the document holds in any markup mode: the reader keeps the
/// record of the comments and of the tracked changes in every mode, and a deleted cell shows
/// only in the body that all markup reads.
fn collect_balloon_needs(parsed: &ParsedDocx, shaper: &Shaper<'_>, needs: &mut Vec<ScannedNeed>) {
    let kinds = BalloonKinds {
        labels: !parsed.raw_comments.is_empty() || holds_deleted_cells(&parsed.body.blocks),
        formats: (parsed.revisions.iter())
            .any(|revision| revision.kind == RevisionKind::FormatChange),
    };
    for props in balloon_text_props(&parsed.styles, &parsed.quirks, kinds) {
        shaper.collect_run_needs(&props, BALLOON_LABEL, needs);
    }
}

/// Text of the kind that the layout writes into a balloon itself, whose fonts a document needs
/// where it shows balloons: the start of a comment's label.
const BALLOON_LABEL: &str = "Commented";

/// Whether `blocks` hold a tracked deletion of a table cell, whose balloon has a label.
fn holds_deleted_cells(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Paragraph(_) => false,
        Block::Table(table) => (table.rows.iter())
            .flat_map(|row| &row.cells)
            .any(|cell| cell.deletion.is_some() || holds_deleted_cells(&cell.blocks)),
    })
}

#[derive(Default)]
struct CollectedNeeds {
    text: Vec<ScannedNeed>,
    marks: Vec<ScannedNeed>,
}

impl CollectedNeeds {
    /// The needs of the text and then those of the marks alone, each font once with the
    /// styles of all its needs, in the order of [`FaceStyle::ALL`].
    fn into_ordered(self) -> Vec<(Option<String>, Vec<String>, Vec<FaceStyle>)> {
        let mut ordered: Vec<(Option<String>, Vec<String>, Vec<FaceStyle>)> = Vec::new();
        for (asked, tried, style) in self.text.into_iter().chain(self.marks) {
            match (ordered.iter_mut()).find(|(a, t, _)| *a == asked && *t == tried) {
                Some((_, _, styles)) if !styles.contains(&style) => {
                    styles.push(style);
                    styles.sort_unstable();
                }
                Some(_) => {}
                None => ordered.push((asked, tried, vec![style])),
            }
        }
        ordered
    }
}

fn has_explicit_font(props: &RunProps) -> bool {
    props.font_ascii.is_some()
        || props.font_hansi.is_some()
        || props.font_cs.is_some()
        || props.font_east_asia.is_some()
}

/// What the scan of font needs reads besides the blocks: the document's styles, the shaper
/// that tries the faces, and the target's quirks, which say which run's format a computed
/// field's value takes, as in layout ([`crate::cascade::run`]).
struct Scan<'s, 'a> {
    styles: &'s Styles,
    shaper: &'s Shaper<'a>,
    quirks: &'s Quirks,
    metafiles: &'s crate::metafile::InspectionCache,
}

fn scan_blocks(
    blocks: &[Block],
    scan: &Scan<'_, '_>,
    table_style: Option<&TableStyle>,
    numbering: &mut Numbering,
    out: &mut CollectedNeeds,
) {
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                scan_paragraph(paragraph, scan, table_style, numbering, out);
            }
            Block::Table(table) => scan_table(table, scan, numbering, out),
        }
    }
}

/// Scans the cells of `table`, each with the paragraph and run formatting that its table
/// style gives it, with that of the style's regions that format the cell, such as the bold of
/// a header row, as the layout gives them ([`TableStyle::cell_styles`]).
fn scan_table(
    table: &Table,
    scan: &Scan<'_, '_>,
    numbering: &mut Numbering,
    out: &mut CollectedNeeds,
) {
    let style = scan.styles.table(table.props.style.as_deref());
    for (_, _, cell, cell_style) in style.cell_styles(table) {
        scan_blocks(&cell.blocks, scan, Some(&cell_style), numbering, out);
    }
}

fn scan_paragraph(
    paragraph: &Paragraph,
    scan: &Scan<'_, '_>,
    table_style: Option<&TableStyle>,
    numbering: &mut Numbering,
    out: &mut CollectedNeeds,
) {
    let (mut para_props, base_run) = scan
        .styles
        .paragraph(paragraph.props.style.as_deref(), table_style);
    para_props.apply(&paragraph.props);
    let mark_run = mark_run_props(scan.styles, &base_run, &para_props);
    scan.shaper.collect_run_needs(&mark_run, "", &mut out.marks);
    collect_list_label_needs(
        paragraph,
        (&para_props, &mark_run),
        (scan.styles, table_style),
        numbering,
        scan.shaper,
        out,
    );
    for run in &paragraph.runs {
        scan_run(run, &base_run, scan, numbering, out);
    }
}

fn collect_list_label_needs(
    paragraph: &Paragraph,
    (para_props, mark_run): (&crate::props::ParaProps, &RunProps),
    (styles, table_style): (&Styles, Option<&TableStyle>),
    numbering: &mut Numbering,
    shaper: &Shaper<'_>,
    out: &mut CollectedNeeds,
) {
    let ilvl = para_props
        .numbering_level
        .unwrap_or(ListLevel::FIRST)
        .index();
    let list = para_props.numbering.and_then(ListRef::id).zip(ilvl);
    let (new, original) = crate::cascade::counted_lists(styles, paragraph, table_style, list);
    let Some(label) = numbering.next_label(new, original) else {
        return;
    };
    let rtl = para_props.bidi.unwrap_or(false);
    let label_props = list_label_props(shaper, &label, mark_run, rtl);
    if !label.picture && !label.text.is_empty() {
        shaper.collect_label_needs(&label_props, &label.text, &mut out.text);
    }
    if label.suffix == Suffix::Space {
        shaper.collect_run_needs(&label_space_props(&label_props), " ", &mut out.text);
    }
}

/// Collects the fonts of `run`, in the format that layout gives it: a computed field's value
/// takes its code run's format where the target says so.
fn scan_run(
    run: &crate::body::Run,
    base_run: &RunProps,
    scan: &Scan<'_, '_>,
    numbering: &mut Numbering,
    out: &mut CollectedNeeds,
) {
    let resolved = crate::cascade::run(scan.styles, scan.quirks, run, base_run);
    let shaper = scan.shaper;
    let mut text = String::new();
    let mut has_visible_item = false;
    let mut needs_math = resolved.math == Some(true);
    for item in &run.content {
        let (visible, math) = scan_run_item(item, scan, numbering, &mut text, out);
        has_visible_item |= visible;
        needs_math |= math;
    }
    if needs_math {
        shaper.collect_math_needs(&resolved, &mut out.text);
    }
    if has_visible_item {
        shaper.collect_run_needs(&resolved, &text, &mut out.text);
    } else if has_explicit_font(&run.props) {
        shaper.collect_run_needs(&resolved, "", &mut out.marks);
    }
}

/// Scans the text of a drawing and of the parts of its group, at every depth: the text of its
/// text box, and the line of its text path, which takes the regular face of its family, or of
/// the family's substitute, when the caller has neither.
fn scan_drawing(
    drawing: &crate::floating::Floating,
    scan: &Scan<'_, '_>,
    numbering: &mut Numbering,
    out: &mut CollectedNeeds,
) {
    scan_blocks(&drawing.blocks, scan, None, numbering, out);
    if let Some(picture) = &drawing.picture {
        scan_picture(picture, scan, out);
    }
    if let Some(chart) = (drawing.chart.as_ref()).and_then(|chart| chart.columns.as_deref()) {
        let shaper = &scan.shaper;
        chart_text_looks(chart, shaper.theme(), &mut |props, text| match text {
            Some(text) => shaper.collect_run_needs(props, text, &mut out.text),
            None => shaper.collect_line_needs(props, &mut out.text),
        });
    }
    let fonts = scan.shaper.fonts();
    let lacking = (drawing.text_path.as_ref()).filter(|path| {
        (fonts.face(&path.face, false, false))
            .or_else(|| fonts.family_substitute(&path.face, false, false))
            .is_none()
    });
    if let Some(path) = lacking {
        let face = path.face.as_str().to_owned();
        let need = (Some(face.clone()), vec![face], FaceStyle::Regular);
        if !out.text.contains(&need) {
            out.text.push(need);
        }
    }
    for (_, _, part) in &drawing.parts {
        scan_drawing(part, scan, numbering, out);
    }
}

/// Collects the fonts of the lines of text of a metafile picture, in the faces that the layout
/// draws them with.
fn scan_picture(picture: &Picture, scan: &Scan<'_, '_>, out: &mut CollectedNeeds) {
    let Some(inspected) = (picture.image.as_ref()).and_then(|image| scan.metafiles.inspect(image))
    else {
        return;
    };
    for text in &inspected.texts {
        let props = metafile_props(scan.shaper.fonts(), text);
        scan.shaper.collect_line_needs(&props, &mut out.text);
    }
}

fn scan_run_item(
    item: &Content,
    scan: &Scan<'_, '_>,
    numbering: &mut Numbering,
    text: &mut String,
    out: &mut CollectedNeeds,
) -> (bool, bool) {
    match item {
        Content::Text(s) => {
            text.push_str(s);
            (!s.is_empty(), false)
        }
        Content::PageNumber
        | Content::PageCount
        | Content::CheckBox(_)
        | Content::Date(_)
        | Content::DocProperty(_)
        | Content::FileName(_)
        | Content::StyleRef(_)
        | Content::PageRef(_)
        | Content::NumberRef(_)
        | Content::If(_)
        | Content::FootnoteReference(_, _)
        | Content::FootnoteMark
        | Content::EndnoteReference(_, _)
        | Content::EndnoteMark
        | Content::Tab
        | Content::PositionTab { .. } => (true, false),
        Content::Drawing(drawing) => {
            scan_drawing(&drawing.shape, scan, numbering, out);
            (false, false)
        }
        Content::Floating(floating) => {
            scan_drawing(floating, scan, numbering, out);
            (false, false)
        }
        Content::Object {
            picture: Some(picture),
            ..
        } => {
            scan_picture(picture, scan, out);
            (false, false)
        }
        Content::Stack(_)
        | Content::Grown(_)
        | Content::Radical(_)
        | Content::Accent(_)
        | Content::Matrix(_)
        | Content::MathBar(_)
        | Content::MathSlash(_)
        | Content::MathLimit(_)
        | Content::MathNary(_)
        | Content::GroupChr(_)
        | Content::MathBox(_)
        | Content::Scripts(_) => (false, true),
        _ => (false, false),
    }
}

/// Output of one [`IncrementalLayout::step`] slice.
pub enum LayoutStep {
    /// Incremental progress while pagination is still running.
    Progress {
        /// Newly completed pages in this slice (empty during Pass 2 slices until completion).
        new_pages: Vec<Page>,
        /// Total pages currently emitted to the viewer.
        total_pages: usize,
        /// Initial body text-block skeleton emitted once on the first page batch.
        initial_text_blocks: Option<Vec<TextBlock>>,
        /// Incremental `(block_index, page_indices)` page-span updates for newly laid-out lines.
        text_block_pages: Vec<(usize, RangeInclusive<usize>)>,
        /// Initial empty text map (paragraph addresses and marks) emitted once on the first page
        /// batch.
        initial_text_map: Option<TextMap>,
        /// Compact line delta covering only lines newly emitted in this slice.
        text_map_delta: Option<TextMapDelta>,
        /// Target PDF writer for page/picture post-processing.
        writer: f_office_paint::Writer,
        /// Approximate count of blocks processed in the current pass.
        blocks_done: usize,
        /// Total body blocks in the document.
        blocks_total: usize,
        /// Active layout pass (1 for initial stream, 2+ for cross-reference/wrap backfill).
        pass: u8,
        /// Shallow snapshot of the font database (including any document-embedded fonts) used for
        /// this layout slice.
        fonts: FontDb,
    },
    /// All passes finished; final document layout matches synchronous [`crate::layout_lines`].
    Finished {
        /// Final laid-out document and accumulated warnings.
        laid_out: Warned<LaidOut>,
        /// Total body blocks in the document (matching `Progress::blocks_total`).
        blocks_total: usize,
        /// Final one-based pass number that produced `laid_out`.
        pass: u8,
    },
}

/// Resumable, chunked layout state machine over a [`PreparedDocx`].
pub struct IncrementalLayout {
    prepared: PreparedDocx,
    state: Option<LayoutState>,
    cursor: LayoutCursor,
    earlier: EarlierPass,
    html_divs_cache: HtmlDivsCache,
    pass_loop: PassLoop,
    emitted_pages: usize,
    indexed_body_lines: usize,
    story_paragraphs: Option<StoryParagraphs>,
    initial_text_blocks: Option<Vec<TextBlock>>,
    initial_text_map: Option<TextMap>,
    text_block_tracker: IncrementalTextBlocks,
    finished: bool,
}

impl std::fmt::Debug for IncrementalLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncrementalLayout")
            .field("pass_number", &self.pass_loop.pass_number())
            .field("emitted_pages", &self.emitted_pages)
            .field("blocks_done", &self.cursor.blocks_done)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl IncrementalLayout {
    /// Creates a resumable layout starting before block 0 of Pass 1.
    #[must_use]
    pub fn new(prepared: PreparedDocx) -> Self {
        let parsed = &prepared.parsed;
        let story_paragraphs = text_addresses::story_paragraphs(
            &parsed.body.blocks,
            &parsed.sections,
            (&parsed.notes, &parsed.endnotes),
        );
        let initial_text_map = TextMap::from_paragraphs(
            story_paragraphs.clone(),
            crate::layout::break_texts(&parsed.quirks),
        );
        let toc = parsed.body.table_of_contents.as_ref();
        let (initial_text_blocks, text_block_tracker) =
            IncrementalTextBlocks::new(&parsed.body.blocks, (&parsed.styles, toc));
        Self {
            prepared,
            state: None,
            cursor: LayoutCursor::default(),
            earlier: EarlierPass::default(),
            html_divs_cache: None,
            pass_loop: PassLoop::new(),
            emitted_pages: 0,
            indexed_body_lines: 0,
            story_paragraphs: Some(story_paragraphs),
            initial_text_blocks: Some(initial_text_blocks),
            initial_text_map: Some(initial_text_map),
            text_block_tracker,
            finished: false,
        }
    }

    /// Whether all passes have completed.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.finished
    }

    /// Advances pagination by up to `max_new_pages` newly completed pages (on Pass 1) or
    /// `max_blocks` body blocks, yielding cleanly between slices.
    ///
    /// # Errors
    ///
    /// Returns an error if lazy web-settings parsing fails on finalization.
    pub fn step(
        &mut self,
        (fonts, art): (&FontDb, &ArtPictures),
        max_new_pages: Option<usize>,
        max_blocks: usize,
    ) -> Result<LayoutStep, Error> {
        let parsed = &self.prepared.parsed;
        let blocks_total = parsed.body.blocks.len();
        let effective = parsed
            .embedded_fonts
            .as_ref()
            .map_or_else(|| fonts.clone(), |embedded| fonts.with_embedded(embedded));
        let font_choice = FontChoice::of(&effective, &self.prepared.profile);
        let html_divs = HtmlDivs::from_cache(
            &self.prepared.package,
            parsed.web_part.clone(),
            (&parsed.paragraph_ids, parsed.reader),
            self.html_divs_cache.take(),
        );
        let context = Context {
            main: &parsed.main,
            styles: &parsed.styles,
            settings: &parsed.settings,
            html_divs: &html_divs,
            numbering: Rc::clone(&parsed.numbering),
            notes: Rc::clone(&parsed.notes),
            endnotes: Rc::clone(&parsed.endnotes),
            comments: Rc::clone(&parsed.comments),
            device: parsed.device,
            quirks: parsed.quirks,
            now: parsed.now,
            file_name: parsed.file_name.as_deref(),
            properties: std::sync::Arc::clone(&parsed.properties),
            zone_minutes: parsed.zone_minutes,
            screen: parsed.screen,
            earlier: std::mem::take(&mut self.earlier),
            balloon_label: parsed.balloon_label,
            art,
            markup_mode: parsed.reader.effective_markup_mode(),
            authors: &parsed.authors,
            proofing_languages: parsed.proofing_languages.as_deref(),
            hyphenation_patterns: &parsed.hyphenation_patterns,
        };
        let stories = context.for_stories();
        let shaper_settings =
            ShaperSettings::of(&parsed.settings, &parsed.quirks, parsed.device.dot_size())
                .with_sea_line_break(self.prepared.profile.sea_line_break())
                .with_template_run_defaults(parsed.styles.template_run_defaults());
        let mut layout = if let Some(state) = self.state.take() {
            Layout::from_state(
                (&context, &stories),
                &parsed.sections,
                &font_choice,
                &parsed.theme,
                &parsed.table,
                state,
            )
        } else {
            let shaper = Shaper::new(&font_choice, &parsed.theme, &parsed.table, &shaper_settings);
            let mut fresh = Layout::new((&context, &stories), &parsed.sections, shaper);
            fresh.begin_body(&parsed.body);
            fresh
        };

        let active_pass = self.pass_loop.pass_number();
        let stop_pages = if active_pass == 1 {
            max_new_pages.map(|n| self.emitted_pages.saturating_add(n))
        } else {
            None
        };
        let mut budget = Budget::new(stop_pages, max_blocks);
        layout.stream_body(&parsed.body.blocks, &mut self.cursor, &mut budget);

        if !self.cursor.is_done(parsed.sections.count()) {
            let preview = collect_mid_pass_preview(
                active_pass,
                &mut self.emitted_pages,
                &mut self.indexed_body_lines,
                &mut self.initial_text_blocks,
                &mut self.initial_text_map,
                &mut self.text_block_tracker,
                &mut layout,
                &font_choice,
            );
            self.state = Some(layout.into_state());
            self.earlier = context.earlier;
            self.html_divs_cache = html_divs.into_cache();
            return Ok(LayoutStep::Progress {
                new_pages: preview.new_pages,
                total_pages: self.emitted_pages,
                initial_text_blocks: preview.initial_text_blocks,
                text_block_pages: preview.text_block_pages,
                initial_text_map: preview.initial_text_map,
                text_map_delta: preview.text_map_delta,
                writer: self.prepared.profile.writer(),
                blocks_done: self.cursor.blocks_done.min(blocks_total),
                blocks_total,
                pass: active_pass,
                fonts: effective,
            });
        }

        let mut pass = layout.finish_body_pass();
        let earlier_done = context.earlier;
        let html_divs_cache = html_divs.into_cache();
        drop(font_choice);
        self.finish_pass(effective, earlier_done, html_divs_cache, &mut pass)
    }

    fn finish_pass(
        &mut self,
        effective: FontDb,
        earlier_done: EarlierPass,
        html_divs_cache: HtmlDivsCache,
        pass: &mut Pass,
    ) -> Result<LayoutStep, Error> {
        let blocks_total = self.prepared.parsed.body.blocks.len();
        let finished_pass = self.pass_loop.pass_number();
        match self.pass_loop.advance(
            &self.prepared.parsed.body,
            &self.prepared.parsed.sections,
            earlier_done,
            pass,
        ) {
            PassDecision::Continue(next_earlier) => {
                let mut new_pages = Vec::new();
                let mut initial_text_blocks = None;
                let mut text_block_pages = Vec::new();
                let mut initial_text_map = None;
                let mut text_map_delta = None;
                if finished_pass == 1 && pass.list.pages().len() > self.emitted_pages {
                    let prev_emitted = self.emitted_pages;
                    let raw = pass
                        .list
                        .pages()
                        .get(prev_emitted..)
                        .unwrap_or_default()
                        .to_vec();
                    let font_choice = FontChoice::of(&effective, &self.prepared.profile);
                    new_pages = font_choice
                        .draw_symbol_stand_ins(DisplayList::new(raw))
                        .into_pages();
                    self.emitted_pages = pass.list.pages().len();
                    let trailing_lines: Vec<crate::PlacedLine> = pass
                        .lines
                        .iter()
                        .filter(|line| line.page >= prev_emitted)
                        .cloned()
                        .collect();
                    initial_text_blocks = self.initial_text_blocks.take();
                    text_block_pages = self.text_block_tracker.update(&trailing_lines);
                    initial_text_map = self.initial_text_map.take();
                    let delta = TextMap::delta_from_placed(trailing_lines);
                    if !delta.is_empty() {
                        text_map_delta = Some(delta);
                    }
                }
                self.earlier = *next_earlier;
                self.cursor = LayoutCursor::default();
                self.state = None;
                self.html_divs_cache = html_divs_cache;
                Ok(LayoutStep::Progress {
                    new_pages,
                    total_pages: self.emitted_pages,
                    initial_text_blocks,
                    text_block_pages,
                    initial_text_map,
                    text_map_delta,
                    writer: self.prepared.profile.writer(),
                    blocks_done: 0,
                    blocks_total,
                    pass: self.pass_loop.pass_number(),
                    fonts: effective,
                })
            }
            PassDecision::Done => self.finish_final_pass(
                effective,
                html_divs_cache,
                pass,
                blocks_total,
                finished_pass,
            ),
        }
    }

    fn finish_final_pass(
        &mut self,
        effective: FontDb,
        html_divs_cache: HtmlDivsCache,
        pass: &mut Pass,
        blocks_total: usize,
        finished_pass: u8,
    ) -> Result<LayoutStep, Error> {
        let mut taken = Pass {
            list: std::mem::replace(&mut pass.list, DisplayList::new(Vec::new())),
            page_numbers: std::mem::take(&mut pass.page_numbers),
            wraps: std::mem::take(&mut pass.wraps),
            bookmarks: std::mem::take(&mut pass.bookmarks),
            bookmark_numbers: std::mem::take(&mut pass.bookmark_numbers),
            styles: std::mem::take(&mut pass.styles),
            note_places: std::mem::take(&mut pass.note_places),
            later_anchors: std::mem::take(&mut pass.later_anchors),
            note_heights: std::mem::take(&mut pass.note_heights),
            notes_missed: pass.notes_missed,
            lines: std::mem::take(&mut pass.lines),
            tables: std::mem::take(&mut pass.tables),
            warnings: std::mem::take(&mut pass.warnings),
            font_notes: std::mem::take(&mut pass.font_notes),
        };
        self.pass_loop.merge_final_font_notes(&mut taken);
        let parsed = &mut self.prepared.parsed;
        let paragraphs = self.story_paragraphs.take().unwrap_or_else(|| {
            text_addresses::story_paragraphs(
                &parsed.body.blocks,
                &parsed.sections,
                (&parsed.notes, &parsed.endnotes),
            )
        });
        let warnings = std::mem::take(&mut parsed.warnings);
        let html_divs = HtmlDivs::from_cache(
            &self.prepared.package,
            parsed.web_part.clone(),
            (&parsed.paragraph_ids, parsed.reader),
            html_divs_cache,
        );
        let raw_revisions = std::mem::take(&mut parsed.revisions);
        let raw_comments = std::mem::take(&mut parsed.raw_comments);
        let markup_mode = parsed.reader.effective_markup_mode();
        let laid_out = {
            let font_choice = FontChoice::of(&effective, &self.prepared.profile);
            let laid_out = LaidOut::of(
                taken,
                (
                    &parsed.body,
                    &parsed.styles,
                    (paragraphs, crate::layout::break_texts(&parsed.quirks)),
                ),
                (html_divs, &font_choice, self.prepared.profile.writer()),
                (raw_revisions, raw_comments, markup_mode),
                warnings,
            )?;
            laid_out.map(|lo| LaidOut {
                list: font_choice.draw_symbol_stand_ins(lo.list),
                ..lo
            })
        };
        let laid_out = laid_out.map(|lo| LaidOut {
            fonts: effective,
            ..lo
        });
        self.finished = true;
        Ok(LayoutStep::Finished {
            laid_out,
            blocks_total,
            pass: finished_pass,
        })
    }
}

struct MidPassPreview {
    new_pages: Vec<Page>,
    initial_text_blocks: Option<Vec<TextBlock>>,
    text_block_pages: Vec<(usize, RangeInclusive<usize>)>,
    initial_text_map: Option<TextMap>,
    text_map_delta: Option<TextMapDelta>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal slice preview collector mutating disjoint incremental state fields"
)]
fn collect_mid_pass_preview(
    pass_number: u8,
    emitted_pages: &mut usize,
    indexed_body_lines: &mut usize,
    initial_text_blocks: &mut Option<Vec<TextBlock>>,
    initial_text_map: &mut Option<TextMap>,
    text_block_tracker: &mut IncrementalTextBlocks,
    layout: &mut Layout<'_>,
    font_choice: &FontChoice<'_>,
) -> MidPassPreview {
    if pass_number != 1 || layout.finished_page_count() <= *emitted_pages {
        return MidPassPreview {
            new_pages: Vec::new(),
            initial_text_blocks: None,
            text_block_pages: Vec::new(),
            initial_text_map: None,
            text_map_delta: None,
        };
    }
    let finished_now = layout.finished_page_count();
    let provisional_count = count_factor(finished_now);
    let mut new_pages = Vec::new();
    let mut slice_header_footer_lines = Vec::new();
    for idx in *emitted_pages..finished_now {
        if let Some((page, header_footer_lines)) = layout.preview_page(idx, provisional_count) {
            new_pages.push(page);
            slice_header_footer_lines.extend(header_footer_lines);
        }
    }
    let new_pages = font_choice
        .draw_symbol_stand_ins(DisplayList::new(new_pages))
        .into_pages();
    *emitted_pages = finished_now;

    let body_placed = layout.placed_lines();
    let new_body_slice = body_placed.get(*indexed_body_lines..).unwrap_or_default();
    let text_block_pages = text_block_tracker.update(new_body_slice);
    let mut delta_lines =
        Vec::with_capacity(new_body_slice.len() + slice_header_footer_lines.len());
    delta_lines.extend(new_body_slice.iter().cloned());
    delta_lines.extend(slice_header_footer_lines);
    *indexed_body_lines = body_placed.len();

    let delta = TextMap::delta_from_placed(delta_lines);
    MidPassPreview {
        new_pages,
        initial_text_blocks: initial_text_blocks.take(),
        text_block_pages,
        initial_text_map: initial_text_map.take(),
        text_map_delta: (!delta.is_empty()).then_some(delta),
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use f_office_fonts::FontDb;
    use f_office_opc::Package;
    use f_office_paint::Page;

    use super::{LayoutStep, PreparedDocx};
    use crate::testing::{WordParts as _, docx};
    use crate::{ArtPictures, Options};

    fn run_incremental_pages(
        bytes: &[u8],
        fonts: &FontDb,
        art: &ArtPictures,
        max_new_pages: Option<usize>,
        max_blocks: usize,
    ) -> (Vec<Page>, Vec<Page>) {
        let package = Package::open(bytes, &f_office_opc::Limits::default()).unwrap();
        let mut incremental = PreparedDocx::open(package, &Options::base())
            .unwrap()
            .into_incremental();
        let mut previews = Vec::new();
        loop {
            match incremental
                .step((fonts, art), max_new_pages, max_blocks)
                .unwrap()
            {
                LayoutStep::Progress { new_pages, .. } => previews.extend(new_pages),
                LayoutStep::Finished { laid_out, .. } => {
                    return (previews, laid_out.value.list.into_pages());
                }
            }
        }
    }

    #[test]
    fn incremental_layout_matches_full_layout_across_page_size_and_continuous_sections() {
        let portrait = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let landscape = r#"<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let mut body = String::new();
        // Section 1: portrait, single column.
        body.push_str("<w:p><w:r><w:t>Section 1 portrait opening.</w:t></w:r></w:p>");
        write!(
            body,
            "<w:p><w:pPr><w:sectPr>{portrait}</w:sectPr></w:pPr><w:r><w:t>Section 1 end.</w:t></w:r></w:p>"
        )
        .unwrap();
        // Section 2: landscape on a new page with two columns, followed by a continuous landscape
        // section so its columns must balance.
        for i in 1..=5 {
            write!(
                body,
                "<w:p><w:r><w:t>Landscape two-column paragraph {i}.</w:t></w:r></w:p>"
            )
            .unwrap();
        }
        write!(
            body,
            r#"<w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/>{landscape}<w:cols w:num="2" w:space="720"/></w:sectPr></w:pPr><w:r><w:t>Landscape two-column paragraph 6.</w:t></w:r></w:p>"#
        )
        .unwrap();
        // Section 3: continuous landscape, single column.
        body.push_str("<w:p><w:r><w:t>Section 3 continuous landscape.</w:t></w:r></w:p>");
        write!(
            body,
            r#"<w:sectPr><w:type w:val="continuous"/>{landscape}</w:sectPr>"#
        )
        .unwrap();

        let bytes = docx(&body)
            .word_part(
                "styles",
                "styles",
                "styles.xml",
                "styles",
                r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Cambria" w:hAnsi="Cambria"/><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>"#,
            )
            .zip()
            .unwrap();
        let mut fonts = FontDb::new();
        f_office_fonts::open_fonts::add_missing(&mut fonts).unwrap();
        let art = ArtPictures::new();
        let package = Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let full_pages = crate::layout_lines(&package, (&fonts, &art), &Options::base())
            .unwrap()
            .value
            .list
            .into_pages();
        assert_eq!(full_pages.len(), 2);
        let right_col_in_full = full_pages[1].items().iter().any(|item| match item {
            f_office_paint::Item::Glyphs(g) => g
                .glyphs
                .iter()
                .any(|gl| gl.x.units() > full_pages[1].width().units() / 2),
            _ => false,
        });
        assert!(
            right_col_in_full,
            "section 2 must balance across both columns on page 2 (items: {})",
            full_pages[1].items().len()
        );

        let (page_previews, page_stepped) =
            run_incremental_pages(&bytes, &fonts, &art, Some(1), usize::MAX);
        assert_eq!(page_stepped, full_pages);
        assert_eq!(page_previews, full_pages[..page_previews.len()]);

        let (_, block_stepped) = run_incremental_pages(&bytes, &fonts, &art, None, 1);
        assert_eq!(block_stepped, full_pages);
    }
}
