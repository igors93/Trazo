//! Advanced walls (`forma_parede`, T-22).

use serde_json::{Value, json};

use super::{Change, element_id, flag, number, round, text};
use crate::{
    app::FloorPlanApp,
    domain::wall_shapes::{MAX_SLANT_DEG, WallProfile},
    mcp::ToolOutput,
};

fn points_arg(value: &Value) -> Result<Vec<[f64; 2]>, String> {
    value
        .as_array()
        .ok_or("Pontos como [[x, y], ...].")?
        .iter()
        .map(|point| {
            let pair = point
                .as_array()
                .filter(|p| p.len() == 2)
                .ok_or("Cada ponto é [ao_longo, altura].")?;
            Ok([
                pair[0].as_f64().ok_or("Número inválido.")?,
                pair[1].as_f64().ok_or("Número inválido.")?,
            ])
        })
        .collect()
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_wall_shapes(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        match action.as_str() {
            "info" => {
                let id = element_id(args, "id")?;
                let wall = self
                    .project
                    .walls
                    .iter()
                    .find(|w| w.id == id)
                    .ok_or("Parede não encontrada.")?;
                let storey = self.project.wall_height;
                Ok(ToolOutput::ok(format!("Parede {id}.")).with_structured(json!({
                    "curva": wall.is_arc(),
                    "flecha_m": round(wall.shape.sagitta_m),
                    "raio_m": wall.arc().map(|arc| round(arc.radius)),
                    "comprimento_m": round(wall.true_length()),
                    "inclinacao_graus": round(wall.shape.slant_deg),
                    "perfil": wall.shape.profile.as_ref().map(|p| json!({
                        "pontos": p.outline, "furos": p.holes, "topo_m": round(p.top()), "area_m2": round(p.area()),
                    })),
                    "area_face_m2": round(wall.face_area(storey)),
                    "nao_unir": { "inicio": wall.join_disallowed(true), "fim": wall.join_disallowed(false) },
                })))
            }
            "arco" => {
                let id = element_id(args, "id")?;
                let sagitta = number(args, "flecha")?.ok_or(
                    "Informe 'flecha' em metros (0 deixa reta; negativa curva para o outro lado).",
                )?;
                self.apply_change(Some("A parede já estava assim."), |project| {
                    project.set_wall_arc(id, sagitta)?;
                    Ok(Change::new(format!(
                        "Parede {id} em arco (flecha {sagitta:.2} m)."
                    )))
                })
            }
            "inclinar" => {
                let id = element_id(args, "id")?;
                let degrees = number(args, "graus")?.ok_or(format!(
                    "Informe 'graus' (-{MAX_SLANT_DEG:.0} a {MAX_SLANT_DEG:.0})."
                ))?;
                self.apply_change(Some("A parede já estava assim."), |project| {
                    project.set_wall_slant(id, degrees)?;
                    Ok(Change::new(format!("Parede {id} inclinada {degrees:.1}°.")))
                })
            }
            "perfil" => {
                let id = element_id(args, "id")?;
                let profile = if flag(args, "limpar") {
                    None
                } else {
                    let outline = points_arg(
                        args.get("pontos")
                            .ok_or("Informe 'pontos' do contorno em elevação.")?,
                    )?;
                    let holes = match args.get("furos").and_then(Value::as_array) {
                        Some(list) => list.iter().map(points_arg).collect::<Result<Vec<_>, _>>()?,
                        None => Vec::new(),
                    };
                    Some(WallProfile { outline, holes })
                };
                self.apply_change(Some("O perfil já era esse."), |project| {
                    project.set_wall_profile(id, profile)?;
                    Ok(Change::new(format!("Perfil da parede {id} atualizado; quantitativos e cortes seguem o contorno.")))
                })
            }
            "unir" => {
                let id = element_id(args, "id")?;
                let start = !matches!(text(args, "ponta").as_deref(), Some("fim"));
                let allowed = args
                    .get("permitir")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.apply_change(Some("A ponta já estava assim."), |project| {
                    project.set_wall_join(id, start, allowed)?;
                    Ok(Change::new(format!(
                        "Ponta {} da parede {id}: {}.",
                        if start { "inicial" } else { "final" },
                        if allowed {
                            "volta a se unir"
                        } else {
                            "não se une às outras"
                        }
                    )))
                })
            }
            "canto" => {
                let a = element_id(args, "parede_a")?;
                let b = element_id(args, "parede_b")?;
                let layers = self.project.layered_corner(a, b)?;
                let list: Vec<Value> = layers
                    .iter()
                    .map(|layer| json!({
                        "camada": layer.name, "estrutural": layer.structural,
                        "junta": if layer.butt { "topo" } else { "meia-esquadria" },
                        "contornos": layer.outlines.iter().map(|o| o.iter().map(|p| super::xy(*p)).collect::<Vec<_>>()).collect::<Vec<_>>(),
                    }))
                    .collect();
                Ok(ToolOutput::ok(
                    "Canto: núcleo estrutural em topo, reboco e acabamento em meia-esquadria.",
                )
                .with_structured(json!({ "camadas": list })))
            }
            _ => Err("Informe 'acao': info, arco, inclinar, perfil, unir ou canto.".to_owned()),
        }
    }
}
