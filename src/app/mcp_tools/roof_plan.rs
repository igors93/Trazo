//! Free-form roofs (`cobertura_livre`) and slab falls to drains
//! (`caimentos`), T-24.

use serde_json::{Value, json};

use super::shapes::points_of;
use super::{
    Change, element_id, flag, from_model, number, optional_count, round, text, to_model, xy,
};
use crate::{
    app::FloorPlanApp,
    domain::{
        falls::SlabFalls,
        geometry::Point,
        roof::{RoofLineKind, SkeletonRoof, TileKind, skeleton::RoofExtrusion},
    },
    mcp::ToolOutput,
};

fn rings_of(value: Option<&Value>) -> Result<Vec<Vec<Point>>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(list)) => list.iter().map(points_of).collect(),
        Some(_) => Err("Informe uma lista de polígonos (cada um uma lista de pontos).".to_owned()),
    }
}

fn point_arg(args: &Value) -> Result<Point, String> {
    let x = number(args, "x")?.ok_or("Informe 'x'.")?;
    let y = number(args, "y")?.ok_or("Informe 'y'.")?;
    Ok(to_model(x, y))
}

impl FloorPlanApp {
    /// The outline from `pontos` or from the room `comodo`.
    fn outline_arg(&self, args: &Value) -> Result<Vec<Point>, String> {
        if let Some(list) = args.get("pontos") {
            return points_of(list);
        }
        let id = element_id(args, "comodo")
            .map_err(|_| "Informe 'pontos' do contorno ou o id do 'comodo'.".to_owned())?;
        let room = self
            .project
            .rooms
            .iter()
            .find(|r| r.id == id)
            .ok_or("Cômodo não encontrado.")?;
        self.project
            .room_polygon(room)
            .ok_or_else(|| "O cômodo não tem contorno fechado.".to_owned())
    }

    fn roof_summary(roof: &SkeletonRoof) -> Result<(String, Value), String> {
        let plan = roof.solve()?;
        let min_tile = roof.tile.min_slope_percent();
        let mut warnings = Vec::new();
        let faces: Vec<Value> = plan
            .faces
            .iter()
            .map(|f| {
                if !f.gable && f.pitch_percent + 1e-9 < min_tile {
                    warnings.push(format!(
                        "A água da aresta {} tem {:.0} %, abaixo dos {:.0} % que a telha {} pede.",
                        f.edge,
                        f.pitch_percent,
                        min_tile,
                        roof.tile.label()
                    ));
                }
                json!({
                    "aresta": f.edge,
                    "oitao": f.gable,
                    "inclinacao_pct": round(f.pitch_percent),
                    "area_m2": round(f.area_m2),
                    "projecao_m2": round(f.plan_m2),
                    "maior_caimento_m": round(f.run_m),
                    "beiral_m": round(f.eave_length_m),
                })
            })
            .collect();
        let lines: Vec<Value> = plan
            .lines
            .iter()
            .map(|l| {
                json!({
                    "tipo": l.kind.label(),
                    "de": xy(l.a), "ate": xy(l.b),
                    "altura_de_m": round(l.za), "altura_ate_m": round(l.zb),
                    "comprimento_m": round(l.length()),
                })
            })
            .collect();
        let count = |kind| plan.lines.iter().filter(|l| l.kind == kind).count();
        let message = format!(
            "Telhado {}: {} água(s), {:.2} m² de telhado ({:.2} m² em projeção), cumeeira a {:.2} m; {} espigão(ões) {:.2} m, {} rincão(ões) {:.2} m, cumeeiras {:.2} m, beirais {:.2} m.{}",
            roof.id,
            plan.faces.iter().filter(|f| !f.gable).count(),
            plan.roof_m2,
            plan.plan_m2,
            plan.ridge_height_m,
            count(RoofLineKind::Hip),
            plan.hips_m,
            count(RoofLineKind::Valley),
            plan.valleys_m,
            plan.ridges_m,
            plan.eaves_m,
            if warnings.is_empty() {
                String::new()
            } else {
                format!(" Atenção: {}", warnings.join(" "))
            }
        );
        let data = json!({
            "id": roof.id,
            "aguas": faces,
            "linhas": lines,
            "area_telhado_m2": round(plan.roof_m2),
            "area_projecao_m2": round(plan.plan_m2),
            "altura_cumeeira_m": round(plan.ridge_height_m),
            "espigoes_m": round(plan.hips_m),
            "rincoes_m": round(plan.valleys_m),
            "cumeeiras_m": round(plan.ridges_m),
            "empenas_m": round(plan.rakes_m),
            "beirais_m": round(plan.eaves_m),
            "oitoes_m2": round(plan.gable_wall_m2),
            "calhas_m": round(plan.valleys_m),
            "condutores": roof.downpipes.iter().map(|p| xy(*p)).collect::<Vec<_>>(),
            "avisos": warnings,
        });
        Ok((message, data))
    }

    pub(in crate::app::mcp_tools) fn tool_free_roof(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        match action.as_str() {
            "criar" => {
                let mut roof = SkeletonRoof::new(self.outline_arg(args)?);
                roof.courtyards = rings_of(args.get("patios"))?;
                if let Some(pitch) = number(args, "inclinacao")? {
                    roof.pitch_percent = pitch;
                }
                if let Some(overhang) = number(args, "beiral")? {
                    roof.overhang_m = overhang;
                }
                if let Some(eave) = number(args, "altura_beiral")? {
                    roof.eave_m = eave;
                }
                if let Some(tile) = text(args, "telha") {
                    roof.tile = TileKind::parse(&tile).ok_or("Telha desconhecida.")?;
                }
                if let Some(list) = args.get("oitoes").and_then(Value::as_array) {
                    roof.gables = list.iter().filter_map(Value::as_u64).map(|e| e as usize).collect();
                }
                self.apply_change(None, |project| {
                    project.add_skeleton_roof(roof)?;
                    let added = project.skeleton_roofs.last().cloned().ok_or("Telhado não criado.")?;
                    let (message, data) = Self::roof_summary(&added)?;
                    Ok(Change::new(message).data(data))
                })
            }
            "info" => {
                let id = element_id(args, "id")?;
                let roof = self
                    .project
                    .skeleton_roofs
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or("Telhado livre não encontrado.")?;
                let (message, data) = Self::roof_summary(roof)?;
                Ok(ToolOutput::ok(message).with_structured(data))
            }
            "aresta" => {
                let id = element_id(args, "id")?;
                let edge = optional_count(args, "indice")?.ok_or("Informe 'indice' da aresta.")? as usize;
                let pitch = number(args, "inclinacao")?;
                let gable = flag(args, "oitao");
                let reset = flag(args, "padrao");
                self.apply_change(Some("A aresta já era assim."), |project| {
                    project.edit_skeleton_roof(id, |roof| {
                        roof.edge_pitch.retain(|(e, _)| *e != edge);
                        roof.gables.retain(|e| *e != edge);
                        if gable {
                            roof.gables.push(edge);
                        } else if let (Some(p), false) = (pitch, reset) {
                            roof.edge_pitch.push((edge, p));
                        }
                    })?;
                    Ok(Change::new(format!("Aresta {edge} do telhado {id} atualizada.")))
                })
            }
            "patio" => {
                let id = element_id(args, "id")?;
                let ring = points_of(args.get("pontos").ok_or("Informe 'pontos' do pátio.")?)?;
                self.apply_change(None, |project| {
                    project.edit_skeleton_roof(id, |roof| roof.courtyards.push(ring))?;
                    Ok(Change::new("Pátio aberto no telhado: as águas descem para ele também."))
                })
            }
            "extrusao" => {
                let id = element_id(args, "id")?;
                let extrusion = if flag(args, "remover") {
                    None
                } else {
                    let axis = number(args, "eixo_graus")?.unwrap_or(0.0);
                    let profile = args
                        .get("perfil")
                        .and_then(Value::as_array)
                        .ok_or("Informe 'perfil': [[distância, altura], ...].")?
                        .iter()
                        .map(|pair| {
                            let pair = pair.as_array().filter(|p| p.len() == 2).ok_or("Cada ponto do perfil é [distância, altura].")?;
                            let d = pair[0].as_f64().ok_or("Distância inválida.")?;
                            let z = pair[1].as_f64().ok_or("Altura inválida.")?;
                            Ok((d, z))
                        })
                        .collect::<Result<Vec<_>, &str>>()?;
                    Some(RoofExtrusion { axis_deg: -axis, profile })
                };
                self.apply_change(Some("O telhado já era assim."), |project| {
                    project.edit_skeleton_roof(id, |roof| roof.extrusion = extrusion)?;
                    Ok(Change::new("Forma do telhado atualizada."))
                })
            }
            "condutor" => {
                let id = element_id(args, "id")?;
                let remove = optional_count(args, "remover_indice")?;
                let point = if remove.is_none() { Some(point_arg(args)?) } else { None };
                self.apply_change(Some("Nada mudou."), |project| {
                    project.edit_skeleton_roof(id, |roof| match (remove, point) {
                        (Some(index), _) if (index as usize) < roof.downpipes.len() => {
                            roof.downpipes.remove(index as usize);
                        }
                        (_, Some(p)) => roof.downpipes.push(p),
                        _ => {}
                    })?;
                    Ok(Change::new("Condutores do telhado atualizados."))
                })
            }
            "altura" => {
                let id = element_id(args, "id")?;
                let p = point_arg(args)?;
                let roof = self
                    .project
                    .skeleton_roofs
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or("Telhado livre não encontrado.")?;
                let plan = roof.solve()?;
                let height = roof.height_at(&plan, p).ok_or("O ponto não está sob o telhado.")?;
                Ok(ToolOutput::ok(format!("Altura do telhado nesse ponto: {height:.2} m.")).with_structured(json!({ "altura_m": round(height) })))
            }
            "madeiramento" => {
                let id = element_id(args, "id")?;
                let roof = self
                    .project
                    .skeleton_roofs
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or("Telhado livre não encontrado.")?;
                let plan = roof.solve()?;
                let equivalent = roof.sizing_roof(&plan)?;
                let result = self.project.analyse_roof(&equivalent);
                let elements: Vec<Value> = result
                    .elements
                    .iter()
                    .map(|e| {
                        json!({
                            "peca": e.element.label(),
                            "secao_cm": [e.section_cm.0, e.section_cm.1],
                            "ok": e.ok,
                            "vao_m": round(e.span_m),
                            "espacamento_m": round(e.spacing_m),
                            "flexao": round(e.bending_ratio),
                            "flecha": round(e.deflection_ratio),
                        })
                    })
                    .collect();
                let failing = result.elements.iter().filter(|e| !e.ok).count();
                Ok(ToolOutput::ok(format!(
                    "Madeiramento (NBR 7190) dimensionado pela água de maior caimento ({:.2} m a {:.0} %): {} peça(s){}. Some ainda {:.2} m de espigões, {:.2} m de rincões e {:.2} m de cumeeira com a seção das terças.",
                    equivalent.run_m(),
                    equivalent.slope() * 100.0,
                    result.elements.len(),
                    if failing > 0 { format!(", {failing} sem seção que passe") } else { String::new() },
                    plan.hips_m,
                    plan.valleys_m,
                    plan.ridges_m
                ))
                .with_structured(json!({
                    "pecas": elements,
                    "espigoes_m": round(plan.hips_m),
                    "rincoes_m": round(plan.valleys_m),
                    "cumeeiras_m": round(plan.ridges_m),
                    "madeira_m3": round(result.timber_m3),
                })))
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Telhado livre não encontrado."), |project| {
                    project.skeleton_roofs.retain(|r| r.id != id);
                    Ok(Change::new(format!("Telhado {id} removido.")))
                })
            }
            _ => Err("Informe 'acao': criar, info, aresta, patio, extrusao, condutor, altura, madeiramento ou remover.".to_owned()),
        }
    }

    fn falls_summary(falls: &SlabFalls) -> Result<(String, Value), String> {
        let plan = falls.solve()?;
        let drains: Vec<Value> = plan
            .drains
            .iter()
            .zip(&plan.catchment_m2)
            .map(|((p, depth), area)| {
                json!({ "ponto": xy(*p), "rebaixo_cm": round(depth * 100.0), "area_m2": round(*area) })
            })
            .collect();
        let message = format!(
            "Laje {}: {} ralo(s), {} plano(s) de caimento, caimento mínimo {:.2} %, contrapiso até {:.1} cm, {:.2} m³ de argamassa.{}",
            falls.id,
            plan.drains.len(),
            plan.planes.len(),
            plan.min_fall_percent,
            plan.max_screed_m * 100.0,
            plan.mortar_m3,
            if plan.problems.is_empty() {
                String::new()
            } else {
                format!(" Problemas: {}", plan.problems.join(" "))
            }
        );
        let data = json!({
            "id": falls.id,
            "ralos": drains,
            "planos": plan.planes.len(),
            "cumeeiras": plan.ridges.iter().map(|(a, b)| json!([xy(*a), xy(*b)])).collect::<Vec<_>>(),
            "area_m2": round(plan.area_m2),
            "caimento_minimo_pct": round(plan.min_fall_percent),
            "contrapiso_maximo_cm": round(plan.max_screed_m * 100.0),
            "argamassa_m3": round(plan.mortar_m3),
            "problemas": plan.problems,
        });
        Ok((message, data))
    }

    pub(in crate::app::mcp_tools) fn tool_falls(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        match action.as_str() {
            "criar" => {
                let outline = self.outline_arg(args)?;
                let drains = points_of(
                    args.get("ralos")
                        .ok_or("Informe 'ralos': lista de pontos.")?,
                )?;
                let mut falls = SlabFalls::new(outline, drains);
                falls.openings = rings_of(args.get("aberturas"))?;
                if let Some(fall) = number(args, "caimento")? {
                    falls.fall_percent = fall;
                }
                if let Some(screed) = number(args, "contrapiso_min")? {
                    falls.min_screed_m = screed;
                }
                if let Some(name) = text(args, "nome") {
                    falls.name = name;
                }
                if let Some(list) = args.get("cumeeiras").and_then(Value::as_array) {
                    for pair in list {
                        let points = points_of(pair)?;
                        if points.len() != 2 {
                            return Err("Cada cumeeira é um par de pontos.".to_owned());
                        }
                        falls.ridges.push((points[0], points[1]));
                    }
                }
                self.apply_change(None, |project| {
                    project.add_slab_falls(falls)?;
                    let added = project
                        .slab_falls
                        .last()
                        .cloned()
                        .ok_or("Laje não criada.")?;
                    let (message, data) = Self::falls_summary(&added.with_shafts(project))?;
                    Ok(Change::new(message).data(data))
                })
            }
            "info" => {
                let id = element_id(args, "id")?;
                let falls = self
                    .project
                    .slab_falls
                    .iter()
                    .find(|f| f.id == id)
                    .ok_or("Laje com caimentos não encontrada.")?;
                let (message, mut data) = Self::falls_summary(&falls.with_shafts(&self.project))?;
                if flag(args, "planos") {
                    let plan = falls.with_shafts(&self.project).solve()?;
                    data["lista_planos"] = plan
                        .planes
                        .iter()
                        .map(|p| {
                            json!({
                                "cantos": p.corners.iter().map(|(q, z)| {
                                    let (x, y) = from_model(*q);
                                    json!({ "x": round(x), "y": round(y), "cota_cm": round(z * 100.0) })
                                }).collect::<Vec<_>>(),
                                "caimento_pct": round(p.fall_percent),
                            })
                        })
                        .collect();
                }
                Ok(ToolOutput::ok(message).with_structured(data))
            }
            "ralo" => {
                let id = element_id(args, "id")?;
                let remove = optional_count(args, "remover_indice")?;
                let point = if remove.is_none() {
                    Some(point_arg(args)?)
                } else {
                    None
                };
                self.apply_change(Some("Nada mudou."), |project| {
                    project.edit_slab_falls(id, |falls| match (remove, point) {
                        (Some(index), _) if (index as usize) < falls.drains.len() => {
                            falls.drains.remove(index as usize);
                        }
                        (_, Some(p)) => falls.drains.push(p),
                        _ => {}
                    })?;
                    let falls = project
                        .slab_falls
                        .iter()
                        .find(|f| f.id == id)
                        .cloned()
                        .ok_or("Laje não encontrada.")?;
                    let (message, data) = Self::falls_summary(&falls.with_shafts(project))?;
                    Ok(Change::new(message).data(data))
                })
            }
            "abertura" => {
                let id = element_id(args, "id")?;
                let ring = points_of(args.get("pontos").ok_or("Informe 'pontos' da abertura.")?)?;
                self.apply_change(None, |project| {
                    project.edit_slab_falls(id, |falls| falls.openings.push(ring))?;
                    let falls = project
                        .slab_falls
                        .iter()
                        .find(|f| f.id == id)
                        .cloned()
                        .ok_or("Laje não encontrada.")?;
                    let (message, data) = Self::falls_summary(&falls.with_shafts(project))?;
                    Ok(Change::new(message).data(data))
                })
            }
            "caimento" => {
                let id = element_id(args, "id")?;
                let fall = number(args, "caimento")?.ok_or("Informe 'caimento' em %.")?;
                self.apply_change(Some("O caimento já era esse."), |project| {
                    project.edit_slab_falls(id, |falls| falls.fall_percent = fall)?;
                    let falls = project
                        .slab_falls
                        .iter()
                        .find(|f| f.id == id)
                        .cloned()
                        .ok_or("Laje não encontrada.")?;
                    let (message, data) = Self::falls_summary(&falls.with_shafts(project))?;
                    Ok(Change::new(message).data(data))
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Laje com caimentos não encontrada."), |project| {
                    project.slab_falls.retain(|f| f.id != id);
                    Ok(Change::new(format!("Caimentos da laje {id} removidos.")))
                })
            }
            _ => {
                Err("Informe 'acao': criar, info, ralo, abertura, caimento ou remover.".to_owned())
            }
        }
    }
}
