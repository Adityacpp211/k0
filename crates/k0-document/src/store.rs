//! A thread-safe registry of canonical documents.

use std::collections::HashMap;
use std::sync::Arc;

use k0_domain::{DocumentId, FileUri, TextEdit};
use parking_lot::{Mutex, RwLock};

use crate::document::{AppliedEdit, Document, DocumentSnapshot, DocumentSummary};
use crate::error::DocumentError;

/// The service boundary through which the application and editor mutate text.
///
/// The UI never touches a `Document` directly; it dispatches edits here and
/// reads snapshots back. Disk persistence is handled above this layer.
pub trait DocumentService {
    fn open(&self, uri: FileUri, text: String) -> Result<DocumentId, DocumentError>;
    fn apply_edit(&self, id: DocumentId, edit: TextEdit) -> Result<AppliedEdit, DocumentError>;
    fn snapshot(&self, id: DocumentId) -> Result<DocumentSnapshot, DocumentError>;
    fn mark_saved(&self, id: DocumentId) -> Result<DocumentSnapshot, DocumentError>;
    fn close(&self, id: DocumentId) -> Result<(), DocumentError>;
}

/// Concurrent registry of open documents.
#[derive(Default)]
pub struct DocumentStore {
    docs: RwLock<HashMap<DocumentId, Arc<Mutex<Document>>>>,
}

impl DocumentStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a document with an explicit identifier (used when a document id
    /// is agreed during collaboration).
    pub fn open_with_id(
        &self,
        id: DocumentId,
        uri: FileUri,
        text: impl Into<String>,
    ) -> Result<DocumentId, DocumentError> {
        let mut docs = self.docs.write();
        if docs.contains_key(&id) {
            return Err(DocumentError::DuplicateDocument(id));
        }
        docs.insert(id, Arc::new(Mutex::new(Document::open(id, uri, text))));
        Ok(id)
    }

    /// Borrow the shared handle for a document.
    #[must_use]
    pub fn get(&self, id: DocumentId) -> Option<Arc<Mutex<Document>>> {
        self.docs.read().get(&id).cloned()
    }

    /// Find an open document by its URI.
    #[must_use]
    pub fn find_by_uri(&self, uri: &FileUri) -> Option<DocumentId> {
        self.docs
            .read()
            .iter()
            .find_map(|(id, doc)| (doc.lock().uri() == uri).then_some(*id))
    }

    /// Snapshot metadata for every open document.
    #[must_use]
    pub fn list(&self) -> Vec<DocumentSummary> {
        self.docs
            .read()
            .values()
            .map(|doc| doc.lock().summary())
            .collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.docs.read().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.docs.read().is_empty()
    }

    /// Undo the last local edit in a document.
    pub fn undo(&self, id: DocumentId) -> Result<Option<AppliedEdit>, DocumentError> {
        let doc = self.get(id).ok_or(DocumentError::UnknownDocument(id))?;
        let mut doc = doc.lock();
        doc.undo()
    }

    /// Redo the last undone edit in a document.
    pub fn redo(&self, id: DocumentId) -> Result<Option<AppliedEdit>, DocumentError> {
        let doc = self.get(id).ok_or(DocumentError::UnknownDocument(id))?;
        let mut doc = doc.lock();
        doc.redo()
    }
}

impl DocumentService for DocumentStore {
    fn open(&self, uri: FileUri, text: String) -> Result<DocumentId, DocumentError> {
        // Reuse an already-open document for the same URI.
        if let Some(existing) = self.find_by_uri(&uri) {
            return Ok(existing);
        }
        self.open_with_id(DocumentId::new(), uri, text)
    }

    fn apply_edit(&self, id: DocumentId, edit: TextEdit) -> Result<AppliedEdit, DocumentError> {
        let doc = self.get(id).ok_or(DocumentError::UnknownDocument(id))?;
        let mut doc = doc.lock();
        doc.apply_edit(edit)
    }

    fn snapshot(&self, id: DocumentId) -> Result<DocumentSnapshot, DocumentError> {
        let doc = self.get(id).ok_or(DocumentError::UnknownDocument(id))?;
        let doc = doc.lock();
        Ok(doc.snapshot())
    }

    fn mark_saved(&self, id: DocumentId) -> Result<DocumentSnapshot, DocumentError> {
        let doc = self.get(id).ok_or(DocumentError::UnknownDocument(id))?;
        let mut doc = doc.lock();
        doc.mark_saved();
        Ok(doc.snapshot())
    }

    fn close(&self, id: DocumentId) -> Result<(), DocumentError> {
        self.docs
            .write()
            .remove(&id)
            .map(|_| ())
            .ok_or(DocumentError::UnknownDocument(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k0_domain::EditOrigin;

    fn uri(name: &str) -> FileUri {
        FileUri::new(std::env::temp_dir().join(name)).unwrap()
    }

    #[test]
    fn open_reuses_existing_uri() {
        let store = DocumentStore::new();
        let a = store.open(uri("a.rs"), "fn main(){}".into()).unwrap();
        let b = store.open(uri("a.rs"), "different".into()).unwrap();
        assert_eq!(a, b);
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn edits_and_snapshots_roundtrip() {
        let store = DocumentStore::new();
        let id = store.open(uri("b.rs"), "abc".into()).unwrap();
        store
            .apply_edit(id, TextEdit::insert(3, "d", EditOrigin::LocalUser))
            .unwrap();
        let snap = store.snapshot(id).unwrap();
        assert_eq!(snap.text, "abcd");
        assert!(snap.is_dirty);
        store.mark_saved(id).unwrap();
        assert!(!store.snapshot(id).unwrap().is_dirty);
    }

    #[test]
    fn close_removes_document() {
        let store = DocumentStore::new();
        let id = store.open(uri("c.rs"), "x".into()).unwrap();
        store.close(id).unwrap();
        assert!(store.snapshot(id).is_err());
    }
}
