//! The Floem view tree for the K0 desktop shell.
//!
//! The shell keeps a single [`App`] behind a `RefCell`, a version signal that
//! wakes reactive views, and ephemeral presentation state (syntax spans,
//! terminal logs, panel visibility). Commands flow down; events flow back up.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use floem::action::exec_after;
use floem::event::{Event, EventListener, EventPropagation};
use floem::keyboard::{Key, KeyEvent, NamedKey};
use floem::prelude::*;
use floem::style::Style;
use floem::text::{Attrs, AttrsList, FamilyOwned, TextLayout};
use k0_app::{App, AppCommand, AppEvent};
use k0_document::DocumentSummary;
use k0_domain::{DocumentId, LanguageId, Role, Theme};
use k0_editor::{visible_lines, VisibleLine};
use k0_language::{HighlightKind, HighlightSpan};
use k0_terminal::TerminalId;
use k0_workspace::WorkspaceEntry;

const FONT_SIZE: f32 = 13.0;
const MAX_TERMINAL_LOG: usize = 64 * 1024;
static FONT_FAMILY: &[FamilyOwned] = &[FamilyOwned::Monospace];

/// Shared presentation state. Cheap to clone: every field is an `Rc` or a
/// copyable reactive signal.
#[derive(Clone)]
pub(crate) struct Shell {
    app: Rc<RefCell<App>>,
    tick: RwSignal<u64>,
    active: RwSignal<Option<DocumentId>>,
    status: RwSignal<String>,
    theme_name: RwSignal<String>,
    spans: Rc<RefCell<HashMap<DocumentId, Vec<HighlightSpan>>>>,
    terminal_logs: Rc<RefCell<HashMap<TerminalId, String>>>,
    show_explorer: RwSignal<bool>,
    show_terminal: RwSignal<bool>,
    focus_editor: RwSignal<u64>,
    path_input: RwSignal<String>,
    terminal_input: RwSignal<String>,
}

#[derive(Clone)]
struct LineItem {
    document: DocumentId,
    line: VisibleLine,
}

impl Shell {
    pub(crate) fn new(app: App, initial_workspace: Option<PathBuf>) -> Self {
        let active = app.active_document();
        let theme_name = app.theme_name().to_owned();
        let path_default = app
            .workspace()
            .map(|workspace| workspace.root().as_str().to_owned())
            .or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|path| path.display().to_string())
            })
            .unwrap_or_default();
        let shell = Self {
            app: Rc::new(RefCell::new(app)),
            tick: RwSignal::new(0),
            active: RwSignal::new(active),
            status: RwSignal::new("Ready".to_owned()),
            theme_name: RwSignal::new(theme_name),
            spans: Rc::new(RefCell::new(HashMap::new())),
            terminal_logs: Rc::new(RefCell::new(HashMap::new())),
            show_explorer: RwSignal::new(true),
            show_terminal: RwSignal::new(false),
            focus_editor: RwSignal::new(0),
            path_input: RwSignal::new(path_default),
            terminal_input: RwSignal::new(String::new()),
        };
        if let Some(path) = initial_workspace {
            shell.dispatch(AppCommand::OpenWorkspace(path));
        } else {
            shell.status.set("Open a folder to begin".to_owned());
        }
        shell
    }

    fn dispatch(&self, command: AppCommand) {
        let outcome = {
            let mut app = self.app.borrow_mut();
            app.execute(command)
        };
        match outcome {
            Ok(events) => self.apply_events(events),
            Err(error) => {
                tracing::warn!(%error, "command failed");
                self.status.set(format!("Error: {error}"));
                self.tick.update(|value| *value = value.wrapping_add(1));
            }
        }
    }

    fn apply_events(&self, events: Vec<AppEvent>) {
        if events.is_empty() {
            return;
        }
        for event in events {
            match event {
                AppEvent::WorkspaceOpened { root, entry_count, .. } => {
                    self.path_input.set(root.clone());
                    self.status
                        .set(format!("Opened {root} ({entry_count} entries)"));
                }
                AppEvent::WorkspaceClosed => {
                    self.active.set(None);
                    self.spans.borrow_mut().clear();
                    self.status.set("Workspace closed".to_owned());
                }
                AppEvent::FileOpened { document_id, .. } => {
                    self.active.set(Some(document_id));
                }
                AppEvent::FileClosed { document_id } => {
                    self.spans.borrow_mut().remove(&document_id);
                }
                AppEvent::ActiveChanged { document_id } => {
                    self.active.set(document_id);
                }
                AppEvent::SyntaxReady { document_id, spans } => {
                    self.spans.borrow_mut().insert(document_id, spans);
                }
                AppEvent::FileSaved { uri, .. } => {
                    let name = uri.file_name().unwrap_or(uri.as_str());
                    self.status.set(format!("Saved {name}"));
                }
                AppEvent::ThemeChanged { name } => {
                    self.theme_name.set(name.clone());
                    self.status.set(format!("Theme: {name}"));
                }
                AppEvent::TerminalOpened { terminal_id } => {
                    self.terminal_logs
                        .borrow_mut()
                        .entry(terminal_id)
                        .or_default();
                    self.show_terminal.set(true);
                    self.status.set("Terminal opened".to_owned());
                }
                AppEvent::TerminalOutput { terminal_id, data } => {
                    self.append_terminal(terminal_id, &data);
                }
                AppEvent::TerminalExited { code, .. } => {
                    self.status.set(format!("Terminal exited ({code})"));
                    if self.app.borrow().terminal_ids().is_empty() {
                        self.show_terminal.set(false);
                    }
                }
                AppEvent::TerminalClosed { terminal_id } => {
                    self.terminal_logs.borrow_mut().remove(&terminal_id);
                    if self.app.borrow().terminal_ids().is_empty() {
                        self.show_terminal.set(false);
                    }
                }
                AppEvent::SessionStarted { .. } => {
                    self.status.set("Collaboration session started".to_owned());
                }
                AppEvent::SessionEnded => {
                    self.status.set("Collaboration session ended".to_owned());
                }
                AppEvent::PresenceUpdated { participants } => {
                    self.status
                        .set(format!("{} participant(s) online", participants.len()));
                }
                AppEvent::DocumentChanged { .. }
                | AppEvent::DocumentUpdate { .. }
                | AppEvent::Closed => {}
            }
        }
        self.tick.update(|value| *value = value.wrapping_add(1));
    }

    fn append_terminal(&self, id: TerminalId, data: &[u8]) {
        let text = strip_terminal(data);
        if text.is_empty() {
            return;
        }
        let mut logs = self.terminal_logs.borrow_mut();
        let buffer = logs.entry(id).or_default();
        buffer.push_str(&text);
        while buffer.len() > MAX_TERMINAL_LOG {
            let excess = buffer.len() - MAX_TERMINAL_LOG;
            let cut = buffer
                .char_indices()
                .find(|(index, _)| *index >= excess)
                .map(|(index, _)| index)
                .unwrap_or(buffer.len());
            buffer.drain(..cut);
        }
    }

    pub(crate) fn shutdown(&self) {
        let events = {
            let mut app = self.app.borrow_mut();
            app.shutdown()
        };
        self.apply_events(events);
    }

    fn schedule_terminal_poll(&self) {
        let shell = self.clone();
        exec_after(Duration::from_millis(90), move |_| {
            let events = {
                let mut app = shell.app.borrow_mut();
                app.poll_terminal_events()
            };
            if !events.is_empty() {
                shell.apply_events(events);
            }
            shell.schedule_terminal_poll();
        });
    }

    fn active_terminal(&self) -> Option<TerminalId> {
        self.app.borrow().terminal_ids().last().copied()
    }

    fn open_typed_path(&self) {
        let raw = self.path_input.get();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.status.set("Enter a folder path".to_owned());
            return;
        }
        self.dispatch(AppCommand::OpenWorkspace(PathBuf::from(trimmed)));
    }

    fn toggle_terminal(&self) {
        if self.show_terminal.get() {
            self.show_terminal.set(false);
            return;
        }
        self.show_terminal.set(true);
        if self.active_terminal().is_none() {
            self.dispatch(AppCommand::OpenTerminal {
                program: None,
                cols: 100,
                rows: 24,
            });
        }
    }

    fn send_terminal_input(&self) {
        let Some(terminal) = self.active_terminal() else {
            self.status.set("No terminal open".to_owned());
            return;
        };
        let mut command = self.terminal_input.get();
        if command.is_empty() {
            return;
        }
        command.push('\n');
        self.dispatch(AppCommand::WriteTerminal {
            terminal,
            data: command.into_bytes(),
        });
        self.terminal_input.set(String::new());
    }

    fn cycle_theme(&self) {
        let (names, current) = {
            let app = self.app.borrow();
            (App::theme_names(), app.theme_name().to_owned())
        };
        if names.is_empty() {
            return;
        }
        let index = names
            .iter()
            .position(|name| name == &current)
            .unwrap_or(0);
        let next = names[(index + 1) % names.len()].clone();
        self.dispatch(AppCommand::SetTheme(next));
    }

    fn toggle_session(&self) {
        let (has_session, active) = {
            let app = self.app.borrow();
            (app.session().is_some(), app.active_document())
        };
        if has_session {
            self.dispatch(AppCommand::EndSession);
            return;
        }
        let Some(document) = active else {
            self.status.set("Open a file before sharing".to_owned());
            return;
        };
        let display_name = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "You".to_owned());
        self.dispatch(AppCommand::StartSession {
            document,
            name: "K0 Session".to_owned(),
            display_name,
            role: Role::Host,
        });
    }

    fn handle_key_event(&self, event: &Event) -> EventPropagation {
        match event {
            Event::KeyDown(key) => self.handle_key(key),
            _ => EventPropagation::Continue,
        }
    }

    fn handle_key(&self, key: &KeyEvent) -> EventPropagation {
        let Some(document) = self.active.get() else {
            return EventPropagation::Continue;
        };
        let modifiers = key.modifiers;
        let control = modifiers.control() || modifiers.meta();
        let shift = modifiers.shift();

        if control {
            if let Key::Character(character) = &key.key.logical_key {
                let lower = character.to_lowercase();
                match lower.as_str() {
                    "s" if shift => {
                        self.dispatch(AppCommand::SaveAll);
                        return EventPropagation::Stop;
                    }
                    "s" => {
                        self.dispatch(AppCommand::SaveFile(document));
                        return EventPropagation::Stop;
                    }
                    "w" => {
                        self.dispatch(AppCommand::CloseFile(document));
                        return EventPropagation::Stop;
                    }
                    "a" => {
                        self.send_input(document, k0_editor::InputEvent::SelectAll);
                        return EventPropagation::Stop;
                    }
                    "z" if shift => {
                        self.send_input(document, k0_editor::InputEvent::Redo);
                        return EventPropagation::Stop;
                    }
                    "z" => {
                        self.send_input(document, k0_editor::InputEvent::Undo);
                        return EventPropagation::Stop;
                    }
                    "y" => {
                        self.send_input(document, k0_editor::InputEvent::Redo);
                        return EventPropagation::Stop;
                    }
                    _ => {}
                }
            }
            return EventPropagation::Continue;
        }

        let input = match key.key.logical_key {
            Key::Named(NamedKey::ArrowLeft) if modifiers.alt() => {
                k0_editor::InputEvent::MoveWordLeft { select: shift }
            }
            Key::Named(NamedKey::ArrowRight) if modifiers.alt() => {
                k0_editor::InputEvent::MoveWordRight { select: shift }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                k0_editor::InputEvent::MoveLeft { select: shift }
            }
            Key::Named(NamedKey::ArrowRight) => {
                k0_editor::InputEvent::MoveRight { select: shift }
            }
            Key::Named(NamedKey::ArrowUp) => k0_editor::InputEvent::MoveUp { select: shift },
            Key::Named(NamedKey::ArrowDown) => {
                k0_editor::InputEvent::MoveDown { select: shift }
            }
            Key::Named(NamedKey::Home) => {
                k0_editor::InputEvent::MoveLineStart { select: shift }
            }
            Key::Named(NamedKey::End) => k0_editor::InputEvent::MoveLineEnd { select: shift },
            Key::Named(NamedKey::Enter) => k0_editor::InputEvent::Newline,
            Key::Named(NamedKey::Tab) => k0_editor::InputEvent::Tab,
            Key::Named(NamedKey::Backspace) => k0_editor::InputEvent::Backspace,
            Key::Named(NamedKey::Delete) => k0_editor::InputEvent::Delete,
            Key::Named(NamedKey::Space) => k0_editor::InputEvent::InsertChar(' '),
            Key::Character(_) => {
                if modifiers.alt() || modifiers.meta() {
                    return EventPropagation::Continue;
                }
                match key.key.text.as_ref() {
                    Some(text) if !text.is_empty() => {
                        k0_editor::InputEvent::InsertText(text.to_string())
                    }
                    _ => return EventPropagation::Continue,
                }
            }
            _ => return EventPropagation::Continue,
        };
        self.send_input(document, input);
        EventPropagation::Stop
    }

    fn send_input(&self, document: DocumentId, event: k0_editor::InputEvent) {
        self.dispatch(AppCommand::Input { document, event });
    }

    fn terminal_text(&self) -> String {
        let Some(id) = self.active_terminal() else {
            return "No terminal open. Press the Terminal button to start a shell.".to_owned();
        };
        self.terminal_logs
            .borrow()
            .get(&id)
            .cloned()
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "Terminal ready.".to_owned())
    }
}

/// Build the complete view tree. Called once from the window constructor.
pub(crate) fn build(shell: Shell) -> impl View {
    shell.schedule_terminal_poll();
    let root_shell = shell.clone();
    let explorer_check = shell.clone();
    let explorer_build = shell.clone();
    let explorer = dyn_container(
        move || {
            explorer_check.tick.get();
            explorer_check.show_explorer.get()
        },
        move |show| {
            if show {
                explorer_panel(explorer_build.clone()).into_any()
            } else {
                empty().into_any()
            }
        },
    );
    let main = v_stack((
        top_bar(shell.clone()),
        h_stack((
            explorer,
            v_stack((editor_tabs(shell.clone()), editor_area(shell.clone())))
                .style(|style| style.flex_grow(1.0_f32).min_width(0.0_f32)),
        ))
        .style(|style| style.flex_grow(1.0_f32).min_height(0.0_f32)),
        bottom_panel(shell.clone()),
        status_bar(shell.clone()),
    ))
    .style(|style| style.flex_grow(1.0_f32).min_width(0.0_f32));
    h_stack((activity_rail(shell), main)).style(move |style| {
        root_shell.tick.get();
        let app = root_shell.app.borrow();
        let theme = app.theme();
        style
            .size_full()
            .background(px(theme.tokens.background))
            .color(px(theme.tokens.text))
            .font_size(FONT_SIZE)
    })
}

fn activity_rail(shell: Shell) -> impl View {
    let files = shell.clone();
    let themes = shell.clone();
    let share = shell.clone();
    let terminal = shell.clone();
    let brand_shell = shell.clone();
    let rail = v_stack((
        label(|| "K0").style(move |style| {
            brand_shell.tick.get();
            let app = brand_shell.app.borrow();
            let theme = app.theme();
            style
                .width_full()
                .padding_vert(10.0)
                .justify_center()
                .font_bold()
                .font_size(18.0)
                .color(px(theme.tokens.accent))
        }),
        rail_button(files.clone(), "Files", move || {
            files.show_explorer.update(|visible| *visible = !*visible);
        }),
        rail_button(themes.clone(), "Theme", move || themes.cycle_theme()),
        rail_button(share.clone(), "Share", move || share.toggle_session()),
        rail_button(terminal.clone(), "Term", move || terminal.toggle_terminal()),
    ))
    .style(|style| {
        style
            .width(64.0)
            .height_full()
            .padding(6.0)
            .gap(4.0)
            .items_center()
    });
    let rail_shell = shell;
    rail.style(move |style| {
        rail_shell.tick.get();
        let app = rail_shell.app.borrow();
        let theme = app.theme();
        style
            .height_full()
            .background(px(theme.tokens.panel))
            .border_right(1.0_f32)
            .border_color(px(theme.tokens.border))
    })
}

fn rail_button(shell: Shell, text: &'static str, action: impl Fn() + 'static) -> impl View {
    let style_shell = shell.clone();
    button(label(move || text))
        .action(action)
        .style(move |style| {
            style_shell.tick.get();
            let app = style_shell.app.borrow();
            let theme = app.theme();
            style
                .width_full()
                .height(34.0)
                .justify_center()
                .items_center()
                .border_radius(6.0)
                .font_size(11.0)
                .color(px(theme.tokens.muted_text))
                .background(Color::rgba8(0, 0, 0, 0))
        })
}

fn top_bar(shell: Shell) -> impl View {
    let path_shell = shell.clone();
    let path_style_shell = shell.clone();
    let status_shell = shell.clone();
    let status_style_shell = shell.clone();
    let bar_shell = shell;
    h_stack((
        label(move || {
            path_shell.tick.get();
            let app = path_shell.app.borrow();
            app.workspace()
                .map(|workspace| workspace.root().as_str().to_owned())
                .unwrap_or_else(|| "No workspace open".to_owned())
        })
        .style(move |style| {
            path_style_shell.tick.get();
            let app = path_style_shell.app.borrow();
            let theme = app.theme();
            style
                .flex_grow(1.0_f32)
                .min_width(0.0_f32)
                .text_ellipsis()
                .font_size(12.0)
                .color(px(theme.tokens.muted_text))
        }),
        label(move || status_shell.status.get()).style(move |style| {
            status_style_shell.tick.get();
            let app = status_style_shell.app.borrow();
            let theme = app.theme();
            style
                .font_size(12.0)
                .color(px(theme.tokens.warning))
                .padding_horiz(12.0)
        }),
    ))
    .style(move |style| {
        bar_shell.tick.get();
        let app = bar_shell.app.borrow();
        let theme = app.theme();
        style
            .width_full()
            .height(32.0)
            .padding_horiz(12.0)
            .items_center()
            .background(px(theme.tokens.panel))
            .border_bottom(1.0_f32)
            .border_color(px(theme.tokens.border))
    })
}

fn explorer_panel(shell: Shell) -> impl View {
    let entries_list = shell.clone();
    let entries_view = shell.clone();
    let entries = dyn_stack(
        move || {
            entries_list.tick.get();
            let app = entries_list.app.borrow();
            app.workspace()
                .and_then(|workspace| workspace.entries().ok())
                .unwrap_or_default()
        },
        |entry: &WorkspaceEntry| entry.relative_path.clone(),
        move |entry| explorer_entry(entries_view.clone(), entry),
    );
    let label_shell = shell.clone();
    let input_state = shell.clone();
    let input_style_shell = shell.clone();
    let open_action_shell = shell.clone();
    let open_style_shell = shell.clone();
    let scroll_shell = shell.clone();
    let panel_shell = shell;
    v_stack((
        label(|| "EXPLORER").style(move |style| {
            label_shell.tick.get();
            let app = label_shell.app.borrow();
            let theme = app.theme();
            style
                .font_size(10.0)
                .font_bold()
                .color(px(theme.tokens.muted_text))
                .padding_bottom(4.0)
        }),
        h_stack((
            text_input(input_state.path_input).style(move |style| {
                input_style_shell.tick.get();
                let app = input_style_shell.app.borrow();
                let theme = app.theme();
                style
                    .flex_grow(1.0_f32)
                    .height(28.0)
                    .padding_horiz(8.0)
                    .border(1.0_f32)
                    .border_radius(6.0)
                    .border_color(px(theme.tokens.border))
                    .background(px(theme.tokens.elevated_panel))
                    .color(px(theme.tokens.text))
                    .font_size(11.0)
            }),
            button("Open")
                .action(move || open_action_shell.open_typed_path())
                .style(move |style| {
                    open_style_shell.tick.get();
                    let app = open_style_shell.app.borrow();
                    let theme = app.theme();
                    style
                        .height(28.0)
                        .padding_horiz(10.0)
                        .border_radius(6.0)
                        .background(px(theme.tokens.accent))
                        .color(px(theme.tokens.background))
                        .font_size(11.0)
                }),
        ))
        .style(|style| style.width_full().gap(6.0).items_center()),
        scroll(entries).style(move |style| {
            scroll_shell.tick.get();
            let app = scroll_shell.app.borrow();
            let theme = app.theme();
            style
                .flex_grow(1.0_f32)
                .width_full()
                .min_height(0.0_f32)
                .background(px(theme.tokens.panel))
        }),
    ))
    .style(move |style| {
        panel_shell.tick.get();
        let app = panel_shell.app.borrow();
        let theme = app.theme();
        style
            .width(280.0)
            .height_full()
            .padding(10.0)
            .gap(6.0)
            .background(px(theme.tokens.panel))
            .border_right(1.0_f32)
            .border_color(px(theme.tokens.border))
    })
}

fn explorer_entry(shell: Shell, entry: WorkspaceEntry) -> impl View {
    let depth = entry.relative_path.matches('/').count();
    let name = entry.name.clone();
    let is_dir = entry.is_dir;
    let has_children = is_dir;
    let relative = entry.relative_path.clone();
    let action_shell = shell.clone();
    let style_shell = shell.clone();
    let text = format!(
        "{}{}{}",
        "  ".repeat(depth),
        name,
        if has_children { "/" } else { "" }
    );
    button(label(move || text.clone()))
        .action(move || {
            if !is_dir {
                action_shell.dispatch(AppCommand::OpenRelativeFile(relative.clone()));
            }
        })
        .style(move |style| {
            style_shell.tick.get();
            let app = style_shell.app.borrow();
            let theme = app.theme();
            style
                .width_full()
                .height(24.0)
                .justify_start()
                .padding_horiz(6.0)
                .border_radius(4.0)
                .font_size(12.0)
                .font_family("monospace".to_string())
                .color(px(if is_dir {
                    theme.tokens.muted_text
                } else {
                    theme.tokens.text
                }))
                .background(Color::rgba8(0, 0, 0, 0))
        })
}

fn editor_tabs(shell: Shell) -> impl View {
    let rows_shell = shell.clone();
    let tabs_view = shell.clone();
    let tabs = dyn_stack(
        move || {
            rows_shell.tick.get();
            rows_shell.app.borrow().summaries()
        },
        |summary: &DocumentSummary| summary.id,
        move |summary| editor_tab(tabs_view.clone(), summary),
    );
    let tabs_style = shell;
    tabs.style(move |style| {
        tabs_style.tick.get();
        let app = tabs_style.app.borrow();
        let theme = app.theme();
        style
            .width_full()
            .min_height(38.0)
            .max_height(38.0)
            .flex_row()
            .items_center()
            .gap(2.0)
            .padding_horiz(6.0)
            .background(px(theme.tokens.panel))
            .border_bottom(1.0_f32)
            .border_color(px(theme.tokens.border))
    })
}

fn editor_tab(shell: Shell, summary: DocumentSummary) -> impl View {
    let id = summary.id;
    let name = summary
        .uri
        .file_name()
        .map(str::to_owned)
        .unwrap_or_else(|| "untitled".to_owned());
    let label_shell = shell.clone();
    let active_action_shell = shell.clone();
    let active_style_shell = shell.clone();
    let close_action_shell = shell.clone();
    let close_style_shell = shell.clone();
    h_stack((
        button(label(move || {
            label_shell.tick.get();
            let app = label_shell.app.borrow();
            let dirty = app
                .documents()
                .get(id)
                .map(|handle| handle.lock().is_dirty())
                .unwrap_or(false);
            format!("{name}{}", if dirty { " *" } else { "" })
        }))
        .action(move || active_action_shell.dispatch(AppCommand::SetActive(id)))
        .style(move |style| {
            active_style_shell.tick.get();
            let app = active_style_shell.app.borrow();
            let theme = app.theme();
            let active = active_style_shell.active.get() == Some(id);
            style
                .height(30.0)
                .padding_horiz(12.0)
                .items_center()
                .border_radius(5.0)
                .font_size(12.0)
                .color(px(if active {
                    theme.tokens.text
                } else {
                    theme.tokens.muted_text
                }))
                .background(px(if active {
                    theme.tokens.elevated_panel
                } else {
                    theme.tokens.panel
                }))
        }),
        button("x")
            .action(move || close_action_shell.dispatch(AppCommand::CloseFile(id)))
            .style(move |style| {
                close_style_shell.tick.get();
                let app = close_style_shell.app.borrow();
                let theme = app.theme();
                style
                    .height(24.0)
                    .width(20.0)
                    .justify_center()
                    .items_center()
                    .border_radius(4.0)
                    .font_size(11.0)
                    .color(px(theme.tokens.muted_text))
                    .background(Color::rgba8(0, 0, 0, 0))
            }),
    ))
    .style(|style| style.items_center().gap(0.0))
}

fn editor_area(shell: Shell) -> impl View {
    let build_shell = shell.clone();
    dyn_container(
        move || {
            shell.tick.get();
            shell.active.get().is_some()
        },
        move |has_document| {
            if has_document {
                code_surface(build_shell.clone()).into_any()
            } else {
                welcome(build_shell.clone()).into_any()
            }
        },
    )
}

fn welcome(shell: Shell) -> impl View {
    let title_shell = shell.clone();
    let subtitle_shell = shell.clone();
    let outer_shell = shell;
    v_stack((
        label(|| "K0").style(move |style| {
            title_shell.tick.get();
            let app = title_shell.app.borrow();
            let theme = app.theme();
            style
                .font_size(42.0)
                .font_bold()
                .color(px(theme.tokens.accent))
        }),
        label(|| "A native, collaborative code workspace.").style(move |style| {
            subtitle_shell.tick.get();
            let app = subtitle_shell.app.borrow();
            let theme = app.theme();
            style
                .font_size(14.0)
                .color(px(theme.tokens.muted_text))
        }),
        label(|| "Enter a folder path in the explorer, then choose a file.").style(
            |style| style.font_size(12.0).color(Color::rgba8(154, 146, 168, 255)),
        ),
    ))
    .style(move |style| {
        outer_shell.tick.get();
        let app = outer_shell.app.borrow();
        let theme = app.theme();
        style
            .size_full()
            .items_center()
            .justify_center()
            .gap(8.0)
            .background(px(theme.tokens.editor_background))
    })
}

fn code_surface(shell: Shell) -> impl View {
    let each_shell = shell.clone();
    let each = move || {
        each_shell.tick.get();
        let app = each_shell.app.borrow();
        let Some(document) = app.active_document() else {
            return Vec::new();
        };
        let Some(editor) = app.editor(document) else {
            return Vec::new();
        };
        let Some(handle) = app.documents().get(document) else {
            return Vec::new();
        };
        let guard = handle.lock();
        visible_lines(&guard, editor.viewport())
            .into_iter()
            .map(|line| LineItem { document, line })
            .collect::<Vec<_>>()
    };
    let view_shell = shell.clone();
    let lines = dyn_stack(
        each,
        |item: &LineItem| (item.document, item.line.index, item.line.text.clone()),
        move |item| code_line(view_shell.clone(), item),
    );
    let key_shell = shell.clone();
    let click_shell = shell.clone();
    let focus_shell = shell.clone();
    let style_shell = shell;
    scroll(lines)
        .keyboard_navigable()
        .on_event(EventListener::KeyDown, move |event| {
            key_shell.handle_key_event(event)
        })
        .on_click_cont(move |_| {
            click_shell
                .focus_editor
                .update(|value| *value = value.wrapping_add(1));
        })
        .request_focus(move || {
            let _ = focus_shell.active.get();
            let _ = focus_shell.focus_editor.get();
        })
        .style(move |style| {
            style_shell.tick.get();
            let app = style_shell.app.borrow();
            let theme = app.theme();
            style
                .size_full()
                .background(px(theme.tokens.editor_background))
        })
}

fn code_line(shell: Shell, item: LineItem) -> impl View {
    let index = item.line.index;
    let start = item.line.start;
    let end = item.line.end;
    let text = item.line.text.clone();
    let document = item.document;
    let number_shell = shell.clone();
    let layout_shell = shell.clone();
    let style_shell = shell;
    h_stack((
        label(move || format!("{}", index + 1)).style(move |style| {
            number_shell.tick.get();
            let app = number_shell.app.borrow();
            let theme = app.theme();
            let current = caret_line(&app, document) == Some(index);
            style
                .width(46.0)
                .padding_horiz(6.0)
                .justify_end()
                .font_family("monospace".to_string())
                .font_size(12.0)
                .color(px(if current {
                    theme.tokens.accent
                } else {
                    theme.tokens.muted_text
                }))
        }),
        rich_text(move || {
            layout_shell.tick.get();
            line_layout(&layout_shell, document, start, end, &text)
        })
        .style(|style| style.padding_horiz(10.0)),
    ))
    .style(move |style| {
        style_shell.tick.get();
        let app = style_shell.app.borrow();
        let theme = app.theme();
        let current = caret_line(&app, document) == Some(index);
        style
            .width_full()
            .min_height(21.0)
            .items_center()
            .background(px(if current {
                theme.tokens.elevated_panel
            } else {
                theme.tokens.editor_background
            }))
    })
}

fn bottom_panel(shell: Shell) -> impl View {
    let build_shell = shell.clone();
    dyn_container(
        move || {
            shell.tick.get();
            shell.show_terminal.get()
        },
        move |show| {
            if show {
                terminal_panel(build_shell.clone()).into_any()
            } else {
                empty().into_any()
            }
        },
    )
}

fn terminal_panel(shell: Shell) -> impl View {
    let log_view_shell = shell.clone();
    let log_style_shell = shell.clone();
    let input_shell = shell.clone();
    let send_shell = shell.clone();
    let new_shell = shell.clone();
    let close_shell = shell.clone();
    let clear_shell = shell.clone();
    let header_shell = shell.clone();
    let style_shell = shell.clone();
    v_stack((
        h_stack((
            label(|| "TERMINAL").style(move |style| {
                header_shell.tick.get();
                let app = header_shell.app.borrow();
                let theme = app.theme();
                style
                    .flex_grow(1.0_f32)
                    .font_size(10.0)
                    .font_bold()
                    .color(px(theme.tokens.muted_text))
            }),
            button("New")
                .action(move || {
                    new_shell.dispatch(AppCommand::OpenTerminal {
                        program: None,
                        cols: 100,
                        rows: 24,
                    });
                })
                .style(terminal_button_style(shell.clone())),
            button("Clear")
                .action(move || {
                    if let Some(id) = clear_shell.active_terminal() {
                        clear_shell
                            .terminal_logs
                            .borrow_mut()
                            .insert(id, String::new());
                        clear_shell
                            .tick
                            .update(|value| *value = value.wrapping_add(1));
                    }
                })
                .style(terminal_button_style(shell.clone())),
            button("Close")
                .action(move || {
                    if let Some(id) = close_shell.active_terminal() {
                        close_shell.dispatch(AppCommand::CloseTerminal(id));
                    }
                })
                .style(terminal_button_style(shell.clone())),
        ))
        .style(|style| style.width_full().items_center().gap(6.0)),
        scroll(label(move || {
            log_view_shell.tick.get();
            log_view_shell.terminal_text()
        }))
        .style(move |style| {
            log_style_shell.tick.get();
            let app = log_style_shell.app.borrow();
            let theme = app.theme();
            style
                .flex_grow(1.0_f32)
                .width_full()
                .min_height(80.0)
                .padding(8.0)
                .font_family("monospace".to_string())
                .font_size(12.0)
                .color(px(theme.tokens.terminal_foreground))
                .background(px(theme.tokens.terminal_background))
        }),
        h_stack((
            text_input(input_shell.terminal_input).style(move |style| {
                input_shell.tick.get();
                let app = input_shell.app.borrow();
                let theme = app.theme();
                style
                    .flex_grow(1.0_f32)
                    .height(26.0)
                    .padding_horiz(8.0)
                    .border(1.0_f32)
                    .border_radius(5.0)
                    .border_color(px(theme.tokens.border))
                    .background(px(theme.tokens.elevated_panel))
                    .color(px(theme.tokens.text))
                    .font_family("monospace".to_string())
                    .font_size(12.0)
            }),
            button("Send")
                .action(move || send_shell.send_terminal_input())
                .style(terminal_button_style(shell)),
        ))
        .style(|style| style.width_full().items_center().gap(6.0)),
    ))
    .style(move |style| {
        style_shell.tick.get();
        let app = style_shell.app.borrow();
        let theme = app.theme();
        style
            .width_full()
            .height(240.0)
            .padding(8.0)
            .gap(6.0)
            .background(px(theme.tokens.terminal_background))
            .border_top(1.0_f32)
            .border_color(px(theme.tokens.border))
    })
}

fn terminal_button_style(shell: Shell) -> impl Fn(Style) -> Style + 'static {
    move |style| {
        shell.tick.get();
        let app = shell.app.borrow();
        let theme = app.theme();
        style
            .height(24.0)
            .padding_horiz(8.0)
            .border_radius(4.0)
            .font_size(11.0)
            .color(px(theme.tokens.text))
            .background(px(theme.tokens.elevated_panel))
    }
}

fn status_bar(shell: Shell) -> impl View {
    let file_view = shell.clone();
    let file_style = shell.clone();
    let caret_view = shell.clone();
    let caret_style = shell.clone();
    let session_view = shell.clone();
    let session_style = shell.clone();
    let theme_view = shell.clone();
    let theme_style = shell.clone();
    let style_shell = shell;
    h_stack((
        label(move || {
            file_view.tick.get();
            let app = file_view.app.borrow();
            let Some(document) = app.active_document() else {
                return "No file open".to_owned();
            };
            let Some(handle) = app.documents().get(document) else {
                return "No file open".to_owned();
            };
            let guard = handle.lock();
            let name = guard
                .uri()
                .file_name()
                .unwrap_or("untitled")
                .to_owned();
            format!("{}  ·  {}", name, language_name(guard.language()))
        })
        .style(move |style| {
            file_style.tick.get();
            let app = file_style.app.borrow();
            let theme = app.theme();
            style
                .font_size(11.0)
                .color(px(theme.tokens.text))
        }),
        empty().style(|style| style.flex_grow(1.0_f32)),
        label(move || {
            caret_view.tick.get();
            let app = caret_view.app.borrow();
            app.active_document()
                .and_then(|document| {
                    let handle = app.documents().get(document)?;
                    let guard = handle.lock();
                    let selection = guard.primary_selection();
                    let (line, column) = guard.char_to_line_col(selection.head);
                    Some(format!("Ln {}, Col {}", line + 1, column + 1))
                })
                .unwrap_or_default()
        })
        .style(move |style| {
            caret_style.tick.get();
            let app = caret_style.app.borrow();
            let theme = app.theme();
            style
                .padding_horiz(10.0)
                .font_size(11.0)
                .color(px(theme.tokens.muted_text))
        }),
        label(move || {
            session_view.tick.get();
            let app = session_view.app.borrow();
            app.session()
                .map(|session| {
                    format!("{} online", session.presence().snapshot().len().max(1))
                })
                .unwrap_or_default()
        })
        .style(move |style| {
            session_style.tick.get();
            let app = session_style.app.borrow();
            let theme = app.theme();
            style
                .padding_horiz(10.0)
                .font_size(11.0)
                .color(px(theme.tokens.success))
        }),
        label(move || theme_view.theme_name.get()).style(move |style| {
            theme_style.tick.get();
            let app = theme_style.app.borrow();
            let theme = app.theme();
            style
                .padding_horiz(10.0)
                .font_size(11.0)
                .color(px(theme.tokens.muted_text))
        }),
    ))
    .style(move |style| {
        style_shell.tick.get();
        let app = style_shell.app.borrow();
        let theme = app.theme();
        style
            .width_full()
            .height(28.0)
            .padding_horiz(12.0)
            .items_center()
            .background(px(theme.tokens.panel))
            .border_top(1.0_f32)
            .border_color(px(theme.tokens.border))
    })
}

fn line_layout(
    shell: &Shell,
    document: DocumentId,
    start: usize,
    end: usize,
    text: &str,
) -> TextLayout {
    let app = shell.app.borrow();
    let theme = app.theme();
    let foreground = px(theme.tokens.editor_foreground);
    let base = Attrs::new()
        .family(FONT_FAMILY)
        .font_size(FONT_SIZE)
        .color(foreground);
    let mut attrs = AttrsList::new(base);
    if let Some(spans) = shell.spans.borrow().get(&document) {
        for span in spans {
            let local_start = span.range.start.max(start).saturating_sub(start);
            let local_end = span.range.end.min(end).saturating_sub(start);
            if local_start >= local_end || start.saturating_add(local_end) > end {
                continue;
            }
            let begin = char_to_byte(text, local_start);
            let finish = char_to_byte(text, local_end);
            if begin < finish {
                let color = token_color(theme, span.kind);
                attrs.add_span(
                    begin..finish,
                    Attrs::new()
                        .family(FONT_FAMILY)
                        .font_size(FONT_SIZE)
                        .color(color),
                );
            }
        }
    }
    let mut layout = TextLayout::new();
    let display = if text.is_empty() { " " } else { text };
    layout.set_text(display, attrs);
    layout
}

fn caret_line(app: &App, document: DocumentId) -> Option<usize> {
    let handle = app.documents().get(document)?;
    let guard = handle.lock();
    Some(guard.char_to_line_col(guard.primary_selection().head).0)
}

fn char_to_byte(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

fn token_color(theme: &Theme, kind: HighlightKind) -> Color {
    let tokens = &theme.tokens;
    let color = match kind {
        HighlightKind::Keyword => tokens.accent,
        HighlightKind::Function => tokens.success,
        HighlightKind::Type => tokens.warning,
        HighlightKind::String => tokens.success,
        HighlightKind::Comment => tokens.muted_text,
        HighlightKind::Number => tokens.warning,
        HighlightKind::Property => tokens.accent,
        HighlightKind::Constant => tokens.warning,
        HighlightKind::Variable => tokens.text,
        HighlightKind::Operator => tokens.muted_text,
    };
    px(color)
}

fn language_name(language: LanguageId) -> &'static str {
    language.display_name()
}

fn px(color: k0_domain::theme::Color) -> Color {
    Color::rgba8(color.r, color.g, color.b, color.a)
}

fn strip_terminal(data: &[u8]) -> String {
    let text = String::from_utf8_lossy(data);
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) | None => {}
            },
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                output.push('\n');
            }
            '\u{8}' => {
                output.pop();
            }
            other => output.push(other),
        }
    }
    output
}
