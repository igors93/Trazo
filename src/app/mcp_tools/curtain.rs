//! Curtain walls (`fachada_cortina`, T-23).

use serde_json::{Value, json};

use super::{
    Change, documents_dir, element_id, ensure_parent, file_stem, flag, number, optional_count,
    resolve_path, round, text, unique_path,
};
use crate::{
    app::FloorPlanApp,
    domain::curtain::{CurtainJoin, CurtainSpec, GridRule, PanelKind},
    mcp::ToolOutput,
};

fn rule_arg(args: &Value, prefix: &str, current: GridRule) -> Result<GridRule, String> {
    let key = |name: &str| format!("{prefix}_{name}");
    Ok(match text(args, &key("regra")).as_deref() {
        None => current,
        Some("fixo") => GridRule::Fixed {
            spacing_m: number(args, &key("valor"))?
                .ok_or(format!("Informe '{}' (espaçamento em m).", key("valor")))?,
        },
        Some("flexivel") => GridRule::Flexible {
            max_m: number(args, &key("valor"))?
                .ok_or(format!("Informe '{}' (largura máxima em m).", key("valor")))?,
        },
        Some("uniforme") => GridRule::Uniform {
            count: optional_count(args, &key("valor"))?
                .ok_or(format!("Informe '{}' (número de partes).", key("valor")))?
                as u32,
        },
        Some(other) => {
            return Err(format!(
                "Regra '{other}' inválida: fixo, flexivel ou uniforme."
            ));
        }
    })
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_curtain(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "info".to_owned())
            .to_lowercase();
        match action.as_str() {
            "info" => {
                let id = element_id(args, "id")?;
                let layout = self.project.curtain_layout(id).ok_or("A parede não é uma fachada cortina.")?;
                let panels: Vec<Value> = layout
                    .panels
                    .iter()
                    .map(|p| json!({ "coluna": p.column, "linha": p.row, "tipo": p.kind.label(), "largura_m": round(p.x1 - p.x0), "altura_m": round(p.y1 - p.y0) }))
                    .collect();
                Ok(ToolOutput::ok(format!(
                    "Fachada cortina: {} painéis, vidro {:.2} m², opaco {:.2} m², {} porta(s), {:.2} m de montantes.",
                    layout.panels.len(), layout.glass_m2, layout.opaque_m2, layout.doors, layout.mullion_m
                ))
                .with_structured(json!({
                    "linhas_verticais_m": layout.columns.iter().map(|v| round(*v)).collect::<Vec<_>>(),
                    "linhas_horizontais_m": layout.rows.iter().map(|v| round(*v)).collect::<Vec<_>>(),
                    "paineis": panels,
                    "vidro_m2": round(layout.glass_m2),
                    "opaco_m2": round(layout.opaque_m2),
                    "portas": layout.doors,
                    "montantes_m": round(layout.mullion_m),
                    "montantes_de_canto": layout.corner_mullions,
                })))
            }
            "definir" => {
                let id = element_id(args, "id")?;
                let current = self
                    .project
                    .walls
                    .iter()
                    .find(|w| w.id == id)
                    .ok_or("Parede não encontrada.")?
                    .shape
                    .curtain
                    .clone()
                    .unwrap_or_default();
                let spec = CurtainSpec {
                    vertical: rule_arg(args, "vertical", current.vertical)?,
                    horizontal: rule_arg(args, "horizontal", current.horizontal)?,
                    mullion_width_m: number(args, "montante_largura")?.unwrap_or(current.mullion_width_m),
                    mullion_depth_m: number(args, "montante_profundidade")?.unwrap_or(current.mullion_depth_m),
                    corner_mullions: args.get("montantes_de_canto").and_then(Value::as_bool).unwrap_or(current.corner_mullions),
                    panel: match text(args, "painel") {
                        Some(key) => PanelKind::from_key(&key).ok_or("'painel' deve ser vidro, opaco, porta ou vazio.")?,
                        None => current.panel,
                    },
                    join: match text(args, "junta").as_deref() {
                        Some("meia_esquadria") => CurtainJoin::Mitre,
                        Some("topo") => CurtainJoin::Butt,
                        _ => current.join,
                    },
                    ..current
                };
                self.apply_change(None, |project| {
                    project.set_curtain(id, Some(spec))?;
                    Ok(Change::new(format!("Parede {id} é uma fachada cortina; a alvenaria dela sai dos quantitativos.")))
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    project.set_curtain(id, None)?;
                    Ok(Change::new(format!("Parede {id} volta a ser de alvenaria.")))
                })
            }
            "painel" => {
                let id = element_id(args, "id")?;
                let column = optional_count(args, "coluna")?.ok_or("Informe 'coluna'.")? as usize;
                let row = optional_count(args, "linha")?.ok_or("Informe 'linha'.")? as usize;
                let kind = if flag(args, "padrao") {
                    None
                } else {
                    Some(text(args, "painel").and_then(|k| PanelKind::from_key(&k)).ok_or("Informe 'painel': vidro, opaco, porta ou vazio.")?)
                };
                self.apply_change(Some("O painel já era assim."), |project| {
                    project.set_curtain_panel(id, column, row, kind)?;
                    Ok(Change::new(format!("Painel {column},{row} atualizado.")))
                })
            }
            "linha" => {
                let id = element_id(args, "id")?;
                let index = optional_count(args, "indice")?.ok_or("Informe 'indice' da linha da grade.")? as usize;
                let vertical = !matches!(text(args, "direcao").as_deref(), Some("horizontal"));
                let restore = flag(args, "restaurar");
                self.apply_change(Some("A grade já era assim."), |project| {
                    let wall = project.walls.iter_mut().find(|w| w.id == id).ok_or("Parede não encontrada.")?;
                    let spec = wall.shape.curtain.as_mut().ok_or("A parede não é uma fachada cortina.")?;
                    let list = if vertical { &mut spec.removed_vertical } else { &mut spec.removed_horizontal };
                    list.retain(|i| *i != index);
                    if !restore {
                        list.push(index);
                    }
                    Ok(Change::new(if restore { "Linha da grade restaurada.".to_owned() } else { "Linha da grade removida: os painéis se fundem.".to_owned() }))
                })
            }
            "quantitativos" => {
                let list: Vec<Value> = self
                    .project
                    .curtain_takeoff()
                    .iter()
                    .map(|(id, layout)| json!({ "id": id, "vidro_m2": round(layout.glass_m2), "opaco_m2": round(layout.opaque_m2), "portas": layout.doors, "montantes_m": round(layout.mullion_m) }))
                    .collect();
                Ok(ToolOutput::ok(format!("{} fachada(s) cortina.", list.len())).with_structured(json!({ "fachadas": list })))
            }
            "elevacao_svg" => {
                let id = element_id(args, "id")?;
                let svg = crate::domain::wall_shapes::curtain_elevation_svg(&self.project, id).ok_or("A parede não é uma fachada cortina.")?;
                let path = match text(args, "caminho") {
                    Some(input) => resolve_path(&input, "svg"),
                    None => unique_path(documents_dir().join(format!("{}-fachada-cortina-{id}.svg", file_stem(&self.project.name)))),
                };
                ensure_parent(&path)?;
                crate::io::publish::atomic_write(&path, svg.as_bytes())?;
                Ok(ToolOutput::ok(format!("Elevação salva em {}", path.display())))
            }
            _ => Err("Informe 'acao': info, definir, remover, painel, linha, quantitativos ou elevacao_svg.".to_owned()),
        }
    }
}
