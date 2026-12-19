//! The application orchestrator.
//!
//! `App` owns the long-lived services (workspace, documents, editors, storage,
//! terminals, collaboration session) and exposes a command/event boundary. The
//! UI translates user intent into [`AppCommand`]s and renders [`AppEvent`]s; it
//! never touches a `Document` or the filesystem directly.
//!
//! One terminal channel is created at construction time. The UI drains terminal
//! output with [`App::poll_terminal_events`] on its animation/event loop.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender};

use k0_collab::{client_id_for, CollaborationSession, SharedDocument};
use k0_document::{DocumentService, DocumentStore, DocumentSummary};
use k0_domain::{
    theme::Color, DocumentId, EditOrigin, FileUri, LanguageId, ParticipantId,
    PermissionPolicy, Role, Selection, SessionId, TextEdit, TextRange, Theme,
};
use k0_editor::{Editor, EditorResult, InputEvent};
use k0_language::highlight;
use k0_platform::PtyConfig;
use k0_protocol::message::{AwarenessUpdate, CursorPosition, ParticipantInfo};
use k0_storage::{OpenDocumentRecord, RecentWorkspace, Storage};
use k0_terminal::{TerminalEvent, TerminalId, TerminalManager};
use k0_workspace::Workspace;

use crate::{AppCommand, AppError, AppEvent};

/// The central application state and command dispatcher.
pub struct App {
    workspace: Option<Workspace>,
    documents: DocumentStore,
    editors: HashMap<DocumentId, Editor>,
    active: Option<DocumentId>,
    storage: Option<Storage>,
    terminals: TerminalManager,
    terminal_ids: Vec<TerminalId>,
    terminal_tx: Sender<TerminalEvent>,
    terminal_rx: Receiver<TerminalEvent>,
    theme: Theme,
    theme_name: String,
    session: Option<CollaborationSession>,
}

const SETTING_THEME: &str = "theme";

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// Create an application with default services and no storage backend.
    #[must_use]
    pub fn new() -> Self {
        let (terminal_tx, terminal_rx) = std::sync::mpsc::channel();
        let theme = Theme::default();
        Self {
            workspace: None,
            documents: DocumentStore::new(),
            editors: HashMap::new(),
            active: None,
            storage: None,
            terminals: TerminalManager::with_defaults(),
            terminal_ids: Vec::new(),
            terminal_tx,
            terminal_rx,
            theme_name: theme.name.clone(),
            theme,
            session: None,
        }
    }

    /// Create an application backed by an existing local database, restoring
    /// the persisted theme preference.
    #[must_use]
    pub fn with_storage(storage: Storage) -> Self {
        let mut app = Self::new();
        let restored = storage
            .get_setting(SETTING_THEME)
            .ok()
            .flatten()
            .and_then(|name| Theme::builtin(&name));
        if let Some(theme) = restored {
            app.theme_name = theme.name.clone();
            app.theme = theme;
        }
        app.storage = Some(storage);
        app
    }

    /// Open (creating if needed) a database and build an application on it.
    pub fn open_storage(path: impl AsRef<Path>) -> Result<Self, AppError> {
        Ok(Self::with_storage(Storage::open(path)?))
    }

    // ---- accessors -----------------------------------------------------

    #[must_use]
    pub fn workspace(&self) -> Option<&Workspace> {
        self.workspace.as_ref()
    }

    #[must_use]
    pub fn documents(&self) -> &DocumentStore {
        &self.documents
    }

    #[must_use]
    pub fn editor(&self, id: DocumentId) -> Option<&Editor> {
        self.editors.get(&id)
    }

    pub fn editor_mut(&mut self, id: DocumentId) -> Option<&mut Editor> {
        self.editors.get_mut(&id)
    }

    #[must_use]
    pub fn active_document(&self) -> Option<DocumentId> {
        self.active
    }

    #[must_use]
    pub fn summaries(&self) -> Vec<DocumentSummary> {
        self.documents.list()
    }

    #[must_use]
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    #[must_use]
    pub fn theme_name(&self) -> &str {
        &self.theme_name
    }

    /// The four built-in theme names, in display order.
    #[must_use]
    pub fn theme_names() -> Vec<String> {
        Theme::builtins().into_iter().map(|theme| theme.name).collect()
    }

    #[must_use]
    pub fn storage(&self) -> Option<&Storage> {
        self.storage.as_ref()
    }

    #[must_use]
    pub fn session(&self) -> Option<&CollaborationSession> {
        self.session.as_ref()
    }

    #[must_use]
    pub fn terminals(&self) -> &TerminalManager {
        &self.terminals
    }

    #[must_use]
    pub fn terminal_ids(&self) -> &[TerminalId] {
        &self.terminal_ids
    }

    pub fn document_text(&self, id: DocumentId) -> Result<String, AppError> {
        Ok(self.documents.snapshot(id)?.text)
    }

    pub fn selected_text(&self, id: DocumentId) -> Result<String, AppError> {
        let handle = self
            .documents
            .get(id)
            .ok_or(AppError::UnknownDocument(id))?;
        let editor = self
            .editors
            .get(&id)
            .ok_or(AppError::UnknownDocument(id))?;
        let document = handle.lock();
        Ok(editor.selected_text(&document))
    }

    pub fn recent_workspaces(&self, limit: usize) -> Result<Vec<RecentWorkspace>, AppError> {
        let storage = self.storage.as_ref().ok_or(AppError::NoStorage)?;
        Ok(storage.recent_workspaces(limit)?)
    }

    /// Build an awareness update for the local participant, if in a session.
    #[must_use]
    pub fn local_awareness(
        &self,
        cursor: Option<CursorPosition>,
    ) -> Option<AwarenessUpdate> {
        self.session
            .as_ref()
            .and_then(|session| session.local_awareness(cursor))
    }

    // ---- command dispatch ----------------------------------------------

    /// Execute one command, returning the events it produced.
    pub fn execute(&mut self, command: AppCommand) -> Result<Vec<AppEvent>, AppError> {
        match command {
            AppCommand::OpenWorkspace(path) => self.open_workspace(path),
            AppCommand::CloseWorkspace => self.close_workspace(),
            AppCommand::OpenFile(path) => self.open_file(path),
            AppCommand::OpenRelativeFile(relative) => self.open_relative_file(relative),
            AppCommand::CloseFile(id) => self.close_file(id),
            AppCommand::SetActive(id) => self.set_active(id),
            AppCommand::SaveFile(id) => self.save_document(id),
            AppCommand::SaveAll => self.save_all(),
            AppCommand::Input { document, event } => self.handle_input(document, event),
            AppCommand::DeleteSelection(id) => self.delete_selection(id),
            AppCommand::SetTheme(name) => self.set_theme(&name),
            AppCommand::OpenTerminal {
                program,
                cols,
                rows,
            } => self.open_terminal(program, cols, rows),
            AppCommand::WriteTerminal { terminal, data } => {
                self.write_terminal(terminal, &data)
            }
            AppCommand::ResizeTerminal {
                terminal,
                cols,
                rows,
            } => self.resize_terminal(terminal, cols, rows),
            AppCommand::CloseTerminal(terminal) => self.close_terminal(terminal),
            AppCommand::StartSession {
                document,
                name,
                display_name,
                role,
            } => self.start_session(document, name, display_name, role),
            AppCommand::EndSession => self.end_session(),
            AppCommand::ApplyRemoteUpdate {
                from,
                document,
                update,
            } => self.apply_remote_update(from, document, &update),
            AppCommand::ApplyAwareness { from, update } => {
                self.apply_awareness(from, update)
            }
            AppCommand::Shutdown => Ok(self.shutdown()),
        }
    }

    // ---- workspace -----------------------------------------------------

    pub fn open_workspace(&mut self, path: impl AsRef<Path>) -> Result<Vec<AppEvent>, AppError> {
        let mut events = self.clear_open_state()?;
        if self.workspace.is_some() {
            events.push(AppEvent::WorkspaceClosed);
        }
        let workspace = Workspace::open(path.as_ref())?;
        let workspace_id = workspace.id();
        let root = workspace.root().as_str().to_owned();
        let entry_count = workspace.entries().map(|entries| entries.len()).unwrap_or(0);
        if let Some(storage) = &self.storage {
            storage.touch_recent_workspace(workspace.root().as_path())?;
        }
        self.workspace = Some(workspace);
        events.push(AppEvent::WorkspaceOpened {
            workspace_id,
            root,
            entry_count,
        });
        Ok(events)
    }

    pub fn close_workspace(&mut self) -> Result<Vec<AppEvent>, AppError> {
        let mut events = self.clear_open_state()?;
        if self.workspace.take().is_some() {
            events.push(AppEvent::WorkspaceClosed);
        }
        Ok(events)
    }

    fn clear_open_state(&mut self) -> Result<Vec<AppEvent>, AppError> {
        let mut events = Vec::new();
        self.end_session_internal(&mut events)?;
        let ids: Vec<DocumentId> = self.editors.keys().copied().collect();
        for id in ids {
            events.extend(self.close_file(id)?);
        }
        for id in std::mem::take(&mut self.terminal_ids) {
            let _ = self.terminals.close(id);
            events.push(AppEvent::TerminalClosed { terminal_id: id });
        }
        self.terminals.close_all();
        Ok(events)
    }

    // ---- files ---------------------------------------------------------

    fn resolve_uri(&self, path: &Path) -> Result<FileUri, AppError> {
        let workspace = self.workspace.as_ref().ok_or(AppError::NoWorkspace)?;
        let uri = if path.is_absolute() {
            FileUri::canonicalize(path)?
        } else {
            workspace.resolve_checked(path)?
        };
        workspace.ensure_within(&uri)?;
        Ok(uri)
    }

    pub fn open_file(&mut self, path: impl AsRef<Path>) -> Result<Vec<AppEvent>, AppError> {
        let uri = self.resolve_uri(path.as_ref())?;
        if let Some(id) = self.documents.find_by_uri(&uri) {
            let language = self.documents.snapshot(id)?.language;
            self.active = Some(id);
            return Ok(vec![
                AppEvent::FileOpened {
                    document_id: id,
                    uri,
                    language,
                    already_open: true,
                },
                AppEvent::ActiveChanged {
                    document_id: Some(id),
                },
            ]);
        }
        let (workspace_id, text) = {
            let workspace = self.workspace.as_ref().ok_or(AppError::NoWorkspace)?;
            (workspace.id(), workspace.read_to_string(&uri)?)
        };
        let id = self.documents.open(uri.clone(), text)?;
        self.editors.insert(id, Editor::new(id));
        self.active = Some(id);
        let snapshot = self.documents.snapshot(id)?;
        self.record_open_document(id, workspace_id, snapshot.version)?;
        let spans = highlight(&snapshot.text, snapshot.language);
        Ok(vec![
            AppEvent::FileOpened {
                document_id: id,
                uri,
                language: snapshot.language,
                already_open: false,
            },
            AppEvent::ActiveChanged {
                document_id: Some(id),
            },
            AppEvent::SyntaxReady {
                document_id: id,
                spans,
            },
        ])
    }

    pub fn open_relative_file(
        &mut self,
        relative: impl AsRef<Path>,
    ) -> Result<Vec<AppEvent>, AppError> {
        let uri = {
            let workspace = self.workspace.as_ref().ok_or(AppError::NoWorkspace)?;
            workspace.resolve_checked(relative)?
        };
        self.open_file(uri.to_path_buf())
    }

    pub fn set_active(&mut self, id: DocumentId) -> Result<Vec<AppEvent>, AppError> {
        if !self.editors.contains_key(&id) {
            return Err(AppError::UnknownDocument(id));
        }
        self.active = Some(id);
        Ok(vec![AppEvent::ActiveChanged {
            document_id: Some(id),
        }])
    }

    pub fn close_file(&mut self, id: DocumentId) -> Result<Vec<AppEvent>, AppError> {
        if !self.editors.contains_key(&id) {
            return Err(AppError::UnknownDocument(id));
        }
        let mut events = Vec::new();
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.document_id() == id)
        {
            self.end_session_internal(&mut events)?;
        }
        self.editors.remove(&id);
        self.documents.close(id)?;
        if let Some(storage) = &self.storage {
            storage.remove_open_document(id)?;
        }
        events.push(AppEvent::FileClosed { document_id: id });
        if self.active == Some(id) {
            self.active = self
                .editors
                .keys()
                .copied()
                .min_by_key(|doc| doc.to_string());
            events.push(AppEvent::ActiveChanged {
                document_id: self.active,
            });
        }
        Ok(events)
    }

    pub fn save_document(&mut self, id: DocumentId) -> Result<Vec<AppEvent>, AppError> {
        let snapshot = self.documents.snapshot(id)?;
        let workspace_id = {
            let workspace = self.workspace.as_ref().ok_or(AppError::NoWorkspace)?;
            workspace.write_atomic(&snapshot.uri, &snapshot.text)?;
            workspace.id()
        };
        let saved = self.documents.mark_saved(id)?;
        self.record_open_document(id, workspace_id, saved.version)?;
        Ok(vec![AppEvent::FileSaved {
            document_id: id,
            uri: saved.uri,
            version: saved.version,
        }])
    }

    pub fn save_all(&mut self) -> Result<Vec<AppEvent>, AppError> {
        let mut ids: Vec<DocumentId> = self.editors.keys().copied().collect();
        ids.sort_by_key(|id| id.to_string());
        let mut events = Vec::new();
        for id in ids {
            if self.documents.snapshot(id)?.is_dirty {
                events.extend(self.save_document(id)?);
            }
        }
        Ok(events)
    }

    fn record_open_document(
        &self,
        id: DocumentId,
        workspace_id: k0_domain::WorkspaceId,
        version: u64,
    ) -> Result<(), AppError> {
        if let Some(storage) = &self.storage {
            let uri = self.documents.snapshot(id)?.uri;
            storage.upsert_open_document(&OpenDocumentRecord {
                document_id: id,
                workspace_id,
                uri: uri.as_str().to_owned(),
                last_known_version: version,
                recovery_path: None,
            })?;
        }
        Ok(())
    }

    // ---- editing -------------------------------------------------------

    pub fn handle_input(
        &mut self,
        id: DocumentId,
        event: InputEvent,
    ) -> Result<Vec<AppEvent>, AppError> {
        let (result, selection, language, text) = {
            let handle = self
                .documents
                .get(id)
                .ok_or(AppError::UnknownDocument(id))?;
            let editor = self
                .editors
                .get_mut(&id)
                .ok_or(AppError::UnknownDocument(id))?;
            let mut document = handle.lock();
            let result = editor.handle(&mut document, event)?;
            let selection = document.primary_selection();
            let language = document.language();
            let text = if result.text_changed {
                document.text()
            } else {
                String::new()
            };
            (result, selection, language, text)
        };
        self.emit_edit_events(id, result, selection, language, text)
    }

    pub fn delete_selection(&mut self, id: DocumentId) -> Result<Vec<AppEvent>, AppError> {
        let (result, selection, language, text) = {
            let handle = self
                .documents
                .get(id)
                .ok_or(AppError::UnknownDocument(id))?;
            let editor = self
                .editors
                .get_mut(&id)
                .ok_or(AppError::UnknownDocument(id))?;
            let mut document = handle.lock();
            let result = editor.delete_selection(&mut document)?;
            let selection = document.primary_selection();
            let language = document.language();
            let text = if result.text_changed {
                document.text()
            } else {
                String::new()
            };
            (result, selection, language, text)
        };
        self.emit_edit_events(id, result, selection, language, text)
    }

    fn emit_edit_events(
        &self,
        id: DocumentId,
        result: EditorResult,
        selection: Selection,
        language: LanguageId,
        text: String,
    ) -> Result<Vec<AppEvent>, AppError> {
        let mut events = Vec::new();
        events.push(AppEvent::DocumentChanged {
            document_id: id,
            version: result.version,
            text_changed: result.text_changed,
            selection_changed: result.selection_changed,
            edit: result.edit.clone(),
            selection,
        });
        if result.text_changed {
            events.push(AppEvent::SyntaxReady {
                document_id: id,
                spans: highlight(&text, language),
            });
            if let Some(update) = self.mirror_edit(id, result.edit.as_ref())? {
                events.push(AppEvent::DocumentUpdate {
                    document_id: id,
                    update,
                });
            }
        }
        Ok(events)
    }

    fn mirror_edit(
        &self,
        id: DocumentId,
        edit: Option<&TextEdit>,
    ) -> Result<Option<Vec<u8>>, AppError> {
        let Some(edit) = edit else {
            return Ok(None);
        };
        let Some(session) = &self.session else {
            return Ok(None);
        };
        if session.document_id() != id {
            return Ok(None);
        }
        Ok(session.local_edit(edit)?)
    }

    // ---- themes --------------------------------------------------------

    pub fn set_theme(&mut self, name: &str) -> Result<Vec<AppEvent>, AppError> {
        let theme =
            Theme::builtin(name).ok_or_else(|| AppError::UnknownTheme(name.to_owned()))?;
        self.theme_name = theme.name.clone();
        self.theme = theme;
        if let Some(storage) = &self.storage {
            storage.set_setting(SETTING_THEME, &self.theme_name)?;
        }
        Ok(vec![AppEvent::ThemeChanged {
            name: self.theme_name.clone(),
        }])
    }

    // ---- terminals -----------------------------------------------------

    pub fn open_terminal(
        &mut self,
        program: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Result<Vec<AppEvent>, AppError> {
        let mut config = match program {
            Some(program) => PtyConfig::new(program),
            None => PtyConfig::default_shell(),
        }
        .with_size(cols, rows);
        if let Some(root) = self.workspace.as_ref().map(|ws| ws.root().to_path_buf()) {
            config = config.with_cwd(root);
        }
        let id = self.terminals.spawn(config, self.terminal_tx.clone())?;
        self.terminal_ids.push(id);
        Ok(vec![AppEvent::TerminalOpened { terminal_id: id }])
    }

    pub fn write_terminal(
        &mut self,
        id: TerminalId,
        data: &[u8],
    ) -> Result<Vec<AppEvent>, AppError> {
        if self.terminals.get(id).is_none() {
            return Err(AppError::UnknownTerminal(id));
        }
        self.terminals.write(id, data)?;
        Ok(Vec::new())
    }

    pub fn resize_terminal(
        &mut self,
        id: TerminalId,
        cols: u16,
        rows: u16,
    ) -> Result<Vec<AppEvent>, AppError> {
        if self.terminals.get(id).is_none() {
            return Err(AppError::UnknownTerminal(id));
        }
        self.terminals.resize(id, cols, rows)?;
        Ok(Vec::new())
    }

    pub fn close_terminal(&mut self, id: TerminalId) -> Result<Vec<AppEvent>, AppError> {
        if self.terminals.get(id).is_none() {
            return Err(AppError::UnknownTerminal(id));
        }
        self.terminals.close(id)?;
        self.terminal_ids.retain(|terminal| *terminal != id);
        Ok(vec![AppEvent::TerminalClosed { terminal_id: id }])
    }

    /// Drain any pending terminal output and exit notifications.
    pub fn poll_terminal_events(&mut self) -> Vec<AppEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.terminal_rx.try_recv() {
            match event {
                TerminalEvent::Output { id, data } => {
                    events.push(AppEvent::TerminalOutput {
                        terminal_id: id,
                        data,
                    });
                }
                TerminalEvent::Exited { id, code } => {
                    self.terminal_ids.retain(|terminal| *terminal != id);
                    events.push(AppEvent::TerminalExited {
                        terminal_id: id,
                        code,
                    });
                }
            }
        }
        events
    }

    // ---- collaboration -------------------------------------------------

    pub fn start_session(
        &mut self,
        document: DocumentId,
        name: String,
        display_name: String,
        role: Role,
    ) -> Result<Vec<AppEvent>, AppError> {
        if self.session.is_some() {
            return Err(AppError::SessionAlreadyActive);
        }
        let snapshot = self.documents.snapshot(document)?;
        let participant = ParticipantInfo {
            id: ParticipantId::new(),
            display_name,
            role,
            color: self
                .theme
                .tokens
                .collaborator_colors
                .first()
                .copied()
                .unwrap_or_else(|| Color::rgb(0x9b, 0x7c, 0xf7)),
        };
        let shared = SharedDocument::from_text(
            document,
            client_id_for(participant.id),
            &snapshot.text,
        );
        let session_id = SessionId::new();
        let session = CollaborationSession::new(
            session_id,
            name,
            PermissionPolicy::default(),
            participant.clone(),
            shared,
        );
        if let Some(storage) = &self.storage {
            let workspace_id = self.workspace.as_ref().map(|ws| ws.id());
            storage.start_session(session_id, workspace_id, role_key(role))?;
        }
        self.session = Some(session);
        Ok(vec![AppEvent::SessionStarted {
            session_id,
            document_id: document,
            participant_id: participant.id,
        }])
    }

    pub fn end_session(&mut self) -> Result<Vec<AppEvent>, AppError> {
        let mut events = Vec::new();
        self.end_session_internal(&mut events)?;
        Ok(events)
    }

    fn end_session_internal(&mut self, events: &mut Vec<AppEvent>) -> Result<(), AppError> {
        if let Some(session) = self.session.take() {
            if let Some(storage) = &self.storage {
                storage.end_session(session.session().session_id())?;
            }
            events.push(AppEvent::SessionEnded);
        }
        Ok(())
    }

    pub fn apply_remote_update(
        &mut self,
        from: ParticipantId,
        document_id: DocumentId,
        update: &[u8],
    ) -> Result<Vec<AppEvent>, AppError> {
        let text = {
            let session = self.session.as_ref().ok_or(AppError::NoSession)?;
            if session.document_id() != document_id {
                return Err(AppError::SessionDocumentMismatch);
            }
            session.remote_update(from, update)?;
            session.document().text()
        };
        let handle = self
            .documents
            .get(document_id)
            .ok_or(AppError::UnknownDocument(document_id))?;
        let mut document = handle.lock();
        let current = document.text();
        if current == text {
            return Ok(Vec::new());
        }
        let before = document.primary_selection();
        let edit = diff_text(&current, &text);
        let applied = document.apply_edit(edit.clone())?;
        let selection = document.primary_selection();
        let language = document.language();
        drop(document);
        Ok(vec![
            AppEvent::DocumentChanged {
                document_id,
                version: applied.version,
                text_changed: true,
                selection_changed: selection != before,
                edit: Some(edit),
                selection,
            },
            AppEvent::SyntaxReady {
                document_id,
                spans: highlight(&text, language),
            },
        ])
    }

    pub fn apply_awareness(
        &mut self,
        from: ParticipantId,
        update: AwarenessUpdate,
    ) -> Result<Vec<AppEvent>, AppError> {
        let session = self.session.as_ref().ok_or(AppError::NoSession)?;
        session.apply_awareness(from, update)?;
        Ok(vec![AppEvent::PresenceUpdated {
            participants: session.presence().snapshot(),
        }])
    }

    // ---- shutdown ------------------------------------------------------

    pub fn shutdown(&mut self) -> Vec<AppEvent> {
        let mut events = Vec::new();
        let _ = self.end_session_internal(&mut events);
        for id in std::mem::take(&mut self.terminal_ids) {
            let _ = self.terminals.close(id);
            events.push(AppEvent::TerminalClosed { terminal_id: id });
        }
        self.terminals.close_all();
        if let Some(storage) = &self.storage {
            for id in self.editors.keys() {
                let _ = storage.remove_open_document(*id);
            }
        }
        let ids: Vec<DocumentId> = self.editors.keys().copied().collect();
        for id in ids {
            let _ = self.documents.close(id);
        }
        self.editors.clear();
        self.active = None;
        events.push(AppEvent::Closed);
        events
    }
}

fn role_key(role: Role) -> &'static str {
    match role {
        Role::Viewer => "viewer",
        Role::Editor => "editor",
        Role::Host => "host",
    }
}

/// Compute the single edit that turns `old` into `new`, in char offsets.
fn diff_text(old: &str, new: &str) -> TextEdit {
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let mut prefix = 0;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_chars.len().saturating_sub(prefix)
        && suffix < new_chars.len().saturating_sub(prefix)
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_end = old_chars.len() - suffix;
    let inserted: String = new_chars[prefix..new_chars.len() - suffix].iter().collect();
    TextEdit::new(
        TextRange::new(prefix, old_end),
        inserted,
        EditOrigin::RemotePeer,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use k0_domain::Role;
    use std::fs;
    use std::path::PathBuf;

    fn workspace_with_file() -> (tempfile::TempDir, App, DocumentId) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
        let mut app = App::new();
        app.execute(AppCommand::OpenWorkspace(dir.path().to_path_buf()))
            .unwrap();
        let events = app
            .execute(AppCommand::OpenRelativeFile("src/main.rs".into()))
            .unwrap();
        let id = events
            .iter()
            .find_map(|event| match event {
                AppEvent::FileOpened { document_id, .. } => Some(*document_id),
                _ => None,
            })
            .expect("file opened");
        (dir, app, id)
    }

    #[test]
    fn vertical_slice_opens_edits_highlights_and_saves() {
        let (dir, mut app, id) = workspace_with_file();

        let events = app
            .execute(AppCommand::Input {
                document: id,
                event: InputEvent::InsertChar('x'),
            })
            .unwrap();
        assert!(events.iter().any(|event| matches!(
            event,
            AppEvent::DocumentChanged {
                text_changed: true,
                ..
            }
        )));
        assert!(events
            .iter()
            .any(|event| matches!(event, AppEvent::SyntaxReady { spans, .. } if !spans.is_empty())));
        assert_eq!(app.document_text(id).unwrap(), "xfn main() {}\n");

        let events = app.execute(AppCommand::SaveFile(id)).unwrap();
        assert!(matches!(events[0], AppEvent::FileSaved { .. }));
        assert_eq!(
            fs::read_to_string(dir.path().join("src/main.rs")).unwrap(),
            "xfn main() {}\n"
        );
        assert!(!app.documents().snapshot(id).unwrap().is_dirty);
    }

    #[test]
    fn reopening_a_file_reuses_the_document() {
        let (_dir, mut app, id) = workspace_with_file();
        let events = app
            .execute(AppCommand::OpenRelativeFile("src/main.rs".into()))
            .unwrap();
        assert!(matches!(
            events[0],
            AppEvent::FileOpened {
                already_open: true,
                ..
            }
        ));
        assert_eq!(app.summaries().len(), 1);
        assert_eq!(app.active_document(), Some(id));
    }

    #[test]
    fn theme_switching_persists_to_storage() {
        let storage = Storage::open_in_memory().unwrap();
        let mut app = App::with_storage(storage);
        assert_eq!(app.theme_name(), "Graphite Violet");

        let events = app
            .execute(AppCommand::SetTheme("Arctic Light".into()))
            .unwrap();
        assert!(matches!(events[0], AppEvent::ThemeChanged { .. }));
        assert_eq!(app.theme().name, "Arctic Light");
        assert_eq!(
            app.storage()
                .unwrap()
                .get_setting("theme")
                .unwrap()
                .as_deref(),
            Some("Arctic Light")
        );

        assert!(app
            .execute(AppCommand::SetTheme("does not exist".into()))
            .is_err());
    }

    #[test]
    fn typing_mirrors_to_an_active_session() {
        let (_dir, mut app, id) = workspace_with_file();
        let events = app
            .execute(AppCommand::StartSession {
                document: id,
                name: "Pairing".into(),
                display_name: "Host".into(),
                role: Role::Host,
            })
            .unwrap();
        assert!(matches!(events[0], AppEvent::SessionStarted { .. }));

        let events = app
            .execute(AppCommand::Input {
                document: id,
                event: InputEvent::InsertChar('Z'),
            })
            .unwrap();
        assert!(events
            .iter()
            .any(|event| matches!(event, AppEvent::DocumentUpdate { .. })));
        assert_eq!(app.session().unwrap().document().text(), "Zfn main() {}\n");
    }

    #[test]
    fn remote_update_reconciles_the_local_document() {
        let (_dir, mut app, id) = workspace_with_file();
        app.execute(AppCommand::StartSession {
            document: id,
            name: "Pairing".into(),
            display_name: "Host".into(),
            role: Role::Host,
        })
        .unwrap();

        let update = app
            .session()
            .unwrap()
            .document()
            .apply_local_edit(&TextEdit::insert(2, "!", EditOrigin::LocalUser));
        let from = app.session().unwrap().local_id();

        let events = app
            .execute(AppCommand::ApplyRemoteUpdate {
                from,
                document: id,
                update,
            })
            .unwrap();
        assert!(events
            .iter()
            .any(|event| matches!(event, AppEvent::DocumentChanged { .. })));
        assert_eq!(
            app.document_text(id).unwrap(),
            app.session().unwrap().document().text()
        );
        assert_eq!(app.document_text(id).unwrap(), "fn! main() {}\n");
    }

    #[test]
    fn closing_workspace_closes_documents_and_session() {
        let (_dir, mut app, id) = workspace_with_file();
        app.execute(AppCommand::StartSession {
            document: id,
            name: "Pairing".into(),
            display_name: "Host".into(),
            role: Role::Host,
        })
        .unwrap();

        let events = app.execute(AppCommand::CloseWorkspace).unwrap();
        assert!(events
            .iter()
            .any(|event| matches!(event, AppEvent::SessionEnded)));
        assert!(events
            .iter()
            .any(|event| matches!(event, AppEvent::FileClosed { .. })));
        assert!(events
            .iter()
            .any(|event| matches!(event, AppEvent::WorkspaceClosed)));
        assert!(app.workspace().is_none());
        assert!(app.session().is_none());
        assert!(app.summaries().is_empty());
        assert_eq!(app.active_document(), None);
    }

    #[test]
    fn unknown_terminal_is_rejected() {
        let mut app = App::new();
        let result = app.execute(AppCommand::WriteTerminal {
            terminal: TerminalId::new(),
            data: b"x".to_vec(),
        });
        assert!(matches!(result, Err(AppError::UnknownTerminal(_))));
    }

    #[test]
    fn opening_a_file_without_a_workspace_fails() {
        let mut app = App::new();
        let result = app.execute(AppCommand::OpenFile(PathBuf::from("a.rs")));
        assert!(matches!(result, Err(AppError::NoWorkspace)));
    }
}
