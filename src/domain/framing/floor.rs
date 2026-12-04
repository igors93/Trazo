//! Procedural Wood Frame / Light Steel Frame generation for floors (`Slab`).
//!
//! Computes perimeter rim joists, edge joists, grid joists oriented along the shorter slab
//! span, bearing splits over beams/walls below (`$O(n^2)$` splice DP with optional lap),
//! trimmer/header pairs around stairwell/shaft cutouts, twin joists under parallel walls, and
//! solid bridging rows.

use crate::domain::geometry::{Point, line_intersection};
use crate::domain::model::Project;

use super::cut_plan::spliced;
use super::{BEARING_TOL_M, EPS, FramingMember, Grain, Role, grid_stations};

fn point_in_poly(p: Point, poly: &[Point]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        if ((a.y > p.y) != (b.y > p.y)) && (p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x) {
            inside = !inside;
        }
    }
    inside
}

fn seg_hit(p0: Point, p1: Point, a: Point, b: Point) -> Option<Point> {
    let (pt, t, u) = line_intersection(p0, p1, a, b)?;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some(pt)
}

fn slab_bearing_stations(
    project: &Project,
    origin: Point,
    axis_s: Point,
    s_min: f64,
    s_max: f64,
    joist_bottom_z: f64,
) -> Vec<f64> {
    let mut supports = Vec::new();
    let pt_at = |s: f64| origin.translated(axis_s.scaled(s));
    let p0 = pt_at(s_min);
    let p1 = pt_at(s_max);
    let wall_top_z = project.wall_height.max(2.0);
    if (wall_top_z - joist_bottom_z).abs() <= BEARING_TOL_M + 0.15 {
        for beam in project.valid_beams() {
            let Some((a, b)) = project.beam_endpoints(beam) else {
                continue;
            };
            if let Some(hit) = seg_hit(p0, p1, a, b) {
                let s_hit = hit.minus(origin).dot(axis_s);
                if s_hit > s_min + 0.05 && s_hit < s_max - 0.05 {
                    supports.push(s_hit);
                }
            }
        }
        for wall in &project.walls {
            let (wh0, wh1) = wall.heights(wall_top_z);
            if ((wh0 + wh1) * 0.5 - joist_bottom_z).abs() > BEARING_TOL_M + 0.15 {
                continue;
            }
            if let Some(hit) = seg_hit(p0, p1, wall.start, wall.end) {
                let s_hit = hit.minus(origin).dot(axis_s);
                if s_hit > s_min + 0.05 && s_hit < s_max - 0.05 {
                    supports.push(s_hit);
                }
            }
        }
    }
    supports.sort_by(f64::total_cmp);
    supports.dedup_by(|x, y| (*x - *y).abs() < 0.04);
    supports
}

/// Generates joists, rim boards, trimmers, headers, and solid blocking for framed slabs.
pub fn generate_floor_framing(
    project: &Project,
    members: &mut Vec<FramingMember>,
    warnings: &mut Vec<String>,
) {
    let floor_top_z = project.wall_height.max(2.0);
    for slab in &project.structure.slabs {
        let Some(spec) = project.structure.slab_framing.get(&slab.id) else {
            continue;
        };
        if let Err(err) = spec.validate() {
            warnings.push(format!("Laje {}: {err}", slab.room_id));
            continue;
        }
        let Some(room) = project.rooms.iter().find(|r| r.id == slab.room_id) else {
            continue;
        };
        let Some(poly) = project.room_polygon(room) else {
            continue;
        };
        if poly.len() < 3 {
            continue;
        }
        let host = format!("Laje {}", room.display_name());

        // Bounds & primary joist orientation (parallel to shortest bounding dimension).
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for p in &poly {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        let dx = max_x - min_x;
        let dy = max_y - min_y;
        if dx < 0.20 || dy < 0.20 {
            continue;
        }
        // `axis_s` runs along the shorter span, `across` points to the left (`(-axis_s.y, axis_s.x)`).
        let (origin, axis_s) = if dx <= dy {
            (Point::new(min_x, min_y), Point::new(1.0, 0.0))
        } else {
            (Point::new(max_x, min_y), Point::new(0.0, 1.0))
        };
        let n_across = Point::new(-axis_s.y, axis_s.x);
        let to_local = |p: Point| {
            let d = p.minus(origin);
            (d.dot(axis_s), d.dot(n_across))
        };
        let mut s_min = f64::INFINITY;
        let mut s_max = f64::NEG_INFINITY;
        let mut a_min = f64::INFINITY;
        let mut a_max = f64::NEG_INFINITY;
        for &p in &poly {
            let (s, a) = to_local(p);
            s_min = s_min.min(s);
            s_max = s_max.max(s);
            a_min = a_min.min(a);
            a_max = a_max.max(a);
        }

        let t = spec.thickness_m;
        let d = spec.member_depth_m.max(slab.thickness_m.clamp(0.08, 0.40));
        let sec = [t, d];
        let z_top = floor_top_z;
        let z_bot = z_top - d;

        // Cutouts from shafts inside this room.
        let mut holes: Vec<(u64, f64, f64, f64, f64)> = Vec::new();
        for shaft in &project.shafts {
            if shaft.outline.len() < 3 {
                continue;
            }
            let n = shaft.outline.len() as f64;
            let cx = shaft.outline.iter().map(|p| p.x).sum::<f64>() / n;
            let cy = shaft.outline.iter().map(|p| p.y).sum::<f64>() / n;
            if !point_in_poly(Point::new(cx, cy), &poly) {
                continue;
            }
            let (mut hs0, mut hs1, mut ha0, mut ha1) = (
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
            );
            for &p in &shaft.outline {
                let (s, a) = to_local(p);
                hs0 = hs0.min(s);
                hs1 = hs1.max(s);
                ha0 = ha0.min(a);
                ha1 = ha1.max(a);
            }
            if hs1 > hs0 + 0.05 && ha1 > ha0 + 0.05 {
                holes.push((shaft.id, hs0, hs1, ha0, ha1));
            }
        }

        let longest = spec.longest_stock_m();
        let inner_s0 = if spec.rim { s_min + t } else { s_min };
        let inner_s1 = if spec.rim { s_max - t } else { s_max };

        // 1. Perimeter rim joists along ends `s_min` and `s_max`.
        if spec.rim {
            for (edge_idx, (rs0, rs1)) in [(0, (s_min, s_min + t)), (1, (s_max - t, s_max))] {
                let splices = spliced(&[], [a_min, a_max], longest, t, 0.0, |too_long| {
                    warnings.push(format!(
                        "{host}: testeira de piso ({:.2} m) excede maior barra comercial ({:.2} m).",
                        too_long, longest
                    ));
                });
                let mut prev = a_min;
                for (pi, a_split) in splices
                    .into_iter()
                    .chain(std::iter::once(a_max))
                    .enumerate()
                {
                    members.push(FramingMember::new(
                        &host,
                        spec,
                        format!("rim/{edge_idx}/{pi}"),
                        (Role::Rim, Grain::Across),
                        sec,
                        1,
                        [[rs0, rs1], [prev, a_split]],
                        [[z_bot, z_bot], [z_top, z_top]],
                        (origin, axis_s),
                    ));
                    prev = a_split;
                }
            }
        }

        // 2. Collect joist lines: edges + trimmer lines around holes + under parallel partition walls + grid.
        let mut joist_centres: Vec<(String, Role, f64)> = Vec::new();
        joist_centres.push(("edge/min".to_owned(), Role::Joist, a_min + t * 0.5));
        joist_centres.push(("edge/max".to_owned(), Role::Joist, a_max - t * 0.5));

        let trimmers = spec.trimmers.clamp(1, 3);
        for &(hid, hs0, hs1, ha0, ha1) in &holes {
            for p in 0..trimmers {
                let off = (f64::from(p) + 0.5) * t;
                joist_centres.push((format!("trim/{hid}/L/{p}"), Role::Trimmer, ha0 - off));
                joist_centres.push((format!("trim/{hid}/R/{p}"), Role::Trimmer, ha1 + off));
                // Cross headers inside trimmer opening.
                let trim_a0 = ha0;
                let trim_a1 = ha1;
                if trim_a1 - trim_a0 > 0.05 {
                    members.push(FramingMember::new(
                        &host,
                        spec,
                        format!("header/{hid}/S0/{p}"),
                        (Role::Header, Grain::Across),
                        sec,
                        1,
                        [
                            [hs0 - f64::from(p + 1) * t, hs0 - f64::from(p) * t],
                            [trim_a0, trim_a1],
                        ],
                        [[z_bot, z_bot], [z_top, z_top]],
                        (origin, axis_s),
                    ));
                    members.push(FramingMember::new(
                        &host,
                        spec,
                        format!("header/{hid}/S1/{p}"),
                        (Role::Header, Grain::Across),
                        sec,
                        1,
                        [
                            [hs1 + f64::from(p) * t, hs1 + f64::from(p + 1) * t],
                            [trim_a0, trim_a1],
                        ],
                        [[z_bot, z_bot], [z_top, z_top]],
                        (origin, axis_s),
                    ));
                }
            }
        }

        if spec.under_partitions {
            for wall in &project.walls {
                let wu = wall.end.minus(wall.start).normalized();
                if wu.is_none_or(|v| v.dot(axis_s).abs() < 0.999) {
                    continue;
                }
                let mid = wall.start.midpoint(wall.end);
                if !point_in_poly(mid, &poly) {
                    continue;
                }
                let (_, wa) = to_local(mid);
                joist_centres.push((format!("under/{}/0", wall.id), Role::Joist, wa - t * 0.55));
                joist_centres.push((format!("under/{}/1", wall.id), Role::Joist, wa + t * 0.55));
            }
        }

        for (gi, a_st) in grid_stations(a_min, a_max, spec.spacing_m, spec.layout)
            .into_iter()
            .enumerate()
        {
            if joist_centres
                .iter()
                .any(|&(_, _, c)| (c - a_st).abs() < t - EPS)
            {
                continue;
            }
            joist_centres.push((format!("joist/{gi}"), Role::Joist, a_st));
        }

        let supports = slab_bearing_stations(project, origin, axis_s, inner_s0, inner_s1, z_bot);

        // Emit joists split around holes & over bearing supports.
        joist_centres.sort_by(|x, y| x.2.total_cmp(&y.2));
        for (key_prefix, role, a_center) in &joist_centres {
            let a0 = a_center - t * 0.5;
            let a1 = a_center + t * 0.5;
            let mut segs = vec![[inner_s0, inner_s1]];
            for &(_, hs0, hs1, ha0, ha1) in &holes {
                if *a_center <= ha0 - EPS || *a_center >= ha1 + EPS {
                    continue;
                }
                let cut0 = hs0 - f64::from(trimmers) * t;
                let cut1 = hs1 + f64::from(trimmers) * t;
                let mut next = Vec::new();
                for [x0, x1] in segs {
                    if cut1 <= x0 + EPS || cut0 >= x1 - EPS {
                        next.push([x0, x1]);
                    } else {
                        if cut0 - x0 > 0.04 {
                            next.push([x0, cut0]);
                        }
                        if x1 - cut1 > 0.04 {
                            next.push([cut1, x1]);
                        }
                    }
                }
                segs = next;
            }
            for (si, &[seg0, seg1]) in segs.iter().enumerate() {
                let reach = if *role == Role::Trimmer {
                    0.0
                } else {
                    spec.lap_m.max(0.0)
                };
                let splices = spliced(&supports, [seg0, seg1], longest, 0.0, reach, |too_long| {
                    warnings.push(format!(
                        "{host}: vigota ({:.2} m) excede maior barra comercial ({:.2} m).",
                        too_long, longest
                    ));
                });
                let mut prev = seg0;
                for (pi, sp) in splices.into_iter().chain(std::iter::once(seg1)).enumerate() {
                    let side_shift = if reach > EPS && pi % 2 == 1 { t } else { 0.0 };
                    let lo = if pi == 0 { prev } else { prev - reach };
                    let hi = if sp >= seg1 - EPS { sp } else { sp + reach };
                    members.push(FramingMember::new(
                        &host,
                        spec,
                        format!("{key_prefix}/{si}/{pi}"),
                        (*role, Grain::Along),
                        sec,
                        1,
                        [[lo, hi], [a0 + side_shift, a1 + side_shift]],
                        [[z_bot, z_bot], [z_top, z_top]],
                        (origin, axis_s),
                    ));
                    prev = sp;
                }
            }
        }

        // 3. Solid blocking rows dividing each bearing span evenly when `bridging_m > 0`.
        if spec.bridging_m > 0.20 {
            let mut spans_edges = vec![inner_s0];
            spans_edges.extend(supports.iter().copied());
            spans_edges.push(inner_s1);
            for sw in spans_edges.windows(2) {
                let span_len = sw[1] - sw[0];
                let n_rows = (span_len / spec.bridging_m).ceil() as usize;
                if n_rows <= 1 {
                    continue;
                }
                for row in 1..n_rows {
                    let s_pos = sw[0] + span_len * (row as f64 / n_rows as f64);
                    for jw in joist_centres.windows(2) {
                        let gap_a0 = jw[0].2 + t * 0.5;
                        let gap_a1 = jw[1].2 - t * 0.5;
                        if gap_a1 - gap_a0 < 0.02 {
                            continue;
                        }
                        if holes.iter().any(|&(_, hs0, hs1, ha0, ha1)| {
                            s_pos >= hs0 && s_pos <= hs1 && gap_a1 > ha0 && gap_a0 < ha1
                        }) {
                            continue;
                        }
                        members.push(FramingMember::new(
                            &host,
                            spec,
                            format!("bridging/{row}/{gap_a0:.2}"),
                            (Role::Blocking, Grain::Across),
                            sec,
                            1,
                            [[s_pos - t * 0.5, s_pos + t * 0.5], [gap_a0, gap_a1]],
                            [[z_bot, z_bot], [z_top, z_top]],
                            (origin, axis_s),
                        ));
                    }
                }
            }
        }
    }
}
