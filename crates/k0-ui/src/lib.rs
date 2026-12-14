//! K0's native UI shell, built on Floem.
//!
//! The shell is a thin rendering and input layer over [`k0_app::App`]. Every user
//! intention is translated into an [`k0_app::AppCommand`], and every state
//! change is rendered from the resulting [`k0_app::AppEvent`]s. The UI never
//! touches documents, the filesystem, or terminals directly.

mod shell;

use std::path::PathBuf;

use floem::window::WindowConfig;
use floem::AppEvent as FloemAppEvent;
use floem::Application;
use k0_app::App;
use k0_platform::AppPaths;

/// Start K0 with the default on-disk storage and an optional workspace root.
pub fn run(initial_workspace: Option<PathBuf>) {
    run_with_app(default_app(), initial_workspace);
}

/// Start K0 with an application instance supplied by the caller.
pub fn run_with_app(app: App, initial_workspace: Option<PathBuf>) {
    let shell = shell::Shell::new(app, initial_workspace);
    let shutdown = shell.clone();
    Application::new()
        .on_event(move |event| {
            if matches!(event, FloemAppEvent::WillTerminate) {
                shutdown.shutdown();
            }
        })
        .window(
            move |_| shell::build(shell),
            Some(
                WindowConfig::default()
                    .title("K0")
                    .size((1280.0, 820.0)),
            ),
        )
        .run();
}

fn default_app() -> App {
    match AppPaths::discover() {
        Ok(paths) => {
            if let Err(error) = paths.ensure() {
                tracing::warn!(%error, "could not create application directories");
                return App::new();
            }
            match App::open_storage(paths.database_path()) {
                Ok(app) => app,
                Err(error) => {
                    tracing::warn!(%error, "could not open local database; using in-memory state");
                    App::new()
                }
            }
        }
        Err(error) => {
            tracing::warn!(%error, "could not resolve application directories");
            App::new()
        }
    }
}
