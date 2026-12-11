//! Fire hydrants and hose reels (*hidrantes e mangotinhos*) under CBPMESP
//! Instrução Técnica 22/2025 (`data/codes/plumbing/cbpmesp-it22.json`).
//!
//! All regulatory tables (system types 1..5, area bands, occupation columns,
//! RTI reserve volumes, Hazen-Williams C factors, velocity cap, nozzle head cap,
//! simultaneous jets and minimum pipe diameters) are read strictly from the code
//! pack rather than duplicated as hardcoded constants.

use serde::{Deserialize, Serialize};

use crate::domain::fixtures::FixtureKind;
use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::structure::OccupancyClass;

use super::rules::section_for_code;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HydrantSystemType {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: u8,
    pub nozzle_dn: f64,
    pub hose_dn: f64,
    pub hose_length: f64,
    pub jet_flow: f64,
    pub nozzle_head: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HazenCEntry {
    pub material: String,
    pub c: f64,
}

/// Complete CBPMESP IT-22 section loaded from JSON.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HydrantRules {
    pub types: Vec<HydrantSystemType>,
    pub area_bands: Vec<f64>,
    pub reserve: Vec<Vec<(u8, f64)>>,
    pub hazen_c: Vec<HazenCEntry>,
    pub max_speed: f64,
    pub max_nozzle_head: f64,
    pub jets: u32,
    pub min_dn: f64,
    pub min_dn_small: f64,
    pub small_types_up_to: u8,
}

impl HydrantRules {
    pub fn for_project(project: &Project) -> Option<Self> {
        section_for_code(project, "cbpmesp-it22", "hydrants")
    }

    pub fn system_for(&self, column: u8, area_m2: f64) -> Option<(u8, f64)> {
        let list = self.reserve.get(usize::from(column).checked_sub(1)?)?;
        if !area_m2.is_finite() || area_m2 <= 0.0 {
            return None;
        }
        let band = self
            .area_bands
            .iter()
            .position(|u| area_m2 <= *u)
            .unwrap_or(self.area_bands.len());
        list.get(band).copied()
    }

    pub fn system_type(&self, kind: u8) -> Option<&HydrantSystemType> {
        self.types.iter().find(|t| t.kind == kind)
    }

    pub fn hazen_c(&self, material: &str) -> f64 {
        self.hazen_c
            .iter()
            .find(|h| h.material.eq_ignore_ascii_case(material))
            .or_else(|| self.hazen_c.first())
            .map_or(120.0, |h| h.c)
    }

    pub fn min_nominal_dn(&self, kind: u8) -> f64 {
        if kind <= self.small_types_up_to {
            self.min_dn_small
        } else {
            self.min_dn
        }
    }
}

/// Hazen-Williams unit head loss `J` (mca/m) per IT-22 item 4.8.10.2 (`Q` in L/min, `d` inner mm).
pub fn hazen_williams_j(flow_l_min: f64, c: f64, inner_mm: f64) -> f64 {
    if flow_l_min <= 0.0 || c <= 0.0 || inner_mm <= 0.0 {
        return 0.0;
    }
    605.0 * flow_l_min.powf(1.85) * c.powf(-1.85) * inner_mm.powf(-4.87) * 1e4
}

/// Water flow velocity (m/s) for `flow_l_min` (L/min) in inner diameter `inner_mm` (mm).
pub fn flow_velocity_m_s(flow_l_min: f64, inner_mm: f64) -> f64 {
    if flow_l_min <= 0.0 || inner_mm <= 0.0 {
        return 0.0;
    }
    let d_m = inner_mm / 1000.0;
    let area = std::f64::consts::PI * d_m * d_m / 4.0;
    (flow_l_min / 60_000.0) / area
}

/// "1 jato" or "2 jatos": the jets a design flow was worked out for.
pub fn jets_text(jets: u32) -> String {
    if jets == 1 {
        "1 jato".to_owned()
    } else {
        format!("{jets} jatos")
    }
}

/// Hydrant cabinet placed in plan, with coordinates and hydraulic sizing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HydrantNode {
    pub label: String,
    pub at: Point,
    pub length_from_reserve_m: f64,
    pub elevation_m: f64,
    pub head_loss_mca: f64,
    pub required_pump_mca: f64,
    /// Pressure left at its nozzle: the reserve's height over it, plus a
    /// modelled fire pump, less the losses on the way, mca (review 10.2).
    pub available_mca: f64,
}

/// Full fire hydrant sizing result (CBPMESP IT-22/2025).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HydrantDesign {
    pub enabled_explicitly: bool,
    pub built_area_m2: f64,
    pub occupation_col: u8,
    pub system_type: u8,
    pub reserve_m3: f64,
    pub nozzle_dn: f64,
    pub hose_dn: f64,
    pub hose_length_m: f64,
    /// Jets the design flow is worked out for: one per hydrant, up to the
    /// rule's simultaneous jets.
    pub jets: u32,
    /// Simultaneous jets the rule asks of the system (review 10.1).
    pub required_jets: u32,
    /// Hydrants in the system.
    pub hydrant_count: usize,
    pub design_flow_l_min: f64,
    pub pipe_material: String,
    pub hazen_c: f64,
    pub main_dn_mm: f64,
    pub velocity_m_s: f64,
    pub nozzle_head_mca: f64,
    pub speed_ok: bool,
    pub nozzle_head_ok: bool,
    pub max_speed_limit: f64,
    pub max_nozzle_head_limit: f64,
    pub required_head_mca: f64,
    /// Head of the modelled fire pump counted, when one covers the flow.
    pub pump_head_mca: Option<f64>,
    /// Pressure at the nozzle of the worst and of the best hydrant, mca.
    pub worst_available_mca: f64,
    pub best_available_mca: f64,
    pub worst_hydrant: String,
    pub best_hydrant: String,
    /// Every nozzle gets at least the minimum and at most the maximum.
    pub pressure_ok: bool,
    pub total_pipe_m: f64,
    pub hydrants: Vec<HydrantNode>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
}

fn built_area_m2(project: &Project) -> f64 {
    let single: f64 = project
        .rooms
        .iter()
        .filter_map(|r| project.room_polygon(r))
        .map(|p| crate::domain::geometry::polygon_area(&p).abs())
        .sum();
    let per_floor = if single > 1.0 {
        single
    } else if !project.walls.is_empty() {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for w in &project.walls {
            min_x = min_x.min(w.start.x).min(w.end.x);
            min_y = min_y.min(w.start.y).min(w.end.y);
            max_x = max_x.max(w.start.x).max(w.end.x);
            max_y = max_y.max(w.start.y).max(w.end.y);
        }
        (max_x - min_x).max(0.0) * (max_y - min_y).max(0.0)
    } else {
        0.0
    };
    let floors = f64::from(project.floors.levels.len().max(1) as u32);
    per_floor * floors
}

fn default_occupation_col(project: &Project) -> u8 {
    match project.structure.settings.occupancy {
        OccupancyClass::Residential => 1,
        OccupancyClass::Office => 2,
        OccupancyClass::Retail | OccupancyClass::Garage => 3,
    }
}

/// Computes CBPMESP IT-22 hydrant design when enabled or for non-small multi-storey / commercial buildings (> 750 m² or >= 4 floors).
pub fn hydrant_design(project: &Project) -> Option<HydrantDesign> {
    let rules = HydrantRules::for_project(project)?;
    let built_m2 = built_area_m2(project);
    if built_m2 <= 1.0 && !project.plumbing.fire_enabled && project.plumbing.hydrants.is_empty() {
        return None;
    }
    let floors = project.floors.levels.len().max(1);
    let area_threshold_it22 = 750.0;
    let mandatory = built_m2 >= area_threshold_it22 || floors >= 4;
    if !project.plumbing.fire_enabled && project.plumbing.hydrants.is_empty() && !mandatory {
        return None;
    }

    let occupation_col = project
        .plumbing
        .fire_occupation_col
        .unwrap_or_else(|| default_occupation_col(project))
        .clamp(1, rules.reserve.len() as u8);
    let (sys_type, reserve_m3) = rules
        .system_for(occupation_col, built_m2.max(100.0))
        .unwrap_or((1, 5.0));
    let spec = rules.system_type(sys_type)?;
    let pipe_material = project
        .plumbing
        .fire_pipe_material
        .clone()
        .unwrap_or_else(|| "steel-wet".to_owned());
    let hazen_c = rules.hazen_c(&pipe_material);

    // Commercial fire steel/galvanised pipes & equivalent diameters (mm).
    let candidate_dns = [50.0_f64, 65.0, 80.0, 100.0, 150.0];
    let min_dn = rules.min_nominal_dn(sys_type);

    // Build hydrant positions: user-supplied or automatic near exits/corners.
    let mut hydrant_pts = project.plumbing.hydrants.clone();
    if hydrant_pts.is_empty() {
        if let Some(door) = project
            .openings
            .iter()
            .find(|o| o.kind == crate::domain::model::OpeningKind::Door)
            && let Some(wall) = project.walls.iter().find(|w| w.id == door.wall_id)
        {
            hydrant_pts.push(wall.start.lerp(wall.end, door.t.clamp(0.1, 0.9)));
        }
        if hydrant_pts.is_empty() {
            if let Some(f) = project
                .fixtures
                .iter()
                .find(|f| f.kind == FixtureKind::Toilet || f.kind == FixtureKind::Washbasin)
            {
                hydrant_pts.push(f.center);
            } else if let Some(w) = project.walls.first() {
                hydrant_pts.push(w.start.midpoint(w.end));
            }
        }
    }
    if hydrant_pts.len() == 1
        && built_m2 > 900.0
        && let Some(w) = project.walls.last()
    {
        let extra = w.start.midpoint(w.end);
        if extra.distance(hydrant_pts[0]) > 5.0 {
            hydrant_pts.push(extra);
        }
    }

    let jets = (hydrant_pts.len() as u32).clamp(1, rules.jets);
    let mut warnings_jets = Vec::new();
    let design_flow_l_min = spec.jet_flow * f64::from(jets);
    let main_dn_mm = candidate_dns
        .iter()
        .copied()
        .filter(|d| *d >= min_dn - 1e-9)
        .find(|d| flow_velocity_m_s(design_flow_l_min, *d) <= rules.max_speed + 1e-9)
        .unwrap_or(150.0);
    let velocity_m_s = flow_velocity_m_s(design_flow_l_min, main_dn_mm);

    let tank_at = project
        .plumbing
        .tank_at
        .or_else(|| {
            project
                .fixtures
                .iter()
                .find(|f| f.kind == FixtureKind::WaterTank)
                .map(|f| f.center)
        })
        .unwrap_or_else(|| hydrant_pts.first().copied().unwrap_or(Point::ORIGIN));
    let tank_z = project.plumbing.tank_base_m.unwrap_or(project.wall_height);

    // A fire pump modelled with the plumbing equipment adds its head when
    // its rated flow covers the design flow (review 10.2).
    let mut pump_warnings = Vec::new();
    let mut pump_head_mca: Option<f64> = None;
    for pump in project
        .plumbing
        .equipment
        .iter()
        .filter(|e| e.kind == super::equipment::EquipmentKind::FirePump)
    {
        let name = if pump.label.trim().is_empty() {
            "de incêndio".to_owned()
        } else {
            pump.label.clone()
        };
        match (pump.head_m, pump.flow_l_s) {
            (None, _) => pump_warnings.push(format!(
                "Bomba {name} sem altura manométrica informada: não entra na pressão dos hidrantes."
            )),
            (Some(_), Some(flow)) if flow * 60.0 + 1e-9 < design_flow_l_min => {
                pump_warnings.push(format!(
                    "Bomba {name} de {flow:.2} L/s não cobre os {:.2} L/s dos hidrantes: não entra na pressão deles.",
                    design_flow_l_min / 60.0
                ));
            }
            (Some(head), _) => {
                pump_head_mca = Some(pump_head_mca.map_or(head, |best| best.max(head)));
            }
        }
    }

    let j_per_m = hazen_williams_j(design_flow_l_min, hazen_c, main_dn_mm);
    let mut nodes = Vec::with_capacity(hydrant_pts.len());
    let mut total_pipe_m = 0.0;
    let mut max_need_mca = 0.0_f64;
    for (idx, pt) in hydrant_pts.iter().enumerate() {
        let manhattan = (pt.x - tank_at.x).abs() + (pt.y - tank_at.y).abs();
        let pipe_len = manhattan + (tank_z - 1.2).abs().max(1.5);
        total_pipe_m += pipe_len;
        let loss_mca = j_per_m * pipe_len * 1.15; // +15% allowance for fittings/valves
        let elev = 1.20;
        let need_mca = spec.nozzle_head + loss_mca + (elev - tank_z).max(0.0);
        max_need_mca = max_need_mca.max(need_mca);
        nodes.push(HydrantNode {
            label: format!("HI-{}", idx + 1),
            at: *pt,
            length_from_reserve_m: pipe_len,
            elevation_m: elev,
            head_loss_mca: loss_mca,
            required_pump_mca: need_mca,
            available_mca: tank_z - elev + pump_head_mca.unwrap_or(0.0) - loss_mca,
        });
    }
    let by_pressure =
        |a: &&HydrantNode, b: &&HydrantNode| a.available_mca.total_cmp(&b.available_mca);
    let worst = nodes.iter().min_by(by_pressure);
    let best = nodes.iter().max_by(by_pressure);
    let (worst_available_mca, worst_hydrant) =
        worst.map_or((0.0, String::new()), |n| (n.available_mca, n.label.clone()));
    let (best_available_mca, best_hydrant) =
        best.map_or((0.0, String::new()), |n| (n.available_mca, n.label.clone()));
    let pressure_ok = !nodes.is_empty()
        && worst_available_mca + 1e-9 >= spec.nozzle_head
        && best_available_mca <= rules.max_nozzle_head + 1e-9;

    if (hydrant_pts.len() as u32) < rules.jets {
        warnings_jets.push(format!(
            "Hidrantes IT-22: {} hidrante(s) para os {} jatos simultâneos exigidos; o cálculo considerou {}.",
            hydrant_pts.len(),
            rules.jets,
            jets_text(jets)
        ));
    }
    let speed_ok = velocity_m_s <= rules.max_speed + 1e-9;
    let nozzle_head_ok = spec.nozzle_head <= rules.max_nozzle_head + 1e-9;
    let mut warnings = warnings_jets;
    if !speed_ok {
        warnings.push(format!(
            "Hidrantes IT-22: velocidade de {velocity_m_s:.2} m/s excede o limite de {:.1} m/s.",
            rules.max_speed
        ));
    }
    if !nozzle_head_ok {
        warnings.push(format!(
            "Hidrantes IT-22: pressão no esguicho ({:.1} mca) excede o máximo de {:.0} mca.",
            spec.nozzle_head, rules.max_nozzle_head
        ));
    }
    warnings.extend(pump_warnings);
    if !nodes.is_empty() && worst_available_mca + 1e-9 < spec.nozzle_head {
        let missing = spec.nozzle_head - worst_available_mca;
        warnings.push(match pump_head_mca {
            None => format!(
                "Hidrantes IT-22: a reserva a {tank_z:.2} m deixa {worst_available_mca:.1} mca no esguicho de {worst_hydrant}, abaixo dos {:.0} mca exigidos: requer bomba de incêndio de {missing:.1} mca para {design_flow_l_min:.0} L/min.",
                spec.nozzle_head
            ),
            Some(pump) => format!(
                "Hidrantes IT-22: com a bomba de {pump:.1} mca chegam {worst_available_mca:.1} mca ao esguicho de {worst_hydrant}, abaixo dos {:.0} mca exigidos: faltam {missing:.1} mca.",
                spec.nozzle_head
            ),
        });
    }
    if best_available_mca > rules.max_nozzle_head + 1e-9 {
        warnings.push(format!(
            "Hidrantes IT-22: chegam {best_available_mca:.1} mca ao esguicho de {best_hydrant}, acima do máximo de {:.0} mca: preveja válvula redutora de pressão.",
            rules.max_nozzle_head
        ));
    }
    let notes = vec![
        format!(
            "CBPMESP IT-22/2025 · Tipo {sys_type} (col. ocupação {occupation_col}, área {built_m2:.0} m²): RTI = {reserve_m3:.0} m³."
        ),
        format!(
            "{} desfavorável(is) simultâneo(s) = {design_flow_l_min:.0} L/min · Tubo DN {main_dn_mm:.0} ({pipe_material}, C = {hazen_c:.0}, v = {velocity_m_s:.2} m/s).",
            jets_text(jets)
        ),
        format!(
            "Esguicho Ø{:.0} mm / Mangueira Ø{:.0} mm × {:.0} m · Pressão mínima no esguicho {:.0} mca.",
            spec.nozzle_dn, spec.hose_dn, spec.hose_length, spec.nozzle_head
        ),
    ];

    Some(HydrantDesign {
        enabled_explicitly: project.plumbing.fire_enabled,
        built_area_m2: built_m2,
        occupation_col,
        system_type: sys_type,
        reserve_m3,
        nozzle_dn: spec.nozzle_dn,
        hose_dn: spec.hose_dn,
        hose_length_m: spec.hose_length,
        jets,
        required_jets: rules.jets,
        hydrant_count: nodes.len(),
        design_flow_l_min,
        pipe_material,
        hazen_c,
        main_dn_mm,
        velocity_m_s,
        nozzle_head_mca: spec.nozzle_head,
        speed_ok,
        nozzle_head_ok,
        max_speed_limit: rules.max_speed,
        max_nozzle_head_limit: rules.max_nozzle_head,
        required_head_mca: max_need_mca,
        pump_head_mca,
        worst_available_mca,
        best_available_mca,
        worst_hydrant,
        best_hydrant,
        pressure_ok,
        total_pipe_m,
        hydrants: nodes,
        warnings,
        notes,
    })
}
