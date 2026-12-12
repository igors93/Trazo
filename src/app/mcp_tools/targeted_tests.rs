//! The targeted edit from lookup to verification (plan P0): two storeys
//! with a kitchen of the same name on each, the windows told apart by
//! floor, a sill change prepared, applied and read back the same way in the
//! query, the preview, the receipt and the history, and every conflict
//! caught before the model changes.

use eframe::egui;
use serde_json::{Value, json};

use crate::app::{FloorPlanApp, Selection};
use crate::domain::element::Element;
use crate::mcp::ToolOutput;

/// Tool calls as methods, so their arguments may read the app.
trait Calls {
    fn run(&mut self, name: &str, args: Value) -> ToolOutput;
    fn ok(&mut self, name: &str, args: Value) -> Value;
    /// The structured error of a refused call.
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

/// A kitchen with a window in its first wall; returns the window's id.
fn kitchen_with_window(app: &mut FloorPlanApp, x: f64) -> u64 {
    let room = app.ok(
        "criar_comodo",
        json!({ "nome": "Cozinha", "x": x, "y": 0, "largura": 3, "comprimento": 3 }),
    );
    let wall = room["paredes"][0].as_u64().unwrap();
    let window = app.ok(
        "inserir_abertura",
        json!({ "parede_id": wall, "tipo": "janela" }),
    );
    window["id"].as_u64().unwrap()
}

struct House {
    app: FloorPlanApp,
    ground: u64,
    upper: u64,
    ground_window: u64,
    upper_window: u64,
}

/// Two storeys, a kitchen named the same on each, the ground floor active.
fn house() -> House {
    let mut app = FloorPlanApp::new(&egui::Context::default());
    let ground_window = kitchen_with_window(&mut app, 0.0);
    app.ok(
        "pavimentos",
        json!({ "acao": "adicionar", "nome": "Superior", "copiar_paredes": false }),
    );
    let upper = app.project.floors.active_floor_id.unwrap();
    let upper_window = kitchen_with_window(&mut app, 0.0);
    let ground = app
        .project
        .floors
        .levels
        .iter()
        .find(|level| level.id != upper)
        .unwrap()
        .id;
    app.ok(
        "pavimentos",
        json!({ "acao": "trocar", "pavimento_id": ground }),
    );
    House {
        app,
        ground,
        upper,
        ground_window,
        upper_window,
    }
}

fn guid(app: &FloorPlanApp, id: u64) -> String {
    app.project.guid_of(id).unwrap().to_uuid_string()
}

fn context(app: &FloorPlanApp) -> Value {
    json!({
        "projeto_id": app.active_project_id(),
        "pavimento_id": app.project.floors.active_floor_id,
        "revisao_esperada": app.plan_log.revision,
    })
}

fn sill_edit(app: &FloorPlanApp, window: u64, sill: f64) -> Value {
    json!({
        "contexto": context(app),
        "alvo": { "tipo": "janela", "guid": guid(app, window) },
        "operacao": { "tipo": "ajustar_abertura", "peitoril_m": sill },
    })
}

fn sill_of(app: &FloorPlanApp, window: u64) -> f64 {
    app.project
        .openings
        .iter()
        .find(|opening| opening.id == window)
        .unwrap()
        .sill()
}

#[test]
fn a_sill_change_goes_from_lookup_to_verification_with_one_guid() {
    let House {
        mut app,
        ground,
        upper,
        ground_window,
        upper_window,
    } = house();

    // The query tells the two kitchen windows apart by floor.
    let found = app.ok(
        "consultar_elementos",
        json!({ "tipo": "janela", "nome": "cozinha" }),
    );
    assert_eq!(found["total"], 2);
    assert_eq!(found["ambiguo"], true);
    let results = found["resultados"].as_array().unwrap();
    assert_eq!(results[0]["pavimento_id"], ground);
    assert_eq!(results[0]["pavimento_ativo"], true);
    assert_eq!(results[1]["pavimento_id"], upper);
    assert_eq!(results[0]["guid"], guid(&app, ground_window));
    assert_eq!(results[1]["id"], upper_window);
    assert_eq!(results[0]["relacoes"]["comodos"][0]["nome"], "Cozinha");
    assert_eq!(results[0]["propriedades"]["peitoril_m"], 1.1);
    assert!(
        results[0]["motivos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason.as_str().unwrap().contains("Cozinha"))
    );
    let window_guid = results[0]["guid"].as_str().unwrap().to_owned();
    // Asked by floor, the reference is no longer ambiguous.
    let only_upper = app.ok(
        "consultar_elementos",
        json!({ "tipo": "janelas", "comodos": ["Cozinha"], "pavimento_id": upper }),
    );
    assert_eq!(only_upper["total"], 1);
    assert_eq!(only_upper["resultados"][0]["id"], upper_window);

    // The preview changes nothing and shows exactly the sill.
    let revision = app.plan_log.revision;
    let undo_steps = app.history.undo_labels().len();
    let before = app.project.clone();
    let preview = app.ok(
        "preparar_edicao",
        json!({
            "contexto": found["contexto"].clone(),
            "alvo": { "tipo": "janela", "guid": window_guid },
            "operacao": { "tipo": "ajustar_abertura", "peitoril_m": 1.2 },
        }),
    );
    assert_eq!(preview["estado"], "previa");
    assert_eq!(app.project, before);
    assert_eq!(app.plan_log.revision, revision);
    assert_eq!(app.history.undo_labels().len(), undo_steps);
    let expected = json!([{
        "guid": window_guid,
        "id": ground_window,
        "tipo": "janela",
        "propriedade": "peitoril_m",
        "antes": 1.1,
        "depois": 1.2,
        "unidade": "m",
        "origem": "solicitada",
    }]);
    assert_eq!(preview["alteracoes"], expected);
    assert_eq!(preview["alvo"]["guid"], window_guid);
    assert_eq!(preview["revisao_base"], revision);

    // Applied: one revision, one undo step, the same change as the preview.
    let reference = preview["referencia"].as_str().unwrap().to_owned();
    let receipt = app.ok("aplicar_edicao", json!({ "referencia": reference }));
    assert_eq!(receipt["estado"], "aplicado");
    assert_eq!(receipt["alteracoes"], expected);
    assert_eq!(receipt["confere_com_previa"], true);
    assert_eq!(receipt["revisao_resultante"], revision + 1);
    assert_eq!(app.plan_log.revision, revision + 1);
    assert_eq!(app.history.undo_labels().len(), undo_steps + 1);
    assert!((sill_of(&app, ground_window) - 1.2).abs() < 1e-9);

    // The model changed in exactly the requested property.
    let changed = app.project.changes_since(&before);
    assert_eq!(changed.changed, vec![Element::Opening(ground_window)]);
    assert!(changed.added.is_empty() && changed.removed.is_empty());
    let diff = app
        .project
        .property_changes_since(&before, &changed.changed);
    assert_eq!(diff.changes.len(), 1);
    assert_eq!(diff.changes[0].property, "peitoril_m");
    // The other kitchen's window is untouched.
    let upper_level = app
        .project
        .floors
        .levels
        .iter()
        .find(|level| level.id == upper)
        .unwrap();
    let other = upper_level
        .data
        .openings
        .iter()
        .find(|opening| opening.id == upper_window)
        .unwrap();
    assert_eq!(other.sill, None);

    // The history names the same window and the same values.
    let history = app.ok("mudancas_desde", json!({ "revisao": revision }));
    let entry = &history["mudancas"][0];
    assert_eq!(entry["ferramenta"], "aplicar_edicao");
    assert_eq!(entry["alterados"][0]["guid"], window_guid);
    assert_eq!(entry["propriedades"][0]["propriedade"], "peitoril_m");
    assert_eq!(entry["propriedades"][0]["antes"], 1.1);
    assert_eq!(entry["propriedades"][0]["depois"], 1.2);

    // A reference is used once.
    let again = app.refused("aplicar_edicao", json!({ "referencia": reference }));
    assert_eq!(again["erro"]["codigo"], "referencia_desconhecida");

    // One undo step takes it back.
    app.ok("desfazer", json!({}));
    assert!((sill_of(&app, ground_window) - 1.1).abs() < 1e-9);
}

#[test]
fn an_edit_after_another_change_conflicts_before_touching_the_model() {
    let House {
        mut app,
        ground_window,
        ..
    } = house();
    let preview = app.ok("preparar_edicao", sill_edit(&app, ground_window, 1.2));
    let reference = preview["referencia"].as_str().unwrap().to_owned();

    // The person draws a wall in between.
    let previous = app.project.clone();
    app.project
        .add_wall(
            crate::domain::geometry::Point::new(10.0, 0.0),
            crate::domain::geometry::Point::new(14.0, 0.0),
        )
        .unwrap();
    assert!(app.record_change(previous));
    let after_person = app.project.clone();

    let conflict = app.refused("aplicar_edicao", json!({ "referencia": reference }));
    assert_eq!(conflict["estado"], "conflito");
    assert_eq!(conflict["aplicado"], false);
    assert_eq!(conflict["erro"]["codigo"], "revisao_desatualizada");
    assert_eq!(conflict["erro"]["detalhes"]["mudancas_do_usuario"], 1);
    assert_eq!(
        conflict["erro"]["detalhes"]["mudancas"][0]["origem"],
        "usuario"
    );
    assert_eq!(conflict["contexto"]["revisao"], app.plan_log.revision);
    assert_eq!(app.project, after_person);

    // Recovering: prepare again on the current revision.
    let again = app.ok("preparar_edicao", sill_edit(&app, ground_window, 1.2));
    let applied = app.ok(
        "aplicar_edicao",
        json!({ "referencia": again["referencia"] }),
    );
    assert_eq!(applied["estado"], "aplicado");
}

#[test]
fn a_floor_or_project_switch_conflicts_before_touching_the_model() {
    let House {
        mut app,
        upper,
        ground_window,
        upper_window,
        ..
    } = house();

    // A floor switch between preview and apply.
    let preview = app.ok("preparar_edicao", sill_edit(&app, ground_window, 1.2));
    app.ok(
        "pavimentos",
        json!({ "acao": "trocar", "pavimento_id": upper }),
    );
    let before = app.project.clone();
    let conflict = app.refused(
        "aplicar_edicao",
        json!({ "referencia": preview["referencia"] }),
    );
    assert_eq!(conflict["erro"]["codigo"], "pavimento_diferente");
    assert_eq!(conflict["contexto"]["pavimento_id"], upper);
    assert_eq!(app.project, before);

    // A window on a floor that is not active is found, but not edited.
    let elsewhere = app.refused("preparar_edicao", sill_edit(&app, ground_window, 1.2));
    assert_eq!(elsewhere["erro"]["codigo"], "alvo_em_outro_pavimento");
    assert!(elsewhere["erro"]["detalhes"]["pavimento_id"].is_u64());

    // A project switch between preview and apply.
    let preview = app.ok("preparar_edicao", sill_edit(&app, upper_window, 1.3));
    app.ok("abas", json!({ "acao": "nova" }));
    let before = app.project.clone();
    let conflict = app.refused(
        "aplicar_edicao",
        json!({ "referencia": preview["referencia"] }),
    );
    assert_eq!(conflict["erro"]["codigo"], "projeto_diferente");
    assert_eq!(app.project, before);
}

#[test]
fn errors_say_what_to_fix_and_a_value_in_effect_is_sem_efeito() {
    let House {
        mut app,
        ground_window,
        ..
    } = house();
    let revision = app.plan_log.revision;

    // Already 1.10 m: nothing to do, and the value in effect is given.
    let same = app.ok("aplicar_edicao", sill_edit(&app, ground_window, 1.1));
    assert_eq!(same["estado"], "sem_efeito");
    assert_eq!(same["efetivo"]["peitoril_m"], 1.1);
    assert_eq!(app.plan_log.revision, revision);

    // Out of range: the unit and the range.
    let high = app.refused("preparar_edicao", sill_edit(&app, ground_window, 3.0));
    assert_eq!(high["estado"], "recusado");
    assert_eq!(high["erro"]["codigo"], "valor_invalido");
    assert_eq!(high["erro"]["campo"], "operacao.peitoril_m");
    assert_eq!(high["erro"]["detalhes"]["unidade"], "m");
    assert_eq!(high["erro"]["detalhes"]["faixa"]["max"], 2.5);

    // A wrong type is refused, not read as missing.
    let mut wrong = sill_edit(&app, ground_window, 1.2);
    wrong["operacao"]["peitoril_m"] = json!(true);
    let wrong = app.refused("preparar_edicao", wrong);
    assert_eq!(wrong["erro"]["codigo"], "valor_invalido");

    // An unknown field: the argument and the accepted ones.
    let mut unknown = sill_edit(&app, ground_window, 1.2);
    unknown["operacao"] = json!({ "tipo": "ajustar_abertura", "peitoril": 1.2 });
    let unknown = app.refused("preparar_edicao", unknown);
    assert_eq!(unknown["erro"]["codigo"], "campo_desconhecido");
    assert_eq!(unknown["erro"]["campo"], "operacao.peitoril");
    assert!(
        unknown["erro"]["detalhes"]["aceitos"]
            .as_array()
            .unwrap()
            .contains(&json!("peitoril_m"))
    );

    // A sill on a door is an incompatible combination.
    let wall = app
        .project
        .openings
        .iter()
        .find(|opening| opening.id == ground_window)
        .unwrap()
        .wall_id;
    let room_wall = app
        .project
        .rooms
        .iter()
        .flat_map(|room| room.wall_ids.clone())
        .find(|id| *id != wall)
        .unwrap();
    let door = app.ok(
        "inserir_abertura",
        json!({ "parede_id": room_wall, "tipo": "porta" }),
    )["id"]
        .as_u64()
        .unwrap();
    let door_sill = app.refused(
        "preparar_edicao",
        json!({
            "contexto": context(&app),
            "alvo": { "tipo": "porta", "guid": guid(&app, door) },
            "operacao": { "tipo": "ajustar_abertura", "peitoril_m": 1.0 },
        }),
    );
    assert_eq!(door_sill["erro"]["codigo"], "combinacao_incompativel");
    assert_eq!(door_sill["erro"]["campo"], "operacao.peitoril_m");

    // The type named must be the element's.
    let mismatch = app.refused(
        "preparar_edicao",
        json!({
            "contexto": context(&app),
            "alvo": { "tipo": "porta", "guid": guid(&app, ground_window) },
            "operacao": { "tipo": "ajustar_abertura", "altura_m": 1.2 },
        }),
    );
    assert_eq!(mismatch["erro"]["codigo"], "tipo_incompativel");

    // A second window in the kitchen makes "the kitchen window" ambiguous.
    let third_wall = app
        .project
        .rooms
        .iter()
        .flat_map(|room| room.wall_ids.clone())
        .find(|id| *id != wall && *id != room_wall)
        .unwrap();
    app.ok(
        "inserir_abertura",
        json!({ "parede_id": third_wall, "tipo": "janela" }),
    );
    let ambiguous = app.refused(
        "preparar_edicao",
        json!({
            "contexto": context(&app),
            "alvo": { "tipo": "janela", "comodo": "Cozinha" },
            "operacao": { "tipo": "ajustar_abertura", "peitoril_m": 1.2 },
        }),
    );
    assert_eq!(ambiguous["erro"]["codigo"], "alvo_ambiguo");
    assert!(
        ambiguous["erro"]["detalhes"]["candidatos"]
            .as_array()
            .unwrap()
            .len()
            >= 2
    );
}

#[test]
fn a_finish_change_keeps_the_room_and_changes_only_the_finish() {
    let House { mut app, .. } = house();
    let room = app.project.rooms[0].id;
    let receipt = app.ok(
        "aplicar_edicao",
        json!({
            "contexto": context(&app),
            "alvo": { "tipo": "comodo", "guid": guid(&app, room) },
            "operacao": { "tipo": "ajustar_acabamentos", "acabamento_piso": "Porcelanato" },
        }),
    );
    assert_eq!(receipt["estado"], "aplicado");
    assert_eq!(receipt["confere_com_previa"], Value::Null);
    assert_eq!(
        receipt["alteracoes"],
        json!([{
            "guid": guid(&app, room),
            "id": room,
            "tipo": "comodo",
            "propriedade": "acabamento_piso",
            "antes": null,
            "depois": "Porcelanato",
            "unidade": null,
            "origem": "solicitada",
        }])
    );
    assert_eq!(
        app.project.rooms[0].finishes.as_ref().unwrap().floor,
        "Porcelanato"
    );
}

#[test]
fn a_dry_run_sees_a_sill_change_and_a_simulated_apply_keeps_the_reference() {
    let House {
        mut app,
        ground_window,
        ..
    } = house();
    // editar_abertura changing only the sill used to show no modification.
    let simulated = app.ok(
        "editar_abertura",
        json!({ "id": ground_window, "peitoril": 1.3, "dry_run": true }),
    );
    let changes = &simulated["alteracoes_simuladas"];
    assert_eq!(changes["modificados"], 1);
    assert_eq!(changes["propriedades"][0]["propriedade"], "peitoril_m");
    assert_eq!(changes["propriedades"][0]["depois"], 1.3);

    let preview = app.ok("preparar_edicao", sill_edit(&app, ground_window, 1.2));
    let before = app.project.clone();
    let dry = app.ok(
        "aplicar_edicao",
        json!({ "referencia": preview["referencia"], "dry_run": true }),
    );
    assert_eq!(dry["estado"], "simulado");
    assert_eq!(app.project, before);
    let applied = app.ok(
        "aplicar_edicao",
        json!({ "referencia": preview["referencia"] }),
    );
    assert_eq!(applied["estado"], "aplicado");
}

#[test]
fn the_query_says_who_selected_and_reads_past_a_drag_in_progress() {
    let House {
        mut app,
        ground_window,
        ..
    } = house();

    // The person points at the window: "this window".
    app.set_selection(Some(Selection::Opening(ground_window)));
    let this = app.ok("consultar_elementos", json!({ "selecao": true }));
    assert_eq!(this["total"], 1);
    assert_eq!(this["resultados"][0]["id"], ground_window);
    assert_eq!(this["selecao"]["origem"], "usuario");
    let plan = app.ok("obter_planta", json!({}));
    assert_eq!(plan["selecao_por"], "usuario");
    assert_eq!(plan["projeto_id"], app.active_project_id());
    assert_eq!(
        plan["pavimento_id"],
        app.project.floors.active_floor_id.unwrap()
    );

    // The assistant selects it itself.
    app.ok("selecionar", json!({ "ids": [ground_window] }));
    let selected = app.ok("consultar_elementos", json!({ "selecao": true }));
    assert_eq!(selected["selecao"]["origem"], "ia");

    // A drag in progress is neither committed nor read.
    let committed = app.project.clone();
    app.drag_initial_project = Some(committed.clone());
    let wall = app.project.walls[0].id;
    app.project
        .move_wall(wall, crate::domain::geometry::Point::new(0.5, 0.0));
    let read = app.ok(
        "consultar_elementos",
        json!({ "tipo": "parede", "id": wall }),
    );
    let start = committed.walls[0].start;
    assert_eq!(read["resultados"][0]["posicao"]["inicio"]["x"], start.x);
    assert!(app.drag_initial_project.is_some());
}

#[test]
fn read_only_mode_previews_but_does_not_apply() {
    let House {
        mut app,
        ground_window,
        ..
    } = house();
    app.mcp_mode = crate::mcp::McpAccessMode::ReadOnly;
    let preview = app.ok("preparar_edicao", sill_edit(&app, ground_window, 1.2));
    let blocked = app.run(
        "aplicar_edicao",
        json!({ "referencia": preview["referencia"] }),
    );
    assert!(blocked.is_error);
    assert!((sill_of(&app, ground_window) - 1.1).abs() < 1e-9);
}
