//! The loads of a project's 3D frame (review 7.1): the pre-sizing's own
//! load cases — `G1`, `G2` and `Q` of every floor's beams, roofs and
//! columns, and the NBR 6123 wind of every storey — combined as NBR 8681
//! combines them.

use std::collections::HashMap;

use crate::domain::{
    loads::{
        nbr6123::{BuildingWindReport, WindDirection},
        nbr8681::{CombinationCategory, build_nbr8681_combinations},
    },
    structure::{OccupancyClass, SpanResult, StoreyStructure},
};

use super::{
    Combination, LoadCase,
    project::{FrameBuilder, Part, ProjectFrame},
};

/// The load cases, in the order they are solved.
const G1: usize = 0;
const G2: usize = 1;
const Q: usize = 2;
const WX: usize = 3;
const WY: usize = 4;
const CASES: usize = 5;

/// How far a roof reaction may fall from a column and still bear on it, as
/// the pre-sizing takes it.
const ROOF_ON_COLUMN_M: f64 = 0.35;

/// Loads put on nodes while the frame is built, by case.
#[derive(Default)]
pub(super) struct NodalLoads(HashMap<usize, [[f64; 6]; CASES]>);

impl NodalLoads {
    fn add(&mut self, node: usize, case: usize, dof: usize, value: f64) {
        self.0.entry(node).or_insert([[0.0; 6]; CASES])[case][dof] += value;
    }

    /// A downward load split into its permanent part (`G2`) and the rest
    /// (`Q`), as the plane frames split it.
    fn add_downward(&mut self, node: usize, load_kn: f64, permanent_kn: f64) {
        let permanent = permanent_kn.clamp(0.0, load_kn.max(0.0));
        self.add(node, G2, 2, -permanent);
        self.add(node, Q, 2, -(load_kn - permanent));
    }
}

fn spans(storey: &StoreyStructure) -> HashMap<u64, &SpanResult> {
    storey
        .report
        .beams
        .iter()
        .flat_map(|line| &line.spans)
        .map(|span| (span.beam, span))
        .collect()
}

/// The concentrated loads on every floor's beams and the roof reactions on
/// its columns, put on nodes. Call it after the beam ends and before the
/// beams are cut, so the beams get a node under each load.
pub(super) fn point_loads(
    builder: &mut FrameBuilder,
    storeys: &[StoreyStructure],
    loads: &mut NodalLoads,
) {
    for (index, storey) in storeys.iter().enumerate() {
        let spans = spans(storey);
        for line in storey.plan.beam_lines() {
            for (i, &id) in line.spans.iter().enumerate() {
                let Some(span) = spans.get(&id) else {
                    continue;
                };
                let Some(beam) = storey.plan.structure.beams.iter().find(|b| b.id == id) else {
                    continue;
                };
                let Some((a, b)) = storey.plan.beam_endpoints(beam) else {
                    continue;
                };
                // Positions run from the span's left support, which may be
                // the beam's end.
                let reversed = line.supports.get(i) != Some(&beam.start_support());
                let length = a.distance(b).max(0.1);
                for point in &span.point_loads {
                    let along = (point.position_m / length).clamp(0.0, 1.0);
                    let t = if reversed { 1.0 - along } else { along };
                    if let Some(node) = builder.station(index, id, t) {
                        loads.add_downward(
                            node,
                            point.load_kn,
                            point.load_kn * point.quasi_factor.clamp(0.0, 1.0),
                        );
                    }
                }
            }
        }
        for roof in &storey.report.roofs {
            for reaction in &roof.reactions {
                let column = storey
                    .plan
                    .structural_columns()
                    .filter(|c| {
                        c.contains(reaction.point)
                            || c.center.distance(reaction.point) <= ROOF_ON_COLUMN_M
                    })
                    .min_by(|a, b| {
                        a.center
                            .distance(reaction.point)
                            .total_cmp(&b.center.distance(reaction.point))
                    });
                if let Some(node) = column.and_then(|c| builder.column_top(index, c.id)) {
                    loads.add_downward(node, reaction.load_kn, reaction.dead_kn);
                }
            }
        }
    }
}

/// The load cases of the finished frame: each member's own load, the
/// loads put on nodes, and every storey's wind shared among the tops of
/// its columns.
pub(super) fn cases(
    frame: &ProjectFrame,
    storeys: &[StoreyStructure],
    nodal: NodalLoads,
    wind: &BuildingWindReport,
    notes: &mut Vec<String>,
) -> Vec<LoadCase> {
    let mut cases: Vec<LoadCase> = (0..CASES)
        .map(|_| LoadCase {
            nodal: vec![[0.0; 6]; frame.nodes.len()],
            gravity: vec![0.0; frame.members.len()],
        })
        .collect();
    let spans: Vec<HashMap<u64, &SpanResult>> = storeys.iter().map(spans).collect();
    let mut unloaded = Vec::new();
    for (mi, part) in frame.parts.iter().enumerate() {
        match *part {
            Part::Column { weight_kn_m } => cases[G1].gravity[mi] = weight_kn_m,
            Part::Beam { storey, beam } => match spans.get(storey).and_then(|s| s.get(&beam)) {
                Some(span) => {
                    cases[G1].gravity[mi] = span.g1_dead_kn_m.max(0.0);
                    cases[G2].gravity[mi] = span.g2_dead_kn_m.max(0.0);
                    cases[Q].gravity[mi] = span.live_kn_m.max(0.0);
                }
                None => unloaded.push(frame.members[mi].label.clone()),
            },
        }
    }
    if !unloaded.is_empty() {
        notes.push(format!(
            "Sem cargas do pré-dimensionamento, entram no pórtico 3D só com a rigidez: {}.",
            unloaded.join(", ")
        ));
    }
    for (node, by_case) in nodal.0 {
        if frame
            .nodes
            .get(node)
            .is_some_and(|n| !n.fixed.iter().all(|&f| f))
        {
            for (case, load) in cases.iter_mut().zip(by_case) {
                for (total, value) in case.nodal[node].iter_mut().zip(load) {
                    *total += value;
                }
            }
        }
    }
    if wind.directions.is_empty() {
        notes.push(
            "Sem o vento da NBR 6123 calculado, o pórtico 3D leva só as cargas verticais."
                .to_owned(),
        );
    }
    let mut windless = Vec::new();
    for direction in &wind.directions {
        let (case, dof) = match direction.direction {
            WindDirection::PosX => (WX, 0),
            WindDirection::PosY => (WY, 1),
            _ => continue,
        };
        for (index, storey) in direction.storeys.iter().enumerate() {
            match frame.storey_tops.get(index).filter(|tops| !tops.is_empty()) {
                Some(tops) => {
                    let share = storey.force_kn / tops.len() as f64;
                    for &top in tops {
                        cases[case].nodal[top][dof] += share;
                    }
                }
                None if storey.force_kn > 1e-9 => windless.push(storey.label.clone()),
                None => {}
            }
        }
    }
    windless.sort();
    windless.dedup();
    if !windless.is_empty() {
        notes.push(format!(
            "Vento sem pilares no pórtico 3D para recebê-lo: {}.",
            windless.join(", ")
        ));
    }
    cases
}

/// The NBR 8681 combinations the frame is checked under: the ultimate ones
/// for its forces and the frequent ones for its displacements, as the
/// plane frames take drift; wind along X and along Y in turn.
pub(super) fn combinations(occupancy: OccupancyClass) -> Vec<Combination> {
    let mut list = Vec::new();
    for factors in build_nbr8681_combinations(occupancy) {
        let ultimate = factors.category == CombinationCategory::EluNormal;
        let service = factors.category == CombinationCategory::ElsFrequent;
        if !ultimate && !service {
            continue;
        }
        let gravity = [
            factors.gamma_g1,
            factors.gamma_g2,
            factors.gamma_q,
            0.0,
            0.0,
        ];
        if factors.gamma_w.abs() < 1e-12 {
            list.push(Combination {
                name: factors.code.to_owned(),
                factors: gravity.to_vec(),
                ultimate,
                service,
            });
            continue;
        }
        for (axis, case) in [("X", WX), ("Y", WY)] {
            let mut with_wind = gravity;
            with_wind[case] = factors.gamma_w;
            list.push(Combination {
                name: format!("{} (vento {axis})", factors.code),
                factors: with_wind.to_vec(),
                ultimate,
                service,
            });
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::super::{analyze_project_frame_3d, project::FrameBuilder};
    use super::*;
    use crate::domain::samples::SampleProject;

    #[test]
    fn the_frame_carries_the_projects_own_loads() {
        let mut project = SampleProject::CasaTerrea.build();
        project.generate_structure();
        let storeys = project.storey_structures();
        let mut builder = FrameBuilder::new(&storeys);
        builder.columns([true; 6]);
        builder.beam_ends();
        let mut nodal = NodalLoads::default();
        point_loads(&mut builder, &storeys, &mut nodal);
        builder.beam_segments();
        let frame = builder.finish();
        let report = project.cached_structure_report();
        let mut notes = Vec::new();
        let cases = cases(
            &frame,
            &storeys,
            nodal,
            &report.loads.building_wind,
            &mut notes,
        );

        // Every length of beam carries its own span's G1, G2 and Q, not the
        // 12 kN/m every beam used to get.
        let spans = spans(&storeys[0]);
        let mut loaded = 0;
        for (mi, part) in frame.parts.iter().enumerate() {
            if let Part::Beam { beam, .. } = part
                && let Some(span) = spans.get(beam)
            {
                assert_eq!(cases[G1].gravity[mi], span.g1_dead_kn_m.max(0.0));
                assert_eq!(cases[G2].gravity[mi], span.g2_dead_kn_m.max(0.0));
                assert_eq!(cases[Q].gravity[mi], span.live_kn_m.max(0.0));
                loaded += 1;
            }
        }
        assert!(loaded > 0);
        // The storey's NBR 6123 wind reaches the tops of its columns whole.
        let along_x: f64 = report
            .loads
            .building_wind
            .directions
            .iter()
            .find(|d| d.direction == WindDirection::PosX)
            .map(|d| d.storeys.iter().map(|s| s.force_kn).sum())
            .expect("the sample house has wind");
        let applied: f64 = cases[WX].nodal.iter().map(|load| load[0]).sum();
        assert!(
            along_x > 0.0 && (applied - along_x).abs() < 1e-9,
            "{applied} vs {along_x}"
        );

        // A heavier live load is felt: the fixed loads ignored it.
        let light = analyze_project_frame_3d(&project).unwrap();
        project.structure.settings.live_kn_m2 *= 3.0;
        let heavy = analyze_project_frame_3d(&project).unwrap();
        assert!(
            heavy.max_axial_kn > light.max_axial_kn * 1.05,
            "{} vs {}",
            heavy.max_axial_kn,
            light.max_axial_kn
        );
        assert!(light.governing_combination.starts_with("ELU"));
    }
}
