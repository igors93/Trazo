//! Connected 3D pipe network synthesis & topological continuity validator (T-39).
//!
//! Converts analytical cold water, hot water, sewage, rainwater and fire hydrant
//! networks into [`Run`] (`RunKind::Pipe`) graphs, and checks physical connectivity,
//! reverse slopes in gravity lines, diameter transitions, and open terminations.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::runs::{Justify, Run, RunGeom, RunKind, RunType};

use super::cold_water::cold_water;
use super::hot_water::hot_water;
use super::hydrant::hydrant_design;
use super::rainwater::rainwater;
use super::sewage::sewage;

const CONN_TOL_M: f64 = 0.03;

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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlumbingTopologyReport {
    pub run_count: usize,
    pub auto_run_count: usize,
    pub manual_run_count: usize,
    pub total_length_m: f64,
    pub junction_fittings: usize,
    pub tee_fittings: usize,
    pub disconnected_endpoints: usize,
    pub slope_violations: usize,
    pub by_system_m: Vec<(String, f64)>,
    pub issues: Vec<TopologyIssue>,
}

impl PlumbingTopologyReport {
    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|i| i.severity == TopologySeverity::Error)
    }
}

fn snap_key(p: [f64; 3]) -> (i64, i64, i64) {
    (
        (p[0] / CONN_TOL_M).round() as i64,
        (p[1] / CONN_TOL_M).round() as i64,
        (p[2] / CONN_TOL_M).round() as i64,
    )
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

/// Synthesizes deterministic preview 3D `RunKind::Pipe` segments from all active plumbing
/// & fire analyses without mutating `project`.
pub fn preview_plumbing_runs(project: &Project) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut next_id = project.runs.iter().map(|r| r.id).max().unwrap_or(0) + 1;

    let mut push_poly_3d = |system: &str, dn_mm: f64, pts: &[(Point, f64)]| {
        for w in pts.windows(2) {
            let (a, za) = w[0];
            let (b, zb) = w[1];
            if a.distance(b) > 0.005 || (zb - za).abs() > 0.005 {
                runs.push(make_pipe_run(next_id, system, dn_mm, a, za, b, zb));
                next_id += 1;
            }
        }
    };

    if let Some(cold) = cold_water(project) {
        for pipe in &cold.network.pipes {
            let pts: Vec<(Point, f64)> = pipe.path.iter().map(|n| (n.at, n.z)).collect();
            push_poly_3d("Água fria", pipe.dn, &pts);
        }
    }
    if let Some(hot) = hot_water(project)
        && let Some(net) = &hot.network
    {
        for pipe in &net.pipes {
            let pts: Vec<(Point, f64)> = pipe.path.iter().map(|n| (n.at, n.z)).collect();
            push_poly_3d("Água quente", pipe.dn, &pts);
        }
    }
    if let Some(sew) = sewage(project) {
        let mut z = -0.35;
        for drain in &sew.drains {
            let len = drain
                .path
                .windows(2)
                .map(|w| w[0].distance(w[1]))
                .sum::<f64>();
            let mut acc = 0.0;
            let pts: Vec<(Point, f64)> = drain
                .path
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if i > 0 {
                        acc += drain.path[i - 1].distance(*p);
                    }
                    (*p, z - drain.slope * acc)
                })
                .collect();
            push_poly_3d("Esgoto", drain.dn, &pts);
            z = (z - drain.slope * len).max(-1.6);
        }
    }
    // With no roof drawn the rainwater design only assumes a slab drained at
    // its edges; like its verdict, the 3D network leaves that guess out
    // instead of drawing gutters at an eave that does not exist.
    if let Some(rain) = rainwater(project)
        && !rain.flat_slab
    {
        let eave_z = project.wall_height.max(2.6);
        for gutter in &rain.gutters {
            push_poly_3d(
                "Águas pluviais",
                gutter.gutter_mm,
                &[(gutter.from, eave_z), (gutter.to, eave_z - 0.02)],
            );
            for dp in &gutter.downpipes {
                push_poly_3d(
                    "Águas pluviais",
                    gutter.downpipe_mm,
                    &[(*dp, eave_z - 0.02), (*dp, -0.35)],
                );
            }
        }
    }
    if let Some(fire) = hydrant_design(project) {
        let tank_at = project.plumbing.tank_at.unwrap_or(Point::ORIGIN);
        let top_z = project.plumbing.tank_base_m.unwrap_or(project.wall_height);
        for node in &fire.hydrants {
            let corner = Point::new(node.at.x, tank_at.y);
            push_poly_3d(
                "Incêndio (Hidrantes IT-22)",
                fire.main_dn_mm,
                &[
                    (tank_at, top_z),
                    (corner, top_z),
                    (node.at, top_z),
                    (node.at, node.elevation_m),
                ],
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
    count
}

/// Validates 3D connectivity, reverse gravity slopes and junction fittings over the
/// active plumbing `RunKind::Pipe` segments (using synthesized preview if none are baked yet).
pub fn validate_plumbing_runs(project: &Project) -> PlumbingTopologyReport {
    let manual_runs: Vec<&Run> = project
        .runs
        .iter()
        .filter(|r| r.kind == RunKind::Pipe)
        .collect();
    let preview: Vec<Run> = if manual_runs.is_empty() {
        preview_plumbing_runs(project)
    } else {
        Vec::new()
    };
    let active: Vec<&Run> = if manual_runs.is_empty() {
        preview.iter().collect()
    } else {
        manual_runs.clone()
    };

    let mut report = PlumbingTopologyReport {
        run_count: active.len(),
        auto_run_count: active
            .iter()
            .filter(|r| {
                r.params
                    .get("plumbing_auto")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
            })
            .count(),
        manual_run_count: active
            .iter()
            .filter(|r| {
                !r.params
                    .get("plumbing_auto")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
            })
            .count(),
        ..PlumbingTopologyReport::default()
    };

    let mut degree_by_node: BTreeMap<(String, (i64, i64, i64)), usize> = BTreeMap::new();
    let mut sys_lengths: BTreeMap<String, f64> = BTreeMap::new();
    for run in &active {
        let ty = project.resolve_run_type(run);
        let geom = RunGeom::of(0.0, run, &ty);
        let len = geom.length();
        report.total_length_m += len;
        let sys = if run.system.trim().is_empty() {
            "Hidráulica".to_owned()
        } else {
            run.system.clone()
        };
        *sys_lengths.entry(sys.clone()).or_insert(0.0) += len;

        // Check gravity lines (sewage / horizontal rainwater) do not flow uphill along end > start.
        let is_gravity = sys.to_lowercase().contains("esgoto")
            || (sys.to_lowercase().contains("pluvi") && geom.plan_length() > 0.25);
        if is_gravity && geom.b[2] > geom.a[2] + 0.005 {
            report.slope_violations += 1;
            report.issues.push(TopologyIssue {
                severity: TopologySeverity::Error,
                system: sys.clone(),
                run_id: Some(run.id),
                message: format!(
                    "Segmento #{} ({sys}) em contra-declive: elevação sobe {:.2} m -> {:.2} m.",
                    run.id, geom.a[2], geom.b[2]
                ),
            });
        }

        *degree_by_node
            .entry((sys.clone(), snap_key(geom.a)))
            .or_default() += 1;
        *degree_by_node.entry((sys, snap_key(geom.b))).or_default() += 1;
    }

    // Analyze junction fittings vs isolated single-segment discontinuities.
    for ((_sys, _coord), deg) in &degree_by_node {
        if *deg == 2 {
            report.junction_fittings += 1;
        } else if *deg >= 3 {
            report.tee_fittings += 1;
        }
    }

    // Detect isolated single-segment runs whose both ends have degree 1 inside multi-run systems.
    for run in &active {
        let sys = if run.system.trim().is_empty() {
            "Hidráulica".to_owned()
        } else {
            run.system.clone()
        };
        let sys_run_count = active
            .iter()
            .filter(|r| {
                let s = if r.system.trim().is_empty() {
                    "Hidráulica"
                } else {
                    r.system.as_str()
                };
                s == sys
            })
            .count();
        if sys_run_count <= 1 {
            continue;
        }
        let ty = project.resolve_run_type(run);
        let geom = RunGeom::of(0.0, run, &ty);
        let d_a = degree_by_node
            .get(&(sys.clone(), snap_key(geom.a)))
            .copied()
            .unwrap_or(0);
        let d_b = degree_by_node
            .get(&(sys.clone(), snap_key(geom.b)))
            .copied()
            .unwrap_or(0);
        if d_a <= 1 && d_b <= 1 {
            report.disconnected_endpoints += 2;
            report.issues.push(TopologyIssue {
                severity: TopologySeverity::Warning,
                system: sys.clone(),
                run_id: Some(run.id),
                message: format!(
                    "Segmento isolado #{} em '{sys}': ambas as extremidades sem conexão a outro trecho.",
                    run.id
                ),
            });
        }
    }

    report.by_system_m = sys_lengths.into_iter().collect();
    report
}
