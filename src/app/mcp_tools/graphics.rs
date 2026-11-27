//! The view graphics tool (`graficos_vista`): pens by scale, object styles,
//! line patterns, the plan's view range and linework (T-13).

use serde_json::{Value, json};

use super::{Change, element_id, flag, number, optional_count, round, text};
use crate::{
    app::FloorPlanApp,
    domain::graphics::{
        LinePattern, Linework, ObjectStyle, PEN_COUNT, SCALE_COLUMNS, StyleCategory, ViewRange,
        column_for, column_label,
    },
    mcp::ToolOutput,
};

/// `#1d2836` → `[29, 40, 54]`.
pub(super) fn parse_color(value: &str) -> Result<[u8; 3], String> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Cor inválida \"{value}\": use #rrggbb."));
    }
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).map_err(|e| e.to_string());
    Ok([byte(0)?, byte(2)?, byte(4)?])
}

fn pen_arg(args: &Value, key: &str) -> Result<Option<u8>, String> {
    match optional_count(args, key)? {
        Some(pen) if pen as usize > PEN_COUNT => Err(format!("'{key}' vai de 0 a 16.")),
        Some(pen) => Ok(Some(pen as u8)),
        None => Ok(None),
    }
}

/// `100`, `"1:100"` → 100.
fn scale_arg(args: &Value) -> Result<f64, String> {
    if let Some(value) = args.get("escala").and_then(Value::as_f64) {
        return Ok(value);
    }
    let raw = text(args, "escala").ok_or("Informe 'escala' (ex.: 100 ou \"1:100\").")?;
    raw.trim()
        .trim_start_matches("1:")
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or("Escala inválida; use 50, 100 ou \"1:100\".".to_owned())
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_view_graphics(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        // Plan views, VV, filters and view templates (T-14).
        if let Some(result) = self.view_graphics_action(&action, args) {
            return result;
        }
        match action.as_str() {
            "listar" => Ok(self.graphics_listing()),
            "pena" => {
                let pen = pen_arg(args, "pena")?.ok_or("Informe 'pena' (1 a 16).")?;
                let scale = scale_arg(args)?;
                let mm = number(args, "espessura_mm")?.ok_or("Informe 'espessura_mm'.")?;
                let column = column_for(scale);
                self.apply_change(Some("A pena já tinha essa espessura."), |project| {
                    project.graphics.pens.set(pen, column, mm)?;
                    Ok(Change::new(format!(
                        "Pena {pen} em {}: {mm:.2} mm.",
                        column_label(column)
                    )))
                })
            }
            "estilo_objeto" => {
                let category = text(args, "categoria")
                    .and_then(|key| StyleCategory::from_key(&key))
                    .ok_or("Informe 'categoria' (paredes, esquadrias, comodos, hachuras, mobiliario, desenhos, cotas, anotacoes, estrutura, eletrica, hidrossanitario, terreno ou escadas).")?;
                let color = text(args, "cor").map(|value| parse_color(&value)).transpose()?;
                let style = if flag(args, "limpar") {
                    ObjectStyle {
                        category,
                        subcategory: text(args, "subcategoria"),
                        cut_pen: None,
                        projection_pen: None,
                        pattern: None,
                        color: None,
                    }
                } else {
                    ObjectStyle {
                        category,
                        subcategory: text(args, "subcategoria"),
                        cut_pen: pen_arg(args, "pena_corte")?,
                        projection_pen: pen_arg(args, "pena_projecao")?,
                        pattern: text(args, "padrao"),
                        color,
                    }
                };
                self.apply_change(Some("O estilo já estava assim."), |project| {
                    project.graphics.set_style(style)?;
                    Ok(Change::new(format!(
                        "Estilo de {} atualizado.",
                        category.label().to_lowercase()
                    )))
                })
            }
            "padrao_linha" => {
                let name = text(args, "nome").ok_or("Informe 'nome' do padrão.")?;
                let spec = text(args, "especificacao").ok_or(
                    "Informe 'especificacao', ex.: \"traço 6; espaço 1; texto AF; espaço 1\".",
                )?;
                let pattern = LinePattern::parse_spec(&name, &spec)?;
                self.apply_change(Some("O padrão já estava assim."), |project| {
                    let spec = pattern.spec();
                    project.graphics.save_pattern(pattern)?;
                    Ok(Change::new(format!("Padrão \"{name}\" salvo: {spec}.")))
                })
            }
            "remover_padrao" => {
                let name = text(args, "nome").ok_or("Informe 'nome' do padrão.")?;
                self.apply_change(None, |project| {
                    if !project.graphics.remove_pattern(&name) {
                        return Err(format!(
                            "\"{name}\" não é um padrão do projeto (os padrões de fábrica não se removem)."
                        ));
                    }
                    Ok(Change::new(format!("Padrão \"{name}\" removido.")))
                })
            }
            "intervalo_vista" => {
                let floor = optional_count(args, "pavimento_id")?;
                let current = match text(args, "predefinido").as_deref() {
                    Some("forro") => ViewRange::ceiling(),
                    Some("planta") => ViewRange::default(),
                    Some(other) => {
                        return Err(format!("'predefinido' deve ser planta ou forro, não {other}."));
                    }
                    None => self.project.graphics.view_range_for(floor),
                };
                let range = ViewRange {
                    top_m: number(args, "superior")?.unwrap_or(current.top_m),
                    cut_m: number(args, "corte")?.unwrap_or(current.cut_m),
                    bottom_m: number(args, "inferior")?.unwrap_or(current.bottom_m),
                    depth_m: number(args, "profundidade")?.unwrap_or(current.depth_m),
                };
                if let Some(id) = floor
                    && !self.project.floors.levels.iter().any(|level| level.id == id)
                {
                    return Err(format!("Pavimento {id} não existe."));
                }
                self.apply_change(Some("O intervalo de vista já era esse."), |project| {
                    project.graphics.set_view_range(floor, range)?;
                    Ok(Change::new(format!(
                        "Intervalo de vista: superior {:.2} m, corte {:.2} m, inferior {:.2} m, profundidade {:.2} m.",
                        range.top_m, range.cut_m, range.bottom_m, range.depth_m
                    )))
                })
            }
            "linework" => {
                let id = element_id(args, "id")?;
                let element = self.find_element(id)?;
                let line = Linework {
                    element,
                    pen: pen_arg(args, "pena")?,
                    pattern: text(args, "padrao"),
                    invisible: flag(args, "invisivel"),
                };
                self.apply_change(Some("O elemento já estava desenhado assim."), |project| {
                    project.graphics.set_linework(line)?;
                    Ok(Change::new(format!(
                        "Linework do elemento {id} aplicado nas pranchas."
                    )))
                })
            }
            "remover_linework" => {
                let id = element_id(args, "id")?;
                let element = self.find_element(id)?;
                self.apply_change(None, |project| {
                    if !project.graphics.clear_linework(element) {
                        return Err(format!("O elemento {id} não tem linework."));
                    }
                    Ok(Change::new(format!("Linework do elemento {id} removido.")))
                })
            }
            _ => Err(
                "Informe 'acao': listar, pena, estilo_objeto, padrao_linha, remover_padrao, intervalo_vista, linework, remover_linework, vistas, criar_vista, editar_vista, remover_vista, ativar_vista, vv_categoria, vv_elemento, criar_filtro, remover_filtro, aplicar_filtro, criar_modelo, aplicar_modelo, incluir_no_modelo ou remover_modelo."
                    .to_owned(),
            ),
        }
    }

    fn graphics_listing(&self) -> ToolOutput {
        let graphics = &self.project.graphics;
        let pens: Vec<Value> = (1..=PEN_COUNT as u8)
            .map(|pen| {
                let widths: serde_json::Map<String, Value> = SCALE_COLUMNS
                    .iter()
                    .map(|scale| {
                        (
                            format!("1:{scale:.0}"),
                            json!(graphics.pens.width(pen, *scale)),
                        )
                    })
                    .collect();
                json!({ "pena": pen, "espessuras_mm": widths })
            })
            .collect();
        let styles: Vec<Value> = graphics
            .styles
            .iter()
            .map(|style| {
                json!({
                    "categoria": style.category.key(),
                    "subcategoria": style.subcategory,
                    "pena_corte": style.cut_pen,
                    "pena_projecao": style.projection_pen,
                    "padrao": style.pattern,
                    "cor": style.color.map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}")),
                })
            })
            .collect();
        let categories: Vec<Value> = StyleCategory::ALL
            .iter()
            .map(|category| {
                json!({
                    "categoria": category.key(),
                    "nome": category.label(),
                    "pena_corte": graphics.pen_of(*category, crate::domain::graphics::PenUse::Cut),
                    "pena_projecao": graphics.pen_of(*category, crate::domain::graphics::PenUse::Projection),
                })
            })
            .collect();
        let patterns: Vec<Value> = graphics
            .all_patterns()
            .iter()
            .map(|pattern| json!({ "nome": pattern.name, "especificacao": pattern.spec() }))
            .collect();
        let range = self.project.active_view_range();
        let floors: Vec<Value> = graphics
            .floor_ranges
            .iter()
            .map(|entry| {
                json!({
                    "pavimento_id": entry.floor_id,
                    "superior": round(entry.range.top_m),
                    "corte": round(entry.range.cut_m),
                    "inferior": round(entry.range.bottom_m),
                    "profundidade": round(entry.range.depth_m),
                })
            })
            .collect();
        // What the view range does not draw cut: dashed, faded or hidden.
        let openings: Vec<Value> = self
            .project
            .openings
            .iter()
            .filter_map(|opening| {
                let zone = self.project.opening_range_zone(opening);
                (zone != crate::domain::graphics::RangeZone::Cut)
                    .then(|| json!({ "id": opening.id, "zona": zone.label() }))
            })
            .collect();
        let linework: Vec<Value> = graphics
            .linework
            .iter()
            .map(|line| {
                json!({
                    "id": line.element.id(),
                    "pena": line.pen,
                    "padrao": line.pattern,
                    "invisivel": line.invisible,
                })
            })
            .collect();
        ToolOutput::ok(format!(
            "{} penas por escala, {} estilo(s) de objeto alterado(s), {} padrão(ões) de linha; corte da vista a {:.2} m.",
            PEN_COUNT,
            styles.len(),
            patterns.len(),
            range.cut_m
        ))
        .with_structured(json!({
            "penas": pens,
            "categorias": categories,
            "estilos_alterados": styles,
            "padroes": patterns,
            "intervalo_vista": {
                "superior": round(range.top_m),
                "corte": round(range.cut_m),
                "inferior": round(range.bottom_m),
                "profundidade": round(range.depth_m),
            },
            "intervalos_por_pavimento": floors,
            "aberturas_fora_do_corte": openings,
            "linework": linework,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::parse_color;

    #[test]
    fn colours_read_as_hex() {
        assert_eq!(parse_color("#1d2836").unwrap(), [0x1d, 0x28, 0x36]);
        assert_eq!(parse_color("FFFFFF").unwrap(), [255, 255, 255]);
        assert!(parse_color("#12").is_err());
        assert!(parse_color("#zzzzzz").is_err());
    }
}
