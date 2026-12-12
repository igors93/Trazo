//! A rectangular room's four sides, as a request names them ("40 cm wider
//! on the hallway side"): the walls on each side, their centreline and the
//! room's internal face, the rooms across them, and the room's width and
//! depth both between centrelines and clear between faces. Moving a side
//! moves its walls, stretching the walls joined to them and carrying the
//! rooms across along, in one transaction.

use super::Project;
use crate::domain::geometry::{JOIN_TOLERANCE, Point};

/// A side of a room as the plan shows it, with Y up: `Up` is the side
/// towards the top of the drawing (the model's smaller Y).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomSide {
    Left,
    Right,
    Up,
    Down,
}

impl RoomSide {
    pub const ALL: [RoomSide; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    /// The name the assistant uses for the side.
    pub fn key(self) -> &'static str {
        match self {
            Self::Left => "esquerda",
            Self::Right => "direita",
            Self::Up => "superior",
            Self::Down => "inferior",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "esquerda" | "esquerdo" | "oeste" => Some(Self::Left),
            "direita" | "direito" | "leste" => Some(Self::Right),
            "superior" | "cima" | "acima" | "norte" => Some(Self::Up),
            "inferior" | "baixo" | "abaixo" | "sul" => Some(Self::Down),
            _ => None,
        }
    }

    /// The side's place in [`RoomSide::ALL`].
    fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Up => 2,
            Self::Down => 3,
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Up => Self::Down,
            Self::Down => Self::Up,
        }
    }

    /// Whether the side bounds the room's width (along X) rather than its
    /// depth (along Y).
    pub fn bounds_width(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// The direction the side faces, out of the room, in model coordinates.
    pub fn outward(self) -> Point {
        match self {
            Self::Left => Point::new(-1.0, 0.0),
            Self::Right => Point::new(1.0, 0.0),
            Self::Up => Point::new(0.0, -1.0),
            Self::Down => Point::new(0.0, 1.0),
        }
    }
}

/// One side of a room.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomFace {
    pub side: RoomSide,
    /// The room's walls on this side.
    pub walls: Vec<u64>,
    /// The walls' centreline: an X for the left and right sides, a model Y
    /// for the others.
    pub axis: f64,
    /// The thickest of those walls (0 for a side without walls).
    pub thickness: f64,
    /// The room's internal face on this side, in the same terms as `axis`.
    pub inner: f64,
    /// The rooms across: those sharing one of these walls.
    pub neighbours: Vec<u64>,
}

/// A rectangular room's sides and dimensions.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomFaces {
    pub room: u64,
    /// In [`RoomSide::ALL`] order.
    pub faces: Vec<RoomFace>,
    pub width_axis: f64,
    pub depth_axis: f64,
    pub width_clear: f64,
    pub depth_clear: f64,
}

impl RoomFaces {
    pub fn face(&self, side: RoomSide) -> &RoomFace {
        &self.faces[side.index()]
    }

    /// The width (`width == true`) or depth, between centrelines or clear.
    pub fn dimension(&self, width: bool, clear: bool) -> f64 {
        match (width, clear) {
            (true, false) => self.width_axis,
            (true, true) => self.width_clear,
            (false, false) => self.depth_axis,
            (false, true) => self.depth_clear,
        }
    }
}

impl Project {
    /// The sides of rectangular room `id`.
    pub fn room_faces(&self, id: u64) -> Result<RoomFaces, String> {
        let room = self
            .rooms
            .iter()
            .find(|room| room.id == id)
            .ok_or("Cômodo não encontrado.")?;
        if !self.room_is_rectangle(room) {
            return Err(
                "O cômodo não é retangular: suas faces não se medem como largura e profundidade."
                    .to_owned(),
            );
        }
        let (min, max) = self
            .room_bounds(room)
            .ok_or("Geometria do cômodo inválida.")?;
        let faces: Vec<RoomFace> = RoomSide::ALL
            .iter()
            .map(|&side| {
                let axis = match side {
                    RoomSide::Left => min.x,
                    RoomSide::Right => max.x,
                    RoomSide::Up => min.y,
                    RoomSide::Down => max.y,
                };
                let on_side = |value: f64| (value - axis).abs() < JOIN_TOLERANCE;
                let walls: Vec<u64> = room
                    .wall_ids
                    .iter()
                    .filter_map(|wid| self.walls.iter().find(|w| w.id == *wid))
                    .filter(|wall| {
                        if side.bounds_width() {
                            on_side(wall.start.x) && on_side(wall.end.x)
                        } else {
                            on_side(wall.start.y) && on_side(wall.end.y)
                        }
                    })
                    .map(|wall| wall.id)
                    .collect();
                let thickness = walls
                    .iter()
                    .filter_map(|wid| self.walls.iter().find(|w| w.id == *wid))
                    .map(|wall| wall.thickness())
                    .fold(0.0, f64::max);
                let outward = side.outward();
                let inner = axis - (outward.x + outward.y) * thickness / 2.0;
                let neighbours = self
                    .rooms
                    .iter()
                    .filter(|other| {
                        other.id != id && other.wall_ids.iter().any(|w| walls.contains(w))
                    })
                    .map(|other| other.id)
                    .collect();
                RoomFace {
                    side,
                    walls,
                    axis,
                    thickness,
                    inner,
                    neighbours,
                }
            })
            .collect();
        let face = |side: RoomSide| &faces[side.index()];
        let width_clear = face(RoomSide::Right).inner - face(RoomSide::Left).inner;
        let depth_clear = face(RoomSide::Down).inner - face(RoomSide::Up).inner;
        Ok(RoomFaces {
            room: id,
            width_axis: max.x - min.x,
            depth_axis: max.y - min.y,
            width_clear,
            depth_clear,
            faces,
        })
    }

    /// Moves side `side` of rectangular room `id` by `distance` metres out
    /// of the room (in, when negative): its walls move, the walls joined to
    /// them stretch and the rooms across follow, all or nothing.
    pub fn move_room_face(&mut self, id: u64, side: RoomSide, distance: f64) -> Result<(), String> {
        if !distance.is_finite() {
            return Err("Distância inválida.".to_owned());
        }
        let faces = self.room_faces(id)?;
        let face = faces.face(side);
        if face.walls.is_empty() {
            return Err(format!("O cômodo não tem parede no lado {}.", side.key()));
        }
        if faces.dimension(side.bounds_width(), false) + distance < 0.5 {
            return Err("O cômodo ficaria com menos de 0,50 m.".to_owned());
        }
        if distance.abs() <= 1e-9 {
            return Ok(());
        }
        let anchors: Vec<Point> = face
            .walls
            .iter()
            .filter_map(|wid| self.walls.iter().find(|w| w.id == *wid))
            .flat_map(|wall| [wall.start, wall.end])
            .collect();
        let walls = face.walls.clone();
        self.translate_wall_anchors(&walls, &anchors, side.outward().scaled(distance), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_side_moves_both_rooms_and_measures_clear_and_centreline() {
        let mut project = Project::default();
        let kitchen = project
            .add_room(Point::new(0.0, 0.0), Point::new(3.0, 3.0), "Cozinha")
            .unwrap();
        let hall = project
            .add_room(Point::new(3.0, 0.0), Point::new(5.0, 3.0), "Corredor")
            .unwrap();
        let faces = project.room_faces(kitchen).unwrap();
        let right = faces.face(RoomSide::Right);
        assert_eq!(right.neighbours, vec![hall]);
        assert!((faces.width_axis - 3.0).abs() < 1e-9);
        assert!((faces.width_clear - (3.0 - right.thickness)).abs() < 1e-9);

        project
            .move_room_face(kitchen, RoomSide::Right, 0.4)
            .unwrap();
        let after = project.room_faces(kitchen).unwrap();
        assert!((after.width_axis - 3.4).abs() < 1e-6);
        let hall_after = project.room_faces(hall).unwrap();
        assert!((hall_after.width_axis - 1.6).abs() < 1e-6);
        // The other sides stay.
        assert!((after.face(RoomSide::Left).axis - 0.0).abs() < 1e-9);
    }
}
