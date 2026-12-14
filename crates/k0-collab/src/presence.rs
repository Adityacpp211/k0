//! Ephemeral presence and cursor awareness.
//!
//! Presence is not persisted in the CRDT: it is a time-bounded registry of who
//! is connected and where their cursor is. Stale entries are pruned by the host.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use k0_domain::ParticipantId;
use k0_protocol::message::{AwarenessUpdate, CursorPosition};
use parking_lot::Mutex;

struct Entry {
    update: AwarenessUpdate,
    seen: Instant,
}

/// A time-bounded map of participant presence.
pub struct Presence {
    ttl: Duration,
    entries: Mutex<HashMap<ParticipantId, Entry>>,
}

impl Presence {
    #[must_use]
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Insert or refresh a participant's presence. Inactive updates remove it.
    pub fn upsert(&self, update: AwarenessUpdate) {
        let mut entries = self.entries.lock();
        if !update.active {
            entries.remove(&update.participant_id);
            return;
        }
        entries.insert(
            update.participant_id,
            Entry {
                update,
                seen: Instant::now(),
            },
        );
    }

    /// Update just the cursor of a known participant.
    pub fn set_cursor(&self, participant_id: ParticipantId, cursor: Option<CursorPosition>) {
        let mut entries = self.entries.lock();
        if let Some(entry) = entries.get_mut(&participant_id) {
            entry.update.cursor = cursor;
            entry.seen = Instant::now();
        }
    }

    pub fn remove(&self, participant_id: ParticipantId) -> Option<AwarenessUpdate> {
        self.entries
            .lock()
            .remove(&participant_id)
            .map(|entry| entry.update)
    }

    #[must_use]
    pub fn get(&self, participant_id: ParticipantId) -> Option<AwarenessUpdate> {
        self.entries
            .lock()
            .get(&participant_id)
            .map(|entry| entry.update.clone())
    }

    /// All currently-active participants, sorted by id for deterministic output.
    #[must_use]
    pub fn snapshot(&self) -> Vec<AwarenessUpdate> {
        let mut updates: Vec<_> = self
            .entries
            .lock()
            .values()
            .map(|entry| entry.update.clone())
            .collect();
        updates.sort_by_key(|update| update.participant_id);
        updates
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.lock().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[must_use]
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Drop entries not refreshed within the TTL, returning their ids.
    pub fn prune(&self) -> Vec<ParticipantId> {
        let now = Instant::now();
        let mut entries = self.entries.lock();
        let stale: Vec<ParticipantId> = entries
            .iter()
            .filter(|(_, entry)| now.duration_since(entry.seen) >= self.ttl)
            .map(|(id, _)| *id)
            .collect();
        for id in &stale {
            entries.remove(id);
        }
        stale
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k0_domain::theme::Color;

    fn update(id: ParticipantId, active: bool) -> AwarenessUpdate {
        AwarenessUpdate {
            participant_id: id,
            display_name: "Test".into(),
            color: Color::rgb(1, 2, 3),
            cursor: None,
            active,
        }
    }

    #[test]
    fn active_updates_are_tracked_and_inactive_removed() {
        let presence = Presence::new(Duration::from_secs(30));
        let id = ParticipantId::new();
        presence.upsert(update(id, true));
        assert_eq!(presence.len(), 1);
        presence.upsert(update(id, false));
        assert!(presence.is_empty());
    }

    #[test]
    fn prune_drops_stale_entries() {
        let presence = Presence::new(Duration::from_millis(10));
        let id = ParticipantId::new();
        presence.upsert(update(id, true));
        std::thread::sleep(Duration::from_millis(25));
        let stale = presence.prune();
        assert_eq!(stale, vec![id]);
        assert!(presence.is_empty());
    }

    #[test]
    fn cursor_updates_only_known_participants() {
        let presence = Presence::new(Duration::from_secs(30));
        let id = ParticipantId::new();
        let cursor = CursorPosition {
            document_id: k0_domain::DocumentId::new(),
            anchor: 3,
            head: 5,
        };
        presence.set_cursor(id, Some(cursor));
        assert!(presence.get(id).is_none());
        presence.upsert(update(id, true));
        presence.set_cursor(id, Some(cursor));
        assert_eq!(presence.get(id).unwrap().cursor, Some(cursor));
    }
}
