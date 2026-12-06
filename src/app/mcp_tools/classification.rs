//! Assistant MCP tool for BIM classification systems, completeness checks,
//! reviewed AI proposals, CSV/XLSX table import and budget bridging (T-43).

use serde_json::{Value, json};

use super::{
    Change, ToolOutput, element_id, ensure_parent, number, resolve_path, round, text, unique_path,
};
use crate::app::FloorPlanApp;
use crate::domain::classification::{
    AssignmentOrigin, ClassificationCheckReport, ClassificationSystem, ClassificationTarget,
    NBR_15965_TABLES, ProposalSource, parse_classification_csv, parse_classification_xlsx,
};
use crate::domain::guid::Guid;

fn parse_system(
    args: &Value,
    default_sys: ClassificationSystem,
) -> Result<ClassificationSystem, String> {
    match text(args, "sistema") {
        Some(raw) => ClassificationSystem::parse(&raw).ok_or_else(|| {
            "'sistema' deve ser nbr_15965, uniclass_2015, omniclass, uniformat, masterformat, cobie_2_4, sinapi, tcpo ou personalizada."
                .to_owned()
        }),
        None => Ok(default_sys),
    }
}

fn check_report_json(report: &ClassificationCheckReport) -> Value {
    json!({
        "sistema": report.system.key(),
        "sistema_nome": report.system.label(),
        "semaforo": report.light.key(),
        "resumo": report.summary,
        "total_elementos": report.total_elements,
        "elementos_classificados": report.classified_elements,
        "elementos_sem_classificacao": report.unclassified_elements,
        "cobertura_elementos_pct": round(report.element_coverage_pct),
        "total_tipos": report.total_types,
        "tipos_classificados": report.classified_types,
        "tipos_sem_classificacao": report.unclassified_types_count,
        "cobertura_tipos_pct": round(report.type_coverage_pct),
        "propostas_pendentes": report.pending_proposals,
        "codigos_invalidos": report.invalid_codes,
        "por_categoria": report.by_category.iter().map(|c| json!({
            "categoria": c.category.label(),
            "classificados": c.classified,
            "total": c.total,
            "cobertura_pct": round(c.pct),
        })).collect::<Vec<_>>(),
        "tipos_pendentes": report.unclassified.iter().map(|u| json!({
            "tipo": u.type_key,
            "categoria": u.category.label(),
            "elementos": u.element_count,
        })).collect::<Vec<_>>(),
    })
}

fn resolve_target(
    project: &crate::domain::model::Project,
    args: &Value,
) -> Result<ClassificationTarget, String> {
    if let Some(tk) = text(args, "tipo").filter(|s| !s.trim().is_empty()) {
        return Ok(ClassificationTarget::Type {
            type_key: tk.trim().to_owned(),
        });
    }
    if args.get("elemento_id").is_some() || args.get("guid").is_some() {
        let id = if let Some(raw_guid) = text(args, "guid") {
            project
                .guids
                .resolve_element_ref(&raw_guid)
                .ok_or_else(|| format!("Elemento com GUID '{raw_guid}' não encontrado."))?
        } else {
            element_id(args, "elemento_id")?
        };
        let element = project
            .classifiable_elements()
            .into_iter()
            .find(|el| el.id() == id)
            .ok_or_else(|| format!("Elemento classificável id {id} não encontrado."))?;
        let guid = project
            .guids
            .element_guid(id)
            .map(Guid::to_uuid_string)
            .unwrap_or_default();
        return Ok(ClassificationTarget::Element {
            element,
            element_guid: guid,
        });
    }
    Err("Informe 'tipo' (ex.: \"Paredes: Bloco cerâmico 14\") ou 'elemento_id'/'guid'.".to_owned())
}

impl FloorPlanApp {
    pub(super) fn tool_classification(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "verificar".to_owned())
            .to_lowercase();
        let active = self.project.classification.active_system;

        match action.as_str() {
            "resumo" | "verificar" => {
                let sys = parse_system(args, active)?;
                let check = self.project.classification_check(sys);
                let pending: Vec<Value> = self
                    .project
                    .classification
                    .pending_proposals()
                    .into_iter()
                    .map(|p| {
                        json!({
                            "id": p.id,
                            "alvo": p.target.label(),
                            "sistema": p.system.key(),
                            "codigo": p.code,
                            "titulo": p.title,
                            "confianca": round(p.confidence * 100.0),
                            "justificativa": p.rationale,
                            "origem": p.source.label(),
                        })
                    })
                    .collect();
                let mut data = check_report_json(&check);
                if let Some(obj) = data.as_object_mut() {
                    obj.insert("propostas".to_owned(), Value::Array(pending));
                    obj.insert(
                        "atribuicoes".to_owned(),
                        json!(self.project.classification.assignments.len()),
                    );
                }
                Ok(ToolOutput::ok(check.summary).with_structured(data))
            }
            "listar_sistemas" => {
                let systems: Vec<Value> = ClassificationSystem::ALL
                    .into_iter()
                    .map(|s| {
                        let count = self.project.classification.catalog_entries(s).len();
                        let custom_count: usize = self
                            .project
                            .classification
                            .custom_catalogs
                            .iter()
                            .filter(|c| c.system == s)
                            .map(|c| c.entries.len())
                            .sum();
                        json!({
                            "chave": s.key(),
                            "nome": s.label(),
                            "autoridade": s.source_authority(),
                            "edicao": s.default_edition(),
                            "codigos_disponiveis": count,
                            "codigos_importados": custom_count,
                            "ativo": s == active,
                        })
                    })
                    .collect();
                let nbr_tables: Vec<Value> = NBR_15965_TABLES
                    .iter()
                    .map(|t| {
                        json!({
                            "tabela": t.code,
                            "parte": t.part,
                            "nome": t.name,
                            "escopo": t.scope,
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!(
                    "Sistema ativo: {}. 9 sistemas suportados (incluindo as 13 tabelas 0M..5I da ABNT NBR 15965 e importação CSV/XLSX de SINAPI/TCPO).",
                    active.label()
                ))
                .with_structured(json!({
                    "sistema_ativo": active.key(),
                    "sistemas": systems,
                    "tabelas_nbr_15965": nbr_tables,
                })))
            }
            "buscar_codigos" => {
                let sys = parse_system(args, active)?;
                let query = text(args, "busca").unwrap_or_default();
                let table = text(args, "tabela");
                let limit = number(args, "limite")?
                    .map(|n| (n.round() as usize).clamp(1, 200))
                    .unwrap_or(40);
                let hits = self.project.classification.search_codes(
                    sys,
                    table.as_deref(),
                    &query,
                    limit,
                );
                let rows: Vec<Value> = hits
                    .iter()
                    .map(|c| {
                        json!({
                            "codigo": c.code,
                            "titulo": c.title,
                            "tabela": c.table,
                            "unidade": c.unit,
                            "preco_unitario_brl": c.unit_price_brl,
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!(
                    "{} código(s) encontrado(s) em {}.",
                    rows.len(),
                    sys.label()
                ))
                .with_structured(json!({
                    "sistema": sys.key(),
                    "resultados": rows,
                })))
            }
            "definir_sistema" => {
                let sys = parse_system(args, active)?;
                self.apply_change(Some("Sistema de classificação mantido."), |project| {
                    project.classification.active_system = sys;
                    let check = project.classification_check(sys);
                    Ok(Change::new(format!(
                        "Sistema de classificação ativo definido como {}. {}",
                        sys.label(),
                        check.summary
                    ))
                    .data(check_report_json(&check)))
                })
            }
            "classificar" => {
                let sys = parse_system(args, active)?;
                let code = text(args, "codigo")
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("Informe 'codigo' (ex.: '3R.30.10', 'EF_25_10' ou código SINAPI).")?;
                let title = text(args, "titulo");
                let target = resolve_target(&self.project, args)?;
                self.apply_change(None, |project| {
                    project.ensure_all_guids();
                    let assigned = project.classification.assign(
                        target.clone(),
                        sys,
                        &code,
                        title.as_deref(),
                        AssignmentOrigin::Manual,
                        None,
                    )?;
                    let check = project.classification_check(sys);
                    Ok(Change::new(format!(
                        "{} classificado em {} como {} ({}).",
                        assigned.target.label(),
                        sys.label(),
                        assigned.code,
                        assigned.title
                    ))
                    .data(json!({
                        "guid": assigned.guid,
                        "codigo": assigned.code,
                        "titulo": assigned.title,
                        "verificacao": check_report_json(&check),
                    })))
                })
            }
            "remover" => {
                let guid = text(args, "guid");
                let sys = parse_system(args, active)?;
                let target = if guid.is_none() {
                    Some(resolve_target(&self.project, args)?)
                } else {
                    None
                };
                self.apply_change(Some("Nenhuma classificação removida."), |project| {
                    let removed = if let Some(ref g) = guid {
                        project.classification.remove_by_guid(g)
                    } else if let Some(ref t) = target {
                        project.classification.remove_target(t, sys)
                    } else {
                        false
                    };
                    if !removed {
                        return Err("Classificação não encontrada para remoção.".to_owned());
                    }
                    let check = project.classification_check(sys);
                    Ok(Change::new("Classificação removida.")
                        .data(check_report_json(&check)))
                })
            }
            "propor" => {
                let sys = parse_system(args, active)?;
                let code = text(args, "codigo")
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("Informe 'codigo' para propor classificação.")?;
                let title = text(args, "titulo");
                let rationale = text(args, "justificativa")
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "Proposta sugerida pelo assistente IA aguardando revisão humana.".to_owned());
                let confidence = number(args, "confianca")?.unwrap_or(0.85);
                let target = resolve_target(&self.project, args)?;
                self.apply_change(None, |project| {
                    let prop = project.classification.add_proposal(
                        target.clone(),
                        sys,
                        &code,
                        title.as_deref(),
                        confidence,
                        rationale.clone(),
                        ProposalSource::AiAssistant,
                    )?;
                    Ok(Change::new(format!(
                        "Proposta #{} registrada para revisão humana: {} → {} ({}) em {}. Aguarda aprovação antes de virar classificação ativa.",
                        prop.id,
                        prop.target.label(),
                        prop.code,
                        prop.title,
                        sys.label()
                    ))
                    .data(json!({
                        "proposta_id": prop.id,
                        "status": "pendente",
                        "alvo": prop.target.label(),
                        "codigo": prop.code,
                        "titulo": prop.title,
                    })))
                })
            }
            "sugerir" => {
                let sys = parse_system(args, active)?;
                self.apply_change(
                    Some("Todos os tipos já estão classificados ou sem correspondência no catálogo."),
                    |project| {
                        let created = project.suggest_classifications(sys);
                        if created.is_empty() {
                            return Ok(Change::new(format!(
                                "Nenhuma nova proposta gerada para {}.",
                                sys.label()
                            )));
                        }
                        let rows: Vec<Value> = created
                            .iter()
                            .map(|p| {
                                json!({
                                    "id": p.id,
                                    "alvo": p.target.label(),
                                    "codigo": p.code,
                                    "titulo": p.title,
                                    "confianca_pct": round(p.confidence * 100.0),
                                    "justificativa": p.rationale,
                                })
                            })
                            .collect();
                        Ok(Change::new(format!(
                            "{} proposta(s) gerada(s) em {} para revisão humana (use revisar_proposta ou o painel Classificação BIM para aprovar/rejeitar item a item).",
                            created.len(),
                            sys.label()
                        ))
                        .data(json!({
                            "sistema": sys.key(),
                            "propostas": rows,
                        })))
                    },
                )
            }
            "revisar_proposta" => {
                let prop_id = element_id(args, "id")?;
                let decision = text(args, "decisao")
                    .unwrap_or_default()
                    .to_lowercase();
                let approve = match decision.as_str() {
                    "aprovar" | "approve" | "sim" => true,
                    "rejeitar" | "reject" | "nao" | "não" => false,
                    _ => return Err("'decisao' deve ser 'aprovar' ou 'rejeitar'.".to_owned()),
                };
                let reviewer = text(args, "revisor");
                self.apply_change(None, |project| {
                    let result =
                        project
                            .classification
                            .review_proposal(prop_id, approve, reviewer.clone())?;
                    let sys = project.classification.active_system;
                    let check = project.classification_check(sys);
                    let msg = match result {
                        Some(a) => format!(
                            "Proposta #{prop_id} aprovada: {} → {} ({}).",
                            a.target.label(),
                            a.code,
                            a.title
                        ),
                        None => format!("Proposta #{prop_id} rejeitada."),
                    };
                    Ok(Change::new(msg).data(check_report_json(&check)))
                })
            }
            "importar_tabela" => {
                let sys = parse_system(args, active)?;
                let catalog_name = text(args, "nome").unwrap_or_default();
                let (catalog, summary) = if let Some(csv_inline) = text(args, "csv") {
                    parse_classification_csv(&csv_inline, sys, &catalog_name)?
                } else if let Some(raw_path) = text(args, "caminho") {
                    let path = std::path::PathBuf::from(&raw_path);
                    let budget = crate::io::memory::MemoryBudget::for_file(
                        &path,
                        crate::io::memory::PROJECT_FACTOR,
                        crate::io::memory::MAX_PROJECT_FALLBACK_BYTES,
                    )?;
                    budget.check()?;
                    let is_xlsx = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
                    if is_xlsx {
                        let bytes = std::fs::read(&path)
                            .map_err(|e| format!("Não foi possível ler {}: {e}", path.display()))?;
                        budget.check()?;
                        parse_classification_xlsx(&bytes, sys, &catalog_name)?
                    } else {
                        let content = std::fs::read_to_string(&path)
                            .map_err(|e| format!("Não foi possível ler {}: {e}", path.display()))?;
                        budget.check()?;
                        parse_classification_csv(&content, sys, &catalog_name)?
                    }
                } else {
                    return Err("Informe 'caminho' (.csv/.tsv/.xlsx) ou 'csv' inline.".to_owned());
                };

                self.apply_change(None, |project| {
                    project.classification.upsert_catalog(catalog.clone());
                    Ok(Change::new(format!(
                        "Tabela \"{}\" importada em {}: {} código(s) ({} com preço unitário).",
                        summary.catalog_name,
                        summary.system.label(),
                        summary.imported_rows,
                        summary.priced_rows
                    ))
                    .data(json!({
                        "sistema": summary.system.key(),
                        "catalogo": summary.catalog_name,
                        "codigos_importados": summary.imported_rows,
                        "codigos_com_preco": summary.priced_rows,
                        "linhas_ignoradas": summary.skipped_rows,
                    })))
                })
            }
            "cruzamento_orcamento" => {
                let sys = parse_system(args, active)?;
                let rows = self.project.classification_takeoff_bridge(sys);
                let total_brl: f64 = rows.iter().filter_map(|r| r.subtotal_brl).sum();
                let items: Vec<Value> = rows
                    .iter()
                    .map(|r| {
                        json!({
                            "codigo": r.code,
                            "titulo": r.title,
                            "tabela": r.table,
                            "tipo": r.type_key,
                            "categoria": r.category.label(),
                            "elementos": r.element_count,
                            "quantidade": round(r.quantity),
                            "unidade": r.unit,
                            "preco_unitario_brl": r.unit_price_brl.map(round),
                            "subtotal_brl": r.subtotal_brl.map(round),
                        })
                    })
                    .collect();
                Ok(ToolOutput::ok(format!(
                    "Cruzamento {} × quantitativos: {} item(ns) classificado(s), subtotal precificado R$ {:.2}.",
                    sys.label(),
                    items.len(),
                    total_brl
                ))
                .with_structured(json!({
                    "sistema": sys.key(),
                    "itens": items,
                    "subtotal_precificado_brl": round(total_brl),
                })))
            }
            "exportar_csv" | "exportar_cobie" => {
                let is_cobie = action == "exportar_cobie";
                let sys = parse_system(args, active)?;
                let default_name = if is_cobie {
                    "cobie-2-4"
                } else {
                    "classificacao-bim"
                };
                let path = match text(args, "caminho") {
                    Some(raw) => resolve_path(&raw, "csv"),
                    None => unique_path(resolve_path(default_name, "csv")),
                };
                ensure_parent(&path)?;
                let content = if is_cobie {
                    self.project.cobie_export_csv()
                } else {
                    self.project.classification_csv(sys)
                };
                std::fs::write(&path, content)
                    .map_err(|e| format!("Não foi possível salvar CSV: {e}"))?;
                Ok(ToolOutput::ok(format!(
                    "{} exportado em {}.",
                    if is_cobie { "COBie 2.4 CSV" } else { "Classificação BIM CSV" },
                    path.display()
                ))
                .with_structured(json!({ "caminho": path.display().to_string() })))
            }
            _ => Err(
                "'acao' deve ser verificar, resumo, listar_sistemas, buscar_codigos, definir_sistema, classificar, remover, propor, sugerir, revisar_proposta, importar_tabela, cruzamento_orcamento, exportar_csv ou exportar_cobie."
                    .to_owned(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::app::FloorPlanApp;

    #[test]
    fn mcp_classification_import_propose_human_review_and_budget_bridge() {
        let mut app = FloorPlanApp::new(&eframe::egui::Context::default());
        app.run_mcp_tool(
            "definir_terreno",
            &json!({ "largura": 12.0, "comprimento": 20.0 }),
        );
        app.run_mcp_tool(
            "criar_comodo",
            &json!({ "x": 1.0, "y": 1.0, "largura": 4.0, "comprimento": 3.0, "nome": "Sala" }),
        );

        // 1. Suggest NBR 15965 proposals -> remain pending until reviewed!
        let sug = app.run_mcp_tool("classificacao_bim", &json!({ "acao": "sugerir" }));
        assert!(!sug.is_error, "{}", sug.text);
        let props = sug.structured.unwrap()["propostas"]
            .as_array()
            .unwrap()
            .clone();
        assert!(!props.is_empty());

        let before = app.run_mcp_tool("classificacao_bim", &json!({ "acao": "verificar" }));
        assert_eq!(before.structured.unwrap()["elementos_classificados"], 0);

        for p in &props {
            let pid = p["id"].as_u64().unwrap();
            let rev = app.run_mcp_tool(
                "classificacao_bim",
                &json!({ "acao": "revisar_proposta", "id": pid, "decisao": "aprovar", "revisor": "Arq. Teste" }),
            );
            assert!(!rev.is_error, "{}", rev.text);
        }

        let after = app.run_mcp_tool("classificacao_bim", &json!({ "acao": "verificar" }));
        let adata = after.structured.unwrap();
        assert_eq!(adata["semaforo"], "verde");
        assert_eq!(adata["cobertura_elementos_pct"], 100.0);

        // 2. Import user SINAPI CSV and bridge with model quantities!
        let imp = app.run_mcp_tool(
            "classificacao_bim",
            &json!({
                "acao": "importar_tabela",
                "sistema": "sinapi",
                "nome": "SINAPI Teste",
                "csv": "codigo;descricao;unidade;preco\n87495;Alvenaria bloco cerâmico 14;m²;95,00\n"
            }),
        );
        assert!(!imp.is_error, "{}", imp.text);

        let wall_key = app
            .project
            .element_type_key(crate::domain::element::Element::Wall(
                app.project.walls[0].id,
            ))
            .unwrap();
        let cls = app.run_mcp_tool(
            "classificacao_bim",
            &json!({ "acao": "classificar", "sistema": "sinapi", "tipo": wall_key, "codigo": "87495" }),
        );
        assert!(!cls.is_error, "{}", cls.text);

        let bridge = app.run_mcp_tool(
            "classificacao_bim",
            &json!({ "acao": "cruzamento_orcamento", "sistema": "sinapi" }),
        );
        assert!(!bridge.is_error, "{}", bridge.text);
        assert!(
            bridge.structured.unwrap()["subtotal_precificado_brl"]
                .as_f64()
                .unwrap()
                > 1000.0
        );
    }
}
