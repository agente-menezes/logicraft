//! Undo and redo for circuit edits.
use crate::circuit::{Circuit, CircuitEdit, EditPositions};
use std::collections::VecDeque;

const UNDO_LIMIT: usize = 100;

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<CircuitEdit>,
    redo: VecDeque<CircuitEdit>,
}

impl History {
    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    #[cfg(test)]
    pub(super) fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub(super) fn record(&mut self, edit: CircuitEdit) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(edit);
        self.redo.clear();
    }

    pub(super) fn step(
        &mut self,
        circuit: &mut Circuit,
        redo: bool,
    ) -> Option<(EditPositions, bool)> {
        let (source, destination) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let inverse = source.pop_back()?.apply(circuit);
        let positions = inverse.node_positions(circuit.nodes.len());
        let wires_changed = inverse.changes_wires();
        destination.push_back(inverse);
        Some((positions, wires_changed))
    }
}
