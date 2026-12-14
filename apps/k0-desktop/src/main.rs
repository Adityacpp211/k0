//! Native desktop entry point for K0.

use std::path::PathBuf;

fn main() {
    init_tracing();
    let workspace = workspace_argument();
    if let Some(path) = workspace.as_ref() {
        tracing::info!(path = %path.display(), "opening workspace");
    }
    k0_ui::run(workspace);
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

fn workspace_argument() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--workspace" | "-w" => return args.next().map(PathBuf::from),
            value if value.starts_with('-') => continue,
            value => return Some(PathBuf::from(value)),
        }
    }
    std::env::var_os("K0_WORKSPACE").map(PathBuf::from)
}
