//! Procedural 3D reinforcing bar geometry (`RebarBar3D`) generated from structural analysis
//! and preliminary reinforcement sizing (ABNT NBR 6118).
//!
//! Coordinates live in Trazo's model space (`x, y` in plan metres, `z` upward from floor base
//! metres). Steel sections and framed timber/LSF slabs are omitted automatically.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::domain::fixtures::FixtureKind;
use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::structure::{BeamSupport, SlabKind, StructureReport};

use super::{BeamTopBars, ReinforcementReport};

/// Structural bar role used for mark ranking, coloring and 3D filtering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RebarRole {
    Bottom,
    TopContinuous,
    TopLeft,
    TopRight,
    Stirrup,
    Longitudinal,
    Tie,
    MeshX,
    MeshY,
    FootingX,
    FootingY,
}

impl RebarRole {
    pub fn rank(self) -> u8 {
        match self {
            Self::Bottom | Self::Longitudinal => 0,
            Self::TopContinuous | Self::TopLeft | Self::TopRight => 1,
            Self::MeshX | Self::MeshY | Self::FootingX | Self::FootingY => 2,
            Self::Stirrup | Self::Tie => 3,
        }
    }

    pub fn layer_name(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::TopContinuous | Self::TopLeft | Self::TopRight => "top",
            Self::Stirrup => "stirrup",
            Self::Longitudinal => "longitudinal",
            Self::Tie => "tie",
            Self::MeshX | Self::MeshY | Self::FootingX | Self::FootingY => "mesh",
        }
    }

    pub fn color_rgba(self) -> [f32; 4] {
        match self {
            Self::Bottom | Self::Longitudinal => [0.84, 0.18, 0.16, 1.0],
            Self::TopContinuous | Self::TopLeft | Self::TopRight => [0.78, 0.36, 0.08, 1.0],
            Self::Stirrup | Self::Tie => [0.10, 0.50, 0.80, 1.0],
            Self::MeshX | Self::MeshY | Self::FootingX | Self::FootingY => [0.85, 0.44, 0.12, 1.0],
        }
    }
}

/// One physical bent reinforcing bar in 3D space (plan `(x, y)` metres, `z` metres from floor datum).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RebarBar3D {
    pub id: u64,
    pub host_id: u64,
    pub host_label: String,
    pub role: RebarRole,
    pub grade: String,
    pub diameter_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing_m: Option<f64>,
    pub path: Vec<[f64; 3]>,
}

impl RebarBar3D {
    pub fn total_length_m(&self) -> f64 {
        self.path
            .windows(2)
            .map(|w| {
                let dx = w[1][0] - w[0][0];
                let dy = w[1][1] - w[0][1];
                let dz = w[1][2] - w[0][2];
                (dx * dx + dy * dy + dz * dz).sqrt()
            })
            .sum()
    }
}

fn bar_grade(diameter_mm: f64) -> String {
    if diameter_mm < 5.5 {
        "CA-60".to_owned()
    } else {
        "CA-50".to_owned()
    }
}

fn column_perimeter_offsets(width: f64, depth: f64, cover: f64, count: u32) -> Vec<(f64, f64)> {
    let hw = (width * 0.5 - cover).max(0.02);
    let hd = (depth * 0.5 - cover).max(0.02);
    let mut pts = vec![(-hw, -hd), (hw, -hd), (hw, hd), (-hw, hd)];
    let extra = count.saturating_sub(4) as usize;
    for k in 0..extra {
        let side = k % 4;
        let idx = k / 4 + 1;
        let n_on_side = extra / 4 + usize::from(extra % 4 > side) + 1;
        let frac = idx as f64 / (n_on_side as f64);
        let p = match side {
            0 => (-hw + 2.0 * hw * frac, -hd),
            1 => (hw, -hd + 2.0 * hd * frac),
            2 => (hw - 2.0 * hw * frac, hd),
            _ => (-hw, hd - 2.0 * hd * frac),
        };
        pts.push(p);
    }
    pts
}

/// Generates explicit 3D bars (`RebarBar3D`) for all reinforced concrete beams, columns, footings,
/// and solid/ribbed concrete slabs (automatically skipping steel profiles & framed floors).
pub fn build_rebar_3d(
    project: &Project,
    structure: &StructureReport,
    reinf: &ReinforcementReport,
) -> Vec<RebarBar3D> {
    let mut bars = Vec::new();
    let mut next_id = 1_u64;
    let storey_h = project.wall_height.max(2.0);
    let col_map: HashMap<u64, Point> = project
        .fixtures
        .iter()
        .filter(|f| f.kind == FixtureKind::Column)
        .map(|f| (f.id, f.center))
        .collect();

    // 1. Beams.
    for breinf in &reinf.beams {
        if project
            .structure
            .steel_members
            .contains_key(&breinf.beam_id)
        {
            continue;
        }
        let Some(beam) = project
            .structure
            .beams
            .iter()
            .find(|b| b.id == breinf.beam_id)
        else {
            continue;
        };
        let Some((p_start, p_end)) = project.beam_endpoints(beam) else {
            continue;
        };
        let Some(dir) = p_end.minus(p_start).normalized() else {
            continue;
        };
        let perp = Point::new(-dir.y, dir.x);
        let span = p_start.distance(p_end).max(0.2);
        let cover = 0.030;
        let stirrup_r = breinf.stirrups.diameter_mm * 1e-3;
        let z_top = storey_h;
        let z_bot = z_top - breinf.height_m;
        let z_pos = z_bot + cover + stirrup_r + breinf.bottom.diameter_mm * 0.5e-3;
        let z_neg_top = z_top - cover - stirrup_r - breinf.top.left().diameter_mm * 0.5e-3;
        let hook_up = (breinf.height_m - 2.0 * cover - 0.03).clamp(0.08, 0.25);

        let pt_3d = |s: f64, across: f64, z: f64| -> [f64; 3] {
            [
                p_start.x + dir.x * s + perp.x * across,
                p_start.y + dir.y * s + perp.y * across,
                z,
            ]
        };

        // Longitudinal bottom bars across one layer.
        let n_bot = breinf.bottom.count.max(2);
        let clear_w = (breinf.width_m - 2.0 * (cover + stirrup_r)).max(0.04);
        let anch_bot = breinf.bottom_anchorage_m.min(span * 0.35);
        for i in 0..n_bot {
            let across = if n_bot == 1 {
                0.0
            } else {
                -clear_w * 0.5 + clear_w * (i as f64 / (n_bot - 1) as f64)
            };
            let s0 = -anch_bot * 0.4;
            let s1 = span + anch_bot * 0.4;
            bars.push(RebarBar3D {
                id: next_id,
                host_id: breinf.beam_id,
                host_label: breinf.label.clone(),
                role: RebarRole::Bottom,
                grade: bar_grade(breinf.bottom.diameter_mm),
                diameter_mm: breinf.bottom.diameter_mm,
                spacing_m: None,
                path: vec![
                    pt_3d(s0, across, z_pos + hook_up),
                    pt_3d(s0, across, z_pos),
                    pt_3d(s1, across, z_pos),
                    pt_3d(s1, across, z_pos + hook_up),
                ],
            });
            next_id += 1;
        }

        // Longitudinal top bars (`Continuous` or `Supports { left, right }`).
        match &breinf.top {
            BeamTopBars::Continuous(top_set) => {
                let n_top = top_set.count.max(2);
                for i in 0..n_top {
                    let across = if n_top == 1 {
                        0.0
                    } else {
                        -clear_w * 0.5 + clear_w * (i as f64 / (n_top - 1) as f64)
                    };
                    let s0 = -breinf.top_anchorage_m * 0.35;
                    let s1 = span + breinf.top_anchorage_m * 0.35;
                    bars.push(RebarBar3D {
                        id: next_id,
                        host_id: breinf.beam_id,
                        host_label: breinf.label.clone(),
                        role: RebarRole::TopContinuous,
                        grade: bar_grade(top_set.diameter_mm),
                        diameter_mm: top_set.diameter_mm,
                        spacing_m: None,
                        path: vec![
                            pt_3d(s0, across, z_neg_top - hook_up),
                            pt_3d(s0, across, z_neg_top),
                            pt_3d(s1, across, z_neg_top),
                            pt_3d(s1, across, z_neg_top - hook_up),
                        ],
                    });
                    next_id += 1;
                }
            }
            BeamTopBars::Supports { left, right } => {
                let supp_len = (0.30 * span).max(0.50).min(span * 0.5);
                let n_left = left.count.max(2);
                for i in 0..n_left {
                    let across = -clear_w * 0.5 + clear_w * (i as f64 / (n_left - 1).max(1) as f64);
                    let s0 = -breinf.top_anchorage_m * 0.35;
                    bars.push(RebarBar3D {
                        id: next_id,
                        host_id: breinf.beam_id,
                        host_label: breinf.label.clone(),
                        role: RebarRole::TopLeft,
                        grade: bar_grade(left.diameter_mm),
                        diameter_mm: left.diameter_mm,
                        spacing_m: None,
                        path: vec![
                            pt_3d(s0, across, z_neg_top - hook_up),
                            pt_3d(s0, across, z_neg_top),
                            pt_3d(supp_len, across, z_neg_top),
                        ],
                    });
                    next_id += 1;
                }
                let n_right = right.count.max(2);
                for i in 0..n_right {
                    let across =
                        -clear_w * 0.5 + clear_w * (i as f64 / (n_right - 1).max(1) as f64);
                    let s1 = span + breinf.top_anchorage_m * 0.35;
                    bars.push(RebarBar3D {
                        id: next_id,
                        host_id: breinf.beam_id,
                        host_label: breinf.label.clone(),
                        role: RebarRole::TopRight,
                        grade: bar_grade(right.diameter_mm),
                        diameter_mm: right.diameter_mm,
                        spacing_m: None,
                        path: vec![
                            pt_3d(span - supp_len, across, z_neg_top),
                            pt_3d(s1, across, z_neg_top),
                            pt_3d(s1, across, z_neg_top - hook_up),
                        ],
                    });
                    next_id += 1;
                }
            }
        }

        // Closed stirrup hoops along the span.
        let half_sb = (breinf.width_m * 0.5 - cover).max(0.02);
        let z_s0 = z_bot + cover;
        let z_s1 = z_top - cover;
        let sp = (breinf.stirrups.spacing_cm * 0.01).clamp(0.05, 0.35);
        let start_s = match beam.from_support {
            Some(BeamSupport::Beam { .. }) => 0.05,
            _ => 0.10,
        };
        let end_s = (span - start_s).max(start_s + 0.05);
        let steps = ((end_s - start_s) / sp).floor().max(1.0) as usize;
        for k in 0..=steps {
            let s = start_s + (k as f64) * ((end_s - start_s) / (steps as f64));
            bars.push(RebarBar3D {
                id: next_id,
                host_id: breinf.beam_id,
                host_label: breinf.label.clone(),
                role: RebarRole::Stirrup,
                grade: bar_grade(breinf.stirrups.diameter_mm),
                diameter_mm: breinf.stirrups.diameter_mm,
                spacing_m: Some(sp),
                path: vec![
                    pt_3d(s, -half_sb, z_s0),
                    pt_3d(s, half_sb, z_s0),
                    pt_3d(s, half_sb, z_s1),
                    pt_3d(s, -half_sb, z_s1),
                    pt_3d(s, -half_sb, z_s0),
                ],
            });
            next_id += 1;
        }
    }

    // 2. Columns.
    for creinf in &reinf.columns {
        if project
            .structure
            .steel_members
            .contains_key(&creinf.column_id)
        {
            continue;
        }
        let Some(&center) = col_map.get(&creinf.column_id) else {
            continue;
        };
        let cover = 0.030;
        let total_h = creinf.height_m + creinf.lap_length_m;
        for (ox, oy) in column_perimeter_offsets(
            creinf.width_m,
            creinf.depth_m,
            cover + creinf.ties.diameter_mm * 1e-3,
            creinf.longitudinal.count,
        ) {
            bars.push(RebarBar3D {
                id: next_id,
                host_id: creinf.column_id,
                host_label: creinf.label.clone(),
                role: RebarRole::Longitudinal,
                grade: bar_grade(creinf.longitudinal.diameter_mm),
                diameter_mm: creinf.longitudinal.diameter_mm,
                spacing_m: None,
                path: vec![
                    [center.x + ox, center.y + oy, -0.35],
                    [center.x + ox, center.y + oy, total_h],
                ],
            });
            next_id += 1;
        }
        let tie_sp = (creinf.ties.spacing_cm * 0.01).clamp(0.05, 0.30);
        let tie_hw = (creinf.width_m * 0.5 - cover).max(0.02);
        let tie_hd = (creinf.depth_m * 0.5 - cover).max(0.02);
        let n_ties = (creinf.height_m / tie_sp).floor().max(1.0) as usize;
        for k in 0..=n_ties {
            let z = 0.05 + (k as f64) * ((creinf.height_m - 0.10).max(0.1) / (n_ties as f64));
            bars.push(RebarBar3D {
                id: next_id,
                host_id: creinf.column_id,
                host_label: creinf.label.clone(),
                role: RebarRole::Tie,
                grade: bar_grade(creinf.ties.diameter_mm),
                diameter_mm: creinf.ties.diameter_mm,
                spacing_m: Some(tie_sp),
                path: vec![
                    [center.x - tie_hw, center.y - tie_hd, z],
                    [center.x + tie_hw, center.y - tie_hd, z],
                    [center.x + tie_hw, center.y + tie_hd, z],
                    [center.x - tie_hw, center.y + tie_hd, z],
                    [center.x - tie_hw, center.y - tie_hd, z],
                ],
            });
            next_id += 1;
        }
    }

    // 3. Footings.
    for freinf in &reinf.footings {
        let Some(f_res) = structure
            .footings
            .iter()
            .find(|f| f.id == freinf.footing_id)
        else {
            continue;
        };
        let Some(center) = project
            .fixtures
            .iter()
            .find(|f| f.id == freinf.footing_id)
            .map(|f| f.center)
        else {
            continue;
        };
        let z_base = -project.footing_base_depth_m();
        let z_x = z_base + 0.05;
        let z_y = z_x + freinf.bars_x.diameter_mm * 1e-3;
        let hook = (f_res.height_m - 0.12).clamp(0.10, 0.25);
        let hw = (f_res.width_m * 0.5 - 0.05).max(0.15);
        let hd = (f_res.depth_m * 0.5 - 0.05).max(0.15);
        let sp_x = (freinf.bars_x.spacing_cm * 0.01).clamp(0.08, 0.25);
        let sp_y = (freinf.bars_y.spacing_cm * 0.01).clamp(0.08, 0.25);
        let ny = ((2.0 * hd) / sp_x).floor().max(1.0) as usize;
        for k in 0..=ny {
            let y = center.y - hd + (k as f64) * ((2.0 * hd) / (ny as f64));
            bars.push(RebarBar3D {
                id: next_id,
                host_id: freinf.footing_id,
                host_label: freinf.label.clone(),
                role: RebarRole::FootingX,
                grade: bar_grade(freinf.bars_x.diameter_mm),
                diameter_mm: freinf.bars_x.diameter_mm,
                spacing_m: Some(sp_x),
                path: vec![
                    [center.x - hw, y, z_x + hook],
                    [center.x - hw, y, z_x],
                    [center.x + hw, y, z_x],
                    [center.x + hw, y, z_x + hook],
                ],
            });
            next_id += 1;
        }
        let nx = ((2.0 * hw) / sp_y).floor().max(1.0) as usize;
        for k in 0..=nx {
            let x = center.x - hw + (k as f64) * ((2.0 * hw) / (nx as f64));
            bars.push(RebarBar3D {
                id: next_id,
                host_id: freinf.footing_id,
                host_label: freinf.label.clone(),
                role: RebarRole::FootingY,
                grade: bar_grade(freinf.bars_y.diameter_mm),
                diameter_mm: freinf.bars_y.diameter_mm,
                spacing_m: Some(sp_y),
                path: vec![
                    [x, center.y - hd, z_y + hook],
                    [x, center.y - hd, z_y],
                    [x, center.y + hd, z_y],
                    [x, center.y + hd, z_y + hook],
                ],
            });
            next_id += 1;
        }
    }

    // 4. Solid concrete slabs.
    for sreinf in &reinf.slabs {
        if project.structure.slab_framing.contains_key(&sreinf.slab_id) {
            continue;
        }
        let Some(slab) = project
            .structure
            .slabs
            .iter()
            .find(|s| s.id == sreinf.slab_id)
        else {
            continue;
        };
        let Some(room) = project.rooms.iter().find(|r| r.id == slab.room_id) else {
            continue;
        };
        let Some(poly) = project.room_polygon(room) else {
            continue;
        };
        if poly.len() < 3 {
            continue;
        }
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for &p in &poly {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        let cover = 0.025;
        let z_x = storey_h - slab.thickness_m + cover;
        let z_y = z_x + sreinf.main.diameter_mm * 1e-3;
        let x0 = min_x + cover;
        let x1 = max_x - cover;
        let y0 = min_y + cover;
        let y1 = max_y - cover;
        if x1 <= x0 + 0.1 || y1 <= y0 + 0.1 {
            continue;
        }
        let sp_main = (sreinf.main.spacing_cm * 0.01).clamp(0.05, 0.25);
        let sp_dist = (sreinf.distribution.spacing_cm * 0.01).clamp(0.05, 0.25);
        let (along_x_main, _) = if (x1 - x0) <= (y1 - y0) {
            (true, false)
        } else {
            (false, true)
        };
        let count_main = ((if along_x_main { y1 - y0 } else { x1 - x0 }) / sp_main)
            .floor()
            .max(1.0) as usize;
        for k in 0..=count_main {
            let t = k as f64 / (count_main as f64);
            let path = if along_x_main {
                let y = y0 + (y1 - y0) * t;
                vec![[x0, y, z_x], [x1, y, z_x]]
            } else {
                let x = x0 + (x1 - x0) * t;
                vec![[x, y0, z_x], [x, y1, z_x]]
            };
            bars.push(RebarBar3D {
                id: next_id,
                host_id: sreinf.slab_id,
                host_label: format!("{} ({})", sreinf.label, sreinf.room),
                role: RebarRole::MeshX,
                grade: bar_grade(sreinf.main.diameter_mm),
                diameter_mm: sreinf.main.diameter_mm,
                spacing_m: Some(sp_main),
                path,
            });
            next_id += 1;
        }
        if slab.kind == SlabKind::Solid {
            let count_dist = ((if along_x_main { x1 - x0 } else { y1 - y0 }) / sp_dist)
                .floor()
                .max(1.0) as usize;
            for k in 0..=count_dist {
                let t = k as f64 / (count_dist as f64);
                let path = if along_x_main {
                    let x = x0 + (x1 - x0) * t;
                    vec![[x, y0, z_y], [x, y1, z_y]]
                } else {
                    let y = y0 + (y1 - y0) * t;
                    vec![[x0, y, z_y], [x1, y, z_y]]
                };
                bars.push(RebarBar3D {
                    id: next_id,
                    host_id: sreinf.slab_id,
                    host_label: format!("{} ({})", sreinf.label, sreinf.room),
                    role: RebarRole::MeshY,
                    grade: bar_grade(sreinf.distribution.diameter_mm),
                    diameter_mm: sreinf.distribution.diameter_mm,
                    spacing_m: Some(sp_dist),
                    path,
                });
                next_id += 1;
            }
        }
    }

    bars
}
