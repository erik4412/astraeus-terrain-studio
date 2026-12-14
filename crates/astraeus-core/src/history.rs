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

/// Named snapshots a history keeps (F16); they share unchanged tiles with the history.
pub const MAX_SNAPSHOTS: usize = 16;

pub struct Snapshot {
    pub name: String,
    pub doc: Document,
    bytes: usize,
}

pub struct History {
    entries: Vec<Entry>,
    index: usize,
    budget: usize,
    next_id: u64,
    snapshots: Vec<Snapshot>,
}

impl History {
    pub fn new(doc: Document, budget_bytes: usize) -> Self {
        let bytes = doc.unshared_bytes(None);
        Self { entries: vec![Entry { label: "Open".into(), doc, bytes, id: 0 }], index: 0, budget: budget_bytes, next_id: 1, snapshots: vec![] }
    }

    /// Moves to history entry `index` (0 = oldest kept), like several undos or redos at once (F16).
    pub fn jump_to(&mut self, index: usize) -> Option<&Document> {
        if index >= self.entries.len() || index == self.index {
            return None;
        }
        self.index = index;
        Some(&self.entries[index].doc)
    }

    /// Keeps the current state under `name` (≤ 80 characters). Refused when [`MAX_SNAPSHOTS`] are kept.
    pub fn take_snapshot(&mut self, name: &str) -> bool {
        if self.snapshots.len() >= MAX_SNAPSHOTS {
            return false;
        }
        let doc = self.current().clone();
        let bytes = doc.unshared_bytes(Some(self.current()));
        self.snapshots.push(Snapshot { name: name.chars().take(80).collect(), doc, bytes });
        true
    }

    pub fn snapshots(&self) -> &[Snapshot] {
        &self.snapshots
    }

    pub fn remove_snapshot(&mut self, k: usize) {
        if k < self.snapshots.len() {
            self.snapshots.remove(k);
        }
    }

    /// Records `doc` as the new current state and clears redo.
    pub fn push(&mut self, label: &str, doc: Document) {
        self.entries.truncate(self.index + 1);
        let bytes = doc.unshared_bytes(Some(&self.entries[self.index].doc));
        self.entries.push(Entry { label: label.into(), doc, bytes, id: self.next_id });
        self.next_id += 1;
        self.index += 1;
        while self.entries.iter().map(|e| e.bytes).sum::<usize>() > self.budget && self.index > 1 {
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
    /// Bytes not shared between history entries (snapshots share tiles with the entry they were taken from, so they
    /// add little until the terrain they hold is edited away).
    pub fn byte_size(&self) -> usize {
        self.entries.iter().map(|e| e.bytes).sum::<usize>() + self.snapshots.iter().map(|s| s.bytes).sum::<usize>()
    }
    pub fn budget(&self) -> usize {
        self.budget
    }
    /// Labels oldest → newest and the current index.
    pub fn labels(&self) -> (Vec<&str>, usize) {
        (self.entries.iter().map(|e| e.label.as_str()).collect(), self.index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heightfield::{Heightfield, TerrainSpec};

    fn doc_at(h: f32) -> Document {
        Document::from_base(&Heightfield::flat(TerrainSpec::from_footprint(64.0, 64.0, 4.0).unwrap(), h).unwrap())
    }

    #[test]
    fn jump_and_snapshots() {
        let mut h = History::new(doc_at(0.0), 1 << 30);
        for k in 1..=4 {
            h.push(&format!("step {k}"), doc_at(k as f32));
        }
        assert_eq!(h.jump_to(1).map(|d| d.base.get(0, 0)), Some(1.0));
        assert_eq!(h.len(), (1, 3), "redo kept after a jump back");
        assert!(h.jump_to(1).is_none() && h.jump_to(9).is_none());
        assert!(h.take_snapshot("one"));
        h.jump_to(4);
        assert_eq!((h.snapshots()[0].name.as_str(), h.snapshots()[0].doc.base.get(0, 0)), ("one", 1.0));
        for _ in 1..MAX_SNAPSHOTS {
            assert!(h.take_snapshot("x"));
        }
        assert!(!h.take_snapshot("too many"), "bounded");
        h.remove_snapshot(0);
        assert_eq!(h.snapshots().len(), MAX_SNAPSHOTS - 1);
    }
}
