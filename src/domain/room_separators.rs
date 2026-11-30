//! Room separation lines, room bounding and frozen rooms (T-25).
//!
//! A separation line divides an integrated space — living and dining, a
//! kitchen open to the lounge — into rooms without building a wall: it bounds
//! both rooms like a wall of no thickness, so each keeps its own area, name
//! and finishes, but it is not masonry, carries nothing and is drawn thin and
//! dashed. Walls can stop bounding rooms (a low parapet, a column line), and
//! a room can be frozen: its outline is kept as it is and no longer worked
//! out from the walls around it.

use serde::{Deserialize, Serialize};

use super::{
    geometry::{Point, nearest_point_on_segment, polygon_area, polygon_contains_point},
    model::{Project, Room},
};

/// A line that bounds rooms without being a wall.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomSeparator {
    pub id: u64,
    pub start: Point,
    pub end: Point,
}

impl RoomSeparator {
    pub fn length(&self) -> f64 {
        self.start.distance(self.end)
    }
}

/// Whether the open segments `a-b` and `c-d` cross.
fn crosses(a: Point, b: Point, c: Point, d: Point) -> bool {
    let r = b.minus(a);
    let s = d.minus(c);
    let denom = r.cross(s);
    if denom.abs() < 1e-12 {
        return false;
    }
    let t = c.minus(a).cross(s) / denom;
    let u = c.minus(a).cross(r) / denom;
    t > 1e-6 && t < 1.0 - 1e-6 && u > 1e-6 && u < 1.0 - 1e-6
}

impl Project {
    /// The separator with `id`.
    pub fn room_separator(&self, id: u64) -> Option<&RoomSeparator> {
        self.room_separators.iter().find(|s| s.id == id)
    }

    /// Total length of the separation lines bounding `room`, metres.
    pub fn room_separator_length(&self, room: &Room) -> f64 {
        self.room_separators
            .iter()
            .filter(|s| room.wall_ids.contains(&s.id))
            .map(RoomSeparator::length)
            .sum()
    }

    /// The id of the wall or separator of `room` running from `a` to `b`.
    fn room_edge_id(&self, room: &Room, a: Point, b: Point) -> Option<u64> {
        let matches = |s: Point, e: Point| {
            (s.near(a, 0.05) && e.near(b, 0.05)) || (s.near(b, 0.05) && e.near(a, 0.05))
        };
        self.walls
            .iter()
            .filter(|w| room.wall_ids.contains(&w.id))
            .find(|w| matches(w.start, w.end))
            .map(|w| w.id)
            .or_else(|| {
                self.room_separators
                    .iter()
                    .filter(|s| room.wall_ids.contains(&s.id))
                    .find(|s| matches(s.start, s.end))
                    .map(|s| s.id)
            })
    }

    /// Puts `p` on the outline of room `room_id`: on a corner when within
    /// 15 cm of one, else cutting the wall it lies on.
    fn corner_on_room(&mut self, room_id: u64, p: Point) -> Result<Point, String> {
        let room = self
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .cloned()
            .ok_or("Cômodo não encontrado.")?;
        let polygon = self
            .room_polygon(&room)
            .ok_or("O cômodo não tem contorno fechado.")?;
        if let Some(corner) = polygon.iter().find(|c| c.distance(p) < 0.15) {
            return Ok(*corner);
        }
        let n = polygon.len();
        let (edge, (on, _)) = (0..n)
            .map(|i| {
                (
                    i,
                    nearest_point_on_segment(p, polygon[i], polygon[(i + 1) % n]),
                )
            })
            .min_by(|x, y| x.1.0.distance(p).total_cmp(&y.1.0.distance(p)))
            .ok_or("Contorno vazio.")?;
        if on.distance(p) > 0.15 {
            return Err(format!(
                "O ponto ({:.2}; {:.2}) não está na borda do cômodo.",
                p.x, -p.y
            ));
        }
        let (a, b) = (polygon[edge], polygon[(edge + 1) % n]);
        let id = self
            .room_edge_id(&room, a, b)
            .ok_or("Não achei a parede desse trecho.")?;
        if self.room_separator(id).is_some() {
            return Err(
                "Escolha pontos sobre paredes, não sobre outra linha separadora.".to_owned(),
            );
        }
        self.split_wall_at(id, on)
            .ok_or("Não dá para dividir a parede nesse ponto (vão de porta ou janela, ou muito perto da ponta).")?;
        Ok(on)
    }

    /// Splits room `room_id` along a separation line from `a` to `b` (both on
    /// its outline). The part with more area keeps the room; the other part
    /// becomes a new room named `name`, with a copy of the finishes. Returns
    /// (new room, separator).
    pub fn split_room(
        &mut self,
        room_id: u64,
        a: Point,
        b: Point,
        name: Option<String>,
    ) -> Result<(u64, u64), String> {
        let frozen = self
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .ok_or("Cômodo não encontrado.")?
            .frozen_outline
            .is_some();
        if frozen {
            return Err("O cômodo está congelado: descongele antes de dividir.".to_owned());
        }
        let a = self.corner_on_room(room_id, a)?;
        let b = self.corner_on_room(room_id, b)?;
        if a.distance(b) < 0.3 {
            return Err("A linha separadora precisa de pelo menos 30 cm.".to_owned());
        }
        let room = self
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .cloned()
            .ok_or("Cômodo não encontrado.")?;
        let polygon = self
            .room_polygon(&room)
            .ok_or("O cômodo não tem contorno fechado.")?;
        let n = polygon.len();
        let ia = polygon
            .iter()
            .position(|c| c.distance(a) < 0.01)
            .ok_or("Ponto inicial fora do contorno.")?;
        let ib = polygon
            .iter()
            .position(|c| c.distance(b) < 0.01)
            .ok_or("Ponto final fora do contorno.")?;
        if (ia + 1) % n == ib || (ib + 1) % n == ia {
            return Err("A linha coincide com uma parede: escolha cantos não vizinhos.".to_owned());
        }
        if !polygon_contains_point(&polygon, a.midpoint(b))
            || (0..n).any(|i| crosses(a, b, polygon[i], polygon[(i + 1) % n]))
        {
            return Err("A linha separadora sai do cômodo.".to_owned());
        }
        let mut edges = Vec::with_capacity(n);
        for i in 0..n {
            let id = self
                .room_edge_id(&room, polygon[i], polygon[(i + 1) % n])
                .ok_or("Contorno do cômodo inconsistente.")?;
            edges.push(id);
        }
        let side = |from: usize, to: usize| {
            let mut ids = Vec::new();
            let mut points = Vec::new();
            let mut i = from;
            while i != to {
                ids.push(edges[i]);
                points.push(polygon[i]);
                i = (i + 1) % n;
            }
            points.push(polygon[to]);
            (ids, points)
        };
        let (first_ids, first_points) = side(ia, ib);
        let (second_ids, second_points) = side(ib, ia);
        let (keep, give) = if polygon_area(&first_points) >= polygon_area(&second_points) {
            (first_ids, second_ids)
        } else {
            (second_ids, first_ids)
        };
        let separator = self.id();
        self.room_separators.push(RoomSeparator {
            id: separator,
            start: a,
            end: b,
        });
        let new_id = self.id();
        let new_name = name.unwrap_or_else(|| format!("{} (parte)", room.display_name()));
        if let Some(slot) = self.rooms.iter_mut().find(|r| r.id == room_id) {
            slot.wall_ids = keep;
            slot.wall_ids.push(separator);
        }
        let mut wall_ids = give;
        wall_ids.push(separator);
        self.rooms.push(Room {
            id: new_id,
            name: new_name,
            legacy_kind: None,
            wall_ids,
            hatch: room.hatch.clone(),
            fill: None,
            finishes: room.finishes.clone(),
            frozen_outline: None,
        });
        Ok((new_id, separator))
    }

    /// Removes separator `id`, joining the two rooms it divided.
    pub fn remove_room_separator(&mut self, id: u64) -> Result<(), String> {
        if self.room_separator(id).is_none() {
            return Err("Linha separadora não encontrada.".to_owned());
        }
        let sharing: Vec<u64> = self
            .rooms
            .iter()
            .filter(|r| r.wall_ids.contains(&id))
            .map(|r| r.id)
            .collect();
        if let [first, second] = sharing[..] {
            let taken: Vec<u64> = self
                .rooms
                .iter()
                .find(|r| r.id == second)
                .map(|r| r.wall_ids.clone())
                .unwrap_or_default();
            if let Some(room) = self.rooms.iter_mut().find(|r| r.id == first) {
                room.wall_ids.extend(taken);
                room.wall_ids.retain(|w| *w != id);
                room.wall_ids.dedup();
            }
            self.rooms.retain(|r| r.id != second);
        } else {
            for room in &mut self.rooms {
                room.wall_ids.retain(|w| *w != id);
            }
        }
        self.room_separators.retain(|s| s.id != id);
        Ok(())
    }

    /// Whether wall `id` bounds rooms (found automatically).
    pub fn set_wall_room_bounding(&mut self, id: u64, bounding: bool) -> Result<(), String> {
        let wall = self
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or("Parede não encontrada.")?;
        wall.shape.not_room_bounding = !bounding;
        Ok(())
    }

    /// Freezes room `id` (its outline stays as it is now) or thaws it.
    pub fn freeze_room(&mut self, id: u64, frozen: bool) -> Result<(), String> {
        let room = self
            .rooms
            .iter()
            .find(|r| r.id == id)
            .cloned()
            .ok_or("Cômodo não encontrado.")?;
        let outline = if frozen {
            Some(
                self.room_polygon(&room)
                    .ok_or("O cômodo não tem contorno fechado.")?,
            )
        } else {
            None
        };
        if let Some(slot) = self.rooms.iter_mut().find(|r| r.id == id) {
            slot.frozen_outline = outline;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn living_dining() -> (Project, u64) {
        let mut project = Project::default();
        let corners = [
            Point::new(0.0, 0.0),
            Point::new(8.0, 0.0),
            Point::new(8.0, 4.0),
            Point::new(0.0, 4.0),
        ];
        let room = project.add_polygon_room(&corners, "Sala").unwrap();
        (project, room)
    }

    #[test]
    fn a_separator_splits_living_and_dining_with_their_own_areas() {
        let (mut project, room) = living_dining();
        let (dining, separator) = project
            .split_room(
                room,
                Point::new(5.0, 0.0),
                Point::new(5.0, 4.0),
                Some("Jantar".to_owned()),
            )
            .unwrap();
        let living = project.rooms.iter().find(|r| r.id == room).unwrap().clone();
        let dining = project
            .rooms
            .iter()
            .find(|r| r.id == dining)
            .unwrap()
            .clone();
        assert!((project.room_area(&living).unwrap() - 20.0).abs() < 1e-6);
        assert!((project.room_area(&dining).unwrap() - 12.0).abs() < 1e-6);
        assert_eq!(dining.name, "Jantar");
        assert!((project.room_separator_length(&dining) - 4.0).abs() < 1e-9);
        // Joining them back gives the whole room again.
        project.remove_room_separator(separator).unwrap();
        let whole = project.rooms.iter().find(|r| r.id == room).unwrap().clone();
        assert!((project.room_area(&whole).unwrap() - 32.0).abs() < 1e-6);
        assert_eq!(project.rooms.len(), 1);
    }

    #[test]
    fn frozen_rooms_keep_their_outline() {
        let (mut project, room) = living_dining();
        project.freeze_room(room, true).unwrap();
        let wall = project.walls[0].id;
        project.walls.retain(|w| w.id != wall);
        let frozen = project.rooms.iter().find(|r| r.id == room).unwrap().clone();
        assert!((project.room_area(&frozen).unwrap() - 32.0).abs() < 1e-6);
        assert!(
            project
                .split_room(room, Point::new(5.0, 0.0), Point::new(5.0, 4.0), None)
                .is_err()
        );
    }
}
