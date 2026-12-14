//! Session roles and capability policy.
//!
//! Permissions are enforced at the application/collaboration boundary, never
//! only by hiding UI controls. A malicious client can craft protocol messages
//! directly, so the host must check the sender role and capability for every
//! privileged request.

use serde::{Deserialize, Serialize};

/// A participant role in a collaboration session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Can view shared files and presence only.
    Viewer,
    /// Can view and edit shared buffers and request file operations.
    Editor,
    /// Runs the session, admits participants, and controls permissions.
    Host,
}

/// A discrete action that may require authorization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    ViewSharedFiles,
    EditSharedBuffers,
    SeePresence,
    RequestFileOperation,
    ApproveParticipants,
    ChangeSessionPermissions,
    ShareLocalTerminal,
}

impl Role {
    /// The static capability set granted by a role.
    ///
    /// `ShareLocalTerminal` is never statically granted, including for the host:
    /// it is a future, explicitly-enabled, separately threat-modeled feature.
    #[must_use]
    pub fn capabilities(self) -> &'static [Capability] {
        match self {
            Self::Viewer => &[Capability::ViewSharedFiles, Capability::SeePresence],
            Self::Editor => &[
                Capability::ViewSharedFiles,
                Capability::EditSharedBuffers,
                Capability::SeePresence,
                Capability::RequestFileOperation,
            ],
            Self::Host => &[
                Capability::ViewSharedFiles,
                Capability::EditSharedBuffers,
                Capability::SeePresence,
                Capability::RequestFileOperation,
                Capability::ApproveParticipants,
                Capability::ChangeSessionPermissions,
            ],
        }
    }

    /// Whether the role statically holds a capability.
    #[must_use]
    pub fn has(self, capability: Capability) -> bool {
        self.capabilities().contains(&capability)
    }
}

/// A per-session policy that maps roles to additional granted capabilities.
///
/// For the MVP the role capability sets are fixed; this type exists so the host
/// can later relax or tighten policy without changing call sites.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionPolicy {
    /// Extra capabilities granted to editors beyond their defaults.
    pub editor_grants: Vec<Capability>,
    /// Whether remote file operations are accepted at all.
    pub allow_remote_file_operations: bool,
}

impl Default for PermissionPolicy {
    fn default() -> Self {
        Self {
            editor_grants: Vec::new(),
            allow_remote_file_operations: true,
        }
    }
}

impl PermissionPolicy {
    /// Check whether `role` may perform `capability` under this policy.
    #[must_use]
    pub fn allows(&self, role: Role, capability: Capability) -> bool {
        if matches!(capability, Capability::ShareLocalTerminal) {
            return false;
        }
        if matches!(capability, Capability::RequestFileOperation)
            && !self.allow_remote_file_operations
        {
            return false;
        }
        role.has(capability) || (role == Role::Editor && self.editor_grants.contains(&capability))
    }

    /// Require a capability, returning a typed error otherwise.
    pub fn require(&self, role: Role, capability: Capability) -> Result<(), crate::DomainError> {
        if self.allows(role, capability) {
            Ok(())
        } else {
            Err(crate::DomainError::PermissionDenied { role, capability })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewers_cannot_edit() {
        let policy = PermissionPolicy::default();
        assert!(policy.allows(Role::Viewer, Capability::ViewSharedFiles));
        assert!(!policy.allows(Role::Viewer, Capability::EditSharedBuffers));
    }

    #[test]
    fn only_hosts_approve_participants() {
        let policy = PermissionPolicy::default();
        assert!(policy.allows(Role::Host, Capability::ApproveParticipants));
        assert!(!policy.allows(Role::Editor, Capability::ApproveParticipants));
    }

    #[test]
    fn terminal_sharing_is_never_granted() {
        let policy = PermissionPolicy::default();
        for role in [Role::Viewer, Role::Editor, Role::Host] {
            assert!(!policy.allows(role, Capability::ShareLocalTerminal));
        }
    }

    #[test]
    fn file_operations_can_be_disabled_by_policy() {
        let policy = PermissionPolicy {
            allow_remote_file_operations: false,
            ..PermissionPolicy::default()
        };
        assert!(!policy.allows(Role::Editor, Capability::RequestFileOperation));
        assert!(!policy.allows(Role::Host, Capability::RequestFileOperation));
    }
}
