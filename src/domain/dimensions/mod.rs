//! Persistent associative dimensions: internal room dimensions, external
//! dimensions, aligned dimensions (any angle), angular dimensions and
//! automatic opening dimension chains (#53), each editable with custom
//! override text and live-linked to walls/rooms/openings. Listening
//! dimensions (T-12) take a typed value and move what they measure, and
//! can be locked or chained in equal parts (`EQ`).

pub mod chains;
pub mod listening;

#[cfg(test)]
mod tests;

use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use super::{
    annotations::centimetres,
    drawing::{angle_of, point_at_angle},
    geometry::{EPSILON, Point},
    model::Project,
};

fn default_true() -> bool {
    true
}

/// An endpoint that can follow a wall, opening, column/fixture, CAD vertex, or structural axis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "anchor", rename_all = "snake_case")]
pub enum DimensionAnchor {
    Point {
        x: f64,
        y: f64,
    },
    WallStart {
        wall_id: u64,
    },
    WallEnd {
        wall_id: u64,
    },
    OpeningLeft {
        opening_id: u64,
    },
    OpeningRight {
        opening_id: u64,
    },
    /// Associative anchor pinned to a column or fixture centre.
    FixtureCenter {
        fixture_id: u64,
    },
    /// Associative anchor pinned to a 2D CAD drawing handle/vertex.
    DrawingVertex {
        drawing_id: u64,
        index: usize,
    },
    /// Associative anchor pinned to a structural axis start or end (2.9).
    StructuralAxis {
        axis_id: u64,
        at_end: bool,
    },
}

impl DimensionAnchor {
    #[allow(dead_code)]
    pub fn from_point(p: Point) -> Self {
        Self::Point { x: p.x, y: p.y }
    }

    pub fn resolve(self, project: &Project) -> Option<Point> {
        match self {
            DimensionAnchor::Point { x, y } => Some(Point::new(x, y)),
            DimensionAnchor::WallStart { wall_id } => project
                .walls
                .iter()
                .find(|w| w.id == wall_id)
                .map(|w| w.start),
            DimensionAnchor::WallEnd { wall_id } => project
                .walls
                .iter()
                .find(|w| w.id == wall_id)
                .map(|w| w.end),
            DimensionAnchor::OpeningLeft { opening_id }
            | DimensionAnchor::OpeningRight { opening_id } => {
                let op = project.openings.iter().find(|o| o.id == opening_id)?;
                let wall = project.walls.iter().find(|w| w.id == op.wall_id)?;
                let dir = wall.end.minus(wall.start).normalized()?;
                let center = wall.start.lerp(wall.end, op.t);
                let half = op.width() * 0.5;
                let sign = if matches!(self, DimensionAnchor::OpeningLeft { .. }) {
                    -1.0
                } else {
                    1.0
                };
                Some(center.translated(dir.scaled(sign * half)))
            }
            DimensionAnchor::FixtureCenter { fixture_id } => project
                .fixtures
                .iter()
                .find(|f| f.id == fixture_id)
                .map(|f| f.center),
            DimensionAnchor::DrawingVertex { drawing_id, index } => project
                .drawings
                .iter()
                .find(|d| d.id == drawing_id)
                .and_then(|d| d.shape.key_points().get(index).copied()),
            DimensionAnchor::StructuralAxis { axis_id, at_end } => project
                .structural_axes
                .iter()
                .find(|a| a.id == axis_id)
                .map(|a| if at_end { a.end } else { a.start }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DimensionKind {
    /// Clear internal span of a room (discounts half wall thickness on each side).
    Internal {
        room_id: u64,
        horizontal: bool,
        offset: f64,
    },
    /// External linear dimension between two anchors.
    External {
        a: DimensionAnchor,
        b: DimensionAnchor,
        offset: f64,
    },
    /// Dimension parallel to the line joining `a` and `b` at any angle.
    Aligned {
        a: DimensionAnchor,
        b: DimensionAnchor,
        offset: f64,
    },
    /// Angle in degrees between `vertex -> ray_a` and `vertex -> ray_b`.
    Angular {
        vertex: DimensionAnchor,
        ray_a: DimensionAnchor,
        ray_b: DimensionAnchor,
        radius: f64,
    },
    /// Radial dimension (`R`) from an arc/circle center to its rim.
    Radial {
        center: DimensionAnchor,
        radius_point: DimensionAnchor,
    },
    /// Diameter dimension (`Ø`) spanning both sides of a circle/arc through `center`.
    Diameter {
        center: DimensionAnchor,
        radius_point: DimensionAnchor,
    },
    /// Baseline / ordinate reference dimension measuring from `datum` to `target` along X or Y.
    Baseline {
        datum: DimensionAnchor,
        target: DimensionAnchor,
        horizontal: bool,
        offset: f64,
    },
}

impl DimensionKind {
    pub fn label(&self) -> &'static str {
        match self {
            DimensionKind::Internal { .. } => "Interna",
            DimensionKind::External { .. } => "Externa",
            DimensionKind::Aligned { .. } => "Alinhada",
            DimensionKind::Angular { .. } => "Angular",
            DimensionKind::Radial { .. } => "Raio (R)",
            DimensionKind::Diameter { .. } => "Diâmetro (Ø)",
            DimensionKind::Baseline { .. } => "Referência",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DimensionEntity {
    pub id: u64,
    pub kind: DimensionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_text: Option<String>,
    #[serde(default = "default_true")]
    pub visible: bool,
    /// The value (metres) a locked dimension keeps through every edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<f64>,
    /// The `EQ` chain this dimension belongs to: its parts stay equal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq_group: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ResolvedDimension {
    Linear {
        p1: Point,
        p2: Point,
        dim_p1: Point,
        dim_p2: Point,
        value_m: f64,
        label: String,
    },
    Angular {
        vertex: Point,
        ray_a: Point,
        ray_b: Point,
        start_angle: f64,
        sweep: f64,
        radius: f64,
        angle_deg: f64,
        label: String,
    },
    Radial {
        center: Point,
        rim: Point,
        opposite: Option<Point>,
        radius_m: f64,
        is_diameter: bool,
        label: String,
    },
}

impl ResolvedDimension {
    pub fn label(&self) -> &str {
        match self {
            ResolvedDimension::Linear { label, .. }
            | ResolvedDimension::Angular { label, .. }
            | ResolvedDimension::Radial { label, .. } => label,
        }
    }

    pub fn arc_points(&self, steps: usize) -> Vec<Point> {
        let ResolvedDimension::Angular {
            vertex,
            start_angle,
            sweep,
            radius,
            ..
        } = self
        else {
            return Vec::new();
        };
        let n = steps.max(4);
        (0..=n)
            .map(|i| {
                let angle = start_angle + sweep * (i as f64 / n as f64);
                point_at_angle(*vertex, *radius, angle)
            })
            .collect()
    }
}

fn format_degrees(deg: f64) -> String {
    if (deg - deg.round()).abs() < 0.05 {
        format!("{:.0}°", deg.round())
    } else {
        format!("{deg:.1}°").replace('.', ",")
    }
}

impl Project {
    pub fn add_dimension(&mut self, kind: DimensionKind) -> Result<u64, String> {
        let probe = DimensionEntity {
            id: 0,
            kind,
            override_text: None,
            visible: true,
            locked: None,
            eq_group: None,
        };
        if self.resolve_dimension(&probe).is_none() {
            return Err(
                "Os pontos de referência da cota são inválidos ou coincidentes.".to_owned(),
            );
        }
        let id = self.dimensions.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        self.dimensions.push(DimensionEntity {
            id,
            kind,
            override_text: None,
            visible: true,
            locked: None,
            eq_group: None,
        });
        Ok(id)
    }

    pub fn add_wall_aligned_dimension(&mut self, wall_id: u64, offset: f64) -> Result<u64, String> {
        if !self.walls.iter().any(|w| w.id == wall_id) {
            return Err("Parede não encontrada.".to_owned());
        }
        self.add_dimension(DimensionKind::Aligned {
            a: DimensionAnchor::WallStart { wall_id },
            b: DimensionAnchor::WallEnd { wall_id },
            offset,
        })
    }

    pub fn update_dimension_override(
        &mut self,
        id: u64,
        text: Option<String>,
    ) -> Result<(), String> {
        let dim = self
            .dimensions
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or("Cota não encontrada.")?;
        dim.override_text = text.and_then(|t| {
            let trimmed = t.trim().to_owned();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        Ok(())
    }

    pub fn update_dimension_offset(&mut self, id: u64, offset: f64) -> Result<(), String> {
        if !offset.is_finite() {
            return Err("Deslocamento inválido.".to_owned());
        }
        let dim = self
            .dimensions
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or("Cota não encontrada.")?;
        match &mut dim.kind {
            DimensionKind::Internal { offset: slot, .. }
            | DimensionKind::External { offset: slot, .. }
            | DimensionKind::Aligned { offset: slot, .. }
            | DimensionKind::Baseline { offset: slot, .. } => *slot = offset,
            DimensionKind::Angular { radius, .. } => *radius = offset.abs().max(0.25),
            DimensionKind::Radial { .. } | DimensionKind::Diameter { .. } => {}
        }
        Ok(())
    }

    /// Adds a radial (`R`) or diameter (`Ø`) dimension to a circle/arc drawing or curved wall.
    pub fn add_drawing_radial_dimension(
        &mut self,
        drawing_id: u64,
        is_diameter: bool,
    ) -> Result<u64, String> {
        let drawing = self
            .drawings
            .iter()
            .find(|d| d.id == drawing_id)
            .ok_or("Desenho não encontrado.")?;
        let (center_pt, rim_pt) = match &drawing.shape {
            super::drawing::Shape::Circle { center, radius } => (
                DimensionAnchor::DrawingVertex {
                    drawing_id,
                    index: 0,
                },
                DimensionAnchor::from_point(Point::new(center.x + radius, center.y)),
            ),
            super::drawing::Shape::Arc {
                center,
                radius,
                start,
                sweep,
            } => (
                DimensionAnchor::DrawingVertex {
                    drawing_id,
                    index: 0,
                },
                DimensionAnchor::from_point(point_at_angle(*center, *radius, start + sweep * 0.5)),
            ),
            _ => return Err("Selecione um círculo ou arco para cotar raio/diâmetro.".to_owned()),
        };
        let kind = if is_diameter {
            DimensionKind::Diameter {
                center: center_pt,
                radius_point: rim_pt,
            }
        } else {
            DimensionKind::Radial {
                center: center_pt,
                radius_point: rim_pt,
            }
        };
        self.add_dimension(kind)
    }

    /// Adds a continuous chained sequence of aligned dimensions connecting consecutive `anchors`.
    #[allow(dead_code)]
    pub fn add_continuous_chain(
        &mut self,
        anchors: &[DimensionAnchor],
        offset: f64,
    ) -> Result<Vec<u64>, String> {
        if anchors.len() < 2 {
            return Err("Informe ao menos 2 pontos para criar uma cadeia contínua.".to_owned());
        }
        let mut ids = Vec::new();
        for pair in anchors.windows(2) {
            if let Ok(id) = self.add_dimension(DimensionKind::Aligned {
                a: pair[0],
                b: pair[1],
                offset,
            }) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Err("Nenhum segmento válido para a cadeia contínua.".to_owned());
        }
        Ok(ids)
    }

    /// Adds stacked baseline/ordinate reference dimensions from a common `datum` to each target.
    #[allow(dead_code)]
    pub fn add_baseline_chain(
        &mut self,
        datum: DimensionAnchor,
        targets: &[DimensionAnchor],
        horizontal: bool,
        base_offset: f64,
        step_offset: f64,
    ) -> Result<Vec<u64>, String> {
        if targets.is_empty() {
            return Err("Informe ao menos um ponto alvo para a cota de referência.".to_owned());
        }
        let mut ids = Vec::new();
        for (idx, &target) in targets.iter().enumerate() {
            let off = base_offset + step_offset * idx as f64;
            if let Ok(id) = self.add_dimension(DimensionKind::Baseline {
                datum,
                target,
                horizontal,
                offset: off,
            }) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Err("Nenhuma cota de referência válida foi criada.".to_owned());
        }
        Ok(ids)
    }

    pub fn delete_dimension(&mut self, id: u64) -> bool {
        let before = self.dimensions.len();
        self.dimensions.retain(|d| d.id != id);
        self.dimensions.len() < before
    }

    /// Generates associative internal horizontal & vertical dimensions for all
    /// rooms that do not already have them; returns how many were added.
    pub fn generate_room_internal_dimensions(&mut self) -> usize {
        let room_ids: Vec<u64> = self.rooms.iter().map(|r| r.id).collect();
        let mut added = 0;
        for room_id in room_ids {
            for horizontal in [true, false] {
                let exists = self.dimensions.iter().any(|d| {
                    matches!(
                        d.kind,
                        DimensionKind::Internal {
                            room_id: rid,
                            horizontal: h,
                            ..
                        } if rid == room_id && h == horizontal
                    )
                });
                if !exists
                    && self
                        .add_dimension(DimensionKind::Internal {
                            room_id,
                            horizontal,
                            offset: 0.0,
                        })
                        .is_ok()
                {
                    added += 1;
                }
            }
        }
        added
    }

    /// Resolves a persistent associative dimension against current live geometry.
    pub fn resolve_dimension(&self, dim: &DimensionEntity) -> Option<ResolvedDimension> {
        match dim.kind {
            DimensionKind::Internal {
                room_id,
                horizontal,
                offset,
            } => {
                let room = self.rooms.iter().find(|r| r.id == room_id)?;
                let (min, max) = self.room_bounds(room)?;
                let half_t = room
                    .wall_ids
                    .first()
                    .and_then(|wid| self.walls.iter().find(|w| w.id == *wid))
                    .map(|w| w.thickness() * 0.5)
                    .unwrap_or(self.masonry.thickness() * 0.5);
                let (p1, p2) = if horizontal {
                    let y = (min.y + max.y) * 0.5 + offset;
                    (Point::new(min.x + half_t, y), Point::new(max.x - half_t, y))
                } else {
                    let x = (min.x + max.x) * 0.5 + offset;
                    (Point::new(x, min.y + half_t), Point::new(x, max.y - half_t))
                };
                let value_m = p1.distance(p2);
                if value_m <= 0.05 {
                    return None;
                }
                let label = dim
                    .override_text
                    .clone()
                    .unwrap_or_else(|| centimetres(value_m));
                Some(ResolvedDimension::Linear {
                    p1,
                    p2,
                    dim_p1: p1,
                    dim_p2: p2,
                    value_m,
                    label,
                })
            }
            DimensionKind::External { a, b, offset } | DimensionKind::Aligned { a, b, offset } => {
                let p1 = a.resolve(self)?;
                let p2 = b.resolve(self)?;
                let dir = p2.minus(p1).normalized()?;
                let value_m = p1.distance(p2);
                if value_m <= EPSILON {
                    return None;
                }
                let normal = Point::new(-dir.y, dir.x).scaled(offset);
                let dim_p1 = p1.translated(normal);
                let dim_p2 = p2.translated(normal);
                let label = dim
                    .override_text
                    .clone()
                    .unwrap_or_else(|| centimetres(value_m));
                Some(ResolvedDimension::Linear {
                    p1,
                    p2,
                    dim_p1,
                    dim_p2,
                    value_m,
                    label,
                })
            }
            DimensionKind::Angular {
                vertex,
                ray_a,
                ray_b,
                radius,
            } => {
                let v = vertex.resolve(self)?;
                let a = ray_a.resolve(self)?;
                let b = ray_b.resolve(self)?;
                if v.distance(a) <= EPSILON || v.distance(b) <= EPSILON || radius <= 0.05 {
                    return None;
                }
                let start_angle = angle_of(v, a);
                let end_angle = angle_of(v, b);
                let mut sweep = (end_angle - start_angle).rem_euclid(TAU);
                if sweep > std::f64::consts::PI {
                    sweep -= TAU;
                }
                let angle_deg = sweep.abs().to_degrees();
                if angle_deg <= 0.1 {
                    return None;
                }
                let label = dim
                    .override_text
                    .clone()
                    .unwrap_or_else(|| format_degrees(angle_deg));
                Some(ResolvedDimension::Angular {
                    vertex: v,
                    ray_a: a,
                    ray_b: b,
                    start_angle,
                    sweep,
                    radius,
                    angle_deg,
                    label,
                })
            }
            DimensionKind::Radial {
                center,
                radius_point,
            } => {
                let c = center.resolve(self)?;
                let rim = radius_point.resolve(self)?;
                let radius_m = c.distance(rim);
                if radius_m <= EPSILON {
                    return None;
                }
                let label = dim
                    .override_text
                    .clone()
                    .unwrap_or_else(|| format!("R {}", self.units.format_length(radius_m)));
                Some(ResolvedDimension::Radial {
                    center: c,
                    rim,
                    opposite: None,
                    radius_m,
                    is_diameter: false,
                    label,
                })
            }
            DimensionKind::Diameter {
                center,
                radius_point,
            } => {
                let c = center.resolve(self)?;
                let rim = radius_point.resolve(self)?;
                let radius_m = c.distance(rim);
                if radius_m <= EPSILON {
                    return None;
                }
                let opp = Point::new(2.0 * c.x - rim.x, 2.0 * c.y - rim.y);
                let label = dim
                    .override_text
                    .clone()
                    .unwrap_or_else(|| format!("Ø {}", self.units.format_length(radius_m * 2.0)));
                Some(ResolvedDimension::Radial {
                    center: c,
                    rim,
                    opposite: Some(opp),
                    radius_m,
                    is_diameter: true,
                    label,
                })
            }
            DimensionKind::Baseline {
                datum,
                target,
                horizontal,
                offset,
            } => {
                let p_datum = datum.resolve(self)?;
                let p_target = target.resolve(self)?;
                let (p1, p2, dim_p1, dim_p2, value_m) = if horizontal {
                    let dx = (p_target.x - p_datum.x).abs();
                    if dx <= EPSILON {
                        return None;
                    }
                    let y_line = p_datum.y + offset;
                    (
                        p_datum,
                        p_target,
                        Point::new(p_datum.x, y_line),
                        Point::new(p_target.x, y_line),
                        dx,
                    )
                } else {
                    let dy = (p_target.y - p_datum.y).abs();
                    if dy <= EPSILON {
                        return None;
                    }
                    let x_line = p_datum.x + offset;
                    (
                        p_datum,
                        p_target,
                        Point::new(x_line, p_datum.y),
                        Point::new(x_line, p_target.y),
                        dy,
                    )
                };
                let label = dim
                    .override_text
                    .clone()
                    .unwrap_or_else(|| centimetres(value_m));
                Some(ResolvedDimension::Linear {
                    p1,
                    p2,
                    dim_p1,
                    dim_p2,
                    value_m,
                    label,
                })
            }
        }
    }
}
