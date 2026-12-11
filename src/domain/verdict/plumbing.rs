//! Plumbing verdicts (section E): the pressure left at every fixture of
//! each wet room (NBR 5626) and the weight of the full water tank against
//! the load the structure was checked for.
//!
//! A pressure below the standard's least is yellow, not red: the fixture
//! works badly, nothing falls. The tank's weight is red when the structure
//! was checked for less: that one is about the slab.

use crate::domain::model::Project;
use crate::domain::plumbing::cold_water::cold_water;
use crate::domain::plumbing::network::Pressure;

use super::{Check, Discipline, Light, Verdict, decimal};

pub fn plumbing_verdicts(project: &Project) -> Vec<Verdict> {
    let mut verdicts: Vec<Verdict> = septic_verdict(project).into_iter().collect();
    verdicts.extend(hot_water_verdicts(project));
    verdicts.extend(sewage_verdict(project));
    verdicts.extend(rainwater_verdict(project));
    verdicts.extend(hydrant_verdict(project));
    verdicts.extend(network_verdicts(project));
    let Some(cold) = cold_water(project) else {
        return verdicts;
    };
    let network = &cold.network;
    for (index, group) in network.groups.iter().enumerate() {
        let checks: Vec<Check> = network
            .outlets
            .iter()
            .filter(|o| o.path.last().is_some_and(|p| network.pipes[*p].group == index))
            .map(|outlet| {
                let target = outlet.target_m(network.min_m);
                let utilisation = if outlet.pressure_m > 0.0 {
                    target / outlet.pressure_m
                } else {
                    f64::INFINITY
                };
                let simple = match outlet.state {
                    Pressure::Good => format!(
                        "A água chega com {} m de pressão.",
                        decimal(outlet.pressure_m, 2)
                    ),
                    Pressure::Weak => format!(
                        "O chuveiro funciona, mas fraco ({} m; bom a partir de {} m): suba a caixa-d'água para {} m do piso antes de fazer a base dela.",
                        decimal(outlet.pressure_m, 2),
                        decimal(target, 1),
                        decimal(cold.comfort_base_m, 2)
                    ),
                    Pressure::Low => format!(
                        "A água chega fraca demais ({} m, abaixo do mínimo da NBR 5626): suba a caixa-d'água para {} m do piso antes de fazer a base dela, ou use um pressurizador.",
                        decimal(outlet.pressure_m.max(0.0), 2),
                        decimal(cold.needed_base_m, 2)
                    ),
                };
                Check {
                    name: format!("Pressão · {}", outlet.fixture.label()),
                    utilisation,
                    light: if outlet.state == Pressure::Good {
                        Light::Green
                    } else {
                        Light::Yellow
                    },
                    simple,
                    detail: format!(
                        "Desnível da base da caixa ({} m) ao ponto ({} m) = {} m; perdas nos tubos e conexões = {} m; pressão dinâmica = {} m (mínimo NBR 5626 = {} m).",
                        decimal(network.source.z, 2),
                        decimal(outlet.node.z, 2),
                        decimal(outlet.static_m, 2),
                        decimal(outlet.loss_m, 2),
                        decimal(outlet.pressure_m, 2),
                        decimal(network.min_m, 2)
                    ),
                }
            })
            .collect();
        if checks.is_empty() {
            continue;
        }
        verdicts.push(Verdict {
            discipline: Discipline::Plumbing,
            element: match &group.room {
                Some(room) => format!("Água fria · {room}"),
                None => format!("Água fria · {}", group.label),
            },
            checks,
        });
    }
    if let Some(check) = crate::domain::plumbing::cold_water::tank_weight(
        project,
        cold.reserve_l,
        cold.tank_l,
        cold.tank_full_kn,
    ) {
        let short = check.short;
        verdicts.push(Verdict {
            discipline: Discipline::Plumbing,
            element: "Caixa-d'água".to_owned(),
            checks: vec![Check {
                name: "Peso na estrutura".to_owned(),
                utilisation: check.utilisation,
                light: if short { Light::Red } else { Light::Green },
                simple: check.message,
                detail: format!(
                    "{} morador(es) × {} L/dia × {} dia(s) = {} L → caixa comercial de {} L; peso cheia = água + 1,0 kN de caixa e conexões.",
                    cold.residents,
                    decimal(cold.per_person_l, 0),
                    decimal(cold.reserve_days, 1),
                    decimal(cold.reserve_l, 0),
                    decimal(cold.tank_l, 0)
                ),
            }],
        });
    }
    verdicts
}

/// The septic tank and the soakaway (NBR 7229, NBR 13969): the distances
/// the norm asks are red when broken; an absorption rate nobody measured is
/// yellow, because the percolation test decides the soakaway's size.
fn septic_verdict(project: &Project) -> Option<Verdict> {
    use crate::domain::plumbing::septic::{
        AbsorptionSource, MAX_SOAKAWAY_DEPTH_M, WATER_TABLE_CLEARANCE_M, septic_design,
    };
    let design = septic_design(project)?;
    let mut checks = vec![Check {
        name: "Tamanho do tanque".to_owned(),
        utilisation: 0.0,
        light: Light::Green,
        simple: format!(
            "Tanque séptico de {} L úteis para {} pessoa(s): cilíndrico (anéis) de {} m de diâmetro com {} m de água, ou retangular de {} × {} m com {} m de água.",
            decimal(design.volume_l, 0),
            design.people,
            decimal(design.diameter_m, 2),
            decimal(design.cylinder_depth_m, 2),
            decimal(design.length_m, 2),
            decimal(design.width_m, 2),
            decimal(design.depth_m, 2)
        ),
        detail: format!(
            "NBR 7229: V = 1000 + N·(C·T + K·Lf); N = {}, C = {} L/dia, T = {} dia, K = {} dias, Lf = 1 L/dia → {} L. Profundidade útil de {} a {} m (Tabela 4); largura mínima 0,80 m, comprimento 2 a 4 vezes a largura.",
            design.people,
            decimal(design.per_person_l, 0),
            decimal(design.detention_days, 2),
            decimal(design.sludge_k_days, 0),
            decimal(design.volume_l, 0),
            decimal(design.depth_m, 2),
            decimal(design.max_depth_m, 2)
        ),
    }];
    if design.placed {
        for distance in &design.distances {
            let utilisation = distance.needed_m / distance.distance_m.max(1e-9);
            let light = if !distance.ok() {
                Light::Red
            } else if !distance.comfortable() {
                Light::Yellow
            } else {
                Light::from_utilisation(utilisation)
            };
            let simple = if !distance.ok() {
                format!(
                    "O {} fica a {} m da {}: a norma pede pelo menos {} m. Mude o lugar dele.",
                    distance.element,
                    decimal(distance.distance_m, 2),
                    distance.to,
                    decimal(distance.normative_m, 2)
                )
            } else if !distance.comfortable() {
                format!(
                    "O {} fica a {} m da {}: atende a norma, mas em solo colapsível o Trazo pede {} m para a água não chegar às fundações. Afaste-o se puder, ou apoie as fundações vizinhas em brocas.",
                    distance.element,
                    decimal(distance.distance_m, 2),
                    distance.to,
                    decimal(distance.needed_m, 2)
                )
            } else {
                format!(
                    "O {} fica a {} m da {} (mínimo {} m).",
                    distance.element,
                    decimal(distance.distance_m, 2),
                    distance.to,
                    decimal(distance.needed_m, 2)
                )
            };
            checks.push(Check {
                name: format!("Distância · {} → {}", distance.element, distance.to),
                utilisation: if distance.ok() {
                    utilisation.min(1.0)
                } else {
                    utilisation
                },
                light,
                simple,
                detail: "NBR 7229 §5.1: 1,50 m de construções, divisas, sumidouros e ramal de água; 3,0 m de árvores e da rede pública de água; 15 m de poços e corpos d'água. Medido da face externa do tanque cilíndrico e do sumidouro (paredes de 10 cm).".to_owned(),
            });
        }
    } else {
        checks.push(Check {
            name: "Posição".to_owned(),
            utilisation: 1.0,
            light: Light::Yellow,
            simple: "Marque onde ficam o tanque séptico e o sumidouro (projeto_hidraulico → configurar_fossa) para o Trazo conferir as distâncias da norma.".to_owned(),
            detail: "Sem posição, as distâncias a construções, divisas e entre o tanque e o sumidouro não são conferidas.".to_owned(),
        });
    }
    let depth_ratio = design.soakaway_height_m / MAX_SOAKAWAY_DEPTH_M;
    let tested = design.absorption_source == AbsorptionSource::Tested;
    checks.push(Check {
        name: "Sumidouro".to_owned(),
        utilisation: depth_ratio,
        light: if !tested && depth_ratio <= 1.0 + 1e-9 {
            Light::Yellow
        } else {
            Light::from_utilisation(depth_ratio)
        },
        simple: if depth_ratio > 1.0 + 1e-9 {
            format!(
                "{} sumidouro(s) de {} m de diâmetro precisariam de {} m de altura útil: fundo demais para cavar. Use mais sumidouros, um diâmetro maior ou valas de infiltração, e faça o teste de infiltração.",
                design.soakaway_count,
                decimal(design.soakaway_diameter_m, 2),
                decimal(design.soakaway_height_m, 1)
            )
        } else if tested {
            format!(
                "{} sumidouro(s) de {} m de diâmetro com {} m de altura útil abaixo da entrada (escavação de {} m).",
                design.soakaway_count,
                decimal(design.soakaway_diameter_m, 2),
                decimal(design.soakaway_height_m, 1),
                decimal(design.soakaway_depth_m, 1)
            )
        } else {
            format!(
                "Estimativa: {} sumidouro(s) de {} m de diâmetro com {} m de altura útil (escavação de {} m). A taxa de infiltração ({} L/m²·dia) não foi medida: faça o teste de infiltração no lugar do sumidouro antes de cavar.",
                design.soakaway_count,
                decimal(design.soakaway_diameter_m, 2),
                decimal(design.soakaway_height_m, 1),
                decimal(design.soakaway_depth_m, 1),
                decimal(design.absorption_l_m2_day, 0)
            )
        },
        detail: format!(
            "Q = {} L/dia; TAS = {} L/m²·dia → A = Q/TAS = {} m²; por sumidouro A = π·D²/4 + π·D·H (NBR 13969). Fundo a pelo menos {} m acima do lençol; 20 m de poços.",
            decimal(design.daily_l, 0),
            decimal(design.absorption_l_m2_day, 0),
            decimal(design.area_needed_m2, 1),
            decimal(WATER_TABLE_CLEARANCE_M, 2)
        ),
    });
    if let Some(water) = design.water_table_m {
        let needed = design.soakaway_depth_m + WATER_TABLE_CLEARANCE_M;
        checks.push(Check::new(
            "Lençol freático",
            needed / water.max(1e-9),
            format!(
                "O fundo do sumidouro ({} m) precisa ficar {} m acima do lençol ({} m).",
                decimal(design.soakaway_depth_m, 1),
                decimal(WATER_TABLE_CLEARANCE_M, 1),
                decimal(water, 1)
            ),
            "NBR 13969: distância mínima de 1,50 m entre o fundo do sumidouro e o nível máximo do lençol freático.".to_owned(),
        ));
    }
    Some(Verdict {
        discipline: Discipline::Plumbing,
        element: "Fossa séptica e sumidouro".to_owned(),
        checks,
    })
}

/// Hot water (#119): each electric shower's outlet in the electrical design
/// and the pressure left at the hot taps. A shower without its own outlet is
/// yellow (the design is incomplete); an outlet too weak for the shower is
/// red: its wire and breaker would come out too small and heat up.
fn hot_water_verdicts(project: &Project) -> Vec<Verdict> {
    use crate::domain::plumbing::hot_water::{SHOWER_MIN_POWER_W, hot_water};
    let Some(hot) = hot_water(project) else {
        return Vec::new();
    };
    let mut verdicts = Vec::new();
    if hot.electrical_design {
        for shower in &hot.showers {
            let (light, utilisation, simple) = match shower.outlet_va {
                None => (
                    Light::Yellow,
                    1.0,
                    format!(
                        "O chuveiro não tem tomada de uso específico no projeto elétrico: gere os pontos elétricos para ele ganhar circuito próprio (cerca de {} W).",
                        decimal(hot.shower_power_w, 0)
                    ),
                ),
                Some(va) if va + 1e-6 < SHOWER_MIN_POWER_W => (
                    Light::Red,
                    SHOWER_MIN_POWER_W / va.max(1.0),
                    format!(
                        "A tomada do chuveiro tem {} VA, mas um chuveiro elétrico pede pelo menos {} W: corrija a potência para o fio e o disjuntor saírem certos.",
                        decimal(va, 0),
                        decimal(SHOWER_MIN_POWER_W, 0)
                    ),
                ),
                Some(va) => (
                    Light::Green,
                    SHOWER_MIN_POWER_W / va.max(1.0),
                    format!("Tomada própria de {} VA para o chuveiro.", decimal(va, 0)),
                ),
            };
            verdicts.push(Verdict {
                discipline: Discipline::Plumbing,
                element: match &shower.room {
                    Some(room) => format!("Chuveiro elétrico · {room}"),
                    None => "Chuveiro elétrico".to_owned(),
                },
                checks: vec![Check {
                    name: "Tomada de uso específico".to_owned(),
                    utilisation,
                    light,
                    simple,
                    detail: format!(
                        "NBR 5410: aparelho de mais de 10 A em circuito próprio; chuveiro de referência {} W.",
                        decimal(hot.shower_power_w, 0)
                    ),
                }],
            });
        }
    }
    if let Some(network) = &hot.network {
        let checks: Vec<Check> = network
            .outlets
            .iter()
            .map(|outlet| Check {
                name: format!("Água quente · {}", outlet.fixture.label()),
                utilisation: if outlet.pressure_m > 0.0 {
                    outlet.target_m(network.min_m) / outlet.pressure_m
                } else {
                    f64::INFINITY
                },
                light: if outlet.state == Pressure::Good {
                    Light::Green
                } else {
                    Light::Yellow
                },
                simple: format!(
                    "A água quente chega com {} m de pressão ({}).",
                    decimal(outlet.pressure_m.max(0.0), 2),
                    outlet.state.label()
                ),
                detail: format!(
                    "Desnível = {} m; perdas = {} m; pressão dinâmica = {} m (mínimo NBR 5626 = {} m).",
                    decimal(outlet.static_m, 2),
                    decimal(outlet.loss_m, 2),
                    decimal(outlet.pressure_m, 2),
                    decimal(network.min_m, 2)
                ),
            })
            .collect();
        if !checks.is_empty() {
            verdicts.push(Verdict {
                discipline: Discipline::Plumbing,
                element: format!("Água quente · {}", hot.heater.label()),
                checks,
            });
        }
    }
    verdicts
}

/// Sewage (#120): the main's capacity in drainage units and the depth of
/// the inspection boxes. A box deeper than a metre is yellow: it needs a
/// manhole, nothing falls.
fn sewage_verdict(project: &Project) -> Option<Verdict> {
    use crate::domain::plumbing::sewage::{DeviceKind, MAX_BOX_DEPTH_M, sewage};
    let design = sewage(project)?;
    let mut checks = vec![Check::new(
        "Capacidade do coletor",
        design.total_uhc / design.main_capacity_uhc.max(1e-9),
        format!(
            "Coletor DN {} leva {} UHC; a casa tem {} UHC.",
            decimal(design.main_dn, 0),
            decimal(design.main_capacity_uhc, 0),
            decimal(design.total_uhc, 0)
        ),
        "NBR 8160 Tabela 7: capacidade do subcoletor e do coletor predial pela declividade."
            .to_owned(),
    )];
    let deepest = design
        .devices
        .iter()
        .filter(|d| d.kind == DeviceKind::InspectionBox)
        .filter_map(|d| d.depth_m.map(|z| (d.label.clone(), z)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((label, depth)) = deepest {
        let deep = depth > MAX_BOX_DEPTH_M + 1e-6;
        checks.push(Check {
            name: "Profundidade das caixas".to_owned(),
            utilisation: depth / MAX_BOX_DEPTH_M,
            light: if deep { Light::Yellow } else { Light::Green },
            simple: if deep {
                format!(
                    "A {label} fica a {} m: acima de {} m é poço de visita, não caixa de inspeção.",
                    decimal(depth, 2),
                    decimal(MAX_BOX_DEPTH_M, 2)
                )
            } else {
                format!(
                    "A caixa mais funda ({label}) fica a {} m.",
                    decimal(depth, 2)
                )
            },
            detail: "Caixas de inspeção de 60 × 60 cm até 1,00 m de profundidade (NBR 8160)."
                .to_owned(),
        });
    }
    if design.max_trap_dist_m > 0.0 {
        checks.push(Check::new(
            "Distância desconector-ventilação",
            design.max_trap_dist_m / design.max_trap_allowed_m.max(1e-6),
            format!(
                "Ramal máx. {} m (limite {} m pela NBR 8160 Tabela 1; tubo de queda DN {} · ventilação DN {}).",
                decimal(design.max_trap_dist_m, 2),
                decimal(design.max_trap_allowed_m, 2),
                decimal(design.stack_dn, 0),
                decimal(design.vent_stack_dn, 0),
            ),
            "NBR 8160 Tabelas 1, 2 e 6: desconector, coluna de ventilação e tubo de queda."
                .to_owned(),
        ));
    }
    Some(Verdict {
        discipline: Discipline::Plumbing,
        element: "Esgoto".to_owned(),
        checks,
    })
}

/// Rainwater (#122): a roof over the neighbour's lot is red (Código Civil,
/// art. 1.300); an eave next to the boundary, a roof draining into a pool
/// and too few downpipes are yellow. Only drawn roofs are judged: without
/// one, the slab's estimate is in the report and on the sheet, not here.
fn rainwater_verdict(project: &Project) -> Option<Verdict> {
    use crate::domain::plumbing::rainwater::rainwater;
    let rain = rainwater(project)?;
    if rain.flat_slab {
        return None;
    }
    let mut checks = Vec::new();
    for name in &rain.over_boundary {
        checks.push(Check::fail(
            "Água no vizinho",
            format!("{name} fica sobre o lote do vizinho: recue o beiral para dentro do seu lote. A lei proíbe a água do telhado cair no terreno dele."),
            "Código Civil, art. 1.300: o proprietário construirá de maneira que o seu prédio não despeje águas, diretamente, sobre o prédio vizinho.".to_owned(),
        ));
    }
    for name in &rain.onto_neighbour {
        checks.push(Check {
            name: "Beiral na divisa".to_owned(),
            utilisation: 1.0,
            light: Light::Yellow,
            simple: format!("{name} fica junto da divisa: a calha é obrigatória e a descida despeja no seu lote."),
            detail: "Código Civil, art. 1.300.".to_owned(),
        });
    }
    for name in &rain.into_pool {
        checks.push(Check {
            name: "Água na piscina".to_owned(),
            utilisation: 1.0,
            light: Light::Yellow,
            simple: format!("{name} despeja perto da piscina: leve a descida para longe dela."),
            detail:
                "A água do telhado traz folhas e sujeira e desequilibra o tratamento da piscina."
                    .to_owned(),
        });
    }
    for gutter in &rain.gutters {
        let short = !rain.flat_slab && gutter.downpipes_needed > gutter.downpipes.len();
        checks.push(Check {
            name: format!("Calha · {}", gutter.roof),
            utilisation: gutter.downpipes_needed as f64 / gutter.downpipes.len().max(1) as f64,
            light: if short { Light::Yellow } else { Light::Green },
            simple: if short {
                format!(
                    "Para {} mm/h, esta calha precisa de {} descida(s) de {} mm; a planta tem {}.",
                    decimal(rain.intensity_mm_h, 0),
                    gutter.downpipes_needed,
                    decimal(gutter.downpipe_mm, 0),
                    gutter.downpipes.len()
                )
            } else {
                format!(
                    "Calha de {} mm com {} descida(s) de {} mm para {} L/min.",
                    decimal(gutter.gutter_mm, 0),
                    gutter.downpipes_needed,
                    decimal(gutter.downpipe_mm, 0),
                    decimal(gutter.flow_l_min, 0)
                )
            },
            detail: format!(
                "NBR 10844: Q = I·A/60 = {}·{}/60; calha semicircular a 0,5 % (Manning) e condutor pela Figura 3.",
                decimal(rain.intensity_mm_h, 0),
                decimal(gutter.area_m2, 1)
            ),
        });
    }
    // The horizontal collector only exists when gutters and downpipes bring
    // water to it; a roof with no gutter has nothing to check here.
    if !rain.gutters.is_empty() && rain.horizontal_drain_mm > 0.0 {
        checks.push(horizontal_drain_check(&rain));
    }
    (!checks.is_empty()).then(|| Verdict {
        discipline: Discipline::Plumbing,
        element: "Águas pluviais".to_owned(),
        checks,
    })
}

/// NBR 10844 §5.5: the horizontal rainwater collector runs at most 2/3 full.
fn horizontal_drain_check(rain: &crate::domain::plumbing::rainwater::Rainwater) -> Check {
    Check::new(
        "Condutor horizontal pluvial (<= 2/3 cheio)",
        rain.horizontal_fill_ratio / (2.0 / 3.0),
        format!(
            "Coletor horizontal DN {} a {:.1}% com lâmina {:.0}% (v = {} m/s).",
            decimal(rain.horizontal_drain_mm, 0),
            rain.horizontal_slope * 100.0,
            rain.horizontal_fill_ratio * 100.0,
            decimal(rain.horizontal_velocity_m_s, 2),
        ),
        "NBR 10844 §5.5: escoamento por Manning mantendo lâmina máxima de 2/3 (66,7%) do diâmetro."
            .to_owned(),
    )
}

/// How close the nozzles come to the limits: the minimum over the pressure
/// at the worst hydrant, or the pressure at the best one over the maximum.
fn hydrant_pressure_ratio(fire: &crate::domain::plumbing::hydrant::HydrantDesign) -> f64 {
    let short = if fire.worst_available_mca > 1e-9 {
        fire.nozzle_head_mca / fire.worst_available_mca
    } else {
        f64::INFINITY
    };
    short.max(fire.best_available_mca / fire.max_nozzle_head_limit.max(1e-6))
}

fn hydrant_pressure_text(fire: &crate::domain::plumbing::hydrant::HydrantDesign) -> String {
    let source = match fire.pump_head_mca {
        Some(pump) => format!("reserva e bomba de {} mca", decimal(pump, 1)),
        None => "só a reserva, sem bomba".to_owned(),
    };
    let mut text = format!(
        "{} = {:.0} L/min · chegam {} mca ao esguicho de {}, o mais desfavorável ({source}); a IT-22 pede de {:.0} a {:.0} mca.",
        crate::domain::plumbing::hydrant::jets_text(fire.jets),
        fire.design_flow_l_min,
        decimal(fire.worst_available_mca, 1),
        fire.worst_hydrant,
        fire.nozzle_head_mca,
        fire.max_nozzle_head_limit
    );
    if fire.worst_available_mca < fire.nozzle_head_mca {
        text.push_str(&format!(
            " Faltam {} mca: preveja bomba de incêndio.",
            decimal(fire.nozzle_head_mca - fire.worst_available_mca, 1)
        ));
    } else if fire.best_available_mca > fire.max_nozzle_head_limit {
        text.push_str(&format!(
            " No {} chegam {} mca: preveja válvula redutora.",
            fire.best_hydrant,
            decimal(fire.best_available_mca, 1)
        ));
    }
    text
}

fn hydrant_verdict(project: &Project) -> Option<Verdict> {
    let fire = crate::domain::plumbing::hydrant::hydrant_design(project)?;
    let mut checks = vec![
        Check::new(
            "Velocidade nos tubos de incêndio",
            fire.velocity_m_s / fire.max_speed_limit.max(1e-6),
            format!(
                "Tipo {} · RTI {:.0} m³ · DN {:.0} ({}, v = {} m/s, máx. {:.1} m/s).",
                fire.system_type,
                fire.reserve_m3,
                fire.main_dn_mm,
                fire.pipe_material,
                decimal(fire.velocity_m_s, 2),
                fire.max_speed_limit
            ),
            "CBPMESP IT-22/2025 Tabelas 1, 2, 3 e item 4.8.12.".to_owned(),
        ),
        // The pressure that reaches the nozzles, not the table's own
        // value against its maximum (review 10.2).
        Check::new(
            "Pressão disponível no esguicho",
            hydrant_pressure_ratio(&fire),
            hydrant_pressure_text(&fire),
            "CBPMESP IT-22/2025 itens 4.8.3, 4.8.8 e Hazen-Williams 4.8.10.2.".to_owned(),
        ),
        // The jets the rule asks for need as many hydrants (review 10.1).
        Check::new(
            "Jatos simultâneos exigidos",
            f64::from(fire.required_jets) / (fire.hydrant_count.max(1) as f64),
            format!(
                "{} hidrante(s) para os {} jatos simultâneos da IT-22.",
                fire.hydrant_count, fire.required_jets
            ),
            "CBPMESP IT-22/2025: jatos simultâneos mais desfavoráveis do sistema.".to_owned(),
        ),
    ];
    if !fire.speed_ok {
        checks[0].light = Light::Red;
    }
    if !fire.pressure_ok || !fire.nozzle_head_ok {
        checks[1].light = Light::Red;
    }
    if fire.hydrant_count < fire.required_jets as usize {
        checks[2].light = Light::Red;
    }
    Some(Verdict {
        discipline: Discipline::Plumbing,
        element: "Incêndio · Hidrantes (IT-22)".to_owned(),
        checks,
    })
}

/// A check built from the network's findings of some kinds: red with an
/// error, yellow with a warning, green with none.
fn issue_check(
    name: &str,
    issues: &[&crate::domain::plumbing::connectivity::NetworkIssue],
    ok_simple: String,
    standard: &str,
) -> Check {
    use crate::domain::plumbing::topology::TopologySeverity;
    let errors = issues
        .iter()
        .filter(|i| i.severity == TopologySeverity::Error)
        .count();
    let light = if errors > 0 {
        Light::Red
    } else if issues.is_empty() {
        Light::Green
    } else {
        Light::Yellow
    };
    let simple = match issues.first() {
        None => ok_simple,
        Some(first) if issues.len() == 1 => first.message.clone(),
        Some(first) => format!(
            "{} (e mais {}).",
            first.message.trim_end_matches('.'),
            issues.len() - 1
        ),
    };
    let mut detail: Vec<String> = issues.iter().map(|i| i.message.clone()).collect();
    detail.push(standard.to_owned());
    Check {
        name: name.to_owned(),
        utilisation: match light {
            Light::Red => f64::INFINITY,
            Light::Yellow => 0.95,
            Light::Green => 0.30,
        },
        light,
        simple,
        detail: detail.join(" "),
    }
}

/// The connected 3D network (T-39): per system its continuity, its
/// connections and (gravity lines) its falls and diameters; each pump sized
/// for what it drives; the reservoirs against the reserve.
fn network_verdicts(project: &Project) -> Vec<Verdict> {
    use crate::domain::plumbing::connectivity::{IssueKind as K, network_analysis};
    let analysis = network_analysis(project);
    if analysis.pipes.is_empty() && project.plumbing.equipment.is_empty() {
        return Vec::new();
    }
    let mut verdicts = Vec::new();
    let mut systems: Vec<_> = analysis.components.iter().map(|c| c.system).collect();
    systems.sort();
    systems.dedup();
    for system in systems {
        let of = |kinds: &[K]| -> Vec<&crate::domain::plumbing::connectivity::NetworkIssue> {
            analysis
                .issues
                .iter()
                .filter(|i| i.system == system && kinds.contains(&i.kind))
                .collect()
        };
        let networks: Vec<_> = analysis
            .components
            .iter()
            .filter(|c| c.system == system)
            .collect();
        let length: f64 = networks.iter().map(|c| c.length_m).sum();
        let runs: usize = networks.iter().map(|c| c.runs.len()).sum();
        let fittings = analysis
            .fittings
            .iter()
            .filter(|f| f.system == system)
            .count();
        let mut checks = vec![
            issue_check(
                "Continuidade da rede",
                &of(&[K::OpenEnd, K::NoSource, K::NoOutfall]),
                format!(
                    "{runs} trecho(s), {} m em {} rede(s), sem pontas abertas e com {}.",
                    decimal(length, 1),
                    networks.len(),
                    if system.is_gravity() {
                        "destino"
                    } else {
                        "alimentação"
                    }
                ),
                "Topologia por união de componentes dos trechos que compartilham nós (tolerância 3 cm).",
            ),
            issue_check(
                "Ligações e conexões",
                &of(&[
                    K::CrossConnection,
                    K::MidRunJoin,
                    K::CrowdedNode,
                    K::SharpTurn,
                    K::EquipmentLoose,
                ]),
                format!("{fittings} conexão(ões) derivada(s) da geometria, sem ligações cruzadas."),
                "Conexão cruzada proibida pela NBR 5626; conexões comerciais até 4 vias.",
            ),
        ];
        if system.is_gravity() {
            checks.push(issue_check(
                "Caimento e diâmetros",
                &of(&[K::ReverseSlope, K::LowSlope, K::DownstreamReduction]),
                "Caimentos acima do mínimo e diâmetros que não diminuem a jusante.".to_owned(),
                "NBR 8160 §4.2.3.2 (2 % até DN 75, 1 % a partir de DN 100) e NBR 10844 (0,5 %).",
            ));
        }
        verdicts.push(Verdict {
            discipline: Discipline::Plumbing,
            element: format!("Rede 3D · {}", system.label()),
            checks,
        });
    }
    for pump in &analysis.pumps {
        let of = |kinds: &[K]| -> Vec<&crate::domain::plumbing::connectivity::NetworkIssue> {
            analysis
                .issues
                .iter()
                .filter(|i| i.equipment_id == Some(pump.equipment_id) && kinds.contains(&i.kind))
                .collect()
        };
        let sizing = format!(
            "Precisa de {} m a {} L/s: {} kW no eixo{}.",
            decimal(pump.total_head_m, 1),
            decimal(pump.flow_l_s, 2),
            decimal(pump.power_kw, 2),
            pump.motor_cv.map_or_else(String::new, |cv| format!(
                ", motor de {} cv",
                decimal(cv, 2)
            ))
        );
        let detail = format!(
            "Vazão: {}. Desnível {} m + perdas {} m = {} m. {}",
            pump.flow_basis,
            decimal(pump.static_head_m, 2),
            decimal(pump.friction_m, 2),
            decimal(pump.total_head_m, 2),
            pump.notes.join(" ")
        );
        let head = match pump.utilisation {
            Some(u) => Check::new("Altura manométrica e vazão", u, sizing, detail),
            None => Check {
                name: "Altura manométrica e vazão".to_owned(),
                utilisation: 0.5,
                light: Light::Green,
                simple: format!(
                    "{sizing} Informe a curva do fabricante para conferir a bomba escolhida."
                ),
                detail,
            },
        };
        verdicts.push(Verdict {
            discipline: Discipline::Plumbing,
            element: format!("Bomba · {}", pump.label),
            checks: vec![
                head,
                issue_check(
                    "Válvulas da bomba",
                    &of(&[K::PumpWithoutCheckValve, K::PumpWithoutGateValve]),
                    "Válvula de retenção no recalque e registros de gaveta para manutenção.".to_owned(),
                    "Registros e retenção na instalação elevatória (NBR 5626).",
                ),
                issue_check(
                    "Sucção, reserva e tubo",
                    &of(&[K::PumpFromMains, K::PumpWithoutReserve, K::PumpPipeSmall]),
                    "Sucção em reservatório inferior, bomba reserva e recalque no diâmetro de Forchheimer.".to_owned(),
                    "NBR 5626 (bombas e reservação); Forchheimer D = 1,3·√Q·X^¼.",
                ),
            ],
        });
    }
    if let Some(r) = &analysis.reservoir {
        let of = |kinds: &[K]| -> Vec<&crate::domain::plumbing::connectivity::NetworkIssue> {
            analysis
                .issues
                .iter()
                .filter(|i| kinds.contains(&i.kind))
                .collect()
        };
        verdicts.push(Verdict {
            discipline: Discipline::Plumbing,
            element: "Reservatórios do modelo".to_owned(),
            checks: vec![
                Check::new(
                    "Volume reservado",
                    r.utilisation,
                    format!(
                        "Os reservatórios guardam {} L ({} L em cima, {} L embaixo) para {} L necessários.",
                        decimal(r.provided_l, 0),
                        decimal(r.upper_l, 0),
                        decimal(r.lower_l, 0),
                        decimal(r.required_l, 0)
                    ),
                    format!(
                        "Consumo {} L (NBR 5626, moradores × consumo × dias de reserva) + reserva de incêndio {} L (IT-22).",
                        decimal(r.drinking_required_l, 0),
                        decimal(r.fire_required_l, 0)
                    ),
                ),
                issue_check(
                    "Recalque e registros",
                    &of(&[K::LowerTankWithoutPump, K::TankWithoutValve, K::ReservoirNoVolume]),
                    "Cisterna com bomba de recalque e registros nas saídas.".to_owned(),
                    "NBR 5626: registros nas saídas dos reservatórios.",
                ),
            ],
        });
    }
    verdicts
}
