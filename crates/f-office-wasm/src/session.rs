//! One open document in the viewer: the engine's document and the viewer core's state of it,
//! with the frames and the opening facts as JSON for the worker.

use std::fmt;
use std::io::Write;
use std::sync::Arc;

use crate::{
    Document, FontNeed, LinkTarget, OpenOptions, OutlineEntry, RandomAccessRead, Renderer,
    StoryLink, TextStory, options_from_json,
};
use f_office_docs::{
    DictionaryError, Down, Frame, Handled, Highlight, HitKind, PagePoint, PointerEvent,
    PointerKind, Rect, SMALLEST, STEPS, ScrollBlock, ShownHighlight, Viewer, Words, Zoom,
};
use serde_json::{Value, json};

/// Why a call of the session fails.
#[derive(Debug)]
pub enum SessionError {
    /// The engine refused the call.
    Engine(crate::Error),
    /// The data is no blob of the word dictionaries.
    Dictionaries(DictionaryError),
    /// The call needs an open document, and none is open.
    NotOpen,
    /// The zoom's kind is none of `fixed`, `fit-width` and `fit-page`.
    Zoom(String),
    /// The pointer's kind is none of `mouse`, `pen` and `touch`, or the hit kind none of
    /// `page`, `gap`, `scroll-bar`, `start-handle` and `end-handle`.
    Input(String),
}

type Error = SessionError;

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Engine(error) => error.fmt(f),
            Self::Dictionaries(error) => error.fmt(f),
            Self::NotOpen => f.write_str("no document is open"),
            Self::Zoom(kind) => write!(f, "{kind:?} is no zoom: use fixed, fit-width or fit-page"),
            Self::Input(name) => write!(
                f,
                "{name:?} is no pointer kind or hit kind: use mouse, pen or touch and page, gap, scroll-bar, start-handle or end-handle"
            ),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<crate::Error> for SessionError {
    fn from(error: crate::Error) -> Self {
        Self::Engine(error)
    }
}

/// A drawn page: its RGBA pixels with their width and height.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drawing {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The pixels, four bytes each, row by row from the top.
    pub pixels: Vec<u8>,
}

/// The fonts and the word segmenter that the viewer has, and the document that it shows.
#[derive(Debug, Default)]
pub struct Session {
    renderer: Renderer,
    words: Words,
    progressive_draft: bool,
    markup_mode: f_office::MarkupMode,
    staged: Option<f_office::PreparedDocument>,
    staged_input: Option<(OpenInput, Option<String>)>,
    open: Option<Open>,
    /// The font files that the session has added, each by its length and a hash of its bytes,
    /// so that a file that it gets again adds no face and costs no layout.
    files: std::collections::HashSet<(usize, u64)>,
}

#[derive(Clone)]
enum OpenInput {
    Bytes(Arc<[u8]>),
    Source(Arc<dyn RandomAccessRead>),
}

impl fmt::Debug for OpenInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bytes(bytes) => f.debug_tuple("Bytes").field(&bytes.len()).finish(),
            Self::Source(_) => f.write_str("Source(..)"),
        }
    }
}

#[derive(Debug)]
struct Open {
    document: Document,
    viewer: Viewer,
    continuation: Option<f_office::LayoutContinuation>,
    input: Option<(OpenInput, Option<String>)>,
    last_blocks_total: usize,
    last_pass: u8,
}

impl Session {
    /// A session with no fonts and no document.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fonts that `docx` asks for under JSON `options_json`, as JSON: a list of objects with
    /// the asked `family`, null for text that names none, and the families `tried` in order.
    ///
    /// # Errors
    ///
    /// Returns an error when `options_json` is invalid or the file cannot be opened.
    pub fn fonts_needed(docx: &[u8], options_json: Option<&str>) -> Result<String, Error> {
        let needs = Renderer::fonts_needed(docx, &options_from_json(options_json)?)?;
        let needs: Vec<Value> = needs.iter().map(font_need).collect();
        Ok(Value::Array(needs).to_string())
    }

    /// The fonts that a random-access DOCX `source` asks for under JSON `options_json`, as JSON,
    /// without copying the whole archive into memory.
    ///
    /// # Errors
    ///
    /// Returns an error when `options_json` is invalid or the source cannot be opened.
    pub fn fonts_needed_source(
        source: Arc<dyn RandomAccessRead>,
        options_json: Option<&str>,
    ) -> Result<String, Error> {
        let needs = Renderer::fonts_needed_source(source, &options_from_json(options_json)?)?;
        let needs: Vec<Value> = needs.iter().map(font_need).collect();
        Ok(Value::Array(needs).to_string())
    }

    /// Enables or disables two-pass progressive drawing (fast 96 DPI draft before `HiDPI`).
    pub fn set_progressive_draft(&mut self, enabled: bool) {
        self.progressive_draft = enabled;
        if let Some(open) = self.open.as_mut() {
            open.viewer.set_progressive_draft(enabled);
        }
    }

    /// Sets the active markup display mode (`no-markup`, `simple-markup`, `all-markup`, or
    /// `original`) and re-lays out any open document in place while preserving scroll state.
    ///
    /// # Errors
    ///
    /// Returns an error when `mode` is unknown or re-layout fails.
    pub fn set_markup_mode(&mut self, mode: &str) -> Result<(), Error> {
        let parsed = crate::review::parse_markup_mode(mode)?;
        self.markup_mode = parsed;
        self.relayout_open().map(drop)
    }

    /// Returns the tracked revisions of the open document as JSON.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotOpen`] when no document is open.
    pub fn revisions(&self) -> Result<String, Error> {
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        Ok(crate::review::revisions_json(open.document.revisions()).to_string())
    }

    /// Returns the comments of the open document as JSON.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotOpen`] when no document is open.
    pub fn comments(&self) -> Result<String, Error> {
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        Ok(crate::review::comments_json(open.document.comments()).to_string())
    }

    fn session_options(
        &self,
        options_json: Option<&str>,
        force_session_markup: bool,
    ) -> Result<f_office::Options, Error> {
        let parsed = OpenOptions::from_json(options_json)?;
        let explicit_markup = parsed.markup_mode.is_some();
        let mut opts = self.renderer.with_patterns(&parsed.into_options()?);
        if force_session_markup || !explicit_markup {
            opts.markup_mode = self.markup_mode;
        }
        Ok(opts)
    }

    /// Adds the faces of a font file and returns how many it added: none when the session
    /// already has the same file. A document that is open keeps its layout until
    /// [`Session::relayout`], so that the faces of several files cost one layout.
    ///
    /// # Errors
    ///
    /// Returns an error when the data is no font.
    pub fn add_font(&mut self, data: &[u8]) -> Result<u32, Error> {
        let file = file_key(data);
        if self.files.contains(&file) {
            return Ok(0);
        }
        let added = self.renderer.add_font(data)?;
        self.files.insert(file);
        Ok(added)
    }

    /// The fonts that the layout of the open document looked for and lacked, as JSON in the
    /// form of [`Session::fonts_needed`], with the styles of the faces that it lacked: the
    /// needs that the session's fonts do not meet, of the pages laid out so far. A caller that
    /// adds files of these needs and calls [`Session::relayout`] lays the document out with
    /// them.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotOpen`] when no document is open.
    pub fn font_needs(&self) -> Result<String, Error> {
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        let needs: Vec<Value> = open.document.font_needs().iter().map(font_need).collect();
        Ok(Value::Array(needs).to_string())
    }

    /// Lays the open document out again, whole, with the session's fonts, such as the faces
    /// added after it opened, and keeps the place that the viewer shows. Returns the facts of
    /// the layout as JSON, as [`Session::finish_layout`] does, with every page of the old and
    /// the new layout invalidated.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotOpen`] when no document is open, and an error when the
    /// layout fails.
    pub fn relayout(&mut self) -> Result<String, Error> {
        let invalidated = self.relayout_open()?;
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        Ok(Self::complete_step_json(open, &invalidated))
    }

    /// Lays the open document out again with the session's fonts and markup mode, and returns
    /// the pages that the viewer must draw again: every page of the old and the new layout.
    fn relayout_open(&mut self) -> Result<Vec<usize>, Error> {
        let Some((input, options_json)) = self.open.as_ref().and_then(|open| open.input.clone())
        else {
            return Ok(Vec::new());
        };
        let opts = self.session_options(options_json.as_deref(), true)?;
        let document = match input {
            OpenInput::Bytes(bytes) => self.renderer.open_docx(&bytes, &opts)?,
            OpenInput::Source(source) => self.renderer.open_docx_source(source, &opts)?,
        };
        let Some(open) = self.open.as_mut() else {
            return Ok(Vec::new());
        };
        let old_count = open.document.page_count() as usize;
        let new_count = document.page_count() as usize;
        let invalidated: Vec<usize> = (0..old_count.max(new_count)).collect();
        let outline = document.outline();
        open.viewer.clear_selection();
        let _ = open.viewer.find("");
        open.viewer
            .sync_pages(document.page_points(), outline, &invalidated);
        for story in TextStory::RUNNING {
            open.viewer
                .set_story_text(story, document.story_text(story));
        }
        open.document = document;
        open.continuation = None;
        Ok(invalidated)
    }

    /// Takes the word dictionaries from `blob` ([`Words::with_dictionaries`]), for the open
    /// document and the ones that it opens later.
    ///
    /// # Errors
    ///
    /// Returns an error when `blob` holds no word dictionaries.
    pub fn add_dictionaries(&mut self, blob: Vec<u8>) -> Result<(), Error> {
        self.words = Words::with_dictionaries(blob).map_err(Error::Dictionaries)?;
        if let Some(open) = self.open.as_mut() {
            open.viewer.set_words(self.words.clone());
        }
        Ok(())
    }

    /// Opens `docx` under JSON `options_json` in place of the open document, and returns as JSON
    /// its `pageCount`, its `outline`, a list of objects with `level`, `text` and `page`, and the
    /// `zoomSteps` of the viewer.
    ///
    /// # Errors
    ///
    /// Returns an error when `options_json` is invalid or the file cannot be opened.
    pub fn open(&mut self, docx: &[u8], options_json: Option<&str>) -> Result<String, Error> {
        let opts = self.session_options(options_json, false)?;
        self.markup_mode = opts.markup_mode;
        let document = self.renderer.open_docx(docx, &opts)?;
        let input = (
            OpenInput::Bytes(Arc::from(docx)),
            options_json.map(str::to_owned),
        );
        Ok(self.finish_open_with(document, None, None, Some(input)))
    }

    /// Opens a random-access DOCX `source` under JSON `options_json` without copying the full
    /// archive into memory, returning the same JSON metadata as [`Session::open`].
    ///
    /// # Errors
    ///
    /// Returns an error when `options_json` is invalid or the source cannot be opened.
    pub fn open_source(
        &mut self,
        source: Arc<dyn RandomAccessRead>,
        options_json: Option<&str>,
    ) -> Result<String, Error> {
        let opts = self.session_options(options_json, false)?;
        self.markup_mode = opts.markup_mode;
        let document = self.renderer.open_docx_source(Arc::clone(&source), &opts)?;
        let input = (OpenInput::Source(source), options_json.map(str::to_owned));
        Ok(self.finish_open_with(document, None, None, Some(input)))
    }

    /// Opens and parses `docx` once under JSON `options_json`, stages it on the session for
    /// [`Session::begin_open_staged`], and returns its font needs as JSON without running a dummy
    /// full-document layout pass.
    ///
    /// # Errors
    ///
    /// Returns an error when `options_json` is invalid or the file cannot be opened.
    pub fn stage_docx(&mut self, docx: &[u8], options_json: Option<&str>) -> Result<String, Error> {
        let opts = self.session_options(options_json, false)?;
        self.markup_mode = opts.markup_mode;
        let prepared = f_office::PreparedDocument::open(docx, &opts).map_err(crate::Error::Docx)?;
        let input = (
            OpenInput::Bytes(Arc::from(docx)),
            options_json.map(str::to_owned),
        );
        Ok(self.store_staged(prepared, input))
    }

    /// Opens and parses a random-access DOCX `source` once under JSON `options_json`, stages it on
    /// the session for [`Session::begin_open_staged`], and returns its font needs as JSON without
    /// running a dummy full-document layout pass.
    ///
    /// # Errors
    ///
    /// Returns an error when `options_json` is invalid or the source cannot be opened.
    pub fn stage_source(
        &mut self,
        source: Arc<dyn RandomAccessRead>,
        options_json: Option<&str>,
    ) -> Result<String, Error> {
        let opts = self.session_options(options_json, false)?;
        self.markup_mode = opts.markup_mode;
        let prepared = f_office::PreparedDocument::open_source(Arc::clone(&source), &opts)
            .map_err(crate::Error::Docx)?;
        let input = (OpenInput::Source(source), options_json.map(str::to_owned));
        Ok(self.store_staged(prepared, input))
    }

    fn store_staged(
        &mut self,
        prepared: f_office::PreparedDocument,
        input: (OpenInput, Option<String>),
    ) -> String {
        let needs: Vec<Value> = prepared.font_needs().iter().map(font_need).collect();
        self.staged = Some(prepared);
        self.staged_input = Some(input);
        Value::Array(needs).to_string()
    }

    /// The fonts that the staged document asks for and the session's fonts lack, as JSON in the
    /// form of [`Session::fonts_needed`], with, for a character that the face of its slot lacks,
    /// the fonts in which the layout looks for it
    /// ([`f_office::PreparedDocument::font_needs_with`]): what a caller adds after the fonts of
    /// the stage, before [`Session::begin_open_staged`], so that the first layout has every face
    /// that it looks for.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotOpen`] when no document is staged.
    pub fn staged_font_needs(&self) -> Result<String, Error> {
        let prepared = self.staged.as_ref().ok_or(Error::NotOpen)?;
        let needs = self.renderer.font_needs_of(prepared)?;
        Ok(Value::Array(needs.iter().map(font_need).collect()).to_string())
    }

    /// Begins opening the previously staged document incrementally, laying out Page 1 first and
    /// returning initial metadata with `complete`, `blocksDone`, `blocksTotal`, and `pass`.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is staged or opening fails.
    pub fn begin_open_staged(&mut self) -> Result<String, Error> {
        let prepared = self.staged.take().ok_or(Error::NotOpen)?;
        let input = self.staged_input.take();
        let (document, continuation, progress) = self.renderer.begin_open_prepared(prepared)?;
        Ok(self.finish_open_with(document, continuation, Some(&progress), input))
    }

    /// Advances incremental layout by up to `max_blocks` body blocks, syncing newly completed
    /// pages and outline updates into the viewer.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open or layout fails.
    pub fn step_layout(&mut self, max_blocks: usize) -> Result<String, Error> {
        let open = self.open.as_mut().ok_or(Error::NotOpen)?;
        let Some(mut continuation) = open.continuation.take() else {
            return Ok(Self::complete_step_json(open, &[]));
        };
        let progress =
            self.renderer
                .step_document(&mut open.document, &mut continuation, None, max_blocks)?;
        if !progress.complete {
            open.continuation = Some(continuation);
        }
        Ok(Self::sync_after_step(open, &progress))
    }

    /// Fast-forwards any remaining incremental layout slices on the open document to completion.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open or layout fails.
    pub fn finish_layout(&mut self) -> Result<String, Error> {
        let open = self.open.as_mut().ok_or(Error::NotOpen)?;
        let Some(continuation) = open.continuation.take() else {
            return Ok(Self::complete_step_json(open, &[]));
        };
        let progress = self
            .renderer
            .finish_document(&mut open.document, continuation)?;
        Ok(Self::sync_after_step(open, &progress))
    }

    fn complete_step_json(open: &Open, invalidated: &[usize]) -> String {
        let page_count = open.document.page_count();
        let outline: Vec<Value> = open.viewer.outline().iter().map(outline_entry).collect();
        json!({
            "pageCount": page_count,
            "outline": outline,
            "invalidatedPages": invalidated,
            "complete": true,
            "blocksDone": open.last_blocks_total,
            "blocksTotal": open.last_blocks_total,
            "pass": open.last_pass,
            "empty": open.document.is_empty(),
            "fidelity": fidelity_json(open.document.fidelity()),
        })
        .to_string()
    }

    fn ensure_layout_complete(&mut self) -> Result<(), Error> {
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.continuation.is_some())
        {
            let _ = self.finish_layout()?;
        }
        Ok(())
    }

    fn sync_after_step(open: &mut Open, progress: &f_office::LayoutProgress) -> String {
        open.last_blocks_total = progress.blocks_total;
        open.last_pass = progress.pass;
        let outline = open.document.outline();
        let outline_json: Vec<Value> = outline.iter().map(outline_entry).collect();
        open.viewer.sync_pages(
            open.document.page_points(),
            outline,
            &progress.invalidated_pages,
        );
        for story in TextStory::RUNNING {
            open.viewer
                .set_story_text(story, open.document.story_text(story));
        }
        let fidelity = progress
            .complete
            .then(|| fidelity_json(open.document.fidelity()));
        json!({
            "pageCount": progress.page_count,
            "outline": outline_json,
            "invalidatedPages": progress.invalidated_pages,
            "complete": progress.complete,
            "blocksDone": progress.blocks_done,
            "blocksTotal": progress.blocks_total,
            "pass": progress.pass,
            "empty": progress.complete && open.document.is_empty(),
            "fidelity": fidelity,
        })
        .to_string()
    }

    fn finish_open_with(
        &mut self,
        document: Document,
        continuation: Option<f_office::LayoutContinuation>,
        progress: Option<&f_office::LayoutProgress>,
        input: Option<(OpenInput, Option<String>)>,
    ) -> String {
        let outline = document.outline();
        let page_count = document.page_count();
        let blocks_done = progress.map_or(page_count as usize, |p| p.blocks_done);
        let blocks_total = progress.map_or(page_count as usize, |p| p.blocks_total);
        let pass = progress.map_or(1, |p| p.pass);
        let complete = progress.is_none_or(|p| p.complete);
        let fidelity = complete.then(|| fidelity_json(document.fidelity()));
        let facts = json!({
            "pageCount": page_count,
            "outline": outline.iter().map(outline_entry).collect::<Vec<_>>(),
            "zoomSteps": STEPS,
            "smallestZoom": SMALLEST,
            "complete": complete,
            "blocksDone": blocks_done,
            "blocksTotal": blocks_total,
            "pass": pass,
            "empty": complete && document.is_empty(),
            "fidelity": fidelity,
        });
        let mut viewer = Viewer::new(document.page_points(), outline);
        viewer.set_progressive_draft(self.progressive_draft);
        viewer.set_words(self.words.clone());
        for story in TextStory::RUNNING {
            viewer.set_story_text(story, document.story_text(story));
        }
        self.open = Some(Open {
            document,
            viewer,
            continuation,
            input,
            last_blocks_total: blocks_total,
            last_pass: pass,
        });
        facts.to_string()
    }

    /// Typed rendering fidelity summary of the open document, as JSON ([`fidelity_json`]).
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn fidelity(&self) -> Result<String, Error> {
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        Ok(fidelity_json(open.document.fidelity()).to_string())
    }

    /// Gives the viewer the viewport's size in CSS pixels and the device pixel ratio.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn resize(&mut self, width: f64, height: f64, ratio: f64) -> Result<(), Error> {
        self.viewer()?.resize(width, height, ratio);
        Ok(())
    }

    /// Scrolls the viewport's top left corner to `(left, top)`.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn scroll_to(&mut self, left: f64, top: f64) -> Result<(), Error> {
        self.viewer()?.scroll_to(left, top);
        Ok(())
    }

    /// Scrolls the top of page `page`, counted from 0, to the top of the viewport.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn go_to_page(&mut self, page: usize) -> Result<(), Error> {
        let need_more = self.open.as_ref().is_some_and(|open| {
            open.continuation.is_some() && page >= open.document.page_count() as usize
        });
        if need_more {
            self.ensure_layout_complete()?;
        }
        self.viewer()?.go_to_page(page);
        Ok(())
    }

    /// Scrolls to the first line of the outline's heading `index` ([`Viewer::go_to_heading`]),
    /// with the text map of its page.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn go_to_heading(&mut self, index: usize) -> Result<(), Error> {
        let open = self.open.as_mut().ok_or(Error::NotOpen)?;
        let page = (open.viewer.outline().get(index)).map(|entry| entry.page);
        open.give_text(page);
        open.viewer.go_to_heading(index);
        Ok(())
    }

    /// Sets the zoom: `fixed` at `factor`, `fit-width` or `fit-page`, keeping the point at
    /// `anchor` in the viewport, or its middle without one, where it is.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open or the kind is no zoom.
    pub fn set_zoom(
        &mut self,
        kind: &str,
        factor: f64,
        anchor: Option<(f64, f64)>,
    ) -> Result<(), Error> {
        let zoom = match kind {
            "fixed" => Zoom::Fixed(factor),
            "fit-width" => Zoom::FitWidth,
            "fit-page" => Zoom::FitPage,
            other => return Err(Error::Zoom(other.to_owned())),
        };
        self.viewer()?.set_zoom(zoom, anchor);
        Ok(())
    }

    /// Zooms one step in when `inward` is set and one step out when not, as
    /// [`Viewer::zoom_in`] and [`Viewer::zoom_out`] say.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn zoom_step(&mut self, inward: bool, anchor: Option<(f64, f64)>) -> Result<(), Error> {
        let viewer = self.viewer()?;
        if inward {
            viewer.zoom_in(anchor);
        } else {
            viewer.zoom_out(anchor);
        }
        Ok(())
    }

    /// Zooms to `factor` during a zoom gesture, as [`Viewer::gesture_zoom`] says.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn gesture_zoom(&mut self, factor: f64, anchor: Option<(f64, f64)>) -> Result<(), Error> {
        self.viewer()?.gesture_zoom(factor, anchor);
        Ok(())
    }

    /// Ends a zoom gesture, as [`Viewer::end_gesture`] says.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn end_gesture(&mut self) -> Result<(), Error> {
        self.viewer()?.end_gesture();
        Ok(())
    }

    /// Forgets the drawings that the shell was asked for and has not given, so that the next
    /// frame asks again for those that it still needs.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn forget_requests(&mut self) -> Result<(), Error> {
        self.viewer()?.forget_requests();
        Ok(())
    }

    /// What the shell shows now, as JSON ([`frame_json`]), after the viewer has the text maps
    /// of the pages that it shows.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn frame(&mut self) -> Result<String, Error> {
        Ok(frame_json(&self.with_text()?.frame()).to_string())
    }

    /// Takes a raw event of the pointer ([`Viewer::pointer`]).
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn pointer(&mut self, event: PointerEvent) -> Result<Handled, Error> {
        Ok(self.with_text()?.pointer(event))
    }

    /// Selects the whole story of the last press ([`Viewer::select_all`]).
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn select_all(&mut self) -> Result<(), Error> {
        self.viewer()?.select_all();
        Ok(())
    }

    /// Clears the selection.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn clear_selection(&mut self) -> Result<(), Error> {
        self.viewer()?.clear_selection();
        Ok(())
    }

    /// The selected text, as a copy gives it ([`Viewer::selected_text`]).
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn selected_text(&mut self) -> Result<String, Error> {
        Ok(self.viewer()?.selected_text())
    }

    /// Whether the viewport's point `at` lies on a line of text ([`Viewer::over_text`]).
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn over_text(&mut self, at: (f64, f64)) -> Result<bool, Error> {
        Ok(self.with_text()?.over_text(at))
    }

    /// The innermost hyperlink of the text under the viewport's point `at`
    /// ([`Viewer::link_at`]), as JSON: an object with its `target`, either `kind` `external`
    /// with its `address` or `kind` `bookmark` with its `name`, and its `tooltip` or null; null
    /// away from a link.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn link_at(&mut self, at: (f64, f64)) -> Result<String, Error> {
        let link = self.with_text()?.link_at(at);
        Ok(link.map_or(Value::Null, link_json).to_string())
    }

    /// Scrolls to the line where the bookmark `name` starts ([`Viewer::go_to_text`]), as a
    /// link to it goes there: it gives the viewer the text maps from the first page of the
    /// bookmark's body paragraph on, to the page that holds the place, or to the end of the
    /// paragraph's pages, where it goes to the paragraph's first page. Returns whether it
    /// went, which it does not for a bookmark that no story text holds or one outside the body.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn go_to_bookmark(&mut self, name: &str) -> Result<bool, Error> {
        let open = self.open.as_mut().ok_or(Error::NotOpen)?;
        let Some((place, Some(address))) =
            (open.viewer.bookmark(name)).map(|(place, address)| (place, address.cloned()))
        else {
            return Ok(false);
        };
        let Some(first) = open.document.paragraph_page(&address) else {
            return Ok(false);
        };
        // The lines of a paragraph lie on pages that follow each other.
        let mut seen = false;
        for index in first..open.document.page_count() {
            let Ok(page) = usize::try_from(index) else {
                break;
            };
            open.give_text(Some(page));
            if open.viewer.go_to_text(page, place) {
                return Ok(true);
            }
            let here = open.viewer.has_paragraph(page, place);
            if seen && !here {
                break;
            }
            seen |= here;
        }
        open.viewer
            .go_to_page(usize::try_from(first).unwrap_or(usize::MAX));
        Ok(true)
    }

    /// Searches the document for `query` ([`Viewer::find`]), after the viewer has the text map
    /// of every page, so that the matches follow the reading order of all pages. Returns the
    /// number of matches.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn find(&mut self, query: &str) -> Result<usize, Error> {
        self.ensure_layout_complete()?;
        let open = self.open.as_mut().ok_or(Error::NotOpen)?;
        let pages = (0..open.document.page_count()).filter_map(|page| usize::try_from(page).ok());
        open.give_text(pages);
        Ok(open.viewer.find(query))
    }

    /// The reading text of page `page`, counted from 0 ([`Viewer::reading_text`]), after the
    /// viewer has its text map, as JSON: a list of its paragraphs in reading order, each with
    /// its `text` and its outline `level`, from 0 for the top level, or null for a paragraph
    /// that is no heading. Empty for a page that does not exist.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn reading_text(&mut self, page: usize) -> Result<String, Error> {
        let open = self.open.as_mut().ok_or(Error::NotOpen)?;
        open.give_text([page]);
        let paragraphs: Vec<Value> = open
            .viewer
            .reading_text(page)
            .iter()
            .map(|paragraph| json!({ "text": paragraph.text, "level": paragraph.outline_level }))
            .collect();
        Ok(Value::Array(paragraphs).to_string())
    }

    /// The hyperlinks of page `page`, counted from 0 ([`Viewer::page_links`]), after the viewer
    /// has its text map, as JSON: a list in the reading order of the page, each with its
    /// `target` and `tooltip` as [`Session::link_at`] gives them, its `text`, and its `boxes` on
    /// the page, each with its `left`, `top`, `width` and `height` as shares of the page's width
    /// and height. A link to a kind of target that the shell does not know is left out. Empty
    /// for a page that does not exist.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn page_links(&mut self, page: usize) -> Result<String, Error> {
        let open = self.open.as_mut().ok_or(Error::NotOpen)?;
        open.give_text([page]);
        let Some((width, height)) = open.viewer.page_size(page) else {
            return Ok(Value::Array(Vec::new()).to_string());
        };
        let links: Vec<Value> = (open.viewer.page_links(page).iter())
            .filter_map(|shown| {
                let Value::Object(mut link) = link_json(&shown.link) else {
                    return None;
                };
                let boxes = (shown.boxes.iter()).map(|found| {
                    json!({
                        "left": found.left / width,
                        "top": found.top / height,
                        "width": found.width / width,
                        "height": found.height / height,
                    })
                });
                link.insert("text".to_owned(), json!(shown.text));
                link.insert("boxes".to_owned(), boxes.collect());
                Some(Value::Object(link))
            })
            .collect();
        Ok(Value::Array(links).to_string())
    }

    /// Makes the next match current when `forward` is set, and the match before it when not.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn find_step(&mut self, forward: bool) -> Result<(), Error> {
        let viewer = self.viewer()?;
        if forward {
            viewer.find_next();
        } else {
            viewer.find_previous();
        }
        Ok(())
    }

    /// Scrolls so that `place` stands at the viewport's top left corner, as far as the scroll
    /// area lets it.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn show_place(&mut self, page: usize, x: f64, y: f64) -> Result<(), Error> {
        self.viewer()?.show_place(PagePoint { page, x, y });
        Ok(())
    }

    /// Scrolls to `page`, optionally focusing a point-space `rect` using `block` (`start`,
    /// `center`, or `nearest`).
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn scroll_to_rect(
        &mut self,
        page: usize,
        rect: Option<Rect>,
        block: Option<&str>,
    ) -> Result<(), Error> {
        let align = match block {
            Some("start") => ScrollBlock::Start,
            Some("nearest") => ScrollBlock::Nearest,
            _ => ScrollBlock::Center,
        };
        self.viewer()?.scroll_to_rect(page, rect, align);
        Ok(())
    }

    /// Sets caller-supplied highlight items parsed from JSON array `items_json`.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open or `items_json` is invalid JSON.
    pub fn set_highlights(&mut self, items_json: &str) -> Result<(), Error> {
        let parsed: Value =
            serde_json::from_str(items_json).map_err(|err| Error::Input(err.to_string()))?;
        let items = parse_highlights(&parsed)?;
        self.viewer()?.set_highlights(items);
        Ok(())
    }

    /// Clears all highlights, or only those matching `kind`.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open.
    pub fn clear_highlights(&mut self, kind: Option<&str>) -> Result<(), Error> {
        self.viewer()?.clear_highlights(kind);
        Ok(())
    }

    /// Draws page `page` at `dpi` and tells the viewer that the shell holds the drawing.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open, or the page does not exist or cannot be
    /// drawn at this resolution.
    pub fn draw(&mut self, page: u32, dpi: u32) -> Result<Drawing, Error> {
        let drawing = self.print_page(page, dpi)?;
        let index = usize::try_from(page).unwrap_or(usize::MAX);
        self.viewer()?.drawn(index, dpi);
        Ok(drawing)
    }

    /// Draws page `page` at `dpi` for the browser's own Print (**Print copy**), without
    /// telling the viewer, whose drawings for the screen stay as they are.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open, or the page does not exist or cannot be
    /// drawn at this resolution.
    pub fn print_page(&self, page: u32, dpi: u32) -> Result<Drawing, Error> {
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        let image = open.document.render_page(page, dpi)?.value;
        let width = image.width();
        let height = image.height();
        Ok(Drawing {
            width,
            height,
            pixels: image.data().to_vec(),
        })
    }

    /// Writes the open document's pages as a PDF file with the fonts subset and embedded, for
    /// printing: each page one PDF page of the same size, as F-Office draws it.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open, or the pages cannot be written as PDF.
    pub fn pdf(&self) -> Result<Vec<u8>, Error> {
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        Ok(open.document.write_pdf()?.value)
    }

    /// Streams the open document's pages as a PDF directly into `out` without allocating one
    /// contiguous PDF buffer in memory.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open, or the pages cannot be written as PDF.
    pub fn write_pdf_to<W: Write>(&self, mut out: W) -> Result<(), Error> {
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        let _ = open.document.write_pdf_to(&mut out)?;
        Ok(())
    }

    /// Exports the open document's body text as UTF-8 plain text, completing any pending
    /// incremental layout first.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open or layout fails.
    pub fn plain_text(&mut self) -> Result<String, Error> {
        self.ensure_layout_complete()?;
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        Ok(open.document.to_plain_text())
    }

    /// Exports the open document's body text as UTF-8 Markdown, completing any pending
    /// incremental layout first.
    ///
    /// # Errors
    ///
    /// Returns an error when no document is open or layout fails.
    pub fn markdown(&mut self) -> Result<String, Error> {
        self.ensure_layout_complete()?;
        let open = self.open.as_ref().ok_or(Error::NotOpen)?;
        Ok(open.document.to_markdown())
    }

    fn viewer(&mut self) -> Result<&mut Viewer, Error> {
        self.open
            .as_mut()
            .map(|open| &mut open.viewer)
            .ok_or(Error::NotOpen)
    }

    /// The viewer, after it has the text maps of the pages near the viewport.
    fn with_text(&mut self) -> Result<&mut Viewer, Error> {
        let open = self.open.as_mut().ok_or(Error::NotOpen)?;
        open.give_text(open.viewer.near());
        Ok(&mut open.viewer)
    }
}

impl Open {
    /// Gives the viewer the text map of each page of `pages` that it lacks, with the story
    /// text of the page's header, footer, frames and text boxes, from one read of each story.
    /// The body, the footnotes and the endnotes, whose stories run over the pages, have their
    /// story text from the opening.
    fn give_text(&mut self, pages: impl IntoIterator<Item = usize>) {
        let count = self.document.page_count();
        let mut missing: Vec<u32> = pages
            .into_iter()
            .filter(|&page| !self.viewer.has_page_text(page))
            .filter_map(|page| u32::try_from(page).ok())
            .filter(|&index| index < count)
            .collect();
        missing.sort_unstable();
        missing.dedup();
        let Ok(maps) = self.document.text_maps(&missing) else {
            return;
        };
        for (page, lines) in missing.into_iter().zip(maps) {
            let Ok(page) = usize::try_from(page) else {
                continue;
            };
            let mut own: Vec<TextStory> = lines
                .iter()
                .map(|line| line.story)
                .filter(|story| !TextStory::RUNNING.contains(story))
                .collect();
            own.dedup();
            for story in own {
                self.viewer
                    .set_story_text(story, self.document.story_text(story));
            }
            self.viewer.set_page_text(page, &lines);
        }
    }
}

/// A frame as JSON: `area` and `scroll` as pairs, `zoom`, `currentPage`, `pageCount`, the
/// `pages` with their `index`, box and `drawn` resolution or null, the `draw` requests with
/// `page` and `dpi`, the pages to `drop`, the boxes of the `selection` and of each of the
/// `matches`, the carets of the `selectionEnds` as boxes or nulls, the `currentMatch` or null,
/// the `place` at the viewport's top left corner as
/// `page`, `x` and `y` in points or null, and whether the viewer `needsDictionaries`.
#[must_use]
pub fn frame_json(frame: &Frame) -> Value {
    let pages: Vec<Value> = frame
        .pages
        .iter()
        .map(|page| {
            let mut value = rect(&page.place);
            if let Value::Object(fields) = &mut value {
                fields.insert("index".to_owned(), json!(page.index));
                fields.insert("drawn".to_owned(), json!(page.drawn));
            }
            value
        })
        .collect();
    let draw: Vec<Value> = frame
        .draw
        .iter()
        .map(|request| json!({ "page": request.page, "dpi": request.dpi }))
        .collect();
    let rects = |boxes: &[Rect]| boxes.iter().map(rect).collect::<Vec<_>>();
    json!({
        "area": [frame.area.0, frame.area.1],
        "scroll": [frame.scroll.0, frame.scroll.1],
        "zoom": frame.zoom,
        "currentPage": frame.current_page,
        "currentHeading": frame.current_heading,
        "pageCount": frame.page_count,
        "pages": pages,
        "draw": draw,
        "drop": frame.drop,
        "selection": rects(&frame.selection),
        "selectionEnds": frame.selection_ends.iter().map(|end| end.as_ref().map(rect)).collect::<Vec<_>>(),
        "matches": frame.matches.iter().map(|boxes| rects(boxes)).collect::<Vec<_>>(),
        "currentMatch": frame.current_match,
        "highlights": frame.highlights.iter().map(highlight_json).collect::<Vec<_>>(),
        "place": frame.place.map(|place| json!({ "page": place.page, "x": place.x, "y": place.y })),
        "needsDictionaries": frame.needs_dictionaries,
    })
}

fn highlight_json(item: &ShownHighlight) -> Value {
    json!({
        "id": item.id,
        "kind": item.kind,
        "color": item.color,
        "left": item.place.left,
        "top": item.place.top,
        "width": item.place.width,
        "height": item.place.height,
    })
}

fn parse_highlight_rect(value: &Value) -> Option<Rect> {
    Some(Rect {
        left: value.get("left")?.as_f64()?,
        top: value.get("top")?.as_f64()?,
        width: value.get("width")?.as_f64()?,
        height: value.get("height")?.as_f64()?,
    })
}

fn parse_highlights(value: &Value) -> Result<Vec<Highlight>, Error> {
    let array = value
        .as_array()
        .ok_or_else(|| Error::Input("highlights must be a JSON array".to_owned()))?;
    let mut out = Vec::with_capacity(array.len());
    for entry in array {
        let Some(page_u64) = entry.get("page").and_then(Value::as_u64) else {
            continue;
        };
        let Ok(page) = usize::try_from(page_u64) else {
            continue;
        };
        let rects = entry
            .get("rects")
            .and_then(Value::as_array)
            .map_or_default(|list| list.iter().filter_map(parse_highlight_rect).collect());
        out.push(Highlight {
            id: entry.get("id").and_then(Value::as_str).map(str::to_owned),
            page,
            rects,
            kind: entry
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("search")
                .to_owned(),
            color: entry
                .get("color")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }
    Ok(out)
}

fn rect(rect: &Rect) -> Value {
    json!({ "left": rect.left, "top": rect.top, "width": rect.width, "height": rect.height })
}

/// The key by which a session knows a font file that it added: its length and a hash of its
/// bytes.
fn file_key(data: &[u8]) -> (usize, u64) {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    (
        data.len(),
        BuildHasherDefault::<DefaultHasher>::default().hash_one(data),
    )
}

/// A font need as JSON: the family, the families tried and the names of the styles of its faces
/// ([`f_office::FaceStyle::name`]).
fn font_need(need: &FontNeed) -> Value {
    let faces: Vec<&str> = need.faces.iter().map(|style| style.name()).collect();
    json!({ "family": need.family, "tried": need.tried, "faces": faces })
}

fn outline_entry(entry: &OutlineEntry) -> Value {
    json!({ "level": entry.level, "text": entry.text, "page": entry.page })
}

/// A hyperlink as [`Session::link_at`] gives it; null for a kind of target that the shell does
/// not know.
fn link_json(link: &StoryLink) -> Value {
    let target = match &link.target {
        LinkTarget::External(address) => json!({ "kind": "external", "address": address }),
        LinkTarget::Bookmark(name) => json!({ "kind": "bookmark", "name": name }),
        _ => return Value::Null,
    };
    json!({ "target": target, "tooltip": link.tooltip })
}

#[cfg(test)]
mod tests;

/// A press as the shell names it: its `pointer` kind is `mouse`, `pen` or `touch`, and its
/// `hit` kind `page`, `gap`, `scroll-bar`, `start-handle` or `end-handle`; `shift` and
/// `command` say whether Shift and the command key (Ctrl, or Cmd on a Mac) were held.
///
/// # Errors
///
/// Returns an error for another name.
pub fn down(
    at: (f64, f64),
    primary: bool,
    pointer: &str,
    shift: bool,
    command: bool,
    time: f64,
    hit: &str,
) -> Result<PointerEvent, Error> {
    let pointer = match pointer {
        "mouse" => PointerKind::Mouse,
        "pen" => PointerKind::Pen,
        "touch" => PointerKind::Touch,
        _ => return Err(Error::Input(pointer.to_owned())),
    };
    let hit = match hit {
        "page" => HitKind::Page,
        "gap" => HitKind::Gap,
        "scroll-bar" => HitKind::ScrollBar,
        "start-handle" => HitKind::StartHandle,
        "end-handle" => HitKind::EndHandle,
        _ => return Err(Error::Input(hit.to_owned())),
    };
    Ok(PointerEvent::Down(Down {
        at,
        primary,
        pointer,
        shift,
        command,
        time,
        hit,
    }))
}

/// What a pointer event did, as JSON: `{"changed", "ended"}`.
#[must_use]
pub fn handled_json(handled: Handled) -> String {
    json!({ "changed": handled.changed, "ended": handled.ended }).to_string()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FidelityReportDto<'a> {
    level: &'static str,
    fonts: Vec<FontStatusDto<'a>>,
    missing_glyphs: Vec<MissingGlyphGroupDto<'a>>,
    omissions: Vec<OmissionDto<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FontStatusDto<'a> {
    asked: Option<&'a str>,
    used: Option<&'a str>,
    version: Option<&'a str>,
    match_kind: &'static str,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MissingGlyphGroupDto<'a> {
    font: Option<&'a str>,
    block: &'static str,
    block_label: &'static str,
    count: u32,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OmissionDto<'a> {
    kind: &'static str,
    label: &'static str,
    count: u32,
    degraded: bool,
    details: Vec<OmissionDetailDto<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OmissionDetailDto<'a> {
    label: &'a str,
    count: u32,
}

/// Typed rendering fidelity summary as JSON: `{"level", "fonts", "missingGlyphs", "omissions"}`.
#[must_use]
pub fn fidelity_json(report: &f_office::FidelityReport) -> Value {
    let dto = FidelityReportDto {
        level: report.level.as_str(),
        fonts: report
            .fonts
            .iter()
            .map(|font| FontStatusDto {
                asked: font.asked.as_ref().map(f_office::Name::as_str),
                used: font.used.as_ref().map(f_office::Name::as_str),
                version: font.version.as_ref().map(f_office::Name::as_str),
                match_kind: font.match_kind.as_str(),
            })
            .collect(),
        missing_glyphs: report
            .missing_glyphs
            .iter()
            .map(|group| MissingGlyphGroupDto {
                font: group.font.as_ref().map(f_office::Name::as_str),
                block: group.block.kind(),
                block_label: group.block.label(),
                count: group.count,
            })
            .collect(),
        omissions: report
            .omissions
            .iter()
            .map(|omission| OmissionDto {
                kind: omission.kind.as_str(),
                label: omission.kind.label(),
                count: omission.count,
                degraded: omission.degraded(),
                details: omission
                    .details
                    .iter()
                    .map(|detail| OmissionDetailDto {
                        label: detail.label,
                        count: detail.count,
                    })
                    .collect(),
            })
            .collect(),
    };
    serde_json::to_value(dto).unwrap_or(Value::Null)
}
