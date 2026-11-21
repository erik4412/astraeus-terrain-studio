//! Undo/redo of committed edits stored as exact before/after patches.

use crate::heightfield::{Heightfield, Rect};

pub struct Patch {
    pub(crate) rect: Rect,
    pub(crate) before: Vec<f32>,
    pub(crate) after: Vec<f32>,
}

/// One undoable change. Every command (brush stroke today; layers, splines or
/// AI results later) must reduce to an `Edit` so history stays exact.
pub struct Edit {
    label: String,
    patches: Vec<Patch>,
    bounds: Rect,
    id: u64,
}

impl Edit {
    pub(crate) fn new(label: &str, patches: Vec<Patch>) -> Option<Self> {
        let bounds = patches.iter().map(|p| p.rect).reduce(Rect::union)?;
        Some(Self { label: label.to_owned(), patches, bounds, id: 0 })
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn bounds(&self) -> Rect {
        self.bounds
    }
    pub fn byte_size(&self) -> usize {
        self.patches.iter().map(|p| (p.before.len() + p.after.len()) * 4).sum()
    }
}

/// Linear history. `state_id` identifies the current terrain state so callers
/// can tell whether it matches the last saved one.
pub struct History {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    max_entries: usize,
    next_id: u64,
    base_id: u64,
}

impl History {
    pub fn new(max_entries: usize) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), max_entries: max_entries.max(1), next_id: 1, base_id: 0 }
    }

    /// Records an already-applied edit and clears redo.
    pub fn push(&mut self, mut edit: Edit) {
        edit.id = self.next_id;
        self.next_id += 1;
        self.redo.clear();
        self.undo.push(edit);
        if self.undo.len() > self.max_entries {
            // shortcut: count-based cap; switch to a byte budget when large terrains make entries big.
            let dropped = self.undo.remove(0);
            self.base_id = dropped.id;
        }
    }

    pub fn undo(&mut self, field: &mut Heightfield) -> Option<Rect> {
        let e = self.undo.pop()?;
        for p in &e.patches {
            field.write_rect(p.rect, &p.before);
        }
        let r = e.bounds;
        self.redo.push(e);
        Some(r)
    }

    pub fn redo(&mut self, field: &mut Heightfield) -> Option<Rect> {
        let e = self.redo.pop()?;
        for p in &e.patches {
            field.write_rect(p.rect, &p.after);
        }
        let r = e.bounds;
        self.undo.push(e);
        Some(r)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(Edit::label)
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(Edit::label)
    }
    pub fn state_id(&self) -> u64 {
        self.undo.last().map_or(self.base_id, |e| e.id)
    }
    pub fn len(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }
    pub fn byte_size(&self) -> usize {
        self.undo.iter().chain(&self.redo).map(Edit::byte_size).sum()
    }
}
