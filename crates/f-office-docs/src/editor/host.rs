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
    /// Print the document (`Ctrl+P`).
    Print,
    /// Open account menu or sign-in flow.
    Account,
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
    /// Print the document (`Ctrl+P`).
    Print,
    /// Open the host account menu or sign-in flow.
    Account,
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
            Self::Print => HostActionKind::Print,
            Self::Account => HostActionKind::Account,
            Self::OpenUrl { .. } => HostActionKind::OpenUrl,
        }
    }
}

/// Synchronization and agent-activity status displayed in the header sync indicator.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncStatus {
    /// All edits are saved.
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
    /// Whether `HostAction::Account` is supported.
    pub account: bool,
    /// Whether `HostAction::ConnectAgent` is supported.
    pub connect_agent: bool,
    /// Whether `HostAction::OpenDocumentList` is supported.
    pub open_document_list: bool,
    /// Whether `HostAction::Print` is supported.
    pub print: bool,
}

impl Default for HostCapabilities {
    fn default() -> Self {
        Self {
            share: false,
            account: false,
            connect_agent: false,
            open_document_list: true,
            print: true,
        }
    }
}

impl HostCapabilities {
    /// Full web-hosted capabilities (all header actions enabled).
    #[must_use]
    pub const fn web() -> Self {
        Self {
            share: true,
            account: true,
            connect_agent: true,
            open_document_list: true,
            print: true,
        }
    }

    /// Standard native desktop capabilities (no Share/Account unless signed in).
    #[must_use]
    pub const fn desktop() -> Self {
        Self {
            share: false,
            account: false,
            connect_agent: true,
            open_document_list: true,
            print: true,
        }
    }

    /// Returns whether `kind` is supported by this host.
    #[must_use]
    pub const fn supports(&self, kind: HostActionKind) -> bool {
        match kind {
            HostActionKind::Share => self.share,
            HostActionKind::Account => self.account,
            HostActionKind::ConnectAgent => self.connect_agent,
            HostActionKind::OpenDocumentList => self.open_document_list,
            HostActionKind::Print => self.print,
            HostActionKind::NewDocument
            | HostActionKind::OpenFile
            | HostActionKind::RenameDocument
            | HostActionKind::DownloadDocx
            | HostActionKind::ExportPdf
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
