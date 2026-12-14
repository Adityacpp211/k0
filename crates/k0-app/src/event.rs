//! Events emitted by the application as a consequence of commands or of
//! asynchronous activity (terminals, collaboration peers).

use k0_domain::{DocumentId, FileUri, LanguageId, ParticipantId, Selection, SessionId, TextEdit};
use k0_language::HighlightSpan;
use k0_protocol::message::AwarenessUpdate;
use k0_terminal::TerminalId;

/// A state change the UI (or a transport adapter) should observe.
#[derive(Debug, Clone)]
pub enum AppEvent {
    WorkspaceOpened {
        workspace_id: k0_domain::WorkspaceId,
        root: String,
        entry_count: usize,
    },
    WorkspaceClosed,
    FileOpened {
        document_id: DocumentId,
        uri: FileUri,
        language: LanguageId,
        already_open: bool,
    },
    FileClosed {
        document_id: DocumentId,
    },
    ActiveChanged {
        document_id: Option<DocumentId>,
    },
    DocumentChanged {
        document_id: DocumentId,
        version: u64,
        text_changed: bool,
        selection_changed: bool,
        edit: Option<TextEdit>,
        selection: Selection,
    },
    SyntaxReady {
        document_id: DocumentId,
        spans: Vec<HighlightSpan>,
    },
    FileSaved {
        document_id: DocumentId,
        uri: FileUri,
        version: u64,
    },
    ThemeChanged {
        name: String,
    },
    TerminalOpened {
        terminal_id: TerminalId,
    },
    TerminalOutput {
        terminal_id: TerminalId,
        data: Vec<u8>,
    },
    TerminalExited {
        terminal_id: TerminalId,
        code: i32,
    },
    TerminalClosed {
        terminal_id: TerminalId,
    },
    SessionStarted {
        session_id: SessionId,
        document_id: DocumentId,
        participant_id: ParticipantId,
    },
    SessionEnded,
    PresenceUpdated {
        participants: Vec<AwarenessUpdate>,
    },
    /// A local edit that should be forwarded to collaboration peers.
    DocumentUpdate {
        document_id: DocumentId,
        update: Vec<u8>,
    },
    Closed,
}
