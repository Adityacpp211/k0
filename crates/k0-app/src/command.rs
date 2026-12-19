//! Commands accepted by the application orchestrator.
//!
//! Every user intention (open, edit, save, theme, terminal, session) is a value
//! here. The UI layer translates input into these commands and renders the
//! resulting [`crate::AppEvent`]s; it never reaches into lower layers directly.

use std::path::PathBuf;

use k0_domain::{DocumentId, ParticipantId, Role};
use k0_editor::InputEvent;
use k0_protocol::message::AwarenessUpdate;
use k0_terminal::TerminalId;

/// A request to mutate application state.
#[derive(Debug, Clone)]
pub enum AppCommand {
    OpenWorkspace(PathBuf),
    CloseWorkspace,
    OpenFile(PathBuf),
    OpenRelativeFile(String),
    CloseFile(DocumentId),
    SetActive(DocumentId),
    SaveFile(DocumentId),
    SaveAll,
    Input {
        document: DocumentId,
        event: InputEvent,
    },
    DeleteSelection(DocumentId),
    SetTheme(String),
    OpenTerminal {
        program: Option<String>,
        cols: u16,
        rows: u16,
    },
    WriteTerminal {
        terminal: TerminalId,
        data: Vec<u8>,
    },
    ResizeTerminal {
        terminal: TerminalId,
        cols: u16,
        rows: u16,
    },
    CloseTerminal(TerminalId),
    StartSession {
        document: DocumentId,
        name: String,
        display_name: String,
        role: Role,
    },
    EndSession,
    ApplyRemoteUpdate {
        from: ParticipantId,
        document: DocumentId,
        update: Vec<u8>,
    },
    ApplyAwareness {
        from: ParticipantId,
        update: AwarenessUpdate,
    },
    Shutdown,
}
