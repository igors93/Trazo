//! What the protection layer adds to every assistant answer (roadmap M0):
//! the hypotheses Trazo held back for the person (#171) and what the action
//! made worse (#170); the building guide (#165) and the plain-language
//! review (#166) tools.

use serde_json::{Value, json};

use crate::app::FloorPlanApp;
use crate::domain::model::Project;
use crate::domain::protection::action_report::action_report;
use crate::domain::protection::guide::{building_guide, guide_text};
use crate::domain::protection::hypotheses::HypothesisProposal;
use crate::mcp::ToolOutput;

impl FloorPlanApp {
    /// Tells the assistant, in its tool answer, what Trazo did not let it
    /// change: favourable hypotheses kept for the person to confirm.
    pub(super) fn report_protection(
        &mut self,
        before: &Project,
        mut output: ToolOutput,
    ) -> ToolOutput {
        if output.is_error {
            return output;
        }
        output = self.report_action(before, output);
        let earlier = before.protection.hypotheses.proposals();
        let held: Vec<&HypothesisProposal> = self
            .project
            .protection
            .hypotheses
            .proposals()
            .iter()
            .filter(|proposal| !earlier.contains(proposal))
            .collect();
        if held.is_empty() {
            return output;
        }
        let list = held
            .iter()
            .map(|p| {
                format!(
                    "{} = {}",
                    p.key.label().to_lowercase(),
                    p.key.format(&self.project, p.value)
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        output.text.push_str(&format!(
            "\nHipótese não aplicada: {list}. Um valor mais favorável que o seguro precisa de prova e da confirmação da pessoa na janela Segurança › Hipóteses de cálculo. Explique isso a ela e peça o laudo, a nota fiscal ou a fonte do valor; não tente contornar."
        ));
        let held_json = Value::Array(
            held.iter()
                .map(|p| {
                    json!({
                        "chave": p.key.key(),
                        "valor": p.key.format(&self.project, p.value),
                        "prova_citada": p.evidence,
                    })
                })
                .collect(),
        );
        output.structured = Some(match output.structured.take() {
            Some(Value::Object(mut map)) => {
                map.insert("hipoteses_aguardando_pessoa".to_owned(), held_json);
                Value::Object(map)
            }
            Some(other) => json!({ "resultado": other, "hipoteses_aguardando_pessoa": held_json }),
            None => json!({ "hipoteses_aguardando_pessoa": held_json }),
        });
        output
    }

    /// Adds what the action made worse to the answer and shows it on screen
    /// (#170): worse checks, supporting elements removed, hypotheses changed.
    fn report_action(&mut self, before: &Project, mut output: ToolOutput) -> ToolOutput {
        let Some((summary, report_json)) = worsened_report(before, &self.project) else {
            return output;
        };
        output.text.push('\n');
        output.text.push_str(&summary);
        output.text.push_str(
            " Explique isso à pessoa em palavras simples e proponha como corrigir antes de seguir.",
        );
        output.structured = Some(match output.structured.take() {
            Some(Value::Object(mut map)) => {
                map.insert("seguranca_piorou".to_owned(), report_json);
                Value::Object(map)
            }
            Some(other) => json!({ "resultado": other, "seguranca_piorou": report_json }),
            None => json!({ "seguranca_piorou": report_json }),
        });
        // On screen too: the status bar shows it over the AI's message.
        self.edit_notice = Some(format!("IA · {summary}"));
        output
    }

    /// `guia_de_obra`: the checked house as ordered instructions to build.
    pub(super) fn tool_building_guide(&self) -> Result<ToolOutput, String> {
        let guide = building_guide(&self.project);
        let stages: Vec<Value> = guide
            .iter()
            .map(|stage| {
                json!({
                    "etapa": stage.title,
                    "passos": stage.steps,
                    "materiais": stage.materials,
                    "conferir_antes_de_concretar": stage.checklist.as_ref().map(|list| json!({
                        "titulo": list.title,
                        "elementos": list.elements,
                        "itens": list.items,
                    })),
                    "onde_um_profissional_deve_olhar": stage.professional,
                })
            })
            .collect();
        Ok(ToolOutput::ok(guide_text(&guide)).with_structured(json!({ "etapas": stages })))
    }

    /// `revisar_projeto`: the project reviewed for the family, in plain
    /// words, with what needs a professional and where to get help.
    pub(super) fn tool_review_project(&self) -> Result<ToolOutput, String> {
        use crate::domain::protection::{glossary, help, hypotheses};
        use crate::domain::verdict::{Light, safety_summary};
        let project = &self.project;
        let summary = safety_summary(project);
        let pick = |light: Light| -> Vec<Value> {
            summary
                .verdicts
                .iter()
                .filter(|v| v.light() == light)
                .map(|v| {
                    let check = v.checks.iter().find(|c| c.light == light);
                    json!({
                        "elemento": v.element,
                        "o_que_fazer": check.map(|c| c.simple.clone()),
                    })
                })
                .collect()
        };
        let red = pick(Light::Red);
        let yellow = pick(Light::Yellow);
        let contested: Vec<Value> = hypotheses::contests(project)
            .iter()
            .map(|c| json!({ "hipotese": c.key.label(), "motivo": c.reason, "o_que_fazer": c.fix }))
            .collect();
        let waiting: Vec<Value> = project
            .protection
            .hypotheses
            .proposals()
            .iter()
            .map(|p| json!({ "hipotese": p.key.label(), "valor": p.key.format(project, p.value) }))
            .collect();
        let risks = &project.protection.site_risks;
        let headline = glossary::family_summary(&summary);
        let mut text = vec![headline.clone()];
        if !red.is_empty() {
            text.push(format!(
                "{} ponto(s) vermelho(s): explique cada um à família e corrija o que puder.",
                red.len()
            ));
        }
        if !contested.is_empty() || !waiting.is_empty() {
            text.push(format!(
                "{} hipótese(s) contestada(s) e {} esperando a confirmação da pessoa: peça a prova, não contorne.",
                contested.len(),
                waiting.len()
            ));
        }
        if !risks.unanswered().is_empty() {
            text.push(format!(
                "{} pergunta(s) sobre o terreno sem resposta: faça-as à família (projeto_estrutural acao riscos_terreno).",
                risks.unanswered().len()
            ));
        }
        if !risks.risky().is_empty() || risks.unknown_existing_base() {
            text.push(
                "O terreno ou a casa existente tem risco que o Trazo não calcula: as fundações ficam paradas até um profissional avaliar."
                    .to_owned(),
            );
        }
        text.push(help::HELP_SENTENCE.to_owned());
        Ok(ToolOutput::ok(text.join("\n")).with_structured(json!({
            "resumo_para_a_familia": headline,
            "nao_construir_assim": red,
            "no_limite": yellow,
            "hipoteses_contestadas": contested,
            "hipoteses_aguardando_pessoa": waiting,
            "perguntas_do_terreno_sem_resposta": risks.unanswered().iter().map(|r| r.question()).collect::<Vec<_>>(),
            "riscos_do_terreno": risks.risky().iter().map(|r| r.danger()).collect::<Vec<_>>(),
            "base_existente_desconhecida": risks.unknown_existing_base(),
            "onde_buscar_ajuda": help::help_lines(&project.protection.help_contacts),
        })))
    }

    /// `detectar_colisoes_3d`: cross-discipline 3D clash & clearance audit (Phase 5.8).
    pub(super) fn tool_detect_clashes_3d(&self, args: &Value) -> Result<ToolOutput, String> {
        let report = if let Some(clear_cm) = args.get("folga_minima_cm").and_then(Value::as_f64) {
            let mut rules = crate::domain::clash3d::ClashRule::defaults();
            let m = (clear_cm / 100.0).clamp(0.0, 2.0);
            for rule in &mut rules {
                rule.min_clearance_m = m;
            }
            crate::domain::clash3d::detect_clashes_3d(&self.project, &rules)
        } else {
            self.project.detect_clashes_3d()
        };
        let clashes_json: Vec<Value> = report
            .clashes
            .iter()
            .map(|c| {
                json!({
                    "id": format!("C{:03}", c.id),
                    "regra": c.rule_id,
                    "severidade": c.severity.label(),
                    "disciplina_a": c.discipline_a.label(),
                    "elemento_a": c.label_a,
                    "disciplina_b": c.discipline_b.label(),
                    "elemento_b": c.label_b,
                    "centro_3d_m": c.center_3d,
                    "penetracao_cm": (c.penetration_m * 100.0 * 10.0).round() / 10.0,
                    "folga_cm": (c.distance_m * 100.0 * 10.0).round() / 10.0,
                    "resumo": c.summary,
                })
            })
            .collect();
        Ok(
            ToolOutput::ok(report.summary.clone()).with_structured(json!({
                "resumo": report.summary,
                "regras_verificadas": report.rules_checked,
                "solidos_verificados": report.solids_checked,
                "colisoes_rigidas": report.hard_count,
                "folgas_insuficientes": report.clearance_count,
                "colisoes": clashes_json,
            })),
        )
    }

    /// `design_generativo`: synthesizes & ranks layout + structural grid options (Phase 6.2).
    pub(super) fn tool_generative_design(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let mut brief = crate::domain::generative::GenerativeBrief::default_residential();
        if let Some(v) = args.get("largura_lote_m").and_then(Value::as_f64) {
            brief.lot_width_m = v.clamp(6.0, 60.0);
        }
        if let Some(v) = args.get("profundidade_lote_m").and_then(Value::as_f64) {
            brief.lot_depth_m = v.clamp(8.0, 100.0);
        }
        if let Some(v) = args.get("recuo_frontal_m").and_then(Value::as_f64) {
            brief.front_setback_m = v.clamp(0.0, 15.0);
        }
        if let Some(v) = args.get("recuo_lateral_m").and_then(Value::as_f64) {
            brief.side_setback_m = v.clamp(0.0, 8.0);
        }
        if let Some(v) = args.get("vao_maximo_m").and_then(Value::as_f64) {
            // A span too short for any layout is refused with the reason below.
            brief.max_span_m = v.min(crate::domain::generative::MAX_SPAN_LIMIT_M);
        }
        if let Some(v) = args.get("semente").and_then(Value::as_u64) {
            brief.seed = v;
        }
        if let Some(v) = args.get("quantidade").and_then(Value::as_u64) {
            brief.option_count = (v as usize).clamp(2, 8);
        }

        let run = crate::domain::generative::generate_options(&brief)?;
        let options = run.options;
        let applied_rank = args
            .get("aplicar_opcao")
            .and_then(Value::as_u64)
            .map(|r| r as usize);
        let mut applied_msg = String::new();
        if let Some(rank) = applied_rank {
            let chosen = options.iter().find(|o| o.rank == rank).ok_or_else(|| {
                format!(
                    "Opção #{rank} não encontrada (disponíveis: 1..={}).",
                    options.len()
                )
            })?;
            let previous = self.project.clone();
            self.project = chosen.project.clone();
            self.record_change(previous);
            applied_msg = format!(
                " Opção #{rank} ({}) aplicada ao projeto.",
                chosen.strategy_label
            );
        }

        let list_json: Vec<Value> = options
            .iter()
            .map(|o| {
                json!({
                    "ranking": o.rank,
                    "semente": o.seed_used,
                    "estrategia": o.strategy_label,
                    "nota": (o.metrics.overall_score * 10.0).round() / 10.0,
                    "area_construida_m2": (o.metrics.built_area_m2 * 100.0).round() / 100.0,
                    "taxa_ocupacao_pct": (o.metrics.occupancy_pct * 10.0).round() / 10.0,
                    "vao_maximo_m": (o.metrics.max_span_m * 100.0).round() / 100.0,
                    "iluminacao_pct": o.metrics.daylight_score_pct.round(),
                    "adjacencia_pct": o.metrics.adjacency_score_pct.round(),
                    "orcamento_brl": (o.metrics.estimated_cost_brl * 100.0).round() / 100.0,
                    "verdes": o.metrics.safety_green,
                    "amarelos": o.metrics.safety_yellow,
                    "vermelhos": o.metrics.safety_red,
                    "resumo": o.summary,
                })
            })
            .collect();
        let top = options.first().map(|o| o.summary.as_str()).unwrap_or("");
        let left_out_msg = if run.left_out.is_empty() {
            String::new()
        } else {
            format!(" Deixadas de fora: {}", run.left_out.join(" "))
        };
        Ok(ToolOutput::ok(format!(
            "{} opções geradas e ranqueadas. Melhor opção: {top}.{applied_msg}{left_out_msg}",
            options.len()
        ))
        .with_structured(json!({
            "opcoes": list_json,
            "opcao_aplicada": applied_rank,
            "deixadas_de_fora": run.left_out,
        })))
    }
}

/// What going from `before` to `after` makes worse, by the checks that run
/// after every edit (#170): its summary and the data the assistant reads;
/// `None` when nothing got worse. Previews of targeted edits show it too.
pub(super) fn worsened_report(before: &Project, after: &Project) -> Option<(String, Value)> {
    let report = action_report(before, after);
    if report.is_empty() {
        return None;
    }
    let worsened: Vec<Value> = report
        .worsened
        .iter()
        .map(|w| {
            json!({
                "elemento": w.element,
                "verificacao": w.check,
                "antes": w.before.map(|l| l.key()),
                "depois": w.after.key(),
                "o_que_fazer": w.simple,
            })
        })
        .collect();
    Some((
        report.summary(),
        json!({
            "verificacoes_piores": worsened,
            "elementos_removidos": report.removed,
            "hipoteses_alteradas": report.hypotheses,
        }),
    ))
}
