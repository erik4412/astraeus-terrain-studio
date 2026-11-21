//! Snapshot history. Each entry is a whole [`Document`] whose rasters share
//! unchanged tiles with neighbouring entries, so undo/redo restore heights,
//! masks, materials, layers and splines exactly. Memory is bounded by a byte
//! budget over unshared tiles; the oldest entries are dropped first.

use crate::document::Document;

pub struct Entry {
    pub label: String,
    pub doc: Document,
    bytes: usize,
    id: u64,
}

pub struct History {
    entries: Vec<Entry>,
    index: usize,
    budget: usize,
    next_id: u64,
}

impl History {
    pub fn new(doc: Document, budget_bytes: usize) -> Self {
        let bytes = doc.unshared_bytes(None);
        Self { entries: vec![Entry { label: "Open".into(), doc, bytes, id: 0 }], index: 0, budget: budget_bytes, next_id: 1 }
    }

    /// Records `doc` as the new current state and clears redo.
    pub fn push(&mut self, label: &str, doc: Document) {
        self.entries.truncate(self.index + 1);
        let bytes = doc.unshared_bytes(Some(&self.entries[self.index].doc));
        self.entries.push(Entry { label: label.into(), doc, bytes, id: self.next_id });
        self.next_id += 1;
        self.index += 1;
        while self.byte_size() > self.budget && self.index > 1 {
            self.entries.remove(0);
            self.index -= 1;
        }
    }

    pub fn current(&self) -> &Document {
        &self.entries[self.index].doc
    }

    pub fn undo(&mut self) -> Option<&Document> {
        if self.index == 0 {
            return None;
        }
        self.index -= 1;
        Some(&self.entries[self.index].doc)
    }

    pub fn redo(&mut self) -> Option<&Document> {
        if self.index + 1 >= self.entries.len() {
            return None;
        }
        self.index += 1;
        Some(&self.entries[self.index].doc)
    }

    pub fn can_undo(&self) -> bool {
        self.index > 0
    }
    pub fn can_redo(&self) -> bool {
        self.index + 1 < self.entries.len()
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.can_undo().then(|| self.entries[self.index].label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.entries.get(self.index + 1).map(|e| e.label.as_str())
    }
    /// Identifies the current state (for unsaved-change tracking).
    pub fn state_id(&self) -> u64 {
        self.entries[self.index].id
    }
    /// (undo steps available, redo steps available)
    pub fn len(&self) -> (usize, usize) {
        (self.index, self.entries.len() - 1 - self.index)
    }
    pub fn is_empty(&self) -> bool {
        self.entries.len() <= 1
    }
    pub fn byte_size(&self) -> usize {
        self.entries.iter().map(|e| e.bytes).sum()
    }
    pub fn budget(&self) -> usize {
        self.budget
    }
    /// Labels oldest → newest and the current index.
    pub fn labels(&self) -> (Vec<&str>, usize) {
        (self.entries.iter().map(|e| e.label.as_str()).collect(), self.index)
    }
}
