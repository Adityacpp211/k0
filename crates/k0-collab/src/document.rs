//! A single Yrs-backed collaborative text document.
//!
//! Yrs text indices are UTF-8 byte offsets by default. K0's canonical offsets
//! are Unicode scalar (char) offsets, so local edits are converted through the
//! current text using [`k0_document::RopeBuffer`].

use k0_document::RopeBuffer;
use k0_domain::{DocumentId, ParticipantId, TextEdit};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{Doc, GetString, ReadTxn, StateVector, Text, TextRef, Transact, Update};

use crate::error::CollabError;

/// A Yrs document replica bound to a K0 [`DocumentId`].
pub struct SharedDocument {
    document_id: DocumentId,
    doc: Doc,
    text: TextRef,
}

impl SharedDocument {
    /// Create an empty shared document with an explicit Yrs client id.
    #[must_use]
    pub fn new(document_id: DocumentId, client_id: u64) -> Self {
        let doc = Doc::with_client_id(client_id);
        let text = doc.get_or_insert_text("content");
        Self {
            document_id,
            doc,
            text,
        }
    }

    /// Create a shared document with a client id derived from a participant.
    #[must_use]
    pub fn for_participant(document_id: DocumentId, participant: ParticipantId) -> Self {
        Self::new(document_id, client_id_for(participant))
    }

    /// Create a shared document seeded with existing text.
    #[must_use]
    pub fn from_text(
        document_id: DocumentId,
        client_id: u64,
        text: &str,
    ) -> Self {
        let document = Self::new(document_id, client_id);
        if !text.is_empty() {
            let mut txn = document.doc.transact_mut();
            document.text.insert(&mut txn, 0, text);
        }
        document
    }

    #[must_use]
    pub fn document_id(&self) -> DocumentId {
        self.document_id
    }

    #[must_use]
    pub fn client_id(&self) -> yrs::ClientID {
        self.doc.client_id()
    }

    /// Current text contents.
    #[must_use]
    pub fn text(&self) -> String {
        self.text.get_string(&self.doc.transact())
    }

    /// Number of bytes in the current text (Yrs index space).
    #[must_use]
    pub fn byte_len(&self) -> u32 {
        self.text.len(&self.doc.transact())
    }

    /// Apply a local K0 edit and return the encoded Yrs update describing it.
    #[must_use]
    pub fn apply_local_edit(&self, edit: &TextEdit) -> Vec<u8> {
        let before = self.doc.transact().state_vector();
        let current = self.text();
        let rope = RopeBuffer::from_text(&current);
        let start = rope.char_to_byte(edit.range.start) as u32;
        let end = rope.char_to_byte(edit.range.end) as u32;
        {
            let mut txn = self.doc.transact_mut();
            if end > start {
                self.text.remove_range(&mut txn, start, end - start);
            }
            if !edit.inserted_text.is_empty() {
                self.text.insert(&mut txn, start, &edit.inserted_text);
            }
        }
        self.doc.transact().encode_diff_v1(&before)
    }

    /// Integrate a remote update produced by a peer.
    pub fn apply_remote_update(&self, update: &[u8]) -> Result<(), CollabError> {
        let decoded = Update::decode_v1(update).map_err(|error| CollabError::Decode(error.to_string()))?;
        self.doc
            .transact_mut()
            .apply_update(decoded)
            .map_err(|error| CollabError::Decode(error.to_string()))?;
        Ok(())
    }

    /// Encode this replica's state vector.
    #[must_use]
    pub fn state_vector(&self) -> Vec<u8> {
        self.doc.transact().state_vector().encode_v1()
    }

    /// Encode the entire document state as a single update.
    #[must_use]
    pub fn full_update(&self) -> Vec<u8> {
        let txn = self.doc.transact();
        txn.encode_state_as_update_v1(&StateVector::default())
    }

    /// Encode everything this replica knows that `remote_state_vector` has not seen.
    pub fn update_since(&self, remote_state_vector: &[u8]) -> Result<Vec<u8>, CollabError> {
        let state_vector = StateVector::decode_v1(remote_state_vector)
            .map_err(|error| CollabError::Decode(error.to_string()))?;
        let txn = self.doc.transact();
        Ok(txn.encode_state_as_update_v1(&state_vector))
    }

    /// Access the underlying Yrs document (for advanced integrations).
    #[must_use]
    pub fn yrs(&self) -> &Doc {
        &self.doc
    }
}

/// Derive a stable Yrs client id (53-bit safe) from a participant UUID.
#[must_use]
pub fn client_id_for(participant: ParticipantId) -> u64 {
    let bytes = participant.as_uuid().as_bytes();
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(raw) & ((1u64 << 53) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use k0_domain::EditOrigin;
    use k0_domain::TextRange;

    fn insert_doc(id: DocumentId, seed: &str) -> SharedDocument {
        SharedDocument::from_text(id, 1, seed)
    }

    #[test]
    fn local_edit_round_trips_through_update() {
        let id = DocumentId::new();
        let a = insert_doc(id, "hello world");
        let b = SharedDocument::new(id, 2);
        b.apply_remote_update(&a.full_update()).unwrap();

        let edit = TextEdit::new(TextRange::new(6, 11), "there", EditOrigin::LocalUser);
        let update = a.apply_local_edit(&edit);
        b.apply_remote_update(&update).unwrap();

        assert_eq!(a.text(), "hello there");
        assert_eq!(b.text(), "hello there");
    }

    #[test]
    fn concurrent_inserts_converge() {
        let id = DocumentId::new();
        let a = insert_doc(id, "");
        let b = SharedDocument::new(id, 2);

        let edit_a = TextEdit::insert(0, "abc", EditOrigin::LocalUser);
        let edit_b = TextEdit::insert(0, "xyz", EditOrigin::LocalUser);
        let update_a = a.apply_local_edit(&edit_a);
        let update_b = b.apply_local_edit(&edit_b);

        a.apply_remote_update(&update_b).unwrap();
        b.apply_remote_update(&update_a).unwrap();

        assert_eq!(a.text(), b.text());
        assert_eq!(a.text().chars().count(), 6);
    }

    #[test]
    fn state_vector_diffs_are_minimal_and_convergent() {
        let id = DocumentId::new();
        let a = insert_doc(id, "abc");
        let b = SharedDocument::new(id, 2);

        let remote_sv = b.state_vector();
        let edit = TextEdit::insert(3, "def", EditOrigin::LocalUser);
        let _ = a.apply_local_edit(&edit);

        let diff = a.update_since(&remote_sv).unwrap();
        b.apply_remote_update(&diff).unwrap();
        assert_eq!(b.text(), "abcdef");

        // A second diff against the same state vector still contains the change
        // (updates are idempotent when applied again).
        b.apply_remote_update(&a.update_since(&remote_sv).unwrap()).unwrap();
        assert_eq!(b.text(), "abcdef");
    }

    #[test]
    fn unicode_edits_respect_char_offsets() {
        let id = DocumentId::new();
        let a = insert_doc(id, "héllo");
        let b = SharedDocument::new(id, 2);
        b.apply_remote_update(&a.full_update()).unwrap();

        // Replace the accented character (char offset 1) with 'e'.
        let edit = TextEdit::new(TextRange::new(1, 2), "e", EditOrigin::LocalUser);
        let update = a.apply_local_edit(&edit);
        b.apply_remote_update(&update).unwrap();
        assert_eq!(a.text(), "hello");
        assert_eq!(b.text(), "hello");
    }
}
