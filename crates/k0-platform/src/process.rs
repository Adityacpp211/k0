//! Child-process spawning and executable discovery.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use crate::error::PlatformError;

/// A declarative description of a child process to run.
#[derive(Debug, Clone, Default)]
pub struct ProcessSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

impl ProcessSpec {
    #[must_use]
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        if let Some(cwd) = &self.cwd {
            cmd.current_dir(cwd);
        }
        for (key, value) in &self.env {
            cmd.env(key, value);
        }
        cmd
    }
}

/// Spawn a child with piped stdin/stdout/stderr.
pub fn spawn_piped(spec: &ProcessSpec) -> Result<Child, PlatformError> {
    let mut cmd = spec.command();
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd.spawn().map_err(Into::into)
}

/// Run a child to completion, capturing its output.
pub fn run_captured(spec: &ProcessSpec) -> Result<Output, PlatformError> {
    spec.command().output().map_err(Into::into)
}

/// Locate an executable on `PATH`, honoring `PATHEXT` on Windows.
#[must_use]
pub fn find_executable(name: &str) -> Option<PathBuf> {
    let candidate = Path::new(name);
    if candidate.components().count() > 1 {
        return is_executable(candidate).then(|| candidate.to_path_buf());
    }

    let path_var = std::env::var_os("PATH")?;
    let extensions = executable_extensions();
    for dir in std::env::split_paths(&path_var) {
        for ext in &extensions {
            let mut file = dir.join(name);
            if !ext.is_empty() {
                file.set_extension(ext.trim_start_matches('.'));
            }
            if is_executable(&file) {
                return Some(file);
            }
        }
    }
    None
}

#[cfg(windows)]
fn executable_extensions() -> Vec<String> {
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    let mut ext = vec![String::new()];
    ext.extend(
        pathext
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase()),
    );
    ext
}

#[cfg(not(windows))]
fn executable_extensions() -> Vec<String> {
    vec![String::new()]
}

#[cfg(windows)]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(not(windows))]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_builds_args() {
        let spec = ProcessSpec::new("echo").arg("hello").args(["a", "b"]);
        assert_eq!(spec.program, "echo");
        assert_eq!(spec.args, vec!["hello", "a", "b"]);
    }

    #[test]
    fn finds_system_shell() {
        // `cmd` exists on Windows, `sh` on Unix.
        #[cfg(windows)]
        assert!(find_executable("cmd").is_some());
        #[cfg(not(windows))]
        assert!(find_executable("sh").is_some());
    }
}
