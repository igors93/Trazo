//! Dry runs: a tool called with `dry_run` (or in the Dry-Run access mode)
//! runs on the plan to show what it would change, and then everything it
//! touched is put back exactly as it was.

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::{Value, json};

use super::ToolOutput;
use crate::app::FloorPlanApp;
use crate::domain::history::History;

impl FloorPlanApp {
    /// Runs `name` as a simulation and reports what it would change.
    pub(super) fn simulate_tool(&mut self, name: &str, args: &Value) -> ToolOutput {
        let before = self.project.clone();
        let selection = self.selected();
        let batch_depth = self.batch_depth;
        // The simulated edit records its undo step in an empty history of
        // its own, so the person's undo and redo steps come back untouched
        // (review 6.1).
        let history = std::mem::replace(&mut self.history, History::new());
        self.mcp_running = Some(name.to_owned());
        let outcome = catch_unwind(AssertUnwindSafe(|| self.dispatch_tool(name, args)));
        self.mcp_running = None;
        // Put back whether the tool succeeded, failed or panicked.
        let simulated = std::mem::replace(&mut self.project, before);
        self.history = history;
        self.batch_depth = batch_depth;
        self.set_selection_set(selection);
        self.sync_inspector_fields();
        let mut output = match outcome {
            Ok(Ok(output)) => output,
            Ok(Err(message)) => ToolOutput::error(message),
            Err(_) => ToolOutput::error(
                "Erro interno do Trazo ao simular a ferramenta; a planta foi mantida como estava.",
            ),
        };
        if output.is_error {
            let first = output.text.lines().next().unwrap_or_default();
            self.message = format!("IA (Dry-Run) · {}", crate::i18n::tr_text(first));
            return output;
        }
        let diff = crate::domain::compare::compare_projects(
            &self.project,
            &simulated,
            "Antes da simulação".to_owned(),
        );
        let counts = diff.counts();
        output.text = format!(
            "[DRY-RUN · pré-visualização sem alterar o projeto]\n{}\nAlterações simuladas: +{} adicionado(s), -{} removido(s), ~{} modificado(s).",
            output.text, counts.added, counts.removed, counts.modified
        );
        let changes = json!({
            "adicionados": counts.added,
            "removidos": counts.removed,
            "modificados": counts.modified,
        });
        output.structured = Some(match output.structured.take() {
            Some(Value::Object(mut map)) => {
                map.insert("dry_run".to_owned(), Value::Bool(true));
                map.insert("alteracoes_simuladas".to_owned(), changes);
                Value::Object(map)
            }
            Some(other) => json!({
                "dry_run": true,
                "resultado": other,
                "alteracoes_simuladas": changes,
            }),
            None => json!({ "dry_run": true, "alteracoes_simuladas": changes }),
        });
        self.message = format!("IA (Dry-Run) · {name} simulado sem alterar a planta.");
        output
    }
}

#[cfg(test)]
mod tests {
    use crate::app::FloorPlanApp;
    use crate::domain::model::Project;
    use eframe::egui;
    use serde_json::json;

    fn wall(app: &mut FloorPlanApp, y: f64) {
        let output = app.run_mcp_tool(
            "criar_parede",
            &json!({ "x1": 0, "y1": y, "x2": 4, "y2": y }),
        );
        assert!(!output.is_error, "{}", output.text);
    }

    /// The plan and every undo and redo step, by label.
    fn state(app: &FloorPlanApp) -> (Project, Vec<String>, Vec<String>) {
        let labels = |list: Vec<&str>| list.into_iter().map(str::to_owned).collect();
        (
            app.project.clone(),
            labels(app.history.undo_labels()),
            labels(app.history.redo_labels()),
        )
    }

    #[test]
    fn a_dry_run_leaves_undo_and_redo_exactly_as_they_were() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let room = json!({
            "nome": "Sala", "x": 1, "y": 1, "largura": 4, "comprimento": 3, "dry_run": true
        });

        // Nothing to undo, one step to redo: the redo used to be cleared.
        wall(&mut app, 0.0);
        app.undo();
        let before = state(&app);
        let simulated = app.run_mcp_tool("criar_comodo", &room);
        assert!(
            !simulated.is_error && simulated.text.contains("DRY-RUN"),
            "{}",
            simulated.text
        );
        assert_eq!(state(&app), before);

        // Steps both ways: an undo step that changes nothing used to be
        // left behind, and the redo lost.
        app.redo();
        wall(&mut app, 3.0);
        app.undo();
        let before = state(&app);
        let simulated = app.run_mcp_tool("criar_comodo", &room);
        assert!(!simulated.is_error, "{}", simulated.text);
        assert_eq!(state(&app), before);
        app.redo();
        assert_eq!(app.project.walls.len(), 2);
        app.undo();
        app.undo();
        assert!(app.project.walls.is_empty() && !app.history.can_undo());

        // A simulation that fails puts everything back too.
        app.redo();
        let before = state(&app);
        let failed = app.run_mcp_tool("excluir_elemento", &json!({ "id": 9999, "dry_run": true }));
        assert!(failed.is_error);
        assert_eq!(state(&app), before);
    }
}
