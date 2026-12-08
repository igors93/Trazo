//! Listening dimensions (T-12): the dimensions tied to what is selected,
//! a typed value that moves what the dimension measures (the other side
//! stays where it is), and the locks (`Lock`) and equalities (`EQ`) that
//! every later edit keeps.
//!
//! A dimension side follows a wall or an opening. Moving that side moves
//! the element the way a builder expects: a partition measured across is
//! carried whole (the walls joined to it stretch), a wall measured along
//! its length grows at that end (carrying the walls that meet it there),
//! and a door or window slides along its wall.

use serde::{Deserialize, Serialize};

use super::{DimensionAnchor, DimensionKind, ResolvedDimension};
use crate::domain::{
    element::Element,
    geometry::{JOIN_TOLERANCE, Point, format_meters},
    model::Project,
};

/// Two values closer than this (half a millimetre) are the same.
const VALUE_TOLERANCE: f64 = 5e-4;
/// Below this sine a wall runs along the dimension (about 3°).
const PARALLEL_SINE: f64 = 0.05;
/// How many rounds of adjustments the locks and equalities may take.
const MAX_PASSES: usize = 8;
/// The values a dimension may be given, in metres.
const MIN_VALUE: f64 = 0.05;
const MAX_VALUE: f64 = 1000.0;

/// Which side of a dimension moves when its value is typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimensionEnd {
    /// The second side, unless it is a loose point; then the first.
    #[default]
    Auto,
    First,
    Second,
}

/// The element a dimension side follows, if any.
pub fn anchor_element(anchor: DimensionAnchor) -> Option<Element> {
    match anchor {
        DimensionAnchor::Point { .. } | DimensionAnchor::StructuralAxis { .. } => None,
        DimensionAnchor::WallStart { wall_id } | DimensionAnchor::WallEnd { wall_id } => {
            Some(Element::Wall(wall_id))
        }
        DimensionAnchor::OpeningLeft { opening_id }
        | DimensionAnchor::OpeningRight { opening_id } => Some(Element::Opening(opening_id)),
        DimensionAnchor::FixtureCenter { fixture_id } => Some(Element::Fixture(fixture_id)),
        DimensionAnchor::DrawingVertex { drawing_id, .. } => Some(Element::Drawing(drawing_id)),
    }
}

fn linear_anchors(kind: &DimensionKind) -> Option<(DimensionAnchor, DimensionAnchor)> {
    match *kind {
        DimensionKind::External { a, b, .. } | DimensionKind::Aligned { a, b, .. } => Some((a, b)),
        _ => None,
    }
}

fn across(direction: Point, other: Point) -> f64 {
    direction.cross(other).abs()
}

impl Project {
    /// The dimensions that measure any of `elements`: those with a side on
    /// a selected wall or opening (or on an opening of a selected wall),
    /// and the clear spans of selected rooms or rooms of selected walls.
    pub fn dimensions_of(&self, elements: &[Element]) -> Vec<u64> {
        let selected_walls: Vec<u64> = elements
            .iter()
            .filter_map(|element| match element {
                Element::Wall(id) => Some(*id),
                _ => None,
            })
            .collect();
        let touches = |anchor: DimensionAnchor| match anchor_element(anchor) {
            Some(Element::Opening(id)) => {
                elements.contains(&Element::Opening(id))
                    || self.openings.iter().any(|opening| {
                        opening.id == id && selected_walls.contains(&opening.wall_id)
                    })
            }
            Some(element) => elements.contains(&element),
            None => false,
        };
        self.dimensions
            .iter()
            .filter(|dim| match dim.kind {
                DimensionKind::Internal { room_id, .. } => {
                    elements.contains(&Element::Room(room_id))
                        || self.rooms.iter().any(|room| {
                            room.id == room_id
                                && room.wall_ids.iter().any(|id| selected_walls.contains(id))
                        })
                }
                DimensionKind::External { a, b, .. } | DimensionKind::Aligned { a, b, .. } => {
                    touches(a) || touches(b)
                }
                DimensionKind::Angular {
                    vertex,
                    ray_a,
                    ray_b,
                    ..
                } => touches(vertex) || touches(ray_a) || touches(ray_b),
                DimensionKind::Radial {
                    center,
                    radius_point,
                }
                | DimensionKind::Diameter {
                    center,
                    radius_point,
                } => touches(center) || touches(radius_point),
                DimensionKind::Baseline { datum, target, .. } => touches(datum) || touches(target),
            })
            .map(|dim| dim.id)
            .collect()
    }

    /// The measured length of a linear dimension, in metres.
    pub fn dimension_value(&self, id: u64) -> Option<f64> {
        let dim = self.dimensions.iter().find(|dim| dim.id == id)?;
        match self.resolve_dimension(dim)? {
            ResolvedDimension::Linear { value_m, .. } => Some(value_m),
            ResolvedDimension::Angular { .. } | ResolvedDimension::Radial { .. } => None,
        }
    }

    fn dimension_ends(&self, id: u64) -> Option<(Point, Point)> {
        let dim = self.dimensions.iter().find(|dim| dim.id == id)?;
        match self.resolve_dimension(dim)? {
            ResolvedDimension::Linear { p1, p2, .. } => Some((p1, p2)),
            ResolvedDimension::Angular { .. } | ResolvedDimension::Radial { .. } => None,
        }
    }

    fn anchor_movable(&self, anchor: DimensionAnchor) -> bool {
        anchor_element(anchor).is_some_and(|element| self.element_exists(element))
    }

    /// Moves what a dimension side follows by `delta`.
    fn move_dimension_side(&mut self, anchor: DimensionAnchor, delta: Point) -> Result<(), String> {
        if delta.length() <= VALUE_TOLERANCE * 0.1 {
            return Ok(());
        }
        match anchor {
            DimensionAnchor::Point { .. }
            | DimensionAnchor::FixtureCenter { .. }
            | DimensionAnchor::DrawingVertex { .. }
            | DimensionAnchor::StructuralAxis { .. } => Err(
                "Esse lado da cota não está vinculado a uma parede ou abertura móvel.".to_owned(),
            ),
            DimensionAnchor::WallStart { wall_id } | DimensionAnchor::WallEnd { wall_id } => {
                let wall = self
                    .walls
                    .iter()
                    .find(|wall| wall.id == wall_id)
                    .ok_or("A parede da cota não existe mais.")?;
                let corner = if matches!(anchor, DimensionAnchor::WallStart { .. }) {
                    wall.start
                } else {
                    wall.end
                };
                let along = wall
                    .end
                    .minus(wall.start)
                    .normalized()
                    .ok_or("Parede sem comprimento.")?;
                let step = delta.normalized().unwrap_or(along);
                if across(along, step) < PARALLEL_SINE {
                    // Along the wall: it grows or shrinks at that end. The
                    // walls meeting it there are carried whole, so they stay
                    // straight and the joints hold.
                    let carried: Vec<Element> = self
                        .walls
                        .iter()
                        .filter(|other| {
                            other.id != wall_id
                                && (other.start.near(corner, JOIN_TOLERANCE)
                                    || other.end.near(corner, JOIN_TOLERANCE))
                                && other
                                    .end
                                    .minus(other.start)
                                    .normalized()
                                    .is_some_and(|dir| across(along, dir) >= PARALLEL_SINE)
                        })
                        .map(|other| Element::Wall(other.id))
                        .collect();
                    if carried.is_empty() {
                        self.move_wall_corner(corner, corner.translated(delta))
                    } else {
                        self.move_elements(&carried, delta)
                    }
                } else {
                    // Across the wall: the whole wall moves, the walls joined
                    // to it stretch to follow.
                    self.move_elements(&[Element::Wall(wall_id)], delta)
                }
            }
            DimensionAnchor::OpeningLeft { opening_id }
            | DimensionAnchor::OpeningRight { opening_id } => {
                let opening = self
                    .openings
                    .iter()
                    .find(|opening| opening.id == opening_id)
                    .ok_or("A abertura da cota não existe mais.")?;
                let wall = self
                    .walls
                    .iter()
                    .find(|wall| wall.id == opening.wall_id)
                    .ok_or("A parede da abertura não existe mais.")?;
                let along = wall
                    .end
                    .minus(wall.start)
                    .normalized()
                    .ok_or("Parede sem comprimento.")?;
                let shift = delta.dot(along);
                let length = wall.length();
                let target_t = opening.t + shift / length;
                let center = wall.start.lerp(wall.end, opening.t);
                if !self.move_opening_along_wall(opening_id, center.translated(along.scaled(shift)))
                {
                    return Err("A abertura não cabe nessa posição da parede.".to_owned());
                }
                let moved = self
                    .openings
                    .iter()
                    .find(|opening| opening.id == opening_id)
                    .map(|opening| opening.t)
                    .unwrap_or(target_t);
                if ((moved - target_t) * length).abs() > VALUE_TOLERANCE * 2.0 {
                    return Err(
                        "A abertura encostaria na ponta da parede ou em outra abertura.".to_owned(),
                    );
                }
                Ok(())
            }
        }
    }

    /// Types `value_m` into dimension `id`: the side given by `end` moves,
    /// the other stays. A locked dimension or one in an `EQ` chain refuses.
    pub fn set_dimension_value(
        &mut self,
        id: u64,
        value_m: f64,
        end: DimensionEnd,
    ) -> Result<(), String> {
        if !value_m.is_finite() || !(MIN_VALUE..=MAX_VALUE).contains(&value_m) {
            return Err("A cota deve ficar entre 0,05 m e 1.000 m.".to_owned());
        }
        let dim = self
            .dimensions
            .iter()
            .find(|dim| dim.id == id)
            .ok_or("Cota não encontrada.")?
            .clone();
        if let Some(locked) = dim.locked {
            return Err(format!(
                "A cota está travada em {}; destrave-a para mudar o valor.",
                format_meters(locked)
            ));
        }
        if dim.eq_group.is_some() {
            return Err(
                "A cota faz parte de uma cadeia EQ (partes iguais); tire a igualdade para digitar um valor."
                    .to_owned(),
            );
        }
        let Some(ResolvedDimension::Linear {
            p1,
            p2,
            value_m: current,
            ..
        }) = self.resolve_dimension(&dim)
        else {
            return Err(
                "Só cotas lineares aceitam um valor digitado; gire a parede para mudar um ângulo."
                    .to_owned(),
            );
        };
        let change = value_m - current;
        if change.abs() <= VALUE_TOLERANCE {
            return Ok(());
        }
        let mut tx = self.clone();
        match dim.kind {
            DimensionKind::Internal {
                room_id,
                horizontal,
                ..
            } => tx.stretch_room_span(room_id, horizontal, change, end)?,
            DimensionKind::External { a, b, .. } | DimensionKind::Aligned { a, b, .. } => {
                let dir = p2.minus(p1).normalized().ok_or("Cota sem comprimento.")?;
                let second = match end {
                    DimensionEnd::Second => true,
                    DimensionEnd::First => false,
                    DimensionEnd::Auto => tx.anchor_movable(b) || !tx.anchor_movable(a),
                };
                if second {
                    tx.move_dimension_side(b, dir.scaled(change))?;
                } else {
                    tx.move_dimension_side(a, dir.scaled(-change))?;
                }
            }
            DimensionKind::Angular { .. }
            | DimensionKind::Radial { .. }
            | DimensionKind::Diameter { .. }
            | DimensionKind::Baseline { .. } => {}
        }
        let reached = tx.dimension_value(id).unwrap_or(current);
        if (reached - value_m).abs() > VALUE_TOLERANCE * 3.0 {
            return Err(format!(
                "A cota só chegaria a {}; o que ela mede está preso por outra parede ou abertura.",
                format_meters(reached)
            ));
        }
        *self = tx;
        Ok(())
    }

    /// Widens or narrows a room's clear span by moving its walls on one side.
    fn stretch_room_span(
        &mut self,
        room_id: u64,
        horizontal: bool,
        change: f64,
        end: DimensionEnd,
    ) -> Result<(), String> {
        let room = self
            .rooms
            .iter()
            .find(|room| room.id == room_id)
            .ok_or("Cômodo não encontrado.")?;
        let (min, max) = self.room_bounds(room).ok_or("Cômodo sem contorno.")?;
        let far = !matches!(end, DimensionEnd::First);
        let (edge, axis) = match (horizontal, far) {
            (true, true) => (max.x, Point::new(1.0, 0.0)),
            (true, false) => (min.x, Point::new(-1.0, 0.0)),
            (false, true) => (max.y, Point::new(0.0, 1.0)),
            (false, false) => (min.y, Point::new(0.0, -1.0)),
        };
        let side: Vec<Element> = room
            .wall_ids
            .iter()
            .filter_map(|id| self.walls.iter().find(|wall| wall.id == *id))
            .filter(|wall| {
                let Some(dir) = wall.end.minus(wall.start).normalized() else {
                    return false;
                };
                let mid = wall.start.midpoint(wall.end);
                let at = if horizontal { mid.x } else { mid.y };
                across(axis, dir) >= 1.0 - PARALLEL_SINE
                    && (at - edge).abs() <= wall.thickness() + JOIN_TOLERANCE
            })
            .map(|wall| Element::Wall(wall.id))
            .collect();
        if side.is_empty() {
            return Err("Não achei a parede desse lado do cômodo para mover.".to_owned());
        }
        self.move_elements(&side, axis.scaled(change))
    }

    /// Locks dimension `id` at its current value (`true`) or frees it.
    pub fn set_dimension_locked(&mut self, id: u64, locked: bool) -> Result<(), String> {
        let value = self.dimension_value(id);
        let dim = self
            .dimensions
            .iter_mut()
            .find(|dim| dim.id == id)
            .ok_or("Cota não encontrada.")?;
        dim.locked = if locked {
            Some(value.ok_or("Só cotas lineares podem ser travadas.")?)
        } else {
            None
        };
        Ok(())
    }

    /// Makes the dimensions `ids` (two or more, end to end along one line)
    /// an `EQ` chain: the inner references move so every part is equal,
    /// now and after every later edit. Returns the chain's number.
    pub fn set_dimensions_equal(&mut self, ids: &[u64]) -> Result<u64, String> {
        let mut unique: Vec<u64> = ids.to_vec();
        unique.sort_unstable();
        unique.dedup();
        if unique.len() < 2 {
            return Err("Escolha duas ou mais cotas em sequência para igualar.".to_owned());
        }
        for id in &unique {
            let dim = self
                .dimensions
                .iter()
                .find(|dim| dim.id == *id)
                .ok_or(format!("Cota {id} não encontrada."))?;
            if linear_anchors(&dim.kind).is_none() {
                return Err(format!(
                    "A cota {id} não liga dois pontos; use cotas externas ou alinhadas."
                ));
            }
            if dim.locked.is_some() {
                return Err(format!(
                    "A cota {id} está travada; destrave-a antes de igualar."
                ));
            }
        }
        self.chain_order(&unique)?;
        let group = self
            .dimensions
            .iter()
            .filter_map(|dim| dim.eq_group)
            .max()
            .unwrap_or(0)
            + 1;
        let mut tx = self.clone();
        for dim in tx
            .dimensions
            .iter_mut()
            .filter(|dim| unique.contains(&dim.id))
        {
            dim.eq_group = Some(group);
        }
        tx.equalize_chain(group)?;
        *self = tx;
        Ok(group)
    }

    /// Takes dimension `id`'s whole `EQ` chain apart; returns how many
    /// dimensions were in it.
    pub fn clear_dimension_equality(&mut self, id: u64) -> Result<usize, String> {
        let group = self
            .dimensions
            .iter()
            .find(|dim| dim.id == id)
            .ok_or("Cota não encontrada.")?
            .eq_group
            .ok_or("A cota não está numa cadeia EQ.")?;
        let mut count = 0;
        for dim in self
            .dimensions
            .iter_mut()
            .filter(|dim| dim.eq_group == Some(group))
        {
            dim.eq_group = None;
            count += 1;
        }
        Ok(count)
    }

    /// The chain's dimensions in order along their line, with the line's
    /// direction; refuses dimensions that do not follow one another.
    fn chain_order(&self, ids: &[u64]) -> Result<(Vec<u64>, Point), String> {
        let mut parts: Vec<(u64, Point, Point)> = Vec::new();
        for id in ids {
            let (p1, p2) = self
                .dimension_ends(*id)
                .ok_or(format!("A cota {id} não pode ser medida agora."))?;
            parts.push((*id, p1, p2));
        }
        let dir = parts
            .first()
            .and_then(|(_, p1, p2)| p2.minus(*p1).normalized())
            .ok_or("Cota sem comprimento.")?;
        let origin = parts[0].1;
        let along = |p: Point| p.minus(origin).dot(dir);
        for (id, p1, p2) in &parts {
            let own = p2.minus(*p1).normalized().ok_or("Cota sem comprimento.")?;
            if across(dir, own) >= PARALLEL_SINE {
                return Err(format!("A cota {id} não está na mesma linha das outras."));
            }
        }
        let mut spans: Vec<(u64, f64, f64)> = parts
            .iter()
            .map(|(id, p1, p2)| {
                let (a, b) = (along(*p1), along(*p2));
                (*id, a.min(b), a.max(b))
            })
            .collect();
        spans.sort_by(|a, b| a.1.total_cmp(&b.1));
        for pair in spans.windows(2) {
            if (pair[0].2 - pair[1].1).abs() > JOIN_TOLERANCE * 2.0 {
                return Err(format!(
                    "As cotas {} e {} não se encostam; uma cadeia EQ vai de ponta a ponta.",
                    pair[0].0, pair[1].0
                ));
            }
        }
        Ok((spans.into_iter().map(|(id, ..)| id).collect(), dir))
    }

    fn chain_is_equal(&self, group: u64) -> bool {
        let values: Vec<f64> = self
            .dimensions
            .iter()
            .filter(|dim| dim.eq_group == Some(group))
            .filter_map(|dim| self.dimension_value(dim.id))
            .collect();
        values
            .iter()
            .all(|value| (value - values[0]).abs() <= VALUE_TOLERANCE * 2.0)
    }

    /// Moves the inner references of chain `group` so its parts are equal,
    /// keeping the two outer references where they are.
    fn equalize_chain(&mut self, group: u64) -> Result<(), String> {
        let ids: Vec<u64> = self
            .dimensions
            .iter()
            .filter(|dim| dim.eq_group == Some(group))
            .map(|dim| dim.id)
            .collect();
        for _ in 0..MAX_PASSES {
            if self.chain_is_equal(group) {
                return Ok(());
            }
            let (order, dir) = self.chain_order(&ids)?;
            let count = order.len();
            // Each part's side nearer the chain's start and farther from it.
            let mut sides: Vec<(DimensionAnchor, Point, DimensionAnchor, Point)> = Vec::new();
            for id in &order {
                let dim = self
                    .dimensions
                    .iter()
                    .find(|dim| dim.id == *id)
                    .ok_or("Cota não encontrada.")?;
                let (a, b) = linear_anchors(&dim.kind).ok_or("Cota sem pontas.")?;
                let (p1, p2) = self.dimension_ends(*id).ok_or("Cota sem pontas.")?;
                if p2.minus(p1).dot(dir) >= 0.0 {
                    sides.push((a, p1, b, p2));
                } else {
                    sides.push((b, p2, a, p1));
                }
            }
            let start = sides[0].1;
            let total = sides[count - 1].3.minus(start).dot(dir);
            let step = total / count as f64;
            for index in 1..count {
                // The reference between part index-1 and part index.
                let (near_anchor, near_point) = (sides[index - 1].2, sides[index - 1].3);
                let (far_anchor, _) = (sides[index].0, sides[index].1);
                let target = step * index as f64;
                let shift = target - near_point.minus(start).dot(dir);
                if shift.abs() <= VALUE_TOLERANCE * 0.5 {
                    continue;
                }
                let anchor = if self.anchor_movable(near_anchor) {
                    near_anchor
                } else {
                    far_anchor
                };
                self.move_dimension_side(anchor, dir.scaled(shift))?;
                break;
            }
        }
        if self.chain_is_equal(group) {
            Ok(())
        } else {
            Err("As partes da cadeia EQ não conseguem ficar iguais.".to_owned())
        }
    }

    /// Whether any dimension is locked or in an `EQ` chain.
    pub fn dimension_rules_active(&self) -> bool {
        self.dimensions
            .iter()
            .any(|dim| dim.locked.is_some() || dim.eq_group.is_some())
    }

    /// The first lock or `EQ` chain that does not hold, as a message.
    fn broken_dimension_rule(&self) -> Option<String> {
        for dim in &self.dimensions {
            if let (Some(locked), Some(value)) = (dim.locked, self.dimension_value(dim.id))
                && (value - locked).abs() > VALUE_TOLERANCE * 3.0
            {
                return Some(format!(
                    "A alteração mudaria a cota travada de {}; destrave-a para fazer essa mudança.",
                    format_meters(locked)
                ));
            }
        }
        let mut groups: Vec<u64> = self
            .dimensions
            .iter()
            .filter_map(|dim| dim.eq_group)
            .collect();
        groups.sort_unstable();
        groups.dedup();
        groups
            .into_iter()
            .find(|group| !self.chain_is_equal(*group))
            .map(|_| {
                "A alteração desfaria uma cadeia EQ; tire a igualdade para fazer essa mudança."
                    .to_owned()
            })
    }

    /// After an edit (from `before` to now), moves what the edit did not
    /// touch so every locked dimension keeps its value and every `EQ` chain
    /// stays in equal parts; refuses the edit when that cannot be done.
    pub(crate) fn settle_dimension_rules(&mut self, before: &Project) -> Result<(), String> {
        // Dimensions whose sides are gone stop holding anything.
        let gone: Vec<u64> = self
            .dimensions
            .iter()
            .filter(|dim| {
                (dim.locked.is_some() || dim.eq_group.is_some())
                    && linear_anchors(&dim.kind).is_some_and(|(a, b)| {
                        a.resolve(self).is_none() || b.resolve(self).is_none()
                    })
            })
            .map(|dim| dim.id)
            .collect();
        for dim in self
            .dimensions
            .iter_mut()
            .filter(|dim| gone.contains(&dim.id))
        {
            dim.locked = None;
            dim.eq_group = None;
        }
        if !self.dimension_rules_active() {
            return Ok(());
        }
        let mut tx = self.clone();
        for _ in 0..MAX_PASSES {
            let mut adjusted = false;
            for dim in tx.dimensions.clone() {
                let (Some(locked), Some((a, b))) = (dim.locked, linear_anchors(&dim.kind)) else {
                    continue;
                };
                let (Some(value), Some((p1, p2))) =
                    (tx.dimension_value(dim.id), tx.dimension_ends(dim.id))
                else {
                    continue;
                };
                let change = locked - value;
                if change.abs() <= VALUE_TOLERANCE {
                    continue;
                }
                let dir = p2.minus(p1).normalized().ok_or("Cota sem comprimento.")?;
                // The side the edit did not move follows the one it did.
                let moved = before
                    .dimension_ends(dim.id)
                    .map(|(b1, b2)| (!b1.near(p1, VALUE_TOLERANCE), !b2.near(p2, VALUE_TOLERANCE)));
                let second_follows = match moved {
                    Some((true, false)) => true,
                    Some((false, true)) => false,
                    _ => tx.anchor_movable(b) || !tx.anchor_movable(a),
                };
                let result = if second_follows {
                    tx.move_dimension_side(b, dir.scaled(change))
                } else {
                    tx.move_dimension_side(a, dir.scaled(-change))
                };
                result.map_err(|error| {
                    format!(
                        "Não dá para manter a cota travada de {}: {}",
                        format_meters(locked),
                        error.trim_end_matches('.')
                    ) + "."
                })?;
                adjusted = true;
            }
            let mut groups: Vec<u64> = tx
                .dimensions
                .iter()
                .filter_map(|dim| dim.eq_group)
                .collect();
            groups.sort_unstable();
            groups.dedup();
            for group in groups {
                if !tx.chain_is_equal(group) {
                    tx.equalize_chain(group).map_err(|error| {
                        format!(
                            "Não dá para manter a cadeia EQ: {}",
                            error.trim_end_matches('.')
                        ) + "."
                    })?;
                    adjusted = true;
                }
            }
            if !adjusted {
                break;
            }
        }
        if let Some(message) = tx.broken_dimension_rule() {
            return Err(message);
        }
        *self = tx;
        Ok(())
    }

    /// Checks the locks and `EQ` chains still hold (after the geometric
    /// constraints moved things); the message says which one broke.
    pub(crate) fn check_dimension_rules(&self) -> Result<(), String> {
        match self.broken_dimension_rule() {
            Some(message) => Err(message),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 6 × 3 m room with partitions across it at the given x.
    fn room_with_partitions(xs: &[f64]) -> (Project, Vec<u64>) {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(6.0, 3.0), "Salão")
            .unwrap();
        let partitions = xs
            .iter()
            .map(|x| {
                project
                    .add_wall(Point::new(*x, 0.0), Point::new(*x, 3.0))
                    .unwrap()
            })
            .collect();
        (project, partitions)
    }

    fn wall_with_end_at(project: &Project, at: Point, other_x: f64) -> DimensionAnchor {
        let wall = project
            .walls
            .iter()
            .find(|wall| {
                (wall.start.near(at, 1e-6) && (wall.end.x - other_x).abs() < 1e-6)
                    || (wall.end.near(at, 1e-6) && (wall.start.x - other_x).abs() < 1e-6)
            })
            .unwrap();
        if wall.start.near(at, 1e-6) {
            DimensionAnchor::WallStart { wall_id: wall.id }
        } else {
            DimensionAnchor::WallEnd { wall_id: wall.id }
        }
    }

    fn partition_x(project: &Project, id: u64) -> f64 {
        let wall = project.walls.iter().find(|wall| wall.id == id).unwrap();
        assert!(
            (wall.start.x - wall.end.x).abs() < 1e-9,
            "a partição continua reta"
        );
        wall.start.x
    }

    #[test]
    fn typing_a_wall_length_moves_the_far_wall_and_keeps_the_room_closed() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Quarto")
            .unwrap();
        let wall_id = project.rooms[0].wall_ids[0];
        let start = project
            .walls
            .iter()
            .find(|w| w.id == wall_id)
            .unwrap()
            .start;
        let dim = project.add_wall_aligned_dimension(wall_id, -0.4).unwrap();
        assert!((project.dimension_value(dim).unwrap() - 4.0).abs() < 1e-9);
        assert_eq!(project.dimensions_of(&[Element::Wall(wall_id)]), vec![dim]);

        project
            .set_dimension_value(dim, 4.5, DimensionEnd::Auto)
            .unwrap();
        assert!((project.dimension_value(dim).unwrap() - 4.5).abs() < 1e-3);
        let wall = project.walls.iter().find(|w| w.id == wall_id).unwrap();
        assert!(wall.start.near(start, 1e-9), "o outro lado fica parado");
        // The far wall was carried whole: the room is still a closed 4,5 × 3 m.
        let room = &project.rooms[0];
        let (min, max) = project.room_bounds(room).unwrap();
        assert!((max.x - min.x - 4.5).abs() < 1e-3 && (max.y - min.y - 3.0).abs() < 1e-3);
        assert!(project.room_polygon(room).is_some());

        // The clear span typed directly moves the same side.
        assert_eq!(project.generate_room_internal_dimensions(), 2);
        let internal = project
            .dimensions
            .iter()
            .find(|d| {
                matches!(
                    d.kind,
                    DimensionKind::Internal {
                        horizontal: true,
                        ..
                    }
                )
            })
            .unwrap()
            .id;
        project
            .set_dimension_value(internal, 4.0, DimensionEnd::Auto)
            .unwrap();
        assert!((project.dimension_value(internal).unwrap() - 4.0).abs() < 1e-3);
        assert!(
            project
                .set_dimension_value(internal, -1.0, DimensionEnd::Auto)
                .is_err()
        );
    }

    #[test]
    fn typing_the_distance_to_a_partition_moves_it_whole() {
        let (mut project, partitions) = room_with_partitions(&[3.0]);
        let dim = project
            .add_dimension(DimensionKind::External {
                a: DimensionAnchor::Point { x: 0.0, y: 0.0 },
                b: DimensionAnchor::WallStart {
                    wall_id: partitions[0],
                },
                offset: -0.5,
            })
            .unwrap();
        // The loose point cannot move, so the partition does.
        project
            .set_dimension_value(dim, 3.5, DimensionEnd::Auto)
            .unwrap();
        assert!((partition_x(&project, partitions[0]) - 3.5).abs() < 1e-3);
        assert!(
            project
                .set_dimension_value(dim, 2.0, DimensionEnd::First)
                .is_err(),
            "o ponto solto não se move"
        );
    }

    #[test]
    fn a_locked_dimension_drags_its_other_side_along() {
        let (mut project, partitions) = room_with_partitions(&[2.0, 4.0]);
        let dim = project
            .add_dimension(DimensionKind::External {
                a: DimensionAnchor::WallStart {
                    wall_id: partitions[0],
                },
                b: DimensionAnchor::WallStart {
                    wall_id: partitions[1],
                },
                offset: -0.5,
            })
            .unwrap();
        project.set_dimension_locked(dim, true).unwrap();
        assert!(
            project
                .set_dimension_value(dim, 3.0, DimensionEnd::Auto)
                .is_err()
        );

        let before = project.clone();
        project
            .move_elements(&[Element::Wall(partitions[0])], Point::new(0.5, 0.0))
            .unwrap();
        project.settle_constraints(&before).unwrap();
        assert!((partition_x(&project, partitions[0]) - 2.5).abs() < 1e-3);
        assert!((partition_x(&project, partitions[1]) - 4.5).abs() < 1e-3);
        assert!((project.dimension_value(dim).unwrap() - 2.0).abs() < 1e-3);

        project.set_dimension_locked(dim, false).unwrap();
        project
            .set_dimension_value(dim, 3.0, DimensionEnd::Auto)
            .unwrap();
        assert!((partition_x(&project, partitions[1]) - 5.5).abs() < 1e-3);
    }

    #[test]
    fn an_eq_chain_redistributes_partitions_after_the_outer_wall_moves() {
        let (mut project, partitions) = room_with_partitions(&[1.5, 4.0]);
        let left = wall_with_end_at(&project, Point::new(0.0, 0.0), 0.0);
        let right = wall_with_end_at(&project, Point::new(6.0, 0.0), 6.0);
        let first = DimensionAnchor::WallStart {
            wall_id: partitions[0],
        };
        let second = DimensionAnchor::WallStart {
            wall_id: partitions[1],
        };
        let mut ids = Vec::new();
        for (a, b) in [(left, first), (first, second), (second, right)] {
            ids.push(
                project
                    .add_dimension(DimensionKind::External { a, b, offset: -0.6 })
                    .unwrap(),
            );
        }
        project.set_dimensions_equal(&ids).unwrap();
        assert!((partition_x(&project, partitions[0]) - 2.0).abs() < 1e-3);
        assert!((partition_x(&project, partitions[1]) - 4.0).abs() < 1e-3);
        assert!(
            project
                .set_dimension_value(ids[0], 1.0, DimensionEnd::Auto)
                .is_err()
        );

        // Moving the outer wall: the partitions share the new width equally.
        let right_wall = anchor_element(right).unwrap();
        let before = project.clone();
        project
            .move_elements(&[right_wall], Point::new(1.5, 0.0))
            .unwrap();
        project.settle_constraints(&before).unwrap();
        assert!((partition_x(&project, partitions[0]) - 2.5).abs() < 1e-3);
        assert!((partition_x(&project, partitions[1]) - 5.0).abs() < 1e-3);
        for id in &ids {
            assert!((project.dimension_value(*id).unwrap() - 2.5).abs() < 1e-3);
        }

        // Dimensions that do not touch end to end cannot be a chain.
        assert!(project.set_dimensions_equal(&[ids[0], ids[2]]).is_err());
        assert_eq!(project.clear_dimension_equality(ids[1]).unwrap(), 3);
        assert!(!project.dimension_rules_active());
    }
}
