//! `eletrica_avancada` (T-40): power cable trays, 3D circuits, editable
//! distribution boards and the connections between equipment.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{Change, element_id, number, round, text, to_model};
use crate::{
    app::FloorPlanApp,
    domain::{
        distribution::selectivity::BreakerCurve,
        electrical::{
            boards::{
                BoardConfig, CircuitEdit, ElectricalLink, LinkKind, RcdGroup, board_schedules,
                link_issues,
            },
            trays::{TrayArrangement, power_tray_checks},
        },
        runs::{Justify, Run, RunKind, RunType},
    },
    mcp::ToolOutput,
};

fn phase_index(raw: &str) -> Option<u8> {
    match raw.trim().to_uppercase().as_str() {
        "A" | "R" | "L1" => Some(0),
        "B" | "S" | "L2" => Some(1),
        "C" | "T" | "L3" => Some(2),
        _ => None,
    }
}

fn curve_from(raw: &str) -> Option<BreakerCurve> {
    match raw.trim().to_uppercase().trim_start_matches("CURVA ") {
        "B" => Some(BreakerCurve::B),
        "C" => Some(BreakerCurve::C),
        "D" => Some(BreakerCurve::D),
        _ => None,
    }
}

fn circuit_list(value: &Value, key: &str) -> Result<Vec<u32>, String> {
    let list = value
        .as_array()
        .ok_or_else(|| format!("'{key}' deve ser uma lista de números de circuito."))?;
    let mut out = Vec::new();
    for item in list {
        let n = item
            .as_u64()
            .filter(|n| (1..=10_000).contains(n))
            .ok_or_else(|| format!("'{key}': circuitos são números de 1 a 10000."))?;
        out.push(n as u32);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

fn whole(args: &Value, key: &str) -> Result<Option<Option<u32>>, String> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => v
            .as_u64()
            .filter(|n| *n <= 1000)
            .map(|n| Some(Some(n as u32)))
            .ok_or_else(|| format!("'{key}' deve ser um número inteiro de 0 a 1000 (ou null).")),
    }
}

fn boards_json(app: &FloorPlanApp) -> Value {
    let schedule = app.project.load_schedule();
    json!(
        board_schedules(&app.project, &schedule)
            .iter()
            .map(|b| json!({
                "quadro": b.panel_id,
                "nome": b.label,
                "geral": b.main,
                "reservas": b.reserves,
                "reservas_minimas": b.reserves_required,
                "modulos_usados": b.modules_used,
                "modulos": b.modules,
                "modulos_recomendados": b.recommended_modules,
                "dps": b.dps,
                "grupos_dr": b.rcd_groups.iter().map(|g| json!({
                    "nome": g.name, "corrente_a": g.rating_a, "sensibilidade_ma": g.sensitivity_ma,
                    "polos": g.poles, "circuitos": g.circuits,
                })).collect::<Vec<_>>(),
                "circuitos": b.rows.iter().map(|r| json!({
                    "numero": r.circuit,
                    "descricao": r.description,
                    "tipo": r.kind,
                    "polos": r.poles,
                    "fases": r.phases,
                    "potencia_va": round(r.power_va),
                    "corrente_a": round(r.current_a),
                    "disjuntor_a": r.breaker_a,
                    "curva": r.curve.label(),
                    "fio_mm2": r.wire_mm2,
                    "capacidade_corrigida_a": r.capacity_a.map(round),
                    "fator_agrupamento": r.grouping_factor,
                    "dr": r.rcd,
                    "exige_dr": r.needs_rcd,
                    "motor": r.motor,
                })).collect::<Vec<_>>(),
                "problemas": b.issues.iter().map(|i| json!({
                    "gravidade": if i.error { "erro" } else { "alerta" },
                    "circuito": i.circuit,
                    "mensagem": i.message,
                })).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>()
    )
}

fn trays_json(app: &FloorPlanApp) -> Value {
    let schedule = app.project.load_schedule();
    json!(
        power_tray_checks(&app.project, &schedule)
            .iter()
            .map(|t| json!({
                "trecho": t.run_id,
                "tipo": t.type_name,
                "comprimento_m": round(t.length_m),
                "largura_mm": round(t.width_mm),
                "altura_mm": round(t.depth_mm),
                "circuitos": t.circuits,
                "atribuidos_manualmente": t.assigned,
                "arranjo": t.arrangement.key(),
                "fator_agrupamento": t.factor,
                "condutores": t.conductors,
                "ocupacao_pct": round(t.fill_percent),
                "limite_pct": t.fill_limit_percent,
                "fios_aumentados": t.raised.iter().map(|(c, s)| json!({"circuito": c, "mm2": s})).collect::<Vec<_>>(),
                "sem_protecao": t.unprotected,
            }))
            .collect::<Vec<_>>()
    )
}

fn links_json(app: &FloorPlanApp) -> Value {
    json!(
        app.project
            .electrical_design
            .links
            .iter()
            .map(|l| json!({
                "id": l.id,
                "tipo": l.kind.key(),
                "de": l.from,
                "para": l.to,
                "circuito": l.circuit,
                "potencia_va": l.power_va,
                "nome": l.label,
            }))
            .collect::<Vec<_>>()
    )
}

impl FloorPlanApp {
    pub(super) fn tool_electrical_advanced(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let action = text(args, "acao").unwrap_or_else(|| "verificar".to_owned());
        match action.as_str() {
            "verificar" => {
                let schedule = self.project.load_schedule();
                let boards = board_schedules(&self.project, &schedule);
                let trays = power_tray_checks(&self.project, &schedule);
                let links = link_issues(&self.project, &schedule);
                let errors = boards
                    .iter()
                    .flat_map(|b| b.issues.iter())
                    .chain(links.iter())
                    .filter(|i| i.error)
                    .count();
                let mut text = format!(
                    "{} quadro(s), {} eletrocalha(s) de força, {} conexão(ões); {} erro(s).",
                    boards.len(),
                    trays.len(),
                    self.project.electrical_design.links.len(),
                    errors
                );
                for issue in boards
                    .iter()
                    .flat_map(|b| b.issues.iter())
                    .chain(links.iter())
                    .take(12)
                {
                    text.push_str(&format!(
                        "\n- [{}] {}",
                        if issue.error { "erro" } else { "alerta" },
                        issue.message
                    ));
                }
                for t in trays
                    .iter()
                    .filter(|t| t.fill_percent > t.fill_limit_percent)
                {
                    text.push_str(&format!(
                        "\n- [alerta] Eletrocalha #{}: {:.0} % de ocupação (limite {:.0} %).",
                        t.run_id, t.fill_percent, t.fill_limit_percent
                    ));
                }
                Ok(ToolOutput::ok(text).with_structured(json!({
                    "quadros": boards_json(self),
                    "eletrocalhas": trays_json(self),
                    "conexoes": links_json(self),
                    "problemas_conexoes": links.iter().map(|i| json!({
                        "gravidade": if i.error { "erro" } else { "alerta" },
                        "mensagem": i.message,
                    })).collect::<Vec<_>>(),
                })))
            }
            "quadros" => Ok(ToolOutput::ok("Quadros de distribuição editados.")
                .with_structured(json!({ "quadros": boards_json(self) }))),
            "eletrocalhas" => Ok(ToolOutput::ok("Eletrocalhas de força.")
                .with_structured(json!({ "eletrocalhas": trays_json(self) }))),
            "conexoes" => Ok(ToolOutput::ok("Conexões entre equipamentos.")
                .with_structured(json!({ "conexoes": links_json(self) }))),
            "rotas_3d" => {
                let paths = self.project.circuit_paths_3d();
                let list: Vec<Value> = paths
                    .iter()
                    .map(|p| {
                        json!({
                            "circuito": p.circuit,
                            "quadro": p.board_id,
                            "maior_comprimento_m": round(p.longest_m),
                            "pontos": p.routes.iter().map(|r| json!({
                                "ponto": r.device_id,
                                "comprimento_m": round(r.length_m),
                                "pelos_eletrodutos": r.along_conduits,
                                "caminho": r.points.iter().map(|q| {
                                    let (x, y) = super::from_model(crate::domain::geometry::Point::new(q[0], q[1]));
                                    json!([round(x), round(y), round(q[2])])
                                }).collect::<Vec<_>>(),
                            })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!(
                    "{} circuito(s) com rota 3D do quadro aos pontos.",
                    list.len()
                ))
                .with_structured(json!({ "circuitos": list })))
            }
            "configurar_quadro" => {
                let panel = element_id(args, "quadro")?;
                let mut config = self
                    .project
                    .electrical_design
                    .board(panel)
                    .cloned()
                    .unwrap_or(BoardConfig {
                        panel_id: panel,
                        dps: self.project.panels().first().is_some_and(|m| m.id == panel)
                            && self.project.electrical.earthing.has_dps_at_entrance,
                        ..BoardConfig::default()
                    });
                if let Some(name) = args.get("nome").and_then(Value::as_str) {
                    config.name = name.to_owned();
                }
                if let Some(m) = whole(args, "modulos")? {
                    config.modules = m;
                }
                if let Some(r) = whole(args, "reservas")? {
                    config.reserves = r;
                }
                if let Some(d) = args.get("dps").and_then(Value::as_bool) {
                    config.dps = d;
                }
                if let Some(groups) = args.get("grupos_dr") {
                    let list = groups.as_array().ok_or("'grupos_dr' deve ser uma lista.")?;
                    config.rcd_groups = list
                        .iter()
                        .map(|g| {
                            Ok(RcdGroup {
                                name: text(g, "nome").ok_or("Cada DR precisa de 'nome'.")?,
                                rating_a: number(g, "corrente_a")?.unwrap_or(40.0),
                                sensitivity_ma: number(g, "sensibilidade_ma")?.unwrap_or(30.0),
                                poles: g
                                    .get("polos")
                                    .and_then(Value::as_u64)
                                    .map_or(2, |p| p.min(10) as u8),
                                circuits: match g.get("circuitos") {
                                    Some(v) => circuit_list(v, "circuitos")?,
                                    None => Vec::new(),
                                },
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                }
                self.apply_change(None, |project| {
                    project.configure_board(config)?;
                    Ok(Change::new(format!("Quadro {panel} configurado.")))
                })
            }
            "editar_circuito" => {
                let number_arg = args
                    .get("numero")
                    .and_then(Value::as_u64)
                    .filter(|n| (1..=10_000).contains(n))
                    .ok_or("Informe 'numero': o circuito (1 a 10000).")?
                    as u32;
                let mut edit = self
                    .project
                    .electrical_design
                    .circuit(number_arg)
                    .cloned()
                    .unwrap_or(CircuitEdit {
                        number: number_arg,
                        ..CircuitEdit::default()
                    });
                if let Some(d) = args.get("descricao") {
                    edit.description = d.as_str().unwrap_or_default().to_owned();
                }
                match args.get("disjuntor_a") {
                    None => {}
                    Some(Value::Null) => edit.breaker_a = None,
                    Some(_) => edit.breaker_a = number(args, "disjuntor_a")?,
                }
                match args.get("curva") {
                    None => {}
                    Some(Value::Null) => edit.curve = None,
                    Some(v) => {
                        edit.curve = Some(
                            v.as_str()
                                .and_then(curve_from)
                                .ok_or("'curva' deve ser B, C ou D.")?,
                        );
                    }
                }
                match args.get("fases") {
                    None => {}
                    Some(Value::Null) => edit.phases = None,
                    Some(v) => {
                        let list = v
                            .as_array()
                            .ok_or("'fases' deve ser uma lista como [\"A\"].")?;
                        edit.phases = Some(
                            list.iter()
                                .map(|p| p.as_str().and_then(phase_index))
                                .collect::<Option<Vec<u8>>>()
                                .ok_or("Fases: use A, B ou C.")?,
                        );
                    }
                }
                self.apply_change(Some("Nada a alterar nesse circuito."), |project| {
                    project.edit_circuit(edit)?;
                    Ok(Change::new(format!(
                        "Circuito {number_arg} editado no quadro."
                    )))
                })
            }
            "criar_eletrocalha" => {
                let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                    number(args, "x1")?,
                    number(args, "y1")?,
                    number(args, "x2")?,
                    number(args, "y2")?,
                ) else {
                    return Err("Informe x1, y1, x2 e y2 (metros).".to_owned());
                };
                let width = number(args, "largura_mm")?.unwrap_or(100.0);
                let height = number(args, "altura_mm")?.unwrap_or(50.0);
                if !(50.0..=1000.0).contains(&width) || !(25.0..=200.0).contains(&height) {
                    return Err(
                        "Eletrocalha de 50 a 1000 mm de largura e 25 a 200 mm de altura."
                            .to_owned(),
                    );
                }
                let arrangement = match text(args, "arranjo") {
                    Some(raw) => TrayArrangement::from_key(&raw)
                        .ok_or("'arranjo' deve ser feixe, camada_perfurada ou camada_lisa.")?,
                    None => TrayArrangement::Bunched,
                };
                let mut params = BTreeMap::new();
                params.insert("arranjo".to_owned(), json!(arrangement.key()));
                if let Some(v) = args.get("circuitos").filter(|v| !v.is_null()) {
                    params.insert("circuitos".to_owned(), json!(circuit_list(v, "circuitos")?));
                }
                if let Some(limit) = number(args, "ocupacao_max")? {
                    params.insert("ocupacao_max".to_owned(), json!(limit.clamp(10.0, 60.0)));
                }
                let z = number(args, "elevacao_m")?;
                let type_name = format!("Eletrocalha de força {width:.0}×{height:.0}");
                self.apply_change(None, |project| {
                    if !project.run_types.iter().any(|t| t.name == type_name) {
                        project.run_types.push(RunType {
                            name: type_name.clone(),
                            kind: RunKind::CableTray,
                            width_m: width / 1000.0,
                            depth_m: height / 1000.0,
                            round: false,
                            material: "Aço galvanizado".to_owned(),
                            profile: None,
                        });
                    }
                    let elevation = z.unwrap_or_else(|| project.ceiling_run_z_m());
                    let id = project.add_run(Run {
                        id: 0,
                        kind: RunKind::CableTray,
                        type_name: type_name.clone(),
                        start: to_model(x1, y1),
                        end: to_model(x2, y2),
                        offset_m: elevation,
                        end_offset_m: None,
                        justify: Justify::Centre,
                        join: true,
                        system: "Elétrica (força)".to_owned(),
                        layer_id: None,
                        params,
                    })?;
                    Ok(Change::new(format!(
                        "Eletrocalha de força {type_name} criada (trecho {id})."
                    )))
                })
            }
            "configurar_eletrocalha" => {
                let id = element_id(args, "trecho")?;
                let arrangement = match text(args, "arranjo") {
                    Some(raw) => Some(
                        TrayArrangement::from_key(&raw)
                            .ok_or("'arranjo' deve ser feixe, camada_perfurada ou camada_lisa.")?,
                    ),
                    None => None,
                };
                let circuits = match args.get("circuitos") {
                    None => None,
                    Some(Value::Null) => Some(None),
                    Some(v) => Some(Some(circuit_list(v, "circuitos")?)),
                };
                let limit = match args.get("ocupacao_max") {
                    None => None,
                    Some(Value::Null) => Some(None),
                    Some(_) => Some(number(args, "ocupacao_max")?.map(|v| v.clamp(10.0, 60.0))),
                };
                self.apply_change(Some("Nada a alterar nessa eletrocalha."), |project| {
                    let run = project
                        .runs
                        .iter_mut()
                        .find(|r| r.id == id && r.kind == RunKind::CableTray)
                        .ok_or_else(|| format!("Trecho {id} não é uma eletrocalha."))?;
                    if crate::domain::runs::RunKind::CableTray == run.kind
                        && !crate::domain::electrical::trays::is_power_tray(run)
                    {
                        run.system = "Elétrica (força)".to_owned();
                    }
                    if let Some(a) = arrangement {
                        run.params.insert("arranjo".to_owned(), json!(a.key()));
                    }
                    match circuits {
                        Some(Some(list)) => {
                            run.params.insert("circuitos".to_owned(), json!(list));
                        }
                        Some(None) => {
                            run.params.remove("circuitos");
                        }
                        None => {}
                    }
                    match limit {
                        Some(Some(v)) => {
                            run.params.insert("ocupacao_max".to_owned(), json!(v));
                        }
                        Some(None) => {
                            run.params.remove("ocupacao_max");
                        }
                        None => {}
                    }
                    Ok(Change::new(format!("Eletrocalha {id} configurada.")))
                })
            }
            "conectar" => {
                let kind = match text(args, "tipo") {
                    Some(raw) => LinkKind::from_key(&raw)
                        .ok_or("'tipo' deve ser alimentador, equipamento ou comando.")?,
                    None => {
                        return Err(
                            "Informe 'tipo': alimentador, equipamento ou comando.".to_owned()
                        );
                    }
                };
                let link = ElectricalLink {
                    id: 0,
                    kind,
                    from: element_id(args, "de")?,
                    to: element_id(args, "para")?,
                    circuit: args
                        .get("circuito")
                        .and_then(Value::as_u64)
                        .filter(|n| (1..=10_000).contains(n))
                        .map(|n| n as u32),
                    power_va: number(args, "potencia_va")?,
                    label: text(args, "nome").unwrap_or_default(),
                };
                self.apply_change(None, |project| {
                    let id = project.add_electrical_link(link)?;
                    Ok(Change::new(format!("Conexão {id} criada.")).data(json!({ "id": id })))
                })
            }
            "desconectar" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    if project.remove_electrical_link(id) {
                        Ok(Change::new(format!("Conexão {id} removida.")))
                    } else {
                        Err(format!("Conexão {id} não encontrada."))
                    }
                })
            }
            other => Err(format!(
                "Ação '{other}' desconhecida: use verificar, quadros, eletrocalhas, conexoes, rotas_3d, configurar_quadro, editar_circuito, criar_eletrocalha, configurar_eletrocalha, conectar ou desconectar."
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;
    use serde_json::json;

    use crate::app::FloorPlanApp;
    use crate::domain::fixtures::FixtureKind;
    use crate::domain::geometry::Point;

    #[test]
    fn mcp_edits_boards_trays_and_connections() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let p = &mut app.project;
        p.add_room(Point::new(0.0, 0.0), Point::new(8.0, 4.0), "Sala")
            .unwrap();
        let (w, d) = FixtureKind::Panel.default_size();
        let panel = p
            .add_fixture(FixtureKind::Panel, Point::new(0.5, 0.1), w, d, 0)
            .unwrap();
        for i in 0..3u32 {
            let (w, d) = FixtureKind::OutletLow.default_size();
            let id = p
                .add_fixture(
                    FixtureKind::OutletLow,
                    Point::new(2.0 + f64::from(i), 3.9),
                    w,
                    d,
                    0,
                )
                .unwrap();
            p.update_electrical(id, Some(Some(i + 1)), Some(1500.0), None)
                .unwrap();
        }
        let run = |app: &mut FloorPlanApp, args: serde_json::Value| {
            app.run_mcp_tool("eletrica_avancada", &args)
        };
        let out = run(
            &mut app,
            json!({"acao": "configurar_quadro", "quadro": panel, "nome": "QDG", "modulos": 12, "dps": true,
                   "grupos_dr": [{"nome": "DR1", "corrente_a": 40, "sensibilidade_ma": 30, "circuitos": [1, 2]}]}),
        );
        assert!(!out.is_error, "{}", out.text);
        let out = run(
            &mut app,
            json!({"acao": "editar_circuito", "numero": 1, "descricao": "Tomadas", "disjuntor_a": 20, "curva": "C"}),
        );
        assert!(!out.is_error, "{}", out.text);
        assert!(
            run(
                &mut app,
                json!({"acao": "editar_circuito", "numero": 1, "curva": "Z"})
            )
            .is_error
        );
        let out = run(
            &mut app,
            json!({"acao": "criar_eletrocalha", "x1": 0.5, "y1": -2.0, "x2": 7.5, "y2": -2.0, "circuitos": [1, 2, 3]}),
        );
        assert!(!out.is_error, "{}", out.text);
        let check = run(&mut app, json!({"acao": "verificar"}));
        let data = check.structured.as_ref().unwrap();
        assert_eq!(data["quadros"][0]["nome"], "QDG");
        assert_eq!(data["eletrocalhas"][0]["circuitos"], json!([1, 2, 3]));
        assert_eq!(data["eletrocalhas"][0]["fator_agrupamento"], json!(0.7));
        let tray = data["eletrocalhas"][0]["trecho"].as_u64().unwrap();
        let out = run(
            &mut app,
            json!({"acao": "configurar_eletrocalha", "trecho": tray, "arranjo": "camada_perfurada"}),
        );
        assert!(!out.is_error, "{}", out.text);
        let feeder = run(
            &mut app,
            json!({"acao": "conectar", "tipo": "alimentador", "de": panel, "para": panel}),
        );
        assert!(feeder.is_error);
        let routes = run(&mut app, json!({"acao": "rotas_3d"}));
        assert_eq!(
            routes.structured.as_ref().unwrap()["circuitos"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(run(&mut app, json!({"acao": "desconectar", "id": 1})).is_error);
        assert!(run(&mut app, json!({"acao": "inexistente"})).is_error);
    }
}
