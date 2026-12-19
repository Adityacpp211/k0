//! Session roster, roles, and permission enforcement.
//!
//! The host is authoritative: privileged protocol messages must be checked
//! against the sender's role here, not merely hidden in the UI.

use std::collections::HashMap;

use k0_domain::{
    Capability, DocumentId, ParticipantId, PermissionPolicy, Role, SessionId,
};
use serde::{Deserialize, Serialize};
use parking_lot::Mutex;

use crate::document::SharedDocument;
use crate::error::CollabError;
use crate::presence::Presence;
use k0_protocol::message::{AwarenessUpdate, CursorPosition, ParticipantInfo};
use std::time::Duration;

/// Serializable roster summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub session_id: SessionId,
    pub name: String,
    pub participants: Vec<ParticipantInfo>,
    pub policy: PermissionPolicy,
}

/// Authoritative participant roster and permission policy for a session.
pub struct SessionState {
    session_id: SessionId,
    name: String,
    policy: PermissionPolicy,
    participants: Mutex<HashMap<ParticipantId, ParticipantInfo>>,
}

impl SessionState {
    #[must_use]
    pub fn new(session_id: SessionId, name: impl Into<String>, policy: PermissionPolicy) -> Self {
        Self {
            session_id,
            name: name.into(),
            policy,
            participants: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn policy(&self) -> &PermissionPolicy {
        &self.policy
    }

    /// Add a participant without a permission check (used at session creation).
    fn insert(&self, participant: ParticipantInfo) {
        self.participants
            .lock()
            .insert(participant.id, participant);
    }

    /// Admit a participant on behalf of `actor`, requiring approval rights.
    pub fn admit(
        &self,
        actor: ParticipantId,
        participant: ParticipantInfo,
    ) -> Result<(), CollabError> {
        self.require(actor, Capability::ApproveParticipants)?;
        self.insert(participant);
        Ok(())
    }

    pub fn leave(&self, participant_id: ParticipantId) -> Option<ParticipantInfo> {
        self.participants.lock().remove(&participant_id)
    }

    /// Change a role on behalf of `actor`, requiring permission-management rights.
    pub fn set_role_as(
        &self,
        actor: ParticipantId,
        target: ParticipantId,
        role: Role,
    ) -> Result<(), CollabError> {
        self.require(actor, Capability::ChangeSessionPermissions)?;
        let mut participants = self.participants.lock();
        let participant = participants
            .get_mut(&target)
            .ok_or(CollabError::UnknownParticipant)?;
        participant.role = role;
        Ok(())
    }

    #[must_use]
    pub fn participant(&self, participant_id: ParticipantId) -> Option<ParticipantInfo> {
        self.participants.lock().get(&participant_id).cloned()
    }

    #[must_use]
    pub fn role(&self, participant_id: ParticipantId) -> Option<Role> {
        self.participants
            .lock()
            .get(&participant_id)
            .map(|participant| participant.role)
    }

    #[must_use]
    pub fn contains(&self, participant_id: ParticipantId) -> bool {
        self.participants.lock().contains_key(&participant_id)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.participants.lock().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Participants sorted by display name.
    #[must_use]
    pub fn participants(&self) -> Vec<ParticipantInfo> {
        let mut participants: Vec<_> = self.participants.lock().values().cloned().collect();
        participants.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        participants
    }

    #[must_use]
    pub fn allows(&self, participant_id: ParticipantId, capability: Capability) -> bool {
        self.role(participant_id)
            .is_some_and(|role| self.policy.allows(role, capability))
    }

    /// Require that a participant holds a capability.
    pub fn require(
        &self,
        participant_id: ParticipantId,
        capability: Capability,
    ) -> Result<(), CollabError> {
        let role = self
            .role(participant_id)
            .ok_or(CollabError::UnknownParticipant)?;
        if self.policy.allows(role, capability) {
            Ok(())
        } else {
            Err(CollabError::PermissionDenied(format!(
                "{role:?} may not {capability:?}"
            )))
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            session_id: self.session_id,
            name: self.name.clone(),
            participants: self.participants(),
            policy: self.policy.clone(),
        }
    }
}

/// A local participant's view of a collaboration session.
pub struct CollaborationSession {
    session: SessionState,
    document: SharedDocument,
    presence: Presence,
    local_id: ParticipantId,
}

impl CollaborationSession {
    /// Create a session hosted by `local`.
    #[must_use]
    pub fn new(
        session_id: SessionId,
        name: impl Into<String>,
        policy: PermissionPolicy,
        local: ParticipantInfo,
        document: SharedDocument,
    ) -> Self {
        let local_id = local.id;
        let session = SessionState::new(session_id, name, policy);
        session.insert(local);
        Self {
            session,
            document,
            presence: Presence::new(Duration::from_secs(30)),
            local_id,
        }
    }

    #[must_use]
    pub fn session(&self) -> &SessionState {
        &self.session
    }

    #[must_use]
    pub fn document(&self) -> &SharedDocument {
        &self.document
    }

    #[must_use]
    pub fn document_id(&self) -> DocumentId {
        self.document.document_id()
    }

    #[must_use]
    pub fn presence(&self) -> &Presence {
        &self.presence
    }

    #[must_use]
    pub fn local_id(&self) -> ParticipantId {
        self.local_id
    }

    /// Apply a local edit if this participant may edit shared buffers.
    ///
    /// Returns `None` for edit origins that must not be mirrored to the CRDT.
    pub fn local_edit(&self, edit: &k0_domain::TextEdit) -> Result<Option<Vec<u8>>, CollabError> {
        if !edit.origin.should_mirror_to_crdt() {
            return Ok(None);
        }
        self.session
            .require(self.local_id, Capability::EditSharedBuffers)?;
        Ok(Some(self.document.apply_local_edit(edit)))
    }

    /// Apply a remote update only if the sender may edit shared buffers.
    pub fn remote_update(
        &self,
        from: ParticipantId,
        update: &[u8],
    ) -> Result<(), CollabError> {
        self.session
            .require(from, Capability::EditSharedBuffers)?;
        self.document.apply_remote_update(update)
    }

    /// Build an awareness update describing the local participant.
    #[must_use]
    pub fn local_awareness(&self, cursor: Option<CursorPosition>) -> Option<AwarenessUpdate> {
        let participant = self.session.participant(self.local_id)?;
        Some(AwarenessUpdate {
            participant_id: participant.id,
            display_name: participant.display_name,
            color: participant.color,
            cursor,
            active: true,
        })
    }

    /// Record a remote awareness update on behalf of the authenticated `from`
    /// participant. The sender must be admitted and may only publish awareness
    /// for their own participant id.
    pub fn apply_awareness(
        &self,
        from: ParticipantId,
        update: AwarenessUpdate,
    ) -> Result<(), CollabError> {
        if update.participant_id != from {
            return Err(CollabError::PermissionDenied(
                "may not publish awareness for another participant".to_owned(),
            ));
        }
        if !self.session.contains(from) {
            return Err(CollabError::UnknownParticipant);
        }
        self.presence.upsert(update);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k0_domain::theme::Color;
    use k0_domain::EditOrigin;

    fn participant(name: &str, role: Role) -> ParticipantInfo {
        ParticipantInfo {
            id: ParticipantId::new(),
            display_name: name.into(),
            role,
            color: Color::rgb(10, 20, 30),
        }
    }

    fn session() -> (CollaborationSession, ParticipantInfo, ParticipantInfo) {
        let host = participant("Host", Role::Host);
        let editor = participant("Editor", Role::Editor);
        let document = SharedDocument::new(DocumentId::new(), 1);
        let session = CollaborationSession::new(
            SessionId::new(),
            "Test",
            PermissionPolicy::default(),
            host.clone(),
            document,
        );
        session.session().insert(editor.clone());
        (session, host, editor)
    }

    #[test]
    fn only_editors_and_hosts_may_edit() {
        let (session, _host, editor) = session();
        let edit = k0_domain::TextEdit::insert(0, "hi", EditOrigin::LocalUser);
        // The local participant is the host, so this succeeds.
        assert!(session.local_edit(&edit).unwrap().is_some());

        let viewer = participant("Viewer", Role::Viewer);
        session.session().insert(viewer.clone());
        let result = session.remote_update(
            viewer.id,
            &session.document().full_update(),
        );
        assert!(matches!(result, Err(CollabError::PermissionDenied(_))));

        assert!(session
            .remote_update(editor.id, &session.document().full_update())
            .is_ok());
    }

    #[test]
    fn only_host_changes_permissions() {
        let (session, _host, editor) = session();
        let target = participant("Target", Role::Viewer);
        session.session().insert(target.clone());
        let result = session
            .session()
            .set_role_as(editor.id, target.id, Role::Editor);
        assert!(matches!(result, Err(CollabError::PermissionDenied(_))));
    }

    #[test]
    fn remote_edits_must_not_be_mirrored() {
        let (session, _host, _editor) = session();
        let edit = k0_domain::TextEdit::insert(0, "x", EditOrigin::RemotePeer);
        assert!(session.local_edit(&edit).unwrap().is_none());
    }

    #[test]
    fn awareness_requires_known_participant() {
        let (session, _host, _editor) = session();
        let stranger = participant("Stranger", Role::Viewer);
        let update = AwarenessUpdate {
            participant_id: stranger.id,
            display_name: "Stranger".into(),
            color: Color::rgb(0, 0, 0),
            cursor: None,
            active: true,
        };
        assert!(matches!(
            session.apply_awareness(stranger.id, update),
            Err(CollabError::UnknownParticipant)
        ));
    }
}
