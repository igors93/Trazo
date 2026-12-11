//! The 3D frame of a project: each floor's own columns and beams at its own
//! height (review 7.2, 7.4), stacked where they line up, as the pre-sizing
//! stacks them.

use std::collections::HashMap;

use crate::domain::{
    fixtures::Fixture,
    geometry::{Point, nearest_point_on_segment},
    structure::{Beam, BeamSupport, StoreyStructure},
};

use super::{Member3D, Node3D, beam_section, beam_suggestions, column_section};

/// How far a column may stand from the column under it, or from the axis
/// of the beam under it, and still bear on it: the pre-sizing's limits.
const ON_COLUMN_M: f64 = 0.15;
const ON_BEAM_M: f64 = 0.20;

/// What a member of the frame is, for its loads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part {
    /// A column weighing `weight_kn_m`.
    Column { weight_kn_m: f64 },
    /// A length of beam `beam` of storey `storey`.
    Beam { storey: usize, beam: u64 },
}

/// The frame built from a project's floors.
pub(super) struct ProjectFrame {
    pub nodes: Vec<Node3D>,
    pub members: Vec<Member3D>,
    pub parts: Vec<Part>,
    /// The top nodes of each storey's columns that stayed in the frame.
    pub storey_tops: Vec<Vec<usize>>,
    pub notes: Vec<String>,
}

/// Builds the frame in steps: columns, beam ends, then any node a load
/// needs on a beam ([`FrameBuilder::station`]), then the beams cut at every
/// node along them.
pub(super) struct FrameBuilder<'a> {
    storeys: &'a [StoreyStructure],
    nodes: Vec<Node3D>,
    members: Vec<Member3D>,
    parts: Vec<Part>,
    /// Top node of each column, by storey and column id.
    column_tops: HashMap<(usize, u64), usize>,
    /// Each storey's valid beams and their ends.
    beams: Vec<Vec<(Beam, Point, Point)>>,
    /// The nodes at both ends of each beam, by storey and beam id.
    ends: HashMap<(usize, u64), (usize, usize)>,
    /// Nodes inside each beam, `(t, node)`, by storey and beam id.
    stations: HashMap<(usize, u64), Vec<(f64, usize)>>,
    notes: Vec<String>,
}

/// A beam parameter rounded, to find a node already made there.
fn station_key(t: f64) -> i64 {
    (t * 1e6).round() as i64
}

impl<'a> FrameBuilder<'a> {
    pub fn new(storeys: &'a [StoreyStructure]) -> Self {
        let beams = storeys
            .iter()
            .map(|storey| {
                storey
                    .plan
                    .valid_beams()
                    .filter_map(|beam| {
                        let (a, b) = storey.plan.beam_endpoints(beam)?;
                        Some((*beam, a, b))
                    })
                    .collect()
            })
            .collect();
        Self {
            storeys,
            nodes: Vec::new(),
            members: Vec::new(),
            parts: Vec::new(),
            column_tops: HashMap::new(),
            beams,
            ends: HashMap::new(),
            stations: HashMap::new(),
            notes: Vec::new(),
        }
    }

    fn node(&mut self, at: Point, z: f64, fixed: [bool; 6]) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node3D {
            id,
            x: at.x,
            y: at.y,
            z,
            fixed,
            load: [0.0; 6],
        });
        id
    }

    fn beam(&self, storey: usize, id: u64) -> Option<(Beam, Point, Point)> {
        self.beams
            .get(storey)?
            .iter()
            .find(|(beam, _, _)| beam.id == id)
            .copied()
    }

    /// The columns of every storey, each from what it stands on to the top
    /// of its storey: the ground (with `base` fixity) for the lowest one,
    /// otherwise the column or beam under it.
    pub fn columns(&mut self, base: [bool; 6]) {
        let storeys = self.storeys;
        for (index, storey) in storeys.iter().enumerate() {
            let columns: Vec<&Fixture> = storey.plan.structural_columns().collect();
            let labels = storey.plan.structure_labels();
            for column in &columns {
                let top = self.node(column.center, storey.top_z, [false; 6]);
                self.column_tops.insert((index, column.id), top);
            }
            let mut loose = Vec::new();
            for column in &columns {
                let label = labels
                    .get(&column.id)
                    .cloned()
                    .unwrap_or_else(|| format!("#{}", column.id));
                let bottom = if index == 0 {
                    Some(self.node(column.center, storey.base_z, base))
                } else {
                    self.support_below(index - 1, column.center)
                };
                let bottom = bottom.unwrap_or_else(|| {
                    loose.push(label.clone());
                    self.node(column.center, storey.base_z, [false; 6])
                });
                let section = column_section(&storey.plan, column);
                let top = self.column_tops[&(index, column.id)];
                self.members.push(section.member(
                    self.members.len() + 1,
                    format!("{label} · {}", storey.name),
                    bottom,
                    top,
                    0.0,
                ));
                self.parts.push(Part::Column {
                    weight_kn_m: section.weight_kn_m,
                });
            }
            if !loose.is_empty() {
                self.notes.push(format!(
                    "{}: {} sem pilar nem viga embaixo; no pórtico 3D só as vigas os sustentam.",
                    storey.name,
                    loose.join(", ")
                ));
            }
            if storey.plan.structural_columns().nth(1).is_some() && self.beams[index].is_empty() {
                let named: Vec<(String, Point)> = columns
                    .iter()
                    .map(|column| {
                        let label = labels
                            .get(&column.id)
                            .cloned()
                            .unwrap_or_else(|| format!("#{}", column.id));
                        (label, column.center)
                    })
                    .collect();
                self.notes.extend(beam_suggestions(&storey.name, &named));
            }
        }
    }

    /// The top node of column `id` of `storey`.
    pub fn column_top(&self, storey: usize, id: u64) -> Option<usize> {
        self.column_tops.get(&(storey, id)).copied()
    }

    /// The node a column at `center` stands on in storey `below`: the top
    /// of a column under it, or a point of a beam under it.
    fn support_below(&mut self, below: usize, center: Point) -> Option<usize> {
        let storeys = self.storeys;
        let storey = &storeys[below];
        let column = storey
            .plan
            .structural_columns()
            .filter(|c| c.contains(center) || c.center.distance(center) <= ON_COLUMN_M)
            .min_by(|a, b| {
                a.center
                    .distance(center)
                    .total_cmp(&b.center.distance(center))
            });
        if let Some(column) = column {
            return self.column_tops.get(&(below, column.id)).copied();
        }
        let (_, beam, t) = self.beams[below]
            .iter()
            .filter_map(|(beam, a, b)| {
                let (nearest, t) = nearest_point_on_segment(center, *a, *b);
                let distance = nearest.distance(center);
                (distance <= ON_BEAM_M).then_some((distance, beam.id, t))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        self.station(below, beam, t)
    }

    /// The node where a support holds a beam of `storey`.
    fn support_node(&mut self, storey: usize, support: BeamSupport) -> Option<usize> {
        match support {
            BeamSupport::Column { id } => self.column_tops.get(&(storey, id)).copied(),
            BeamSupport::Beam { beam_id, t } => self.station(storey, beam_id, t),
        }
    }

    /// The node at parameter `t` along beam `beam` of `storey`, made when
    /// needed; its ends are the nodes of its supports.
    pub fn station(&mut self, storey: usize, beam: u64, t: f64) -> Option<usize> {
        let (found, a, b) = self.beam(storey, beam)?;
        if t <= 1e-6 {
            return self.support_node(storey, found.start_support());
        }
        if t >= 1.0 - 1e-6 {
            return self.support_node(storey, found.end_support());
        }
        let key = station_key(t);
        if let Some(&(_, node)) = self
            .stations
            .get(&(storey, beam))
            .and_then(|list| list.iter().find(|(at, _)| station_key(*at) == key))
        {
            return Some(node);
        }
        let node = self.node(a.lerp(b, t), self.storeys[storey].top_z, [false; 6]);
        self.stations
            .entry((storey, beam))
            .or_default()
            .push((t, node));
        Some(node)
    }

    /// The end nodes of every beam; a beam resting on another adds a node
    /// to it.
    pub fn beam_ends(&mut self) {
        for storey in 0..self.storeys.len() {
            let beams = self.beams[storey].clone();
            for (beam, _, _) in beams {
                let start = self.support_node(storey, beam.start_support());
                let end = self.support_node(storey, beam.end_support());
                if let (Some(start), Some(end)) = (start, end) {
                    self.ends.insert((storey, beam.id), (start, end));
                }
            }
        }
    }

    /// Every beam cut into lengths between the nodes along it.
    pub fn beam_segments(&mut self) {
        let storeys = self.storeys;
        for (index, storey) in storeys.iter().enumerate() {
            let labels = storey.plan.structure_labels();
            for (beam, _, _) in self.beams[index].clone() {
                let Some(&(start, end)) = self.ends.get(&(index, beam.id)) else {
                    continue;
                };
                let mut inside = self
                    .stations
                    .get(&(index, beam.id))
                    .cloned()
                    .unwrap_or_default();
                inside.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut chain = vec![start];
                chain.extend(inside.iter().map(|(_, node)| *node));
                chain.push(end);
                chain.dedup();
                let pieces = chain.len() - 1;
                let label = labels
                    .get(&beam.id)
                    .cloned()
                    .unwrap_or_else(|| format!("V#{}", beam.id));
                let section = beam_section(&storey.plan, &beam);
                for (piece, pair) in chain.windows(2).enumerate() {
                    let name = if pieces > 1 {
                        format!("{label} ({}/{pieces}) · {}", piece + 1, storey.name)
                    } else {
                        format!("{label} · {}", storey.name)
                    };
                    self.members.push(section.member(
                        self.members.len() + 1,
                        name,
                        pair[0],
                        pair[1],
                        0.0,
                    ));
                    self.parts.push(Part::Beam {
                        storey: index,
                        beam: beam.id,
                    });
                }
            }
        }
    }

    /// The frame, without the parts that nothing holds up: a group of
    /// members with no support would make the analysis singular, so it is
    /// left out with a note, and a node with no member is held still.
    pub fn finish(mut self) -> ProjectFrame {
        // Groups of nodes joined by members.
        let mut group: Vec<usize> = (0..self.nodes.len()).collect();
        fn root(group: &mut [usize], mut node: usize) -> usize {
            while group[node] != node {
                group[node] = group[group[node]];
                node = group[node];
            }
            node
        }
        for member in &self.members {
            let (a, b) = (
                root(&mut group, member.start_node),
                root(&mut group, member.end_node),
            );
            group[a] = b;
        }
        let mut supported = vec![false; self.nodes.len()];
        for node in &self.nodes {
            if node.fixed.iter().any(|&fixed| fixed) {
                let r = root(&mut group, node.id);
                supported[r] = true;
            }
        }
        let mut dropped = Vec::new();
        let mut kept_members = Vec::new();
        let mut kept_parts = Vec::new();
        for (member, part) in self.members.into_iter().zip(self.parts) {
            if supported[root(&mut group, member.start_node)] {
                kept_members.push(member);
                kept_parts.push(part);
            } else {
                dropped.push(member.label);
            }
        }
        if !dropped.is_empty() {
            self.notes.push(format!(
                "Fora do pórtico 3D, por não terem apoio: {}.",
                dropped.join(", ")
            ));
        }
        for (index, member) in kept_members.iter_mut().enumerate() {
            member.id = index + 1;
        }
        let mut used = vec![false; self.nodes.len()];
        for member in &kept_members {
            used[member.start_node] = true;
            used[member.end_node] = true;
        }
        for node in &mut self.nodes {
            if !used[node.id] {
                node.fixed = [true; 6];
            }
        }
        let storey_tops = (0..self.storeys.len())
            .map(|storey| {
                let mut tops: Vec<usize> = self
                    .column_tops
                    .iter()
                    .filter(|((at, _), node)| *at == storey && used[**node])
                    .map(|(_, node)| *node)
                    .collect();
                tops.sort_unstable();
                tops
            })
            .collect();
        ProjectFrame {
            nodes: self.nodes,
            members: kept_members,
            parts: kept_parts,
            storey_tops,
            notes: self.notes,
        }
    }
}
