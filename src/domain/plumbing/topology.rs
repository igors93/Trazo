//! Connected 3D pipe network synthesis and its summary (T-39).
//!
//! Converts the analytical cold water, hot water, sewage, rainwater and fire
//! hydrant designs into [`Run`] (`RunKind::Pipe`) graphs whose pipes meet at
//! shared nodes: the sewage takes its elevations from the outfall upwards at
//! each pipe's fall, the gutters fall at the least slope the rain pack asks,
//! and the hydrant main is one tree from the reservoir. The analysis of the
//! connected network lives in [`super::connectivity`]; this module keeps
//! the summary the reports and the tools have always read.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::runs::{Justify, Run, RunKind, RunType};

use super::cold_water::cold_water;
use super::connectivity::{IssueKind, network_analysis};
use super::hot_water::hot_water;
use super::hydrant::hydrant_design;
use super::rainwater::rainwater;
use super::sewage::sewage;

/// Depth of the sewage's highest point under the floor, m.
const SEWAGE_TOP_Z_M: f64 = -0.15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopologySeverity {
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TopologyIssue {
    pub severity: TopologySeverity,
    pub system: String,
    pub run_id: Option<u64>,
    pub message: String,
}

/// The summary of the connected network.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlumbingTopologyReport {
    pub run_count: usize,
    pub auto_run_count: usize,
    pub manual_run_count: usize,
    pub total_length_m: f64,
    /// Couplings, reducers and elbows (two pipes on a node).
    pub junction_fittings: usize,
    /// Tees, junctions and crosses.
    pub tee_fittings: usize,
    /// Pipe ends that touch nothing.
    pub disconnected_endpoints: usize,
    /// Gravity pipes uphill or with too little fall.
    pub slope_violations: usize,
    /// Separate networks.
    pub networks: usize,
    pub by_system_m: Vec<(String, f64)>,
    pub issues: Vec<TopologyIssue>,
}

fn pipe_type_name(dn_mm: f64) -> String {
    format!("Tubo PVC DN {:.0}", dn_mm)
}

fn make_pipe_run(
    id: u64,
    system: &str,
    dn_mm: f64,
    start: Point,
    z0: f64,
    end: Point,
    z1: f64,
) -> Run {
    let mut params = BTreeMap::new();
    params.insert("plumbing_auto".to_owned(), serde_json::Value::Bool(true));
    params.insert("dn_mm".to_owned(), serde_json::json!(dn_mm));
    Run {
        id,
        kind: RunKind::Pipe,
        type_name: pipe_type_name(dn_mm),
        start,
        end,
        offset_m: z0,
        end_offset_m: Some(z1),
        justify: Justify::Centre,
        join: true,
        system: system.to_owned(),
        layer_id: None,
        params,
    }
}

fn ensure_pipe_run_type(project: &mut Project, dn_mm: f64) {
    let name = pipe_type_name(dn_mm);
    if project.run_types.iter().any(|t| t.name == name) {
        return;
    }
    let diam_m = (dn_mm / 1000.0).max(0.016);
    project.run_types.push(RunType {
        name,
        kind: RunKind::Pipe,
        width_m: diam_m,
        depth_m: diam_m,
        round: true,
        material: "PVC/Aço".to_owned(),
        profile: None,
    });
}

/// Plan key of a point, to the millimetre.
fn plan_key(p: Point) -> (i64, i64) {
    ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64)
}

/// Elevations of the sewage's plan nodes: from the outfall upstream, each
/// pipe rising by its own fall, then lowered so the highest point sits just
/// under the floor. Nodes the outfall does not reach keep `None`.
/// Plan node → its neighbours and the rise to each.
type DrainGraph = HashMap<(i64, i64), Vec<((i64, i64), f64)>>;

fn sewage_elevations(drains: &[super::sewage::Drain], exit_at: Point) -> HashMap<(i64, i64), f64> {
    let mut edges: DrainGraph = HashMap::new();
    for drain in drains {
        for leg in drain.path.windows(2) {
            let rise = drain.slope.max(0.0) * leg[0].distance(leg[1]);
            let (a, b) = (plan_key(leg[0]), plan_key(leg[1]));
            edges.entry(a).or_default().push((b, rise));
            edges.entry(b).or_default().push((a, rise));
        }
    }
    let mut rise: HashMap<(i64, i64), f64> = HashMap::new();
    // The outfall, or the drain node nearest to it (the septic tank is not a
    // drain vertex).
    let target = plan_key(exit_at);
    let Some(start) = edges.keys().copied().min_by_key(|k| {
        let (dx, dy) = (k.0 - target.0, k.1 - target.1);
        dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
    }) else {
        return rise;
    };
    rise.insert(start, 0.0);
    let mut queue = std::collections::VecDeque::from([start]);
    while let Some(node) = queue.pop_front() {
        let here = rise[&node];
        for &(next, step) in edges.get(&node).map_or(&[][..], Vec::as_slice) {
            if let std::collections::hash_map::Entry::Vacant(slot) = rise.entry(next) {
                slot.insert(here + step);
                queue.push_back(next);
            }
        }
    }
    let top = rise.values().copied().fold(0.0, f64::max);
    rise.values_mut()
        .for_each(|z| *z = SEWAGE_TOP_Z_M - (top - *z));
    rise
}

/// Drops the vertices where a path doubles back on itself in plan (a
/// design path that overshoots and returns): the pipe runs straight to
/// where it was going instead of folding over itself.
fn without_backtracks(pts: &[(Point, f64)]) -> Vec<(Point, f64)> {
    let mut out: Vec<(Point, f64)> = Vec::with_capacity(pts.len());
    for &p in pts {
        if let Some(&last) = out.last()
            && last.0.distance(p.0) < 0.005
            && (last.1 - p.1).abs() < 0.005
        {
            continue;
        }
        out.push(p);
        while out.len() >= 3 {
            let n = out.len();
            let (a, b, c) = (out[n - 3].0, out[n - 2].0, out[n - 1].0);
            let reverses = match (b.minus(a).normalized(), c.minus(b).normalized()) {
                (Some(u), Some(v)) => u.dot(v) < -0.98,
                _ => false,
            };
            if !reverses {
                break;
            }
            out.remove(n - 2);
        }
    }
    out
}

/// Synthesizes deterministic preview 3D `RunKind::Pipe` segments from all active plumbing
/// & fire analyses without mutating `project`.
pub fn preview_plumbing_runs(project: &Project) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut next_id = project.runs.iter().map(|r| r.id).max().unwrap_or(0) + 1;

    let mut push_poly_3d = |system: &str, dn_mm: f64, pts: &[(Point, f64)], gutter: bool| {
        let pts = without_backtracks(pts);
        for w in pts.windows(2) {
            let (a, za) = w[0];
            let (b, zb) = w[1];
            if a.distance(b) > 0.005 || (zb - za).abs() > 0.005 {
                let mut run = make_pipe_run(next_id, system, dn_mm, a, za, b, zb);
                if gutter {
                    run.params
                        .insert("gutter".to_owned(), serde_json::Value::Bool(true));
                }
                runs.push(run);
                next_id += 1;
            }
        }
    };

    let cold = cold_water(project);
    if let Some(cold) = &cold {
        for pipe in &cold.network.pipes {
            let pts: Vec<(Point, f64)> = pipe.path.iter().map(|n| (n.at, n.z)).collect();
            push_poly_3d("Água fria", pipe.dn, &pts, false);
        }
    }
    if let Some(hot) = hot_water(project)
        && let Some(net) = &hot.network
    {
        for pipe in &net.pipes {
            let pts: Vec<(Point, f64)> = pipe.path.iter().map(|n| (n.at, n.z)).collect();
            push_poly_3d("Água quente", pipe.dn, &pts, false);
        }
    }
    if let Some(sew) = sewage(project) {
        let elevations = sewage_elevations(&sew.drains, sew.exit_at);
        let mut z = -0.35;
        for drain in &sew.drains {
            let reached = drain
                .path
                .iter()
                .all(|p| elevations.contains_key(&plan_key(*p)));
            let pts: Vec<(Point, f64)> = if reached {
                drain
                    .path
                    .iter()
                    .map(|p| (*p, elevations[&plan_key(*p)]))
                    .collect()
            } else {
                // Not reached from the outfall: falls on its own.
                let mut acc = 0.0;
                let start = z;
                drain
                    .path
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        if i > 0 {
                            acc += drain.path[i - 1].distance(*p);
                        }
                        (*p, start - drain.slope * acc)
                    })
                    .collect()
            };
            push_poly_3d("Esgoto", drain.dn, &pts, false);
            if !reached {
                z = (z - drain.slope * drain.length_m).max(-1.6);
            }
        }
    }
    // With no roof drawn the rainwater design only assumes a slab drained at
    // its edges; like its verdict, the 3D network leaves that guess out
    // instead of drawing gutters at an eave that does not exist.
    if let Some(rain) = rainwater(project)
        && !rain.flat_slab
    {
        let eave_z = project.wall_height.max(2.6);
        let min_fall =
            super::rules::StormRules::for_project(project).map_or(0.005, |r| r.min_slope);
        for gutter in &rain.gutters {
            let fall = (min_fall * gutter.from.distance(gutter.to)).max(0.02);
            push_poly_3d(
                "Águas pluviais",
                gutter.gutter_mm,
                &[(gutter.from, eave_z), (gutter.to, eave_z - fall)],
                true,
            );
            for dp in &gutter.downpipes {
                // The downpipe leaves the gutter at its own height there.
                let t = {
                    let len = gutter.from.distance(gutter.to).max(1e-9);
                    (dp.distance(gutter.from) / len).clamp(0.0, 1.0)
                };
                push_poly_3d(
                    "Águas pluviais",
                    gutter.downpipe_mm,
                    &[(*dp, eave_z - fall * t), (*dp, -0.35)],
                    false,
                );
            }
        }
    }
    if let Some(fire) = hydrant_design(project) {
        // One main from the reservoir along its row, a branch to each hydrant.
        let (tank_at, top_z) = match (project.upper_reservoir(), &cold) {
            (Some(tank), _) => (tank.at, tank.z_m),
            (None, Some(c)) => (c.tank_at, c.tank_base_m),
            (None, None) => (
                project.plumbing.tank_at.unwrap_or(Point::ORIGIN),
                project.plumbing.tank_base_m.unwrap_or(project.wall_height),
            ),
        };
        let mut xs: Vec<f64> = fire.hydrants.iter().map(|h| h.at.x).collect();
        xs.push(tank_at.x);
        xs.sort_by(f64::total_cmp);
        xs.dedup_by(|a, b| (*a - *b).abs() < 0.005);
        let main: Vec<(Point, f64)> = xs
            .iter()
            .map(|x| (Point::new(*x, tank_at.y), top_z))
            .collect();
        push_poly_3d("Incêndio (Hidrantes IT-22)", fire.main_dn_mm, &main, false);
        for node in &fire.hydrants {
            let corner = Point::new(node.at.x, tank_at.y);
            push_poly_3d(
                "Incêndio (Hidrantes IT-22)",
                fire.main_dn_mm,
                &[
                    (corner, top_z),
                    (node.at, top_z),
                    (node.at, node.elevation_m),
                ],
                false,
            );
        }
    }

    runs
}

/// Replaces auto-generated `plumbing_auto` pipe runs in `project.runs` while preserving
/// user-drawn runs, registers missing pipe [`RunType`] definitions, and returns generated count.
pub fn sync_plumbing_runs(project: &mut Project) -> usize {
    project.runs.retain(|r| {
        !(r.kind == RunKind::Pipe
            && r.params
                .get("plumbing_auto")
                .and_then(|v| v.as_bool())
                .unwrap_or(false))
    });
    let generated = preview_plumbing_runs(project);
    let mut dns: Vec<f64> = generated
        .iter()
        .filter_map(|r| r.params.get("dn_mm").and_then(|v| v.as_f64()))
        .collect();
    dns.sort_by(f64::total_cmp);
    dns.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    for dn in dns {
        ensure_pipe_run_type(project, dn);
    }
    let count = generated.len();
    project.runs.extend(generated);
    project.ensure_all_guids();
    count
}

/// The summary of the connected network analysis over the project's pipe
/// runs (or the synthesized preview when none are baked yet).
pub fn validate_plumbing_runs(project: &Project) -> PlumbingTopologyReport {
    let analysis = network_analysis(project);
    let auto = analysis.pipes.iter().filter(|p| p.auto).count();
    let mut report = PlumbingTopologyReport {
        run_count: analysis.pipes.len(),
        auto_run_count: auto,
        manual_run_count: analysis.pipes.len() - auto,
        total_length_m: analysis.total_length_m,
        networks: analysis.components.len(),
        disconnected_endpoints: analysis.count(IssueKind::OpenEnd),
        slope_violations: analysis.count(IssueKind::ReverseSlope)
            + analysis.count(IssueKind::LowSlope),
        by_system_m: analysis
            .by_system_m
            .iter()
            .map(|(s, m)| (s.label().to_owned(), *m))
            .collect(),
        ..PlumbingTopologyReport::default()
    };
    for f in &analysis.fittings {
        use super::connectivity::FittingKind as F;
        match f.kind {
            F::Coupling | F::Reducer | F::Elbow45 | F::Elbow90 => report.junction_fittings += 1,
            F::Tee | F::Junction45 | F::Cross => report.tee_fittings += 1,
        }
    }
    report.issues = analysis
        .issues
        .iter()
        .map(|i| TopologyIssue {
            severity: i.severity,
            system: i.system.label().to_owned(),
            run_id: i.run_id,
            message: i.message.clone(),
        })
        .collect();
    report
}
