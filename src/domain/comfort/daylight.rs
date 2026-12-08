//! Natural lighting and ventilation ratios per room (#132), feeding the
//! architectural building-code checks (#73, `src/domain/codes/checks.rs`).
//!
//! Computes for every room in the project:
//! - gross exterior window lighting area `ΣA_light` and ratio `ΣA_light / A_floor`,
//! - effective openable ventilation area `Σ(A_window · f_vent)` and ratio `ΣA_vent / A_floor`
//!   by [`WindowType`] (`sliding`, `basculante`, `maxim_ar`, `casement`, `tilt_turn`, `fixed`,
//!   `bay_window`),
//! - accurate geometric exterior-wall & room-segment attribution (so two adjacent rooms sharing
//!   one continuous exterior wall each receive only their own exterior windows),
//! - cross-ventilation detection (openable exterior windows on ≥ 2 distinct orientations ≥ 45°),
//! - comparison against active building-code rules (`project.codes`) or Brazilian NBR 15575 /
//!   municipal reference minimums when the generic code is active, and
//! - CSV export and plan overlay badge data.

use crate::domain::decimal::DecimalCommas;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::domain::{
    codes::checks::{RoomRules, resolve_room_rules},
    comfort::solar::{cardinal_direction, plan_dir_to_true_azimuth, resolve_north_plan_bearing},
    electrical::RoomClass,
    geometry::Point,
    model::{OpeningKind, Project, Room},
    openings::WindowType,
    verdict::Light,
};

const EPS: f64 = 1e-6;

/// Persisted natural lighting & ventilation display settings (#132).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DaylightSettings {
    /// Show per-room lighting and ventilation ratio badges on the plan canvas and sheets.
    #[serde(default)]
    pub show_ratios_on_plan: bool,
}

impl DaylightSettings {
    pub fn is_default(&self) -> bool {
        !self.show_ratios_on_plan
    }
}

/// One exterior opening contributing to a room's natural lighting and/or ventilation.
#[derive(Clone, Debug, PartialEq)]
pub struct DaylightOpening {
    pub opening_id: u64,
    pub wall_id: u64,
    pub window_type: WindowType,
    pub width_m: f64,
    pub height_m: f64,
    pub area_m2: f64,
    pub vent_factor: f64,
    pub effective_vent_m2: f64,
    pub orientation_deg: Option<f64>,
    pub cardinal: String,
    /// True when the opening faces an open balcony/veranda rather than open sky directly.
    pub via_balcony: bool,
    /// An open span with no frame (the open side of a gourmet area or veranda),
    /// which lights and ventilates through its whole area.
    pub open_span: bool,
}

/// Complete natural lighting and ventilation evaluation for one room (#132).
#[derive(Clone, Debug, PartialEq)]
pub struct RoomDaylightVentilation {
    pub room_id: u64,
    pub room_name: String,
    pub category_label: String,
    pub from_active_code: bool,
    pub rule_source: String,
    pub floor_area_m2: f64,
    pub window_area_m2: f64,
    pub effective_vent_area_m2: f64,
    /// `ΣA_light / A_floor` (0..∞, e.g. `0.125` = 1/8 = 12.5%).
    pub light_ratio: f64,
    /// `ΣA_vent / A_floor` (0..∞, e.g. `0.0625` = 1/16 = 6.25%).
    pub vent_ratio: f64,
    /// Minimum required lighting ratio (0.0 when exempt).
    pub light_min: f64,
    /// Minimum required effective ventilation ratio (0.0 when exempt).
    pub vent_min: f64,
    pub light_passes: bool,
    pub vent_passes: bool,
    pub light_deficit_m2: f64,
    pub vent_deficit_m2: f64,
    pub cross_ventilation: bool,
    pub openings: Vec<DaylightOpening>,
    pub light_status: Light,
    pub vent_status: Light,
    pub overall: Light,
    pub suggestion: String,
}

impl RoomDaylightVentilation {
    /// Human-readable fraction string for `ratio`, e.g. `"1/8,0"` or `"—"`.
    pub fn format_fraction(ratio: f64) -> String {
        if ratio <= 1e-4 {
            "—".to_owned()
        } else {
            let inv = 1.0 / ratio;
            if inv >= 99.5 {
                "<1/99".to_owned()
            } else {
                format!("1/{inv:.1}").replace(".0", "").replace('.', ",")
            }
        }
    }

    /// Compact plan badge text (e.g. `"Ilum. 16,1% · Vent. 8,1%"`).
    pub fn plan_badge_text(&self) -> String {
        format!(
            "Ilum. {:.1}% · Vent. {:.1}%",
            self.light_ratio * 100.0,
            self.vent_ratio * 100.0
        )
        .decimal_commas()
    }
}

/// Project-wide natural lighting & ventilation report covering every room (#132).
#[derive(Clone, Debug, PartialEq)]
pub struct DaylightVentilationReport {
    pub active_code: String,
    pub uses_reference_fallback: bool,
    pub rooms: Vec<RoomDaylightVentilation>,
    pub passing_count: usize,
    pub warning_count: usize,
    pub failing_count: usize,
    pub cross_ventilated_count: usize,
    pub overall_light: Light,
}

/// Default NBR 15575 Anexo D effective ventilation fraction per [`WindowType`].
pub fn default_window_vent_factor(wt: WindowType) -> f64 {
    match wt {
        WindowType::Sliding => 0.50,
        WindowType::Basculante => 0.70,
        WindowType::MaximAr => 0.70,
        WindowType::Casement => 0.90,
        WindowType::TiltTurn => 0.85,
        WindowType::Fixed => 0.0,
        WindowType::BayWindow => 0.50,
        WindowType::GardenWindow => 0.40,
        WindowType::WindowWall => 0.25,
    }
}

pub fn window_type_key(wt: WindowType) -> &'static str {
    match wt {
        WindowType::Sliding => "sliding",
        WindowType::Basculante => "basculante",
        WindowType::MaximAr => "maxim_ar",
        WindowType::Casement => "casement",
        WindowType::TiltTurn => "tilt_turn",
        WindowType::Fixed => "fixed",
        WindowType::BayWindow => "bay_window",
        WindowType::GardenWindow => "garden_window",
        WindowType::WindowWall => "window_wall",
    }
}

fn is_open_balcony_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    [
        "varanda", "sacada", "terraço", "terraco", "alpendre", "garagem", "quintal", "jardim",
        "piscina", "pátio", "patio", "solário", "solario", "deck", "externa", "externo",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

/// Finds every exterior window geometrically belonging to `room`, properly handling
/// continuous exterior walls shared across two side-by-side rooms.
pub fn room_exterior_windows(
    project: &Project,
    room: &Room,
    rules: &RoomRules,
) -> Vec<DaylightOpening> {
    let (north_bearing, _) = resolve_north_plan_bearing(project);
    let room_has_poly = project.room_polygon(room).is_some();
    let mut out = Vec::new();

    for opening in &project.openings {
        let open_span = opening.kind == OpeningKind::Gap;
        if !(open_span || opening.kind == OpeningKind::Window)
            || !room.wall_ids.contains(&opening.wall_id)
        {
            continue;
        }
        let Some(wall) = project.walls.iter().find(|w| w.id == opening.wall_id) else {
            continue;
        };

        let dx = wall.end.x - wall.start.x;
        let dy = wall.end.y - wall.start.y;
        let len = dx.hypot(dy);
        if len < 1e-4 {
            continue;
        }

        let mid = Point::new(wall.start.x + dx * opening.t, wall.start.y + dy * opening.t);
        let n1 = Point::new(-dy / len, dx / len);
        let n2 = Point::new(dy / len, -dx / len);
        let probe = wall.thickness() * 0.5 + 0.15;
        let p1 = Point::new(mid.x + n1.x * probe, mid.y + n1.y * probe);
        let p2 = Point::new(mid.x + n2.x * probe, mid.y + n2.y * probe);

        let side1 = project.room_at(p1);
        let side2 = project.room_at(p2);

        let (outward_dir, via_balcony) = if room_has_poly {
            let check_other = |other: Option<u64>| -> Option<bool> {
                match other {
                    None => Some(false),
                    Some(oid) if oid == room.id => None,
                    Some(oid) => {
                        let is_balc = project
                            .rooms
                            .iter()
                            .find(|r| r.id == oid)
                            .is_some_and(|r| is_open_balcony_name(r.display_name()));
                        if is_balc { Some(true) } else { None }
                    }
                }
            };

            if side1 == Some(room.id) {
                if let Some(balc) = check_other(side2) {
                    (Some(n2), balc)
                } else {
                    continue;
                }
            } else if side2 == Some(room.id) {
                if let Some(balc) = check_other(side1) {
                    (Some(n1), balc)
                } else {
                    continue;
                }
            } else {
                // Opening lies on a section of a continuous wall outside `room`'s span.
                continue;
            }
        } else {
            // Legacy fallback when room polygon cannot be formed.
            let room_refs = project
                .rooms
                .iter()
                .filter(|r| r.wall_ids.contains(&opening.wall_id))
                .count();
            if room_refs > 1 {
                continue;
            }
            (Some(n1), false)
        };

        let height = opening.height().unwrap_or(project.wall_height);
        let area = (opening.width() * height).max(0.0);
        let wt = opening.effective_window_type();
        let factor_key = window_type_key(wt);
        // An open span has no leaf: all of it lets air through.
        let vent_factor = if open_span {
            1.0
        } else {
            rules
                .window_vent_factors
                .get(factor_key)
                .copied()
                .unwrap_or_else(|| default_window_vent_factor(wt))
        };
        let effective_vent = area * vent_factor;

        let orientation_deg = outward_dir.map(|d| plan_dir_to_true_azimuth(d, north_bearing));
        let cardinal = orientation_deg
            .map(|deg| cardinal_direction(deg).to_owned())
            .unwrap_or_else(|| "—".to_owned());

        out.push(DaylightOpening {
            opening_id: opening.id,
            wall_id: opening.wall_id,
            window_type: wt,
            width_m: opening.width(),
            height_m: height,
            area_m2: area,
            vent_factor,
            effective_vent_m2: effective_vent,
            orientation_deg,
            cardinal,
            via_balcony,
            open_span,
        });
    }

    out
}

/// Returns `(total_window_light_m2, total_effective_vent_m2)` for `room`, called
/// directly by building-code checks (`#73`, `src/domain/codes/checks.rs`).
pub fn room_window_areas_for_code(project: &Project, room: &Room, rules: &RoomRules) -> (f64, f64) {
    let openings = room_exterior_windows(project, room, rules);
    let light: f64 = openings.iter().map(|o| o.area_m2).sum();
    let vent: f64 = openings.iter().map(|o| o.effective_vent_m2).sum();
    (light, vent)
}

/// Reference Brazilian municipal / NBR 15575 minimums `(category_label, light_min, vent_min)`
/// when the active architectural code (`generic`) does not define room rules.
fn fallback_room_requirements(room_name: &str) -> (&'static str, f64, f64) {
    let lower = room_name.to_lowercase();
    if lower.contains("lavabo") {
        return ("Lavabo (ref. COE-BR)", 0.0, 0.04);
    }
    match RoomClass::from_name(room_name) {
        RoomClass::Living => ("Permanência prolongada (ref. COE-BR)", 0.125, 0.0625),
        RoomClass::KitchenService => ("Serviço / cozinha (ref. COE-BR)", 0.10, 0.05),
        RoomClass::Bathroom => ("Banheiro (ref. COE-BR)", 0.08, 0.04),
        RoomClass::Balcony => ("Área aberta / varanda", 0.0, 0.0),
        RoomClass::Other => ("Circulação / outros", 0.0, 0.0),
    }
}

/// Detects whether the room achieves cross-ventilation (≥ 2 openable exterior windows
/// facing directions that differ by at least 45°).
fn has_cross_ventilation(openings: &[DaylightOpening]) -> bool {
    let dirs: Vec<f64> = openings
        .iter()
        .filter(|o| o.effective_vent_m2 > 0.05)
        .filter_map(|o| o.orientation_deg)
        .collect();
    for i in 0..dirs.len() {
        for j in (i + 1)..dirs.len() {
            let diff = (dirs[i] - dirs[j]).abs().rem_euclid(360.0);
            let angle = diff.min(360.0 - diff);
            if angle >= 45.0 {
                return true;
            }
        }
    }
    false
}

/// Computes natural lighting and ventilation ratios for EVERY room in `project` (#132).
pub fn daylight_ventilation_report(project: &Project) -> DaylightVentilationReport {
    let active_code = project
        .codes
        .active_base_key(crate::domain::codes::CodeDiscipline::Architectural);
    let (rules, resolved) = resolve_room_rules(project);
    let code_source = resolved
        .rules
        .get("kinds")
        .and_then(|r| r.source.clone())
        .or_else(|| resolved.section_source.clone())
        .unwrap_or_else(|| format!("Código ativo ({active_code})"));

    let mut rooms = Vec::with_capacity(project.rooms.len());
    let mut uses_reference_fallback = false;

    for room in &project.rooms {
        let name = room.display_name().to_owned();
        let name_lower = name.to_lowercase();
        let area_m2 = project
            .room_usable_area(room)
            .or_else(|| project.room_area(room))
            .unwrap_or(0.0);

        let matched_rule = rules.kinds.iter().find(|rk| {
            rk.names
                .iter()
                .any(|kw| !kw.is_empty() && name_lower.contains(&kw.to_lowercase()))
        });

        let (category_label, light_min, vent_min, from_active_code, rule_source) = if let Some(rk) =
            matched_rule
        {
            (
                rk.kind.clone(),
                rk.light_min,
                rk.vent_min,
                true,
                code_source.clone(),
            )
        } else {
            uses_reference_fallback = true;
            let (cat, lmin, vmin) = fallback_room_requirements(&name);
            (
                cat.to_owned(),
                lmin,
                vmin,
                false,
                "Referência COE-BR / NBR 15575 (ative um código municipal em Normas)".to_owned(),
            )
        };

        let openings = room_exterior_windows(project, room, &rules);
        let window_area_m2: f64 = openings.iter().map(|o| o.area_m2).sum();
        let effective_vent_area_m2: f64 = openings.iter().map(|o| o.effective_vent_m2).sum();

        let light_ratio = if area_m2 > EPS {
            window_area_m2 / area_m2
        } else {
            0.0
        };
        let vent_ratio = if area_m2 > EPS {
            effective_vent_area_m2 / area_m2
        } else {
            0.0
        };

        let light_passes = light_min <= EPS || light_ratio + 1e-4 >= light_min;
        let vent_passes = vent_min <= EPS || vent_ratio + 1e-4 >= vent_min;
        let light_deficit_m2 = if light_min > EPS {
            (light_min * area_m2 - window_area_m2).max(0.0)
        } else {
            0.0
        };
        let vent_deficit_m2 = if vent_min > EPS {
            (vent_min * area_m2 - effective_vent_area_m2).max(0.0)
        } else {
            0.0
        };

        let light_status = if !light_passes {
            Light::Red
        } else if light_min > EPS && light_ratio < light_min * 1.15 {
            Light::Yellow
        } else {
            Light::Green
        };
        let vent_status = if !vent_passes {
            Light::Red
        } else if vent_min > EPS && vent_ratio < vent_min * 1.15 {
            Light::Yellow
        } else {
            Light::Green
        };
        let overall = light_status.max(vent_status);
        let cross_ventilation = has_cross_ventilation(&openings);

        let suggestion = if !light_passes && !vent_passes {
            format!(
                "Amplie ou adicione janelas externas (+{:.2} m² de vão e +{:.2} m² de abertura útil).",
                light_deficit_m2, vent_deficit_m2
            )
            .decimal_commas()
        } else if !light_passes {
            format!(
                "Adicione {:.2} m² de área envidraçada externa para atingir {:.1}% ({}).",
                light_deficit_m2,
                light_min * 100.0,
                RoomDaylightVentilation::format_fraction(light_min)
            )
            .decimal_commas()
        } else if !vent_passes {
            format!(
                "Aumente a abertura útil em {:.2} m² (ex.: trocar correr/fixa por maxim-ar ou abrir) para atingir {:.1}%.",
                vent_deficit_m2,
                vent_min * 100.0
            )
            .decimal_commas()
        } else if light_min <= EPS && vent_min <= EPS {
            "Ambiente sem exigência mínima de iluminação/ventilação natural.".to_owned()
        } else if cross_ventilation {
            "Atende às taxas com ventilação cruzada.".to_owned()
        } else {
            "Atende às taxas mínimas (considere segunda abertura em outra fachada para ventilação cruzada).".to_owned()
        };

        rooms.push(RoomDaylightVentilation {
            room_id: room.id,
            room_name: name,
            category_label,
            from_active_code,
            rule_source,
            floor_area_m2: area_m2,
            window_area_m2,
            effective_vent_area_m2,
            light_ratio,
            vent_ratio,
            light_min,
            vent_min,
            light_passes,
            vent_passes,
            light_deficit_m2,
            vent_deficit_m2,
            cross_ventilation,
            openings,
            light_status,
            vent_status,
            overall,
            suggestion,
        });
    }

    let passing_count = rooms.iter().filter(|r| r.overall == Light::Green).count();
    let warning_count = rooms.iter().filter(|r| r.overall == Light::Yellow).count();
    let failing_count = rooms.iter().filter(|r| r.overall == Light::Red).count();
    let cross_ventilated_count = rooms.iter().filter(|r| r.cross_ventilation).count();
    let overall_light = rooms
        .iter()
        .map(|r| r.overall)
        .max()
        .unwrap_or(Light::Green);

    DaylightVentilationReport {
        active_code,
        uses_reference_fallback,
        rooms,
        passing_count,
        warning_count,
        failing_count,
        cross_ventilated_count,
        overall_light,
    }
}

/// Exports the per-room natural lighting and ventilation table to UTF-8 CSV.
pub fn daylight_csv(report: &DaylightVentilationReport) -> String {
    let mut out = String::from(
        "Comodo;Categoria;Area Piso (m2);Janelas (m2);Iluminacao (%);Min Ilum (%);Vent Util (m2);Ventilacao (%);Min Vent (%);Vent Cruzada;Status\n",
    );
    for r in &report.rooms {
        let _ = writeln!(
            out,
            "{};{};{:.2};{:.2};{:.1};{:.1};{:.2};{:.1};{:.1};{};{}",
            r.room_name.replace(';', ","),
            r.category_label.replace(';', ","),
            r.floor_area_m2,
            r.window_area_m2,
            r.light_ratio * 100.0,
            r.light_min * 100.0,
            r.effective_vent_area_m2,
            r.vent_ratio * 100.0,
            r.vent_min * 100.0,
            if r.cross_ventilation { "Sim" } else { "Nao" },
            r.overall.label(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::codes::checks::check_project_codes;

    #[test]
    fn every_room_computes_lighting_ventilation_ratios_and_cross_ventilation() {
        let mut project = Project::default();
        project.codes.apply_preset("brasil").unwrap();

        // Living room 4 x 3 = 12 m² -> needs >= 1.50 m² light (12.5%) & >= 0.75 m² vent (6.25%).
        let room_id = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let wall_ids = project
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .unwrap()
            .wall_ids
            .clone();

        // Add two 1.20 x 1.00 m casement windows (factor 0.90) on perpendicular exterior walls:
        // Total light = 2.40 m² (20.0%), effective vent = 2.16 m² (18.0%), cross-ventilated!
        let w1 = project
            .add_opening(wall_ids[0], OpeningKind::Window, 0.5)
            .unwrap();
        project.update_opening_width(w1, 1.20).unwrap();
        project
            .set_opening_window_type(w1, WindowType::Casement)
            .unwrap();

        let w2 = project
            .add_opening(wall_ids[1], OpeningKind::Window, 0.5)
            .unwrap();
        project.update_opening_width(w2, 1.20).unwrap();
        project
            .set_opening_window_type(w2, WindowType::Casement)
            .unwrap();

        let report = daylight_ventilation_report(&project);
        assert_eq!(report.rooms.len(), 1);
        let r = &report.rooms[0];
        assert!(r.light_passes && r.vent_passes);
        assert!(r.cross_ventilation);
        assert!((r.window_area_m2 - 2.40).abs() < 1e-4);
        assert!((r.effective_vent_area_m2 - 2.16).abs() < 1e-4);
        assert!(r.light_ratio > 0.19);
        assert!(r.vent_ratio > 0.17);
        assert_eq!(r.overall, Light::Green);
    }

    #[test]
    fn open_spans_light_and_ventilate_and_gardens_count_as_open_air() {
        let mut project = Project::default();
        // A gourmet area with no window, open to the outside on one side.
        let gourmet = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 5.0), "Área Gourmet")
            .unwrap();
        let room_walls = project
            .rooms
            .iter()
            .find(|r| r.id == gourmet)
            .unwrap()
            .wall_ids
            .clone();
        let wall = project
            .walls
            .iter()
            .find(|w| room_walls.contains(&w.id) && w.start.y.abs() < 1e-6 && w.end.y.abs() < 1e-6)
            .unwrap()
            .id;
        let span = project.add_opening(wall, OpeningKind::Gap, 0.5).unwrap();
        project.update_opening_width(span, 3.0).unwrap();
        // A bedroom whose only window opens onto a garden modelled as a room.
        project
            .add_room(Point::new(4.0, 0.0), Point::new(7.0, 3.0), "Quarto")
            .unwrap();
        project
            .add_room(Point::new(7.0, 0.0), Point::new(10.0, 3.0), "Jardim")
            .unwrap();
        let shared = project
            .walls
            .iter()
            .find(|w| (w.start.x - 7.0).abs() < 1e-6 && (w.end.x - 7.0).abs() < 1e-6)
            .unwrap()
            .id;
        let window = project
            .add_opening(shared, OpeningKind::Window, 0.5)
            .unwrap();
        project.update_opening_width(window, 1.50).unwrap();

        let report = daylight_ventilation_report(&project);
        let room = |name: &str| report.rooms.iter().find(|r| r.room_name == name).unwrap();
        let gourmet = room("Área Gourmet");
        assert!(gourmet.light_passes && gourmet.vent_passes, "{gourmet:?}");
        assert_eq!(gourmet.openings.len(), 1);
        assert!(gourmet.openings[0].open_span);
        assert!((gourmet.openings[0].vent_factor - 1.0).abs() < 1e-9);
        assert!((gourmet.window_area_m2 - 3.0 * project.wall_height).abs() < 1e-6);

        let bedroom = room("Quarto");
        assert_eq!(bedroom.openings.len(), 1, "{bedroom:?}");
        assert!(bedroom.openings[0].via_balcony);
        assert!(bedroom.light_passes);
    }

    #[test]
    fn continuous_exterior_wall_shared_by_two_rooms_attributes_each_window_correctly() {
        let mut project = Project::default();
        project.codes.apply_preset("brasil").unwrap();

        // Two adjacent bedrooms (3x3 m each) sharing one continuous north exterior wall (0,0)->(6,0).
        let north = project
            .add_wall(Point::new(0.0, 0.0), Point::new(6.0, 0.0))
            .unwrap();
        let south = project
            .add_wall(Point::new(0.0, 3.0), Point::new(6.0, 3.0))
            .unwrap();
        let west = project
            .add_wall(Point::new(0.0, 0.0), Point::new(0.0, 3.0))
            .unwrap();
        let mid = project
            .add_wall(Point::new(3.0, 0.0), Point::new(3.0, 3.0))
            .unwrap();
        let east = project
            .add_wall(Point::new(6.0, 0.0), Point::new(6.0, 3.0))
            .unwrap();

        // Construct two rooms that both reference the continuous `north` wall.
        let r1 = Room {
            id: 101,
            name: "Quarto 1".to_owned(),
            legacy_kind: None,
            wall_ids: vec![north, mid, south, west],
            hatch: None,
            finishes: None,
            frozen_outline: Some(vec![
                Point::new(0.0, 0.0),
                Point::new(3.0, 0.0),
                Point::new(3.0, 3.0),
                Point::new(0.0, 3.0),
            ]),
            fill: None,
        };
        let r2 = Room {
            id: 102,
            name: "Quarto 2".to_owned(),
            legacy_kind: None,
            wall_ids: vec![north, east, south, mid],
            hatch: None,
            finishes: None,
            frozen_outline: Some(vec![
                Point::new(3.0, 0.0),
                Point::new(6.0, 0.0),
                Point::new(6.0, 3.0),
                Point::new(3.0, 3.0),
            ]),
            fill: None,
        };
        project.rooms.push(r1);
        project.rooms.push(r2);

        // Place ONE large window on `north` inside Quarto 1 (position 0.25 => x = 1.5 m).
        let win = project
            .add_opening(north, OpeningKind::Window, 0.25)
            .unwrap();
        project.update_opening_width(win, 1.50).unwrap();
        project
            .set_opening_window_type(win, WindowType::Casement)
            .unwrap();

        let report = daylight_ventilation_report(&project);
        let q1 = report
            .rooms
            .iter()
            .find(|r| r.room_name == "Quarto 1")
            .unwrap();
        let q2 = report
            .rooms
            .iter()
            .find(|r| r.room_name == "Quarto 2")
            .unwrap();

        // Quarto 1 gets the 1.50 m² window (passes!); Quarto 2 has 0 m² (fails!).
        assert!(
            q1.window_area_m2 > 1.4,
            "q1 window area = {}",
            q1.window_area_m2
        );
        assert!(q1.light_passes && q1.vent_passes);
        assert!(q2.window_area_m2 < 1e-6, "q2 should not claim q1's window");
        assert!(!q2.light_passes);

        // Feeds #73 code checks directly: Quarto 1 passes while Quarto 2 emits findings.
        let codes = check_project_codes(&project);
        assert!(
            !codes.findings.iter().any(|f| f.element_name == "Quarto 1"
                && matches!(f.rule.as_str(), "light_min" | "vent_min"))
        );
        assert!(
            codes
                .findings
                .iter()
                .any(|f| f.element_name == "Quarto 2" && f.rule == "light_min")
        );
    }
}
