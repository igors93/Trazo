//! Power cable trays (*eletrocalhas*, T-40): which circuits each one carries,
//! how full it is, and the grouping factor those circuits take.
//!
//! A tray is a [`Run`] of kind `CableTray`. It is a power tray when its
//! system names the power installation ("Elétrica", "Força", "Energia",
//! "Iluminação") or when circuits were assigned to it; every other tray is
//! left to structured cabling ([`crate::domain::telecom`]), so power and data
//! never share a pathway by accident.
//!
//! The circuits a tray carries are those assigned to it (`circuitos`), or,
//! with none assigned, every circuit whose 3D route ([`super::routes`]) runs
//! along it: parallel, at the tray's height, within its width plus 30 cm,
//! for at least half a metre. Circuits bunched in one tray heat each other:
//! their conductors' capacity is multiplied by the grouping factor of ABNT
//! NBR 5410 Tabela 42 for that many circuits, and the load schedule raises
//! a wire until the corrected capacity holds its breaker (§5.3.4.1,
//! `Ib ≤ In ≤ Iz`). The fill is the conductors' outside area over the tray's
//! section; NBR 5410 sets no figure for trays, so Trazo keeps 40 % (the
//! limit it sets for conduits with three or more conductors, §6.2.11.1.6),
//! a design assumption the report states.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::domain::conduits::wire_diameter_mm;
use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::runs::{Run, RunGeom, RunKind};

use super::{LoadSchedule, WIRE_CAPACITY};

/// Fill Trazo keeps in a power tray when none is given, percent.
pub const DEFAULT_TRAY_FILL_PERCENT: f64 = 40.0;
/// A route leg this far beside a tray (beyond its half width) runs in it, m.
const LATERAL_TOL_M: f64 = 0.30;
/// …and this far above or below its axis, m.
const VERTICAL_TOL_M: f64 = 0.60;
/// Least length along a tray for a circuit to count as carried, m.
const MIN_SHARED_M: f64 = 0.5;

/// How the cables lie in the tray (NBR 5410 Tabela 42 reference).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayArrangement {
    /// Bunched (*em feixe*), the usual case in a tray: reference 1.
    #[default]
    Bunched,
    /// One layer on a perforated tray: reference 4.
    SingleLayerPerforated,
    /// One layer on a solid tray (or on a wall): reference 2.
    SingleLayerSolid,
}

impl TrayArrangement {
    pub const ALL: [TrayArrangement; 3] = [
        TrayArrangement::Bunched,
        TrayArrangement::SingleLayerPerforated,
        TrayArrangement::SingleLayerSolid,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Bunched => "feixe",
            Self::SingleLayerPerforated => "camada_perfurada",
            Self::SingleLayerSolid => "camada_lisa",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bunched => "Em feixe",
            Self::SingleLayerPerforated => "Camada única, bandeja perfurada",
            Self::SingleLayerSolid => "Camada única, bandeja lisa",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        let key = raw.trim().to_lowercase();
        Self::ALL.into_iter().find(|a| a.key() == key)
    }
}

/// NBR 5410 Tabela 42 (IEC 60364-5-52 Table B.52.17): grouping factor for
/// `n` circuits. Between the table's columns the next larger count is
/// taken (the smaller, safer factor).
pub fn grouping_factor(n: usize, arrangement: TrayArrangement) -> f64 {
    const BUNCHED: [f64; 9] = [1.00, 0.80, 0.70, 0.65, 0.60, 0.57, 0.54, 0.52, 0.50];
    const SOLID: [f64; 9] = [1.00, 0.85, 0.79, 0.75, 0.73, 0.72, 0.72, 0.71, 0.70];
    const PERFORATED: [f64; 9] = [1.00, 0.88, 0.82, 0.77, 0.75, 0.73, 0.73, 0.72, 0.72];
    if n <= 1 {
        return 1.0;
    }
    match arrangement {
        TrayArrangement::Bunched => match n {
            2..=9 => BUNCHED[n - 1],
            10..=12 => 0.45,
            13..=16 => 0.41,
            _ => 0.38,
        },
        // Single layers take no further reduction beyond nine circuits.
        TrayArrangement::SingleLayerSolid => SOLID[(n - 1).min(8)],
        TrayArrangement::SingleLayerPerforated => PERFORATED[(n - 1).min(8)],
    }
}

/// Whether a run is a power tray.
pub fn is_power_tray(run: &Run) -> bool {
    if run.kind != RunKind::CableTray {
        return false;
    }
    if run.params.contains_key("circuitos") {
        return true;
    }
    let s = run.system.to_lowercase();
    [
        "elétric", "eletric", "energia", "força", "forca", "potênc", "potenc", "ilumina",
    ]
    .iter()
    .any(|k| s.contains(k))
}

/// The circuits assigned by hand to a tray, if any.
pub fn assigned_circuits(run: &Run) -> Option<Vec<u32>> {
    let list = run.params.get("circuitos")?.as_array()?;
    let mut out: Vec<u32> = list
        .iter()
        .filter_map(serde_json::Value::as_u64)
        .filter(|n| (1..=10_000).contains(n))
        .map(|n| n as u32)
        .collect();
    out.sort_unstable();
    out.dedup();
    Some(out)
}

pub fn tray_arrangement(run: &Run) -> TrayArrangement {
    run.params
        .get("arranjo")
        .and_then(serde_json::Value::as_str)
        .and_then(TrayArrangement::from_key)
        .unwrap_or_default()
}

/// The fill limit of a tray, percent.
pub fn tray_fill_limit(run: &Run) -> f64 {
    run.params
        .get("ocupacao_max")
        .and_then(serde_json::Value::as_f64)
        .filter(|v| v.is_finite())
        .map_or(DEFAULT_TRAY_FILL_PERCENT, |v| v.clamp(10.0, 60.0))
}

/// The circuits one power tray carries, and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrayCircuits {
    pub run_id: u64,
    pub circuits: Vec<u32>,
    /// Assigned by hand (else found along the 3D routes).
    pub assigned: bool,
    pub arrangement: TrayArrangement,
    pub factor: f64,
}

/// Length of `leg` running along the tray `a`–`b` (half width `half`).
fn shared_length(a: Point, b: Point, half: f64, leg: (Point, Point)) -> f64 {
    let Some(dir) = b.minus(a).normalized() else {
        return 0.0;
    };
    let Some(leg_dir) = leg.1.minus(leg.0).normalized() else {
        return 0.0;
    };
    if dir.dot(leg_dir).abs() < 0.985 {
        return 0.0;
    }
    let normal = Point::new(-dir.y, dir.x);
    let lateral = |p: Point| p.minus(a).dot(normal).abs();
    if lateral(leg.0) > half + LATERAL_TOL_M || lateral(leg.1) > half + LATERAL_TOL_M {
        return 0.0;
    }
    let len = a.distance(b);
    let (s0, s1) = (leg.0.minus(a).dot(dir), leg.1.minus(a).dot(dir));
    let (lo, hi) = (s0.min(s1).max(0.0), s0.max(s1).min(len));
    (hi - lo).max(0.0)
}

impl Project {
    /// The power trays and the circuits each one carries.
    pub fn power_tray_circuits(&self) -> Vec<TrayCircuits> {
        let trays: Vec<&Run> = self.runs.iter().filter(|r| is_power_tray(r)).collect();
        if trays.is_empty() {
            return Vec::new();
        }
        let paths = self.circuit_paths_3d();
        let base_z = 0.0;
        trays
            .into_iter()
            .map(|run| {
                let arrangement = tray_arrangement(run);
                let (circuits, assigned) = match assigned_circuits(run) {
                    Some(list) => (list, true),
                    None => {
                        let ty = self.resolve_run_type(run);
                        let geom = RunGeom::of(base_z, run, &ty);
                        let (a, b) = (geom.start_plan(), geom.end_plan());
                        let z = (geom.a[2] + geom.b[2]) / 2.0;
                        let half = ty.width_m / 2.0;
                        let mut list: Vec<u32> = paths
                            .iter()
                            .filter(|path| {
                                path.routes.iter().any(|route| {
                                    super::routes::horizontal_legs(route)
                                        .into_iter()
                                        .filter(|(_, _, lz)| (lz - z).abs() <= VERTICAL_TOL_M)
                                        .map(|(p, q, _)| shared_length(a, b, half, (p, q)))
                                        .sum::<f64>()
                                        >= MIN_SHARED_M
                                })
                            })
                            .map(|path| path.circuit)
                            .collect();
                        list.sort_unstable();
                        (list, false)
                    }
                };
                let factor = grouping_factor(circuits.len(), arrangement);
                TrayCircuits {
                    run_id: run.id,
                    circuits,
                    assigned,
                    arrangement,
                    factor,
                }
            })
            .collect()
    }

    /// The least grouping factor each circuit takes, with the tray that gives it.
    pub fn circuit_grouping(&self) -> HashMap<u32, (f64, u64)> {
        let mut out: HashMap<u32, (f64, u64)> = HashMap::new();
        for tray in self.power_tray_circuits() {
            for &c in &tray.circuits {
                let entry = out.entry(c).or_insert((tray.factor, tray.run_id));
                if tray.factor < entry.0 {
                    *entry = (tray.factor, tray.run_id);
                }
            }
        }
        out
    }
}

/// The smallest section whose capacity times `factor` holds `breaker_a`,
/// at least `minimum`; `None` when even the largest cannot.
pub fn section_for(breaker_a: f64, factor: f64, minimum: f64) -> Option<f64> {
    WIRE_CAPACITY
        .iter()
        .find(|(section, capacity)| *section >= minimum && capacity * factor + 1e-9 >= breaker_a)
        .map(|(section, _)| *section)
}

/// Capacity of a section (Tabela 36, B1, two loaded conductors), A.
pub fn capacity_a(section_mm2: f64) -> Option<f64> {
    WIRE_CAPACITY
        .iter()
        .find(|(s, _)| (*s - section_mm2).abs() < 1e-9)
        .map(|(_, c)| *c)
}

/// One power tray, checked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PowerTrayCheck {
    pub run_id: u64,
    pub type_name: String,
    pub length_m: f64,
    pub width_mm: f64,
    pub depth_mm: f64,
    pub circuits: Vec<u32>,
    pub assigned: bool,
    pub arrangement: TrayArrangement,
    pub factor: f64,
    pub conductors: usize,
    pub cable_area_mm2: f64,
    pub tray_area_mm2: f64,
    pub fill_percent: f64,
    pub fill_limit_percent: f64,
    /// Circuits whose wire the grouping raised: (circuit, section).
    pub raised: Vec<(u32, f64)>,
    /// Circuits no section can protect at this grouping.
    pub unprotected: Vec<u32>,
}

/// The power trays against the load schedule's final wires.
pub fn power_tray_checks(project: &Project, schedule: &LoadSchedule) -> Vec<PowerTrayCheck> {
    let rows: BTreeMap<u32, &super::CircuitRow> =
        schedule.circuits.iter().map(|r| (r.number, r)).collect();
    project
        .power_tray_circuits()
        .into_iter()
        .filter_map(|tray| {
            let run = project.runs.iter().find(|r| r.id == tray.run_id)?;
            let ty = project.resolve_run_type(run);
            let geom = RunGeom::of(0.0, run, &ty);
            let mut conductors = 0usize;
            let mut area = 0.0;
            let mut raised = Vec::new();
            let mut unprotected = Vec::new();
            for c in &tray.circuits {
                let Some(row) = rows.get(c) else {
                    continue;
                };
                let section = row.wire_mm2.unwrap_or(2.5);
                // Phases, the neutral (not on a 220 V circuit between phases) and the earth.
                let n = usize::from(row.poles.max(1)) + usize::from(row.poles < 2) + 1;
                conductors += n;
                let d = wire_diameter_mm(section);
                area += n as f64 * std::f64::consts::PI * d * d / 4.0;
                if row.wire_by_grouping {
                    raised.push((row.number, section));
                }
                if let (Some(breaker), Some(cap)) = (row.breaker_a, capacity_a(section))
                    && cap * tray.factor + 1e-9 < breaker
                {
                    unprotected.push(row.number);
                }
            }
            let tray_area = (ty.width_m * 1000.0) * (ty.depth_m * 1000.0);
            Some(PowerTrayCheck {
                run_id: tray.run_id,
                type_name: run.type_name.clone(),
                length_m: geom.length(),
                width_mm: ty.width_m * 1000.0,
                depth_mm: ty.depth_m * 1000.0,
                circuits: tray.circuits,
                assigned: tray.assigned,
                arrangement: tray.arrangement,
                factor: tray.factor,
                conductors,
                cable_area_mm2: area,
                tray_area_mm2: tray_area,
                fill_percent: if tray_area > 1.0 {
                    area / tray_area * 100.0
                } else {
                    100.0
                },
                fill_limit_percent: tray_fill_limit(run),
                raised,
                unprotected,
            })
        })
        .collect()
}
