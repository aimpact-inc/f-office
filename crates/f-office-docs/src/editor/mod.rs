//! Pure-Rust editor session, unified typed commands, and host integration contracts.
//!
//! All editing commands flow through [`EditorSession::dispatch`] (or
//! [`EditorSession::dispatch_with_revision`]), which validates target ranges and opaque-node
//! guards before mutating [`EditableDoc`], maintains cross-story undo/redo with coalesced typing
//! and single-step IME commits, and never uses blocking locks so it runs cleanly on `wasm32`.

pub mod commands;
pub mod host;
pub mod session;
#[cfg(test)]
mod tests;

pub use commands::{
    CommandOutcome, EditorCommand, EditorViewState, ImeComposition, LineSpacingPreset,
    MeasurementUnit, ThemeMode, UiDialog, ZoomLevel,
};
pub use f_office::editable::{
    Alignment, BlockNode, BreakKind, BuiltInStyle, BulletChoice, ClipboardPayload, DocPosition,
    DocRange, EditRefusal, EditableDoc, EditableError, FindMatch, FindQuery, HighlightColor,
    HyperlinkNode, InlineNode, LineSpacing, ListKind, NodeId, NumberingChoice, OpaqueBlockNode,
    OpaqueInlineNode, OpaqueKind, PageOrientation, PageSetup, PaginationFlag, ParagraphNode,
    ParagraphProps, PropertyChange, RunNode, RunProps, SelectionFormat, StoryId, StoryTree,
    TabKind, TabStop, TableCellNode, TableEdit, TableNode, TableRowNode, TrackedRunNode,
    TrackingAuthor, TriState, VerticalAlign, WordCount,
};
pub use host::{DocHost, HostAction, HostActionKind, HostCapabilities, NullHost, SyncStatus};
pub use session::{EditorSession, StoryHeads};

/// Word and character count snapshot type alias for dialog consumers.
pub type WordCounts = WordCount;
