//! Placing an opening along a wall by measurements: where its jambs may go,
//! what rules out the rest (the faces of the walls joined at each end and
//! the other openings), and one move that sets the wall, the width and the
//! position together, checked as a whole, keeping the opening's identity.
//!
//! Positions are the start jamb's distance from the wall's start along its
//! centreline, as the inspector's jamb offset (*boneca*) measures it. A jamb
//! stays clear of the face of a wall joined at the end, and openings keep
//! the 10 cm between them that inserting and widening keep.

use super::{OpeningKind, Project};
use crate::domain::geometry::{JOIN_TOLERANCE, Point, nearest_point_on_segment};

/// Wall left between neighbouring openings, as when inserting or widening.
pub const OPENING_GAP: f64 = 0.10;

/// Below this, two positions are the same (m).
const SAME: f64 = 1e-6;

/// What keeps an opening from a position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Interference {
    /// The wall's end, or the face of the wall joined there.
    WallEnd { at_start: bool },
    /// Another opening on the wall.
    Opening(u64),
}

/// Where an opening of some width may sit on a wall.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementLimits {
    pub wall_id: u64,
    pub wall_length: f64,
    pub width: f64,
    /// How far the faces of the walls joined at the start and at the end
    /// reach along this wall's centreline.
    pub start_margin: f64,
    pub end_margin: f64,
    /// Start-jamb offsets the opening may take, as closed intervals.
    pub free: Vec<(f64, f64)>,
    /// The offsets each interference rules out, as open intervals.
    pub blocked: Vec<(f64, f64, Interference)>,
}

impl PlacementLimits {
    pub fn allows(&self, offset: f64) -> bool {
        self.free
            .iter()
            .any(|(from, to)| offset >= from - SAME && offset <= to + SAME)
    }

    /// The allowed offset nearest `offset`.
    pub fn nearest(&self, offset: f64) -> Option<f64> {
        self.free
            .iter()
            .map(|(from, to)| offset.clamp(*from, *to))
            .min_by(|a, b| (a - offset).abs().total_cmp(&(b - offset).abs()))
    }

    /// What keeps the opening from `offset`, if anything.
    pub fn interference_at(&self, offset: f64) -> Option<Interference> {
        if self.allows(offset) {
            return None;
        }
        self.blocked
            .iter()
            .filter(|(from, to, _)| offset > from + SAME && offset < to - SAME)
            .min_by(|a, b| {
                let centre = |(from, to, _): &&(f64, f64, Interference)| (from + to) / 2.0;
                (centre(a) - offset)
                    .abs()
                    .total_cmp(&(centre(b) - offset).abs())
            })
            .map(|(_, _, interference)| *interference)
            .or(Some(Interference::WallEnd {
                at_start: offset < self.wall_length / 2.0 - self.width / 2.0,
            }))
    }
}

/// `free` less the open interval `(from, to)`.
fn subtract(free: Vec<(f64, f64)>, from: f64, to: f64) -> Vec<(f64, f64)> {
    let mut kept = Vec::with_capacity(free.len() + 1);
    for (a, b) in free {
        if to <= a + SAME || from >= b - SAME {
            kept.push((a, b));
            continue;
        }
        if from > a + SAME {
            kept.push((a, from));
        }
        if to < b - SAME {
            kept.push((to, b));
        }
    }
    kept
}

impl Project {
    /// How far the faces of the walls joined at `wall_id`'s start (or end)
    /// reach along it: half the thickness of the thickest wall meeting it
    /// there across, 0 when it ends free or runs on in a straight line.
    pub fn wall_end_margin(&self, wall_id: u64, at_start: bool) -> f64 {
        let Some(wall) = self.walls.iter().find(|wall| wall.id == wall_id) else {
            return 0.0;
        };
        let end = if at_start { wall.start } else { wall.end };
        let Some(direction) = wall.end.minus(wall.start).normalized() else {
            return 0.0;
        };
        self.walls
            .iter()
            .filter(|other| other.id != wall_id)
            .filter(|other| {
                let (closest, _) = nearest_point_on_segment(end, other.start, other.end);
                closest.distance(end) <= JOIN_TOLERANCE
            })
            .filter(|other| {
                other
                    .end
                    .minus(other.start)
                    .normalized()
                    .is_some_and(|d| d.dot(direction).abs() < 0.9)
            })
            .map(|other| other.thickness() / 2.0)
            .fold(0.0, f64::max)
    }

    /// Where opening `id`, `width` wide, may sit on wall `wall_id` (its own
    /// wall or another one it would move to).
    pub fn opening_placement_limits(
        &self,
        id: u64,
        wall_id: u64,
        width: f64,
    ) -> Result<PlacementLimits, String> {
        let wall = self
            .walls
            .iter()
            .find(|wall| wall.id == wall_id)
            .ok_or("Parede não encontrada.")?;
        let length = wall.length();
        let start_margin = self.wall_end_margin(wall_id, true);
        let end_margin = self.wall_end_margin(wall_id, false);
        let (low, high) = (start_margin, length - width - end_margin);
        let mut blocked = vec![
            (
                f64::NEG_INFINITY,
                low,
                Interference::WallEnd { at_start: true },
            ),
            (
                high,
                f64::INFINITY,
                Interference::WallEnd { at_start: false },
            ),
        ];
        let mut free = if high >= low - SAME {
            vec![(low, high.max(low))]
        } else {
            Vec::new()
        };
        for other in self
            .openings
            .iter()
            .filter(|other| other.wall_id == wall_id && other.id != id)
        {
            let centre = other.t * length;
            let reach = (width + other.width()) / 2.0 + OPENING_GAP;
            let (from, to) = (centre - reach - width / 2.0, centre + reach - width / 2.0);
            blocked.push((from, to, Interference::Opening(other.id)));
            free = subtract(free, from, to);
        }
        Ok(PlacementLimits {
            wall_id,
            wall_length: length,
            width,
            start_margin,
            end_margin,
            free,
            blocked,
        })
    }

    /// The room beside opening `id`: on the side its leaf swings to
    /// (`swing_side`) or on the other one; `None` outside. The leaf swings
    /// along the wall's left normal unless the opening is flipped.
    pub fn room_beside_opening(&self, id: u64, swing_side: bool) -> Option<u64> {
        let opening = self.openings.iter().find(|opening| opening.id == id)?;
        let wall = self.walls.iter().find(|wall| wall.id == opening.wall_id)?;
        let direction = wall.end.minus(wall.start).normalized()?;
        let normal = Point::new(-direction.y, direction.x);
        let towards = if opening.flip_side == swing_side {
            normal.scaled(-1.0)
        } else {
            normal
        };
        let probe = wall
            .point_at(opening.t)
            .translated(towards.scaled(wall.thickness() / 2.0 + 0.25));
        self.room_at(probe)
    }

    /// The start jamb's offset from its wall's start, along the centreline.
    pub fn opening_start_offset(&self, id: u64) -> Option<f64> {
        let opening = self.openings.iter().find(|opening| opening.id == id)?;
        let wall = self.walls.iter().find(|wall| wall.id == opening.wall_id)?;
        Some(opening.t * wall.length() - opening.width() / 2.0)
    }

    /// Puts opening `id` on wall `wall_id`, `width` wide, with its start
    /// jamb `offset` from the wall's start: one move, checked as a whole
    /// (the kind's widths, the wall's ends, the other openings), that keeps
    /// the opening's identity. Moving to another wall is refused while a
    /// family instance is hosted in the opening, since it would stay behind.
    pub fn place_opening(
        &mut self,
        id: u64,
        wall_id: u64,
        width: f64,
        offset: f64,
    ) -> Result<(), String> {
        let opening = self
            .openings
            .iter()
            .find(|opening| opening.id == id)
            .ok_or("Abertura não encontrada.")?;
        let kind: OpeningKind = opening.kind;
        if !width.is_finite() || width < kind.min_width() - 1e-4 || width > kind.max_width() + 1e-4
        {
            return Err(format!(
                "A largura de {} deve ficar entre {} e {} m.",
                kind.label().to_lowercase(),
                kind.min_width(),
                kind.max_width()
            )
            .replace('.', ","));
        }
        if !offset.is_finite() {
            return Err("Posição inválida.".to_owned());
        }
        let moving_wall = opening.wall_id != wall_id;
        let current_width = opening.width();
        if moving_wall
            && self
                .family_instances
                .iter()
                .any(|instance| instance.opening_id == Some(id))
        {
            return Err(
                "Uma família está hospedada nesta abertura: mova-a junto antes de trocar a parede."
                    .to_owned(),
            );
        }
        let limits = self.opening_placement_limits(id, wall_id, width)?;
        if !limits.allows(offset) {
            return Err(match limits.interference_at(offset) {
                Some(Interference::Opening(other)) => {
                    format!("Nessa posição a abertura encosta na abertura {other}.")
                }
                Some(Interference::WallEnd { at_start }) => format!(
                    "Nessa posição a abertura passa do {} da parede.",
                    if at_start { "início" } else { "fim" }
                ),
                None => "Posição fora da parede.".to_owned(),
            });
        }
        let length = limits.wall_length.max(1e-6);
        let opening = self
            .openings
            .iter_mut()
            .find(|opening| opening.id == id)
            .ok_or("Abertura não encontrada.")?;
        opening.wall_id = wall_id;
        if (width - current_width).abs() > SAME {
            opening.width = Some(width);
        }
        opening.t = ((offset + width / 2.0) / length).clamp(0.0, 1.0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn the_free_stretch_stops_at_joined_faces_and_neighbouring_openings() {
        let mut project = Project::default();
        let room = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let wall = project
            .walls
            .iter()
            .find(|w| w.start.y.abs() < 1e-9 && w.end.y.abs() < 1e-9)
            .unwrap()
            .id;
        let half = project.walls[0].thickness() / 2.0;
        assert!(project.rooms.iter().any(|r| r.id == room));
        assert!((project.wall_end_margin(wall, true) - half).abs() < 1e-9);

        let door = project.add_opening(wall, OpeningKind::Door, 0.25).unwrap();
        let window = project
            .add_opening(wall, OpeningKind::Window, 0.75)
            .unwrap();
        let limits = project.opening_placement_limits(door, wall, 0.9).unwrap();
        assert!((limits.free[0].0 - half).abs() < 1e-9);
        // The window (1.20 m at 3.00 m) leaves the door up to 3.00 - 0.60 - 0.10 - 0.90.
        let window_start = project.opening_start_offset(window).unwrap();
        assert!((limits.free[0].1 - (window_start - OPENING_GAP - 0.9)).abs() < 1e-9);
        assert_eq!(
            limits.interference_at(2.5),
            Some(Interference::Opening(window))
        );
        assert_eq!(
            limits.interference_at(0.0),
            Some(Interference::WallEnd { at_start: true })
        );
        assert!(limits.nearest(0.0).unwrap() >= half - 1e-9);

        // Placed 30 cm clear of the corner face.
        project.place_opening(door, wall, 0.9, half + 0.30).unwrap();
        assert!((project.opening_start_offset(door).unwrap() - (half + 0.30)).abs() < 1e-9);
        assert!(project.place_opening(door, wall, 0.9, 2.5).is_err());
    }

    #[test]
    fn an_opening_moves_to_another_wall_keeping_its_identity() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let (a, b) = (project.walls[0].id, project.walls[1].id);
        let door = project.add_opening(a, OpeningKind::Door, 0.5).unwrap();
        let guid = project.guid_of(door);
        project.place_opening(door, b, 0.8, 0.5).unwrap();
        let moved = project.openings.iter().find(|o| o.id == door).unwrap();
        assert_eq!(moved.wall_id, b);
        assert!((moved.width() - 0.8).abs() < 1e-9);
        assert_eq!(project.guid_of(door), guid);
    }
}
