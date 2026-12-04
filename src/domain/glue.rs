//! Geometry-derived coupling (`glue`) between straight walls and underlying
//! strip-footing [`Run`](super::runs::Run)s (T-36).
//!
//! Zero wall IDs are stored on a strip-footing run: when a wall is moved,
//! resized or has its base elevation edited, the relationship is derived fresh
//! from current coordinates so wall deletion never leaves dangling references.

use std::collections::HashMap;

use super::element::Element;
use super::geometry::Point;
use super::model::{Project, Wall};
use super::runs::{Justify, Run, RunKind, RunType, TOL_M};

/// Whether `r` lies horizontally flat (eligible to support a wall base).
pub fn is_flat_run(r: &Run) -> bool {
    r.start.distance(r.end) > TOL_M
        && r.end_offset_m
            .is_none_or(|e| (e - r.offset_m).abs() <= TOL_M)
}

/// Top Z coordinate (metres) of `r` at storey elevation `base_z_m`.
pub fn run_top_z(base_z_m: f64, r: &Run, ty: &RunType) -> f64 {
    let z = base_z_m + r.offset_m;
    match r.justify {
        Justify::Top => z,
        Justify::Centre => z + ty.depth_m * 0.5,
        Justify::Bottom => z + ty.depth_m,
    }
}

fn squareness(a: f64, b: f64) -> f64 {
    TOL_M / a.max(b).max(TOL_M)
}

fn off_line(p: Point, a: Point, b: Point) -> f64 {
    let d = b.minus(a);
    let len = d.length();
    if len <= TOL_M {
        return p.distance(a);
    }
    (d.x * (p.y - a.y) - d.y * (p.x - a.x)).abs() / len
}

/// Whether straight `wall` (at `wall_base_z`) rests cleanly upon strip-footing `run`.
pub fn holds(wall_base_z: f64, wall: &Wall, base_z_m: f64, run: &Run, ty: &RunType) -> bool {
    if run.kind != RunKind::StripFooting || !is_flat_run(run) || wall.is_arc() {
        return false;
    }
    let u = wall.end.minus(wall.start);
    let v = run.end.minus(run.start);
    let (lw, lf) = (u.length(), v.length());
    if lw <= TOL_M || lf <= TOL_M {
        return false;
    }
    let cross = (u.x * v.y - u.y * v.x).abs();
    if cross > squareness(lw, lf) * lw * lf {
        return false;
    }
    if off_line(run.start, wall.start, wall.end) > TOL_M
        || off_line(run.end, wall.start, wall.end) > TOL_M
    {
        return false;
    }
    let d = u.scaled(1.0 / lw);
    let s0 = run.start.minus(wall.start).dot(d);
    let s1 = run.end.minus(wall.start).dot(d);
    let (f0, f1) = (s0.min(s1), s0.max(s1));
    if lw.min(f1) - 0.0_f64.max(f0) <= TOL_M {
        return false;
    }
    (run_top_z(base_z_m, run, ty) - wall_base_z).abs() <= TOL_M
}

/// Returns a copy of `r` vertically adjusted so its top rests at `base_z_target`.
pub fn placed_on_top(base_z_m: f64, r: &Run, ty: &RunType, base_z_target: f64) -> Run {
    let shift = match r.justify {
        Justify::Top => 0.0,
        Justify::Centre => ty.depth_m * 0.5,
        Justify::Bottom => ty.depth_m,
    };
    let offset_m = base_z_target - base_z_m - shift;
    Run {
        offset_m,
        end_offset_m: r.end_offset_m.map(|_| offset_m),
        ..r.clone()
    }
}

/// Maps `r`'s endpoints via `map` while preserving heights and IDs.
pub fn mapped_endpoints(r: &Run, map: impl Fn(Point) -> Point) -> Run {
    Run {
        start: map(r.start),
        end: map(r.end),
        ..r.clone()
    }
}

/// Finds the straight wall glued above strip-footing `run`, derived purely geometrically.
pub fn wall_of<'a>(
    walls: &'a [Wall],
    wall_base_z: f64,
    base_z_m: f64,
    run: &Run,
    ty: &RunType,
) -> Option<&'a Wall> {
    if run.kind != RunKind::StripFooting || !is_flat_run(run) {
        return None;
    }
    walls
        .iter()
        .filter(|w| holds(wall_base_z, w, base_z_m, run, ty))
        .min_by(|a, b| {
            let da = (run_top_z(base_z_m, run, ty) - wall_base_z).abs();
            let db = (run_top_z(base_z_m, run, ty) - wall_base_z).abs();
            da.total_cmp(&db).then_with(|| a.id.cmp(&b.id))
        })
}

/// All strip-footing runs glued to `wall`.
pub fn footings_of<'a>(
    wall_base_z: f64,
    wall: &Wall,
    base_z_m: f64,
    runs: &'a [Run],
    resolve_type: &impl Fn(&Run) -> RunType,
) -> Vec<&'a Run> {
    runs.iter()
        .filter(|r| holds(wall_base_z, wall, base_z_m, r, &resolve_type(r)))
        .collect()
}

/// Keeps strip-footing runs glued to walls that moved or resized between `previous` and `self`.
/// Runs that were edited directly in this same step or pinned in `self.pinned` stay put.
pub fn sync_glued_runs(project: &mut Project, previous: &Project) {
    if previous.runs.is_empty() || project.runs.is_empty() {
        return;
    }
    let prev_walls: HashMap<u64, &Wall> = previous.walls.iter().map(|w| (w.id, w)).collect();
    let curr_walls: HashMap<u64, &Wall> = project.walls.iter().map(|w| (w.id, w)).collect();
    let prev_runs: HashMap<u64, &Run> = previous.runs.iter().map(|r| (r.id, r)).collect();

    let prev_z = previous.active_floor_z_m();
    let curr_z = project.active_floor_z_m();

    let mut moved_endpoints: Vec<(Point, Point)> = Vec::new();
    let updated_indices: Vec<usize> = (0..project.runs.len()).collect();

    for idx in updated_indices {
        let run = &project.runs[idx];
        if run.kind != RunKind::StripFooting || project.pinned.contains(&Element::Run(run.id)) {
            continue;
        }
        let Some(&prev_run) = prev_runs.get(&run.id) else {
            continue;
        };
        // Respect manual run edits performed in the same transaction.
        if !run.start.near(prev_run.start, 1e-4) || !run.end.near(prev_run.end, 1e-4) {
            continue;
        }
        let prev_ty = previous.resolve_run_type(prev_run);
        let Some(old_w) = wall_of(&previous.walls, prev_z, prev_z, prev_run, &prev_ty) else {
            continue;
        };
        let Some(&new_w) = curr_walls.get(&old_w.id) else {
            // Host wall deleted: leave footing orphaned cleanly at current coordinates.
            continue;
        };
        if new_w.is_arc()
            || (old_w.start.near(new_w.start, 1e-4)
                && old_w.end.near(new_w.end, 1e-4)
                && (prev_z - curr_z).abs() <= 1e-4)
        {
            continue;
        }
        let Some(old_dir) = old_w.end.minus(old_w.start).normalized() else {
            continue;
        };
        let old_len = old_w.length().max(TOL_M);
        let Some(new_dir) = new_w.end.minus(new_w.start).normalized() else {
            continue;
        };
        let new_len = new_w.length().max(TOL_M);
        let new_n = Point::new(-new_dir.y, new_dir.x);
        let old_n = Point::new(-old_dir.y, old_dir.x);
        let start_fixed = old_w.start.near(new_w.start, 1e-3);
        let end_fixed = old_w.end.near(new_w.end, 1e-3);

        let transform = |p: Point| -> Point {
            let rel = p.minus(old_w.start);
            let s = rel.dot(old_dir);
            let side = rel.dot(old_n);
            let new_s = if start_fixed && !end_fixed {
                s + (new_len - old_len) * (s / old_len).clamp(0.0, 1.0)
            } else if end_fixed && !start_fixed {
                s + (new_len - old_len) * (1.0 - (s / old_len).clamp(0.0, 1.0))
            } else {
                s / old_len * new_len
            };
            new_w
                .start
                .translated(new_dir.scaled(new_s))
                .translated(new_n.scaled(side))
        };

        let old_start = prev_run.start;
        let old_end = prev_run.end;
        let curr_ty = project.resolve_run_type(run);
        let mut moved = mapped_endpoints(run, transform);
        if (prev_z - curr_z).abs() > 1e-4 {
            moved = placed_on_top(curr_z, &moved, &curr_ty, curr_z);
        }
        moved_endpoints.push((old_start, moved.start));
        moved_endpoints.push((old_end, moved.end));
        project.runs[idx] = moved;
    }

    // Stretch adjacent strip footings whose endpoints shared the old footing corner.
    let _ = prev_walls;
    if moved_endpoints.is_empty() {
        return;
    }
    for r in &mut project.runs {
        if r.kind != RunKind::StripFooting
            || !r.join
            || project.pinned.contains(&Element::Run(r.id))
        {
            continue;
        }
        for &(old_pt, new_pt) in &moved_endpoints {
            if r.start.distance(old_pt) <= TOL_M {
                r.start = new_pt;
            }
            if r.end.distance(old_pt) <= TOL_M {
                r.end = new_pt;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::domain::runs::default_run_types;

    #[test]
    fn strip_footing_glues_to_wall_and_moves_without_stored_ids() {
        let mut p = Project::default();
        let wid = p
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let ty = default_run_types()
            .into_iter()
            .find(|t| t.kind == RunKind::StripFooting)
            .unwrap();
        let fid = p
            .add_run(Run {
                id: 0,
                kind: RunKind::StripFooting,
                type_name: ty.name.clone(),
                start: Point::new(0.0, 0.0),
                end: Point::new(4.0, 0.0),
                offset_m: 0.0,
                end_offset_m: None,
                justify: Justify::Top,
                join: true,
                system: String::new(),
                layer_id: None,
                params: BTreeMap::new(),
            })
            .unwrap();

        let wall = p.walls.iter().find(|w| w.id == wid).unwrap();
        assert_eq!(
            wall_of(&p.walls, 0.0, 0.0, &p.runs[0], &ty).unwrap().id,
            wid
        );
        assert_eq!(
            footings_of(0.0, wall, 0.0, &p.runs, &|_| ty.clone()).len(),
            1
        );

        // Move wall 1.5 m in Y and verify glued footing moves automatically.
        let prev = p.clone();
        p.walls.iter_mut().find(|w| w.id == wid).unwrap().start.y = 1.5;
        p.walls.iter_mut().find(|w| w.id == wid).unwrap().end.y = 1.5;
        sync_glued_runs(&mut p, &prev);

        let moved = p.runs.iter().find(|r| r.id == fid).unwrap();
        assert!((moved.start.y - 1.5).abs() < 1e-6);
        assert!((moved.end.y - 1.5).abs() < 1e-6);

        // Delete wall -> footing remains intact with zero dangling wall refs.
        let prev2 = p.clone();
        p.walls.retain(|w| w.id != wid);
        sync_glued_runs(&mut p, &prev2);
        assert!(p.runs.iter().any(|r| r.id == fid));
        assert!(wall_of(&p.walls, 0.0, 0.0, &p.runs[0], &ty).is_none());
    }
}
