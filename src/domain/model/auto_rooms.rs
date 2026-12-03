use std::collections::HashSet;

use super::{Project, Room};
use crate::domain::geometry::{
    JOIN_TOLERANCE, Point, polygon_area, polygon_centroid, polygon_is_simple,
};

#[derive(Clone, Debug, PartialEq)]
pub struct DetectedRoom {
    pub corners: Vec<Point>,
    pub wall_ids: Vec<u64>,
    pub area: f64,
}

impl Project {
    /// Finds the bounded faces formed by connected wall endpoints. The
    /// half-edge walk returns each interior face once and ignores the outer
    /// unbounded face.
    pub fn detect_enclosed_rooms(&self) -> Vec<DetectedRoom> {
        let mut nodes: Vec<Point> = Vec::new();
        let mut node_for = |point: Point| {
            if let Some(index) = nodes
                .iter()
                .position(|candidate| candidate.near(point, JOIN_TOLERANCE))
            {
                index
            } else {
                nodes.push(point);
                nodes.len() - 1
            }
        };
        let mut edges = Vec::new();
        let bounding = self
            .walls
            .iter()
            .filter(|w| !w.shape.not_room_bounding)
            .map(|w| (w.start, w.end, w.id))
            .chain(self.room_separators.iter().map(|s| (s.start, s.end, s.id)));
        for (a, b, id) in bounding {
            let start = node_for(a);
            let end = node_for(b);
            if start != end {
                edges.push((start, end, id));
            }
        }
        drop(node_for);

        let mut adjacency: Vec<Vec<(usize, u64)>> = vec![Vec::new(); nodes.len()];
        for &(start, end, wall_id) in &edges {
            adjacency[start].push((end, wall_id));
            adjacency[end].push((start, wall_id));
        }
        for (index, neighbours) in adjacency.iter_mut().enumerate() {
            neighbours.sort_by(|(left, _), (right, _)| {
                let left = nodes[*left].minus(nodes[index]);
                let right = nodes[*right].minus(nodes[index]);
                left.y.atan2(left.x).total_cmp(&right.y.atan2(right.x))
            });
        }

        let mut visited = HashSet::new();
        let mut found = Vec::new();
        for &(start_node, end_node, start_wall) in &edges {
            for start in [
                (start_node, end_node, start_wall),
                (end_node, start_node, start_wall),
            ] {
                if visited.contains(&start) {
                    continue;
                }
                let mut current = start;
                let mut corners = Vec::new();
                let mut wall_ids = Vec::new();
                let mut local = HashSet::new();
                let mut closed = false;
                for _ in 0..edges.len().saturating_mul(2).max(1) {
                    if !local.insert(current) {
                        break;
                    }
                    visited.insert(current);
                    corners.push(nodes[current.0]);
                    wall_ids.push(current.2);
                    let neighbours = &adjacency[current.1];
                    let Some(reverse) = neighbours
                        .iter()
                        .position(|&(node, wall)| node == current.0 && wall == current.2)
                    else {
                        break;
                    };
                    // Previous angular neighbour keeps the face on the right
                    // in screen coordinates (where Y grows down).
                    let next = neighbours[(reverse + neighbours.len() - 1) % neighbours.len()];
                    current = (current.1, next.0, next.1);
                    if current == start {
                        closed = true;
                        break;
                    }
                }
                if !closed || corners.len() < 3 || !polygon_is_simple(&corners) {
                    continue;
                }
                let signed_twice: f64 = (0..corners.len())
                    .map(|index| {
                        let next = (index + 1) % corners.len();
                        corners[index].cross(corners[next])
                    })
                    .sum();
                if signed_twice <= 0.02 {
                    continue;
                }
                let area = polygon_area(&corners);
                let mut unique_walls = wall_ids.clone();
                unique_walls.sort_unstable();
                unique_walls.dedup();
                let already_exists = self.rooms.iter().any(|room| {
                    let mut existing = room.wall_ids.clone();
                    existing.sort_unstable();
                    existing.dedup();
                    existing == unique_walls
                        || self.room_polygon(room).is_some_and(|polygon| {
                            (polygon_area(&polygon) - area).abs() < 0.01
                                && polygon_centroid(&polygon).near(polygon_centroid(&corners), 0.01)
                        })
                });
                if !already_exists {
                    found.push(DetectedRoom {
                        corners,
                        wall_ids,
                        area,
                    });
                }
            }
        }
        found.sort_by(|left, right| {
            polygon_centroid(&left.corners)
                .y
                .total_cmp(&polygon_centroid(&right.corners).y)
                .then(
                    polygon_centroid(&left.corners)
                        .x
                        .total_cmp(&polygon_centroid(&right.corners).x),
                )
        });
        found
    }

    /// Creates named room entities for every newly detected bounded face.
    pub fn create_rooms_from_enclosed_walls(&mut self) -> usize {
        let detected = self.detect_enclosed_rooms();
        let first_number = self.rooms.len() + 1;
        for (index, detected) in detected.iter().enumerate() {
            let id = self.id();
            self.rooms.push(Room {
                id,
                name: format!("Ambiente {}", first_number + index),
                legacy_kind: None,
                wall_ids: detected.wall_ids.clone(),
                hatch: None,
                fill: None,
                finishes: None,
                frozen_outline: None,
            });
        }
        detected.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_two_faces_that_share_a_wall_without_creating_duplicates() {
        let mut project = Project::default();
        for (start, end) in [
            (Point::new(0.0, 0.0), Point::new(8.0, 0.0)),
            (Point::new(8.0, 0.0), Point::new(8.0, 3.0)),
            (Point::new(8.0, 3.0), Point::new(0.0, 3.0)),
            (Point::new(0.0, 3.0), Point::new(0.0, 0.0)),
            (Point::new(4.0, 0.0), Point::new(4.0, 3.0)),
        ] {
            project.add_wall(start, end).unwrap();
        }
        // Split the long top and bottom walls at the partition endpoints.
        let top = project.walls[0].id;
        let bottom = project.walls[2].id;
        project.split_wall_at(top, Point::new(4.0, 0.0)).unwrap();
        project.split_wall_at(bottom, Point::new(4.0, 3.0)).unwrap();

        let detected = project.detect_enclosed_rooms();
        assert_eq!(detected.len(), 2);
        assert!(detected.iter().all(|room| (room.area - 12.0).abs() < 1e-6));
        assert_eq!(project.create_rooms_from_enclosed_walls(), 2);
        assert_eq!(project.create_rooms_from_enclosed_walls(), 0);
        assert_eq!(project.rooms.len(), 2);
    }

    #[test]
    fn add_wall_connected_auto_splits_t_and_x_junctions_for_room_detection() {
        let mut project = Project::default();
        for (start, end) in [
            (Point::new(0.0, 0.0), Point::new(8.0, 0.0)),
            (Point::new(8.0, 0.0), Point::new(8.0, 6.0)),
            (Point::new(8.0, 6.0), Point::new(0.0, 6.0)),
            (Point::new(0.0, 6.0), Point::new(0.0, 0.0)),
        ] {
            assert!(project.add_wall_connected(start, end).is_some());
        }
        // Vertical partition (T-junctions at top & bottom) splits into 2 rooms automatically.
        assert!(
            project
                .add_wall_connected(Point::new(4.0, 0.0), Point::new(4.0, 6.0))
                .is_some()
        );
        assert_eq!(project.detect_enclosed_rooms().len(), 2);

        // Horizontal partition (T-junctions at sides + X-crossing at center) splits into 4 rooms!
        assert!(
            project
                .add_wall_connected(Point::new(0.0, 3.0), Point::new(8.0, 3.0))
                .is_some()
        );
        let rooms = project.detect_enclosed_rooms();
        assert_eq!(rooms.len(), 4);
        assert!(rooms.iter().all(|room| (room.area - 12.0).abs() < 1e-6));
    }

    #[test]
    fn add_wall_connected_never_doubles_a_collinear_wall() {
        let mut project = Project::default();
        let first = project
            .add_wall_connected(Point::new(2.0, 0.0), Point::new(5.0, 0.0))
            .unwrap();
        // Drawn again on top of it: nothing to add.
        assert!(project.segment_already_walled(Point::new(2.5, 0.0), Point::new(4.5, 0.0)));
        assert!(
            project
                .add_wall_connected(Point::new(2.5, 0.0), Point::new(4.5, 0.0))
                .is_none()
        );
        assert_eq!(project.walls.len(), 1);

        // A longer wall over it builds only the stretches on either side.
        let id = project
            .add_wall_connected(Point::new(0.0, 0.0), Point::new(8.0, 0.0))
            .unwrap();
        assert_ne!(id, first);
        assert!(!project.segment_already_walled(Point::new(0.0, 0.0), Point::new(9.0, 0.0)));
        assert!(project.segment_already_walled(Point::new(0.0, 0.0), Point::new(8.0, 0.0)));
        let total: f64 = project.walls.iter().map(|w| w.length()).sum();
        assert!((total - 8.0).abs() < 1e-6, "walls add up to {total} m");
        assert_eq!(project.walls.len(), 3);
    }

    #[test]
    fn resize_wall_length_preserves_opening_physical_offset_and_checks_shrink() {
        let mut project = Project::default();
        let wall_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .expect("wall should be added");
        // Place a 0.80 m door centered at 1.00 m from start (t = 0.25, left jamb at 0.60 m).
        let op_id = project
            .add_opening_sized(
                wall_id,
                crate::domain::model::OpeningKind::Door,
                0.25,
                Some(0.80),
            )
            .expect("door should be added");
        assert!(project.resize_wall_length(wall_id, 5.0).is_ok());
        if let Some(op) = project.openings.iter().find(|o| o.id == op_id) {
            // Center must remain at 1.00 m from start -> t = 0.20 on a 5.0 m wall.
            assert!((op.t * 5.0 - 1.0).abs() < 1e-4);
        }
        // Shrinking the wall below the 0.80 m door width must fail and roll back cleanly.
        assert!(project.resize_wall_length(wall_id, 0.60).is_err());
        if let Some(w) = project.walls.iter().find(|w| w.id == wall_id) {
            assert!((w.length() - 5.0).abs() < 1e-4);
        }
    }
}
