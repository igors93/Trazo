//! Unified 3D MEP and structural linear runs MCP tool (`trechos`, T-36).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{Change, element_id, from_model, number, required_number, round, text, to_model, xy};
use crate::{
    app::{FloorPlanApp, Selection},
    domain::{
        glue,
        runs::{Justify, Run, RunGeom, RunKind, RunType, default_run_types},
    },
    mcp::ToolOutput,
};

fn valid_coord(v: f64, label: &str) -> Result<f64, String> {
    if !v.is_finite() || v.abs() > 1_000_000.0 {
        return Err(format!("Coordenada ou elevação '{label}' inválida."));
    }
    Ok(v)
}

/// The run category from `categoria`, or from an IFC4 entity class
/// (`classe_ifc`, with the optional `tipo_predefinido_ifc`) for assistants
/// that speak IFC.
fn kind_from_args(args: &Value) -> Result<RunKind, String> {
    if let Some(raw) = text(args, "categoria") {
        return RunKind::from_key(&raw)
            .ok_or_else(|| format!("Categoria de trecho '{raw}' desconhecida."));
    }
    if let Some(class) = text(args, "classe_ifc") {
        let predefined = text(args, "tipo_predefinido_ifc");
        return RunKind::from_ifc(&class, predefined.as_deref(), None).ok_or_else(|| {
            format!(
                "Classe IFC '{class}' não corresponde a um trecho linear (use IfcBeam, IfcFooting, IfcPipeSegment, IfcDuctSegment, IfcCableCarrierSegment ou IfcCableSegment)."
            )
        });
    }
    Err("Informe 'categoria' (tubo, duto, eletroduto, eletrocalha, condutor, descida_spda, aterramento_spda, cabo_dados, viga ou sapata_corrida) ou 'classe_ifc'.".to_owned())
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_runs(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "tipos" => {
                let mut all = default_run_types();
                for custom in &self.project.run_types {
                    if let Some(slot) = all
                        .iter_mut()
                        .find(|t| t.kind == custom.kind && t.name.eq_ignore_ascii_case(&custom.name))
                    {
                        *slot = custom.clone();
                    } else {
                        all.push(custom.clone());
                    }
                }
                let list: Vec<Value> = all
                    .iter()
                    .map(|t| {
                        json!({
                            "nome": t.name,
                            "categoria": t.kind.key(),
                            "largura_m": round(t.width_m),
                            "altura_m": round(t.depth_m),
                            "redondo": t.round,
                            "material": t.material,
                        })
                    })
                    .collect();
                Ok(
                    ToolOutput::ok(format!("{} tipo(s) de trecho disponíveis.", list.len()))
                        .with_structured(json!({ "tipos": list })),
                )
            }
            "definir_tipo" => {
                let kind = kind_from_args(args)?;
                let name = text(args, "nome").ok_or("Informe 'nome' do tipo.")?;
                let width_m = required_number(args, "largura_m")?;
                let round_sec = args.get("redondo").and_then(Value::as_bool).unwrap_or(false);
                let depth_m = number(args, "altura_m")?.unwrap_or(width_m);
                if !width_m.is_finite()
                    || !depth_m.is_finite()
                    || !(0.004..=5.0).contains(&width_m)
                    || !(0.004..=5.0).contains(&depth_m)
                {
                    return Err("Dimensões da seção devem estar entre 0,004 m e 5,0 m.".to_owned());
                }
                let material = text(args, "material").unwrap_or_default();
                let ty = RunType {
                    name: name.clone(),
                    kind,
                    width_m,
                    depth_m: if round_sec { width_m } else { depth_m },
                    round: round_sec,
                    material,
                    profile: None,
                };
                self.apply_change(None, |project| {
                    project.run_types.retain(|t| {
                        !(t.kind == kind && t.name.eq_ignore_ascii_case(&ty.name))
                    });
                    project.run_types.push(ty);
                    Ok(Change::new(format!(
                        "Tipo '{name}' ({}) salvo.",
                        kind.label()
                    )))
                })
            }
            "listar" => {
                let filter_kind = text(args, "categoria")
                    .as_deref()
                    .and_then(RunKind::from_key);
                let base_z = self.project.active_floor_z_m();
                let rows: Vec<Value> = self
                    .project
                    .runs
                    .iter()
                    .filter(|r| filter_kind.is_none_or(|k| r.kind == k))
                    .map(|r| {
                        let ty = self.project.resolve_run_type(r);
                        let g = RunGeom::of(base_z, r, &ty);
                        let (ifc_class, ifc_type) = r.kind.ifc_mapping();
                        let guid = self.project.guids.elements.get(&r.id).copied();
                        let glued_wall = glue::wall_of(
                            &self.project.walls,
                            base_z,
                            base_z,
                            r,
                            &ty,
                        )
                        .map(|w| w.id);
                        json!({
                            "id": r.id,
                            "guid": guid.map(|id| id.to_string()),
                            "ifc_global_id": guid.map(|id| id.to_ifc_global_id()),
                            "categoria": r.kind.key(),
                            "tipo": r.type_name,
                            "sistema": r.system,
                            "inicio": xy(r.start),
                            "fim": xy(r.end),
                            "elevacao_inicio_m": round(r.offset_m),
                            "elevacao_fim_m": round(r.end_offset_m.unwrap_or(r.offset_m)),
                            "justificativa": r.justify.label(),
                            "juntar": r.join,
                            "vertical": g.vertical(),
                            "inclinacao_graus": round(g.slope_deg()),
                            "comprimento_m": round(g.length()),
                            "classe_ifc": ifc_class,
                            "tipo_ifc": ifc_type,
                            "parede_colada_id": glued_wall,
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!("{} trecho(s) no pavimento atual.", rows.len()))
                    .with_structured(json!({ "trechos": rows })))
            }
            "criar" => {
                let kind = kind_from_args(args)?;
                let x1 = valid_coord(required_number(args, "x1")?, "x1")?;
                let y1 = valid_coord(required_number(args, "y1")?, "y1")?;
                let x2 = valid_coord(required_number(args, "x2")?, "x2")?;
                let y2 = valid_coord(required_number(args, "y2")?, "y2")?;
                let z1 = valid_coord(
                    number(args, "elevacao_inicio")?.unwrap_or_else(|| {
                        if kind.may_stand() { 1.5 } else { 0.0 }
                    }),
                    "elevacao_inicio",
                )?;
                let z2 = number(args, "elevacao_fim")?
                    .map(|v| valid_coord(v, "elevacao_fim"))
                    .transpose()?;
                let justify = match text(args, "justificativa") {
                    Some(raw) => Justify::from_key(&raw)
                        .ok_or_else(|| format!("Justificativa '{raw}' inválida (topo, centro ou base)."))?,
                    None => kind.default_justify(),
                };
                let join = args.get("juntar").and_then(Value::as_bool).unwrap_or(true);
                let type_name = text(args, "tipo")
                    .unwrap_or_else(|| kind.default_type_name().to_owned());
                let system = text(args, "sistema").unwrap_or_default();
                let run = Run {
                    id: 0,
                    kind,
                    type_name,
                    start: to_model(x1, y1),
                    end: to_model(x2, y2),
                    offset_m: z1,
                    end_offset_m: z2,
                    justify,
                    join,
                    system,
                    layer_id: None,
                    params: BTreeMap::new(),
                };
                self.apply_change(None, |project| {
                    let id = project.add_run(run)?;
                    let (cls, pre) = kind.ifc_mapping();
                    Ok(Change::new(format!("{} #{id} criado ({cls} {pre}).", kind.label()))
                        .select(Selection::Run(id))
                        .data(json!({ "id": id, "classe_ifc": cls, "tipo_ifc": pre })))
                })
            }
            "alterar" => {
                let id = element_id(args, "id")?;
                if !self.project.runs.iter().any(|r| r.id == id) {
                    return Err(format!("Trecho {id} não encontrado."));
                }
                let x1 = number(args, "x1")?.map(|v| valid_coord(v, "x1")).transpose()?;
                let y1 = number(args, "y1")?.map(|v| valid_coord(v, "y1")).transpose()?;
                let x2 = number(args, "x2")?.map(|v| valid_coord(v, "x2")).transpose()?;
                let y2 = number(args, "y2")?.map(|v| valid_coord(v, "y2")).transpose()?;
                let z1 = number(args, "elevacao_inicio")?
                    .map(|v| valid_coord(v, "elevacao_inicio"))
                    .transpose()?;
                let z2 = number(args, "elevacao_fim")?
                    .map(|v| valid_coord(v, "elevacao_fim"))
                    .transpose()?;
                let justify = text(args, "justificativa")
                    .map(|raw| {
                        Justify::from_key(&raw)
                            .ok_or_else(|| format!("Justificativa '{raw}' inválida."))
                    })
                    .transpose()?;
                let join = args.get("juntar").and_then(Value::as_bool);
                let type_name = text(args, "tipo");
                let system = text(args, "sistema");
                self.apply_change(Some("Nenhuma alteração no trecho."), |project| {
                    let base_z = project.active_floor_z_m();
                    let mut updated = project
                        .runs
                        .iter()
                        .find(|r| r.id == id)
                        .cloned()
                        .ok_or("Trecho não encontrado.")?;
                    let cur_s = from_model(updated.start);
                    let cur_e = from_model(updated.end);
                    if x1.is_some() || y1.is_some() {
                        updated.start = to_model(x1.unwrap_or(cur_s.0), y1.unwrap_or(cur_s.1));
                    }
                    if x2.is_some() || y2.is_some() {
                        updated.end = to_model(x2.unwrap_or(cur_e.0), y2.unwrap_or(cur_e.1));
                    }
                    if let Some(z) = z1 {
                        updated.offset_m = z;
                    }
                    if let Some(z) = z2 {
                        updated.end_offset_m = Some(z);
                    }
                    if let Some(j) = justify {
                        updated.justify = j;
                    }
                    if let Some(j) = join {
                        updated.join = j;
                    }
                    if let Some(t) = type_name {
                        updated.type_name = t;
                    }
                    if let Some(sys) = system {
                        updated.system = sys;
                    }
                    let ty = project.resolve_run_type(&updated);
                    let g = RunGeom::of(base_z, &updated, &ty);
                    RunGeom::check(updated.kind.label(), updated.kind, &g)?;
                    if let Some(slot) = project.runs.iter_mut().find(|r| r.id == id) {
                        *slot = updated;
                    }
                    Ok(Change::new(format!("Trecho #{id} atualizado."))
                        .select(Selection::Run(id)))
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Trecho não encontrado."), |project| {
                    if project.delete_run(id) {
                        Ok(Change::new(format!("Trecho #{id} removido.")))
                    } else {
                        Err(format!("Trecho #{id} não encontrado."))
                    }
                })
            }
            "colagem" => {
                let base_z = self.project.active_floor_z_m();
                let links: Vec<Value> = self
                    .project
                    .runs
                    .iter()
                    .filter(|r| r.kind == RunKind::StripFooting)
                    .filter_map(|r| {
                        let ty = self.project.resolve_run_type(r);
                        let w = glue::wall_of(&self.project.walls, base_z, base_z, r, &ty)?;
                        Some(json!({ "sapata_id": r.id, "parede_id": w.id }))
                    })
                    .collect();
                Ok(ToolOutput::ok(format!(
                    "{} sapata(s) corrida(s) colada(s) geometricamente a paredes.",
                    links.len()
                ))
                .with_structured(json!({ "colagens": links })))
            }
            _ => Err("Ação desconhecida em 'trechos'. Use tipos, definir_tipo, listar, criar, alterar, remover ou colagem.".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::families::project::FaceHost;
    use eframe::egui;

    #[test]
    fn mcp_runs_and_family_connectors_work_end_to_end() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let created = app.run_mcp_tool(
            "trechos",
            &json!({
                "acao": "criar",
                "categoria": "tubo",
                "x1": 1.0, "y1": 1.0,
                "x2": 1.0, "y2": 1.0,
                "elevacao_inicio": 0.2,
                "elevacao_fim": 2.8,
                "sistema": "Água fria"
            }),
        );
        assert!(!created.is_error, "{}", created.text);
        let data = created.structured.unwrap();
        assert_eq!(data["classe_ifc"], "IFCPIPESEGMENT");

        let invalid_beam = app.run_mcp_tool(
            "trechos",
            &json!({
                "acao": "criar",
                "categoria": "viga",
                "x1": 1.0, "y1": 1.0,
                "x2": 1.0, "y2": 1.0,
                "elevacao_inicio": 0.0,
                "elevacao_fim": 2.8
            }),
        );
        assert!(invalid_beam.is_error);

        let light = app
            .project
            .place_family_on_face(
                "Luminária pendente",
                "",
                FaceHost::Ceiling,
                crate::domain::geometry::Point::new(2.0, 2.0),
                Vec::new(),
            )
            .unwrap();
        let conns = app.run_mcp_tool("familias", &json!({ "acao": "conectores", "id": light }));
        assert!(!conns.is_error, "{}", conns.text);
        let c0 = &conns.structured.unwrap()["conectores"][0];
        assert!(c0["mundo_m"].is_array());
        assert_eq!(c0["carga_va"], 18.0);
    }

    #[test]
    fn runs_can_be_created_from_an_ifc_class() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let tray = app.run_mcp_tool(
            "trechos",
            &json!({
                "acao": "criar",
                "classe_ifc": "IfcCableCarrierSegment",
                "tipo_predefinido_ifc": "CABLETRAYSEGMENT",
                "x1": 0.0, "y1": 0.0,
                "x2": 3.0, "y2": 0.0,
                "elevacao_inicio": 2.6
            }),
        );
        assert!(!tray.is_error, "{}", tray.text);
        let data = tray.structured.unwrap();
        assert_eq!(data["classe_ifc"], "IFCCABLECARRIERSEGMENT");
        assert_eq!(data["tipo_ifc"], ".CABLETRAYSEGMENT.");
        let id = data["id"].as_u64().unwrap();
        let run = app.project.runs.iter().find(|run| run.id == id).unwrap();
        assert_eq!(run.kind, RunKind::CableTray);

        // The class alone picks its first category; a wall is not a run.
        let pipe = app.run_mcp_tool(
            "trechos",
            &json!({
                "acao": "criar",
                "classe_ifc": "IfcPipeSegment",
                "x1": 0.0, "y1": 1.0,
                "x2": 3.0, "y2": 1.0,
                "elevacao_inicio": 0.3
            }),
        );
        assert!(!pipe.is_error, "{}", pipe.text);
        let wall = app.run_mcp_tool(
            "trechos",
            &json!({
                "acao": "criar",
                "classe_ifc": "IfcWall",
                "x1": 0.0, "y1": 2.0,
                "x2": 3.0, "y2": 2.0
            }),
        );
        assert!(
            wall.is_error && wall.text.contains("IfcWall"),
            "{}",
            wall.text
        );
    }
}
