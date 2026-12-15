//! The viewer's `wasm-bindgen` bindings: [`JsSession`] and [`JsDrawing`], wrapping [`Session`]
//! and [`Drawing`] in the same WebAssembly module as [`crate::JsRenderer`].

use std::io::Write;
use std::sync::Arc;

use f_office_docs::PointerEvent;
use js_sys::Function;
use wasm_bindgen::prelude::*;

use crate::bindings::js_byte_length;
use crate::session::{Drawing, Session, SessionError, down, handled_json};
use crate::source::{ChunkCallbackWriter, JsRandomAccessSource};

/// The viewer's session for JavaScript, as [`Session`] says.
#[wasm_bindgen(js_name = Session)]
#[derive(Debug, Default)]
pub struct JsSession(Session);

#[wasm_bindgen(js_class = Session)]
impl JsSession {
    /// A session with no fonts and no document.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fonts that `docx` asks for under optional JSON `OpenOptions`, as JSON
    /// ([`Session::fonts_needed`]).
    ///
    /// # Errors
    ///
    /// Throws when `options_json` is invalid or the file cannot be opened.
    #[wasm_bindgen(js_name = fontsNeeded)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn fonts_needed(docx: &[u8], options_json: Option<String>) -> Result<String, JsError> {
        Session::fonts_needed(docx, options_json.as_deref()).map_err(js)
    }

    /// The fonts that a random-access DOCX source asks for under optional JSON `OpenOptions`, as
    /// JSON, without copying the whole archive into WASM linear memory
    /// ([`Session::fonts_needed_source`]).
    ///
    /// # Errors
    ///
    /// Throws when `byteLength` or `options_json` is invalid, or the source cannot be opened.
    #[wasm_bindgen(js_name = fontsNeededSource)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes JS closures and optional strings by value"
    )]
    pub fn fonts_needed_source(
        byte_length: f64,
        read_at: Function,
        options_json: Option<String>,
    ) -> Result<String, JsError> {
        let len = js_byte_length(byte_length)?;
        let source = Arc::new(JsRandomAccessSource::new(len, read_at));
        Session::fonts_needed_source(source, options_json.as_deref()).map_err(js)
    }

    /// Enables or disables two-pass progressive drawing (fast 96 DPI draft before `HiDPI`).
    #[wasm_bindgen(js_name = setProgressiveDraft)]
    pub fn set_progressive_draft(&mut self, enabled: bool) {
        self.0.set_progressive_draft(enabled);
    }

    /// Adds the faces of a font file and returns how many it added: none when the session
    /// already has the same file. An open document keeps its layout until
    /// [`JsSession::relayout`].
    ///
    /// # Errors
    ///
    /// Throws when the data is no font.
    #[wasm_bindgen(js_name = addFont)]
    pub fn add_font(&mut self, data: &[u8]) -> Result<u32, JsError> {
        self.0.add_font(data).map_err(js)
    }

    /// The fonts that the layout of the open document looked for and lacked, as JSON in the
    /// form of `fontsNeeded`, with the styles of the faces that it lacked.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = fontNeeds)]
    pub fn font_needs(&self) -> Result<String, JsError> {
        self.0.font_needs().map_err(js)
    }

    /// Lays the open document out again, whole, with the session's fonts, and returns the facts
    /// of the layout as JSON, as `finishLayout` does, with every page invalidated.
    ///
    /// # Errors
    ///
    /// Throws when no document is open or the layout fails.
    pub fn relayout(&mut self) -> Result<String, JsError> {
        self.0.relayout().map_err(js)
    }

    /// Takes the ICU4X word dictionaries from an external postcard data blob, for the open
    /// document and the ones that it opens later.
    ///
    /// # Errors
    ///
    /// Throws when the data holds no word dictionaries.
    #[wasm_bindgen(js_name = addDictionaries)]
    pub fn add_dictionaries(&mut self, blob: Vec<u8>) -> Result<(), JsError> {
        self.0.add_dictionaries(blob).map_err(js)
    }

    /// Opens and parses `docx` once under optional JSON `OpenOptions`, stages it on the session
    /// for [`JsSession::begin_open_staged`], and returns its font needs as JSON without running a
    /// dummy layout pass.
    ///
    /// # Errors
    ///
    /// Throws when `options_json` is invalid or the file cannot be opened.
    #[wasm_bindgen(js_name = stageDocx)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn stage_docx(
        &mut self,
        docx: &[u8],
        options_json: Option<String>,
    ) -> Result<String, JsError> {
        self.0.stage_docx(docx, options_json.as_deref()).map_err(js)
    }

    /// Opens and parses a random-access DOCX source once under optional JSON `OpenOptions`,
    /// stages it on the session for [`JsSession::begin_open_staged`], and returns its font needs
    /// as JSON without running a dummy layout pass.
    ///
    /// # Errors
    ///
    /// Throws when `byteLength` or `options_json` is invalid, or the source cannot be opened.
    #[wasm_bindgen(js_name = stageSource)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes JS closures and optional strings by value"
    )]
    pub fn stage_source(
        &mut self,
        byte_length: f64,
        read_at: Function,
        options_json: Option<String>,
    ) -> Result<String, JsError> {
        let len = js_byte_length(byte_length)?;
        let source = Arc::new(JsRandomAccessSource::new(len, read_at));
        self.0
            .stage_source(source, options_json.as_deref())
            .map_err(js)
    }

    /// The fonts that the staged document asks for and the session's fonts lack, as JSON in the
    /// form of `fontsNeeded`, with the fonts in which the layout looks for a character that the
    /// face of its slot lacks: what a caller adds before `beginOpenStaged`.
    ///
    /// # Errors
    ///
    /// Throws when no document is staged.
    #[wasm_bindgen(js_name = stagedFontNeeds)]
    pub fn staged_font_needs(&self) -> Result<String, JsError> {
        self.0.staged_font_needs().map_err(js)
    }

    /// Begins opening the previously staged document incrementally, laying out Page 1 first.
    ///
    /// # Errors
    ///
    /// Throws when no document is staged or opening fails.
    #[wasm_bindgen(js_name = beginOpenStaged)]
    pub fn begin_open_staged(&mut self) -> Result<String, JsError> {
        self.0.begin_open_staged().map_err(js)
    }

    /// Advances incremental layout by up to `maxBlocks` body blocks and returns updated page
    /// count, outline, invalidated pages, and completion progress as JSON.
    ///
    /// # Errors
    ///
    /// Throws when no document is open or layout fails.
    #[wasm_bindgen(js_name = stepLayout)]
    pub fn step_layout(&mut self, max_blocks: u32) -> Result<String, JsError> {
        let blocks = usize::try_from(max_blocks).unwrap_or(usize::MAX);
        self.0.step_layout(blocks).map_err(js)
    }

    /// Fast-forwards any remaining incremental layout slices to completion.
    ///
    /// # Errors
    ///
    /// Throws when no document is open or layout fails.
    #[wasm_bindgen(js_name = finishLayout)]
    pub fn finish_layout(&mut self) -> Result<String, JsError> {
        self.0.finish_layout().map_err(js)
    }

    /// Opens `docx` under optional JSON `OpenOptions`, and returns its page count and outline as
    /// JSON ([`Session::open`]).
    ///
    /// # Errors
    ///
    /// Throws when `options_json` is invalid or the file cannot be opened.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn open(&mut self, docx: &[u8], options_json: Option<String>) -> Result<String, JsError> {
        self.0.open(docx, options_json.as_deref()).map_err(js)
    }

    /// Opens a random-access DOCX source under optional JSON `OpenOptions` without copying the
    /// full archive into WASM linear memory ([`Session::open_source`]).
    ///
    /// # Errors
    ///
    /// Throws when `byteLength` or `options_json` is invalid, or the source cannot be opened.
    #[wasm_bindgen(js_name = openSource)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes JS closures and optional strings by value"
    )]
    pub fn open_source(
        &mut self,
        byte_length: f64,
        read_at: Function,
        options_json: Option<String>,
    ) -> Result<String, JsError> {
        let len = js_byte_length(byte_length)?;
        let source = Arc::new(JsRandomAccessSource::new(len, read_at));
        self.0
            .open_source(source, options_json.as_deref())
            .map_err(js)
    }

    /// Gives the viewer the viewport's size in CSS pixels and the device pixel ratio.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    pub fn resize(&mut self, width: f64, height: f64, ratio: f64) -> Result<(), JsError> {
        self.0.resize(width, height, ratio).map_err(js)
    }

    /// Scrolls the viewport's top left corner to `(left, top)`.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = scrollTo)]
    pub fn scroll_to(&mut self, left: f64, top: f64) -> Result<(), JsError> {
        self.0.scroll_to(left, top).map_err(js)
    }

    /// Scrolls the top of a page, counted from 0, to the top of the viewport.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = goToPage)]
    pub fn go_to_page(&mut self, page: u32) -> Result<(), JsError> {
        let page = usize::try_from(page).unwrap_or(usize::MAX);
        self.0.go_to_page(page).map_err(js)
    }

    /// Scrolls to the first line of a heading of the outline, by its index in the outline, and
    /// makes it the frame's `currentHeading` until the next scroll.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = goToHeading)]
    pub fn go_to_heading(&mut self, index: u32) -> Result<(), JsError> {
        let index = usize::try_from(index).unwrap_or(usize::MAX);
        self.0.go_to_heading(index).map_err(js)
    }

    /// Scrolls a point in points of a page, counted from 0, to the viewport's top left corner,
    /// as the frame's `place` gave it.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = showPlace)]
    pub fn show_place(&mut self, page: u32, x: f64, y: f64) -> Result<(), JsError> {
        let page = usize::try_from(page).unwrap_or(usize::MAX);
        self.0.show_place(page, x, y).map_err(js)
    }

    /// Scrolls to `page`, optionally focusing a point-space rectangle with `block` placement.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = scrollToRect)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen passes optional strings as owned String"
    )]
    pub fn scroll_to_rect(
        &mut self,
        page: u32,
        left: Option<f64>,
        top: Option<f64>,
        width: Option<f64>,
        height: Option<f64>,
        block: Option<String>,
    ) -> Result<(), JsError> {
        let page = usize::try_from(page).unwrap_or(usize::MAX);
        let rect = match (left, top, width, height) {
            (Some(left), Some(top), Some(width), Some(height)) => Some(f_office_docs::Rect {
                left,
                top,
                width,
                height,
            }),
            _ => None,
        };
        self.0
            .scroll_to_rect(page, rect, block.as_deref())
            .map_err(js)
    }

    /// Replaces caller-supplied highlights from a JSON array string.
    ///
    /// # Errors
    ///
    /// Throws when no document is open or JSON is malformed.
    #[wasm_bindgen(js_name = setHighlights)]
    pub fn set_highlights(&mut self, items_json: &str) -> Result<(), JsError> {
        self.0.set_highlights(items_json).map_err(js)
    }

    /// Clears all caller-supplied highlights, or only those matching `kind`.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = clearHighlights)]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen gives an optional JavaScript string only as an owned String"
    )]
    pub fn clear_highlights(&mut self, kind: Option<String>) -> Result<(), JsError> {
        self.0.clear_highlights(kind.as_deref()).map_err(js)
    }

    /// Sets the zoom, `fixed` at `factor`, `fit-width` or `fit-page`, around the anchor or the
    /// viewport's middle ([`Session::set_zoom`]).
    ///
    /// # Errors
    ///
    /// Throws when no document is open or the kind is no zoom.
    #[wasm_bindgen(js_name = setZoom)]
    pub fn set_zoom(
        &mut self,
        kind: &str,
        factor: f64,
        anchor_x: Option<f64>,
        anchor_y: Option<f64>,
    ) -> Result<(), JsError> {
        self.0
            .set_zoom(kind, factor, anchor_x.zip(anchor_y))
            .map_err(js)
    }

    /// Zooms one step in or out around the anchor or the viewport's middle.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = zoomStep)]
    pub fn zoom_step(
        &mut self,
        inward: bool,
        anchor_x: Option<f64>,
        anchor_y: Option<f64>,
    ) -> Result<(), JsError> {
        self.0.zoom_step(inward, anchor_x.zip(anchor_y)).map_err(js)
    }

    /// Zooms to `factor` during a zoom gesture, around the viewport's point at `anchor_x` and
    /// `anchor_y`: the frames ask for no drawing until [`Session::end_gesture`].
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = gestureZoom)]
    pub fn gesture_zoom(
        &mut self,
        factor: f64,
        anchor_x: Option<f64>,
        anchor_y: Option<f64>,
    ) -> Result<(), JsError> {
        self.0
            .gesture_zoom(factor, anchor_x.zip(anchor_y))
            .map_err(js)
    }

    /// Ends a zoom gesture, so that the next frame asks for the drawings at its zoom.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = endGesture)]
    pub fn end_gesture(&mut self) -> Result<(), JsError> {
        self.0.end_gesture().map_err(js)
    }

    /// Forgets the drawings that the worker was asked for and has not drawn.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = forgetRequests)]
    pub fn forget_requests(&mut self) -> Result<(), JsError> {
        self.0.forget_requests().map_err(js)
    }

    /// Typed rendering fidelity summary of the open document, as JSON ([`crate::fidelity_json`]).
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    pub fn fidelity(&self) -> Result<String, JsError> {
        self.0.fidelity().map_err(js)
    }

    /// What the shell shows now, as JSON ([`crate::frame_json`]).
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    pub fn frame(&mut self) -> Result<String, JsError> {
        self.0.frame().map_err(js)
    }

    /// Takes a press at the viewport's point `x`, `y` at `time` milliseconds: whether of the
    /// `primary` button, by a `pointer` of kind `mouse`, `pen` or `touch`, with `shift` and with
    /// the `command` key (Ctrl, or Cmd on a Mac), on a `hit` of kind `page`, `gap`,
    /// `scroll-bar`, `start-handle` or `end-handle`. Returns what it did, as JSON
    /// ([`handled_json`]).
    ///
    /// # Errors
    ///
    /// Throws when no document is open or a kind has another name.
    #[wasm_bindgen(js_name = pointerDown)]
    #[expect(
        clippy::too_many_arguments,
        reason = "wasm-bindgen passes a press's facts to JavaScript as plain arguments"
    )]
    pub fn pointer_down(
        &mut self,
        x: f64,
        y: f64,
        primary: bool,
        pointer: &str,
        shift: bool,
        command: bool,
        time: f64,
        hit: &str,
    ) -> Result<String, JsError> {
        let event = down((x, y), primary, pointer, shift, command, time, hit).map_err(js)?;
        self.pointer(event)
    }

    /// Moves a press's pointer to the viewport's point `x`, `y` at `time` milliseconds, and
    /// returns what it did, as JSON ([`handled_json`]).
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = pointerMove)]
    pub fn pointer_move(&mut self, x: f64, y: f64, time: f64) -> Result<String, JsError> {
        self.pointer(PointerEvent::Move { at: (x, y), time })
    }

    /// Ends a press at the viewport's point `x`, `y` at `time` milliseconds, and returns what
    /// it did, as JSON ([`handled_json`]).
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = pointerUp)]
    pub fn pointer_up(&mut self, x: f64, y: f64, time: f64) -> Result<String, JsError> {
        self.pointer(PointerEvent::Up { at: (x, y), time })
    }

    /// Ends a press that the platform cancelled or whose capture it lost, and returns what it
    /// did, as JSON ([`handled_json`]).
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = pointerCancel)]
    pub fn pointer_cancel(&mut self) -> Result<String, JsError> {
        self.pointer(PointerEvent::Cancel)
    }

    /// Ends a press because the window lost the focus, and returns what it did, as JSON
    /// ([`handled_json`]).
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    pub fn blur(&mut self) -> Result<String, JsError> {
        self.pointer(PointerEvent::Blur)
    }

    /// Selects the whole story of the last press.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = selectAll)]
    pub fn select_all(&mut self) -> Result<(), JsError> {
        self.0.select_all().map_err(js)
    }

    /// Clears the selection.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = clearSelection)]
    pub fn clear_selection(&mut self) -> Result<(), JsError> {
        self.0.clear_selection().map_err(js)
    }

    /// The selected text, as a copy gives it.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = selectedText)]
    pub fn selected_text(&mut self) -> Result<String, JsError> {
        self.0.selected_text().map_err(js)
    }

    /// The innermost hyperlink under the viewport's point `x`, `y`, as JSON: its `target`, an
    /// `external` `address` or a `bookmark` `name`, and its `tooltip`; null away from a link.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = linkAt)]
    pub fn link_at(&mut self, x: f64, y: f64) -> Result<String, JsError> {
        self.0.link_at((x, y)).map_err(js)
    }

    /// Scrolls to the line where the bookmark `name` starts, and returns whether it went.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = goToBookmark)]
    pub fn go_to_bookmark(&mut self, name: &str) -> Result<bool, JsError> {
        self.0.go_to_bookmark(name).map_err(js)
    }

    /// Whether the viewport's point `x`, `y` lies on a line of text.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = overText)]
    pub fn over_text(&mut self, x: f64, y: f64) -> Result<bool, JsError> {
        self.0.over_text((x, y)).map_err(js)
    }

    /// The reading text of a page, counted from 0, as JSON: its paragraphs in reading order,
    /// each with its `text` and its outline `level` or null.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = readingText)]
    pub fn reading_text(&mut self, page: u32) -> Result<String, JsError> {
        let page = usize::try_from(page).unwrap_or(usize::MAX);
        self.0.reading_text(page).map_err(js)
    }

    /// The hyperlinks of a page, counted from 0, as JSON: in reading order, each with its
    /// `target`, `tooltip`, `text` and `boxes`, the boxes as shares of the page's width and
    /// height.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = pageLinks)]
    pub fn page_links(&mut self, page: u32) -> Result<String, JsError> {
        let page = usize::try_from(page).unwrap_or(usize::MAX);
        self.0.page_links(page).map_err(js)
    }

    /// Searches the document for `query`, and returns the number of matches.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    pub fn find(&mut self, query: &str) -> Result<u32, JsError> {
        let count = self.0.find(query).map_err(js)?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Makes the next match current when `forward` is set, and the match before it when not.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = findStep)]
    pub fn find_step(&mut self, forward: bool) -> Result<(), JsError> {
        self.0.find_step(forward).map_err(js)
    }

    /// Writes the open document's pages as a PDF file, for printing.
    ///
    /// # Errors
    ///
    /// Throws when no document is open, or the pages cannot be written as PDF.
    pub fn pdf(&self) -> Result<Vec<u8>, JsError> {
        self.0.pdf().map_err(js)
    }

    /// Streams the open document's pages as a PDF to `onChunk(chunk: Uint8Array)` in bounded
    /// 64 KiB chunks without allocating the full PDF in WASM linear memory.
    ///
    /// # Errors
    ///
    /// Throws when no document is open, or the pages cannot be written as PDF.
    #[wasm_bindgen(js_name = writePdfTo)]
    pub fn write_pdf_to(&self, on_chunk: Function) -> Result<(), JsError> {
        let mut writer = ChunkCallbackWriter::new(on_chunk);
        self.0.write_pdf_to(&mut writer).map_err(js)?;
        writer.flush().map_err(|err| JsError::new(&err.to_string()))
    }

    /// Exports the open document's body text as UTF-8 plain text.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    #[wasm_bindgen(js_name = plainText)]
    pub fn plain_text(&mut self) -> Result<String, JsError> {
        self.0.plain_text().map_err(js)
    }

    /// Exports the open document's body text as UTF-8 Markdown.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    pub fn markdown(&mut self) -> Result<String, JsError> {
        self.0.markdown().map_err(js)
    }

    /// Draws a page at a resolution, and counts the drawing as the shell's.
    ///
    /// # Errors
    ///
    /// Throws when no document is open, or the page does not exist or cannot be drawn.
    pub fn draw(&mut self, page: u32, dpi: u32) -> Result<JsDrawing, JsError> {
        self.0.draw(page, dpi).map(JsDrawing).map_err(js)
    }

    /// Sets the markup display mode (`no-markup`, `simple-markup`, `all-markup`, or `original`)
    /// and re-lays out any open document in place.
    ///
    /// # Errors
    ///
    /// Throws when `mode` is unknown or re-layout fails.
    #[wasm_bindgen(js_name = setMarkupMode)]
    pub fn set_markup_mode(&mut self, mode: &str) -> Result<(), JsError> {
        self.0.set_markup_mode(mode).map_err(js)
    }

    /// Returns the tracked revisions of the open document as JSON.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    pub fn revisions(&self) -> Result<String, JsError> {
        self.0.revisions().map_err(js)
    }

    /// Returns the comments of the open document as JSON.
    ///
    /// # Errors
    ///
    /// Throws when no document is open.
    pub fn comments(&self) -> Result<String, JsError> {
        self.0.comments().map_err(js)
    }

    /// Draws a page at a resolution for the browser's own Print, without counting the
    /// drawing as the shell's.
    ///
    /// # Errors
    ///
    /// Throws when no document is open, or the page does not exist or cannot be drawn.
    #[wasm_bindgen(js_name = printPage)]
    pub fn print_page(&self, page: u32, dpi: u32) -> Result<JsDrawing, JsError> {
        self.0.print_page(page, dpi).map(JsDrawing).map_err(js)
    }
}

/// A drawn page for JavaScript: its width, height and RGBA pixels.
#[wasm_bindgen(js_name = Drawing)]
#[derive(Debug)]
pub struct JsDrawing(Drawing);

#[wasm_bindgen(js_class = Drawing)]
impl JsDrawing {
    /// The width in pixels.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn width(&self) -> u32 {
        self.0.width
    }

    /// The height in pixels.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// The pixels, four bytes each, row by row from the top, as a new array.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn pixels(&self) -> Vec<u8> {
        self.0.pixels.clone()
    }

    /// Consumes and returns the RGBA pixels without cloning inside WebAssembly.
    #[wasm_bindgen(js_name = takePixels)]
    #[must_use]
    pub fn take_pixels(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0.pixels)
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "map_err passes the error by value"
)]
fn js(error: SessionError) -> JsError {
    JsError::new(&error.to_string())
}

impl JsSession {
    fn pointer(&mut self, event: PointerEvent) -> Result<String, JsError> {
        self.0.pointer(event).map(handled_json).map_err(js)
    }
}
