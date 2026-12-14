//! Plan P2: batches that compose and publish as one transaction, contracts
//! advertised as they are validated, and targeted editing easy to find.

use eframe::egui;
use serde_json::{Value, json};

use super::edit_operations::Operation;
use crate::app::FloorPlanApp;
use crate::mcp::ToolOutput;
use crate::mcp::protocol::{self, contract};

/// Tool calls as methods, so their arguments may read the app.
trait Calls {
    fn run(&mut self, name: &str, args: Value) -> ToolOutput;
    fn ok(&mut self, name: &str, args: Value) -> Value;
    fn refused(&mut self, name: &str, args: Value) -> Value;
}

impl Calls for FloorPlanApp {
    fn run(&mut self, name: &str, args: Value) -> ToolOutput {
        self.run_mcp_tool(name, &args)
    }

    fn ok(&mut self, name: &str, args: Value) -> Value {
        let output = self.run_mcp_tool(name, &args);
        assert!(!output.is_error, "{name}: {}", output.text);
        output.structured.unwrap_or(Value::Null)
    }

    fn refused(&mut self, name: &str, args: Value) -> Value {
        let output = self.run_mcp_tool(name, &args);
        assert!(output.is_error, "{name} should fail: {}", output.text);
        output.structured.expect("errors carry structured data")
    }
}

fn app() -> FloorPlanApp {
    FloorPlanApp::new(&egui::Context::default())
}

/// The LAN messages carrying edits.
fn deltas(app: &FloorPlanApp) -> usize {
    app.collab
        .op_log
        .iter()
        .filter(|op| op.delta.is_some())
        .count()
}

/// A room and a window on its first wall, named and referenced.
fn kitchen_batch() -> Value {
    json!({ "acoes": [
        {
            "nome": "cozinha",
            "ferramenta": "criar_comodo",
            "argumentos": { "nome": "Cozinha", "x": 0, "y": 0, "largura": 3, "comprimento": 3 },
        },
        {
            "nome": "janela",
            "ferramenta": "inserir_abertura",
            "argumentos": { "parede_id": { "$ref": "cozinha.paredes.0" }, "tipo": "janela" },
        },
        {
            "ferramenta": "editar_abertura",
            "argumentos": { "id": "$janela.id", "peitoril": 1.2 },
        },
    ] })
}

#[test]
fn a_batch_composes_named_results_and_publishes_once() {
    let mut app = app();
    app.collab.start_host(0).unwrap();
    let revision = app.plan_log.revision;
    let undo_steps = app.history.undo_labels().len();
    let sent = deltas(&app);

    let receipt = app.ok("executar_lote", kitchen_batch());
    assert_eq!(receipt["estado"], "aplicado");
    let window = app.project.openings[0].clone();
    let kitchen = &app.project.rooms[0];
    assert_eq!(window.wall_id, kitchen.wall_ids[0]);
    assert_eq!(window.sill, Some(1.2));
    // The resolved arguments are shown where references were replaced.
    assert_eq!(
        receipt["resultados"][1]["argumentos"]["parede_id"],
        kitchen.wall_ids[0]
    );
    assert_eq!(receipt["resultados"][2]["argumentos"]["id"], window.id);

    // One revision, one undo step, one message to LAN peers.
    assert_eq!(app.plan_log.revision, revision + 1);
    assert_eq!(receipt["revisao_resultante"], revision + 1);
    assert_eq!(app.history.undo_labels().len(), undo_steps + 1);
    assert_eq!(deltas(&app), sent + 1);
    let history = app.ok("mudancas_desde", json!({ "revisao": revision }));
    assert_eq!(history["mudancas"].as_array().unwrap().len(), 1);
    assert_eq!(history["mudancas"][0]["ferramenta"], "executar_lote");

    // The net change lists what was created.
    let added = receipt["adicionados"].as_array().unwrap();
    assert!(
        added
            .iter()
            .any(|e| e["id"] == window.id && e["tipo"] == "janela")
    );

    // One undo takes the whole batch back.
    app.undo();
    assert!(app.project.rooms.is_empty() && app.project.openings.is_empty());
}

#[test]
fn a_batch_failing_on_its_last_action_leaves_no_trace_anywhere() {
    let mut app = app();
    app.ok(
        "criar_comodo",
        json!({ "nome": "Sala", "x": 0, "y": 0, "largura": 4, "comprimento": 3 }),
    );
    app.collab.start_host(0).unwrap();
    let before = app.project.clone();
    let (revision, changes) = (app.plan_log.revision, app.plan_log.changes.clone());
    let undo = app.history.undo_labels().len();
    let sent = deltas(&app);

    let mut batch = kitchen_batch();
    batch["acoes"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "ferramenta": "excluir_elemento", "argumentos": { "id": 999_999 } }));
    let failed = app.refused("executar_lote", batch);
    assert_eq!(failed["estado"], "recusado");
    assert_eq!(failed["acao_que_falhou"]["indice"], 4);
    assert_eq!(failed["erro"]["codigo"], "acao_falhou");
    assert_eq!(app.project, before);
    assert_eq!(
        (app.plan_log.revision, app.plan_log.changes.clone()),
        (revision, changes)
    );
    assert_eq!(app.history.undo_labels().len(), undo);
    assert_eq!(deltas(&app), sent, "a failed batch reached LAN peers");

    // A reference to nothing fails the same way, before it runs.
    let dangling = app.refused(
        "executar_lote",
        json!({ "acoes": [
            { "ferramenta": "excluir_elemento", "argumentos": { "id": { "$ref": "nada.id" } } },
        ] }),
    );
    assert!(
        dangling["erro"]["mensagem"]
            .as_str()
            .unwrap()
            .contains("nada")
    );
    assert_eq!(app.project, before);
}

#[test]
fn a_simulated_batch_shows_each_step_and_the_net_change() {
    let mut app = app();
    let before = app.project.clone();
    let mut batch = kitchen_batch();
    batch["dry_run"] = json!(true);
    let simulated = app.ok("executar_lote", batch);
    assert_eq!(app.project, before);
    assert_eq!(simulated["estado"], "simulado");
    let steps = simulated["resultados"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert!(steps.iter().all(|step| step["estado"] == "simulado"));
    assert!(
        simulated["adicionados"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["tipo"] == "janela")
    );
    assert!(
        simulated["alteracoes_simuladas"]["adicionados"]
            .as_u64()
            .unwrap()
            > 0
    );
}

#[test]
fn file_writing_actions_go_last_and_run_after_the_batch_commits() {
    let mut app = app();
    let room = json!({
        "ferramenta": "criar_comodo",
        "argumentos": { "nome": "Sala", "x": 0, "y": 0, "largura": 4, "comprimento": 3 },
    });
    // Outside the Trazo documents folder: the export fails after the commit.
    // ".." is refused on every system; "C:/..." is a relative path on Linux.
    let export = json!({
        "ferramenta": "exportar_planta",
        "argumentos": { "formato": "svg", "caminho": "../fora/planta.svg" },
    });

    // A file written before the plan's actions would show a plan that
    // does not exist yet: refused, nothing done.
    let order = app.refused(
        "executar_lote",
        json!({ "acoes": [export.clone(), room.clone()] }),
    );
    assert!(
        order["erro"]["mensagem"]
            .as_str()
            .unwrap()
            .contains("fim do lote")
    );
    assert!(app.project.rooms.is_empty());

    // Simulated: the file action does not run.
    let simulated = app.ok(
        "executar_lote",
        json!({ "acoes": [room.clone(), export.clone()], "dry_run": true }),
    );
    assert_eq!(simulated["resultados"][1]["estado"], "nao_executado");

    // For real: the plan commits, the failed export is reported.
    let applied = app.ok("executar_lote", json!({ "acoes": [room, export] }));
    assert_eq!(applied["estado"], "aplicado_com_falhas");
    assert_eq!(applied["resultados"][1]["estado"], "falhou");
    assert_eq!(app.project.rooms.len(), 1);
}

#[test]
fn a_retry_with_the_same_key_gets_the_original_receipt() {
    let mut app = app();
    let room = app.ok(
        "criar_comodo",
        json!({ "nome": "Cozinha", "x": 0, "y": 0, "largura": 3, "comprimento": 3 }),
    );
    let wall = room["paredes"][0].as_u64().unwrap();
    let window = app.ok(
        "inserir_abertura",
        json!({ "parede_id": wall, "tipo": "janela" }),
    )["id"]
        .as_u64()
        .unwrap();
    let edit = json!({
        "contexto": {
            "projeto_id": app.active_project_id(),
            "pavimento_id": app.project.floors.active_floor_id,
            "revisao_esperada": app.plan_log.revision,
        },
        "alvo": { "tipo": "janela", "guid": app.project.guid_of(window).unwrap().to_uuid_string() },
        "operacao": { "tipo": "ajustar_abertura", "peitoril_m": 1.2 },
        "chave_idempotencia": "peitoril-cozinha-1",
    });
    let first = app.ok("aplicar_edicao", edit.clone());
    let revision = app.plan_log.revision;
    let undo = app.history.undo_labels().len();

    // The answer was lost: the retry returns it, applying nothing again
    // (without the key, the stale revision would be a conflict).
    let again = app.ok("aplicar_edicao", edit.clone());
    assert_eq!(again["repetido"], true);
    assert_eq!(again["alteracoes"], first["alteracoes"]);
    assert_eq!(app.plan_log.revision, revision);
    assert_eq!(app.history.undo_labels().len(), undo);

    // The key belongs to that call.
    let mut other = edit;
    other["operacao"]["peitoril_m"] = json!(1.3);
    let reused = app.refused("aplicar_edicao", other);
    assert_eq!(reused["erro"]["codigo"], "chave_reutilizada");

    // Batches too.
    let mut batch = json!({ "acoes": [{
        "ferramenta": "criar_parede",
        "argumentos": { "x1": 5, "y1": 0, "x2": 9, "y2": 0 },
    }] });
    batch["chave_idempotencia"] = json!("parede-leste");
    app.ok("executar_lote", batch.clone());
    let walls = app.project.walls.len();
    assert_eq!(app.ok("executar_lote", batch)["repetido"], true);
    assert_eq!(app.project.walls.len(), walls);
}

/// A sample value for an argument, from its contract.
fn sample(kind: contract::Kind) -> Value {
    match kind {
        contract::Kind::Number { min, max, .. } => {
            json!(if min <= 1.0 && 1.0 <= max { 1.0 } else { min })
        }
        contract::Kind::Count => json!(1),
        contract::Kind::Text { .. } => json!("Sala"),
        contract::Kind::Flag => json!(true),
        contract::Kind::Choice(values) => json!(values[0]),
        contract::Kind::List(_) => json!([]),
        contract::Kind::Object(_) | contract::Kind::Any => json!({}),
    }
}

/// The error code of an operation's parse, if it fails.
fn parse_code(app: &FloorPlanApp, operation: Value) -> Option<String> {
    Operation::parse(&json!({ "operacao": operation }))
        .err()
        .and_then(|error| {
            app.edit_error_output(error).structured.unwrap()["erro"]["codigo"]
                .as_str()
                .map(str::to_owned)
        })
}

#[test]
fn every_advertised_argument_is_accepted_and_nothing_else() {
    let app = app();
    let tools = protocol::tools();
    let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap().clone();

    // Operations: each field the contract gives an operation is read by
    // it, and tools/list advertises every one of them.
    let prepare = tool("preparar_edicao");
    let advertised = &prepare["inputSchema"]["properties"]["operacao"]["properties"];
    for operation in contract::OPERATIONS {
        for field in operation.fields {
            assert!(
                advertised.get(field.name).is_some(),
                "{}.{} not advertised",
                operation.name,
                field.name
            );
            let code = parse_code(
                &app,
                json!({ "tipo": operation.name, field.name: sample(field.kind) }),
            );
            assert!(
                !matches!(code.as_deref(), Some("campo_desconhecido" | "erro_interno")),
                "{}.{}: {code:?}",
                operation.name,
                field.name
            );
        }
        // What is not advertised for it is refused, naming the argument.
        let code = parse_code(&app, json!({ "tipo": operation.name, "inventado": 1 }));
        assert_eq!(code.as_deref(), Some("campo_desconhecido"));
    }
    // Every advertised operation field belongs to some operation.
    for (name, _) in advertised.as_object().unwrap() {
        assert!(
            name == "tipo"
                || contract::OPERATIONS
                    .iter()
                    .any(|o| o.fields.iter().any(|f| f.name == name)),
            "{name} advertised but in no operation"
        );
    }

    // The query's filters, the context and the target, the same way.
    let query = tool("consultar_elementos");
    let properties = query["inputSchema"]["properties"].as_object().unwrap();
    assert_eq!(properties.len(), contract::QUERY.len());
    let mut app = app;
    for field in contract::QUERY {
        assert!(properties.contains_key(field.name), "{}", field.name);
        let answer = app.run(
            "consultar_elementos",
            json!({ field.name: sample(field.kind) }),
        );
        let code = answer
            .structured
            .as_ref()
            .and_then(|s| s["erro"]["codigo"].as_str().map(str::to_owned));
        assert_ne!(
            code.as_deref(),
            Some("campo_desconhecido"),
            "{}",
            field.name
        );
    }
    assert_eq!(
        app.refused("consultar_elementos", json!({ "inventado": 1 }))["erro"]["codigo"],
        "campo_desconhecido"
    );
    let context = &prepare["inputSchema"]["properties"]["contexto"]["properties"];
    let target = &prepare["inputSchema"]["properties"]["alvo"]["properties"];
    assert_eq!(context.as_object().unwrap().len(), contract::CONTEXT.len());
    assert_eq!(target.as_object().unwrap().len(), contract::TARGET.len());

    // The answers are documented, and the sections obter_planta picks are
    // exactly the plan's parts besides its context.
    for name in [
        "consultar_elementos",
        "preparar_edicao",
        "aplicar_edicao",
        "executar_lote",
    ] {
        assert!(
            tool(name)["outputSchema"]["properties"].is_object(),
            "{name}"
        );
    }
    let plan = app.ok("obter_planta", json!({}));
    let mut parts: Vec<&str> = plan
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .filter(|key| !contract::PLAN_CONTEXT.contains(key))
        .collect();
    parts.sort_unstable();
    let mut sections = contract::PLAN_SECTIONS.to_vec();
    sections.sort_unstable();
    assert_eq!(parts, sections);
}

#[test]
fn targeted_editing_is_easy_to_find_and_answers_compactly() {
    for name in ["consultar_elementos", "preparar_edicao", "aplicar_edicao"] {
        assert!(protocol::ESSENTIAL_TOOLS.contains(&name), "{name}");
    }

    let mut app = app();
    app.ok(
        "criar_comodo",
        json!({ "nome": "Sala", "x": 0, "y": 0, "largura": 4, "comprimento": 3 }),
    );
    // Only the parts asked for, with the context.
    let rooms = app.ok("obter_planta", json!({ "secoes": ["comodos"] }));
    let keys: Vec<&String> = rooms.as_object().unwrap().keys().collect();
    assert!(keys.iter().any(|k| *k == "comodos"));
    assert!(
        keys.iter()
            .all(|k| *k == "comodos" || contract::PLAN_CONTEXT.contains(&k.as_str()))
    );
    assert!(
        app.run("obter_planta", json!({ "secoes": ["inventada"] }))
            .is_error
    );

    // Compact answers drop nulls and keep what picks the element.
    let full = app.ok("consultar_elementos", json!({ "tipo": "comodo" }));
    let slim = app.ok(
        "consultar_elementos",
        json!({ "tipo": "comodo", "compacto": true }),
    );
    assert!(full["resultados"][0]["relacoes"].is_object());
    assert!(slim["resultados"][0].get("relacoes").is_none());
    assert_eq!(slim["resultados"][0]["guid"], full["resultados"][0]["guid"]);
    fn has_null(value: &Value) -> bool {
        match value {
            Value::Null => true,
            Value::Array(items) => items.iter().any(has_null),
            Value::Object(map) => map.values().any(has_null),
            _ => false,
        }
    }
    let compact_plan = app.ok("obter_planta", json!({ "compacto": true }));
    assert!(!has_null(&compact_plan));
}
