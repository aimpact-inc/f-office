//! The plain Rust API that the JavaScript bindings wrap.

use std::cell::RefCell;
use std::fmt;
use std::io::Write;
use std::rc::Rc;
use std::sync::Arc;

use f_office::{
    Address, ArtPictures, ArtPicturesError, CommentInfo, Configuration, ConfigurationError,
    DateTime, HyphenationLanguage, HyphenationLoadError, HyphenationPatterns, Options,
    RandomAccessRead, Revision, StoryParagraph, Target, TextLine, TextStory,
};
use f_office_fonts::{FontDb, FontError};
use f_office_paint::Page;
use f_office_raster::{Pixmap, RasterError, Rasterizer, Warned};

/// Bounded decoded-image cache for one browser document (16 MiB), keeping mobile tab memory low
/// while avoiding repeated image decodes across adjacent tiles and pages.
const WASM_IMAGE_CACHE_BYTES: usize = 16 * 1024 * 1024;

use f_office::FontNeed;

use crate::content::{self, OutlineEntry, TextRun};
use crate::search::{self, SearchMatch, SearchOptions};

/// Why a call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The font data could not be added.
    Font(FontError),
    /// The art pictures could not be added.
    Art(ArtPicturesError),
    /// No hyphenation language has the language tag that the caller gave.
    HyphenationLanguage(String),
    /// A hyphenation language pattern blob could not be loaded.
    Hyphenation(HyphenationLoadError),
    /// No target has the ID that the caller gave.
    Target(ConfigurationError),
    /// The DOCX file could not be opened.
    Docx(f_office::Error),
    /// The document has no page at this index.
    NoPage {
        /// The index that the caller asked for, counted from 0.
        index: u32,
        /// The number of pages in the document.
        count: u32,
    },
    /// The page could not be drawn, or its image would have more than
    /// [`f_office_raster::MAX_PIXELS`] pixels.
    Raster(RasterError),
    /// The pages could not be written as PDF.
    Pdf(f_office::Error),
    /// The date and time that the caller gave is not written as `YYYY-MM-DDTHH:MM:SSZ`.
    Time(String),
    /// The markup mode name is not one of `no-markup`, `simple-markup`, `all-markup` or `original`.
    MarkupMode(String),
    /// The JSON open options payload could not be parsed or contained an unknown field.
    Options(String),
    /// Applying an edit list failed.
    Edit(String),
    /// Computing a redline diff failed.
    Redline(String),
    /// Another call is using the fonts. JavaScript calls never overlap, so this happens only
    /// when Rust code holds a document's fonts while it calls the renderer.
    Busy,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Font(_) => f.write_str("cannot add the font"),
            Self::Art(_) => f.write_str("cannot add the art pictures"),
            Self::HyphenationLanguage(tag) => {
                write!(f, "no hyphenation language has the language tag {tag:?}")
            }
            Self::Hyphenation(_) => f.write_str("cannot load the hyphenation language"),
            Self::Target(_) => f.write_str("cannot lay out for the target"),
            Self::Docx(_) => f.write_str("cannot open the DOCX file"),
            Self::NoPage { index, count } => write!(
                f,
                "page index {index} is out of range, because the page count is {count}"
            ),
            Self::Raster(_) => f.write_str("cannot draw the page"),
            Self::Pdf(_) => f.write_str("cannot write the PDF"),
            Self::Time(text) => write!(f, "cannot read the date and time {text:?}"),
            Self::MarkupMode(mode) => write!(
                f,
                "unknown markup mode {mode:?}: use no-markup, simple-markup, all-markup or original"
            ),
            Self::Options(message) => write!(f, "invalid open options: {message}"),
            Self::Edit(message) => write!(f, "cannot apply edits: {message}"),
            Self::Redline(message) => write!(f, "cannot redline documents: {message}"),
            Self::Busy => f.write_str("the fonts are in use by another call"),
        }
    }
}

/// The error writes only its own text and gives its cause through `source`, as the errors of
/// `f-office` do; the bindings write the whole chain (`f_office::error_chain`).
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Font(error) => Some(error),
            Self::Art(error) => Some(error),
            Self::Hyphenation(error) => Some(error),
            Self::Target(error) => Some(error),
            Self::Docx(error) | Self::Pdf(error) => Some(error),
            Self::Raster(error) => Some(error),
            Self::NoPage { .. }
            | Self::HyphenationLanguage(_)
            | Self::Time(_)
            | Self::MarkupMode(_)
            | Self::Options(_)
            | Self::Edit(_)
            | Self::Redline(_)
            | Self::Busy => None,
        }
    }
}

/// Fonts, shared with the documents that were opened with them.
#[derive(Debug, Default)]
pub struct Renderer {
    fonts: Rc<RefCell<FontDb>>,
    /// The pictures of the art page borders, which the caller adds beside the fonts.
    art: ArtPictures,
    /// The hyphenation patterns that the renderer lays out with: those that the build embeds,
    /// and those that the caller loads ([`Self::load_hyphenation_language`]).
    hyphenation: HyphenationPatterns,
}

impl Renderer {
    /// Makes a renderer without fonts.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds every face in an OpenType font or font collection, and returns the number of faces
    /// that it added.
    ///
    /// A document is laid out with the fonts that the renderer has when the document opens, so
    /// add the fonts first. A document that is already open keeps its layout.
    ///
    /// # Errors
    ///
    /// Returns an error when the data is not a font that the font database can load.
    pub fn add_font(&mut self, data: &[u8]) -> Result<u32, Error> {
        let mut fonts = self.fonts.try_borrow_mut().map_err(|_| Error::Busy)?;
        let ids = fonts.add_font(data).map_err(Error::Font)?;
        Ok(count(ids.len()))
    }

    /// Adds the pictures of the art page borders in a file of their form
    /// ([`ArtPictures::add`]), and returns how many it added. A page border's side of an art
    /// style whose picture the renderer lacks is not drawn, with a warning. As for the fonts, a
    /// document that is already open keeps its layout.
    ///
    /// # Errors
    ///
    /// Returns an error when the data does not read as art pictures.
    pub fn add_art_pictures(&mut self, data: &[u8]) -> Result<u32, Error> {
        let added = self.art.add(data).map_err(Error::Art)?;
        Ok(count(added))
    }

    /// Loads a `hyph-utf8` `.tex` hyphenation pattern blob into the renderer's patterns for the
    /// language named by BCP-47 `tag` (such as `"it"`, `"nl"`, `"ru"`). As for the fonts, a
    /// document that is already open keeps its layout, and the documents that the renderer
    /// opens later hyphenate that language.
    ///
    /// Returns `Ok(true)` if the patterns were newly loaded, or `Ok(false)` if the renderer
    /// already has patterns of that language.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HyphenationLanguage`] when no hyphenation language has the tag, and
    /// [`Error::Hyphenation`] when `patterns_tex` is too large or contains no `\patterns{...}`
    /// entries.
    pub fn load_hyphenation_language(
        &mut self,
        tag: &str,
        patterns_tex: &str,
    ) -> Result<bool, Error> {
        let language = HyphenationLanguage::of_tag(tag)
            .ok_or_else(|| Error::HyphenationLanguage(tag.to_owned()))?;
        self.hyphenation
            .load(language, patterns_tex)
            .map_err(Error::Hyphenation)
    }

    /// The fonts and the hyphenation patterns that the renderer has now, for a call of a base
    /// tool of `foffice` in a page ([`f_office_cli::call_tool`]), so that the call lays out as the
    /// renderer does. The tools draw no art page borders, as `foffice` draws none.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] while the renderer adds a font.
    pub fn tool_layout(&self) -> Result<f_office_cli::ToolLayout, Error> {
        let fonts = self.fonts.try_borrow().map_err(|_| Error::Busy)?.clone();
        Ok(f_office_cli::ToolLayout::new(
            fonts,
            self.hyphenation.clone(),
        ))
    }

    /// `options` with the renderer's hyphenation patterns in place of their own: the renderer
    /// lays out with its patterns, as with its fonts and its art pictures.
    pub(crate) fn with_patterns(&self, options: &Options) -> Options {
        let mut options = options.clone();
        options.hyphenation_patterns.clone_from(&self.hyphenation);
        options
    }

    /// Lays out a DOCX file into pages for the target of `options`, with the fonts, the art
    /// pictures and the hyphenation patterns that the renderer has now (its patterns replace
    /// those of `options`), and keeps the warnings of what the layout left out or drew in
    /// another way.
    ///
    /// # Errors
    ///
    /// Returns an error when the data is not a DOCX file that F-Office can read.
    pub fn open_docx(&self, docx: &[u8], options: &Options) -> Result<Document, Error> {
        let fonts = self.fonts.try_borrow().map_err(|_| Error::Busy)?;
        let options = self.with_patterns(options);
        let opened = f_office::Document::open_with_art(docx, &fonts, &self.art, &options)
            .map_err(Error::Docx)?;
        Ok(Document {
            laid_out: opened.value,
            warnings: opened.warnings,
            rasterizer: RefCell::new(Rasterizer::with_image_cache_bytes(WASM_IMAGE_CACHE_BYTES)),
        })
    }

    /// Lays out a DOCX file into pages from a random-access byte source (such as browser
    /// `File.slice()` or OPFS) without copying the full archive into memory, with the renderer's
    /// fonts, art pictures and hyphenation patterns, as [`Self::open_docx`] does.
    ///
    /// # Errors
    ///
    /// Returns an error when the source is not a readable DOCX file.
    pub fn open_docx_source(
        &self,
        source: Arc<dyn RandomAccessRead>,
        options: &Options,
    ) -> Result<Document, Error> {
        let fonts = self.fonts.try_borrow().map_err(|_| Error::Busy)?;
        let options = self.with_patterns(options);
        let opened = f_office::Document::open_source_with_art(source, &fonts, &self.art, &options)
            .map_err(Error::Docx)?;
        Ok(Document {
            laid_out: opened.value,
            warnings: opened.warnings,
            rasterizer: RefCell::new(Rasterizer::with_image_cache_bytes(WASM_IMAGE_CACHE_BYTES)),
        })
    }

    /// Begins opening a [`f_office::PreparedDocument`] incrementally, returning a drawable
    /// [`Document`] as soon as Page 1 is ready alongside an optional continuation for remaining
    /// pages.
    ///
    /// # Errors
    ///
    /// Returns an error if layout fails or the font database is busy.
    pub fn begin_open_prepared(
        &self,
        prepared: f_office::PreparedDocument,
    ) -> Result<
        (
            Document,
            Option<f_office::LayoutContinuation>,
            f_office::LayoutProgress,
        ),
        Error,
    > {
        let fonts = self.fonts.try_borrow().map_err(|_| Error::Busy)?;
        let (opened, continuation, progress) =
            f_office::Document::begin_open_prepared(prepared, &fonts, &self.art)
                .map_err(Error::Docx)?;
        let doc = Document {
            laid_out: opened.value,
            warnings: opened.warnings,
            rasterizer: RefCell::new(Rasterizer::with_image_cache_bytes(WASM_IMAGE_CACHE_BYTES)),
        };
        Ok((doc, continuation, progress))
    }

    /// Advances an incremental layout continuation on `document` by up to `max_blocks` body blocks.
    ///
    /// # Errors
    ///
    /// Returns an error if layout fails or the font database is busy.
    pub fn step_document(
        &self,
        document: &mut Document,
        continuation: &mut f_office::LayoutContinuation,
        max_new_pages: Option<usize>,
        max_blocks: usize,
    ) -> Result<f_office::LayoutProgress, Error> {
        let fonts = self.fonts.try_borrow().map_err(|_| Error::Busy)?;
        let mut progress = continuation
            .step(
                &mut document.laid_out,
                &fonts,
                &self.art,
                max_new_pages,
                max_blocks,
            )
            .map_err(Error::Docx)?;
        if let Some(warnings) = progress.warnings.take() {
            document.warnings = warnings;
        }
        Ok(progress)
    }

    /// Fast-forwards an incremental layout continuation to completion on `document`.
    ///
    /// # Errors
    ///
    /// Returns an error if layout fails or the font database is busy.
    pub fn finish_document(
        &self,
        document: &mut Document,
        continuation: f_office::LayoutContinuation,
    ) -> Result<f_office::LayoutProgress, Error> {
        let fonts = self.fonts.try_borrow().map_err(|_| Error::Busy)?;
        let mut progress = continuation
            .finish(&mut document.laid_out, &fonts, &self.art)
            .map_err(Error::Docx)?;
        if let Some(warnings) = progress.warnings.take() {
            document.warnings = warnings;
        }
        Ok(progress)
    }

    /// Returns the fonts that a DOCX file asks for under the target of `options`, reading from
    /// a random-access byte source without copying the full archive into memory or running a
    /// dummy full-document layout pass.
    ///
    /// # Errors
    ///
    /// Returns an error when the source is not a readable DOCX file.
    pub fn fonts_needed_source(
        source: Arc<dyn RandomAccessRead>,
        options: &Options,
    ) -> Result<Vec<FontNeed>, Error> {
        let prepared =
            f_office::PreparedDocument::open_source(source, options).map_err(Error::Docx)?;
        Ok(prepared.font_needs())
    }

    /// Returns the fonts that a DOCX file asks for under the target of `options`, for its text,
    /// for the pieces without text that set the heights of its lines, such as paragraph marks,
    /// and for the text that the layout writes into the balloons of its comments and changes in
    /// any markup mode, each once, with the families that the target tries for each. It scans the parsed
    /// document directly without running a dummy layout pass and needs no fonts of the renderer:
    /// a caller fetches the fonts, adds them, and then opens the document.
    ///
    /// # Errors
    ///
    /// Returns an error when the data is not a DOCX file that F-Office can read.
    pub fn fonts_needed(docx: &[u8], options: &Options) -> Result<Vec<FontNeed>, Error> {
        let prepared = f_office::PreparedDocument::open(docx, options).map_err(Error::Docx)?;
        Ok(prepared.font_needs())
    }

    /// Returns the fonts that the prepared document `prepared` asks for and the renderer's fonts
    /// lack, with, for a character that the face of its slot lacks, the fonts in which the
    /// layout looks for it ([`f_office::PreparedDocument::font_needs_with`]): what a caller
    /// fetches after the fonts of [`Self::fonts_needed`], before it opens the document.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Busy`] when the renderer's fonts are in use.
    pub(crate) fn font_needs_of(
        &self,
        prepared: &f_office::PreparedDocument,
    ) -> Result<Vec<FontNeed>, Error> {
        let fonts = self.fonts.try_borrow().map_err(|_| Error::Busy)?;
        Ok(prepared.font_needs_with(&fonts))
    }
}

/// A document laid out into pages, which draw one at a time: F-Office's document with the
/// warnings of its layout and its own shallow font snapshot.
#[derive(Debug)]
pub struct Document {
    laid_out: f_office::Document,
    warnings: f_office::Warnings,
    rasterizer: RefCell<Rasterizer>,
}

impl Document {
    /// Returns the warnings of the layout: what it left out of the file, or drew in another
    /// way than the file asks.
    #[must_use]
    pub fn warnings(&self) -> &f_office::Warnings {
        &self.warnings
    }

    /// Returns the typed rendering fidelity summary derived from layout font records and warnings.
    #[must_use]
    pub fn fidelity(&self) -> &f_office::FidelityReport {
        self.laid_out.fidelity()
    }

    /// Returns the fonts that the layout looked for and the renderer lacks, each once, with the
    /// families that the target tries for each, as [`Renderer::fonts_needed`] gives them. With
    /// the renderer's fonts the layout looks for more of them than without any font, such as
    /// the fonts in which it looks for a character that a run's font lacks: a caller that adds
    /// the fonts of these needs and opens the document again lays it out as with all its fonts
    /// once the needs give no font that it has not added.
    #[must_use]
    pub fn font_needs(&self) -> Vec<FontNeed> {
        f_office::font_needs(&self.warnings)
    }

    /// Returns the number of pages.
    #[must_use]
    pub fn page_count(&self) -> u32 {
        count(self.laid_out.page_count())
    }

    /// Whether the pages laid out so far draw nothing, as the one page of a new document with
    /// one empty paragraph. The document is empty when this holds once its layout is complete.
    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.laid_out
            .pages()
            .iter()
            .all(|page| page.items().is_empty())
    }

    /// Exports the body text as UTF-8 plain text.
    #[must_use]
    pub fn to_plain_text(&self) -> String {
        self.laid_out.to_plain_text()
    }

    /// Exports the body text as UTF-8 Markdown.
    #[must_use]
    pub fn to_markdown(&self) -> String {
        self.laid_out.to_markdown()
    }

    /// Returns the width and height in pixels of the image that [`Document::render_page`]
    /// draws for page `index` at `dpi` pixels per inch.
    ///
    /// # Errors
    ///
    /// Returns an error when the document has no page at `index`, or when the page cannot be
    /// drawn at this resolution.
    pub fn page_size(&self, index: u32, dpi: u32) -> Result<(u32, u32), Error> {
        f_office_raster::page_size(self.page(index)?, dpi).map_err(Error::Raster)
    }

    /// Draws page `index` at `dpi` pixels per inch as RGBA pixels on a white background, with
    /// the warnings of the images that the drawing left out.
    ///
    /// # Errors
    ///
    /// Returns an error when the document has no page at `index`, or when the page cannot be
    /// drawn at this resolution or would have more than [`f_office_raster::MAX_PIXELS`] pixels.
    pub fn render_page(&self, index: u32, dpi: u32) -> Result<Warned<Pixmap>, Error> {
        let page = self.page(index)?;
        let mut rasterizer = self.rasterizer.try_borrow_mut().map_err(|_| Error::Busy)?;
        rasterizer
            .render_page(page, self.laid_out.fonts(), dpi)
            .map_err(Error::Raster)
    }

    /// Draws only the rectangular pixel tile `region` of page `index` at `dpi` pixels per inch
    /// on a white background, keeping memory proportional to the tile size rather than the full
    /// page.
    ///
    /// # Errors
    ///
    /// Returns an error when the document has no page at `index`, or when the tile cannot be
    /// drawn at this resolution.
    pub fn render_region(
        &self,
        index: u32,
        region: f_office_raster::PixelRegion,
        dpi: u32,
    ) -> Result<Warned<Pixmap>, Error> {
        let page = self.page(index)?;
        let mut rasterizer = self.rasterizer.try_borrow_mut().map_err(|_| Error::Busy)?;
        rasterizer
            .render_region(page, self.laid_out.fonts(), region, dpi)
            .map_err(Error::Raster)
    }

    /// Writes the pages as a PDF file with the renderer's fonts subset and embedded, with the
    /// warnings of the PDF writer ([`f_office::Document::write_pdf`]): each page one PDF page of
    /// the same size, with every glyph at its laid out position.
    ///
    /// # Errors
    ///
    /// Returns an error when the pages cannot be written as PDF.
    pub fn write_pdf(&self) -> Result<f_office::Warned<Vec<u8>>, Error> {
        self.laid_out.write_pdf().map_err(Error::Pdf)
    }

    /// Streams the laid-out pages directly as PDF 1.7 into `writer` without buffering the full
    /// PDF document in memory.
    ///
    /// # Errors
    ///
    /// Returns an error when the pages cannot be written as PDF or writing to `writer` fails.
    pub fn write_pdf_to<W: Write>(&self, writer: &mut W) -> Result<f_office::Warned<()>, Error> {
        self.laid_out.write_pdf_to(writer).map_err(Error::Pdf)
    }

    /// Returns the width and the height in points of every page, in order.
    #[must_use]
    pub fn page_points(&self) -> Vec<(f64, f64)> {
        self.laid_out
            .pages()
            .iter()
            .map(content::page_points)
            .collect()
    }

    /// Returns the text runs of page `index` in painting order, for a text layer: each upright
    /// run with its box and its glyphs. A turned run is left out.
    ///
    /// # Errors
    ///
    /// Returns an error when the document has no page at `index`.
    pub fn text_runs(&self, index: u32) -> Result<Vec<TextRun>, Error> {
        let page = self.page(index)?;
        Ok(content::text_runs(page, self.laid_out.fonts()))
    }

    /// Returns the tracked revisions collected from the document, with laid-out page boxes where
    /// visible under the active markup mode.
    #[must_use]
    pub fn revisions(&self) -> &[Revision] {
        self.laid_out.revisions()
    }

    /// Returns the comments collected from the document, with thread links, resolved state, and
    /// laid-out anchor page boxes.
    #[must_use]
    pub fn comments(&self) -> &[CommentInfo] {
        self.laid_out.comments()
    }

    /// Returns the headings of the body in the order of the document, each with its level, its
    /// text and its first page: the paragraphs that the body's table of contents lists, at the
    /// level that it gives them, or, when it lists none, the paragraphs whose own properties or
    /// styles give them an outline level.
    #[must_use]
    pub fn outline(&self) -> Vec<OutlineEntry> {
        self.laid_out.outline()
    }

    /// Returns the first page, counted from 0, of the body paragraph at `address`: of its own
    /// text block, or else of the body's block that holds it, such as its table, or the
    /// paragraph that anchors its text box. None for a paragraph outside the body, or one
    /// whose block is on no page.
    #[must_use]
    pub fn paragraph_page(&self, address: &Address) -> Option<u32> {
        content::paragraph_page(self.laid_out.text_blocks(), address)
    }

    /// Returns the text map of page `index`: its lines in reading order, each with its story,
    /// its paragraph, its range of the paragraph's text, its line box and its clusters
    /// ([`f_office::Document::text_map`]).
    ///
    /// # Errors
    ///
    /// Returns an error when the document has no page at `index`.
    pub fn text_map(&self, index: u32) -> Result<Vec<TextLine>, Error> {
        let (at, _) = self.page_at(index)?;
        Ok(self.laid_out.text_map(at))
    }

    /// Returns the text maps of the pages `indices`, each as [`Self::text_map`] gives it, from
    /// one read of each story on them ([`f_office::Document::text_maps`]).
    ///
    /// # Errors
    ///
    /// Returns an error when the document has no page at one of `indices`.
    pub fn text_maps(&self, indices: &[u32]) -> Result<Vec<Vec<TextLine>>, Error> {
        let pages = indices
            .iter()
            .map(|&index| self.page_at(index).map(|(at, _)| at))
            .collect::<Result<Vec<usize>, Error>>()?;
        Ok(self.laid_out.text_maps(&pages))
    }

    /// Returns the text of `story` by paragraph ([`f_office::Document::story_text`]).
    #[must_use]
    pub fn story_text(&self, story: TextStory) -> Vec<StoryParagraph> {
        self.laid_out.story_text(story)
    }

    /// Searches all laid-out stories of the document for `query` using the compact text map,
    /// without rasterizing any page.
    #[must_use]
    pub fn search(&self, query: &str, options: SearchOptions) -> Vec<SearchMatch> {
        search::search_document(&self.laid_out, query, options)
    }

    /// Returns the display list of page `index`, which [`Document::render_page`] draws, for a
    /// caller that reads the places of its items, such as the origins of its glyphs.
    ///
    /// # Errors
    ///
    /// Returns an error when the document has no page at `index`.
    pub fn page(&self, index: u32) -> Result<&Page, Error> {
        self.page_at(index).map(|(_, page)| page)
    }

    /// The page at `index`, with the index as the document counts its pages.
    fn page_at(&self, index: u32) -> Result<(usize, &Page), Error> {
        usize::try_from(index)
            .ok()
            .and_then(|at| self.laid_out.page(at).map(|page| (at, page)))
            .ok_or(Error::NoPage {
                index,
                count: self.page_count(),
            })
    }
}

/// The options of a document that JavaScript opens: the target whose ID `target` gives,
/// or the base target without one, as [`Options::default`] has it, and
/// the defaults of the other options. The ID is read here once, where it enters from
/// JavaScript.
///
/// # Errors
///
/// Returns an error when no target has the ID.
pub fn options(target: Option<&str>) -> Result<Options, Error> {
    let mut options = Options::default();
    if let Some(id) = target {
        options.configuration = Configuration::of(id.parse::<Target>().map_err(Error::Target)?);
    }
    Ok(options)
}

/// The options of [`options`] for `target`, with the local date and time that `DATE` and `TIME`
/// fields show: `now`, written as `YYYY-MM-DDTHH:MM:SSZ` with the digits of the local clock,
/// such as the time when Word printed the page that a comparison reads. Without it, the fields
/// show the results stored in the file.
///
/// # Errors
///
/// Returns an error when no target has the ID or `now` is not written in that form.
pub fn options_at(target: Option<&str>, now: Option<&str>) -> Result<Options, Error> {
    let mut options = options(target)?;
    if let Some(text) = now {
        let time = DateTime::parse_utc(text).ok_or_else(|| Error::Time(text.to_owned()))?;
        options.now = Some(time);
    }
    Ok(options)
}

/// The options of [`options_at`] with an optional markup display mode (`no-markup`,
/// `simple-markup`, `all-markup`, or `original`).
///
/// # Errors
///
/// Returns an error when `target`, `now`, or `markup_mode` is invalid.
pub fn options_with_markup(
    target: Option<&str>,
    now: Option<&str>,
    markup_mode: Option<&str>,
) -> Result<Options, Error> {
    let mut options = options_at(target, now)?;
    if let Some(mode) = markup_mode {
        options.markup_mode = crate::review::parse_markup_mode(mode)?;
    }
    Ok(options)
}

/// Converts a count for JavaScript, which reads it as an unsigned 32-bit number.
fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests;
