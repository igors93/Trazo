//! Translates comfort & performance checks (Section G / NBR 15575) into
//! Safety traffic-light verdicts (`Discipline::Architecture`).

use crate::domain::{comfort::thermal::thermal_report, model::Project};

use super::{Check, Discipline, Light, Verdict, decimal};

/// Computes NBR 15575 thermal performance verdicts for walls and roofs (#131).
///
/// Included in `safety_summary` whenever the project specifies a bioclimatic
/// zone (`project.codes.site.bioclimatic_zone.is_some()`), so projects without
/// site climate configured are not polluted with fallback-zone warnings.
pub fn comfort_verdicts(project: &Project) -> Vec<Verdict> {
    if project.codes.site.bioclimatic_zone.is_none() {
        return Vec::new();
    }
    let thermal = thermal_report(project);
    let zb = thermal.bioclimatic_zone;
    let mut verdicts = Vec::new();

    for wall in &thermal.walls {
        let mut checks = Vec::new();
        let u_util = wall.u_value_w_m2k / wall.u_limit_w_m2k.max(1e-6);
        checks.push(Check {
            name: "Transmitância térmica U".to_owned(),
            utilisation: u_util,
            light: if !wall.u_passes {
                Light::Red
            } else if u_util > 0.90 {
                Light::Yellow
            } else {
                Light::Green
            },
            simple: wall.recommendation.clone(),
            detail: format!(
                "U = {} W/(m²·K) ≤ {} W/(m²·K) (ZB {zb}, α = {}, ABNT NBR 15575-4 Tabela 11).",
                decimal(wall.u_value_w_m2k, 2),
                decimal(wall.u_limit_w_m2k, 1),
                decimal(wall.absorptance, 2),
            ),
        });
        if let Some(ct_min) = wall.ct_limit_kj_m2k {
            let ct_util = ct_min / wall.thermal_capacity_kj_m2k.max(1e-6);
            checks.push(Check {
                name: "Capacidade térmica C_T".to_owned(),
                utilisation: ct_util,
                light: if !wall.ct_passes {
                    Light::Red
                } else if ct_util > 0.95 {
                    Light::Yellow
                } else {
                    Light::Green
                },
                simple: wall.recommendation.clone(),
                detail: format!(
                    "C_T = {} kJ/(m²·K) ≥ {} kJ/(m²·K) (ZB {zb}, ABNT NBR 15575-4 Tabela 12).",
                    decimal(wall.thermal_capacity_kj_m2k, 0),
                    decimal(ct_min, 0),
                ),
            });
        }
        verdicts.push(Verdict {
            discipline: Discipline::Architecture,
            element: format!("Térmico · Parede ({})", wall.assembly_name),
            checks,
        });
    }

    for roof in &thermal.roofs {
        if roof.assumed_roof {
            continue;
        }
        let u_util = roof.u_value_w_m2k / roof.u_limit_min.max(1e-6);
        verdicts.push(Verdict {
            discipline: Discipline::Architecture,
            element: format!("Térmico · {}", roof.label),
            checks: vec![Check {
                name: "Transmitância térmica U (cobertura)".to_owned(),
                utilisation: u_util,
                light: roof.light,
                simple: roof.recommendation.clone(),
                detail: format!(
                    "U = {} W/(m²·K) · Limites ZB {zb} (α = {}): M ≤ {}, I ≤ {}, S ≤ {} (ABNT NBR 15575-5 Tabela 14 · Nível {}).",
                    decimal(roof.u_value_w_m2k, 2),
                    decimal(roof.absorptance, 2),
                    decimal(roof.u_limit_min, 2),
                    decimal(roof.u_limit_inter, 2),
                    decimal(roof.u_limit_sup, 2),
                    roof.level.label(),
                ),
            }],
        });
    }

    verdicts
}
