//! Dry runs: a tool called with `dry_run` (or in the Dry-Run access mode)
//! runs on the plan to show what it would change, and then everything it
//! touched is put back exactly as it was. What could not be put back is
//! refused: opening, saving or switching projects and tabs, walking the
//! undo history, and writing files (review 6.2).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use serde_json::{Value, json};

use super::{ToolOutput, paths::ensure_parent, text};
use crate::app::FloorPlanApp;
use crate::domain::history::History;

/// Tools that open, save or switch projects and tabs, or walk the undo
/// history: what they change lies outside the plan a dry run puts back.
fn outside_the_plan(name: &str, args: &Value) -> bool {
    match name {
        "novo_projeto" | "abrir_projeto" | "salvar_projeto" | "desfazer" | "refazer" => true,
        "abas" => text(args, "acao").is_some_and(|action| action != "listar"),
        _ => false,
    }
}

impl FloorPlanApp {
    /// Runs `name` as a simulation and reports what it would change.
    pub(super) fn simulate_tool(&mut self, name: &str, args: &Value) -> ToolOutput {
        if outside_the_plan(name, args) {
            let output = ToolOutput::error(format!(
                "Simulação (dry-run): '{name}' abre, salva ou troca projetos e abas, ou percorre o histórico, e isso uma simulação não consegue desfazer. Nada foi feito; rode sem dry_run para executar."
            ));
            self.message = format!("IA (Dry-Run) · {name} não pode ser simulado.");
            return output;
        }
        self.mcp_running = Some(name.to_owned());
        let (outcome, simulated) = self.simulate_on_plan(|app| app.dispatch_tool(name, args));
        self.mcp_running = None;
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
        // By element identity, property by property: the comparison edit
        // receipts and the revision log use too.
        let identity = simulated.changes_since(&self.project);
        let properties = simulated.property_changes_since(&self.project, &identity.changed);
        output.text = format!(
            "[DRY-RUN · pré-visualização sem alterar o projeto]\n{}\nAlterações simuladas: +{} adicionado(s), -{} removido(s), ~{} modificado(s).",
            output.text,
            identity.added.len(),
            identity.removed.len(),
            identity.changed.len()
        );
        let changes = json!({
            "adicionados": identity.added.len(),
            "removidos": identity.removed.len(),
            "modificados": identity.changed.len(),
            "propriedades": properties
                .changes
                .iter()
                .map(|change| super::receipts::property_change_json(&simulated, change))
                .collect::<Vec<_>>(),
            "alterados_sem_detalhe": super::receipts::elements_json(&simulated, &properties.undetailed),
            "cobertura": super::receipts::coverage_json(),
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

    /// Runs `run` on the plan and then puts back everything it touched,
    /// whether it succeeded, failed or panicked; returns its outcome and the
    /// plan as it left it. The edit is one the plan's log, the subscribers,
    /// LAN peers, the unsaved mark and the recovery draft never hear of,
    /// and it records its undo step in an empty history of its own, so the
    /// person's undo and redo steps come back untouched (review 6.1).
    /// Simulations nest: an inner one puts back the outer one's state.
    pub(super) fn simulate_on_plan<T>(
        &mut self,
        run: impl FnOnce(&mut Self) -> T,
    ) -> (std::thread::Result<T>, crate::domain::model::Project) {
        let before = self.project.clone();
        let selection = self.selected();
        let selection_origin = self.selection_origin;
        let batch_depth = self.batch_depth;
        let plan_log = self.plan_log.clone();
        let (dirty, recovery_pending) = (self.dirty, self.recovery_pending);
        let sync_report = self.sync_report.clone();
        let edit_notice = self.edit_notice.clone();
        let tab_floor = self.active_tab_floor_id;
        let history = std::mem::replace(&mut self.history, History::new());
        let simulating = std::mem::replace(&mut self.mcp_simulating, true);
        let outcome = catch_unwind(AssertUnwindSafe(|| run(self)));
        self.mcp_simulating = simulating;
        let simulated = std::mem::replace(&mut self.project, before);
        self.history = history;
        self.batch_depth = batch_depth;
        self.plan_log = plan_log;
        self.dirty = dirty;
        self.recovery_pending = recovery_pending;
        self.sync_report = sync_report;
        self.edit_notice = edit_notice;
        self.active_tab_floor_id = tab_floor;
        self.set_selection_set(selection);
        self.selection_origin = selection_origin;
        self.sync_inspector_fields();
        (outcome, simulated)
    }

    /// Refuses, in a dry run, to write `what` (a file, the personal
    /// library): a simulation leaves nothing behind outside the plan.
    pub(super) fn forbid_in_simulation(&self, what: &str) -> Result<(), String> {
        if self.mcp_simulating {
            return Err(format!(
                "Simulação (dry-run): a ferramenta gravaria {what}, e uma simulação não grava nada. Rode sem dry_run para gravar."
            ));
        }
        Ok(())
    }

    /// Before writing the file at `path`: refused in a dry run, and
    /// otherwise its folder is made.
    pub(super) fn prepare_output(&self, path: &Path) -> Result<(), String> {
        self.forbid_in_simulation(&format!("o arquivo {}", path.display()))?;
        ensure_parent(path)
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

    #[test]
    fn a_dry_run_writes_nothing_and_leaves_projects_tabs_and_the_log_alone() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        wall(&mut app, 0.0);
        app.publish_plan_changes();
        let listening = app.mcp_events.listen();
        let log = (app.plan_log.revision, app.plan_log.changes.clone());
        app.dirty = false;
        app.recovery_pending = false;

        // The simulated edit reaches neither the plan's log, nor its
        // subscribers, nor the unsaved mark and the recovery draft.
        let simulated = app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Sala", "x": 1, "y": 1, "largura": 4, "comprimento": 3, "dry_run": true }),
        );
        assert!(!simulated.is_error, "{}", simulated.text);
        assert_eq!((app.plan_log.revision, app.plan_log.changes.clone()), log);
        app.publish_plan_changes();
        assert!(listening.try_recv().is_err());
        assert!(!app.dirty && !app.recovery_pending);

        // No file is written, named or not.
        let path = std::env::temp_dir().join(format!(
            "trazo-dry-run-{}-{}.svg",
            std::process::id(),
            crate::domain::guid::Guid::new()
        ));
        let export = app.run_mcp_tool(
            "exportar_planta",
            &json!({ "formato": "svg", "caminho": path.display().to_string(), "dry_run": true }),
        );
        assert!(
            export.is_error && export.text.contains("dry-run"),
            "{}",
            export.text
        );
        assert!(!path.exists());
        let presets = app.run_mcp_tool(
            "publicar",
            &json!({ "acao": "exportar_presets", "caminho": path.display().to_string(), "dry_run": true }),
        );
        assert!(presets.is_error && !path.exists());

        // Projects, tabs and the history stay where they are.
        let (tabs, before) = (app.tab_count(), state(&app));
        for (name, args) in [
            ("novo_projeto", json!({ "dry_run": true })),
            (
                "abrir_projeto",
                json!({ "caminho": path.display().to_string(), "dry_run": true }),
            ),
            (
                "salvar_projeto",
                json!({ "caminho": path.display().to_string(), "dry_run": true }),
            ),
            ("abas", json!({ "acao": "nova", "dry_run": true })),
            ("desfazer", json!({ "dry_run": true })),
            ("refazer", json!({ "dry_run": true })),
        ] {
            let refused = app.run_mcp_tool(name, &args);
            assert!(
                refused.is_error && refused.text.contains("dry-run"),
                "{name}: {}",
                refused.text
            );
        }
        assert_eq!((app.tab_count(), state(&app)), (tabs, before));
        assert!(!path.exists());
        // Listing the tabs changes nothing, so it may still be asked.
        let listed = app.run_mcp_tool("abas", &json!({ "acao": "listar", "dry_run": true }));
        assert!(!listed.is_error, "{}", listed.text);
    }
}
