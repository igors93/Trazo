//! Rooms of any shape: an L, a U or angled sides, drawn corner by corner.
//! Their walls are shared with neighbouring rooms just as rectangles are.

use serde::{Deserialize, Serialize};

use super::{Project, Room};
use crate::domain::geometry::{self, POINT_TOLERANCE, Point};

/// Ready-to-place architectural room and wall-less programming space stencils.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomStencil {
    /// Standard rectangular walled room.
    RectRoom,
    /// L-shaped walled room (6 vertices).
    LRoom,
    /// T-shaped walled room (8 vertices).
    TRoom,
    /// Wall-less rectangular programming space/zone.
    RectSpace,
    /// Wall-less L-shaped programming space/zone.
    LSpace,
    /// Wall-less T-shaped programming space/zone.
    TSpace,
}

impl RoomStencil {
    pub const ALL: [RoomStencil; 6] = [
        RoomStencil::RectRoom,
        RoomStencil::LRoom,
        RoomStencil::TRoom,
        RoomStencil::RectSpace,
        RoomStencil::LSpace,
        RoomStencil::TSpace,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::RectRoom => "Cômodo retangular",
            Self::LRoom => "Cômodo em L",
            Self::TRoom => "Cômodo em T",
            Self::RectSpace => "Espaço / Zona (sem paredes)",
            Self::LSpace => "Espaço em L (sem paredes)",
            Self::TSpace => "Espaço em T (sem paredes)",
        }
    }

    pub fn default_name(self) -> &'static str {
        match self {
            Self::RectRoom => "Ambiente",
            Self::LRoom => "Ambiente em L",
            Self::TRoom => "Ambiente em T",
            Self::RectSpace => "Zona",
            Self::LSpace => "Zona em L",
            Self::TSpace => "Zona em T",
        }
    }

    pub fn default_size(self) -> (f64, f64) {
        match self {
            Self::RectRoom | Self::RectSpace => (4.0, 3.0),
            Self::LRoom | Self::LSpace => (5.0, 4.0),
            Self::TRoom | Self::TSpace => (6.0, 4.5),
        }
    }

    pub fn is_wallless(self) -> bool {
        matches!(self, Self::RectSpace | Self::LSpace | Self::TSpace)
    }

    /// Generates clockwise polygon vertices in plan coordinates starting at `origin`.
    pub fn polygon(self, origin: Point, width: f64, depth: f64) -> Vec<Point> {
        let x0 = origin.x;
        let y0 = origin.y;
        match self {
            Self::RectRoom | Self::RectSpace => vec![
                Point::new(x0, y0),
                Point::new(x0 + width, y0),
                Point::new(x0 + width, y0 + depth),
                Point::new(x0, y0 + depth),
            ],
            Self::LRoom | Self::LSpace => {
                // Top bar spans full width x 0.5 depth; left leg extends to full depth.
                let half_w = (width * 0.5).max(0.5);
                let half_d = (depth * 0.5).max(0.5);
                vec![
                    Point::new(x0, y0),
                    Point::new(x0 + width, y0),
                    Point::new(x0 + width, y0 + half_d),
                    Point::new(x0 + half_w, y0 + half_d),
                    Point::new(x0 + half_w, y0 + depth),
                    Point::new(x0, y0 + depth),
                ]
            }
            Self::TRoom | Self::TSpace => {
                // Top bar spans full width x 0.45 depth; centered stem spans 0.44 width x 0.55 depth.
                let bar_d = (depth * 0.45).max(0.5);
                let stem_w = (width * 0.44).max(0.5);
                let side_w = ((width - stem_w) * 0.5).max(0.3);
                vec![
                    Point::new(x0, y0),
                    Point::new(x0 + width, y0),
                    Point::new(x0 + width, y0 + bar_d),
                    Point::new(x0 + width - side_w, y0 + bar_d),
                    Point::new(x0 + width - side_w, y0 + depth),
                    Point::new(x0 + side_w, y0 + depth),
                    Point::new(x0 + side_w, y0 + bar_d),
                    Point::new(x0, y0 + bar_d),
                ]
            }
        }
    }
}

impl Project {
    /// A room of any shape (an L, a U, angled sides) from its corners in
    /// order; walls are shared with neighbouring rooms like rectangles are.
    pub fn add_polygon_room(&mut self, corners: &[Point], name: &str) -> Result<u64, String> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err("Dê um nome ao cômodo.".to_owned());
        }
        if corners.iter().any(|corner| !corner.is_finite()) {
            return Err("Coordenadas inválidas.".to_owned());
        }
        let corners = geometry::simplify_polygon(corners);
        if corners.len() < 3 {
            return Err("Um cômodo precisa de pelo menos 3 cantos.".to_owned());
        }
        if !geometry::polygon_is_simple(&corners) {
            return Err("Os lados do cômodo não podem se cruzar.".to_owned());
        }
        let n = corners.len();
        if (0..n).any(|i| corners[i].distance(corners[(i + 1) % n]) < 0.24) {
            return Err("Cada lado do cômodo precisa de pelo menos 0,25 m.".to_owned());
        }
        if geometry::polygon_area(&corners) < 0.25 {
            return Err("O cômodo precisa de pelo menos 0,25 m².".to_owned());
        }
        if self
            .terrain
            .as_ref()
            .is_some_and(|terrain| corners.iter().any(|corner| !terrain.contains(*corner)))
        {
            return Err("O cômodo precisa caber dentro do terreno.".to_owned());
        }

        let mut tx = self.clone();
        let mut all_wall_ids = Vec::new();
        for index in 0..n {
            let edge_walls = tx
                .find_or_create_edge_walls(corners[index], corners[(index + 1) % n])
                .ok_or("Não foi possível criar as paredes do cômodo.")?;
            all_wall_ids.extend(edge_walls);
        }

        let id = tx.id();
        tx.rooms.push(Room {
            id,
            name,
            legacy_kind: None,
            wall_ids: all_wall_ids,
            hatch: None,
            fill: None,
            finishes: None,
            frozen_outline: None,
        });
        *self = tx;
        Ok(id)
    }

    /// Creates a wall-less architectural space / programming zone defined by
    /// `corners` (no masonry walls are added).
    pub fn add_space_zone(&mut self, corners: &[Point], name: &str) -> Result<u64, String> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err("Dê um nome ao espaço.".to_owned());
        }
        if corners.iter().any(|corner| !corner.is_finite()) {
            return Err("Coordenadas inválidas.".to_owned());
        }
        let corners = geometry::simplify_polygon(corners);
        if corners.len() < 3 {
            return Err("Um espaço precisa de pelo menos 3 cantos.".to_owned());
        }
        if !geometry::polygon_is_simple(&corners) {
            return Err("Os lados do espaço não podem se cruzar.".to_owned());
        }
        if geometry::polygon_area(&corners) < 0.25 {
            return Err("O espaço precisa de pelo menos 0,25 m².".to_owned());
        }
        if self
            .terrain
            .as_ref()
            .is_some_and(|terrain| corners.iter().any(|corner| !terrain.contains(*corner)))
        {
            return Err("O espaço precisa caber dentro do terreno.".to_owned());
        }
        let id = self.id();
        self.rooms.push(Room {
            id,
            name,
            legacy_kind: None,
            wall_ids: Vec::new(),
            hatch: None,
            fill: Some(crate::domain::hatch::RoomFill {
                background: Some([219, 234, 254]),
                pattern: None,
                color: [60, 70, 82],
                scale: 1.0,
                angle_deg: 0.0,
            }),
            finishes: None,
            frozen_outline: Some(corners),
        });
        Ok(id)
    }

    /// Places a one-click room or wall-less space stencil (`LRoom`, `TRoom`,
    /// `RectSpace`, `LSpace`, `TSpace`) at `origin` with outer dimensions `width × depth`.
    pub fn add_room_stencil(
        &mut self,
        stencil: RoomStencil,
        origin: Point,
        width: f64,
        depth: f64,
        name: &str,
    ) -> Result<u64, String> {
        if !width.is_finite() || !depth.is_finite() || width < 1.0 || depth < 1.0 {
            return Err("O modelo precisa ter pelo menos 1,00 × 1,00 m.".to_owned());
        }
        let corners = stencil.polygon(origin, width, depth);
        if stencil.is_wallless() {
            self.add_space_zone(&corners, name)
        } else {
            self.add_polygon_room(&corners, name)
        }
    }

    /// The room's corners, without the extra ones where its walls were split.
    pub fn room_outline(&self, room: &Room) -> Option<Vec<Point>> {
        self.room_polygon(room)
            .map(|polygon| geometry::simplify_polygon(&polygon))
    }

    /// Whether the room is an upright rectangle, the shape whose width and
    /// length can be typed.
    pub fn room_is_rectangle(&self, room: &Room) -> bool {
        self.room_outline(room).is_some_and(|outline| {
            outline.len() == 4
                && (0..4).all(|i| {
                    let (a, b) = (outline[i], outline[(i + 1) % 4]);
                    (a.x - b.x).abs() < POINT_TOLERANCE || (a.y - b.y).abs() < POINT_TOLERANCE
                })
        })
    }

    /// Where the room's name goes, with the width and height free around
    /// that point.
    pub fn room_label_anchor(&self, room: &Room) -> Option<(Point, f64, f64)> {
        if !self.room_is_rectangle(room)
            && let Some(anchor) = self
                .room_outline(room)
                .and_then(|outline| geometry::interior_box(&outline))
        {
            return Some(anchor);
        }
        let (min, max) = self.room_bounds(room)?;
        Some((min.midpoint(max), max.x - min.x, max.y - min.y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rooms_of_any_shape_share_walls_like_rectangles() {
        let mut project = Project::default();
        // An L: 4 × 4 m less a 2 × 2 m corner.
        let l_room = project
            .add_polygon_room(
                &[
                    Point::new(0.0, 0.0),
                    Point::new(4.0, 0.0),
                    Point::new(4.0, 2.0),
                    Point::new(2.0, 2.0),
                    Point::new(2.0, 4.0),
                    Point::new(0.0, 4.0),
                ],
                "Sala em L",
            )
            .unwrap();
        let room = project.rooms.iter().find(|r| r.id == l_room).unwrap();
        assert_eq!(project.room_area(room), Some(12.0));
        assert!(!project.room_is_rectangle(room));
        let (anchor, _, _) = project.room_label_anchor(room).unwrap();
        assert!(geometry::polygon_contains_point(
            &project.room_polygon(room).unwrap(),
            anchor
        ));
        assert!(project.resize_room_dimensions(l_room, 5.0, 5.0).is_err());

        // A rectangle in the notch shares the two inner walls.
        project
            .add_room(Point::new(2.0, 2.0), Point::new(4.0, 4.0), "Lavabo")
            .unwrap();
        assert_eq!(project.walls.len(), 8);
        let lavabo = project.rooms.last().unwrap();
        assert!(project.room_is_rectangle(lavabo));

        // Crossing sides, tiny sides and a missing name are refused.
        let bowtie = [
            Point::new(10.0, 0.0),
            Point::new(14.0, 4.0),
            Point::new(14.0, 0.0),
            Point::new(10.0, 4.0),
        ];
        assert!(project.add_polygon_room(&bowtie, "X").is_err());
        let sliver = [
            Point::new(10.0, 0.0),
            Point::new(10.1, 0.0),
            Point::new(10.1, 3.0),
        ];
        assert!(project.add_polygon_room(&sliver, "X").is_err());
        assert!(project.add_polygon_room(&bowtie[..3], " ").is_err());
        assert_eq!(project.rooms.len(), 2);
    }

    #[test]
    fn room_and_space_stencils_generate_valid_l_and_t_geometries() {
        let mut project = Project::default();
        let l_id = project
            .add_room_stencil(
                RoomStencil::LRoom,
                Point::new(0.0, 0.0),
                4.0,
                4.0,
                "Sala em L",
            )
            .unwrap();
        let l_room = project.rooms.iter().find(|r| r.id == l_id).unwrap();
        assert_eq!(l_room.wall_ids.len(), 6);
        assert!((project.room_area(l_room).unwrap() - 12.0).abs() < 1e-6);

        let t_id = project
            .add_room_stencil(
                RoomStencil::TRoom,
                Point::new(10.0, 0.0),
                6.0,
                4.0,
                "Hall em T",
            )
            .unwrap();
        let t_room = project.rooms.iter().find(|r| r.id == t_id).unwrap();
        assert_eq!(t_room.wall_ids.len(), 8);
        assert!(project.room_area(t_room).unwrap() > 14.0);

        let walls_before = project.walls.len();
        for (idx, stencil) in [
            RoomStencil::RectSpace,
            RoomStencil::LSpace,
            RoomStencil::TSpace,
        ]
        .into_iter()
        .enumerate()
        {
            let sid = project
                .add_room_stencil(
                    stencil,
                    Point::new(20.0 + idx as f64 * 8.0, 0.0),
                    4.0,
                    3.0,
                    stencil.default_name(),
                )
                .unwrap();
            let space = project.rooms.iter().find(|r| r.id == sid).unwrap();
            assert!(space.wall_ids.is_empty());
            assert!(space.frozen_outline.is_some());
            assert!(project.room_area(space).unwrap() >= 6.0);
        }
        // Wall-less spaces must not add any walls.
        assert_eq!(project.walls.len(), walls_before);
    }
}
