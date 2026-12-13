//! `executar_lote`: many tools in one call, all or nothing, as one
//! transaction — a whole kitchen or floor drawn in a single round trip.
//!
//! Actions may be named (`nome`) and later actions may use what an earlier
//! one returned: `{"$ref": "sala.paredes.0"}` (or the text
//! `"$sala.paredes.0"`) stands for the first wall the action named `sala`
//! created. The plan's actions run first; if every one succeeds the batch
//! is published once — one revision, one undo step, one message to LAN
//! peers — and if one fails nothing of it remains, anywhere. Actions that
//! write files run after that, on the plan as the batch left it, and never
//! in a simulation. The answer lists each action's result and the net
//! change, property by property.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::ToolOutput;
use super::receipts::{elements_json, property_change_json};
use crate::app::FloorPlanApp;
use crate::domain::dependencies::DependencySyncReport;
use crate::mcp::protocol;

/// The most actions one batch may hold.
const MAX_ACTIONS: usize = 200;

/// Tools that switch or replace the project, walk the history or act on
/// the personal library, which a batch cannot take back as one step, and
/// the targeted edits, which bind themselves to the revision they were
/// based on.
const OUTSIDE_BATCH: [&str; 14] = [
    "executar_lote",
    "preparar_edicao",
    "aplicar_edicao",
    "abas",
    "pavimentos",
    "novo_projeto",
    "abrir_projeto",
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

/// Whether an action has effects outside the plan (a file written), which
/// restoring the plan cannot take back: it runs after the batch commits.
fn external(name: &str, args: &Value) -> bool {
    matches!(name, "exportar_planta" | "salvar_projeto") || writes_file(name, args)
}

/// One action of the batch.
struct Step {
    index: usize,
    name: Option<String>,
    tool: String,
    arguments: Value,
    external: bool,
}

/// The value at `path` (`nome.campo.0...`) in the results named so far.
fn lookup(path: &str, named: &HashMap<String, Value>) -> Result<Value, String> {
    let mut parts = path.split('.');
    let head = parts.next().unwrap_or_default();
    let mut current = named.get(head).ok_or_else(|| {
        let mut known: Vec<&String> = named.keys().collect();
        known.sort();
        format!(
            "a referência '{path}' não corresponde a nenhuma ação anterior com nome '{head}' (nomes até aqui: {}).",
            if known.is_empty() {
                "nenhum".to_owned()
            } else {
                known
                    .iter()
                    .map(|name| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        )
    })?;
    for part in parts {
        current = match current {
            Value::Array(items) => part.parse::<usize>().ok().and_then(|i| items.get(i)),
            Value::Object(map) => map.get(part),
            _ => None,
        }
        .ok_or_else(|| {
            format!("a referência '{path}': '{part}' não existe no resultado de '{head}'.")
        })?;
    }
    Ok(current.clone())
}

/// `value` with every reference to an earlier result replaced by it.
fn resolve(value: &Value, named: &HashMap<String, Value>) -> Result<Value, String> {
    match value {
        Value::Object(map) if map.len() == 1 && map.contains_key("$ref") => {
            let path = map
                .get("$ref")
                .and_then(Value::as_str)
                .ok_or("'$ref' deve ser um texto como \"sala.paredes.0\".")?;
            lookup(path, named)
        }
        Value::String(text)
            if text
                .strip_prefix('$')
                .and_then(|path| path.split('.').next())
                .is_some_and(|head| named.contains_key(head)) =>
        {
            lookup(&text[1..], named)
        }
        Value::Array(items) => items
            .iter()
            .map(|item| resolve(item, named))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(map) => map
            .iter()
            .map(|(key, item)| Ok((key.clone(), resolve(item, named)?)))
            .collect::<Result<Map<_, _>, String>>()
            .map(Value::Object),
        other => Ok(other.clone()),
    }
}

/// A refused batch, with what failed and why.
fn refusal(
    message: String,
    index: Option<usize>,
    step: Option<&Step>,
    details: Value,
) -> ToolOutput {
    ToolOutput::error(message.clone()).with_structured(json!({
        "estado": "recusado",
        "aplicado": false,
        "acao_que_falhou": index.map(|index| json!({
            "indice": index + 1,
            "nome": step.and_then(|step| step.name.clone()),
            "ferramenta": step.map(|step| step.tool.clone()),
        })),
        "erro": {
            "codigo": if step.is_some() { "acao_falhou" } else { "lote_invalido" },
            "mensagem": message,
            "campo": index.map(|index| format!("acoes[{index}]")),
            "detalhes": details,
        },
    }))
}

impl FloorPlanApp {
    /// Reads and checks every action before running any.
    fn batch_steps(args: &Value) -> Result<Vec<Step>, ToolOutput> {
        let actions = args.get("acoes").and_then(Value::as_array).ok_or_else(|| {
            refusal(
                "Informe 'acoes': uma lista de {\"ferramenta\": ..., \"argumentos\": {...}, \"nome\": ...}.".to_owned(),
                None,
                None,
                json!({}),
            )
        })?;
        if actions.is_empty() || actions.len() > MAX_ACTIONS {
            return Err(refusal(
                format!("Use de 1 a {MAX_ACTIONS} ações por lote."),
                None,
                None,
                json!({ "recebidas": actions.len() }),
            ));
        }
        let known = protocol::tool_names();
        let mut steps: Vec<Step> = Vec::with_capacity(actions.len());
        for (index, action) in actions.iter().enumerate() {
            let fail = |message: String| refusal(message, Some(index), None, json!({}));
            let tool = action
                .get("ferramenta")
                .and_then(Value::as_str)
                .ok_or_else(|| fail(format!("Ação {}: falta 'ferramenta'.", index + 1)))?;
            if !known.contains(&tool) {
                return Err(fail(format!(
                    "Ação {}: ferramenta desconhecida '{tool}'.",
                    index + 1
                )));
            }
            if OUTSIDE_BATCH.contains(&tool) {
                return Err(fail(format!(
                    "Ação {}: '{tool}' não pode fazer parte de um lote.",
                    index + 1
                )));
            }
            let arguments = match action.get("argumentos") {
                None | Some(Value::Null) => json!({}),
                Some(arguments) if arguments.is_object() => arguments.clone(),
                Some(_) => {
                    return Err(fail(format!(
                        "Ação {}: 'argumentos' deve ser um objeto.",
                        index + 1
                    )));
                }
            };
            let name = match action.get("nome") {
                None | Some(Value::Null) => None,
                Some(Value::String(name))
                    if !name.is_empty()
                        && name.len() <= 64
                        && name
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') =>
                {
                    if steps.iter().any(|step| step.name.as_deref() == Some(name)) {
                        return Err(fail(format!(
                            "Ação {}: o nome '{name}' já foi usado neste lote.",
                            index + 1
                        )));
                    }
                    Some(name.clone())
                }
                Some(_) => {
                    return Err(fail(format!(
                        "Ação {}: 'nome' deve ter letras minúsculas, dígitos e _ (até 64), como parede_nova.",
                        index + 1
                    )));
                }
            };
            let external = external(tool, &arguments);
            // Files are written from the plan the batch leaves, so every
            // action that writes one comes after the plan's actions.
            if !external && steps.iter().any(|step| step.external) {
                return Err(fail(format!(
                    "Ação {}: ações que gravam arquivos ({}) vão no fim do lote, depois das que mudam a planta.",
                    index + 1,
                    steps
                        .iter()
                        .filter(|step| step.external)
                        .map(|step| step.tool.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
            steps.push(Step {
                index,
                name,
                tool: tool.to_owned(),
                arguments,
                external,
            });
        }
        Ok(steps)
    }

    pub(super) fn tool_batch(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let steps = match Self::batch_steps(args) {
            Ok(steps) => steps,
            Err(refused) => return Ok(refused),
        };
        let simulating = self.mcp_simulating;
        let before = self.project.clone();
        let base_revision = self.plan_log.revision;
        let (dirty, recovery) = (self.dirty, self.recovery_pending);
        let selection = self.selected();
        let selection_origin = self.selection_origin;
        let plan_log = self.plan_log.clone();
        let sync_report = self.sync_report.clone();
        let mut synced = DependencySyncReport::default();
        let mut named: HashMap<String, Value> = HashMap::new();
        let mut results = Vec::with_capacity(steps.len());
        let applied_state = if simulating { "simulado" } else { "aplicado" };
        self.batch_depth += 1;
        for step in steps.iter().filter(|step| !step.external) {
            let outcome = resolve(&step.arguments, &named).map(|arguments| {
                self.sync_report = DependencySyncReport::default();
                (self.dispatch_tool(&step.tool, &arguments), arguments)
            });
            let failure = match &outcome {
                Err(error) => Some((error.clone(), Value::Null)),
                Ok((Ok(output), _)) if output.is_error => Some((
                    output.text.clone(),
                    output.structured.clone().unwrap_or(Value::Null),
                )),
                Ok((Err(error), _)) => Some((error.clone(), Value::Null)),
                Ok((Ok(_), _)) => None,
            };
            if let Some((error, details)) = failure {
                // All or nothing: the plan, its log, its subscribers and
                // LAN peers stay as they were (nothing was published).
                self.batch_depth -= 1;
                self.project = before;
                self.dirty = dirty;
                self.recovery_pending = recovery;
                self.plan_log = plan_log;
                self.sync_report = sync_report;
                self.set_selection_set(selection);
                self.selection_origin = selection_origin;
                let mut refused = refusal(
                    format!(
                        "Ação {} ({}) falhou: {error} Nenhuma ação do lote foi aplicada.",
                        step.index + 1,
                        step.tool
                    ),
                    Some(step.index),
                    Some(step),
                    details,
                );
                if let Some(Value::Object(map)) = refused.structured.as_mut() {
                    map.insert("resultados_desfeitos".to_owned(), Value::Array(results));
                }
                return Ok(refused);
            }
            if let Ok((Ok(output), arguments)) = outcome {
                synced
                    .auto_updated
                    .append(&mut self.sync_report.auto_updated);
                synced
                    .blocked_updates
                    .append(&mut self.sync_report.blocked_updates);
                if let Some(name) = &step.name {
                    named.insert(
                        name.clone(),
                        output.structured.clone().unwrap_or(Value::Null),
                    );
                }
                results.push(json!({
                    "indice": step.index + 1,
                    "nome": step.name,
                    "ferramenta": step.tool,
                    "estado": applied_state,
                    "argumentos": (arguments != step.arguments).then_some(arguments),
                    "mensagem": output.text,
                    "dados": output.structured,
                }));
            }
        }
        self.batch_depth -= 1;
        let changed = self.project != before;
        let label = format!(
            "Lote da IA: {} ação(ões)",
            steps.iter().filter(|step| !step.external).count()
        );
        if changed {
            // The batch, published as one transaction.
            self.sync_report = synced;
            self.note_plan_change(&before, false);
            if self.collab.is_active() && !simulating {
                self.project.ensure_all_guids();
                self.collab
                    .broadcast_edit(&before, &self.project, label.clone());
            }
            self.history.record_labeled(before.clone(), label);
            self.mark_edited_outside_history();
        }
        // Files are written from the plan the batch left, after it commits.
        let mut failed_outside = 0;
        for step in steps.iter().filter(|step| step.external) {
            let result = if simulating {
                json!({
                    "indice": step.index + 1,
                    "nome": step.name,
                    "ferramenta": step.tool,
                    "estado": "nao_executado",
                    "mensagem": "Grava arquivos: uma simulação não grava nada.",
                })
            } else {
                let outcome = resolve(&step.arguments, &named)
                    .and_then(|arguments| self.dispatch_tool(&step.tool, &arguments));
                let (ok, message, data) = match outcome {
                    Ok(output) => (!output.is_error, output.text, output.structured),
                    Err(error) => (false, error, None),
                };
                if !ok {
                    failed_outside += 1;
                }
                json!({
                    "indice": step.index + 1,
                    "nome": step.name,
                    "ferramenta": step.tool,
                    "estado": if ok { "aplicado" } else { "falhou" },
                    "mensagem": message,
                    "dados": data,
                })
            };
            results.push(result);
        }
        // The net change, property by property, as receipts give it.
        let identity = self.project.changes_since(&before);
        let properties = self
            .project
            .property_changes_since(&before, &identity.changed);
        let state = match (simulating, failed_outside) {
            (true, _) => "simulado",
            (false, 0) => "aplicado",
            (false, _) => "aplicado_com_falhas",
        };
        let plan_actions = steps.iter().filter(|step| !step.external).count();
        let mut text = format!(
            "{plan_actions} ação(ões) executada(s) como um único passo de desfazer; {} propriedade(s) alterada(s), {} elemento(s) criado(s), {} removido(s).",
            properties.changes.len(),
            identity.added.len(),
            identity.removed.len()
        );
        if failed_outside > 0 {
            text.push_str(&format!(
                " A planta foi alterada, mas {failed_outside} ação(ões) que gravam arquivos falharam: veja 'resultados'."
            ));
        }
        Ok(ToolOutput::ok(text).with_structured(json!({
            "estado": state,
            "aplicado": !simulating && changed,
            "resultados": results,
            "alteracoes": properties
                .changes
                .iter()
                .map(|change| property_change_json(&self.project, change))
                .collect::<Vec<_>>(),
            "alterados_sem_detalhe": elements_json(&self.project, &properties.undetailed),
            "adicionados": elements_json(&self.project, &identity.added),
            "removidos": elements_json(&before, &identity.removed),
            "revisao_base": base_revision,
            "revisao_resultante": self.plan_log.revision,
            "contexto": self.edit_context(),
        })))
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
