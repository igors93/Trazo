//! The phases and design options tool (`fases`, T-16).

use serde_json::{Value, json};

use super::{Change, Selection, element_id, optional_count, round, text};
use crate::{
    app::FloorPlanApp,
    domain::phasing::{OptionChoice, PhaseFilter, PhaseStatus},
    mcp::ToolOutput,
};

fn status_key(status: PhaseStatus) -> &'static str {
    match status {
        PhaseStatus::Existing => "existente",
        PhaseStatus::Demolished => "demolir",
        PhaseStatus::New => "construir",
        PhaseStatus::Temporary => "temporario",
        PhaseStatus::Future => "futuro",
        PhaseStatus::Gone => "demolido_antes",
    }
}

impl FloorPlanApp {
    fn ids_to_elements(&self, args: &Value) -> Result<Vec<Selection>, String> {
        let ids = args
            .get("ids")
            .and_then(Value::as_array)
            .ok_or("Informe 'ids': lista de ids de elementos.")?;
        ids.iter()
            .map(|value| {
                let id = value.as_u64().ok_or("'ids' deve conter ids inteiros.")?;
                self.find_element(id)
            })
            .collect()
    }

    pub(in crate::app::mcp_tools) fn tool_phasing(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "listar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "listar" => Ok(self.phasing_listing()),
            "criar_fase" => {
                let name = text(args, "nome").ok_or("Informe 'nome' da fase.")?;
                self.apply_change(None, |project| {
                    let id = project.phasing.add_phase(&name)?;
                    Ok(Change::new(format!("Fase \"{name}\" criada ({id}).")).data(json!({ "id": id })))
                })
            }
            "renomear_fase" => {
                let id = element_id(args, "fase_id")?;
                let name = text(args, "nome").ok_or("Informe 'nome'.")?;
                self.apply_change(None, |project| {
                    project.phasing.rename_phase(id, &name)?;
                    Ok(Change::new(format!("Fase {id} agora se chama \"{name}\".")))
                })
            }
            "fase_atual" => {
                let id = element_id(args, "fase_id")?;
                let filter = match text(args, "filtro") {
                    Some(key) => Some(PhaseFilter::from_key(&key).ok_or(
                        "'filtro' deve ser tudo, existente, demolicao, construcao_nova ou final.",
                    )?),
                    None => None,
                };
                self.apply_change(Some("A fase atual já era essa."), |project| {
                    project.phasing.set_current(id)?;
                    if let Some(filter) = filter {
                        project.phasing.filter = filter;
                    }
                    Ok(Change::new(format!(
                        "Fase atual: {}; o que for desenhado agora nasce nela.",
                        project.phasing.phase_name(id)
                    )))
                })
            }
            "filtro" => {
                let filter = text(args, "filtro")
                    .and_then(|key| PhaseFilter::from_key(&key))
                    .ok_or("Informe 'filtro': tudo, existente, demolicao, construcao_nova ou final.")?;
                if let Some(view) = optional_count(args, "vista_id")? {
                    let phase = optional_count(args, "fase_id")?;
                    return self.apply_change(None, |project| {
                        let entry = project
                            .graphics
                            .views
                            .iter_mut()
                            .find(|v| v.id == view)
                            .ok_or("Vista não encontrada.")?;
                        entry.phase_filter = Some(filter);
                        if phase.is_some() {
                            entry.phase = phase;
                        }
                        Ok(Change::new(format!("Vista {view}: filtro de fase {}.", filter.label())))
                    });
                }
                self.apply_change(Some("O filtro já era esse."), |project| {
                    project.phasing.filter = filter;
                    Ok(Change::new(format!("Tela: filtro de fase {}.", filter.label())))
                })
            }
            "existente" => {
                let elements = self.ids_to_elements(args)?;
                self.apply_change(None, |project| {
                    let count = project.mark_existing(&elements)?;
                    Ok(Change::new(format!("{count} elemento(s) marcados como existentes (a conservar).")))
                })
            }
            "demolir" => {
                let elements = self.ids_to_elements(args)?;
                self.apply_change(None, |project| {
                    let count = project.demolish(&elements)?;
                    Ok(Change::new(format!(
                        "{count} elemento(s) a demolir em {} (amarelo tracejado); a estrutura da casa final já não conta com eles.",
                        project.phasing.phase_name(project.phasing.current)
                    )))
                })
            }
            "construir" => {
                let elements = self.ids_to_elements(args)?;
                self.apply_change(None, |project| {
                    let last = project.phasing.last();
                    for element in &elements {
                        project.set_element_phase(*element, last, None)?;
                    }
                    Ok(Change::new(format!("{} elemento(s) de construção nova.", elements.len())))
                })
            }
            "definir" => {
                let elements = self.ids_to_elements(args)?;
                let created = element_id(args, "criado_em")?;
                let demolished = optional_count(args, "demolido_em")?;
                self.apply_change(None, |project| {
                    for element in &elements {
                        project.set_element_phase(*element, created, demolished)?;
                    }
                    Ok(Change::new(format!("Fases de {} elemento(s) definidas.", elements.len())))
                })
            }
            "quantitativos" => {
                let q = self.project.phase_quantities();
                Ok(ToolOutput::ok(format!(
                    "Demolir {:.2} m² de parede ({:.2} m³, {:.2} m³ de entulho); construir {:.2} m² ({:.2} m³); conservar {:.2} m².",
                    q.demolished_wall_area_m2, q.demolished_wall_volume_m3, q.rubble_m3,
                    q.new_wall_area_m2, q.new_wall_volume_m3, q.kept_wall_area_m2
                ))
                .with_structured(json!({
                    "demolir_parede_m2": round(q.demolished_wall_area_m2),
                    "demolir_parede_m3": round(q.demolished_wall_volume_m3),
                    "entulho_m3": round(q.rubble_m3),
                    "construir_parede_m2": round(q.new_wall_area_m2),
                    "construir_parede_m3": round(q.new_wall_volume_m3),
                    "conservar_parede_m2": round(q.kept_wall_area_m2),
                    "aberturas_demolidas": q.demolished_openings,
                    "aberturas_novas": q.new_openings,
                })))
            }
            "gerar_pranchas" => self.apply_change(None, |project| {
                let sheets = project.generate_reform_sheets()?;
                Ok(Change::new(format!(
                    "{} pranchas da reforma adicionadas ao conjunto: existente, demolir e construir, final.",
                    sheets.len()
                ))
                .data(json!({ "pranchas": sheets })))
            }),
            "criar_opcoes" => {
                let name = text(args, "nome").ok_or("Informe 'nome' do conjunto.")?;
                let options: Vec<String> = args
                    .get("opcoes")
                    .and_then(Value::as_array)
                    .ok_or("Informe 'opcoes': lista de nomes (a primeira é a principal).")?
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect();
                self.apply_change(None, |project| {
                    let names: Vec<&str> = options.iter().map(String::as_str).collect();
                    let id = project.phasing.add_option_set(&name, &names)?;
                    Ok(Change::new(format!("Conjunto de opções \"{name}\" criado ({id}).")).data(json!({ "id": id })))
                })
            }
            "atribuir_opcao" => {
                let set = element_id(args, "conjunto_id")?;
                let option = element_id(args, "opcao_id")?;
                let elements = self.ids_to_elements(args)?;
                self.apply_change(None, |project| {
                    project.assign_to_option(&elements, set, option)?;
                    Ok(Change::new(format!("{} elemento(s) na opção {option}.", elements.len())))
                })
            }
            "mostrar_opcao" => {
                let set = element_id(args, "conjunto_id")?;
                let option = element_id(args, "opcao_id")?;
                let view = optional_count(args, "vista_id")?;
                self.apply_change(Some("Essa opção já estava à mostra."), |project| {
                    let exists = project
                        .phasing
                        .option_sets
                        .iter()
                        .find(|s| s.id == set)
                        .is_some_and(|s| s.options.iter().any(|o| o.id == option));
                    if !exists {
                        return Err("Opção não encontrada.".to_owned());
                    }
                    let choices = match view {
                        Some(id) => &mut project
                            .graphics
                            .views
                            .iter_mut()
                            .find(|v| v.id == id)
                            .ok_or("Vista não encontrada.")?
                            .options,
                        None => &mut project.phasing.shown_options,
                    };
                    choices.retain(|choice| choice.set != set);
                    choices.push(OptionChoice { set, option });
                    Ok(Change::new(format!("Opção {option} à mostra.")))
                })
            }
            "principal" => {
                let set = element_id(args, "conjunto_id")?;
                let option = element_id(args, "opcao_id")?;
                self.apply_change(Some("Essa já era a principal."), |project| {
                    project.phasing.set_primary(set, option)?;
                    Ok(Change::new(format!("Opção {option} é a principal.")))
                })
            }
            "comparar" => {
                let set = element_id(args, "conjunto_id")?;
                let summary = self.project.compare_options(set)?;
                let rows: Vec<Value> = summary
                    .iter()
                    .map(|option| {
                        json!({
                            "opcao_id": option.option,
                            "nome": option.name,
                            "principal": option.primary,
                            "elementos": option.elements,
                            "area_comodos_m2": round(option.room_area_m2),
                            "area_paredes_m2": round(option.wall_area_m2),
                            "custo_obra_brl": round(option.cost_brl),
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!("{} opção(ões) comparadas.", rows.len()))
                    .with_structured(json!({ "opcoes": rows })))
            }
            "aceitar_principal" => {
                let set = element_id(args, "conjunto_id")?;
                self.apply_change(None, |project| {
                    let deleted = project.accept_primary(set)?;
                    Ok(Change::new(format!(
                        "Opção principal aceita; {deleted} elemento(s) das outras opções removidos."
                    )))
                })
            }
            _ => Err("Informe 'acao': listar, criar_fase, renomear_fase, fase_atual, filtro, existente, demolir, construir, definir, quantitativos, gerar_pranchas, criar_opcoes, atribuir_opcao, mostrar_opcao, principal, comparar ou aceitar_principal.".to_owned()),
        }
    }

    fn phasing_listing(&self) -> ToolOutput {
        let phasing = &self.project.phasing;
        let at = phasing.current;
        let elements: Vec<Value> = if phasing.is_active() {
            self.project
                .elements()
                .into_iter()
                .map(|element| {
                    json!({
                        "id": element.id(),
                        "situacao": status_key(self.project.phase_status(element, phasing.last())),
                        "opcao": phasing.membership(element).map(|m| json!({ "conjunto_id": m.set, "opcao_id": m.option })),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let sets: Vec<Value> = phasing
            .option_sets
            .iter()
            .map(|set| {
                json!({
                    "id": set.id,
                    "nome": set.name,
                    "opcoes": set.options.iter().map(|o| json!({ "id": o.id, "nome": o.name, "principal": o.primary })).collect::<Vec<_>>(),
                    "mostrada": phasing.chosen_option(set.id, &phasing.shown_options),
                })
            })
            .collect();
        ToolOutput::ok(format!(
            "{} fase(s); atual: {}; filtro da tela: {}.",
            phasing.phases.len(),
            phasing.phase_name(at),
            phasing.filter.label()
        ))
        .with_structured(json!({
            "fases": phasing.phases.iter().map(|p| json!({ "id": p.id, "nome": p.name })).collect::<Vec<_>>(),
            "fase_atual": at,
            "filtro": phasing.filter.key(),
            "elementos": elements,
            "conjuntos_opcoes": sets,
        }))
    }
}
