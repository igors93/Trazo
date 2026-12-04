//! Procedural Wood Frame / Light Steel Frame generation for walls.
//!
//! Computes plates (`bottom`, `top` with double-top corner laps & staggered $O(n^2)$ splices),
//! corner/tee joinery studs, rough openings (`king`, `jack`, `header`, `sill`, `cripple` /
//! flat short blocking), grid studs (with sloped-wall height interpolation), and mid-height blocking.

use crate::domain::geometry::Point;
use crate::domain::model::{OpeningKind, Project, Wall};
use crate::domain::wall_layers::WallLayerRole;

use super::cut_plan::spliced;
use super::{
    CornerStyle, EPS, FramingMember, FramingSpec, Grain, MIN_CRIPPLE_THICKNESS_MULT, Role,
    TOP_SPLICE_STAGGER_M, TeeStyle, grid_stations, select_header,
};

#[derive(Clone, Copy)]
struct WallJoinCaps {
    s_start: f64,
    s_end: f64,
    start_through: bool,
    end_through: bool,
    lap_start_with_depth: Option<f64>,
    lap_end_with_depth: Option<f64>,
    tee_joins: [f64; 8],
    tee_count: usize,
}

fn wall_structure_band(wall: &Wall, spec: &FramingSpec) -> [f64; 2] {
    if let Some(assembly) = &wall.assembly {
        if let Some((a, b, _layer)) = assembly
            .layer_offsets()
            .into_iter()
            .filter(|(_, _, l)| l.role == WallLayerRole::Structure)
            .max_by(|x, y| x.2.thickness_m.total_cmp(&y.2.thickness_m))
        {
            return [a, b];
        }
    }
    let half = wall.thickness().max(spec.member_depth_m) * 0.5;
    [-half, half]
}

fn wall_axis_and_len(wall: &Wall) -> Option<(Point, f64)> {
    let d = wall.end.minus(wall.start);
    let len = d.length();
    if !len.is_finite() || len < 0.05 {
        return None;
    }
    Some((d.scaled(1.0 / len), len))
}

fn square_caps_and_tees(
    wall: &Wall,
    spec: &FramingSpec,
    project: &Project,
) -> Option<WallJoinCaps> {
    let (u, len) = wall_axis_and_len(wall)?;
    let n = Point::new(-u.y, u.x);
    let [a0, a1] = wall_structure_band(wall, spec);
    let my_depth = (a1 - a0).abs();

    let mut caps = WallJoinCaps {
        s_start: 0.0,
        s_end: len,
        start_through: false,
        end_through: false,
        lap_start_with_depth: None,
        lap_end_with_depth: None,
        tee_joins: [0.0; 8],
        tee_count: 0,
    };

    for other in &project.walls {
        if other.id == wall.id || other.framing.is_none() {
            continue;
        }
        let Some((ou, olen)) = wall_axis_and_len(other) else {
            continue;
        };
        let [oa0, oa1] = wall_structure_band(other, spec);
        let o_half = (oa1 - oa0).abs() * 0.5;
        let perp = u.dot(ou).abs() < 0.05;
        if !perp {
            continue;
        }

        // L-corner / end-to-end intersection near start or end of `wall`.
        for (end_idx, pt, is_start) in [(0, wall.start, true), (1, wall.end, false)] {
            let _ = end_idx;
            let dist_o_start = pt.distance(other.start);
            let dist_o_end = pt.distance(other.end);
            let at_other_end = dist_o_start < o_half.max(my_depth * 0.5) + 0.04
                || dist_o_end < o_half.max(my_depth * 0.5) + 0.04;
            if at_other_end {
                if wall.id < other.id {
                    // Lower ID runs through to far face of the other wall's structure core.
                    if is_start {
                        caps.s_start = -o_half;
                        caps.start_through = true;
                        caps.lap_start_with_depth = Some(my_depth);
                    } else {
                        caps.s_end = len + o_half;
                        caps.end_through = true;
                        caps.lap_end_with_depth = Some(my_depth);
                    }
                } else {
                    // Higher ID butts into near face of `other`.
                    if is_start {
                        caps.s_start = o_half;
                    } else {
                        caps.s_end = len - o_half;
                    }
                }
                continue;
            }

            // `wall` end butts into side of `other` (T-junction).
            let rel = pt.minus(other.start);
            let s_other = rel.dot(ou);
            let d_other = rel.dot(Point::new(-ou.y, ou.x)).abs();
            if s_other > 0.05 && s_other < olen - 0.05 && d_other <= o_half + 0.05 {
                if is_start {
                    caps.s_start = caps.s_start.max(o_half);
                } else {
                    caps.s_end = caps.s_end.min(len - o_half);
                }
            }
        }

        // Other wall's end butts into side of `wall` -> Tee backing.
        for o_pt in [other.start, other.end] {
            let rel = o_pt.minus(wall.start);
            let s_here = rel.dot(u);
            let d_here = rel.dot(n).abs();
            if s_here > 0.08 && s_here < len - 0.08 && d_here <= my_depth * 0.5 + 0.06 {
                if caps.tee_count < caps.tee_joins.len()
                    && !caps.tee_joins[..caps.tee_count]
                        .iter()
                        .any(|&x| (x - s_here).abs() < 0.02)
                {
                    caps.tee_joins[caps.tee_count] = s_here;
                    caps.tee_count += 1;
                }
            }
        }
    }

    if caps.s_end - caps.s_start <= spec.thickness_m * 2.0 + EPS {
        return None;
    }
    Some(caps)
}

/// Computes all Wood Frame / LSF members for walls on the active floor.
pub fn generate_wall_framing(
    project: &Project,
    members: &mut Vec<FramingMember>,
    warnings: &mut Vec<String>,
) {
    let storey = project.wall_height.max(2.0);
    for wall in &project.walls {
        let Some(spec) = wall.framing.as_ref() else {
            continue;
        };
        if let Err(err) = spec.validate() {
            warnings.push(format!("Parede {}: {err}", wall.id));
            continue;
        }
        let Some((u, len)) = wall_axis_and_len(wall) else {
            continue;
        };
        let Some(caps) = square_caps_and_tees(wall, spec, project) else {
            warnings.push(format!("Parede {}: curta demais para o framing.", wall.id));
            continue;
        };

        let host = format!("Parede {}", wall.id);
        let t = spec.thickness_m;
        let across = wall_structure_band(wall, spec);
        let depth = (across[1] - across[0]).abs().max(t);
        let sec = [t, depth];
        let (h0, h1) = wall.heights(storey);
        let slope_z = (h1 - h0) / len;
        let top_at = |s: f64| (h0 + slope_z * s).max(0.20);
        let bottom_plates = spec.bottom_plates.clamp(0, 4);
        let top_plates = spec.top_plates.clamp(0, 4);
        let bp_top = f64::from(bottom_plates) * t;
        let top_drop = f64::from(top_plates) * t;

        // Opening clear rough spans along `s`.
        let mut openings: Vec<(u64, f64, f64, f64, f64, bool)> = Vec::new();
        for op in project.openings.iter().filter(|o| o.wall_id == wall.id) {
            let center_s = op.t * len;
            let [add_w, add_h] = match op.kind {
                OpeningKind::Window => spec.window_rough_m,
                _ => spec.door_rough_m,
            };
            let w_rough = op.width() + add_w;
            let s0 = center_s - w_rough * 0.5;
            let s1 = center_s + w_rough * 0.5;
            let sill_z = if op.kind == OpeningKind::Window {
                op.sill().max(0.0)
            } else {
                0.0
            };
            let max_wall_h = top_at(s0).min(top_at(s1)) - top_drop;
            let op_h = op
                .height()
                .unwrap_or(max_wall_h - sill_z)
                .min(max_wall_h - sill_z);
            let head_z = (sill_z + op_h + add_h).min(max_wall_h);
            if s1 > caps.s_start + t && s0 < caps.s_end - t && head_z > sill_z + 0.05 {
                openings.push((
                    op.id,
                    s0.max(caps.s_start + t),
                    s1.min(caps.s_end - t),
                    sill_z,
                    head_z,
                    op.kind == OpeningKind::Window,
                ));
            }
        }
        openings.sort_by(|a, b| a.1.total_cmp(&b.1));

        let in_opening = |s: f64| {
            openings
                .iter()
                .any(|&(_, s0, s1, _, _, _)| s > s0 - t * 0.5 - EPS && s < s1 + t * 0.5 + EPS)
        };

        // 1. Upright boundary, corner, tee, opening, and grid studs.
        let mut stud_centres: Vec<f64> = Vec::new();
        let mut stud_reqs: Vec<(String, Role, f64, f64, Option<f64>)> = Vec::new();

        // End studs.
        stud_reqs.push((
            "stud/start".to_owned(),
            Role::Stud,
            caps.s_start + t * 0.5,
            bp_top,
            None,
        ));
        stud_reqs.push((
            "stud/end".to_owned(),
            Role::Stud,
            caps.s_end - t * 0.5,
            bp_top,
            None,
        ));
        if spec.corner == CornerStyle::ThreeStud {
            if caps.start_through {
                stud_reqs.push((
                    "corner/start".to_owned(),
                    Role::Stud,
                    caps.s_start + depth - t * 0.5,
                    bp_top,
                    None,
                ));
            }
            if caps.end_through {
                stud_reqs.push((
                    "corner/end".to_owned(),
                    Role::Stud,
                    caps.s_end - depth + t * 0.5,
                    bp_top,
                    None,
                ));
            }
        }

        // Tee backing studs.
        if spec.tee == TeeStyle::Studs {
            for idx in 0..caps.tee_count {
                let s_mid = caps.tee_joins[idx];
                stud_reqs.push((
                    format!("tee/{idx}/L"),
                    Role::Stud,
                    s_mid - depth * 0.5 - t * 0.5,
                    bp_top,
                    None,
                ));
                stud_reqs.push((
                    format!("tee/{idx}/R"),
                    Role::Stud,
                    s_mid + depth * 0.5 + t * 0.5,
                    bp_top,
                    None,
                ));
            }
        }

        // Rough openings: kings, jacks, headers, sills, and cripples/short blocking.
        for &(op_id, s0, s1, sill_z, head_z, is_window) in &openings {
            let clear_w = s1 - s0;
            let jacks = spec.jacks.min(3);
            let kings = spec.kings.min(3);
            let mut jack_span_s0 = s0;
            let mut jack_span_s1 = s1;
            if let Some(hdr) = select_header(spec, clear_w) {
                let h_hdr = hdr
                    .height_m()
                    .min((top_at(0.5 * (s0 + s1)) - top_drop - head_z).max(0.05));
                let hdr_z0 = head_z;
                let hdr_z1 = head_z + h_hdr;
                jack_span_s0 = s0 - f64::from(jacks) * t;
                jack_span_s1 = s1 + f64::from(jacks) * t;
                if hdr.flat {
                    members.push(FramingMember::new(
                        &host,
                        spec,
                        format!("op/{op_id}/header"),
                        (Role::Header, Grain::Along),
                        [hdr.depth_m, depth],
                        hdr.plies.max(1),
                        [[jack_span_s0, jack_span_s1], across],
                        [[hdr_z0, hdr_z0], [hdr_z1, hdr_z1]],
                        (wall.start, u),
                    ));
                } else {
                    let plies = hdr.plies.clamp(1, 3);
                    let ply_w = (t * f64::from(plies)).min(depth);
                    let a_hdr = [across[0], across[0] + ply_w];
                    members.push(FramingMember::new(
                        &host,
                        spec,
                        format!("op/{op_id}/header"),
                        (Role::Header, Grain::Along),
                        [t, hdr.depth_m],
                        plies,
                        [[jack_span_s0, jack_span_s1], a_hdr],
                        [[hdr_z0, hdr_z0], [hdr_z1, hdr_z1]],
                        (wall.start, u),
                    ));
                }
                // Jacks underneath header.
                for j in 0..jacks {
                    let offset = (f64::from(j) + 0.5) * t;
                    stud_reqs.push((
                        format!("op/{op_id}/jack/L/{j}"),
                        Role::Jack,
                        s0 - offset,
                        bp_top,
                        Some(hdr_z0),
                    ));
                    stud_reqs.push((
                        format!("op/{op_id}/jack/R/{j}"),
                        Role::Jack,
                        s1 + offset,
                        bp_top,
                        Some(hdr_z0),
                    ));
                }
            }
            // Full-height kings outside jacks.
            for k in 0..kings {
                let offset = (f64::from(k) + 0.5) * t;
                stud_reqs.push((
                    format!("op/{op_id}/king/L/{k}"),
                    Role::King,
                    jack_span_s0 - offset,
                    bp_top,
                    None,
                ));
                stud_reqs.push((
                    format!("op/{op_id}/king/R/{k}"),
                    Role::King,
                    jack_span_s1 + offset,
                    bp_top,
                    None,
                ));
            }
            // Window sills underneath opening.
            if is_window
                && spec.sill_plates > 0
                && sill_z > bp_top + t * f64::from(spec.sill_plates)
            {
                let sills = spec.sill_plates.clamp(1, 3);
                let sill_bot = sill_z - f64::from(sills) * t;
                for i in 0..sills {
                    let z0 = sill_bot + f64::from(i) * t;
                    members.push(FramingMember::new(
                        &host,
                        spec,
                        format!("op/{op_id}/sill/{i}"),
                        (Role::Sill, Grain::Along),
                        sec,
                        1,
                        [[s0, s1], across],
                        [[z0, z0], [z0 + t, z0 + t]],
                        (wall.start, u),
                    ));
                }
            }
        }

        // Flush boundary/opening studs before emitting grid stations.
        let emit_one = |members: &mut Vec<FramingMember>,
                        stud_centres: &mut Vec<f64>,
                        key: String,
                        role: Role,
                        s_center: f64,
                        bot: f64,
                        top_override: Option<f64>| {
            let s0 = s_center - t * 0.5;
            let s1 = s_center + t * 0.5;
            let z_top0 = top_override.unwrap_or_else(|| top_at(s0) - top_drop);
            let z_top1 = top_override.unwrap_or_else(|| top_at(s1) - top_drop);
            if z_top0.min(z_top1) - bot <= EPS {
                return;
            }
            members.push(FramingMember::new(
                &host,
                spec,
                key,
                (role, Grain::Up),
                sec,
                1,
                [[s0, s1], across],
                [[bot, bot], [z_top0, z_top1]],
                (wall.start, u),
            ));
            if bot <= bp_top + EPS && top_override.is_none() {
                stud_centres.push(s_center);
            }
        };
        for (key, role, s_center, bot, top_override) in stud_reqs.drain(..) {
            emit_one(
                members,
                &mut stud_centres,
                key,
                role,
                s_center,
                bot,
                top_override,
            );
        }

        // Grid studs & cripples along standard spacing.
        let known_centres = stud_centres.clone();
        let stations = grid_stations(caps.s_start, caps.s_end, spec.spacing_m, spec.layout);
        for (idx, s_st) in stations.into_iter().enumerate() {
            let near_existing = known_centres.iter().any(|&c| (c - s_st).abs() < t - EPS);
            if near_existing {
                continue;
            }
            if !in_opening(s_st) {
                emit_one(
                    members,
                    &mut stud_centres,
                    format!("stud/grid/{idx}"),
                    Role::Stud,
                    s_st,
                    bp_top,
                    None,
                );
            } else {
                // Cripples over header or under window sill.
                for &(op_id, s0, s1, sill_z, head_z, is_window) in &openings {
                    if s_st <= s0 + t * 0.5 || s_st >= s1 - t * 0.5 {
                        continue;
                    }
                    let hdr_h = select_header(spec, s1 - s0).map_or(0.0, |h| h.height_m());
                    let top_hdr = head_z + hdr_h;
                    let wall_top = top_at(s_st) - top_drop;
                    if wall_top - top_hdr >= MIN_CRIPPLE_THICKNESS_MULT * t {
                        emit_one(
                            members,
                            &mut stud_centres,
                            format!("op/{op_id}/cripple/top/{idx}"),
                            Role::Cripple,
                            s_st,
                            top_hdr,
                            None,
                        );
                    }
                    if is_window {
                        let sill_bot = sill_z - f64::from(spec.sill_plates) * t;
                        if sill_bot - bp_top >= MIN_CRIPPLE_THICKNESS_MULT * t {
                            emit_one(
                                members,
                                &mut stud_centres,
                                format!("op/{op_id}/cripple/bot/{idx}"),
                                Role::Cripple,
                                s_st,
                                bp_top,
                                Some(sill_bot),
                            );
                        }
                    }
                }
            }
        }

        // 2. Flat blocking rows between adjacent full-height studs.
        stud_centres.sort_by(f64::total_cmp);
        stud_centres.dedup_by(|a, b| (*a - *b).abs() <= EPS);
        for (bi, &bz) in spec.blocking_heights_m.iter().enumerate() {
            if bz <= bp_top + t || bz + t >= h0.min(h1) - top_drop {
                continue;
            }
            for w in stud_centres.windows(2) {
                let s_a = w[0] + t * 0.5;
                let s_b = w[1] - t * 0.5;
                if s_b - s_a <= 0.04
                    || openings
                        .iter()
                        .any(|&(_, o0, o1, _, _, _)| s_b > o0 && s_a < o1)
                {
                    continue;
                }
                members.push(FramingMember::new(
                    &host,
                    spec,
                    format!("blocking/{bi}/{s_a:.2}"),
                    (Role::Blocking, Grain::Along),
                    sec,
                    1,
                    [[s_a, s_b], across],
                    [[bz, bz], [bz + t, bz + t]],
                    (wall.start, u),
                ));
            }
        }

        // 3. Bottom & Top plates, split by `$O(n^2)$` splice DP over full-height studs.
        let full_stud_supports: Vec<f64> = stud_centres
            .iter()
            .copied()
            .filter(|&s| !in_opening(s))
            .collect();
        let longest = spec.longest_stock_m();

        // Bottom plates (split around doors/openings where sill_z == 0!).
        let mut bot_runs: Vec<[f64; 2]> = vec![[caps.s_start, caps.s_end]];
        for &(_, o0, o1, sill_z, _, _) in &openings {
            if sill_z > 0.05 {
                continue;
            }
            let mut next = Vec::new();
            for [r0, r1] in bot_runs {
                if o1 <= r0 + EPS || o0 >= r1 - EPS {
                    next.push([r0, r1]);
                } else {
                    if o0 - r0 > t {
                        next.push([r0, o0]);
                    }
                    if r1 - o1 > t {
                        next.push([o1, r1]);
                    }
                }
            }
            bot_runs = next;
        }
        for ply in 0..bottom_plates {
            let z0 = f64::from(ply) * t;
            for (ri, &[r0, r1]) in bot_runs.iter().enumerate() {
                let splices = spliced(&full_stud_supports, [r0, r1], longest, t, 0.0, |too_long| {
                    warnings.push(format!(
                        "{host}: guia inferior de {:.2} m excede maior barra comercial ({:.2} m).",
                        too_long, longest
                    ));
                });
                let mut prev = r0;
                for (pi, s_split) in splices.into_iter().chain(std::iter::once(r1)).enumerate() {
                    members.push(FramingMember::new(
                        &host,
                        spec,
                        format!("bottom_plate/{ply}/{ri}/{pi}"),
                        (Role::BottomPlate, Grain::Along),
                        sec,
                        1,
                        [[prev, s_split], across],
                        [[z0, z0], [z0 + t, z0 + t]],
                        (wall.start, u),
                    ));
                    prev = s_split;
                }
            }
        }

        // Top plates: upper plate staggered `>= TOP_SPLICE_STAGGER_M` relative to lower top plate!
        let mut lower_splices: Vec<f64> = Vec::new();
        for ply in 0..top_plates {
            let candidates: Vec<f64> = if ply > 0 && !lower_splices.is_empty() {
                let filtered: Vec<f64> = full_stud_supports
                    .iter()
                    .copied()
                    .filter(|&s| {
                        lower_splices
                            .iter()
                            .all(|&ls| (ls - s).abs() >= TOP_SPLICE_STAGGER_M - EPS)
                    })
                    .collect();
                if filtered.is_empty() {
                    full_stud_supports.clone()
                } else {
                    filtered
                }
            } else {
                full_stud_supports.clone()
            };
            let p_start = if caps.start_through && top_plates > 1 && ply == 0 {
                caps.s_start + caps.lap_start_with_depth.unwrap_or(0.0)
            } else {
                caps.s_start
            };
            let p_end = if caps.end_through && top_plates > 1 && ply == 0 {
                caps.s_end - caps.lap_end_with_depth.unwrap_or(0.0)
            } else {
                caps.s_end
            };
            let splices = spliced(&candidates, [p_start, p_end], longest, t, 0.0, |too_long| {
                warnings.push(format!(
                        "{host}: guia superior (camada {}) de {:.2} m excede maior barra comercial ({:.2} m).",
                        ply + 1,
                        too_long,
                        longest
                    ));
            });
            if ply == 0 {
                lower_splices = splices.clone();
            }
            let z_off = f64::from(top_plates - 1 - ply) * t;
            let mut prev = p_start;
            for (pi, s_split) in splices
                .into_iter()
                .chain(std::iter::once(p_end))
                .enumerate()
            {
                let z0_a = top_at(prev) - top_drop + z_off;
                let z0_b = top_at(s_split) - top_drop + z_off;
                members.push(FramingMember::new(
                    &host,
                    spec,
                    format!("top_plate/{ply}/{pi}"),
                    (Role::TopPlate, Grain::Along),
                    sec,
                    1,
                    [[prev, s_split], across],
                    [[z0_a, z0_b], [z0_a + t, z0_b + t]],
                    (wall.start, u),
                ));
                prev = s_split;
            }
        }
    }
}
