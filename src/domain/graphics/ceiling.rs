//! Reflected ceiling plan, background grid and trace & reference (T-15).
//!
//! The reflected ceiling plan (*planta de forro refletido*) is the floor
//! seen from below with the cut at 2,30 m: the walls run unbroken over the
//! doors (only openings that reach above the cut break them), the beams and
//! columns show, the lights are drawn, the furniture is not, and each room
//! says its ceiling and height. The background grid can be spaced, divided
//! and turned, and the plan snaps to it. Trace & reference shows another
//! floor in a single colour, moved and turned, to draw over it; it is never
//! picked nor printed.

use serde::{Deserialize, Serialize};

use super::ViewRange;
use crate::domain::{
    fixtures::FixtureKind,
    geometry::{GRID_METERS, Point, format_meters},
    layers::LayerCategory,
    model::{OpeningKind, Project},
};

/// The background grid of the plan.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundGrid {
    /// Between the main lines, in metres.
    pub spacing_m: f64,
    /// Sub-grid lines between two main lines.
    pub divisions: u32,
    /// The grid turned counter-clockwise, in degrees.
    pub angle_deg: f64,
    /// A point the grid passes through.
    pub origin: Point,
}

impl Default for BackgroundGrid {
    fn default() -> Self {
        Self {
            spacing_m: 1.0,
            divisions: 4,
            angle_deg: 0.0,
            origin: Point::new(0.0, 0.0),
        }
    }
}

impl BackgroundGrid {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.spacing_m.is_finite() || !(0.05..=100.0).contains(&self.spacing_m) {
            return Err("O espaçamento da grade vai de 0,05 m a 100 m.".to_owned());
        }
        if !(1..=20).contains(&self.divisions) {
            return Err("A subgrade tem de 1 a 20 divisões.".to_owned());
        }
        if !self.angle_deg.is_finite() || !self.origin.is_finite() {
            return Err("Ângulo ou origem da grade inválidos.".to_owned());
        }
        Ok(())
    }

    /// The sub-grid step, in metres.
    pub fn step_m(&self) -> f64 {
        self.spacing_m / f64::from(self.divisions.max(1))
    }

    /// The plan point in the grid's own axes.
    pub fn plan_to_grid(self, point: Point) -> Point {
        let (sin, cos) = self.angle_deg.to_radians().sin_cos();
        let d = point.minus(self.origin);
        // The plan's Y grows downwards: a counter-clockwise turn on screen.
        Point::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos)
    }

    pub fn grid_to_plan(self, local: Point) -> Point {
        let (sin, cos) = self.angle_deg.to_radians().sin_cos();
        Point::new(
            self.origin.x + local.x * cos + local.y * sin,
            self.origin.y - local.x * sin + local.y * cos,
        )
    }

    /// The nearest sub-grid crossing.
    pub fn snap(&self, point: Point) -> Point {
        if self.is_default() {
            return point.snapped_to(GRID_METERS);
        }
        let step = self.step_m();
        let local = self.plan_to_grid(point);
        self.grid_to_plan(Point::new(
            (local.x / step).round() * step,
            (local.y / step).round() * step,
        ))
    }
}

/// Another floor shown under the plan to draw over it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraceReference {
    pub floor_id: u64,
    #[serde(default = "trace_colour")]
    pub color: [u8; 3],
    #[serde(default)]
    pub offset: Point,
    #[serde(default)]
    pub rotation_deg: f64,
}

fn trace_colour() -> [u8; 3] {
    [214, 120, 40]
}

impl TraceReference {
    /// Where a point of the traced floor shows on this one.
    pub fn place(&self, point: Point) -> Point {
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        Point::new(
            point.x * cos + point.y * sin + self.offset.x,
            -point.x * sin + point.y * cos + self.offset.y,
        )
    }
}

impl Project {
    /// The traced floor's wall centre lines, placed on this floor.
    pub fn trace_segments(&self) -> Vec<(Point, Point)> {
        let Some(trace) = self.graphics.trace else {
            return Vec::new();
        };
        if self.floors.active_floor_id == Some(trace.floor_id) {
            return self
                .walls
                .iter()
                .map(|wall| (trace.place(wall.start), trace.place(wall.end)))
                .collect();
        }
        self.floors
            .levels
            .iter()
            .find(|level| level.id == trace.floor_id)
            .map(|level| {
                level
                    .data
                    .walls
                    .iter()
                    .map(|wall| (trace.place(wall.start), trace.place(wall.end)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Shows floor `floor_id` under the plan (or stops, `None`).
    pub fn set_trace(&mut self, trace: Option<TraceReference>) -> Result<(), String> {
        if let Some(trace) = &trace {
            if !self
                .floors
                .levels
                .iter()
                .any(|level| level.id == trace.floor_id)
            {
                return Err("Pavimento de referência não encontrado.".to_owned());
            }
            if !trace.offset.is_finite() || !trace.rotation_deg.is_finite() {
                return Err("Deslocamento ou rotação da referência inválidos.".to_owned());
            }
        }
        self.graphics.trace = trace;
        Ok(())
    }

    /// The floor as its reflected ceiling plan shows it (see the module).
    pub fn ceiling_display(&self, range: &ViewRange) -> Project {
        let mut out = self.clone();
        let cut = range.cut_m;
        // Only what reaches above the cut breaks the walls.
        out.openings.retain(|opening| {
            let head = match opening.kind {
                OpeningKind::Window => opening.sill() + opening.height().unwrap_or(1.0),
                _ => opening.height().unwrap_or(self.wall_height),
            };
            head >= cut - 1e-6
        });
        // Lights and columns; not the furniture.
        out.fixtures.retain(|fixture| {
            matches!(
                fixture.kind,
                FixtureKind::CeilingLight | FixtureKind::WallLight | FixtureKind::Column
            )
        });
        // The structure seen from below.
        for layer in &mut out.layers {
            if layer.category == Some(LayerCategory::Structure) {
                layer.visible = true;
            }
        }
        // Each room says its ceiling and height.
        let height = self
            .active_floor()
            .map(|floor| floor.ceiling_height_m)
            .unwrap_or(self.wall_height);
        for room in &mut out.rooms {
            let ceiling = room
                .finishes
                .as_ref()
                .map(|finishes| finishes.ceiling.trim().to_owned())
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| "forro".to_owned());
            room.name = format!(
                "{} · {} · h {}",
                room.display_name(),
                ceiling,
                format_meters(height)
            );
        }
        out.graphics.view_range = *range;
        out.graphics.floor_ranges.clear();
        out.sheet.title_block.drawing_title = "Planta de forro refletido".to_owned();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixtures::FixtureKind;

    #[test]
    fn a_turned_grid_snaps_to_its_own_crossings() {
        let grid = BackgroundGrid::default();
        assert_eq!(grid.snap(Point::new(1.12, 0.37)), Point::new(1.0, 0.25));
        let turned = BackgroundGrid {
            spacing_m: 1.0,
            divisions: 2,
            angle_deg: 30.0,
            origin: Point::new(2.0, 1.0),
        };
        turned.validate().unwrap();
        let local = Point::new(1.5, -0.5);
        let on_grid = turned.grid_to_plan(local);
        let near = on_grid.translated(Point::new(0.08, -0.06));
        let snapped = turned.snap(near);
        assert!(snapped.distance(on_grid) < 1e-9);
        assert!(
            turned
                .plan_to_grid(turned.grid_to_plan(local))
                .distance(local)
                < 1e-12
        );
        assert!(
            BackgroundGrid {
                divisions: 0,
                ..BackgroundGrid::default()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn the_ceiling_plan_keeps_walls_over_doors_and_shows_only_lights() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let wall = project.rooms[0].wall_ids[0];
        project.add_opening(wall, OpeningKind::Door, 0.3).unwrap();
        let window = project
            .add_opening(wall, OpeningKind::Window, 0.75)
            .unwrap();
        for (id, kind) in [(900, FixtureKind::Sofa), (901, FixtureKind::CeilingLight)] {
            project.fixtures.push(crate::domain::fixtures::Fixture {
                id,
                kind,
                center: Point::new(2.0, 1.5),
                width: 0.6,
                depth: 0.6,
                quarter_turns: 0,
                angle_rad: 0.0,
                electrical: None,
                structural_load_kn: None,
                pile: None,
            });
        }
        // A tall window reaches above the cut and still breaks the wall.
        let opening = project
            .openings
            .iter_mut()
            .find(|o| o.id == window)
            .unwrap();
        opening.sill = Some(1.0);
        opening.height = Some(1.5);
        let ceiling = project.ceiling_display(&ViewRange::ceiling());
        assert_eq!(ceiling.openings.len(), 1);
        assert_eq!(ceiling.openings[0].id, window);
        assert_eq!(ceiling.fixtures.len(), 1);
        assert_eq!(ceiling.fixtures[0].kind, FixtureKind::CeilingLight);
        assert!(
            ceiling.rooms[0].name.contains("h 2,80 m"),
            "{}",
            ceiling.rooms[0].name
        );
        assert_eq!(ceiling.graphics.view_range, ViewRange::ceiling());
    }

    #[test]
    fn the_traced_floor_is_moved_and_turned() {
        let trace = TraceReference {
            floor_id: 1,
            color: [0, 0, 0],
            offset: Point::new(10.0, 0.0),
            rotation_deg: 90.0,
        };
        let placed = trace.place(Point::new(1.0, 0.0));
        assert!(placed.distance(Point::new(10.0, -1.0)) < 1e-9);
    }
}
