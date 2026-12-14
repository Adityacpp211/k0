//! Shell profile discovery.

use serde::{Deserialize, Serialize};

/// A shell the user can launch in a terminal tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellProfile {
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
}

impl ShellProfile {
    fn new(label: &str, program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            label: label.to_owned(),
            program: program.into(),
            args,
        }
    }
}

/// The platform's default shell profile.
#[must_use]
pub fn default_shell() -> ShellProfile {
    let candidates = known_shells();
    candidates
        .into_iter()
        .next()
        .unwrap_or_else(fallback_shell)
}

/// Shell profiles that are actually present on this machine.
#[must_use]
pub fn known_shells() -> Vec<ShellProfile> {
    #[cfg(windows)]
    {
        let mut shells = Vec::new();
        if let Some(pwsh) = crate::process::find_executable("pwsh") {
            shells.push(ShellProfile::new(
                "PowerShell 7",
                pwsh.display().to_string(),
                vec!["-NoLogo".to_owned()],
            ));
        }
        if let Some(powershell) = crate::process::find_executable("powershell") {
            shells.push(ShellProfile::new(
                "Windows PowerShell",
                powershell.display().to_string(),
                vec!["-NoLogo".to_owned()],
            ));
        }
        if let Some(cmd) = crate::process::find_executable("cmd") {
            shells.push(ShellProfile::new("Command Prompt", cmd.display().to_string(), vec![]));
        }
        shells
    }
    #[cfg(not(windows))]
    {
        let mut shells = Vec::new();
        if let Ok(shell) = std::env::var("SHELL") {
            shells.push(ShellProfile::new("Default Shell", shell, Vec::new()));
        }
        if let Some(bash) = crate::process::find_executable("bash") {
            shells.push(ShellProfile::new(
                "Bash",
                bash.display().to_string(),
                Vec::new(),
            ));
        }
        if let Some(zsh) = crate::process::find_executable("zsh") {
            shells.push(ShellProfile::new(
                "Zsh",
                zsh.display().to_string(),
                Vec::new(),
            ));
        }
        shells
    }
}

fn fallback_shell() -> ShellProfile {
    #[cfg(windows)]
    {
        ShellProfile::new("Command Prompt", "cmd.exe", vec![])
    }
    #[cfg(not(windows))]
    {
        ShellProfile::new("Shell", "/bin/sh", vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shell_has_program() {
        let shell = default_shell();
        assert!(!shell.program.is_empty());
    }
}
