//! `rede_hidraulica` (T-39): the connected 3D plumbing network, with its
//! valves, pumps, reservoirs and boxes.

use serde_json::{Value, json};

use super::{Change, element_id, number, round, text, to_model, xy};
use crate::{
    app::FloorPlanApp,
    domain::plumbing::{
        connectivity::{NetworkAnalysis, network_analysis},
        equipment::{EquipmentEdit, EquipmentKind, PlumbingEquipment, SystemClass},
        topology::{TopologySeverity, sync_plumbing_runs},
    },
    mcp::ToolOutput,
};

fn kinds_list() -> String {
    EquipmentKind::ALL
        .iter()
        .map(|k| k.key())
        .collect::<Vec<_>>()
        .join(", ")
}

fn equipment_json(e: &PlumbingEquipment) -> Value {
    json!({
        "id": e.id,
        "tipo": e.kind.key(),
        "nome": e.display_name(),
        "sistema": e.system.key(),
        "posicao": xy(e.at),
        "elevacao_m": round(e.z_m),
        "dn_mm": e.dn_mm,
        "volume_l": e.volume_l,
        "altura_m": e.height_m.map(round),
        "vazao_l_s": e.flow_l_s,
        "altura_manometrica_m": e.head_m,
    })
}

fn analysis_json(a: &NetworkAnalysis) -> Value {
    json!({
        "rede_sintetizada": a.preview,
        "comprimento_total_m": round(a.total_length_m),
        "redes": a.components.iter().map(|c| json!({
            "sistema": c.system.key(),
            "trechos": c.runs,
            "comprimento_m": round(c.length_m),
            "alimentada": c.has_source,
            "com_destino": c.has_outfall,
            "pontas_abertas": c.open_ends,
            "equipamentos": c.equipment,
        })).collect::<Vec<_>>(),
        "problemas": a.issues.iter().map(|i| json!({
            "gravidade": if i.severity == TopologySeverity::Error { "erro" } else { "alerta" },
            "tipo": i.kind,
            "sistema": i.system.key(),
            "trecho": i.run_id,
            "equipamento": i.equipment_id,
            "posicao": i.at.map(xy),
            "mensagem": i.message,
        })).collect::<Vec<_>>(),
        "conexoes": a.fitting_summary().into_iter().map(|(s, k, size, n)| json!({
            "sistema": s.key(), "conexao": k.key(), "nome": k.label(), "bitola": size, "quantidade": n,
        })).collect::<Vec<_>>(),
        "tubos": a.pipe_summary().into_iter().map(|(s, dn, m)| json!({
            "sistema": s.key(), "dn_mm": dn, "comprimento_m": round(m),
        })).collect::<Vec<_>>(),
        "bombas": a.pumps.iter().map(|p| json!({
            "equipamento": p.equipment_id,
            "nome": p.label,
            "tipo": p.kind.key(),
            "vazao_l_s": round(p.flow_l_s),
            "base_da_vazao": p.flow_basis,
            "desnivel_m": round(p.static_head_m),
            "perdas_m": round(p.friction_m),
            "altura_manometrica_m": round(p.total_head_m),
            "dn_tubo_mm": p.pipe_dn_mm,
            "dn_forchheimer_mm": p.recommended_dn_mm,
            "velocidade_m_s": p.velocity_m_s.map(round),
            "potencia_kw": round(p.power_kw),
            "motor_cv": p.motor_cv,
            "rendimento": p.efficiency,
            "utilizacao": p.utilisation.map(round),
            "valvula_retencao": p.has_check_valve,
            "registro_gaveta": p.has_gate_valve,
            "notas": p.notes,
        })).collect::<Vec<_>>(),
        "reservatorios": a.reservoir.as_ref().map(|r| json!({
            "consumo_l": round(r.drinking_required_l),
            "incendio_l": round(r.fire_required_l),
            "necessario_l": round(r.required_l),
            "superior_l": round(r.upper_l),
            "inferior_l": round(r.lower_l),
            "existente_l": round(r.provided_l),
            "utilizacao": if r.utilisation.is_finite() { json!(round(r.utilisation)) } else { Value::Null },
            "bomba_recalque": r.has_supply_pump,
        })),
    })
}

/// An optional number that may also be cleared with `null`:
/// `None` absent, `Some(None)` cleared, `Some(Some(v))` given.
fn clearable(args: &Value, key: &str) -> Result<Option<Option<f64>>, String> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(_) => Ok(Some(number(args, key)?)),
    }
}

fn summary_text(a: &NetworkAnalysis) -> String {
    let mut text = format!(
        "Rede hidráulica 3D{}: {} trecho(s) em {} rede(s), {} m, {} conexão(ões) derivada(s), {} erro(s) e {} alerta(s).",
        if a.preview {
            " (sintetizada dos projetos)"
        } else {
            ""
        },
        a.pipes.len(),
        a.components.len(),
        format!("{:.1}", a.total_length_m).replace('.', ","),
        a.fittings.len(),
        a.errors(),
        a.warnings()
    );
    for issue in a.issues.iter().take(12) {
        text.push_str(&format!(
            "\n- [{}] {}",
            if issue.severity == TopologySeverity::Error {
                "erro"
            } else {
                "alerta"
            },
            issue.message
        ));
    }
    if a.issues.len() > 12 {
        text.push_str(&format!("\n… e mais {}.", a.issues.len() - 12));
    }
    for p in &a.pumps {
        text.push_str(&format!(
            "\nBomba {}: {} L/s a {} m → {} kW{}.",
            p.label,
            format!("{:.2}", p.flow_l_s).replace('.', ","),
            format!("{:.1}", p.total_head_m).replace('.', ","),
            format!("{:.2}", p.power_kw).replace('.', ","),
            p.motor_cv
                .map_or_else(String::new, |cv| format!(" (motor {cv} cv)"))
        ));
    }
    if let Some(r) = &a.reservoir {
        text.push_str(&format!(
            "\nReservatórios: {:.0} L para {:.0} L necessários.",
            r.provided_l, r.required_l
        ));
    }
    text
}

impl FloorPlanApp {
    pub(super) fn tool_plumbing_network(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let action = text(args, "acao").unwrap_or_else(|| "verificar".to_owned());
        match action.as_str() {
            "verificar" | "obter" => {
                let analysis = network_analysis(&self.project);
                let mut data = analysis_json(&analysis);
                data["equipamentos"] = json!(
                    self.project
                        .plumbing
                        .equipment
                        .iter()
                        .map(equipment_json)
                        .collect::<Vec<_>>()
                );
                Ok(ToolOutput::ok(summary_text(&analysis)).with_structured(data))
            }
            "listar_equipamentos" => {
                let list: Vec<Value> = self
                    .project
                    .plumbing
                    .equipment
                    .iter()
                    .map(equipment_json)
                    .collect();
                Ok(
                    ToolOutput::ok(format!("{} equipamento(s) hidráulico(s).", list.len()))
                        .with_structured(json!({ "equipamentos": list, "tipos": kinds_list() })),
                )
            }
            "conexoes" => {
                let analysis = network_analysis(&self.project);
                let list: Vec<Value> = analysis
                    .fittings
                    .iter()
                    .map(|f| {
                        json!({
                            "conexao": f.kind.key(),
                            "nome": f.kind.label(),
                            "sistema": f.system.key(),
                            "dn_mm": f.dn_mm,
                            "dn_derivacao_mm": f.branch_dn_mm,
                            "posicao": xy(f.at),
                            "elevacao_m": round(f.z),
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!(
                    "{} conexão(ões) derivada(s) da geometria da rede.",
                    list.len()
                ))
                .with_structured(json!({
                    "conexoes": list,
                    "resumo": analysis_json(&analysis)["conexoes"].clone(),
                })))
            }
            "inserir_equipamento" => {
                let raw = text(args, "tipo")
                    .ok_or_else(|| format!("Informe 'tipo': {}.", kinds_list()))?;
                let kind = EquipmentKind::from_key(&raw).ok_or_else(|| {
                    format!(
                        "Tipo de equipamento '{raw}' desconhecido; use {}.",
                        kinds_list()
                    )
                })?;
                let (Some(x), Some(y)) = (number(args, "x")?, number(args, "y")?) else {
                    return Err("Informe 'x' e 'y' (posição em metros).".to_owned());
                };
                let system = match text(args, "sistema") {
                    Some(raw) => SystemClass::from_key(&raw).ok_or_else(|| {
                        format!(
                            "Sistema '{raw}' desconhecido; use agua_fria, agua_quente, esgoto, ventilacao, pluvial, incendio ou gas."
                        )
                    })?,
                    None => kind.default_system(),
                };
                let wall_height = self.project.wall_height;
                let equipment = PlumbingEquipment {
                    id: 0,
                    kind,
                    at: to_model(x, y),
                    z_m: number(args, "elevacao_m")?
                        .unwrap_or_else(|| kind.default_z_m(wall_height)),
                    system,
                    dn_mm: number(args, "dn_mm")?,
                    volume_l: number(args, "volume_l")?,
                    height_m: number(args, "altura_m")?,
                    flow_l_s: number(args, "vazao_l_s")?,
                    head_m: number(args, "altura_manometrica_m")?,
                    label: text(args, "nome").unwrap_or_default(),
                };
                self.apply_change(None, |project| {
                    let id = project.add_plumbing_equipment(equipment)?;
                    let placed = project
                        .plumbing
                        .equipment
                        .iter()
                        .find(|e| e.id == id)
                        .map(equipment_json)
                        .unwrap_or(Value::Null);
                    let name = project
                        .plumbing
                        .equipment
                        .iter()
                        .find(|e| e.id == id)
                        .map(PlumbingEquipment::display_name)
                        .unwrap_or_default();
                    Ok(Change::new(format!("{name} inserido (id {id}).")).data(placed))
                })
            }
            "editar_equipamento" => {
                let id = element_id(args, "id")?;
                let at = match (number(args, "x")?, number(args, "y")?) {
                    (Some(x), Some(y)) => Some(to_model(x, y)),
                    (None, None) => None,
                    _ => return Err("Informe 'x' e 'y' juntos para mover.".to_owned()),
                };
                let system = match text(args, "sistema") {
                    Some(raw) => Some(
                        SystemClass::from_key(&raw)
                            .ok_or_else(|| format!("Sistema '{raw}' desconhecido."))?,
                    ),
                    None => None,
                };
                let edit = EquipmentEdit {
                    at,
                    z_m: number(args, "elevacao_m")?,
                    system,
                    dn_mm: clearable(args, "dn_mm")?,
                    volume_l: clearable(args, "volume_l")?,
                    height_m: clearable(args, "altura_m")?,
                    flow_l_s: clearable(args, "vazao_l_s")?,
                    head_m: clearable(args, "altura_manometrica_m")?,
                    label: args.get("nome").and_then(Value::as_str).map(str::to_owned),
                };
                self.apply_change(Some("Nada a alterar nesse equipamento."), |project| {
                    project.edit_plumbing_equipment(id, edit)?;
                    let data = project
                        .plumbing
                        .equipment
                        .iter()
                        .find(|e| e.id == id)
                        .map(equipment_json)
                        .unwrap_or(Value::Null);
                    Ok(Change::new(format!("Equipamento hidráulico {id} alterado.")).data(data))
                })
            }
            "remover_equipamento" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    if project.remove_plumbing_equipment(id) {
                        Ok(Change::new(format!(
                            "Equipamento hidráulico {id} removido."
                        )))
                    } else {
                        Err(format!("Equipamento hidráulico {id} não encontrado."))
                    }
                })
            }
            "gerar_tubos" => self.apply_change(None, |project| {
                let count = sync_plumbing_runs(project);
                let analysis = network_analysis(project);
                Ok(Change::new(format!(
                    "{count} tubo(s) gerado(s) dos projetos; {}",
                    summary_text(&analysis)
                ))
                .data(analysis_json(&analysis)))
            }),
            other => Err(format!(
                "Ação '{other}' desconhecida: use verificar, listar_equipamentos, conexoes, inserir_equipamento, editar_equipamento, remover_equipamento ou gerar_tubos."
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;
    use serde_json::json;

    use crate::app::FloorPlanApp;

    #[test]
    fn mcp_places_equipment_checks_the_network_and_undoes_cleanly() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let run = |app: &mut FloorPlanApp, args: serde_json::Value| {
            app.run_mcp_tool("rede_hidraulica", &args)
        };
        // A cistern without a pump is red.
        let out = run(
            &mut app,
            json!({"acao": "inserir_equipamento", "tipo": "cisterna", "x": 1.0, "y": -1.0, "volume_l": 3000}),
        );
        assert!(!out.is_error, "{}", out.text);
        let cistern = app.project.plumbing.equipment[0].id;
        assert_eq!(app.project.plumbing.equipment[0].z_m, -1.5);
        let check = run(&mut app, json!({"acao": "verificar"}));
        let data = check.structured.as_ref().unwrap();
        assert!(
            data["problemas"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["tipo"] == "lower_tank_without_pump")
        );
        // A pump with a catalogue point; a box refused on drinking water.
        let pump = run(
            &mut app,
            json!({"acao": "inserir_equipamento", "tipo": "bomba_recalque", "x": 2.0, "y": -1.0, "vazao_l_s": 0.5, "altura_manometrica_m": 15, "nome": "B1"}),
        );
        assert!(!pump.is_error, "{}", pump.text);
        let refused = run(
            &mut app,
            json!({"acao": "inserir_equipamento", "tipo": "caixa_inspecao", "x": 0, "y": 0, "sistema": "agua_fria"}),
        );
        assert!(refused.is_error);
        let check = run(&mut app, json!({"acao": "verificar"}));
        let data = check.structured.as_ref().unwrap();
        assert_eq!(data["bombas"].as_array().unwrap().len(), 1);
        assert_eq!(data["bombas"][0]["nome"], "B1");
        // Editing clears the catalogue head with null; removing undoes.
        let edited = run(
            &mut app,
            json!({"acao": "editar_equipamento", "id": cistern, "volume_l": 5000}),
        );
        assert!(!edited.is_error, "{}", edited.text);
        assert_eq!(app.project.plumbing.equipment[0].volume_l, Some(5000.0));
        let removed = run(
            &mut app,
            json!({"acao": "remover_equipamento", "id": cistern}),
        );
        assert!(!removed.is_error);
        assert_eq!(app.project.plumbing.equipment.len(), 1);
        assert!(
            run(
                &mut app,
                json!({"acao": "remover_equipamento", "id": cistern})
            )
            .is_error
        );
        assert!(run(&mut app, json!({"acao": "inexistente"})).is_error);
        let list = run(&mut app, json!({"acao": "listar_equipamentos"}));
        assert_eq!(
            list.structured.as_ref().unwrap()["equipamentos"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
