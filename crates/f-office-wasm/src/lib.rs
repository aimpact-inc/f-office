//! Renders DOCX files in a browser through WebAssembly.
//!
//! [`Renderer`] holds the fonts, [`Renderer::open_docx`] lays out a DOCX file into a
//! [`Document`] for the target of the caller's options, and [`Document::render_page`] draws one
//! page as RGBA pixels with `f-office-raster`. These plain Rust types hold all the logic, and
//! native tests cover them.
//! The JavaScript classes `Renderer`, `Document` and `PageImage` wrap them through
//! `wasm-bindgen` without logic of their own.
//!
//! A browser has no font folder, so the caller passes every font file as bytes.
//! [`Renderer::fonts_needed`] says which fonts a DOCX file asks for before it opens, so that a
//! caller fetches only those. For a viewer, a [`Document`] also gives the sizes of its pages in
//! points, the text runs of a page and the outline of its headings.
//!
//! The base tools of `foffice` run here too, on a host without a file system: `toolNeeds` says
//! what a call needs, `callTool` runs one without fonts, as a server does, and
//! `Renderer.callTool` runs one with the renderer's fonts and hyphenation patterns, as a page
//! does ([`Renderer::tool_layout`]). A call gives the host the HTTP requests that it needs, such
//! as the upload of `report`, and the host gives it their responses.

mod bindings;
mod content;
mod docs_bindings;
mod document;
mod options;
mod review;
mod search;
mod session;
mod source;
mod tool_bindings;

pub use crate::bindings::{
    JsDocument, JsEditResult, JsFontNeed, JsOutlineEntry, JsRenderer, JsSearchMatch, JsTextRun,
    PageImage, apply_edits, redline,
};
pub use crate::content::{OutlineEntry, RunGlyph, TextRun};
pub use crate::docs_bindings::{JsDrawing, JsSession};
pub use crate::document::{Document, Error, Renderer, options, options_at, options_with_markup};
pub use crate::options::{LimitProfile, OpenOptions, options_from_json};
pub use crate::review::{EditedDocx, comments_json, parse_markup_mode, revisions_json};
pub use crate::search::{PageRect, SearchMatch, SearchOptions, SearchRange};
pub use crate::session::{
    Drawing, Session, SessionError, down, fidelity_json, frame_json, handled_json,
};
pub use crate::tool_bindings::{
    JsHttpRequest, JsToolBlock, JsToolCall, JsToolFile, JsToolFiles, JsToolNeeds, JsToolResult,
    call_tool, tool_needs,
};
/// The fonts that a document asks for and that the caller lacks, which
/// [`Renderer::fonts_needed`] and [`Document::font_needs`] give.
pub use f_office::FontNeed;
/// Random-access byte source trait for opening DOCX archives without copying them into memory.
pub use f_office::RandomAccessRead;
/// The text map's types, which [`Document::text_map`] and [`Document::story_text`] give.
pub use f_office::{
    Address, CellPlace, EndHyphen, Length, LineTextEnd, LineTurn, LinkTarget, StoryBookmark,
    StoryLink, StoryParagraph, TextCluster, TextLine, TextStory,
};
/// The turn of a [`LineTurn`].
pub use f_office_paint::Turn;

#[cfg(test)]
mod docs_engine_tests;
#[cfg(test)]
mod testing;
