//! Shafts (`shaft`), room separation lines (`separador_ambientes`), shape
//! editing (`forma_piso`) and automatic finishes (`acabamentos_automaticos`),
//! T-25.

use serde_json::{Value, json};

use super::shapes::points_of;
use super::{Change, element_id, flag, number, round, text, to_model, xy};
use crate::{
    app::FloorPlanApp,
    domain::{
        geometry::Point,
        shafts::Shaft,
        shape_editing::{BreakLine, ShapeEdit, SpotPoint},
    },
    mcp::ToolOutput,
};

fn xy_of(value: &Value, what: &str) -> Result<Point, String> {
    let x = value.get("x").and_then(Value::as_f64);
    let y = value.get("y").and_then(Value::as_f64);
    match (x, y) {
        (Some(x), Some(y)) => Ok(to_model(x, y)),
        _ => Err(format!("Informe '{what}' como {{x, y}}.")),
    }
}

fn spot_points(value: Option<&Value>) -> Result<Vec<SpotPoint>, String> {
    let Some(list) = value.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    list.iter()
        .map(|item| {
            Ok(SpotPoint {
                at: xy_of(item, "pontos_cota")?,
                offset_m: item
                    .get("cota")
                    .and_then(Value::as_f64)
                    .ok_or("Cada ponto de cota precisa de 'cota' em m.")?,
            })
        })
        .collect()
}

fn break_lines(value: Option<&Value>) -> Result<Vec<BreakLine>, String> {
    let Some(list) = value.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    list.iter()
        .map(|item| {
            let end = |key: &str| {
                item.get(key)
                    .ok_or(format!("Cada linha precisa de '{key}'."))
            };
            let cota = |key: &str| {
                item.get(key)
                    .and_then(Value::as_f64)
                    .ok_or(format!("Cada linha precisa de '{key}' em m."))
            };
            Ok(BreakLine {
                a: xy_of(end("de")?, "de")?,
                b: xy_of(end("ate")?, "ate")?,
                offset_a_m: cota("cota_de")?,
                offset_b_m: cota("cota_ate")?,
            })
        })
        .collect()
}

impl FloorPlanApp {
    fn floor_by_name_or_id(&self, args: &Value, key: &str) -> Result<Option<u64>, String> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(n)) => {
                let id = n.as_u64().ok_or("Id de pavimento inválido.")?;
                self.project
                    .floors
                    .levels
                    .iter()
                    .any(|l| l.id == id)
                    .then_some(Some(id))
                    .ok_or_else(|| "Pavimento não encontrado.".to_owned())
            }
            Some(Value::String(name)) => self
                .project
                .floors
                .levels
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(name.trim()))
                .map(|l| Some(l.id))
                .ok_or_else(|| format!("Pavimento '{name}' não encontrado.")),
            Some(_) => Err(format!("'{key}' é o id ou o nome do pavimento.")),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_shaft(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        match action.as_str() {
            "criar" => {
                let outline = points_of(args.get("pontos").ok_or("Informe 'pontos' do shaft.")?)?;
                let shaft = Shaft {
                    id: 0,
                    name: text(args, "nome").unwrap_or_else(|| "Shaft".to_owned()),
                    outline,
                    from_floor: self.floor_by_name_or_id(args, "de_pavimento")?,
                    to_floor: self.floor_by_name_or_id(args, "ate_pavimento")?,
                };
                self.apply_change(None, |project| {
                    let id = project.add_shaft(shaft)?;
                    let cuts = project.shaft_cuts(id)?;
                    let list: Vec<Value> = cuts
                        .iter()
                        .map(|c| json!({ "pavimento": c.floor, "elemento": c.element, "area_m2": round(c.area_m2) }))
                        .collect();
                    Ok(Change::new(format!(
                        "Shaft {id} criado: recorta {} elemento(s) nos pavimentos do seu alcance.",
                        cuts.len()
                    ))
                    .data(json!({ "id": id, "recortes": list })))
                })
            }
            "info" => {
                let list: Vec<Value> = self
                    .project
                    .shafts
                    .iter()
                    .map(|s| {
                        let cuts = self.project.shaft_cuts(s.id).unwrap_or_default();
                        json!({
                            "id": s.id,
                            "nome": s.name,
                            "pontos": s.outline.iter().map(|p| xy(*p)).collect::<Vec<_>>(),
                            "area_m2": round(crate::domain::geometry::polygon_area(&s.outline)),
                            "recortes": cuts.iter().map(|c| json!({ "pavimento": c.floor, "elemento": c.element, "area_m2": round(c.area_m2) })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!("{} shaft(s).", list.len()))
                    .with_structured(json!({ "shafts": list })))
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Shaft não encontrado."), |project| {
                    project.shafts.retain(|s| s.id != id);
                    Ok(Change::new(format!("Shaft {id} removido.")))
                })
            }
            _ => Err("Informe 'acao': criar, info ou remover.".to_owned()),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_room_separator(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "dividir".to_owned())
            .to_lowercase();
        match action.as_str() {
            "dividir" => {
                let room = element_id(args, "comodo")?;
                let a = xy_of(args.get("de").ok_or("Informe 'de' {x, y}.")?, "de")?;
                let b = xy_of(args.get("ate").ok_or("Informe 'ate' {x, y}.")?, "ate")?;
                let name = text(args, "nome");
                self.apply_change(None, |project| {
                    let (new_room, separator) = project.split_room(room, a, b, name)?;
                    let area = |id: u64| {
                        project
                            .rooms
                            .iter()
                            .find(|r| r.id == id)
                            .and_then(|r| project.room_usable_area(r))
                            .unwrap_or(0.0)
                    };
                    Ok(Change::new(format!(
                        "Ambiente dividido pela linha {separator}: {:.2} m² e {:.2} m², cada um com área e acabamentos próprios.",
                        area(room),
                        area(new_room)
                    ))
                    .data(json!({ "comodo": room, "novo_comodo": new_room, "separador": separator })))
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    project.remove_room_separator(id)?;
                    Ok(Change::new(
                        "Linha separadora removida: os ambientes voltaram a ser um.",
                    ))
                })
            }
            "delimita" => {
                let wall = element_id(args, "parede")?;
                let bounding = args.get("valor").and_then(Value::as_bool).unwrap_or(true);
                self.apply_change(Some("A parede já era assim."), |project| {
                    project.set_wall_room_bounding(wall, bounding)?;
                    Ok(Change::new(if bounding {
                        "A parede volta a delimitar ambientes."
                    } else {
                        "A parede deixa de delimitar ambientes na detecção automática."
                    }))
                })
            }
            "congelar" => {
                let room = element_id(args, "comodo")?;
                let frozen = args.get("valor").and_then(Value::as_bool).unwrap_or(true);
                self.apply_change(Some("O cômodo já estava assim."), |project| {
                    project.freeze_room(room, frozen)?;
                    Ok(Change::new(if frozen {
                        "Cômodo congelado: o contorno fica como está."
                    } else {
                        "Cômodo descongelado: o contorno volta a seguir as paredes."
                    }))
                })
            }
            "info" => {
                let list: Vec<Value> = self
                    .project
                    .room_separators
                    .iter()
                    .map(|s| {
                        let rooms: Vec<u64> = self
                            .project
                            .rooms
                            .iter()
                            .filter(|r| r.wall_ids.contains(&s.id))
                            .map(|r| r.id)
                            .collect();
                        json!({ "id": s.id, "de": xy(s.start), "ate": xy(s.end), "comprimento_m": round(s.length()), "comodos": rooms })
                    })
                    .collect();
                Ok(
                    ToolOutput::ok(format!("{} linha(s) separadora(s).", list.len()))
                        .with_structured(json!({ "separadores": list })),
                )
            }
            _ => Err("Informe 'acao': dividir, remover, delimita, congelar ou info.".to_owned()),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_shape_edit(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        let summary = |project: &crate::domain::model::Project,
                       id: u64|
         -> Result<(String, Value), String> {
            let surface = project.solve_shape_edit(id)?;
            let message = format!(
                "Forma {id}: {} plano(s), {:.2} m², cotas de {:+.1} a {:+.1} cm{}{}",
                surface.triangles.len(),
                surface.area_m2,
                surface.lowest_m * 100.0,
                surface.highest_m * 100.0,
                surface
                    .layer_m3
                    .map(|v| format!(", camada variável de {v:.3} m³"))
                    .unwrap_or_default(),
                if surface.problems.is_empty() {
                    ".".to_owned()
                } else {
                    format!(". Problemas: {}", surface.problems.join(" "))
                }
            );
            let data = json!({
                "id": id,
                "planos": surface.triangles.len(),
                "area_m2": round(surface.area_m2),
                "cota_minima_cm": round(surface.lowest_m * 100.0),
                "cota_maxima_cm": round(surface.highest_m * 100.0),
                "camada_m3": surface.layer_m3.map(round),
                "camada_minima_cm": surface.thinnest_m.map(|t| round(t * 100.0)),
                "declividades": surface.slopes.iter().map(|s| json!({ "ponto": xy(s.at), "pct": round(s.percent) })).collect::<Vec<_>>(),
                "problemas": surface.problems,
            });
            Ok((message, data))
        };
        match action.as_str() {
            "criar" => {
                let room_id = args.get("comodo").and_then(Value::as_u64);
                let outline = match (room_id, args.get("pontos")) {
                    (None, Some(list)) => points_of(list)?,
                    (None, None) => {
                        return Err("Informe o 'comodo' ou os 'pontos' do contorno.".to_owned());
                    }
                    (Some(_), _) => Vec::new(),
                };
                let edit = ShapeEdit {
                    id: 0,
                    name: text(args, "nome").unwrap_or_default(),
                    outline,
                    room_id,
                    points: spot_points(args.get("pontos_cota"))?,
                    lines: break_lines(args.get("linhas"))?,
                    variable_layer_m: number(args, "camada_variavel")?,
                };
                self.apply_change(None, |project| {
                    let id = project.add_shape_edit(edit)?;
                    let (message, data) = summary(project, id)?;
                    Ok(Change::new(message).data(data))
                })
            }
            "editar" => {
                let id = element_id(args, "id")?;
                let points = spot_points(args.get("pontos_cota"))?;
                let lines = break_lines(args.get("linhas"))?;
                let replace = flag(args, "substituir");
                let layer = number(args, "camada_variavel")?;
                let no_layer = flag(args, "sem_camada");
                self.apply_change(Some("A forma já era essa."), |project| {
                    project.edit_shape_edit(id, |edit| {
                        if replace {
                            edit.points.clear();
                            edit.lines.clear();
                        }
                        edit.points.extend(points);
                        edit.lines.extend(lines);
                        if let Some(t) = layer {
                            edit.variable_layer_m = Some(t);
                        }
                        if no_layer {
                            edit.variable_layer_m = None;
                        }
                    })?;
                    let (message, data) = summary(project, id)?;
                    Ok(Change::new(message).data(data))
                })
            }
            "info" => {
                let id = element_id(args, "id")?;
                let (message, mut data) = summary(&self.project, id)?;
                if let Some(p) = args.get("ponto") {
                    let at = xy_of(p, "ponto")?;
                    let surface = self.project.solve_shape_edit(id)?;
                    data["cota_no_ponto_cm"] =
                        json!(surface.offset_at(at).map(|z| round(z * 100.0)));
                }
                Ok(ToolOutput::ok(message).with_structured(data))
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(Some("Edição de forma não encontrada."), |project| {
                    project.shape_edits.retain(|e| e.id != id);
                    Ok(Change::new(format!("Edição de forma {id} removida.")))
                })
            }
            _ => Err("Informe 'acao': criar, editar, info ou remover.".to_owned()),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_auto_finishes(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "aplicar" => {
                let overwrite = flag(args, "sobrescrever");
                self.apply_change(Some("Nenhum cômodo sem acabamento tem nome que indique o tipo."), |project| {
                    let changed = project.auto_room_finishes(overwrite);
                    Ok(Change::new(format!(
                        "Acabamentos aplicados a {changed} cômodo(s) pelo tipo indicado no nome (banheiro, cozinha, quarto, sala, varanda...)."
                    )))
                })
            }
            "listar" => {
                let surfaces = self.project.finish_surfaces();
                let list: Vec<Value> = surfaces
                    .iter()
                    .map(|s| json!({ "comodo": s.room_id, "nome": s.room, "piso": s.floor, "forro": s.ceiling, "area_m2": round(s.area_m2) }))
                    .collect();
                let total: f64 = surfaces.iter().map(|s| s.area_m2).sum();
                Ok(ToolOutput::ok(format!(
                    "{} piso(s) e forro(s) gerados dos acabamentos, {total:.2} m² (descontados os shafts).",
                    surfaces.len()
                ))
                .with_structured(json!({ "superficies": list, "total_m2": round(total) })))
            }
            _ => Err("Informe 'acao': aplicar ou listar.".to_owned()),
        }
    }
}
