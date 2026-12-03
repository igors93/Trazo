//! Architectural area calculations kept separate by their planning meaning.

use serde::{Deserialize, Serialize};

use super::{
    geometry::{Point, line_intersection, polygon_area, polygon_is_simple},
    model::{Project, Room},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AreaSummary {
    /// Net floor area measured to the finished inner faces of walls.
    pub usable: f64,
    /// Plan area occupied by wall layers.
    pub walls: f64,
    /// Net floor plus wall footprint for every floor currently in the model.
    pub constructed: f64,
    /// Horizontal building footprint. It equals constructed area in a one-floor project.
    pub projection: f64,
    /// Gross terrain polygon area.
    pub terrain: f64,
    /// Open-air areas drawn as rooms (pool, yard, garden, preserved strip),
    /// kept out of the usable, constructed and projection areas.
    #[serde(default)]
    pub uncovered: f64,
}

/// Whether a room with this name is open to the sky: a pool, a yard, a
/// garden or lawn, a deck or patio, a preserved strip. Such areas belong on
/// the plan but not in the built area or the site coverage. A name that says
/// it is covered (*pátio coberto*) stays built.
pub fn is_uncovered_area_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    if lower.contains("descobert") {
        return true;
    }
    if lower.contains("cobert") {
        return false;
    }
    [
        "piscina",
        "quintal",
        "jardim",
        "gramado",
        "horta",
        "solário",
        "solario",
        "deck",
        "pátio",
        "patio",
        "preservação",
        "preservacao",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

fn signed_twice_area(points: &[Point]) -> f64 {
    (0..points.len())
        .map(|index| {
            let a = points[index];
            let b = points[(index + 1) % points.len()];
            a.x * b.y - b.x * a.y
        })
        .sum()
}

impl Project {
    /// Polygon measured along the finished inner wall faces.
    pub fn room_usable_polygon(&self, room: &Room) -> Option<Vec<Point>> {
        let outline = self.room_polygon(room)?;
        if outline.len() < 3 {
            return None;
        }
        let direction = if signed_twice_area(&outline) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let mut shifted = Vec::with_capacity(outline.len());
        for index in 0..outline.len() {
            let a = outline[index];
            let b = outline[(index + 1) % outline.len()];
            let along = |s: Point, e: Point| {
                (s.near(a, 0.05) && e.near(b, 0.05)) || (s.near(b, 0.05) && e.near(a, 0.05))
            };
            let thickness = match self.walls.iter().find(|wall| along(wall.start, wall.end)) {
                Some(wall) => wall.thickness(),
                // A separation line (T-25) bounds the room with no thickness.
                None => self
                    .room_separators
                    .iter()
                    .find(|s| room.wall_ids.contains(&s.id) && along(s.start, s.end))
                    .map(|_| 0.0)?,
            };
            let delta = b.minus(a);
            let length = delta.length();
            if length <= 1e-9 {
                return None;
            }
            let half = thickness / 2.0;
            let normal = Point::new(
                -delta.y / length * direction * half,
                delta.x / length * direction * half,
            );
            shifted.push((a.translated(normal), b.translated(normal)));
        }

        let mut inner = Vec::with_capacity(shifted.len());
        for index in 0..shifted.len() {
            let previous = shifted[(index + shifted.len() - 1) % shifted.len()];
            let current = shifted[index];
            match line_intersection(previous.0, previous.1, current.0, current.1) {
                Some((corner, _, _)) => {
                    if !corner.is_finite() {
                        return None;
                    }
                    inner.push(corner);
                }
                None => {
                    // Parallel consecutive edges (e.g. a wall split at a T-junction).
                    let prev_dir = previous.1.minus(previous.0);
                    let curr_dir = current.1.minus(current.0);
                    if prev_dir.x * curr_dir.x + prev_dir.y * curr_dir.y <= 0.0 {
                        return None;
                    }
                    if !previous.1.near(current.0, 1e-4) {
                        // Different thicknesses along collinear walls: step perpendicular to the face.
                        inner.push(previous.1);
                        inner.push(current.0);
                    }
                }
            }
        }
        (polygon_is_simple(&inner) && polygon_area(&inner) > 0.01).then_some(inner)
    }

    pub fn room_usable_area(&self, room: &Room) -> Option<f64> {
        self.room_usable_polygon(room)
            .map(|polygon| polygon_area(&polygon))
            .or_else(|| self.room_area(room))
    }

    pub fn area_summary(&self) -> AreaSummary {
        // `fold` from +0.0: an empty `sum()` of floats is -0.0, which shows
        // as "-0,00 m²" in an empty project.
        let (mut usable, mut uncovered) = (0.0, 0.0);
        for room in &self.rooms {
            if let Some(area) = self.room_usable_area(room) {
                if is_uncovered_area_name(room.display_name()) {
                    uncovered += area;
                } else {
                    usable += area;
                }
            }
        }
        // Walls that only bound open-air areas (pool walls, the yard's fence)
        // are not part of the building; free-standing walls still are.
        let walls = self
            .walls
            .iter()
            .filter(|wall| {
                let mut bounding = self
                    .rooms
                    .iter()
                    .filter(|room| room.wall_ids.contains(&wall.id))
                    .peekable();
                bounding.peek().is_none()
                    || bounding.any(|room| !is_uncovered_area_name(room.display_name()))
            })
            .map(|wall| wall.length() * wall.thickness())
            .fold(0.0, |total, area| total + area);
        let constructed = usable + walls;
        AreaSummary {
            usable,
            walls,
            constructed,
            projection: constructed,
            terrain: self.terrain.as_ref().map_or(0.0, |terrain| terrain.area()),
            uncovered,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_net_wall_constructed_projection_and_terrain_areas() {
        let mut project = Project::default();
        project.set_terrain(Point::new(-2.0, -2.0), Point::new(12.0, 12.0));
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Quarto")
            .unwrap();

        let summary = project.area_summary();
        let thickness = project.masonry.thickness();
        assert!((summary.usable - (4.0 - thickness) * (3.0 - thickness)).abs() < 1e-6);
        assert!((summary.walls - 14.0 * thickness).abs() < 1e-6);
        assert!((summary.constructed - summary.usable - summary.walls).abs() < 1e-6);
        assert_eq!(summary.projection, summary.constructed);
        assert_eq!(summary.terrain, 196.0);
    }

    #[test]
    fn open_air_rooms_stay_out_of_built_area_and_site_coverage() {
        let mut project = Project::default();
        project.set_terrain(Point::new(-1.0, -1.0), Point::new(21.0, 11.0));
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Quarto")
            .unwrap();
        let house = project.area_summary();

        // A yard sharing the bedroom's wall and a free-standing pool.
        project
            .add_room(Point::new(4.0, 0.0), Point::new(10.0, 3.0), "Quintal")
            .unwrap();
        project
            .add_room(Point::new(12.0, 0.0), Point::new(15.0, 8.0), "Piscina")
            .unwrap();
        let summary = project.area_summary();
        assert!((summary.usable - house.usable).abs() < 1e-6);
        assert!(
            (summary.walls - house.walls).abs() < 1e-6,
            "the shared wall still counts once"
        );
        assert!((summary.constructed - house.constructed).abs() < 1e-6);
        assert_eq!(summary.projection, summary.constructed);
        assert!(summary.uncovered > 6.0 * 3.0 * 0.8 + 3.0 * 8.0 * 0.8);

        project
            .add_room(
                Point::new(16.0, 0.0),
                Point::new(19.0, 3.0),
                "Pátio coberto",
            )
            .unwrap();
        assert!(project.area_summary().constructed > summary.constructed + 8.0);
        assert!(is_uncovered_area_name("ÁREA DE PRESERVAÇÃO"));
        assert!(is_uncovered_area_name("Varanda descoberta"));
        assert!(!is_uncovered_area_name("Varanda"));
    }

    #[test]
    fn files_without_rooms_report_wall_and_terrain_areas_independently() {
        let mut project = Project::default();
        project.set_terrain(Point::new(0.0, 0.0), Point::new(10.0, 20.0));
        project
            .add_wall(Point::new(1.0, 1.0), Point::new(6.0, 1.0))
            .unwrap();
        let summary = project.area_summary();
        assert_eq!(summary.usable, 0.0);
        assert!(summary.constructed > 0.0);
        assert_eq!(summary.terrain, 200.0);
    }

    #[test]
    fn an_empty_project_has_positive_zero_areas() {
        let summary = Project::default().area_summary();
        for value in [
            summary.usable,
            summary.walls,
            summary.constructed,
            summary.projection,
        ] {
            assert!(value == 0.0 && value.is_sign_positive(), "{value}");
        }
    }

    #[test]
    fn room_with_split_collinear_wall_computes_usable_polygon_and_area() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(6.0, 4.0), "Sala")
            .unwrap();
        project
            .add_room(Point::new(0.0, 4.0), Point::new(3.0, 7.0), "Cozinha")
            .unwrap();
        let sala = project
            .rooms
            .iter()
            .find(|r| r.display_name() == "Sala")
            .unwrap()
            .clone();
        let poly = project.room_usable_polygon(&sala);
        assert!(
            poly.is_some(),
            "room with collinear split wall must produce a usable polygon"
        );
        let t = project.masonry.thickness();
        let expected = (6.0 - t) * (4.0 - t);
        let actual = project.room_usable_area(&sala).unwrap();
        assert!(
            (actual - expected).abs() < 1e-4,
            "expected usable area ~{expected}, got {actual}"
        );
    }
}
