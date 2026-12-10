//! Full 3D cross-discipline clash & interference detection engine (Phase 5.8 / ROADMAP T-48).
//!
//! Runs broadphase AABB + exact 3D SAT (15-axis Separating Axis Theorem) over oriented
//! 3D solid bounds across **Structure** (columns, beams, slabs, footings), **Plumbing**
//! (pipes, ducts, sanitary fixtures), **Electrical** (conduits, cable trays, cables, panels),
//! and **Architecture** (openings, stairs, ramps). Detects both **hard collisions**
//! (3D solid penetration) and **minimum-clearance violations**, and exports reports as
//! CSV or BCF `.bcfzip` viewpoints.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::{
    element::Element,
    fixtures::FixtureKind,
    geometry::{Point, polygon_area, polygon_contains_point, triangulate_polygon},
    markups::{Markup, MarkupKind},
    model::{OpeningKind, Project},
    runs::{RunGeom, RunKind},
};

/// Penetration depth threshold above which an overlap is classified as a hard collision (5 mm).
const HARD_OVERLAP_EPS_M: f64 = 0.005;

/// Engineering discipline bucket for 3D clash rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClashDiscipline {
    Structure,
    Plumbing,
    Electrical,
    Architecture,
}

impl ClashDiscipline {
    pub fn label(self) -> &'static str {
        match self {
            Self::Structure => "Estrutura",
            Self::Plumbing => "Hidráulica",
            Self::Electrical => "Elétrica",
            Self::Architecture => "Arquitetura",
        }
    }
}

/// Severity of a detected 3D interference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClashSeverity {
    HardCollision,
    ClearanceViolation,
}

impl ClashSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::HardCollision => "Colisão rígida",
            Self::ClearanceViolation => "Folga insuficiente",
        }
    }
}

/// Configurable pairwise discipline clash / clearance rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClashRule {
    pub id: String,
    pub name: String,
    pub discipline_a: ClashDiscipline,
    pub discipline_b: ClashDiscipline,
    /// Minimum required 3D clear distance in metres (`0.0` checks hard collisions only).
    pub min_clearance_m: f64,
    pub enabled: bool,
}

impl ClashRule {
    /// Standard cross-discipline BIM clash & NBR clearance ruleset.
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                id: "CLASH-01".to_owned(),
                name: "Estrutura × Hidráulica (vigas/pilares/lajes × tubulações)".to_owned(),
                discipline_a: ClashDiscipline::Structure,
                discipline_b: ClashDiscipline::Plumbing,
                min_clearance_m: 0.03,
                enabled: true,
            },
            Self {
                id: "CLASH-02".to_owned(),
                name: "Estrutura × Elétrica (vigas/pilares × eletrodutos/calhas/quadros)"
                    .to_owned(),
                discipline_a: ClashDiscipline::Structure,
                discipline_b: ClashDiscipline::Electrical,
                min_clearance_m: 0.03,
                enabled: true,
            },
            Self {
                id: "CLASH-03".to_owned(),
                name: "Hidráulica × Elétrica (afastamento mínimo NBR 5410)".to_owned(),
                discipline_a: ClashDiscipline::Plumbing,
                discipline_b: ClashDiscipline::Electrical,
                min_clearance_m: 0.05,
                enabled: true,
            },
            Self {
                id: "CLASH-04".to_owned(),
                name: "Estrutura × Arquitetura (pilares/vigas × vãos e escadas)".to_owned(),
                discipline_a: ClashDiscipline::Structure,
                discipline_b: ClashDiscipline::Architecture,
                min_clearance_m: 0.01,
                enabled: true,
            },
            Self {
                id: "CLASH-05".to_owned(),
                name: "Hidráulica × Arquitetura (tubulações × vãos e escadas)".to_owned(),
                discipline_a: ClashDiscipline::Plumbing,
                discipline_b: ClashDiscipline::Architecture,
                min_clearance_m: 0.02,
                enabled: true,
            },
            Self {
                id: "CLASH-06".to_owned(),
                name: "Elétrica × Arquitetura (eletrodutos/quadros × vãos e escadas)".to_owned(),
                discipline_a: ClashDiscipline::Electrical,
                discipline_b: ClashDiscipline::Architecture,
                min_clearance_m: 0.02,
                enabled: true,
            },
        ]
    }
}

/// One detected 3D cross-discipline clash or minimum-clearance violation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clash3D {
    pub id: usize,
    pub rule_id: String,
    pub severity: ClashSeverity,
    pub discipline_a: ClashDiscipline,
    pub discipline_b: ClashDiscipline,
    pub element_a: Option<Element>,
    pub element_b: Option<Element>,
    pub label_a: String,
    pub label_b: String,
    /// Conflict midpoint `[x, y, z]` in Trazo plan metres (Z at absolute floor elevation).
    pub center_3d: [f64; 3],
    /// Overlap depth in metres (`> 0` for hard collisions, `0` for clearance violations).
    pub penetration_m: f64,
    /// Clear gap in metres (`0` for hard collisions, `< min_clearance_m` for clearance violations).
    pub distance_m: f64,
    pub summary: String,
}

/// Full report returned by the 3D clash detection engine.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClashReport {
    pub rules_checked: usize,
    pub solids_checked: usize,
    pub hard_count: usize,
    pub clearance_count: usize,
    pub clashes: Vec<Clash3D>,
    pub summary: String,
}

impl ClashReport {
    /// Exports all clashes as a semicolon-separated CSV report.
    pub fn to_csv(&self) -> String {
        let mut out = String::from(
            "ID;Regra;Severidade;DisciplinaA;ElementoA;DisciplinaB;ElementoB;X_m;Y_m;Z_m;Penetracao_cm;Folga_cm;Resumo\n",
        );
        for c in &self.clashes {
            let _ = writeln!(
                out,
                "C{:03};{};{};{};{};{};{};{:.3};{:.3};{:.3};{:.1};{:.1};{}",
                c.id,
                c.rule_id,
                c.severity.label(),
                c.discipline_a.label(),
                c.label_a.replace(';', ","),
                c.discipline_b.label(),
                c.label_b.replace(';', ","),
                c.center_3d[0],
                c.center_3d[1],
                c.center_3d[2],
                c.penetration_m * 100.0,
                c.distance_m * 100.0,
                c.summary.replace(';', ","),
            );
        }
        out
    }

    /// Converts detected clashes into review `Markup`s ready for BCF `.bcfzip` export.
    pub fn to_markups(&self) -> Vec<Markup> {
        self.clashes
            .iter()
            .map(|c| {
                let cx = c.center_3d[0];
                let cy = c.center_3d[1];
                let r = 0.45;
                let color = match c.severity {
                    ClashSeverity::HardCollision => [220, 38, 38],
                    ClashSeverity::ClearanceViolation => [217, 119, 6],
                };
                Markup {
                    id: c.id as u64,
                    kind: MarkupKind::Circle,
                    points: vec![Point::new(cx, cy), Point::new(cx + r, cy)],
                    color,
                    comment: format!(
                        "[C{:03} · {}] {} × {} (Z={:.2} m): {}",
                        c.id,
                        c.severity.label(),
                        c.label_a,
                        c.label_b,
                        c.center_3d[2],
                        c.summary
                    ),
                    resolved: false,
                    linked_elements: [c.element_a, c.element_b].into_iter().flatten().collect(),
                }
            })
            .collect()
    }
}

/// 3D Oriented Bounding Box (`center`, orthonormal basis `axes`, half-extents `half`).
#[derive(Clone, Copy, Debug)]
struct Obb3 {
    center: [f64; 3],
    axes: [[f64; 3]; 3],
    half: [f64; 3],
    aabb_min: [f64; 3],
    aabb_max: [f64; 3],
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm3(v: [f64; 3]) -> Option<[f64; 3]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-9 && l.is_finite() {
        Some([v[0] / l, v[1] / l, v[2] / l])
    } else {
        None
    }
}

impl Obb3 {
    fn translate_z(&mut self, elevation_m: f64) {
        self.center[2] += elevation_m;
        self.aabb_min[2] += elevation_m;
        self.aabb_max[2] += elevation_m;
    }

    fn from_center_axes_half(center: [f64; 3], axes: [[f64; 3]; 3], half: [f64; 3]) -> Self {
        let mut ext = [0.0; 3];
        for (coord, e) in ext.iter_mut().enumerate() {
            *e = axes[0][coord].abs() * half[0]
                + axes[1][coord].abs() * half[1]
                + axes[2][coord].abs() * half[2];
        }
        Self {
            center,
            axes,
            half,
            aabb_min: [center[0] - ext[0], center[1] - ext[1], center[2] - ext[2]],
            aabb_max: [center[0] + ext[0], center[1] + ext[1], center[2] + ext[2]],
        }
    }

    fn axis_aligned(min: [f64; 3], max: [f64; 3]) -> Self {
        let center = [
            (min[0] + max[0]) * 0.5,
            (min[1] + max[1]) * 0.5,
            (min[2] + max[2]) * 0.5,
        ];
        let half = [
            ((max[0] - min[0]) * 0.5).max(0.002),
            ((max[1] - min[1]) * 0.5).max(0.002),
            ((max[2] - min[2]) * 0.5).max(0.002),
        ];
        Self::from_center_axes_half(
            center,
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            half,
        )
    }

    fn yaw_box(center: [f64; 3], yaw_rad: f64, half_x: f64, half_y: f64, half_z: f64) -> Self {
        let (s, c) = yaw_rad.sin_cos();
        Self::from_center_axes_half(
            center,
            [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]],
            [half_x.max(0.002), half_y.max(0.002), half_z.max(0.002)],
        )
    }

    fn from_segment(a: [f64; 3], b: [f64; 3], width: f64, depth: f64) -> Option<Self> {
        let d = sub3(b, a);
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if len < 0.005 || !len.is_finite() {
            return None;
        }
        let u = [d[0] / len, d[1] / len, d[2] / len];
        let up_ref = if u[2].abs() < 0.92 {
            [0.0, 0.0, 1.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let side = norm3(cross3(up_ref, u))?;
        let ortho_up = norm3(cross3(u, side))?;
        let center = [
            (a[0] + b[0]) * 0.5,
            (a[1] + b[1]) * 0.5,
            (a[2] + b[2]) * 0.5,
        ];
        Some(Self::from_center_axes_half(
            center,
            [u, side, ortho_up],
            [
                len * 0.5,
                (width * 0.5).max(0.004),
                (depth * 0.5).max(0.004),
            ],
        ))
    }

    fn aabb_within(&self, other: &Self, margin: f64) -> bool {
        self.aabb_min[0] <= other.aabb_max[0] + margin
            && self.aabb_max[0] + margin >= other.aabb_min[0]
            && self.aabb_min[1] <= other.aabb_max[1] + margin
            && self.aabb_max[1] + margin >= other.aabb_min[1]
            && self.aabb_min[2] <= other.aabb_max[2] + margin
            && self.aabb_max[2] + margin >= other.aabb_min[2]
    }

    fn project_radius(&self, axis: [f64; 3]) -> f64 {
        dot3(self.axes[0], axis).abs() * self.half[0]
            + dot3(self.axes[1], axis).abs() * self.half[1]
            + dot3(self.axes[2], axis).abs() * self.half[2]
    }

    /// 15-axis 3D SAT signed separation distance:
    /// - Negative => penetration depth `(-dist)` along minimum translation axis.
    /// - Positive => lower-bound separation distance between the two OBBs.
    fn sat_signed_distance(&self, other: &Self) -> f64 {
        let t = sub3(other.center, self.center);
        let mut max_sep = f64::NEG_INFINITY;

        let mut test_axis = |raw_axis: [f64; 3]| {
            if let Some(axis) = norm3(raw_axis) {
                let dist = dot3(t, axis).abs();
                let r_sum = self.project_radius(axis) + other.project_radius(axis);
                let sep = dist - r_sum;
                if sep > max_sep {
                    max_sep = sep;
                }
            }
        };

        for a in self.axes {
            test_axis(a);
        }
        for b in other.axes {
            test_axis(b);
        }
        for a in self.axes {
            for b in other.axes {
                test_axis(cross3(a, b));
            }
        }
        max_sep
    }

    fn overlap_midpoint(&self, other: &Self) -> [f64; 3] {
        let mid = |i: usize| {
            let lo = self.aabb_min[i].max(other.aabb_min[i]);
            let hi = self.aabb_max[i].min(other.aabb_max[i]);
            if lo <= hi {
                (lo + hi) * 0.5
            } else {
                (self.center[i] + other.center[i]) * 0.5
            }
        };
        [mid(0), mid(1), mid(2)]
    }
}

/// A service needs a wall penetration only when its run axis actually
/// passes from one face to the other. Embedded runs and runs ending in a
/// wall-mounted device are normal construction and need no sleeve.
fn run_crosses_wall(wall: &Obb3, run: &Obb3) -> bool {
    let normal = wall.axes[1];
    let reach = [
        run.axes[0][0] * run.half[0],
        run.axes[0][1] * run.half[0],
        run.axes[0][2] * run.half[0],
    ];
    let a = sub3(run.center, reach);
    let b = [
        run.center[0] + reach[0],
        run.center[1] + reach[1],
        run.center[2] + reach[2],
    ];
    let sa = dot3(sub3(a, wall.center), normal);
    let sb = dot3(sub3(b, wall.center), normal);
    sa.abs() > wall.half[1] && sb.abs() > wall.half[1] && sa.signum() != sb.signum()
}

struct ClashSolid {
    discipline: ClashDiscipline,
    element: Option<Element>,
    label: String,
    obb: Obb3,
    slab_triangles: Option<Vec<TrianglePrism>>,
}

/// A triangle of the room outline extruded through the actual slab thickness.
/// The room AABB remains the broad phase; these prisms confirm the narrow phase.
struct TrianglePrism {
    triangle: [Point; 3],
    z_min: f64,
    z_max: f64,
}

impl TrianglePrism {
    fn signed_distance_and_center(&self, obb: &Obb3) -> (f64, [f64; 3]) {
        let mut separation = f64::NEG_INFINITY;
        let vertices = self.triangle.map(|p| [p.x, p.y, self.z_min]);
        let mut test_axis = |raw: [f64; 3]| {
            let Some(axis) = norm3(raw) else { return };
            let box_center = dot3(obb.center, axis);
            let box_radius = obb.project_radius(axis);
            let mut prism_min = f64::INFINITY;
            let mut prism_max = f64::NEG_INFINITY;
            for point in vertices {
                let lo = dot3(point, axis);
                let hi = lo + axis[2] * (self.z_max - self.z_min);
                prism_min = prism_min.min(lo).min(hi);
                prism_max = prism_max.max(lo).max(hi);
            }
            separation = separation.max(prism_min - box_center - box_radius);
            separation = separation.max(box_center - box_radius - prism_max);
        };

        for axis in obb.axes {
            test_axis(axis);
        }
        test_axis([0.0, 0.0, 1.0]);
        for edge in 0..3 {
            let a = self.triangle[edge];
            let b = self.triangle[(edge + 1) % 3];
            let direction = [b.x - a.x, b.y - a.y, 0.0];
            test_axis([-direction[1], direction[0], 0.0]);
            for box_axis in obb.axes {
                test_axis(cross3(box_axis, direction));
            }
        }
        for box_axis in obb.axes {
            test_axis(cross3(box_axis, [0.0, 0.0, 1.0]));
        }

        let min_x = self
            .triangle
            .iter()
            .map(|p| p.x)
            .fold(f64::INFINITY, f64::min);
        let min_y = self
            .triangle
            .iter()
            .map(|p| p.y)
            .fold(f64::INFINITY, f64::min);
        let max_x = self
            .triangle
            .iter()
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let max_y = self
            .triangle
            .iter()
            .map(|p| p.y)
            .fold(f64::NEG_INFINITY, f64::max);
        let tri_box = Obb3::axis_aligned([min_x, min_y, self.z_min], [max_x, max_y, self.z_max]);
        (separation, obb.overlap_midpoint(&tri_box))
    }
}

impl ClashSolid {
    fn signed_distance_and_center(&self, other: &Self) -> (f64, [f64; 3]) {
        if let Some(triangles) = &self.slab_triangles {
            return triangles
                .iter()
                .map(|triangle| triangle.signed_distance_and_center(&other.obb))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap_or((f64::INFINITY, self.obb.overlap_midpoint(&other.obb)));
        }
        if other.slab_triangles.is_some() {
            return other.signed_distance_and_center(self);
        }
        (
            self.obb.sat_signed_distance(&other.obb),
            self.obb.overlap_midpoint(&other.obb),
        )
    }
}

fn collect_active_floor_solids(project: &Project) -> Vec<ClashSolid> {
    let mut solids = Vec::new();
    let ceiling_h = project
        .active_floor()
        .map(|floor| floor.ceiling_height_m)
        .unwrap_or(project.wall_height)
        .max(0.5);
    let slab_h = project
        .active_floor()
        .map(|f| f.slab_thickness_m)
        .unwrap_or(0.15)
        .clamp(0.05, 0.50);
    let is_ground_floor = project.floors.levels.is_empty()
        || project
            .floors
            .levels
            .first()
            .is_some_and(|level| Some(level.id) == project.floors.active_floor_id);

    // 1. Structure: columns, footings, legacy beams, floor slabs.
    for fix in &project.fixtures {
        let (height, center_z) = fix.vertical_extent_3d(ceiling_h);
        match fix.kind {
            FixtureKind::Column | FixtureKind::TimberPost => {
                let yaw =
                    fix.angle_rad + f64::from(fix.quarter_turns) * std::f64::consts::FRAC_PI_2;
                solids.push(ClashSolid {
                    discipline: ClashDiscipline::Structure,
                    slab_triangles: None,
                    element: Some(Element::Fixture(fix.id)),
                    label: format!("{} #{}", fix.kind.label(), fix.id),
                    obb: Obb3::yaw_box(
                        [fix.center.x, fix.center.y, center_z],
                        yaw,
                        fix.width.max(0.08) * 0.5,
                        fix.depth.max(0.08) * 0.5,
                        height * 0.5,
                    ),
                });
                if fix.kind == FixtureKind::Column && is_ground_floor {
                    solids.push(ClashSolid {
                        discipline: ClashDiscipline::Structure,
                        slab_triangles: None,
                        element: Some(Element::Fixture(fix.id)),
                        label: format!("Base do pilar #{}", fix.id),
                        obb: Obb3::yaw_box(
                            [fix.center.x, fix.center.y, -0.30],
                            0.0,
                            (fix.width * 3.0).clamp(0.70, 1.40) * 0.5,
                            (fix.depth * 3.0).clamp(0.70, 1.40) * 0.5,
                            0.35 * 0.5,
                        ),
                    });
                }
            }
            FixtureKind::Footing | FixtureKind::PileCap => {
                let yaw = f64::from(fix.quarter_turns) * std::f64::consts::FRAC_PI_2;
                solids.push(ClashSolid {
                    discipline: ClashDiscipline::Structure,
                    slab_triangles: None,
                    element: Some(Element::Fixture(fix.id)),
                    label: format!("{} #{}", fix.kind.label(), fix.id),
                    obb: Obb3::yaw_box(
                        [fix.center.x, fix.center.y, center_z],
                        yaw,
                        fix.width.max(0.08) * 0.5,
                        fix.depth.max(0.08) * 0.5,
                        height * 0.5,
                    ),
                });
            }
            k if k.is_electrical() => {
                let yaw = f64::from(fix.quarter_turns) * std::f64::consts::FRAC_PI_2;
                solids.push(ClashSolid {
                    discipline: ClashDiscipline::Electrical,
                    slab_triangles: None,
                    element: Some(Element::Fixture(fix.id)),
                    label: format!("{} #{}", fix.kind.label(), fix.id),
                    obb: Obb3::yaw_box(
                        [fix.center.x, fix.center.y, center_z],
                        yaw,
                        fix.width.max(0.08) * 0.5,
                        fix.depth.max(0.08) * 0.5,
                        height * 0.5,
                    ),
                });
            }
            k if k.is_plumbing() => {
                let yaw = f64::from(fix.quarter_turns) * std::f64::consts::FRAC_PI_2;
                solids.push(ClashSolid {
                    discipline: ClashDiscipline::Plumbing,
                    slab_triangles: None,
                    element: Some(Element::Fixture(fix.id)),
                    label: format!("{} #{}", fix.kind.label(), fix.id),
                    obb: Obb3::yaw_box(
                        [fix.center.x, fix.center.y, center_z],
                        yaw,
                        fix.width.max(0.08) * 0.5,
                        fix.depth.max(0.08) * 0.5,
                        height * 0.5,
                    ),
                });
            }
            _ => {}
        }
    }

    for beam in &project.structure.beams {
        let Some((a, b)) = project.beam_endpoints(beam) else {
            continue;
        };
        let bw = beam.width_m.max(0.12);
        let bh = beam.height_m.max(0.20);
        let z_mid = (ceiling_h - bh * 0.5).max(bh * 0.5);
        if let Some(obb) = Obb3::from_segment([a.x, a.y, z_mid], [b.x, b.y, z_mid], bw, bh) {
            solids.push(ClashSolid {
                discipline: ClashDiscipline::Structure,
                slab_triangles: None,
                element: None,
                label: format!("Viga V{}", beam.id),
                obb,
            });
        }
    }

    // Room ceiling/floor structural slab volumes (above ceiling_h..ceiling_h + slab_h).
    for room in &project.rooms {
        if super::areas::is_uncovered_area_name(room.display_name()) {
            continue;
        }
        if let Some(poly) = project.room_polygon(room)
            && polygon_area(&poly) > 0.25
        {
            let mut min_x = f64::INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for p in &poly {
                min_x = min_x.min(p.x);
                min_y = min_y.min(p.y);
                max_x = max_x.max(p.x);
                max_y = max_y.max(p.y);
            }
            let triangles: Vec<_> = triangulate_polygon(&poly)
                .into_iter()
                .filter(|tri| {
                    let centroid = Point::new(
                        (tri[0].x + tri[1].x + tri[2].x) / 3.0,
                        (tri[0].y + tri[1].y + tri[2].y) / 3.0,
                    );
                    !project
                        .shafts
                        .iter()
                        .any(|shaft| polygon_contains_point(&shaft.outline, centroid))
                })
                .map(|triangle| TrianglePrism {
                    triangle,
                    z_min: -slab_h,
                    z_max: 0.0,
                })
                .collect();
            if triangles.is_empty() {
                continue;
            }
            solids.push(ClashSolid {
                discipline: ClashDiscipline::Structure,
                slab_triangles: Some(triangles),
                element: Some(Element::Room(room.id)),
                label: format!("Laje {}", room.display_name()),
                obb: Obb3::axis_aligned([min_x, min_y, -slab_h], [max_x, max_y, 0.0]),
            });
        }
    }

    // 2. Unified 3D Runs (Structure beams/strip footings, Plumbing pipes/ducts, Electrical conduits/trays/cables).
    for run in &project.runs {
        let ty = project.resolve_run_type(run);
        let geom = RunGeom::of(0.0, run, &ty);
        let disc = match run.kind {
            RunKind::Beam | RunKind::StripFooting => ClashDiscipline::Structure,
            RunKind::Pipe | RunKind::Duct => ClashDiscipline::Plumbing,
            RunKind::Conduit
            | RunKind::Cable
            | RunKind::CableTray
            | RunKind::Wire
            | RunKind::DownConductor
            | RunKind::GroundConductor => ClashDiscipline::Electrical,
        };
        if let Some(obb) = Obb3::from_segment(geom.a, geom.b, geom.width_m, geom.depth_m) {
            solids.push(ClashSolid {
                discipline: disc,
                slab_triangles: None,
                element: Some(Element::Run(run.id)),
                label: format!("{} #{} ({})", run.kind.label(), run.id, run.type_name),
                obb,
            });
        }
    }

    // 3. Architecture: openings (clear passage volumes) and stairs/ramps (headroom clearance volumes).
    for wall in &project.walls {
        if wall.shape.curtain.is_some() {
            continue;
        }
        let line = wall.centerline();
        if line.len() < 2 {
            continue;
        }
        let wall_label = format!("Parede #{}", wall.id);
        let mut add_piece = |a: Point, b: Point, z_bottom: f64, z_top: f64| {
            if z_top - z_bottom < 0.005 {
                return;
            }
            if let Some(obb) = Obb3::from_segment(
                [a.x, a.y, (z_bottom + z_top) * 0.5],
                [b.x, b.y, (z_bottom + z_top) * 0.5],
                wall.thickness(),
                z_top - z_bottom,
            ) {
                solids.push(ClashSolid {
                    discipline: ClashDiscipline::Architecture,
                    element: Some(Element::Wall(wall.id)),
                    label: wall_label.clone(),
                    obb,
                    slab_triangles: None,
                });
            }
        };
        if wall.is_arc() {
            for pair in line.windows(2) {
                let midpoint = pair[0].midpoint(pair[1]);
                let height = wall.height_at(ceiling_h, midpoint).max(0.0);
                add_piece(pair[0], pair[1], 0.0, height);
            }
            continue;
        }

        let length = wall.length();
        if length < 0.05 {
            continue;
        }
        let dir = wall.end.minus(wall.start).scaled(1.0 / length);
        let at = |s: f64| wall.start.translated(dir.scaled(s));
        let top_at = |s: f64| wall.height_at(ceiling_h, at(s)).max(0.0);
        let mut openings: Vec<_> = project
            .openings
            .iter()
            .filter(|opening| opening.wall_id == wall.id)
            .map(|opening| {
                let center = opening.t * length;
                let half = opening.width() * 0.5;
                (
                    (center - half).max(0.0),
                    (center + half).min(length),
                    opening,
                )
            })
            .filter(|(start, end, _)| end - start > 0.05)
            .collect();
        openings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cursor = 0.0;
        for (start, end, opening) in openings {
            if start > cursor + 0.005 {
                add_piece(at(cursor), at(start), 0.0, top_at((cursor + start) * 0.5));
            }
            let mid_top = top_at((start + end) * 0.5);
            let sill = opening.sill().max(0.0).min(mid_top);
            if sill > 0.005 {
                add_piece(at(start), at(end), 0.0, sill);
            }
            let head = (sill + opening.height().unwrap_or(mid_top)).min(mid_top);
            if mid_top - head > 0.005 {
                add_piece(at(start), at(end), head, mid_top);
            }
            cursor = cursor.max(end);
        }
        if length > cursor + 0.005 {
            add_piece(at(cursor), at(length), 0.0, top_at((cursor + length) * 0.5));
        }
    }

    for op in &project.openings {
        let Some(wall) = project.walls.iter().find(|w| w.id == op.wall_id) else {
            continue;
        };
        let len = wall.length();
        if len < 0.05 {
            continue;
        }
        let dir = Point::new(
            (wall.end.x - wall.start.x) / len,
            (wall.end.y - wall.start.y) / len,
        );
        let yaw = dir.y.atan2(dir.x);
        let cx = wall.start.x + dir.x * (op.t * len);
        let cy = wall.start.y + dir.y * (op.t * len);
        let op_w = op.width();
        let op_h = op
            .height()
            .unwrap_or(if op.kind.is_door() { 2.10 } else { 1.00 });
        let sill = op.sill();
        let kind_lbl = match op.kind {
            OpeningKind::Door | OpeningKind::SaloonDoor => "Porta",
            OpeningKind::Window => "Janela",
            OpeningKind::Gap => "Vão",
            OpeningKind::Gate => "Portão",
        };
        solids.push(ClashSolid {
            discipline: ClashDiscipline::Architecture,
            slab_triangles: None,
            element: Some(Element::Opening(op.id)),
            label: format!("{kind_lbl} #{}", op.id),
            obb: Obb3::yaw_box(
                [cx, cy, sill + op_h * 0.5],
                yaw,
                op_w * 0.5,
                wall.thickness().max(0.14) * 0.5,
                op_h * 0.5,
            ),
        });
    }

    for circ in &project.circulations {
        let steps = circ.stair_step_polygons();
        if !steps.is_empty() {
            let mut min_x = f64::INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            let mut max_z = 0.0_f64;
            for (poly, z_top) in &steps {
                max_z = max_z.max(*z_top);
                for p in poly {
                    min_x = min_x.min(p.x);
                    min_y = min_y.min(p.y);
                    max_x = max_x.max(p.x);
                    max_y = max_y.max(p.y);
                }
            }
            if min_x.is_finite() && max_x > min_x && max_y > min_y {
                let lbl = if circ.name.trim().is_empty() {
                    format!("Escada #{}", circ.id)
                } else {
                    circ.name.clone()
                };
                solids.push(ClashSolid {
                    discipline: ClashDiscipline::Architecture,
                    slab_triangles: None,
                    element: None,
                    label: lbl,
                    obb: Obb3::axis_aligned(
                        [min_x, min_y, 0.0],
                        [max_x, max_y, (max_z + 2.0).min(ceiling_h + 2.0)],
                    ),
                });
            }
        }
    }

    solids
}

fn collect_clash_solids(project: &Project) -> Vec<ClashSolid> {
    if project.floors.levels.is_empty() {
        return collect_active_floor_solids(project);
    }

    // Switching on a single snapshot gives every inactive storey the same live
    // project context (run types, room polygons, beam supports) as the active one.
    let mut snapshot = project.clone();
    let floor_ids: Vec<u64> = snapshot
        .floors
        .levels
        .iter()
        .map(|floor| floor.id)
        .collect();
    let mut solids = Vec::new();
    for floor_id in floor_ids {
        if snapshot.switch_floor(floor_id).is_err() {
            continue;
        }
        let elevation_m = snapshot
            .active_floor()
            .map(|floor| floor.elevation_m)
            .unwrap_or(0.0);
        let mut floor_solids = collect_active_floor_solids(&snapshot);
        for solid in &mut floor_solids {
            solid.obb.translate_z(elevation_m);
            if let Some(triangles) = &mut solid.slab_triangles {
                for triangle in triangles {
                    triangle.z_min += elevation_m;
                    triangle.z_max += elevation_m;
                }
            }
        }
        solids.extend(floor_solids);
    }
    solids
}

/// Runs the 3D cross-discipline clash & clearance engine over `project` using `rules`.
pub fn detect_clashes_3d(project: &Project, rules: &[ClashRule]) -> ClashReport {
    let solids = collect_clash_solids(project);
    let active_rules: Vec<&ClashRule> = rules.iter().filter(|r| r.enabled).collect();
    let mut clashes: Vec<Clash3D> = Vec::new();
    let mut next_id = 1usize;

    for (i, sa) in solids.iter().enumerate() {
        for sb in &solids[i + 1..] {
            if sa.discipline == sb.discipline || (sa.element.is_some() && sa.element == sb.element)
            {
                continue;
            }
            // Only a service run crossing from one face to the other needs a
            // sleeve. Walls intentionally meet structure and hold mounted or
            // embedded equipment; openings and stairs retain their own rules.
            let wall_pair = match (sa.element, sb.element) {
                (Some(Element::Wall(_)), _) => Some((sa, sb)),
                (_, Some(Element::Wall(_))) => Some((sb, sa)),
                _ => None,
            };
            if let Some((wall, other)) = wall_pair
                && (other.discipline == ClashDiscipline::Structure
                    || !matches!(other.element, Some(Element::Run(_)))
                    || !run_crosses_wall(&wall.obb, &other.obb))
            {
                continue;
            }
            // Find matching active rule for this discipline pair.
            let Some(rule) = active_rules.iter().find(|r| {
                (r.discipline_a == sa.discipline && r.discipline_b == sb.discipline)
                    || (r.discipline_a == sb.discipline && r.discipline_b == sa.discipline)
            }) else {
                continue;
            };
            let min_clear = rule.min_clearance_m.max(0.0);
            if !sa.obb.aabb_within(&sb.obb, min_clear) {
                continue;
            }
            let (signed_dist, center) = sa.signed_distance_and_center(sb);
            if signed_dist < -HARD_OVERLAP_EPS_M {
                let pen = -signed_dist;
                let summary = format!(
                    "Interferência física ({:.1} cm de penetração) entre {} e {}.",
                    pen * 100.0,
                    sa.label,
                    sb.label
                );
                clashes.push(Clash3D {
                    id: next_id,
                    rule_id: rule.id.clone(),
                    severity: ClashSeverity::HardCollision,
                    discipline_a: sa.discipline,
                    discipline_b: sb.discipline,
                    element_a: sa.element,
                    element_b: sb.element,
                    label_a: sa.label.clone(),
                    label_b: sb.label.clone(),
                    center_3d: center,
                    penetration_m: pen,
                    distance_m: 0.0,
                    summary,
                });
                next_id += 1;
            } else if signed_dist < min_clear {
                let gap = signed_dist.max(0.0);
                let summary = format!(
                    "Folga de {:.1} cm entre {} e {} abaixo do mínimo exigido ({:.1} cm).",
                    gap * 100.0,
                    sa.label,
                    sb.label,
                    min_clear * 100.0
                );
                clashes.push(Clash3D {
                    id: next_id,
                    rule_id: rule.id.clone(),
                    severity: ClashSeverity::ClearanceViolation,
                    discipline_a: sa.discipline,
                    discipline_b: sb.discipline,
                    element_a: sa.element,
                    element_b: sb.element,
                    label_a: sa.label.clone(),
                    label_b: sb.label.clone(),
                    center_3d: center,
                    penetration_m: 0.0,
                    distance_m: gap,
                    summary,
                });
                next_id += 1;
            }
        }
    }

    // Sort hard collisions first, deepest penetration first.
    clashes.sort_by(|a, b| {
        let rank = |s: ClashSeverity| match s {
            ClashSeverity::HardCollision => 0u8,
            ClashSeverity::ClearanceViolation => 1u8,
        };
        rank(a.severity)
            .cmp(&rank(b.severity))
            .then_with(|| b.penetration_m.total_cmp(&a.penetration_m))
            .then_with(|| a.distance_m.total_cmp(&b.distance_m))
    });
    for (idx, c) in clashes.iter_mut().enumerate() {
        c.id = idx + 1;
    }

    let hard_count = clashes
        .iter()
        .filter(|c| c.severity == ClashSeverity::HardCollision)
        .count();
    let clearance_count = clashes.len() - hard_count;
    let summary = if clashes.is_empty() {
        format!(
            "Nenhuma colisão 3D detectada ({} sólido(s) avaliados em {} regra(s)).",
            solids.len(),
            active_rules.len()
        )
    } else {
        format!(
            "{} interferência(s) 3D: {} colisão(ões) rígida(s) e {} folga(s) insuficiente(s).",
            clashes.len(),
            hard_count,
            clearance_count
        )
    };

    ClashReport {
        rules_checked: active_rules.len(),
        solids_checked: solids.len(),
        hard_count,
        clearance_count,
        clashes,
        summary,
    }
}

impl Project {
    /// Runs cross-discipline 3D clash & clearance detection with the default ruleset (Phase 5.8).
    pub fn detect_clashes_3d(&self) -> ClashReport {
        detect_clashes_3d(self, &ClashRule::defaults())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::runs::{Justify, Run};
    use crate::domain::structure::BeamSupport;
    use crate::domain::view3d::{DisciplineFilter3D, Scene3D};

    #[test]
    fn detects_hard_beam_vs_pipe_collision_and_electrical_clearance_violation() {
        let mut p = Project::default();
        p.wall_height = 3.0;
        p.add_room(Point::new(0.0, 0.0), Point::new(6.0, 4.0), "Sala")
            .unwrap();

        // 1. Structural beam at Z = 2.60 m spanning X = 0..6 m along Y = 2.0 m.
        let _beam_id = p
            .add_run(Run {
                id: 0,
                kind: RunKind::Beam,
                type_name: "Viga 20x40".to_owned(),
                start: Point::new(0.0, 2.0),
                end: Point::new(6.0, 2.0),
                offset_m: 2.60,
                end_offset_m: None,
                justify: Justify::Centre,
                join: true,
                system: "Estrutura".to_owned(),
                layer_id: None,
                params: Default::default(),
            })
            .unwrap();

        // 2. Plumbing pipe piercing straight through the beam at (3.0, 2.0, 2.60) -> HARD COLLISION!
        let _pipe_id = p
            .add_run(Run {
                id: 0,
                kind: RunKind::Pipe,
                type_name: "PVC Esgoto 100 mm".to_owned(),
                start: Point::new(3.0, 0.5),
                end: Point::new(3.0, 3.5),
                offset_m: 2.60,
                end_offset_m: None,
                justify: Justify::Centre,
                join: true,
                system: "Esgoto".to_owned(),
                layer_id: None,
                params: Default::default(),
            })
            .unwrap();

        // 3. Electrical conduit passing at Y=1.0, Z=2.65 m — ~2.5 cm clear of the pipe -> CLEARANCE VIOLATION (< 5 cm)!
        let _cond_id = p
            .add_run(Run {
                id: 0,
                kind: RunKind::Conduit,
                type_name: "Eletroduto 25 mm".to_owned(),
                start: Point::new(2.0, 1.0),
                end: Point::new(4.0, 1.0),
                offset_m: 2.65,
                end_offset_m: None,
                justify: Justify::Centre,
                join: true,
                system: "Elétrica".to_owned(),
                layer_id: None,
                params: Default::default(),
            })
            .unwrap();

        let report = p.detect_clashes_3d();
        assert!(
            report.hard_count >= 1,
            "expected hard beam×pipe collision: {report:?}"
        );
        assert!(
            report.clashes.iter().any(|c| {
                c.severity == ClashSeverity::HardCollision
                    && ((c.discipline_a == ClashDiscipline::Structure
                        && c.discipline_b == ClashDiscipline::Plumbing)
                        || (c.discipline_a == ClashDiscipline::Plumbing
                            && c.discipline_b == ClashDiscipline::Structure))
            }),
            "beam×pipe hard collision missing: {:?}",
            report.clashes
        );
        assert!(
            report.clashes.iter().any(|c| {
                (c.discipline_a == ClashDiscipline::Plumbing
                    && c.discipline_b == ClashDiscipline::Electrical)
                    || (c.discipline_a == ClashDiscipline::Electrical
                        && c.discipline_b == ClashDiscipline::Plumbing)
            }),
            "pipe×conduit clearance violation missing: {:?}",
            report.clashes
        );

        // Verify CSV & BCF export pipeline from ClashReport!
        let csv = report.to_csv();
        assert!(csv.contains("Colisão rígida"));
        let markups = report.to_markups();
        assert_eq!(markups.len(), report.clashes.len());
        let bcf =
            crate::io::bcf::export_markups_to_bcf(&p, &markups, crate::io::bcf::BcfVersion::V2_1)
                .unwrap();
        assert!(bcf.len() > 200);
    }

    #[test]
    fn vertically_separated_pipes_and_beams_produce_zero_clashes() {
        let mut p = Project::default();
        p.wall_height = 3.0;
        let _beam = p
            .add_run(Run {
                id: 0,
                kind: RunKind::Beam,
                type_name: "Viga 20x40".to_owned(),
                start: Point::new(0.0, 2.0),
                end: Point::new(5.0, 2.0),
                offset_m: 2.75,
                end_offset_m: None,
                justify: Justify::Centre,
                join: true,
                system: "Estrutura".to_owned(),
                layer_id: None,
                params: Default::default(),
            })
            .unwrap();
        let _pipe = p
            .add_run(Run {
                id: 0,
                kind: RunKind::Pipe,
                type_name: "PVC Água Fria 25 mm".to_owned(),
                start: Point::new(2.5, 0.5),
                end: Point::new(2.5, 3.5),
                offset_m: 1.20,
                end_offset_m: None,
                justify: Justify::Centre,
                join: true,
                system: "Água fria".to_owned(),
                layer_id: None,
                params: Default::default(),
            })
            .unwrap();

        let report = p.detect_clashes_3d();
        assert_eq!(
            report.clashes.len(),
            0,
            "unexpected clashes: {:?}",
            report.clashes
        );
    }

    #[test]
    fn clashes_include_inactive_storeys_at_absolute_elevation() {
        let mut p = Project::default();
        p.ensure_default_floor();
        p.set_storey_height(3.0);
        let ground_id = p.floors.active_floor_id.unwrap();
        let column_id = p
            .add_fixture(FixtureKind::Column, Point::new(2.0, 2.0), 0.3, 0.3, 0)
            .unwrap();
        let upper_id = p.add_floor("Upper", true, false);
        let pipe_id = p
            .add_run(Run {
                id: 0,
                kind: RunKind::Pipe,
                type_name: "PVC 25 mm".to_owned(),
                start: Point::new(1.5, 2.0),
                end: Point::new(2.5, 2.0),
                offset_m: -0.25,
                end_offset_m: None,
                justify: Justify::Centre,
                join: true,
                system: "Água".to_owned(),
                layer_id: None,
                params: Default::default(),
            })
            .unwrap();
        p.switch_floor(ground_id).unwrap();

        let report = p.detect_clashes_3d();
        let clash = report.clashes.iter().find(|c| {
            [c.element_a, c.element_b].contains(&Some(Element::Fixture(column_id)))
                && [c.element_a, c.element_b].contains(&Some(Element::Run(pipe_id)))
        });
        assert!(clash.is_some(), "missing cross-storey clash: {report:?}");
        let clash = clash.unwrap();
        assert!(clash.center_3d[2] > 2.8 && clash.center_3d[2] < 3.0);
        assert_eq!(p.floors.active_floor_id, Some(ground_id));
        assert!(p.floors.levels.iter().any(|floor| floor.id == upper_id));
    }

    #[test]
    fn l_shaped_slab_uses_its_polygon_and_uncovered_rooms_have_no_slab() {
        let mut p = Project::default();
        let room_id = p
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 4.0), "Sala")
            .unwrap();
        p.rooms
            .iter_mut()
            .find(|r| r.id == room_id)
            .unwrap()
            .frozen_outline = Some(vec![
            Point::new(0.0, 0.0),
            Point::new(4.0, 0.0),
            Point::new(4.0, 1.0),
            Point::new(1.0, 1.0),
            Point::new(1.0, 4.0),
            Point::new(0.0, 4.0),
        ]);
        let add_pipe = |project: &mut Project, y: f64| {
            project
                .add_run(Run {
                    id: 0,
                    kind: RunKind::Pipe,
                    type_name: "PVC 25 mm".to_owned(),
                    start: Point::new(2.5, y),
                    end: Point::new(3.5, y),
                    offset_m: -0.05,
                    end_offset_m: None,
                    justify: Justify::Centre,
                    join: true,
                    system: "Água".to_owned(),
                    layer_id: None,
                    params: Default::default(),
                })
                .unwrap()
        };
        let void_pipe = add_pipe(&mut p, 3.0);
        let slab_pipe = add_pipe(&mut p, 0.5);
        let report = p.detect_clashes_3d();
        let meets_slab = |id| {
            report.clashes.iter().any(|c| {
                [c.element_a, c.element_b].contains(&Some(Element::Run(id)))
                    && [c.element_a, c.element_b].contains(&Some(Element::Room(room_id)))
            })
        };
        assert!(!meets_slab(void_pipe), "false clash in L void: {report:?}");
        assert!(
            meets_slab(slab_pipe),
            "real slab crossing missing: {report:?}"
        );

        p.rooms.iter_mut().find(|r| r.id == room_id).unwrap().name = "Jardim".to_owned();
        let report = p.detect_clashes_3d();
        assert!(report.clashes.iter().all(|c| {
            c.element_a != Some(Element::Room(room_id))
                && c.element_b != Some(Element::Room(room_id))
        }));
    }

    #[test]
    fn wall_body_clashes_with_pipe_but_explicit_gap_is_void() {
        let mut p = Project::default();
        let wall_id = p
            .add_wall(Point::new(0.0, 2.0), Point::new(4.0, 2.0))
            .unwrap();
        p.add_opening_sized(wall_id, OpeningKind::Gap, 0.75, Some(1.0))
            .unwrap();
        let add_pipe = |project: &mut Project, x: f64| {
            project
                .add_run(Run {
                    id: 0,
                    kind: RunKind::Pipe,
                    type_name: "PVC 25 mm".to_owned(),
                    start: Point::new(x, 1.0),
                    end: Point::new(x, 3.0),
                    offset_m: 1.0,
                    end_offset_m: None,
                    justify: Justify::Centre,
                    join: true,
                    system: "Água".to_owned(),
                    layer_id: None,
                    params: Default::default(),
                })
                .unwrap()
        };
        let wall_pipe = add_pipe(&mut p, 1.0);
        let gap_pipe = add_pipe(&mut p, 3.0);
        let report = p.detect_clashes_3d();
        let meets_wall = |id| {
            report.clashes.iter().any(|c| {
                [c.element_a, c.element_b].contains(&Some(Element::Run(id)))
                    && [c.element_a, c.element_b].contains(&Some(Element::Wall(wall_id)))
            })
        };
        assert!(
            meets_wall(wall_pipe),
            "pipe through wall missed: {report:?}"
        );
        assert!(!meets_wall(gap_pipe), "gap is not solid: {report:?}");
    }

    #[test]
    fn runs_embedded_in_a_wall_or_ending_in_it_are_not_wall_clashes() {
        let mut p = Project::default();
        let wall_id = p
            .add_wall(Point::new(0.0, 2.0), Point::new(4.0, 2.0))
            .unwrap();
        let mut add_run = |kind: RunKind, a: Point, b: Point, z: f64| {
            p.add_run(Run {
                id: 0,
                kind,
                type_name: kind.default_type_name().to_owned(),
                start: a,
                end: b,
                offset_m: z,
                end_offset_m: None,
                justify: Justify::Centre,
                join: true,
                system: String::new(),
                layer_id: None,
                params: Default::default(),
            })
            .unwrap()
        };
        // A conduit running inside the masonry, as Brazilian walls carry
        // them, and a pipe coming to an outlet in the wall: the whole
        // detection, not only the geometry, must leave them out.
        let embedded = add_run(
            RunKind::Conduit,
            Point::new(0.5, 2.0),
            Point::new(3.5, 2.0),
            1.3,
        );
        let ending = add_run(
            RunKind::Pipe,
            Point::new(2.0, 1.0),
            Point::new(2.0, 2.0),
            0.6,
        );
        let report = p.detect_clashes_3d();
        for id in [embedded, ending] {
            assert!(
                !report.clashes.iter().any(|c| {
                    [c.element_a, c.element_b].contains(&Some(Element::Run(id)))
                        && [c.element_a, c.element_b].contains(&Some(Element::Wall(wall_id)))
                }),
                "run {id} is not a wall clash: {report:?}"
            );
        }
    }

    #[test]
    fn only_runs_that_pass_through_both_wall_faces_need_penetration() {
        let wall = Obb3::from_segment([0.0, 2.0, 1.0], [4.0, 2.0, 1.0], 0.20, 2.0).unwrap();
        let through = Obb3::from_segment([1.0, 1.0, 1.0], [1.0, 3.0, 1.0], 0.03, 0.03).unwrap();
        let embedded = Obb3::from_segment([1.0, 2.0, 1.0], [3.0, 2.0, 1.0], 0.03, 0.03).unwrap();
        let terminating = Obb3::from_segment([1.0, 1.0, 1.0], [1.0, 2.0, 1.0], 0.03, 0.03).unwrap();
        assert!(run_crosses_wall(&wall, &through));
        assert!(!run_crosses_wall(&wall, &embedded));
        assert!(!run_crosses_wall(&wall, &terminating));
    }

    #[test]
    fn secondary_beams_supported_by_beams_enter_the_clash_model() {
        let mut p = Project::default();
        let columns: Vec<_> = [(0.0, 0.0), (4.0, 0.0), (0.0, 4.0), (4.0, 4.0)]
            .into_iter()
            .map(|(x, y)| {
                p.add_fixture(FixtureKind::Column, Point::new(x, y), 0.3, 0.3, 0)
                    .unwrap()
            })
            .collect();
        let first = p.add_beam(columns[0], columns[1], 0.15, 0.40).unwrap();
        let second = p.add_beam(columns[2], columns[3], 0.15, 0.40).unwrap();
        let secondary = p
            .add_beam_on_supports(
                BeamSupport::Beam {
                    beam_id: first,
                    t: 0.5,
                },
                BeamSupport::Beam {
                    beam_id: second,
                    t: 0.5,
                },
                0.15,
                0.35,
            )
            .unwrap();
        let solids = collect_active_floor_solids(&p);
        let beam = solids
            .iter()
            .find(|solid| solid.label == format!("Viga V{secondary}"))
            .expect("secondary beam missing from clash solids");
        assert!(beam.obb.center[0] > 1.9 && beam.obb.center[0] < 2.1);
        assert!(beam.obb.center[1] > 1.9 && beam.obb.center[1] < 2.1);

        let pipe_z = p.wall_height - 0.20;
        let pipe_id = p
            .add_run(Run {
                id: 0,
                kind: RunKind::Pipe,
                type_name: "PVC 25 mm".to_owned(),
                start: Point::new(1.5, 2.0),
                end: Point::new(2.5, 2.0),
                offset_m: pipe_z,
                end_offset_m: None,
                justify: Justify::Centre,
                join: true,
                system: "Água".to_owned(),
                layer_id: None,
                params: Default::default(),
            })
            .unwrap();
        let report = p.detect_clashes_3d();
        let beam_label = format!("Viga V{secondary}");
        assert!(
            report.clashes.iter().any(|clash| {
                [clash.label_a.as_str(), clash.label_b.as_str()].contains(&beam_label.as_str())
                    && [clash.element_a, clash.element_b].contains(&Some(Element::Run(pipe_id)))
            }),
            "secondary beam vs pipe clash missing: {report:?}"
        );
    }

    #[test]
    fn clash_fixture_heights_match_the_3d_view() {
        let mut p = Project::default();
        p.ensure_default_floor();
        p.set_storey_height(3.2);
        p.set_terrain(Point::new(-2.0, -2.0), Point::new(15.0, 5.0));
        let cases = [
            (FixtureKind::Column, 1.60, 3.20),
            (FixtureKind::Footing, -0.30, 0.35),
            (FixtureKind::Panel, 1.15, 0.22),
            (FixtureKind::TelecomRack, 0.90, 1.80),
            (FixtureKind::Washbasin, 0.38, 0.75),
        ];
        let ids: Vec<_> = cases
            .iter()
            .enumerate()
            .map(|(index, (kind, _, _))| {
                p.add_fixture(
                    *kind,
                    Point::new(2.0 + index as f64 * 2.0, 2.0),
                    0.4,
                    0.3,
                    0,
                )
                .unwrap()
            })
            .collect();
        let solids = collect_active_floor_solids(&p);
        for ((kind, center_z, height), id) in cases.into_iter().zip(ids.iter().copied()) {
            let label = format!("{} #{id}", kind.label());
            let solid = solids.iter().find(|solid| solid.label == label).unwrap();
            assert!((solid.obb.center[2] - center_z).abs() < 1e-9, "{label}");
            assert!((solid.obb.half[2] * 2.0 - height).abs() < 1e-9, "{label}");
        }

        let scene = Scene3D::build(&p, DisciplineFilter3D::All);
        for ((kind, center_z, height), id) in cases.iter().zip(&ids) {
            let matches_view = scene.instance_meta.iter().any(|instance| {
                instance.element == Some(Element::Fixture(*id))
                    && ((f64::from(instance.bounds.min.z + instance.bounds.max.z) * 0.5)
                        - *center_z)
                        .abs()
                        < 1e-4
                    && ((f64::from(instance.bounds.max.z - instance.bounds.min.z)) - *height).abs()
                        < 1e-4
            });
            assert!(
                matches_view,
                "{} #{id} differs from its 3D instance",
                kind.label()
            );
        }

        p.floors.levels[0].ceiling_height_m = 1.60;
        let shorter = collect_active_floor_solids(&p);
        let column = shorter
            .iter()
            .find(|solid| solid.label == format!("{} #{}", FixtureKind::Column.label(), ids[0]))
            .unwrap();
        assert!((column.obb.center[2] - 0.80).abs() < 1e-9);
        assert!((column.obb.half[2] * 2.0 - 1.60).abs() < 1e-9);
    }
}
