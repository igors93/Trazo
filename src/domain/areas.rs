//! Architectural area calculations kept separate by their planning meaning.

use serde::{Deserialize, Serialize};

use super::{
    fixtures::FixtureKind,
    geometry::{Point, line_intersection, polygon_area, polygon_contains_point, polygon_is_simple},
    model::{Project, Room},
};

/// Configurable room-tag template controlling which calculated fields appear
/// under each room's name on canvas and exported sheets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomTagTemplate {
    /// Show net/usable floor area formatted in the project's unit system (`m²` / `ft²`).
    pub show_area: bool,
    /// Show clear interior `W × L` dimensions for rectangular rooms.
    pub show_dimensions: bool,
    /// Show interior room perimeter (`P: ...`).
    pub show_perimeter: bool,
    /// Show floor finish specification when defined on the room.
    pub show_floor_finish: bool,
    /// Show floor elevation mark (`Nv ...`).
    pub show_level: bool,
}

impl Default for RoomTagTemplate {
    fn default() -> Self {
        Self {
            show_area: true,
            show_dimensions: true,
            show_perimeter: false,
            show_floor_finish: false,
            show_level: false,
        }
    }
}

impl RoomTagTemplate {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn compact() -> Self {
        Self {
            show_area: true,
            show_dimensions: false,
            show_perimeter: false,
            show_floor_finish: false,
            show_level: false,
        }
    }

    pub fn complete() -> Self {
        Self {
            show_area: true,
            show_dimensions: true,
            show_perimeter: true,
            show_floor_finish: true,
            show_level: true,
        }
    }
}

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
    /// Covered usable area classified as thermally conditioned / habitable.
    #[serde(default)]
    pub conditioned: f64,
    /// Covered usable area classified as unconditioned (garage, balcony, laundry, storage).
    #[serde(default)]
    pub unconditioned: f64,
}

/// Whether a covered room name represents an unconditioned utility or
/// semi-open space (garage, balcony, laundry, storage, machine room).
pub fn is_unconditioned_area_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    [
        "garagem",
        "varanda",
        "sacada",
        "área de serviço",
        "area de servico",
        "lavanderia",
        "depósito",
        "deposito",
        "despensa externa",
        "alpendre",
        "abrigo",
        "casa de máquinas",
        "casa de maquinas",
        "terraço",
        "terraco",
        "barrilete",
    ]
    .iter()
    .any(|word| lower.contains(word))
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

    /// Interior usable perimeter of a room in metres, falling back to its gross polygon.
    pub fn room_usable_perimeter(&self, room: &Room) -> Option<f64> {
        let poly = self
            .room_usable_polygon(room)
            .or_else(|| self.room_polygon(room))?;
        if poly.len() < 3 {
            return None;
        }
        let n = poly.len();
        Some((0..n).map(|i| poly[i].distance(poly[(i + 1) % n])).sum())
    }

    /// Clear interior width and length `(w, l)` in metres for rectangular rooms.
    pub fn room_clear_dimensions(&self, room: &Room) -> Option<(f64, f64)> {
        if !self.room_is_rectangle(room) {
            return None;
        }
        let poly = self
            .room_usable_polygon(room)
            .or_else(|| self.room_polygon(room))?;
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in poly {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        let (w, h) = (max_x - min_x, max_y - min_y);
        (w > 1e-4 && h > 1e-4).then_some((w, h))
    }

    /// True when a covered room is classified as thermally conditioned
    /// (either contains an HVAC split/zone fixture or is a habitable interior room).
    pub fn is_room_conditioned(&self, room: &Room) -> bool {
        if is_uncovered_area_name(room.display_name()) {
            return false;
        }
        if let Some(poly) = self.room_polygon(room) {
            let has_hvac = self.fixtures.iter().any(|f| {
                matches!(
                    f.kind,
                    FixtureKind::AcSplit | FixtureKind::AirConditionedZone
                ) && polygon_contains_point(&poly, f.center)
            });
            if has_hvac {
                return true;
            }
        }
        !is_unconditioned_area_name(room.display_name())
    }

    /// Builds unit-aware room tag detail lines according to `self.room_tag_template`.
    pub fn room_tag_lines(&self, room: &Room) -> Vec<String> {
        let tpl = self.room_tag_template;
        let mut lines = Vec::new();
        if tpl.show_dimensions
            && let Some((w, l)) = self.room_clear_dimensions(room)
        {
            lines.push(format!(
                "{} × {}",
                self.units.format_length(w),
                self.units.format_length(l)
            ));
        }
        if tpl.show_area
            && let Some(area) = self.room_usable_area(room)
        {
            lines.push(self.units.format_area(area));
        }
        if tpl.show_perimeter
            && let Some(perim) = self.room_usable_perimeter(room)
        {
            lines.push(format!("P: {}", self.units.format_length(perim)));
        }
        if tpl.show_floor_finish
            && let Some(finishes) = &room.finishes
            && !finishes.floor.trim().is_empty()
        {
            lines.push(format!("Piso: {}", finishes.floor.trim()));
        }
        if tpl.show_level {
            let elev = self.active_floor().map(|f| f.elevation_m).unwrap_or(0.0);
            let sign = if elev >= 0.0 { "+" } else { "-" };
            lines.push(format!("Nv {sign}{}", self.units.format_length(elev.abs())));
        }
        lines
    }

    pub fn area_summary(&self) -> AreaSummary {
        // `fold` from +0.0: an empty `sum()` of floats is -0.0, which shows
        // as "-0,00 m²" in an empty project.
        let (mut usable, mut uncovered, mut conditioned, mut unconditioned) = (0.0, 0.0, 0.0, 0.0);
        for room in &self.rooms {
            if let Some(area) = self.room_usable_area(room) {
                if is_uncovered_area_name(room.display_name()) {
                    uncovered += area;
                } else {
                    usable += area;
                    if self.is_room_conditioned(room) {
                        conditioned += area;
                    } else {
                        unconditioned += area;
                    }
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
            conditioned,
            unconditioned,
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

    #[test]
    fn room_tag_template_perimeter_conditioned_totals_and_imperial_area() {
        let mut project = Project::default();
        let sala_id = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project
            .add_room(Point::new(4.0, 0.0), Point::new(7.0, 3.0), "Garagem")
            .unwrap();
        let summary = project.area_summary();
        assert!((summary.conditioned + summary.unconditioned - summary.usable).abs() < 1e-6);
        assert!(summary.conditioned > 0.0);
        assert!(summary.unconditioned > 0.0);

        let sala = project.rooms.iter().find(|r| r.id == sala_id).unwrap();
        let perim = project.room_usable_perimeter(sala).unwrap();
        assert!(perim > 12.0 && perim < 14.0);
        let (cw, cl) = project.room_clear_dimensions(sala).unwrap();
        assert!(cw > 3.5 && cl > 2.5);

        project.room_tag_template = RoomTagTemplate::complete();
        let sala = project.rooms.iter().find(|r| r.id == sala_id).unwrap();
        let metric_lines = project.room_tag_lines(sala);
        assert!(metric_lines.iter().any(|l| l.contains('×')));
        assert!(metric_lines.iter().any(|l| l.contains("m²")));
        assert!(metric_lines.iter().any(|l| l.starts_with("P:")));
        assert!(metric_lines.iter().any(|l| l.starts_with("Nv ")));

        project.units.length = crate::domain::geometry::LengthUnit::Feet;
        let imperial_lines = project.room_tag_lines(sala);
        assert!(imperial_lines.iter().any(|l| l.contains("ft²")));
    }
}
