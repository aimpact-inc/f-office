//! Host integration contracts (`DocHost`, `HostAction`, `HostCapabilities`, `SyncStatus`).
//!
//! Each host environment (web shell or native desktop application) implements [`DocHost`] and
//! declares which [`HostActionKind`]s it supports so UI chrome omits unsupported controls.

/// Kind discriminant of [`HostAction`] used for capability negotiation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostActionKind {
    /// Navigate to document list (web) or open file picker (desktop).
    OpenDocumentList,
    /// Create a new blank document (`Ctrl+N`).
    NewDocument,
    /// Open an existing document (`Ctrl+O`).
    OpenFile,
    /// Rename the current document.
    RenameDocument,
    /// Open sharing controls.
    Share,
    /// Open connected AI agents panel/dialog.
    ConnectAgent,
    /// Download or save as `.docx`.
    DownloadDocx,
    /// Export as `.pdf`.
    ExportPdf,
    /// Export as `.docx`.
    ExportDocx,
    /// Export the body text as plain text.
    ExportText,
    /// Export the body text as Markdown.
    ExportMarkdown,
    /// Print the document (`Ctrl+P`).
    Print,
    /// Move the document to the trash of the host's store.
    MoveToTrash,
    /// Close the document.
    CloseDocument,
    /// Show what F-Office is.
    About,
    /// Open an external URL (`Ctrl+click` on hyperlink).
    OpenUrl,
}

/// Action forwarded from the editor chrome or canvas to the hosting shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostAction {
    /// Return to the document list or open the system file picker.
    OpenDocumentList,
    /// Create a new document (`Ctrl+N`).
    NewDocument,
    /// Open a document (`Ctrl+O`).
    OpenFile,
    /// Rename the current document to `title`.
    RenameDocument {
        /// New document title.
        title: String,
    },
    /// Open the host sharing UI.
    Share,
    /// Open the host agent-connection UI.
    ConnectAgent,
    /// Download or Save As `.docx`.
    DownloadDocx,
    /// Export the document as PDF.
    ExportPdf,
    /// Export the document as a `.docx` file.
    ExportDocx,
    /// Export the document's body text as a plain text file.
    ExportText,
    /// Export the document's body text as a Markdown file.
    ExportMarkdown,
    /// Print the document (`Ctrl+P`).
    Print,
    /// Move the document to the trash of the host's store, from which the host can restore it.
    MoveToTrash,
    /// Close the document: the web host goes back to its start, the desktop closes the window.
    CloseDocument,
    /// Show what F-Office is.
    About,
    /// Navigate to an external hyperlink URL.
    OpenUrl {
        /// External target URL.
        url: String,
    },
}

impl HostAction {
    /// Returns the capability discriminant for this action.
    #[must_use]
    pub const fn kind(&self) -> HostActionKind {
        match self {
            Self::OpenDocumentList => HostActionKind::OpenDocumentList,
            Self::NewDocument => HostActionKind::NewDocument,
            Self::OpenFile => HostActionKind::OpenFile,
            Self::RenameDocument { .. } => HostActionKind::RenameDocument,
            Self::Share => HostActionKind::Share,
            Self::ConnectAgent => HostActionKind::ConnectAgent,
            Self::DownloadDocx => HostActionKind::DownloadDocx,
            Self::ExportPdf => HostActionKind::ExportPdf,
            Self::ExportDocx => HostActionKind::ExportDocx,
            Self::ExportText => HostActionKind::ExportText,
            Self::ExportMarkdown => HostActionKind::ExportMarkdown,
            Self::Print => HostActionKind::Print,
            Self::MoveToTrash => HostActionKind::MoveToTrash,
            Self::CloseDocument => HostActionKind::CloseDocument,
            Self::About => HostActionKind::About,
            Self::OpenUrl { .. } => HostActionKind::OpenUrl,
        }
    }
}

/// Where the document lives and how its saving stands, displayed in the header's sync
/// indicator: a file on this computer, or a document of the host's cloud store (Drive) with its
/// save state and agent activity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncStatus {
    /// A file on this computer that no cloud store keeps.
    Local {
        /// The file's path, `None` for a new document that has no file yet.
        path: Option<String>,
        /// Whether the document has edits that are not written to the file yet.
        modified: bool,
    },
    /// All edits are saved to the cloud store.
    #[default]
    Saved,
    /// Save is currently in flight.
    Saving,
    /// Last save failed; clicking the indicator triggers `EditorCommand::SaveNow`.
    NotSaved {
        /// Optional short error summary.
        reason: Option<String>,
    },
    /// A connected agent applied a document update.
    AgentUpdated {
        /// Display name of the agent that applied the update.
        agent_name: String,
    },
}

/// Feature flags advertised by a [`DocHost`] to govern which chrome controls render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "HostCapabilities exposes independent host feature flags"
)]
pub struct HostCapabilities {
    /// Whether `HostAction::Share` is supported.
    pub share: bool,
    /// Whether `HostAction::ConnectAgent` is supported.
    pub connect_agent: bool,
    /// Whether `HostAction::OpenDocumentList` is supported.
    pub open_document_list: bool,
    /// Whether `HostAction::Print` is supported.
    pub print: bool,
    /// Whether `HostAction::MoveToTrash` is supported: the document is in a store with a trash.
    pub move_to_trash: bool,
}

impl Default for HostCapabilities {
    fn default() -> Self {
        Self {
            share: false,
            connect_agent: false,
            open_document_list: true,
            print: true,
            move_to_trash: false,
        }
    }
}

impl HostCapabilities {
    /// Full web-hosted capabilities (all header actions enabled).
    #[must_use]
    pub const fn web() -> Self {
        Self {
            share: true,
            connect_agent: true,
            open_document_list: true,
            print: true,
            move_to_trash: true,
        }
    }

    /// Standard native desktop capabilities (no Share and no trash of a store).
    #[must_use]
    pub const fn desktop() -> Self {
        Self {
            share: false,
            connect_agent: true,
            open_document_list: true,
            print: true,
            move_to_trash: false,
        }
    }

    /// Returns whether `kind` is supported by this host.
    #[must_use]
    pub const fn supports(&self, kind: HostActionKind) -> bool {
        match kind {
            HostActionKind::Share => self.share,
            HostActionKind::ConnectAgent => self.connect_agent,
            HostActionKind::OpenDocumentList => self.open_document_list,
            HostActionKind::Print => self.print,
            HostActionKind::MoveToTrash => self.move_to_trash,
            HostActionKind::NewDocument
            | HostActionKind::OpenFile
            | HostActionKind::RenameDocument
            | HostActionKind::DownloadDocx
            | HostActionKind::ExportPdf
            | HostActionKind::ExportDocx
            | HostActionKind::ExportText
            | HostActionKind::ExportMarkdown
            | HostActionKind::CloseDocument
            | HostActionKind::About
            | HostActionKind::OpenUrl => true,
        }
    }
}

/// Host abstraction bridging the pure-Rust editor core to web or native desktop shells.
///
/// Implementations must never block on `wasm32` (no `Atomics.wait` or blocking mutex locks).
pub trait DocHost {
    /// Capabilities advertised by this host.
    fn capabilities(&self) -> HostCapabilities;

    /// Current document title shown in the header bar.
    fn document_title(&self) -> &str;

    /// Current sync/save indicator state.
    fn sync_status(&self) -> SyncStatus;

    /// Number of currently connected agents (shown on the Connect Agent badge).
    fn connected_agent_count(&self) -> usize {
        0
    }

    /// Dispatches a [`HostAction`] to the host shell.
    fn send_action(&mut self, action: HostAction);

    /// Persists updated DOCX bytes to the host storage backend.
    ///
    /// # Errors
    ///
    /// Returns a human-readable error message if persistence fails.
    fn save_docx(&mut self, bytes: &[u8]) -> Result<(), String>;
}

/// Headless in-memory [`DocHost`] used in tests and standalone runs.
#[derive(Clone, Debug, Default)]
pub struct NullHost {
    /// Document title.
    pub title: String,
    /// Advertised host capabilities.
    pub capabilities: HostCapabilities,
    /// Current sync status.
    pub sync_status: SyncStatus,
    /// Recorded actions dispatched to this host.
    pub actions: Vec<HostAction>,
    /// Last saved DOCX payload.
    pub last_saved: Option<Vec<u8>>,
}

impl NullHost {
    /// Creates a new [`NullHost`] with the given document title.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            capabilities: HostCapabilities::desktop(),
            sync_status: SyncStatus::Saved,
            actions: Vec::new(),
            last_saved: None,
        }
    }
}

impl DocHost for NullHost {
    fn capabilities(&self) -> HostCapabilities {
        self.capabilities
    }

    fn document_title(&self) -> &str {
        &self.title
    }

    fn sync_status(&self) -> SyncStatus {
        self.sync_status.clone()
    }

    fn send_action(&mut self, action: HostAction) {
        if let HostAction::RenameDocument { ref title } = action {
            self.title.clone_from(title);
        }
        self.actions.push(action);
    }

    fn save_docx(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.last_saved = Some(bytes.to_vec());
        self.sync_status = SyncStatus::Saved;
        Ok(())
    }
}
