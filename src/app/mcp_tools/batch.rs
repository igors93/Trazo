//! `executar_lote`: many tools in one call, all or nothing, as one undo
//! step — a whole kitchen or floor drawn in a single round trip.

use serde_json::{Value, json};

use super::ToolOutput;
use crate::app::FloorPlanApp;
use crate::mcp::protocol;

/// The most actions one batch may hold.
const MAX_ACTIONS: usize = 200;

/// Tools that act on files, history or the whole project, which a batch
/// cannot undo as one step, and the targeted edits, which bind themselves
/// to the revision they were based on.
const OUTSIDE_BATCH: [&str; 16] = [
    "executar_lote",
    "preparar_edicao",
    "aplicar_edicao",
    "abas",
    "pavimentos",
    "novo_projeto",
    "abrir_projeto",
    "salvar_projeto",
    "exportar_planta",
    "desfazer",
    "refazer",
    "biblioteca",
    "blocos",
    "referencias",
    "documentacao",
    "modelos",
];

/// File writes cannot be rolled back by restoring the project snapshot.
fn writes_file(name: &str, args: &Value) -> bool {
    let action = args
        .get("acao")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let action = action.as_str();
    match name {
        "publicar" => matches!(action, "publicar" | "exportar_presets" | "exportar_regiao"),
        "planejamento_obra" => action == "pacote_obra" || args.get("formato").is_some(),
        "projeto_eletrico" => ["salvar_csv", "salvar_svg", "salvar_pdf"]
            .iter()
            .any(|key| args.get(*key).is_some()),
        "parametros" => matches!(action, "exportar_dicionario" | "exportar_valores_csv"),
        "tabelas" => matches!(action, "exportar" | "preencher_modelo"),
        "hachuras" => action == "exportar_pat",
        "vistas_tecnicas" => action == "exportar",
        "prancha" => action == "exportar_conjunto",
        "codigos_normativos" => matches!(action, "exportar_xml" | "exportar_json"),
        "componente_adaptativo" => action == "obj",
        "fachada_cortina" => action == "elevacao_svg",
        "familias" => matches!(action, "obj" | "salvar_trazof" | "favorito"),
        _ => false,
    }
}

impl FloorPlanApp {
    pub(super) fn tool_batch(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let actions = args
            .get("acoes")
            .and_then(Value::as_array)
            .ok_or("Informe 'acoes': uma lista de {\"ferramenta\": ..., \"argumentos\": {...}}.")?;
        if actions.is_empty() || actions.len() > MAX_ACTIONS {
            return Err(format!("Use de 1 a {MAX_ACTIONS} ações por lote."));
        }
        // Check every action before running any.
        let known = protocol::tool_names();
        let mut plan = Vec::with_capacity(actions.len());
        for (index, action) in actions.iter().enumerate() {
            let name = action
                .get("ferramenta")
                .and_then(Value::as_str)
                .ok_or(format!("Ação {}: falta 'ferramenta'.", index + 1))?;
            if !known.contains(&name) {
                return Err(format!(
                    "Ação {}: ferramenta desconhecida '{name}'.",
                    index + 1
                ));
            }
            if OUTSIDE_BATCH.contains(&name) {
                return Err(format!(
                    "Ação {}: '{name}' não pode fazer parte de um lote.",
                    index + 1
                ));
            }
            let arguments = match action.get("argumentos") {
                None | Some(Value::Null) => json!({}),
                Some(arguments) if arguments.is_object() => arguments.clone(),
                Some(_) => {
                    return Err(format!(
                        "Ação {}: 'argumentos' deve ser um objeto.",
                        index + 1
                    ));
                }
            };
            if writes_file(name, &arguments) {
                return Err(format!(
                    "Ação {}: '{name}' grava arquivos e não pode fazer parte de um lote.",
                    index + 1
                ));
            }
            plan.push((name, arguments));
        }

        let before = self.project.clone();
        let (dirty, recovery) = (self.dirty, self.recovery_pending);
        let selection = self.selected();
        let selection_origin = self.selection_origin;
        let plan_log = self.plan_log.clone();
        let sync_report = self.sync_report.clone();
        self.batch_depth += 1;
        let mut results = Vec::with_capacity(plan.len());
        for (index, (name, arguments)) in plan.iter().enumerate() {
            let outcome = self.dispatch_tool(name, arguments);
            let failure = match &outcome {
                Ok(output) if output.is_error => Some(output.text.clone()),
                Ok(_) => None,
                Err(error) => Some(error.clone()),
            };
            if let Some(error) = failure {
                // All or nothing: the plan goes back to how it was.
                self.batch_depth -= 1;
                self.project = before;
                self.dirty = dirty;
                self.recovery_pending = recovery;
                self.plan_log = plan_log;
                self.sync_report = sync_report;
                self.set_selection_set(selection);
                self.selection_origin = selection_origin;
                return Err(format!(
                    "Ação {} ({name}) falhou: {error} Nenhuma ação do lote foi aplicada.",
                    index + 1
                ));
            }
            if let Ok(output) = outcome {
                results.push(json!({
                    "ferramenta": name,
                    "mensagem": output.text,
                    "dados": output.structured,
                }));
            }
        }
        self.batch_depth -= 1;
        if self.project != before {
            self.history.record(before);
            self.mark_edited_outside_history();
        }
        Ok(ToolOutput::ok(format!(
            "{} ações executadas como um único passo de desfazer.",
            results.len()
        ))
        .with_structured(json!({ "resultados": results })))
    }
}

#[cfg(test)]
mod tests {
    use crate::app::FloorPlanApp;
    use eframe::egui;
    use serde_json::json;

    #[test]
    fn a_batch_is_all_or_nothing_and_one_undo_step() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let output = app.run_mcp_tool(
            "executar_lote",
            &json!({ "acoes": [
                { "ferramenta": "definir_terreno", "argumentos": { "largura": 12, "comprimento": 20 } },
                { "ferramenta": "criar_comodo", "argumentos": { "nome": "Sala", "x": 1, "y": 1, "largura": 4, "comprimento": 3 } },
                { "ferramenta": "criar_comodo", "argumentos": { "nome": "Cozinha", "x": 5, "y": 1, "largura": 3, "comprimento": 3 } },
            ] }),
        );
        assert!(!output.is_error, "{}", output.text);
        assert_eq!(app.project.rooms.len(), 2);
        assert_eq!(
            output.structured.unwrap()["resultados"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        // One Ctrl+Z takes the whole batch back.
        app.undo();
        assert!(app.project.rooms.is_empty() && app.project.terrain.is_none());
        app.redo();

        // A failing action leaves no trace of the ones before it.
        let before = app.project.clone();
        let revision = app.plan_log.revision;
        let changes = app.plan_log.changes.clone();
        let failed = app.run_mcp_tool(
            "executar_lote",
            &json!({ "acoes": [
                { "ferramenta": "criar_parede", "argumentos": { "x1": 2, "y1": 8, "x2": 6, "y2": 8 } },
                { "ferramenta": "excluir_elemento", "argumentos": { "id": 9999 } },
            ] }),
        );
        assert!(failed.is_error && failed.text.contains("Ação 2"));
        assert_eq!(app.project, before);
        assert_eq!(app.plan_log.revision, revision);
        assert_eq!(app.plan_log.changes, changes);
        // Files and history stay outside batches.
        let refused = app.run_mcp_tool(
            "executar_lote",
            &json!({ "acoes": [{ "ferramenta": "desfazer" }] }),
        );
        assert!(refused.is_error);
        // Normal edits go on recording undo steps afterwards.
        app.run_mcp_tool(
            "criar_parede",
            &json!({ "x1": 2, "y1": 8, "x2": 6, "y2": 8 }),
        );
        app.undo();
        assert_eq!(app.project, before);
    }

    #[test]
    fn a_failed_batch_cannot_leave_a_published_file_behind() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let path = std::env::temp_dir().join(format!(
            "trazo-batch-{}-{}.xml",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let outcome = app.run_mcp_tool(
            "executar_lote",
            &json!({ "acoes": [
                { "ferramenta": "publicar", "argumentos": {
                    "acao": "exportar_presets", "caminho": path.to_str().unwrap()
                } },
                { "ferramenta": "excluir_elemento", "argumentos": { "id": 9999 } },
            ] }),
        );
        assert!(outcome.is_error);
        assert!(!path.exists(), "a failed batch left {}", path.display());
        assert!(super::writes_file(
            "publicar",
            &json!({ "acao": " exportar_presets " })
        ));
        assert!(super::writes_file(
            "componente_adaptativo",
            &json!({ "acao": "obj" })
        ));
        assert!(super::writes_file(
            "fachada_cortina",
            &json!({ "acao": "elevacao_svg" })
        ));
        assert!(super::writes_file(
            "familias",
            &json!({ "acao": "salvar_trazof" })
        ));
    }
}
