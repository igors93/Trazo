//! Three-dimensional circuits (T-40): the path each circuit's cable takes
//! from its board to every device it feeds, in 3D.
//!
//! The plan already knows the conduits as a tree from the board
//! ([`ConduitTree`]); a route walks that tree from the device back to its
//! serving board and lifts each conduit to where it runs: a ceiling conduit
//! climbs from the device to the slab, crosses at the slab's height and
//! drops to the next device; a floor conduit does the same just above the
//! floor. Devices on the ceiling sit at the slab. A device with no conduit
//! path runs square to the axes at the slab, like the cable length of the
//! load schedule. The routes give the cable's true 3D length, the circuits
//! a power tray carries ([`super::trays`]) and the 3D view of the circuits.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::domain::conduits::{ConduitRun, ConduitTree};
use crate::domain::fixtures::{Fixture, FixtureKind};
use crate::domain::geometry::Point;
use crate::domain::model::Project;

use super::DeviceRole;

/// Height of a conduit run in the floor, m.
const FLOOR_RUN_Z_M: f64 = 0.05;
/// A ceiling conduit runs this far under the top of the walls, m.
const CEILING_RUN_BELOW_M: f64 = 0.05;

/// The cable of one circuit from its board to one device.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CircuitRoute {
    pub circuit: u32,
    pub board_id: u64,
    pub device_id: u64,
    /// The path, board first, in metres (Z over the storey's floor).
    pub points: Vec<[f64; 3]>,
    pub length_m: f64,
    /// Whether the route follows conduits all the way (else square to the axes).
    pub along_conduits: bool,
}

/// One circuit's routes and the length of its longest one.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CircuitPath {
    pub circuit: u32,
    pub board_id: u64,
    pub routes: Vec<CircuitRoute>,
    pub longest_m: f64,
}

fn length(points: &[[f64; 3]]) -> f64 {
    points
        .windows(2)
        .map(|w| {
            ((w[1][0] - w[0][0]).powi(2)
                + (w[1][1] - w[0][1]).powi(2)
                + (w[1][2] - w[0][2]).powi(2))
            .sqrt()
        })
        .sum()
}

fn push(points: &mut Vec<[f64; 3]>, p: [f64; 3]) {
    if points.last().is_none_or(|q| {
        (q[0] - p[0]).abs() > 1e-6 || (q[1] - p[1]).abs() > 1e-6 || (q[2] - p[2]).abs() > 1e-6
    }) {
        points.push(p);
    }
}

impl Project {
    /// Height of a device's connection over the floor, m: ceiling points at
    /// the slab, everything on a wall at its mounting height.
    pub fn device_height_m(&self, fixture: &Fixture) -> f64 {
        if fixture.kind.mounts_on_wall() {
            fixture
                .electrical
                .map_or_else(
                    || {
                        fixture
                            .kind
                            .default_electrical()
                            .map_or(0.3, |d| d.height_m)
                    },
                    |d| d.height_m,
                )
                .clamp(0.0, self.wall_height.max(0.5))
        } else {
            self.ceiling_run_z_m()
        }
    }

    /// Height of the ceiling conduits, m.
    pub fn ceiling_run_z_m(&self) -> f64 {
        (self.wall_height - CEILING_RUN_BELOW_M).max(2.0)
    }

    fn run_z(&self, run: ConduitRun) -> f64 {
        match run {
            ConduitRun::Ceiling => self.ceiling_run_z_m(),
            ConduitRun::Floor => FLOOR_RUN_Z_M,
        }
    }

    /// The route of `device`'s cable from its serving board, or `None`
    /// without a board.
    pub fn device_route(&self, tree: &ConduitTree, device: &Fixture) -> Option<CircuitRoute> {
        let circuit = device.electrical.and_then(|d| d.circuit)?;
        let board_id = self.serving_board(tree, device)?;
        let board = self.device(board_id)?;
        let mut points = Vec::new();
        let mut along = false;
        // The chain from the device back to its board.
        let mut chain: Vec<(u64, Option<u64>)> = vec![(device.id, None)];
        let mut at = device.id;
        let mut guard = 0;
        while at != board_id {
            let Some(&(parent, conduit)) = tree.parent.get(&at) else {
                break;
            };
            if let Some(last) = chain.last_mut() {
                last.1 = Some(conduit);
            }
            chain.push((parent, None));
            at = parent;
            guard += 1;
            if guard > 10_000 {
                break;
            }
        }
        if at == board_id && chain.len() > 1 {
            along = true;
            chain.reverse();
            // chain[k] is (node, conduit to chain[k-1]) after the reverse,
            // shifted: the conduit stored on a node leads to its parent.
            for k in 0..chain.len() - 1 {
                let (from_id, _) = chain[k];
                let (to_id, conduit) = chain[k + 1];
                let (Some(from), Some(to)) = (self.device(from_id), self.device(to_id)) else {
                    continue;
                };
                let run = conduit
                    .and_then(|id| self.conduits.iter().find(|c| c.id == id))
                    .map_or(ConduitRun::Ceiling, |c| c.run);
                let z = self.run_z(run);
                let (zf, zt) = (self.device_height_m(from), self.device_height_m(to));
                push(&mut points, [from.center.x, from.center.y, zf]);
                push(&mut points, [from.center.x, from.center.y, z]);
                push(&mut points, [to.center.x, to.center.y, z]);
                push(&mut points, [to.center.x, to.center.y, zt]);
            }
        } else {
            // Square to the axes at the slab, as the load schedule measures it.
            let z = self.ceiling_run_z_m();
            let (b, d) = (board.center, device.center);
            push(&mut points, [b.x, b.y, self.device_height_m(board)]);
            push(&mut points, [b.x, b.y, z]);
            push(&mut points, [d.x, b.y, z]);
            push(&mut points, [d.x, d.y, z]);
            push(&mut points, [d.x, d.y, self.device_height_m(device)]);
        }
        let length_m = length(&points);
        Some(CircuitRoute {
            circuit,
            board_id,
            device_id: device.id,
            points,
            length_m,
            along_conduits: along,
        })
    }

    /// The 3D routes of every circuit, by circuit number.
    pub fn circuit_paths_3d(&self) -> Vec<CircuitPath> {
        let tree = self.conduit_tree();
        let mut by: BTreeMap<u32, CircuitPath> = BTreeMap::new();
        for device in self.electrical_devices() {
            if !matches!(
                device.kind.role(),
                Some(DeviceRole::Lighting | DeviceRole::GeneralOutlet | DeviceRole::SpecificOutlet)
            ) || device.kind == FixtureKind::Panel
            {
                continue;
            }
            let Some(route) = self.device_route(&tree, device) else {
                continue;
            };
            let entry = by.entry(route.circuit).or_insert_with(|| CircuitPath {
                circuit: route.circuit,
                board_id: route.board_id,
                routes: Vec::new(),
                longest_m: 0.0,
            });
            entry.longest_m = entry.longest_m.max(route.length_m);
            entry.routes.push(route);
        }
        by.into_values().collect()
    }
}

/// The plan polyline of a route at the slab (its horizontal legs), for
/// matching against trays.
pub fn horizontal_legs(route: &CircuitRoute) -> Vec<(Point, Point, f64)> {
    route
        .points
        .windows(2)
        .filter(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]) > 1e-6)
        .map(|w| {
            (
                Point::new(w[0][0], w[0][1]),
                Point::new(w[1][0], w[1][1]),
                (w[0][2] + w[1][2]) / 2.0,
            )
        })
        .collect()
}
