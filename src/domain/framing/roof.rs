//! Procedural Wood Frame / Light Steel Frame generation for roofs (`Roof` and `SkeletonRoof`).
//!
//! Generates slope-by-slope rafters running from eave (including overhang) up to ridges, hips,
//! valleys or gable high edges, optional eave rim/fascia boards, central ridge boards along shared
//! level ridges, solid blocking rows, and `$O(n^2)$` spliced rafters along steep pitches.

use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::roof::{RoofSide, RoofStyle};

use super::cut_plan::spliced;
use super::{EPS, FramingMember, FramingSpec, Grain, Role, grid_stations};

#[derive(Clone)]
struct SlopeSpec {
    host: String,
    origin: Point,
    axis_s: Point,
    outline: Vec<Point>,
    eave_z: f64,
    rise_per_m: f64,
    has_ridge: bool,
    ridge_s: f64,
    ridge_a0: f64,
    ridge_a1: f64,
}

fn push_sloped_face_members(
    slope: &SlopeSpec,
    spec: &FramingSpec,
    members: &mut Vec<FramingMember>,
    warnings: &mut Vec<String>,
) {
    let n_across = Point::new(-slope.axis_s.y, slope.axis_s.x);
    let to_local = |p: Point| {
        let d = p.minus(slope.origin);
        (d.dot(slope.axis_s), d.dot(n_across))
    };
    let pts_local: Vec<(f64, f64)> = slope.outline.iter().map(|&p| to_local(p)).collect();
    if pts_local.len() < 3 {
        return;
    }
    let a_min = pts_local.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let a_max = pts_local
        .iter()
        .map(|p| p.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let t = spec.thickness_m;
    let d = spec.member_depth_m;
    let sec = [t, d];
    let longest = spec.longest_stock_m();
    let plumb_depth = d * (1.0 + slope.rise_per_m.powi(2)).sqrt();
    let cos_slope = 1.0 / (1.0 + slope.rise_per_m.powi(2)).sqrt();

    let clip_span_at_a = |a: f64| -> Option<(f64, f64)> {
        let mut xs = Vec::new();
        for i in 0..pts_local.len() {
            let p0 = pts_local[i];
            let p1 = pts_local[(i + 1) % pts_local.len()];
            if (p0.1 <= a && p1.1 > a) || (p1.1 <= a && p0.1 > a) {
                let frac = (a - p0.1) / (p1.1 - p0.1);
                xs.push(p0.0 + (p1.0 - p0.0) * frac);
            }
        }
        if xs.len() < 2 {
            return None;
        }
        xs.sort_by(f64::total_cmp);
        let lo = xs[0];
        let hi = *xs.last()?;
        (hi - lo > 0.08).then_some((lo, hi))
    };

    // Grid rafters along `across`.
    let mut rafter_centres: Vec<f64> = Vec::new();
    rafter_centres.push(a_min + t * 0.5);
    rafter_centres.extend(grid_stations(a_min, a_max, spec.spacing_m, spec.layout));
    rafter_centres.push(a_max - t * 0.5);
    rafter_centres.sort_by(f64::total_cmp);
    rafter_centres.dedup_by(|x, y| (*x - *y).abs() < t - EPS);

    let rim_s0 = pts_local.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    if spec.rim && (a_max - a_min) > t {
        let z0 = slope.eave_z + slope.rise_per_m * rim_s0;
        let z1 = z0 + plumb_depth;
        members.push(FramingMember::new(
            &slope.host,
            spec,
            "rim/eave".to_owned(),
            (Role::Rim, Grain::Across),
            sec,
            1,
            [[rim_s0, rim_s0 + t], [a_min, a_max]],
            [[z0, z0], [z1, z1]],
            (slope.origin, slope.axis_s),
        ));
    }

    if spec.ridge && slope.has_ridge && slope.ridge_a1 - slope.ridge_a0 > t {
        let z_top = slope.eave_z + slope.rise_per_m * slope.ridge_s + plumb_depth;
        let z_bot = z_top - plumb_depth;
        members.push(FramingMember::new(
            &slope.host,
            spec,
            "ridge/0".to_owned(),
            (Role::Ridge, Grain::Across),
            sec,
            1,
            [
                [slope.ridge_s - t * 0.5, slope.ridge_s + t * 0.5],
                [slope.ridge_a0, slope.ridge_a1],
            ],
            [[z_bot, z_bot], [z_top, z_top]],
            (slope.origin, slope.axis_s),
        ));
    }

    // Slope supports (half/quarter purlin intervals if rafter exceeds max stock).
    let max_run = longest * cos_slope;
    let mut active_centres = Vec::new();
    for (idx, &a_c) in rafter_centres.iter().enumerate() {
        let Some((mut s0, mut s1)) = clip_span_at_a(a_c) else {
            continue;
        };
        if spec.rim && (s0 - rim_s0).abs() < 0.05 {
            s0 += t;
        }
        if spec.ridge && slope.has_ridge && (s1 - slope.ridge_s).abs() < 0.05 {
            s1 -= t * 0.5;
        }
        if s1 - s0 <= 0.08 {
            continue;
        }
        active_centres.push(a_c);
        // Generate intermediate splice points when sloped length exceeds commercial stock.
        let mut over = Vec::new();
        let total_run = s1 - s0;
        if total_run > max_run - EPS {
            let n_divs = (total_run / (max_run * 0.85)).ceil() as usize;
            for k in 1..n_divs {
                over.push(s0 + total_run * (k as f64 / n_divs as f64));
            }
        }
        let splices = spliced(
            &over,
            [s0, s1],
            max_run,
            0.0,
            spec.lap_m.max(0.0),
            |too_long| {
                warnings.push(format!(
                    "{}: caibro de {:.2} m excede barra comercial ({:.2} m).",
                    slope.host,
                    too_long / cos_slope,
                    longest
                ));
            },
        );
        let mut prev = s0;
        for (pi, sp) in splices.into_iter().chain(std::iter::once(s1)).enumerate() {
            let bz0 = slope.eave_z + slope.rise_per_m * prev;
            let bz1 = slope.eave_z + slope.rise_per_m * sp;
            members.push(FramingMember::new(
                &slope.host,
                spec,
                format!("rafter/{idx}/{pi}"),
                (Role::Rafter, Grain::Along),
                sec,
                1,
                [[prev, sp], [a_c - t * 0.5, a_c + t * 0.5]],
                [[bz0, bz1], [bz0 + plumb_depth, bz1 + plumb_depth]],
                (slope.origin, slope.axis_s),
            ));
            prev = sp;
        }
    }

    // Solid blocking rows along rafters when bridging is enabled.
    if spec.bridging_m > 0.25 && active_centres.len() >= 2 {
        let s_hi = pts_local
            .iter()
            .map(|p| p.0)
            .fold(f64::NEG_INFINITY, f64::max);
        let run = s_hi - rim_s0;
        let sloped = run / cos_slope;
        let n_rows = (sloped / spec.bridging_m).ceil() as usize;
        if n_rows > 1 {
            for r in 1..n_rows {
                let s_pos = rim_s0 + run * (r as f64 / n_rows as f64);
                let bz = slope.eave_z + slope.rise_per_m * s_pos;
                for w in active_centres.windows(2) {
                    let ga0 = w[0] + t * 0.5;
                    let ga1 = w[1] - t * 0.5;
                    if ga1 - ga0 < 0.02 {
                        continue;
                    }
                    members.push(FramingMember::new(
                        &slope.host,
                        spec,
                        format!("blocking/{r}/{ga0:.2}"),
                        (Role::Blocking, Grain::Across),
                        sec,
                        1,
                        [[s_pos - t * 0.5, s_pos + t * 0.5], [ga0, ga1]],
                        [[bz, bz], [bz + plumb_depth, bz + plumb_depth]],
                        (slope.origin, slope.axis_s),
                    ));
                }
            }
        }
    }
}

/// Generates rafters, ridge boards, eave rims and blocking for framed rectangular & skeleton roofs.
pub fn generate_roof_framing(
    project: &Project,
    members: &mut Vec<FramingMember>,
    warnings: &mut Vec<String>,
) {
    // 1. Standard parametric roofs (`Roof`).
    for (ri, roof) in project.structure.roofs.iter().enumerate() {
        let Some(spec) = roof.framing.as_ref() else {
            continue;
        };
        if let Err(err) = spec.validate() {
            warnings.push(format!("Telhado {}: {err}", ri + 1));
            continue;
        }
        let oh = roof.overhang_m.clamp(0.0, 1.5);
        let x0 = roof.min.x - oh;
        let x1 = roof.max.x + oh;
        let y0 = roof.min.y - oh;
        let y1 = roof.max.y + oh;
        let pitch_run = roof.pitch_run_m().max(0.20);
        let rise_per_m = (roof.high_m - roof.low_m).max(0.0) / pitch_run;
        let eave_z = roof.low_m - rise_per_m * oh;

        match roof.style {
            RoofStyle::MonoPitch => {
                let (origin, axis_s, run_len, a_len) = match roof.high_side {
                    RoofSide::West => (Point::new(x1, y0), Point::new(-1.0, 0.0), x1 - x0, y1 - y0),
                    RoofSide::East => (Point::new(x0, y0), Point::new(1.0, 0.0), x1 - x0, y1 - y0),
                    RoofSide::North => {
                        (Point::new(x0, y1), Point::new(0.0, -1.0), y1 - y0, x1 - x0)
                    }
                    RoofSide::South => (Point::new(x0, y0), Point::new(0.0, 1.0), y1 - y0, x1 - x0),
                };
                let n = Point::new(-axis_s.y, axis_s.x);
                let pt = |s, a| {
                    Point::new(
                        origin.x + axis_s.x * s + n.x * a,
                        origin.y + axis_s.y * s + n.y * a,
                    )
                };
                // Cover both sides (`a_min..a_max`) regardless of sign.
                let slope = SlopeSpec {
                    host: format!("Cobertura T{}", ri + 1),
                    origin,
                    axis_s,
                    outline: vec![
                        pt(0.0, 0.0),
                        pt(run_len, 0.0),
                        pt(run_len, a_len),
                        pt(0.0, a_len),
                    ],
                    eave_z,
                    rise_per_m,
                    has_ridge: false,
                    ridge_s: run_len,
                    ridge_a0: 0.0,
                    ridge_a1: a_len,
                };
                let mut normalized = slope.clone();
                if n.x < -0.5 || n.y < -0.5 {
                    // Build corners cleanly spanning [min_a, max_a] via axis orientation.
                    normalized.outline = vec![
                        Point::new(x0, y0),
                        Point::new(x1, y0),
                        Point::new(x1, y1),
                        Point::new(x0, y1),
                    ];
                }
                push_sloped_face_members(&normalized, spec, members, warnings);
            }
            RoofStyle::Gable | RoofStyle::Hip => {
                let along_x = match roof.style {
                    RoofStyle::Hip => (x1 - x0) >= (y1 - y0),
                    _ => matches!(roof.high_side, RoofSide::North | RoofSide::South),
                };
                let half_span = if along_x {
                    (y1 - y0) * 0.5
                } else {
                    (x1 - x0) * 0.5
                };
                let mid = Point::new(0.5 * (x0 + x1), 0.5 * (y0 + y1));
                let dir_pair = if along_x {
                    [Point::new(0.0, 1.0), Point::new(0.0, -1.0)]
                } else {
                    [Point::new(1.0, 0.0), Point::new(-1.0, 0.0)]
                };
                for (si, axis_s) in dir_pair.into_iter().enumerate() {
                    let eave_origin = if along_x {
                        Point::new(x0, if si == 0 { y0 } else { y1 })
                    } else {
                        Point::new(if si == 0 { x0 } else { x1 }, y0)
                    };
                    let outline = if along_x {
                        let ym = mid.y;
                        let ye = if si == 0 { y0 } else { y1 };
                        vec![
                            Point::new(x0, ye),
                            Point::new(x1, ye),
                            Point::new(x1, ym),
                            Point::new(x0, ym),
                        ]
                    } else {
                        let xm = mid.x;
                        let xe = if si == 0 { x0 } else { x1 };
                        vec![
                            Point::new(xe, y0),
                            Point::new(xe, y1),
                            Point::new(xm, y1),
                            Point::new(xm, y0),
                        ]
                    };
                    let n = Point::new(-axis_s.y, axis_s.x);
                    let a_vals: Vec<f64> = outline
                        .iter()
                        .map(|p| p.minus(eave_origin).dot(n))
                        .collect();
                    let ra0 = a_vals.iter().copied().fold(f64::INFINITY, f64::min);
                    let ra1 = a_vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let slope = SlopeSpec {
                        host: format!("Cobertura T{} (água {})", ri + 1, si + 1),
                        origin: eave_origin,
                        axis_s,
                        outline,
                        eave_z,
                        rise_per_m,
                        has_ridge: si == 0,
                        ridge_s: half_span,
                        ridge_a0: ra0,
                        ridge_a1: ra1,
                    };
                    push_sloped_face_members(&slope, spec, members, warnings);
                }
            }
        }
    }

    // 2. Free-form straight-skeleton roofs (`SkeletonRoof`).
    for (si, sroof) in project.skeleton_roofs.iter().enumerate() {
        let Some(spec) = sroof.framing.as_ref() else {
            continue;
        };
        if let Err(err) = spec.validate() {
            warnings.push(format!("Telhado livre {}: {err}", si + 1));
            continue;
        }
        let Ok(plan) = sroof.solve() else {
            continue;
        };
        for (fi, face) in plan.faces.iter().enumerate() {
            if face.gable || face.pitch_percent <= 0.1 {
                continue;
            }
            // Merge swept quads for this face edge from `plan.pieces`.
            let Some((_, down_dir)) = face.arrow else {
                continue;
            };
            let up_dir = Point::new(-down_dir.x, -down_dir.y);
            let pieces: Vec<_> = plan.pieces.iter().filter(|p| p.edge == face.edge).collect();
            let Some(first_piece) = pieces.first() else {
                continue;
            };
            let eave_origin = first_piece.quad[0];
            for (pi, piece) in pieces.iter().enumerate() {
                let slope = SlopeSpec {
                    host: format!("Telhado L{}/face {}/{pi}", si + 1, fi + 1),
                    origin: eave_origin,
                    axis_s: up_dir,
                    outline: piece.quad.to_vec(),
                    eave_z: sroof.eave_m + piece.t0,
                    rise_per_m: face.pitch_percent / 100.0,
                    has_ridge: false,
                    ridge_s: 0.0,
                    ridge_a0: 0.0,
                    ridge_a1: 0.0,
                };
                push_sloped_face_members(&slope, spec, members, warnings);
            }
        }
    }
}
