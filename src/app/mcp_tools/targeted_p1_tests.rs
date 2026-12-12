//! Plan P1: operations that express the requested edit. Each test is one
//! row of the plan's table: positioning an opening by a measured distance
//! from a reference, absolute swing, hinge and width anchors, moving one
//! side of a room, and matching markups and image pixels to GUIDs.

use eframe::egui;
use serde_json::{Value, json};

use crate::app::FloorPlanApp;
use crate::mcp::ToolOutput;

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

fn edit(app: &FloorPlanApp, kind: &str, id: u64, operation: Value) -> Value {
    json!({
        "contexto": context(app),
        "alvo": { "tipo": kind, "guid": guid(app, id) },
        "operacao": operation,
    })
}

fn room(app: &mut FloorPlanApp, name: &str, x: f64, width: f64) -> u64 {
    app.ok(
        "criar_comodo",
        json!({ "nome": name, "x": x, "y": 0, "largura": width, "comprimento": 3 }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// A room's wall lying on the line `y` (plan coordinates, Y up).
fn wall_at_y(app: &FloorPlanApp, room: u64, y: f64) -> u64 {
    let room = app.project.rooms.iter().find(|r| r.id == room).unwrap();
    *room
        .wall_ids
        .iter()
        .find(|id| {
            let wall = app.project.walls.iter().find(|w| w.id == **id).unwrap();
            (wall.start.y + y).abs() < 1e-6 && (wall.end.y + y).abs() < 1e-6
        })
        .unwrap()
}

/// The wall two rooms share.
fn shared_wall(app: &FloorPlanApp, a: u64, b: u64) -> u64 {
    let walls = |id: u64| {
        app.project
            .rooms
            .iter()
            .find(|r| r.id == id)
            .unwrap()
            .wall_ids
            .clone()
    };
    let other = walls(b);
    walls(a).into_iter().find(|w| other.contains(w)).unwrap()
}

fn insert(app: &mut FloorPlanApp, wall: u64, kind: &str, position: f64) -> u64 {
    app.ok(
        "inserir_abertura",
        json!({ "parede_id": wall, "tipo": kind, "posicao": position }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// The opening's jambs as plan X coordinates (for a horizontal wall),
/// smaller first.
fn jambs_x(app: &FloorPlanApp, id: u64) -> (f64, f64) {
    let opening = app.project.openings.iter().find(|o| o.id == id).unwrap();
    let wall = app
        .project
        .walls
        .iter()
        .find(|w| w.id == opening.wall_id)
        .unwrap();
    let start = app.project.opening_start_offset(id).unwrap();
    let direction = wall.end.minus(wall.start).normalized().unwrap();
    let a = wall.start.x + direction.x * start;
    let b = wall.start.x + direction.x * (start + opening.width());
    (a.min(b), a.max(b))
}

/// Sala (0..4) beside Corredor (4..6), both 3 m deep.
fn living_and_hall() -> (FloorPlanApp, u64, u64) {
    let mut app = FloorPlanApp::new(&egui::Context::default());
    let living = room(&mut app, "Sala", 0.0, 4.0);
    let hall = room(&mut app, "Corredor", 4.0, 2.0);
    (app, living, hall)
}

#[test]
fn an_opening_is_placed_by_distance_from_a_corner_or_towards_a_room() {
    let (mut app, living, _) = living_and_hall();
    let bottom = wall_at_y(&app, living, 0.0);
    let door = insert(&mut app, bottom, "porta", 0.5);
    let wall = app
        .project
        .walls
        .iter()
        .find(|w| w.id == bottom)
        .unwrap()
        .clone();
    let corner_is_start = wall.start.x < wall.end.x;
    let half = app.project.wall_end_margin(bottom, corner_is_start);

    // "Leave 30 cm between the corner and the jamb", from the corner's face.
    let receipt = app.ok(
        "aplicar_edicao",
        edit(
            &app,
            "porta",
            door,
            json!({
                "tipo": "posicionar_abertura",
                "referencia": if corner_is_start { "inicio_parede" } else { "fim_parede" },
                "distancia_m": 0.30,
                "medida": "face_interna",
            }),
        ),
    );
    assert_eq!(receipt["estado"], "aplicado");
    assert_eq!(receipt["verificacoes"][0]["ok"], true);
    assert_eq!(receipt["verificacoes"][0]["efetivo"], 0.3);
    assert_eq!(receipt["resolucao"]["medida"], "face_interna");
    let (left, _) = jambs_x(&app, door);
    assert!((left - (half + 0.30)).abs() < 1e-6, "left jamb at {left}");

    // "Move the door 20 cm toward the hallway".
    let before = jambs_x(&app, door).0;
    let moved = app.ok(
        "aplicar_edicao",
        edit(
            &app,
            "porta",
            door,
            json!({
                "tipo": "posicionar_abertura",
                "referencia": "posicao_atual",
                "distancia_m": 0.20,
                "em_direcao_a": "Corredor",
            }),
        ),
    );
    assert_eq!(moved["verificacoes"][0]["ok"], true);
    assert!((jambs_x(&app, door).0 - before - 0.20).abs() < 1e-6);
    assert!(
        moved["alteracoes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["propriedade"] == "batente_inicio_m" || c["propriedade"] == "batente_fim_m")
    );

    // A window in the way: refused with a feasible distance and the window.
    let window = insert(
        &mut app,
        bottom,
        "janela",
        if corner_is_start { 0.8 } else { 0.2 },
    );
    let state = app.project.clone();
    let far = json!({
        "tipo": "posicionar_abertura",
        "referencia": if corner_is_start { "inicio_parede" } else { "fim_parede" },
        "distancia_m": 2.6,
        "medida": "face_interna",
    });
    let conflict = app.refused("preparar_edicao", edit(&app, "porta", door, far.clone()));
    assert_eq!(conflict["erro"]["codigo"], "posicao_inviavel");
    let details = &conflict["erro"]["detalhes"];
    assert_eq!(details["interferencia"]["guid"], guid(&app, window));
    let feasible = details["distancia_viavel"].as_f64().unwrap();
    assert!(feasible < 2.6);
    assert!(!details["faixa_valida_m"].as_array().unwrap().is_empty());
    assert_eq!(app.project, state);

    // Allowed to adjust: placed at the feasible distance, and it says so.
    let mut adjusted = far;
    adjusted["ajuste_permitido"] = json!(true);
    let receipt = app.ok("aplicar_edicao", edit(&app, "porta", door, adjusted));
    assert_eq!(receipt["verificacoes"][0]["ok"], false);
    assert_eq!(receipt["verificacoes"][0]["efetivo"], feasible);
    assert!(receipt["resolucao"]["ajuste"].is_object());
}

#[test]
fn swing_hinge_and_width_anchors_are_absolute() {
    let (mut app, living, hall) = living_and_hall();
    let between = shared_wall(&app, living, hall);
    let door = insert(&mut app, between, "porta", 0.5);

    // "Have the door swing into the hallway", then the living room.
    let into_hall = json!({ "tipo": "ajustar_abertura", "abre_para": "Corredor" });
    let first = app.run(
        "aplicar_edicao",
        edit(&app, "porta", door, into_hall.clone()),
    );
    assert!(!first.is_error, "{}", first.text);
    let found = app.ok("consultar_elementos", json!({ "id": door }));
    let placement = &found["resultados"][0]["posicao"]["ao_longo_da_parede"]["porta"];
    assert_eq!(placement["abre_para"], "Corredor");
    assert_eq!(placement["outro_lado"], "Sala");
    assert_eq!(
        found["resultados"][0]["propriedades"]["abre_para"],
        "Corredor"
    );
    // Repeating an absolute setting yields the same state.
    let again = app.ok("aplicar_edicao", edit(&app, "porta", door, into_hall));
    assert_eq!(again["estado"], "sem_efeito");
    let living_side = app.ok(
        "aplicar_edicao",
        edit(
            &app,
            "porta",
            door,
            json!({ "tipo": "ajustar_abertura", "abre_para": "sala" }),
        ),
    );
    assert_eq!(living_side["estado"], "aplicado");
    assert!(
        living_side["alteracoes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| {
                c["propriedade"] == "abre_para" && c["antes"] == "Corredor" && c["depois"] == "Sala"
            })
    );

    let hinge = json!({ "tipo": "ajustar_abertura", "dobradica": "fim_parede" });
    app.ok("aplicar_edicao", edit(&app, "porta", door, hinge.clone()));
    assert!(
        app.project
            .openings
            .iter()
            .find(|o| o.id == door)
            .unwrap()
            .flip_hinge
    );
    assert_eq!(
        app.ok("aplicar_edicao", edit(&app, "porta", door, hinge))["estado"],
        "sem_efeito"
    );

    // "Widen the window keeping the left jamb fixed".
    let bottom = wall_at_y(&app, living, 0.0);
    let window = insert(&mut app, bottom, "janela", 0.5);
    let (left, right) = jambs_x(&app, window);
    let widened = app.ok(
        "aplicar_edicao",
        edit(
            &app,
            "janela",
            window,
            json!({ "tipo": "ajustar_abertura", "largura_m": 1.6, "ancora_largura": "esquerda" }),
        ),
    );
    assert_eq!(widened["verificacoes"][0]["ok"], true);
    let (new_left, new_right) = jambs_x(&app, window);
    assert!((new_left - left).abs() < 1e-6);
    assert!((new_right - right - 0.4).abs() < 1e-6);

    // Moved to another wall, keeping its identity.
    let top = wall_at_y(&app, living, 3.0);
    let identity = guid(&app, window);
    let moved = app.ok(
        "aplicar_edicao",
        edit(
            &app,
            "janela",
            window,
            json!({
                "tipo": "posicionar_abertura",
                "parede_guid": guid(&app, top),
                "referencia": "inicio_parede",
                "distancia_m": 0.5,
            }),
        ),
    );
    assert_eq!(moved["estado"], "aplicado");
    let opening = app
        .project
        .openings
        .iter()
        .find(|o| o.id == window)
        .unwrap();
    assert_eq!(opening.wall_id, top);
    assert_eq!(guid(&app, window), identity);
    assert!(
        moved["alteracoes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["propriedade"] == "parede_id" && c["depois"] == top)
    );
    assert!(moved["resolucao"]["troca_de_parede"].is_object());
}

#[test]
fn a_room_grows_on_the_named_side_keeping_what_the_request_preserves() {
    let mut app = FloorPlanApp::new(&egui::Context::default());
    let kitchen = room(&mut app, "Cozinha", 0.0, 3.0);
    let hall = room(&mut app, "Corredor", 3.0, 2.0);

    // The query gives faces, clear and centreline widths.
    let found = app.ok("consultar_elementos", json!({ "id": kitchen }));
    let measures = &found["resultados"][0]["posicao"]["medidas"];
    assert_eq!(measures["largura_eixo_m"], 3.0);
    assert_eq!(
        measures["faces"]["direita"]["vizinhos"][0]["nome"],
        "Corredor"
    );
    let clear = measures["largura_interna_m"].as_f64().unwrap();
    assert!(clear < 3.0);

    // Keeping the hallway at 1.70 m clear refuses 40 cm, changing nothing.
    let state = app.project.clone();
    let refusal = app.refused(
        "preparar_edicao",
        edit(
            &app,
            "comodo",
            kitchen,
            json!({
                "tipo": "redimensionar_comodo",
                "vizinho": "Corredor",
                "variacao_m": 0.4,
                "preservar": [{ "comodo": "Corredor", "minimo_m": 1.7 }],
            }),
        ),
    );
    assert_eq!(refusal["erro"]["codigo"], "medida_nao_preservada");
    assert_eq!(app.project, state);

    // "40 cm wider on the hallway side".
    let receipt = app.ok(
        "aplicar_edicao",
        edit(
            &app,
            "comodo",
            kitchen,
            json!({ "tipo": "redimensionar_comodo", "vizinho": "Corredor", "variacao_m": 0.4 }),
        ),
    );
    assert_eq!(receipt["estado"], "aplicado");
    assert_eq!(receipt["resolucao"]["lado"], "direita");
    assert_eq!(receipt["resolucao"]["lado_fixo"], "esquerda");
    let check = &receipt["verificacoes"][0];
    assert_eq!(check["ok"], true);
    assert!((check["efetivo"].as_f64().unwrap() - (clear + 0.4)).abs() < 1e-3);
    let affected = receipt["comodos_afetados"].as_array().unwrap();
    assert!(
        affected
            .iter()
            .any(|r| r["id"] == hall && r["relacao"] == "comodo_vizinho")
    );
    assert!(
        affected
            .iter()
            .any(|r| r["id"] == kitchen && r["relacao"] == "alvo")
    );
    let faces = app.project.room_faces(kitchen).unwrap();
    assert!((faces.width_axis - 3.4).abs() < 1e-6);
    assert!((app.project.room_faces(hall).unwrap().width_axis - 1.6).abs() < 1e-6);

    // Without a side: the feasible alternatives, with dimensions and effects.
    let choose = app.refused(
        "preparar_edicao",
        edit(
            &app,
            "comodo",
            kitchen,
            json!({ "tipo": "redimensionar_comodo", "variacao_m": 0.2, "eixo": "largura" }),
        ),
    );
    assert_eq!(choose["erro"]["codigo"], "escolha_necessaria");
    let alternatives = choose["erro"]["detalhes"]["alternativas"]
        .as_array()
        .unwrap();
    assert_eq!(alternatives.len(), 2);
    for alternative in alternatives {
        assert_eq!(alternative["viavel"], true);
        assert_eq!(alternative["operacao"]["lado"], alternative["lado"]);
        assert_eq!(alternative["largura_eixo_m"], 3.6);
    }

    // To a final clear width.
    let exact = app.ok(
        "aplicar_edicao",
        edit(
            &app,
            "comodo",
            kitchen,
            json!({ "tipo": "redimensionar_comodo", "lado": "esquerda", "dimensao_m": 3.0, "medida": "interna" }),
        ),
    );
    assert_eq!(exact["verificacoes"][0]["ok"], true);
    assert!((app.project.room_faces(kitchen).unwrap().width_clear - 3.0).abs() < 1e-3);
}

#[test]
fn markups_and_image_pixels_lead_to_the_same_guid() {
    let mut app = FloorPlanApp::new(&egui::Context::default());
    let living = room(&mut app, "Sala", 0.0, 4.0);
    let bottom = wall_at_y(&app, living, 0.0);
    let window = insert(&mut app, bottom, "janela", 0.5);
    let window_guid = guid(&app, window);

    // "The window marked in blue".
    app.ok(
        "marcacoes",
        json!({
            "acao": "criar", "tipo": "retangulo", "cor": "azul",
            "pontos": [{ "x": 1.2, "y": -0.5 }, { "x": 2.8, "y": 0.5 }],
        }),
    );
    let marked = app.ok(
        "consultar_elementos",
        json!({ "tipo": "janela", "marcacao": "azul" }),
    );
    assert_eq!(marked["total"], 1);
    assert_eq!(marked["resultados"][0]["guid"], window_guid);

    // The image around it lists it with its pixel, and that pixel leads back.
    let image = app.run(
        "imagem_da_planta",
        json!({ "alvo_guid": window_guid, "referencias": true, "tamanho_max": 512 }),
    );
    assert!(!image.is_error, "{}", image.text);
    assert!(image.image_png.is_some());
    let data = image.structured.unwrap();
    assert_eq!(data["imagem"]["recorte"], true);
    assert_eq!(data["contexto"]["revisao"], app.plan_log.revision);
    let listed = data["elementos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["guid"] == window_guid)
        .unwrap()
        .clone();
    // The transform maps the listed pixel back to the listed point.
    let transform = &data["transformacao"];
    let scale = transform["px_por_m"].as_f64().unwrap();
    let x = transform["origem"]["x"].as_f64().unwrap() + listed["px"].as_f64().unwrap() / scale;
    let y = transform["origem"]["y"].as_f64().unwrap() - listed["py"].as_f64().unwrap() / scale;
    assert!((x - listed["x"].as_f64().unwrap()).abs() < 0.02);
    assert!((y - listed["y"].as_f64().unwrap()).abs() < 0.02);
    let at_pixel = app.ok(
        "consultar_elementos",
        json!({
            "ponto_px": { "px": listed["px"], "py": listed["py"] },
            "transformacao": transform.clone(),
            "raio_m": 0.2,
        }),
    );
    assert_eq!(at_pixel["resultados"][0]["guid"], window_guid);
    assert!(at_pixel["resultados"][0]["distancia_m"].as_f64().unwrap() < 0.05);

    // A point query in metres finds the room around it too, nearest first.
    let at_point = app.ok(
        "consultar_elementos",
        json!({ "ponto": { "x": 2.0, "y": 1.5 } }),
    );
    assert_eq!(at_point["resultados"][0]["tipo"], "comodo");
}
