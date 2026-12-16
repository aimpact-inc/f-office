//! The editor session, its typed commands and the contracts of its host.
//!
//! Every command goes through [`EditorSession::dispatch`] (or
//! [`EditorSession::dispatch_with_revision`]). A command that changes the document is one
//! transaction of the document's source, whose history gives undo and redo; typed text joins
//! one step of the history, and a composition of an input method ends as one step. The session
//! takes no lock, so that it runs on `wasm32` as it runs natively.

pub mod commands;
pub mod host;
mod layout_host;
mod refusal;
mod selection;
pub mod session;
pub mod source;
#[cfg(test)]
mod tests;
mod words;

pub use commands::{
    BORDER_PEN_WIDTHS, BorderPen, BulletChoice, CommandOutcome, EditorCommand, EditorCommandKind,
    EditorViewState, ImeComposition, LineSpacingPreset, MeasurementUnit, NumberingChoice,
    PaginationFlag, TableEdit, ThemeMode, UiDialog, ZoomLevel,
};
pub use host::{DocHost, HostAction, HostActionKind, HostCapabilities, NullHost, SyncStatus};
pub use layout_host::LayoutHost;
pub use refusal::EditRefusal;
pub use selection::Selection;
pub use session::{EditorSession, OpenError};
pub use source::SourceHost;
