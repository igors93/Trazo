//! Advanced stairs and ramps (`escada_avancada`, T-26).

use serde_json::{Value, json};

use super::shapes::points_of;
use super::{Change, element_id, flag, number, optional_count, round, text, xy};
use crate::{
    app::FloorPlanApp,
    domain::{
        circulation::CirculationKind,
        codes::stairs::resolve_stair_rules,
        shafts::Shaft,
        stairs_advanced::{
            CirculationLayout, RampLayer, StairConstruction, advanced_findings,
            advanced_stair_sizing,
        },
    },
    mcp::ToolOutput,
};

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_advanced_stair(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "verificar".to_owned())
            .to_lowercase();
        let id = element_id(args, "id")?;
        let element = self
            .project
            .circulations
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or("Escada ou rampa não encontrada.")?;
        let is_stair = matches!(element.kind, CirculationKind::Stair { .. });
        let is_ramp = matches!(element.kind, CirculationKind::Ramp { .. });
        let need_stair = || {
            if is_stair {
                Ok(())
            } else {
                Err("Essa ação é para escadas.".to_owned())
            }
        };
        let need_ramp = || {
            if is_ramp {
                Ok(())
            } else {
                Err("Essa ação é para rampas.".to_owned())
            }
        };
        let set = |app: &mut Self, message: String, change: Box<dyn FnOnce(&mut crate::domain::circulation::CirculationElement)>| {
            app.apply_change(Some("A escada já era assim."), |project| {
                let target = project
                    .circulations
                    .iter_mut()
                    .find(|c| c.id == id)
                    .ok_or("Escada ou rampa não encontrada.")?;
                change(target);
                let findings = advanced_findings(project, project.circulations.iter().find(|c| c.id == id).ok_or("Escada sumiu.")?);
                let summary = if findings.is_empty() {
                    " Confere com as regras de escada da norma ativa.".to_owned()
                } else {
                    format!(
                        " Atenção: {}",
                        findings.iter().map(|f| f.message.clone()).collect::<Vec<_>>().join(" ")
                    )
                };
                Ok(Change::new(format!("{message}{summary}")))
            })
        };
        match action.as_str() {
            "leque" => {
                need_stair()?;
                let layout = CirculationLayout::Winder {
                    half_turn: flag(args, "meia_volta"),
                    winders: optional_count(args, "leques")?.map(|k| k as usize),
                    balanced: flag(args, "balanceada"),
                    turn_after: optional_count(args, "degraus_antes")?.map(|k| k as usize),
                };
                set(self, "Escada com degraus em leque.".to_owned(), Box::new(move |c| c.extras.layout = Some(layout)))
            }
            "espiral" => {
                need_stair()?;
                let layout = CirculationLayout::Spiral {
                    inner_radius_m: number(args, "raio_interno")?.unwrap_or(0.15),
                    sweep_deg: number(args, "giro_graus")?.unwrap_or(360.0),
                    clockwise: flag(args, "horario"),
                };
                set(self, "Escada espiral.".to_owned(), Box::new(move |c| c.extras.layout = Some(layout)))
            }
            "sketch" => {
                need_stair()?;
                let world = points_of(args.get("caminho").ok_or("Informe 'caminho': lista de pontos da linha de caminhamento.")?)?;
                if world.len() < 2 {
                    return Err("O caminho precisa de pelo menos 2 pontos.".to_owned());
                }
                let origin = world[0];
                let local: Vec<_> = {
                    let mut probe = element.clone();
                    probe.origin = origin;
                    world.iter().map(|p| probe.world_to_local(*p)).collect()
                };
                set(
                    self,
                    "Escada pela linha desenhada.".to_owned(),
                    Box::new(move |c| {
                        c.origin = origin;
                        c.extras.layout = Some(CirculationLayout::Sketch { path: local });
                    }),
                )
            }
            "multipavimento" => {
                need_stair()?;
                let rises: Vec<f64> = args
                    .get("alturas")
                    .and_then(Value::as_array)
                    .ok_or("Informe 'alturas': a altura de piso a piso de cada pavimento, m.")?
                    .iter()
                    .map(|v| v.as_f64().filter(|h| (1.5..=6.0).contains(h)).ok_or("Cada altura entre 1,50 e 6,00 m."))
                    .collect::<Result<_, _>>()?;
                let total: f64 = rises.iter().sum();
                set(
                    self,
                    format!("Escada por {} pavimentos ({total:.2} m), espelhos ajustados a cada pé-direito.", rises.len()),
                    Box::new(move |c| {
                        c.extras.storey_rises_m = rises;
                        if let CirculationKind::Stair { total_rise_m, .. } = &mut c.kind {
                            *total_rise_m = total;
                        }
                    }),
                )
            }
            "construcao" => {
                need_stair()?;
                let mode = text(args, "modo")
                    .and_then(|m| StairConstruction::parse(&m))
                    .ok_or("Informe 'modo': monolitica, longarinas, viga_central ou engastada.")?;
                set(self, format!("Escada {}.", mode.label().to_lowercase()), Box::new(move |c| c.extras.construction = mode))
            }
            "normal" => set(
                self,
                "Forma avançada removida.".to_owned(),
                Box::new(|c| {
                    c.extras.layout = None;
                    c.extras.storey_rises_m.clear();
                }),
            ),
            "rampa_arco" => {
                need_ramp()?;
                let radius = number(args, "raio")?.ok_or("Informe 'raio' da linha de centro, m.")?;
                let sweep = number(args, "giro_graus")?.unwrap_or(90.0);
                let clockwise = flag(args, "horario");
                set(
                    self,
                    "Rampa em arco.".to_owned(),
                    Box::new(move |c| {
                        c.extras.layout = Some(CirculationLayout::ArcRamp { radius_m: radius, sweep_deg: sweep, clockwise });
                        let length = radius * sweep.abs().to_radians();
                        if let CirculationKind::Ramp { length_m, .. } = &mut c.kind {
                            *length_m = length.max(0.5);
                        }
                    }),
                )
            }
            "camadas" => {
                need_ramp()?;
                let layers: Vec<RampLayer> = args
                    .get("camadas")
                    .and_then(Value::as_array)
                    .ok_or("Informe 'camadas': [{nome, espessura}].")?
                    .iter()
                    .map(|l| {
                        Ok(RampLayer {
                            name: l.get("nome").and_then(Value::as_str).unwrap_or("Camada").to_owned(),
                            thickness_m: l
                                .get("espessura")
                                .and_then(Value::as_f64)
                                .filter(|t| (0.0..=0.5).contains(t))
                                .ok_or("Cada camada precisa de 'espessura' entre 0 e 0,50 m.")?,
                        })
                    })
                    .collect::<Result<_, String>>()?;
                set(self, "Rampa em laje inclinada por camadas.".to_owned(), Box::new(move |c| c.extras.ramp_layers = layers))
            }
            "abrir_laje" => {
                need_stair()?;
                let (rules, _) = resolve_stair_rules(&self.project);
                let plan = element
                    .advanced_stair(&rules)
                    .ok_or("Use primeiro leque, espiral, sketch ou multipavimento.")??;
                let active = self.project.floors.active_floor_id;
                let levels = &self.project.floors.levels;
                let here = levels.iter().find(|l| Some(l.id) == active)
                    .ok_or("Selecione o pavimento da escada antes de abrir a laje.")?;
                let above = levels
                    .iter()
                    .filter(|l| l.elevation_m > here.elevation_m + 1e-6)
                    .min_by(|a, b| a.elevation_m.total_cmp(&b.elevation_m))
                    .ok_or("Não há pavimento superior para abrir a laje da escada.")?;
                let slab = here.slab_thickness_m;
                let headroom = if rules.headroom > 0.0 { rules.headroom / 1000.0 } else { 2.10 };
                let polygon = element
                    .stair_opening(&plan, slab, headroom)
                    .ok_or("A escada não passa sob a laje de cima com menos que a altura livre: não precisa de abertura.")?;
                let floor = Some(above.id);
                let name = format!("Abertura da {}", element.name);
                self.apply_change(None, |project| {
                    let shaft = project.add_shaft(Shaft { id: 0, name, outline: polygon, from_floor: floor, to_floor: floor })?;
                    Ok(Change::new(format!(
                        "Abertura {shaft} criada na laje de cima, com {headroom:.2} m de altura livre sobre os degraus."
                    )))
                })
            }
            "verificar" => {
                let (rules, _) = resolve_stair_rules(&self.project);
                let findings = advanced_findings(&self.project, &element);
                let mut data = json!({
                    "id": id,
                    "problemas": findings.iter().map(|f| json!({
                        "regra": f.rule, "valor": round(f.value), "limite": round(f.limit), "unidade": f.unit,
                        "mensagem": f.message, "sugestao": f.suggestion, "fonte": f.source,
                    })).collect::<Vec<_>>(),
                });
                let mut message = if findings.is_empty() {
                    "Sem problemas nas regras de escada da norma ativa.".to_owned()
                } else {
                    format!("{} problema(s): {}", findings.len(), findings.iter().map(|f| f.message.clone()).collect::<Vec<_>>().join(" "))
                };
                if let Some(Ok(plan)) = element.advanced_stair(&rules) {
                    data["lances"] = json!(plan.storeys.iter().map(|(n, r)| json!({ "espelhos": n, "espelho_cm": round(r * 100.0) })).collect::<Vec<_>>());
                    data["degraus"] = json!(plan.treads.iter().filter(|t| t.storey == 0).map(|t| json!({
                        "piso_linha_cm": round(t.walk_going_m * 100.0),
                        "ponta_estreita_cm": round(t.narrow_m * 100.0),
                        "leque": t.winder,
                    })).collect::<Vec<_>>());
                    data["vao_estrutural_m"] = json!(round(plan.structural_span_m()));
                    let live = 2.5;
                    if let Some(sizing) = advanced_stair_sizing(&element, &plan, live) {
                        message.push_str(&format!(
                            " {}: {} {:.0}×{:.0} cm ({}).",
                            sizing.construction.label(),
                            sizing.element,
                            sizing.section_cm.0,
                            sizing.section_cm.1,
                            sizing.note
                        ));
                        data["estrutura"] = json!({
                            "modo": sizing.construction.label(),
                            "peca": sizing.element,
                            "secao_cm": [round(sizing.section_cm.0), round(sizing.section_cm.1)],
                            "vao_m": round(sizing.span_m),
                            "md_knm": round(sizing.moment_design_knm),
                            "nota": sizing.note,
                        });
                    }
                }
                if let Some((inner, outer, length, radius)) = element.arc_ramp() {
                    data["rampa_arco"] = json!({ "comprimento_m": round(length), "raio_interno_m": round(radius), "pontos_internos": inner.len(), "pontos_externos": outer.len() });
                }
                if !element.extras.ramp_layers.is_empty()
                    && let CirculationKind::Ramp { width_m, length_m, total_rise_m, .. } = element.kind
                {
                    let sloped = (length_m * length_m + total_rise_m * total_rise_m).sqrt() * width_m;
                    data["camadas"] = json!(element.extras.ramp_layers.iter().map(|l| json!({
                        "nome": l.name, "espessura_cm": round(l.thickness_m * 100.0), "volume_m3": round(sloped * l.thickness_m),
                    })).collect::<Vec<_>>());
                }
                let geometry = element.plan_geometry();
                data["guarda_corpos_m"] = json!(round(geometry.railing_lines.iter().map(|(a, b)| a.distance(*b)).sum::<f64>()));
                if let Some((a, b)) = geometry.arrow {
                    data["sobe_de"] = xy(a);
                    data["sobe_ate"] = xy(b);
                }
                Ok(ToolOutput::ok(message).with_structured(data))
            }
            _ => Err("Informe 'acao': leque, espiral, sketch, multipavimento, construcao, normal, rampa_arco, camadas, abrir_laje ou verificar.".to_owned()),
        }
    }
}
