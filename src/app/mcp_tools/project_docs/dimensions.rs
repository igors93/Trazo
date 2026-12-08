//! The associative dimensions tool.

use serde_json::{Value, json};

use super::super::{
    Change, element_id, flag, number, optional_count, required_number, round, text, to_model,
};
use super::round2;
use crate::{
    app::FloorPlanApp,
    domain::{
        dimensions::{DimensionAnchor, DimensionKind, ResolvedDimension, listening::DimensionEnd},
        element::Element,
    },
    mcp::ToolOutput,
};

/// The ids in `args[key]`: an array of integers.
fn id_list(args: &Value, key: &str) -> Result<Vec<u64>, String> {
    let list = args
        .get(key)
        .and_then(Value::as_array)
        .ok_or(format!("Informe '{key}': lista de ids de cotas."))?;
    list.iter()
        .map(|value| {
            value
                .as_u64()
                .ok_or(format!("'{key}' deve conter apenas ids inteiros."))
        })
        .collect()
}

impl FloorPlanApp {
    /// Persistent associative dimensions (`cotas`).
    pub(in crate::app::mcp_tools) fn tool_dimensions(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "listar" => {
                let dims: Vec<Value> = self
                    .project
                    .dimensions
                    .iter()
                    .map(|d| {
                        let resolved = self.project.resolve_dimension(d);
                        let (valor_m, rotulo) = match resolved {
                            Some(ResolvedDimension::Linear { value_m, label, .. }) => {
                                (Some(round(value_m)), Some(label))
                            }
                            Some(ResolvedDimension::Angular { angle_deg, label, .. }) => {
                                (Some(round2(angle_deg)), Some(label))
                            }
                            Some(ResolvedDimension::Radial {
                                radius_m,
                                is_diameter,
                                label,
                                ..
                            }) => (
                                Some(round(if is_diameter {
                                    radius_m * 2.0
                                } else {
                                    radius_m
                                })),
                                Some(label),
                            ),
                            None => (None, None),
                        };
                        json!({
                            "id": d.id,
                            "tipo": d.kind.label(),
                            "valor": valor_m,
                            "rotulo": rotulo,
                            "texto_personalizado": d.override_text,
                            "visivel": d.visible,
                            "travada_m": d.locked.map(round),
                            "cadeia_eq": d.eq_group,
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!("{} cota(s) associativa(s).", dims.len()))
                    .with_structured(json!({
                        "projeto_id": self.active_project_id(),
                        "cotas": dims,
                    })))
            }
            "gerar_internas" => self.apply_change(
                Some("Todos os cômodos já possuem cotas internas."),
                |project| {
                    let added = project.generate_room_internal_dimensions();
                    Ok(Change::new(format!(
                        "{added} cota(s) interna(s) gerada(s) nos cômodos."
                    ))
                    .data(json!({ "adicionadas": added })))
                },
            ),
            "gerar_aberturas" => {
                let wall_id = optional_count(args, "parede_id")?;
                let offset = number(args, "deslocamento")?.unwrap_or(0.45);
                self.apply_change(
                    Some("As cadeias de cotas de aberturas já existem (ou não há aberturas)."),
                    |project| {
                        let summary = project.generate_opening_dimension_chains(wall_id, offset)?;
                        Ok(Change::new(format!(
                            "{} cota(s) de abertura gerada(s) em {} parede(s).",
                            summary.dimensions_added, summary.walls_processed
                        ))
                        .data(json!({
                            "paredes": summary.walls_processed,
                            "adicionadas": summary.dimensions_added,
                        })))
                    },
                )
            }
            "gerar_completas" => {
                let offset = number(args, "deslocamento")?.unwrap_or(0.45);
                self.apply_change(
                    Some("Todas as cotas internas e cadeias de aberturas já existem."),
                    |project| {
                        let summary = project.generate_site_dimensions(offset);
                        Ok(Change::new(format!(
                            "{} cota(s) gerada(s) ({} interna(s), {} de abertura em {} parede(s)).",
                            summary.total_added(),
                            summary.internal_added,
                            summary.opening_chains.dimensions_added,
                            summary.opening_chains.walls_processed,
                        ))
                        .data(json!({
                            "internas": summary.internal_added,
                            "aberturas": summary.opening_chains.dimensions_added,
                            "paredes": summary.opening_chains.walls_processed,
                            "adicionadas": summary.total_added(),
                        })))
                    },
                )
            }
            "cotagem_automatica" => {
                let offset = number(args, "deslocamento")?.unwrap_or(0.45);
                self.apply_change(
                    Some("A planta já possui a cotagem automática completa."),
                    |project| {
                        let summary = project.generate_full_plan_dimensions(offset);
                        Ok(Change::new(format!(
                            "{} cota(s) automática(s) gerada(s) ({} interna(s), {} abertura(s), {} geral(is), {} raio(s), {} pilar(es)).",
                            summary.total_added(),
                            summary.site.internal_added,
                            summary.site.opening_chains.dimensions_added,
                            summary.overall_added,
                            summary.radial_added,
                            summary.column_added,
                        ))
                        .data(json!({
                            "adicionadas": summary.total_added(),
                            "internas": summary.site.internal_added,
                            "aberturas": summary.site.opening_chains.dimensions_added,
                            "gerais": summary.overall_added,
                            "raios": summary.radial_added,
                            "pilares": summary.column_added,
                        })))
                    },
                )
            }
            "adicionar_radial" | "adicionar_diametro" => {
                let is_diameter = action == "adicionar_diametro";
                let drawing_id = optional_count(args, "desenho_id")?;
                self.apply_change(None, |project| {
                    let id = if let Some(did) = drawing_id {
                        project.add_drawing_radial_dimension(did, is_diameter)?
                    } else {
                        let cx = required_number(args, "x1")?;
                        let cy = required_number(args, "y1")?;
                        let rx = required_number(args, "x2")?;
                        let ry = required_number(args, "y2")?;
                        let center = DimensionAnchor::from_point(to_model(cx, cy));
                        let radius_point = DimensionAnchor::from_point(to_model(rx, ry));
                        let kind = if is_diameter {
                            DimensionKind::Diameter {
                                center,
                                radius_point,
                            }
                        } else {
                            DimensionKind::Radial {
                                center,
                                radius_point,
                            }
                        };
                        project.add_dimension(kind)?
                    };
                    Ok(Change::new(format!("Cota {id} adicionada.")).data(json!({ "id": id })))
                })
            }
            "adicionar_referencia" => {
                let p1 = to_model(required_number(args, "x1")?, required_number(args, "y1")?);
                let p2 = to_model(required_number(args, "x2")?, required_number(args, "y2")?);
                let horizontal = !flag(args, "vertical");
                let offset = number(args, "deslocamento")?.unwrap_or(0.45);
                self.apply_change(None, |project| {
                    let id = project.add_dimension(DimensionKind::Baseline {
                        datum: DimensionAnchor::from_point(p1),
                        target: DimensionAnchor::from_point(p2),
                        horizontal,
                        offset,
                    })?;
                    Ok(Change::new(format!("Cota de referência {id} adicionada."))
                        .data(json!({ "id": id })))
                })
            }
            "adicionar_parede" => {
                let wall_id = element_id(args, "parede_id")?;
                let offset = number(args, "deslocamento")?.unwrap_or(0.45);
                self.apply_change(None, |project| {
                    let id = project.add_wall_aligned_dimension(wall_id, offset)?;
                    Ok(Change::new(format!(
                        "Cota associativa {id} adicionada à parede {wall_id}."
                    ))
                    .data(json!({ "id": id })))
                })
            }
            "adicionar_alinhada" => {
                let p1 = to_model(required_number(args, "x1")?, required_number(args, "y1")?);
                let p2 = to_model(required_number(args, "x2")?, required_number(args, "y2")?);
                let offset = number(args, "deslocamento")?.unwrap_or(0.45);
                let external = flag(args, "externa");
                self.apply_change(None, |project| {
                    let a = DimensionAnchor::from_point(p1);
                    let b = DimensionAnchor::from_point(p2);
                    let kind = if external {
                        DimensionKind::External { a, b, offset }
                    } else {
                        DimensionKind::Aligned { a, b, offset }
                    };
                    let id = project.add_dimension(kind)?;
                    Ok(Change::new(format!("Cota {id} adicionada.")).data(json!({ "id": id })))
                })
            }
            "editar" => {
                let id = element_id(args, "id")?;
                let has_text = args.get("texto").is_some();
                let override_text = text(args, "texto");
                let offset = number(args, "deslocamento")?;
                if !has_text && offset.is_none() {
                    return Err("Informe 'texto' e/ou 'deslocamento'.".to_owned());
                }
                self.apply_change(Some("A cota já estava assim."), |project| {
                    if has_text {
                        project.update_dimension_override(id, override_text.clone())?;
                    }
                    if let Some(off) = offset {
                        project.update_dimension_offset(id, off)?;
                    }
                    Ok(Change::new(format!("Cota {id} atualizada.")))
                })
            }
            "ligadas" => {
                let mut elements = Vec::new();
                if let Some(id) = optional_count(args, "parede_id")? {
                    elements.push(Element::Wall(id));
                }
                if let Some(id) = optional_count(args, "abertura_id")? {
                    elements.push(Element::Opening(id));
                }
                if let Some(id) = optional_count(args, "comodo_id")? {
                    elements.push(Element::Room(id));
                }
                if elements.is_empty() {
                    elements = self.selected();
                }
                if elements.is_empty() {
                    return Err(
                        "Informe 'parede_id', 'abertura_id' ou 'comodo_id' (ou selecione algo)."
                            .to_owned(),
                    );
                }
                let ids = self.project.dimensions_of(&elements);
                let cotas: Vec<Value> = ids
                    .iter()
                    .map(|id| {
                        json!({
                            "id": id,
                            "valor_m": self.project.dimension_value(*id).map(round),
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!(
                    "{} cota(s) medem esse elemento; mude o valor com acao definir_valor.",
                    ids.len()
                ))
                .with_structured(json!({ "cotas": cotas })))
            }
            "definir_valor" => {
                let id = element_id(args, "id")?;
                let value = required_number(args, "valor")?;
                let end = match text(args, "lado").as_deref() {
                    Some("primeiro") | Some("inicio") => DimensionEnd::First,
                    Some("segundo") | Some("fim") => DimensionEnd::Second,
                    None | Some("auto") => DimensionEnd::Auto,
                    Some(_) => {
                        return Err("'lado' deve ser auto, primeiro ou segundo.".to_owned());
                    }
                };
                self.apply_change(Some("A cota já tinha esse valor."), |project| {
                    let before = project.dimension_value(id);
                    project.set_dimension_value(id, value, end)?;
                    Ok(Change::new(format!(
                        "Cota {id} ajustada para {}; o lado oposto ficou parado.",
                        crate::domain::geometry::format_meters(value)
                    ))
                    .data(json!({ "id": id, "antes_m": before.map(round), "valor_m": round(value) })))
                })
            }
            "travar" => {
                let id = element_id(args, "id")?;
                let lock = args.get("travada").and_then(Value::as_bool).unwrap_or(true);
                self.apply_change(Some("A cota já estava assim."), |project| {
                    project.set_dimension_locked(id, lock)?;
                    Ok(Change::new(if lock {
                        format!("Cota {id} travada: o valor se mantém nas próximas edições.")
                    } else {
                        format!("Cota {id} destravada.")
                    }))
                })
            }
            "igualar" => {
                let ids = id_list(args, "ids")?;
                self.apply_change(None, |project| {
                    let group = project.set_dimensions_equal(&ids)?;
                    Ok(Change::new(format!(
                        "{} cota(s) em partes iguais (cadeia EQ {group}); as referências internas se moveram.",
                        ids.len()
                    ))
                    .data(json!({ "cadeia_eq": group })))
                })
            }
            "desigualar" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    let count = project.clear_dimension_equality(id)?;
                    Ok(Change::new(format!("Cadeia EQ desfeita ({count} cota(s)).")))
                })
            }
            "remover" => {
                let id = element_id(args, "id")?;
                self.apply_change(None, |project| {
                    if !project.delete_dimension(id) {
                        return Err("Cota não encontrada.".to_owned());
                    }
                    Ok(Change::new(format!("Cota {id} removida.")))
                })
            }
            _ => Err(
                "Informe 'acao': listar, gerar_internas, gerar_aberturas, gerar_completas, adicionar_parede, adicionar_alinhada, editar, ligadas, definir_valor, travar, igualar, desigualar ou remover."
                    .to_owned(),
            ),
        }
    }
}
