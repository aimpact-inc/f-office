//! The JavaScript API.
//!
//! Each method calls one method of [`Renderer`] or [`Document`] and holds no logic of its own,
//! so the native tests of those types cover the behavior. A Rust error becomes a JavaScript
//! `Error` with the error's chain as its message: its own text, then each cause
//! (`f_office::error_chain`). The doc comments here become the comments in
//! the generated JavaScript and TypeScript files.

use std::sync::Arc;

use f_office_raster::{Pixmap, Warned};
use js_sys::{Function, Uint8ClampedArray};
use wasm_bindgen::prelude::*;

use crate::review::EditedDocx;
use crate::source::{ChunkCallbackWriter, JsRandomAccessSource};
use f_office::FontNeed;

use crate::{Document, Error, OutlineEntry, Renderer, SearchMatch, SearchOptions, TextRun};

/// The JavaScript error of an error: its whole chain, since JavaScript sees only the message.
fn js(error: &Error) -> JsError {
    JsError::new(&f_office::error_chain(error))
}

/// Fonts for rendering. Add the fonts first, then open documents.
#[wasm_bindgen(js_name = Renderer)]
#[derive(Debug, Default)]
pub struct JsRenderer(pub(crate) Renderer);

#[wasm_bindgen(js_class = Renderer)]
impl JsRenderer {
    /// Makes a renderer without fonts.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds every face in an OpenType font or font collection (`.ttf`, `.otf`, `.ttc`, `.otc`)
    /// or WOFF2 webfont (`.woff2` when built with the `woff2` feature), and returns the number
    /// of faces that it added. Full-table WOFF2 preserves exact layout metrics, while
    /// web-subsetted WOFF2 may omit glyphs or OpenType tables. A document that is already open
    /// keeps its layout.
    ///
    /// # Errors
    ///
    /// Throws when the data is not a font that can be loaded.
    #[wasm_bindgen(js_name = addFont)]
    pub fn add_font(&mut self, data: &[u8]) -> Result<u32, JsError> {
        self.0.add_font(data).map_err(|error| js(&error))
    }

    /// Adds the pictures of the art page borders in a file of their form, and returns how many
    /// it added. Without them, a page border's side of an art style, such as `apples`, is not
    /// drawn, with a warning. A document that is already open keeps its layout.
    ///
    /// # Errors
    ///
    /// Throws when the data does not read as art pictures.
    #[wasm_bindgen(js_name = addArtPictures)]
    pub fn add_art_pictures(&mut self, data: &[u8]) -> Result<u32, JsError> {
        self.0.add_art_pictures(data).map_err(|error| js(&error))
    }

    /// Loads a `hyph-utf8` `.tex` hyphenation pattern blob into the renderer for the language
    /// named by BCP-47 `tag` (such as `"it"`, `"nl"`, `"ru"`), returning `true` if newly loaded or
    /// `false` if the renderer already has that language. Documents that the renderer opens
    /// later hyphenate that language; one already open keeps its layout.
    ///
    /// # Errors
    ///
    /// Throws when `tag` is unsupported or `patterns_tex` is too large or contains no patterns.
    #[wasm_bindgen(js_name = loadHyphenationLanguage)]
    pub fn load_hyphenation_language(
        &mut self,
        tag: &str,
        patterns_tex: &str,
    ) -> Result<bool, JsError> {
        self.0
            .load_hyphenation_language(tag, patterns_tex)
            .map_err(|error| js(&error))
    }

    /// Lays out a DOCX file into pages with the fonts added so far, for the Word product whose
    /// pages to reproduce: the target whose ID `target` gives, or the base target without one.
    /// `now`, written as `YYYY-MM-DDTHH:MM:SSZ` with the digits of the local clock, is the date
    /// and time that date fields show; without it they show the results stored in the file.
    ///
    /// # Errors
    ///
    /// Throws when no target has the ID, `now` is not written in that form, or the data is not
    /// a DOCX file that can be read.
    #[wasm_bindgen(js_name = openDocx)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn open_docx(
        &self,
        docx: &[u8],
        target: Option<String>,
        now: Option<String>,
        markup_mode: Option<String>,
    ) -> Result<JsDocument, JsError> {
        crate::document::options_with_markup(
            target.as_deref(),
            now.as_deref(),
            markup_mode.as_deref(),
        )
        .and_then(|options| self.0.open_docx(docx, &options))
        .map(JsDocument)
        .map_err(|error| js(&error))
    }

    /// Lays out a DOCX file into pages using constrained mobile/browser resource limits
    /// (`f_office::Limits::mobile()`) so oversized or hostile files fail cleanly instead of
    /// exhausting tab memory.
    ///
    /// # Errors
    ///
    /// Throws when no target has the ID, `now` is malformed, or the DOCX file breaks mobile
    /// limits or cannot be read.
    #[wasm_bindgen(js_name = openDocxMobile)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn open_docx_mobile(
        &self,
        docx: &[u8],
        target: Option<String>,
        now: Option<String>,
        markup_mode: Option<String>,
    ) -> Result<JsDocument, JsError> {
        crate::document::options_with_markup(
            target.as_deref(),
            now.as_deref(),
            markup_mode.as_deref(),
        )
        .and_then(|mut options| {
            options.limits = f_office::Limits::mobile();
            self.0.open_docx(docx, &options)
        })
        .map(JsDocument)
        .map_err(|error| js(&error))
    }

    /// Returns the fonts that the text of a DOCX file asks for, for the target whose ID
    /// `target` gives or the base target, each with the families that the target tries for it.
    /// It needs no fonts: fetch the first family of each that you can, add it, then open the
    /// document.
    ///
    /// # Errors
    ///
    /// Throws when no target has the ID, or when the data is not a DOCX file that can be read.
    #[wasm_bindgen(js_name = fontsNeeded)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn fonts_needed(docx: &[u8], target: Option<String>) -> Result<Vec<JsFontNeed>, JsError> {
        crate::document::options(target.as_deref())
            .and_then(|options| Renderer::fonts_needed(docx, &options))
            .map(|needs| needs.into_iter().map(JsFontNeed).collect())
            .map_err(|error| js(&error))
    }

    /// Lays out a DOCX file from a JavaScript random-access byte source (`readAt(offset, length)
    /// -> Uint8Array`) without copying the archive into WebAssembly linear memory.
    ///
    /// # Errors
    ///
    /// Throws when `byteLength` is invalid, `target`/`now` is invalid, or the DOCX file cannot be
    /// read.
    #[wasm_bindgen(js_name = openDocxSource)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes JS closures and optional strings by value"
    )]
    pub fn open_docx_source(
        &self,
        byte_length: f64,
        read_at: Function,
        target: Option<String>,
        now: Option<String>,
        mobile: Option<bool>,
        markup_mode: Option<String>,
    ) -> Result<JsDocument, JsError> {
        let len = js_byte_length(byte_length)?;
        let source = Arc::new(JsRandomAccessSource::new(len, read_at));
        crate::document::options_with_markup(
            target.as_deref(),
            now.as_deref(),
            markup_mode.as_deref(),
        )
        .and_then(|mut options| {
            if mobile == Some(true) {
                options.limits = f_office::Limits::mobile();
            }
            self.0.open_docx_source(source, &options)
        })
        .map(JsDocument)
        .map_err(|error| js(&error))
    }

    /// Returns the fonts that a DOCX file asks for, reading lazily from a JavaScript random-access
    /// byte source (`readAt(offset, length) -> Uint8Array`) without copying the archive into WASM
    /// linear memory.
    ///
    /// # Errors
    ///
    /// Throws when `byteLength` is invalid, `target` is unknown, or the DOCX file cannot be read.
    #[wasm_bindgen(js_name = fontsNeededSource)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes JS closures and optional strings by value"
    )]
    pub fn fonts_needed_source(
        byte_length: f64,
        read_at: Function,
        target: Option<String>,
    ) -> Result<Vec<JsFontNeed>, JsError> {
        let len = js_byte_length(byte_length)?;
        let source = Arc::new(JsRandomAccessSource::new(len, read_at));
        crate::document::options(target.as_deref())
            .and_then(|options| Renderer::fonts_needed_source(source, &options))
            .map(|needs| needs.into_iter().map(JsFontNeed).collect())
            .map_err(|error| js(&error))
    }

    /// Lays out a DOCX file into pages using a single JSON `OpenOptions` payload (`target`,
    /// `now`, `limits`, `markupMode`, `installedFonts`).
    ///
    /// # Errors
    ///
    /// Throws when `options_json` is invalid or the DOCX file cannot be read.
    #[wasm_bindgen(js_name = openDocxWithOptions)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn open_docx_with_options(
        &self,
        docx: &[u8],
        options_json: Option<String>,
    ) -> Result<JsDocument, JsError> {
        crate::options::options_from_json(options_json.as_deref())
            .and_then(|options| self.0.open_docx(docx, &options))
            .map(JsDocument)
            .map_err(|error| js(&error))
    }

    /// Lays out a DOCX file from a JavaScript random-access byte source using a single JSON
    /// `OpenOptions` payload (`target`, `now`, `limits`, `markupMode`, `installedFonts`).
    ///
    /// # Errors
    ///
    /// Throws when `byteLength` or `options_json` is invalid, or the DOCX file cannot be read.
    #[wasm_bindgen(js_name = openDocxSourceWithOptions)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes JS closures and optional strings by value"
    )]
    pub fn open_docx_source_with_options(
        &self,
        byte_length: f64,
        read_at: Function,
        options_json: Option<String>,
    ) -> Result<JsDocument, JsError> {
        let len = js_byte_length(byte_length)?;
        let source = Arc::new(JsRandomAccessSource::new(len, read_at));
        crate::options::options_from_json(options_json.as_deref())
            .and_then(|options| self.0.open_docx_source(source, &options))
            .map(JsDocument)
            .map_err(|error| js(&error))
    }

    /// Returns the fonts that a DOCX file asks for, configured by a single JSON `OpenOptions`
    /// payload (`target`, `installedFonts`, etc.).
    ///
    /// # Errors
    ///
    /// Throws when `options_json` is invalid or the DOCX file cannot be read.
    #[wasm_bindgen(js_name = fontsNeededWithOptions)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn fonts_needed_with_options(
        docx: &[u8],
        options_json: Option<String>,
    ) -> Result<Vec<JsFontNeed>, JsError> {
        crate::options::options_from_json(options_json.as_deref())
            .and_then(|options| Renderer::fonts_needed(docx, &options))
            .map(|needs| needs.into_iter().map(JsFontNeed).collect())
            .map_err(|error| js(&error))
    }

    /// Returns the fonts that a DOCX file asks for from a JavaScript random-access byte source,
    /// configured by a single JSON `OpenOptions` payload (`target`, `installedFonts`, etc.).
    ///
    /// # Errors
    ///
    /// Throws when `byteLength` or `options_json` is invalid, or the DOCX file cannot be read.
    #[wasm_bindgen(js_name = fontsNeededSourceWithOptions)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes JS closures and optional strings by value"
    )]
    pub fn fonts_needed_source_with_options(
        byte_length: f64,
        read_at: Function,
        options_json: Option<String>,
    ) -> Result<Vec<JsFontNeed>, JsError> {
        let len = js_byte_length(byte_length)?;
        let source = Arc::new(JsRandomAccessSource::new(len, read_at));
        crate::options::options_from_json(options_json.as_deref())
            .and_then(|options| Renderer::fonts_needed_source(source, &options))
            .map(|needs| needs.into_iter().map(JsFontNeed).collect())
            .map_err(|error| js(&error))
    }

    /// Returns the IDs of the targets that `openDocx` and `fontsNeeded` accept.
    #[must_use]
    pub fn targets() -> Vec<String> {
        f_office::Target::all()
            .map(|target| target.to_string())
            .collect()
    }
}

/// A document laid out into pages. Page indexes count from 0.
#[wasm_bindgen(js_name = Document)]
#[derive(Debug)]
pub struct JsDocument(Document);

#[wasm_bindgen(js_class = Document)]
impl JsDocument {
    /// Returns the text of each distinct warning of the layout, such as a font that another font
    /// draws or a picture that the file lacks, once each.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let warnings = self.0.warnings().iter();
        warnings.map(|(warning, _)| warning.to_string()).collect()
    }

    /// Returns the typed rendering fidelity report as JSON ([`crate::fidelity_json`]).
    #[must_use]
    pub fn fidelity(&self) -> String {
        crate::fidelity_json(self.0.fidelity()).to_string()
    }

    /// Returns the fonts that the layout looked for and the renderer lacks, each once, with the
    /// families that the target tries for each. This includes fallback fonts looked up for
    /// characters that the primary fonts lack.
    #[wasm_bindgen(js_name = fontNeeds)]
    #[must_use]
    pub fn font_needs(&self) -> Vec<JsFontNeed> {
        self.0.font_needs().into_iter().map(JsFontNeed).collect()
    }

    /// Returns the number of pages.
    #[wasm_bindgen(js_name = pageCount)]
    #[must_use]
    pub fn page_count(&self) -> u32 {
        self.0.page_count()
    }

    /// Returns the width in pixels of the image that `renderPage` draws at `dpi`.
    ///
    /// # Errors
    ///
    /// Throws when the page does not exist or cannot be drawn at this resolution.
    #[wasm_bindgen(js_name = pageWidth)]
    pub fn page_width(&self, index: u32, dpi: u32) -> Result<u32, JsError> {
        self.0
            .page_size(index, dpi)
            .map(|size| size.0)
            .map_err(|error| js(&error))
    }

    /// Returns the height in pixels of the image that `renderPage` draws at `dpi`.
    ///
    /// # Errors
    ///
    /// Throws when the page does not exist or cannot be drawn at this resolution.
    #[wasm_bindgen(js_name = pageHeight)]
    pub fn page_height(&self, index: u32, dpi: u32) -> Result<u32, JsError> {
        self.0
            .page_size(index, dpi)
            .map(|size| size.1)
            .map_err(|error| js(&error))
    }

    /// Returns the width and the height in points of every page, in order: the width of page 0,
    /// its height, the width of page 1, and so on.
    #[wasm_bindgen(js_name = pageSizes)]
    #[must_use]
    pub fn page_sizes(&self) -> Vec<f64> {
        let sizes = self.0.page_points().into_iter();
        sizes.flat_map(|(width, height)| [width, height]).collect()
    }

    /// Returns the upright text runs of one page in painting order, for a text layer.
    ///
    /// # Errors
    ///
    /// Throws when the page does not exist.
    #[wasm_bindgen(js_name = textRuns)]
    pub fn text_runs(&self, index: u32) -> Result<Vec<JsTextRun>, JsError> {
        self.0
            .text_runs(index)
            .map(|runs| runs.into_iter().map(JsTextRun).collect())
            .map_err(|error| js(&error))
    }

    /// Returns the tracked revisions of the document as JSON.
    #[must_use]
    pub fn revisions(&self) -> String {
        crate::review::revisions_json(self.0.revisions()).to_string()
    }

    /// Returns the threaded comments of the document as JSON.
    #[must_use]
    pub fn comments(&self) -> String {
        crate::review::comments_json(self.0.comments()).to_string()
    }

    /// Returns the headings of the body in the order of the document.
    #[must_use]
    pub fn outline(&self) -> Vec<JsOutlineEntry> {
        self.0.outline().into_iter().map(JsOutlineEntry).collect()
    }

    /// Searches all laid-out stories of the document for `query` over the compact text map
    /// without rasterizing offscreen pages.
    #[must_use]
    pub fn search(
        &self,
        query: &str,
        case_sensitive: Option<bool>,
        whole_word: Option<bool>,
        max_results: Option<u32>,
    ) -> Vec<JsSearchMatch> {
        let options = SearchOptions {
            case_sensitive: case_sensitive.unwrap_or(false),
            whole_word: whole_word.unwrap_or(false),
            max_results,
        };
        self.0
            .search(query, options)
            .into_iter()
            .map(JsSearchMatch)
            .collect()
    }

    /// Draws one page at `dpi` pixels per inch on a white background. A CSS pixel is 1/96 inch,
    /// so a sharp image for the screen uses `96 * devicePixelRatio`.
    ///
    /// # Errors
    ///
    /// Throws when the page does not exist, or cannot be drawn at this resolution.
    #[wasm_bindgen(js_name = renderPage)]
    pub fn render_page(&self, index: u32, dpi: u32) -> Result<PageImage, JsError> {
        self.0
            .render_page(index, dpi)
            .map(PageImage)
            .map_err(|error| js(&error))
    }

    /// Draws only the rectangular pixel tile `(x, y, width, height)` of page `index` at `dpi`
    /// pixels per inch on a white background, keeping memory proportional to the tile size.
    ///
    /// # Errors
    ///
    /// Throws when the page does not exist or the tile cannot be drawn at this resolution.
    #[wasm_bindgen(js_name = renderRegion)]
    pub fn render_region(
        &self,
        index: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> Result<PageImage, JsError> {
        let region = f_office_raster::PixelRegion {
            x,
            y,
            width,
            height,
        };
        self.0
            .render_region(index, region, dpi)
            .map(PageImage)
            .map_err(|error| js(&error))
    }

    /// Writes the laid-out pages as a PDF file with the renderer's fonts subset and embedded.
    ///
    /// # Errors
    ///
    /// Throws when the pages cannot be written as PDF.
    #[wasm_bindgen(js_name = writePdf)]
    pub fn write_pdf(&self) -> Result<Vec<u8>, JsError> {
        self.0
            .write_pdf()
            .map(|pdf| pdf.value)
            .map_err(|error| js(&error))
    }

    /// Exports the laid-out pages as a PDF file respecting the active markup mode (alias of
    /// `writePdf`).
    ///
    /// # Errors
    ///
    /// Throws when the pages cannot be written as PDF.
    #[wasm_bindgen(js_name = exportPdf)]
    pub fn export_pdf(&self) -> Result<Vec<u8>, JsError> {
        self.write_pdf()
    }

    /// Streams the laid-out pages as PDF 1.7 chunks into `onChunk(chunk: Uint8Array)` without
    /// buffering the complete PDF in WebAssembly linear memory, returning distinct PDF warnings.
    ///
    /// # Errors
    ///
    /// Throws when the pages cannot be written as PDF or `onChunk` throws.
    #[wasm_bindgen(js_name = writePdfTo)]
    pub fn write_pdf_to(&self, on_chunk: Function) -> Result<Vec<String>, JsError> {
        let mut writer = ChunkCallbackWriter::new(on_chunk);
        self.0
            .write_pdf_to(&mut writer)
            .map(|warned| {
                warned
                    .warnings
                    .iter()
                    .map(|(warning, _)| warning.to_string())
                    .collect()
            })
            .map_err(|error| js(&error))
    }
}

/// Result of `applyEdits` or `redline`: updated DOCX bytes and distinct warnings.
#[wasm_bindgen(js_name = EditResult)]
#[derive(Debug)]
pub struct JsEditResult(EditedDocx);

#[wasm_bindgen(js_class = EditResult)]
impl JsEditResult {
    /// Returns the updated DOCX package bytes.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn docx(&self) -> Vec<u8> {
        self.0.docx.clone()
    }

    /// Consumes and returns the updated DOCX bytes without cloning inside WebAssembly.
    #[wasm_bindgen(js_name = takeDocx)]
    #[must_use]
    pub fn take_docx(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0.docx)
    }

    /// Distinct warning messages emitted while patching.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        self.0.warnings.clone()
    }
}

/// Applies an atomic JSON edit list (direct, tracked, accept/reject, or comment operations) to a
/// DOCX package and returns the updated DOCX bytes and warnings.
///
/// # Errors
///
/// Throws when the JSON edit list or tracked-changes options cannot be parsed or an operation
/// fails.
#[wasm_bindgen(js_name = applyEdits)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen gives optional JavaScript strings only as owned Strings"
)]
pub fn apply_edits(
    docx: &[u8],
    edits_json: &str,
    author: Option<String>,
    track_changes_json: Option<String>,
) -> Result<JsEditResult, JsError> {
    crate::review::apply_edits(
        docx,
        edits_json,
        author.as_deref(),
        track_changes_json.as_deref(),
    )
    .map(JsEditResult)
    .map_err(|error| js(&error))
}

/// Computes a deterministic tracked-change redline DOCX from `originalDocx` to `revisedDocx`.
///
/// # Errors
///
/// Throws when either DOCX package cannot be read or diffing fails.
#[wasm_bindgen]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen gives optional JavaScript strings only as owned Strings"
)]
pub fn redline(
    original_docx: &[u8],
    revised_docx: &[u8],
    author: &str,
    date: Option<String>,
    enable_in_settings: Option<bool>,
) -> Result<JsEditResult, JsError> {
    crate::review::redline(
        original_docx,
        revised_docx,
        author,
        date.as_deref(),
        enable_in_settings.unwrap_or(false),
    )
    .map(JsEditResult)
    .map_err(|error| js(&error))
}

/// Converts a non-negative finite JS integer byte length to `u64`.
pub(crate) fn js_byte_length(byte_length: f64) -> Result<u64, JsError> {
    if !byte_length.is_finite() || byte_length < 0.0 || byte_length.fract() != 0.0 {
        return Err(JsError::new("byteLength must be a non-negative integer"));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "validated finite, non-negative, integral f64"
    )]
    Ok(byte_length as u64)
}

/// One drawn page: RGBA pixels with their width and height, and the warnings of the drawing.
#[wasm_bindgen]
#[derive(Debug)]
pub struct PageImage(Warned<Pixmap>);

#[wasm_bindgen]
impl PageImage {
    /// Width in pixels.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn width(&self) -> u32 {
        self.0.value.width()
    }

    /// Height in pixels.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn height(&self) -> u32 {
        self.0.value.height()
    }

    /// Returns the text of each distinct warning of the drawing, such as an image that does not
    /// decode, once each.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let warnings = self.0.warnings.iter();
        warnings.map(|(warning, _)| warning.to_string()).collect()
    }

    /// The pixels as RGBA bytes, row by row from the top left corner. Each read copies them
    /// once out of WebAssembly memory into a new array, which
    /// `new ImageData(pixels, width, height)` takes without another copy. Read it once, then
    /// call `free()`.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn pixels(&self) -> Uint8ClampedArray {
        Uint8ClampedArray::from(self.0.value.data())
    }
}

/// A font that a document's text asks for and the families that the target tries for it.
#[wasm_bindgen(js_name = FontNeed)]
#[derive(Debug)]
pub struct JsFontNeed(pub(crate) FontNeed);

#[wasm_bindgen(js_class = FontNeed)]
impl JsFontNeed {
    /// The family that the text asks for, or `undefined` for text that names no font.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn family(&self) -> Option<String> {
        self.0.family.clone()
    }

    /// The families that the layout tries for the text, in order.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn tried(&self) -> Vec<String> {
        self.0.tried.clone()
    }

    /// The styles of the faces that the text asks for: "regular", "bold", "italic" or
    /// "bold-italic", each once, in that order.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn faces(&self) -> Vec<String> {
        (self.0.faces.iter())
            .map(|style| style.name().to_owned())
            .collect()
    }
}

/// A run of upright text on a page, in points from the page's top left corner: the box of its
/// glyphs from its font's ascender to its descender, and its glyphs.
#[wasm_bindgen(js_name = TextRun)]
#[derive(Debug)]
pub struct JsTextRun(TextRun);

#[wasm_bindgen(js_class = TextRun)]
impl JsTextRun {
    /// The text that the glyphs show.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn text(&self) -> String {
        self.0.text.clone()
    }

    /// The font size.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn size(&self) -> f64 {
        self.0.size
    }

    /// The left edge of the box.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn left(&self) -> f64 {
        self.0.left
    }

    /// The top edge of the box.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn top(&self) -> f64 {
        self.0.top
    }

    /// The width of the box.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn width(&self) -> f64 {
        self.0.width
    }

    /// The height of the box.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn height(&self) -> f64 {
        self.0.height
    }

    /// The baseline.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn baseline(&self) -> f64 {
        self.0.baseline
    }

    /// The left edge of each glyph's cell, in the order of the text.
    #[wasm_bindgen(getter, js_name = glyphLefts)]
    #[must_use]
    pub fn glyph_lefts(&self) -> Vec<f64> {
        self.0.glyphs.iter().map(|glyph| glyph.left).collect()
    }

    /// The advance of each glyph.
    #[wasm_bindgen(getter, js_name = glyphWidths)]
    #[must_use]
    pub fn glyph_widths(&self) -> Vec<f64> {
        self.0.glyphs.iter().map(|glyph| glyph.width).collect()
    }

    /// The end of each glyph's text in `text`, counted in UTF-16 code units as JavaScript
    /// counts a string's characters.
    #[wasm_bindgen(getter, js_name = glyphEnds)]
    #[must_use]
    pub fn glyph_ends(&self) -> Vec<u32> {
        self.0.utf16_ends()
    }
}

/// A heading of the document's outline.
#[wasm_bindgen(js_name = OutlineEntry)]
#[derive(Debug)]
pub struct JsOutlineEntry(OutlineEntry);

#[wasm_bindgen(js_class = OutlineEntry)]
impl JsOutlineEntry {
    /// The heading's level, from 0 for the top level to 8: the level that the body's table of
    /// contents gives it when the outline follows that table, else its outline level.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn level(&self) -> u8 {
        self.0.level
    }

    /// The heading's text on one line.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn text(&self) -> String {
        self.0.text.clone()
    }

    /// The index of the page of its first line, counted from 0.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn page(&self) -> u32 {
        u32::try_from(self.0.page).unwrap_or(u32::MAX)
    }

    /// The address of its paragraph in the body, such as `p12`.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn address(&self) -> String {
        self.0.address.to_string()
    }
}

/// One search match returned by `Document.search`.
#[wasm_bindgen(js_name = SearchMatch)]
#[derive(Debug)]
pub struct JsSearchMatch(SearchMatch);

#[wasm_bindgen(js_class = SearchMatch)]
impl JsSearchMatch {
    /// Zero-based page index where the match starts.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn page(&self) -> u32 {
        self.0.page
    }

    /// Flat array of highlight rectangles in points on `page`: `[left, top, width, height, ...]`.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn rects(&self) -> Vec<f64> {
        self.0
            .rects
            .iter()
            .flat_map(|r| [r.left, r.top, r.width, r.height])
            .collect()
    }

    /// Zero-based paragraph index in the matched story.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn paragraph(&self) -> u32 {
        self.0.range.paragraph
    }

    /// Start offset in UTF-16 code units within the matched paragraph.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn start(&self) -> u32 {
        self.0.range.start
    }

    /// Exclusive end offset in UTF-16 code units within the matched paragraph.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn end(&self) -> u32 {
        self.0.range.end
    }

    /// Stable paragraph address when present (for example `"p12"`).
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn address(&self) -> Option<String> {
        self.0.range.address.clone()
    }

    /// Surrounding context excerpt from the matched paragraph.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn snippet(&self) -> String {
        self.0.snippet.clone()
    }
}

#[cfg(test)]
mod tests {
    use f_office::Target;

    use super::{JsFontNeed, JsRenderer, JsTextRun};
    use crate::testing::{CARLITO, TWO_PAGES, docx, ink};

    /// Calls every method that runs without a JavaScript host. A thrown error and `pixels` make
    /// JavaScript values, so only a JavaScript host runs them.
    #[test]
    fn wraps_the_rust_api() {
        let mut renderer = JsRenderer::new();
        assert_eq!(renderer.add_font(CARLITO).unwrap(), 1);
        let document = renderer
            .open_docx(&docx(TWO_PAGES), None, None, None)
            .unwrap();
        assert_eq!(document.page_count(), 2);
        assert_eq!(document.page_width(1, 144).unwrap(), 400);
        assert_eq!(document.page_height(1, 144).unwrap(), 600);
        let image = document.render_page(1, 96).unwrap();
        assert_eq!((image.width(), image.height()), (266, 400));
        assert!(ink(&image.0.value) > 0);
        assert_eq!(image.warnings(), Vec::<String>::new());
    }

    /// The viewer's calls give the sizes, text runs and outline of the Rust API, and the fonts
    /// that a document needs.
    #[test]
    fn wraps_the_viewer_api() {
        let mut renderer = JsRenderer::new();
        renderer.add_font(CARLITO).unwrap();
        let document = renderer
            .open_docx(&docx(TWO_PAGES), None, None, None)
            .unwrap();
        assert_eq!(document.page_sizes().len(), 4);
        let runs = document.text_runs(1).unwrap();
        let texts: Vec<String> = runs.iter().map(JsTextRun::text).collect();
        assert_eq!(texts, ["Two"]);
        assert!(runs.iter().all(|run| run.glyph_ends() == [1, 2, 3]));
        assert!(document.outline().is_empty());
        let needs = JsRenderer::fonts_needed(&docx(TWO_PAGES), None).unwrap();
        let families: Vec<Option<String>> = needs.iter().map(JsFontNeed::family).collect();
        assert_eq!(families, [Some("Calibri".to_owned())]);
    }

    /// The bindings expose the built-in target list, per-document missing fonts, and PDF output.
    #[test]
    fn exposes_targets_font_needs_and_pdf_export() {
        let mut renderer = JsRenderer::new();
        renderer.add_font(CARLITO).unwrap();
        let document = renderer
            .open_docx(&docx(TWO_PAGES), None, None, None)
            .unwrap();
        assert!(document.font_needs().is_empty());
        let pdf = document.write_pdf().unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let targets = JsRenderer::targets();
        assert_eq!(
            targets,
            Target::all().map(|t| t.to_string()).collect::<Vec<_>>()
        );
    }

    /// Viewport tiles render at the requested pixel dimensions and mobile limits open valid files.
    #[test]
    fn renders_viewport_tiles_and_opens_with_mobile_limits() {
        let mut renderer = JsRenderer::new();
        renderer.add_font(CARLITO).unwrap();
        let mobile = renderer
            .open_docx_mobile(&docx(TWO_PAGES), None, None, None)
            .unwrap();
        assert_eq!(mobile.page_count(), 2);
        let tile = mobile.render_region(0, 10, 10, 40, 40, 96).unwrap();
        assert_eq!((tile.width(), tile.height()), (40, 40));
    }

    /// Whole-document search finds text across pages over the text map without rendering pages.
    #[test]
    fn searches_across_pages() {
        let mut renderer = JsRenderer::new();
        renderer.add_font(CARLITO).unwrap();
        let document = renderer
            .open_docx(&docx(TWO_PAGES), None, None, None)
            .unwrap();

        let hits = document.search("two", None, None, None);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page(), 1);
        assert_eq!(hits[0].start(), 4);
        assert_eq!(hits[0].end(), 7);
        assert_eq!(hits[0].snippet(), "One Two");
        let rects = hits[0].rects();
        assert_eq!(rects.len(), 4);
        assert!(rects[2] > 0.0 && rects[3] > 0.0);
    }

    /// Search respects case sensitivity, whole-word boundaries, and result limits.
    #[test]
    fn search_respects_options() {
        let mut renderer = JsRenderer::new();
        renderer.add_font(CARLITO).unwrap();
        let document = renderer
            .open_docx(&docx(TWO_PAGES), None, None, None)
            .unwrap();

        assert!(document.search("two", Some(true), None, None).is_empty());
        assert_eq!(document.search("Two", Some(true), None, None).len(), 1);
        assert!(document.search("Tw", None, Some(true), None).is_empty());
        assert_eq!(document.search("Two", None, Some(true), None).len(), 1);
        assert_eq!(document.search("o", None, None, Some(1)).len(), 1);
        assert_eq!(document.search("o", None, None, None).len(), 2);
    }

    /// A document opens for the target whose ID JavaScript gives, as the Rust API opens it with
    /// the options of that target.
    #[test]
    fn opens_for_the_target_that_javascript_names() {
        let mut renderer = JsRenderer::new();
        renderer.add_font(CARLITO).unwrap();
        for target in Target::all() {
            let id = target.to_string();
            let named = renderer.open_docx(&docx(TWO_PAGES), Some(id.clone()), None, None);
            let options = crate::document::options(Some(&id)).unwrap();
            let own = renderer.0.open_docx(&docx(TWO_PAGES), &options).unwrap();
            let pages = named.map(|document| document.page_count()).ok();
            assert_eq!(pages, Some(own.page_count()), "{target}");
        }
    }
}
