//! Undo, redo and recording project changes in the history.

use super::FloorPlanApp;
use crate::domain::model::Project;
use crate::domain::protection::hypotheses::{
    HypothesisSource, hold_favourable_changes, track_changes,
};

impl FloorPlanApp {
    pub(super) fn undo(&mut self) {
        let before = self.project.clone();
        let label = self.history.next_undo_label().map(str::to_owned);
        if self.history.undo(&mut self.project) {
            // Undoing is an edit for LAN peers too.
            self.collab.broadcast_edit(
                &before,
                &self.project,
                format!("Desfeito: {}", label.as_deref().unwrap_or("ação")),
            );
            self.sync_report = crate::domain::dependencies::DependencySyncReport::default();
            self.note_plan_change(&before, false);
            self.dirty = true;
            self.recovery_pending = true;
            self.revalidate_selection();
            self.revalidate_linked_tab_selections();
            self.item_drag = None;
            self.vertex_drag = None;
            self.box_select = None;
            self.dimension_edit = None;
            self.drag_initial_project = None;
            self.cancel_creation();
            self.pending_room = None;
            self.sync_inspector_fields();
            self.message = match label {
                Some(name) => format!("Desfeito: {name}."),
                None => "Ação desfeita.".to_owned(),
            };
        }
    }

    pub(super) fn redo(&mut self) {
        let before = self.project.clone();
        let label = self.history.next_redo_label().map(str::to_owned);
        if self.history.redo(&mut self.project) {
            self.collab.broadcast_edit(
                &before,
                &self.project,
                format!("Refeito: {}", label.as_deref().unwrap_or("ação")),
            );
            self.sync_report = crate::domain::dependencies::DependencySyncReport::default();
            self.note_plan_change(&before, false);
            self.dirty = true;
            self.recovery_pending = true;
            self.revalidate_selection();
            self.revalidate_linked_tab_selections();
            self.item_drag = None;
            self.vertex_drag = None;
            self.box_select = None;
            self.dimension_edit = None;
            self.drag_initial_project = None;
            self.cancel_creation();
            self.pending_room = None;
            self.sync_inspector_fields();
            self.message = match label {
                Some(name) => format!("Refeito: {name}."),
                None => "Ação refeita.".to_owned(),
            };
        }
    }

    /// Undoes `steps` actions in sequence (used by the history dropdown).
    pub(super) fn undo_steps(&mut self, steps: usize) {
        for _ in 0..steps {
            if !self.history.can_undo() {
                break;
            }
            self.undo();
        }
    }

    /// Redoes `steps` actions in sequence (used by the history dropdown).
    pub(super) fn redo_steps(&mut self, steps: usize) {
        for _ in 0..steps {
            if !self.history.can_redo() {
                break;
            }
            self.redo();
        }
    }

    /// Records `previous` as the undo step of the edit just made, once the
    /// constraints have been kept (moving what the edit did not touch).
    /// Returns false when the constraints refused the edit, or undid it,
    /// leaving the project as it was; the message then says why, and the
    /// caller must not announce a change.
    pub(super) fn record_change(&mut self, previous: Project) -> bool {
        // Deleted elements leave their groups (a group of one goes), and
        // their conduits go with them.
        self.project.prune_groups();
        self.project.prune_conduits();
        self.project.prune_structure();
        self.project.prune_linework();
        self.project.prune_phasing();
        self.project.prune_parameters();
        // Pinned elements refuse to move or go (T-21).
        if let Some(error) = self.project.pinned_violation(&previous) {
            self.project = previous;
            self.message = error;
            self.edit_notice = Some(self.message.clone());
            return false;
        }
        // Reject edits targeting an element currently checked out by another LAN peer (Phase 6.4).
        if self.collab.is_active()
            && let Some(sel) = self.selection
            && let Some(guid) = self.project.guid_of(sel.id())
            && let Some(lock) = self.collab.is_locked_by_other(&guid.to_string())
        {
            self.project = previous;
            self.message = format!(
                "Edição recusada: elemento bloqueado por {} (checkout LAN ativo).",
                lock.owner_name
            );
            self.edit_notice = Some(self.message.clone());
            return false;
        }
        self.project.prune_pinned();
        // What is drawn while the current phase is not the last one (the
        // survey of the existing house) is created in that phase (T-16).
        if self.project.phasing.current != self.project.phasing.last() {
            let before: std::collections::HashSet<_> = previous.elements().into_iter().collect();
            let current = self.project.phasing.current;
            for element in self.project.elements() {
                if !before.contains(&element) {
                    let _ = self.project.set_element_phase(element, current, None);
                }
            }
        }
        let edited = previous != self.project;
        if let Err(error) = self.project.settle_constraints(&previous) {
            self.project = previous;
            self.message = error;
            self.edit_notice = Some(self.message.clone());
            return false;
        }
        if previous == self.project {
            if edited {
                self.message = "As restrições mantiveram a geometria como estava; remova a restrição para fazer essa mudança.".to_owned();
                self.edit_notice = Some(self.message.clone());
                return false;
            }
            return true;
        }
        // Who changed each calculation hypothesis (soil, concrete, loads,
        // wind), so Trazo can contest a favourable value nobody backs up
        // (#168). Every edit passes here, from the window or from MCP.
        let source = if self.mcp_running.is_some() {
            // An assistant cannot adopt a favourable hypothesis on its own:
            // the change waits for the person, with evidence (#171).
            hold_favourable_changes(&previous, &mut self.project);
            HypothesisSource::Assistant
        } else {
            HypothesisSource::Person
        };
        track_changes(&previous, &mut self.project, source);
        // Propagate safe cross-discipline dependencies (wall-mounted devices,
        // footings under moved columns) within the same undo transaction.
        let sync = self.project.propagate_dependencies(&previous);
        if let Some(summary) = sync.summary_line() {
            self.edit_notice = Some(summary);
        }
        self.sync_report = sync;
        // An AI batch publishes itself when it ends, as one transaction:
        // one revision, one undo step and one message to LAN peers, and
        // nothing at all when an action fails (plan P2).
        let in_batch = self.batch_depth > 0;
        if !in_batch {
            self.note_plan_change(&previous, false);
        }
        let change_label = crate::domain::history::describe_change(&previous, &self.project);
        // LAN peers get the edit as operations on the elements it changed
        // (review 5.1), worked out before `previous` goes to the history;
        // a dry run's edit is taken back, so they never hear of it.
        if self.collab.is_active() && !self.mcp_simulating && !in_batch {
            self.project.ensure_all_guids();
            self.collab
                .broadcast_edit(&previous, &self.project, change_label.clone());
        }
        if !in_batch {
            self.history.record_labeled(previous, change_label);
        }
        self.mark_edited_outside_history();
        true
    }

    /// Marks the project as changed and due for the crash-recovery draft,
    /// for continuous form edits that are not individual undo steps (such as
    /// typing the project name or technical-sheet metadata).
    pub(super) fn mark_edited_outside_history(&mut self) {
        self.dirty = true;
        self.recovery_pending = true;
    }
}
