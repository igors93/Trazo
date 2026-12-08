//! Offsetting, trimming and extending walls and drawings, CAD style: an
//! offset is a parallel copy on the picked side; trimming removes the
//! piece between the nearest crossings around the click; extending runs an
//! open end up to the next wall, drawing or terrain edge.

use std::f64::consts::TAU;

use super::{Project, Wall};
use crate::domain::curves::{Curve, circle_hits, line_hits};
use crate::domain::drawing::{Shape, angle_of, point_at_angle};
use crate::domain::element::Element;
use crate::domain::geometry::{
    JOIN_TOLERANCE, POINT_TOLERANCE, Point, distance_to_segment, nearest_point_on_segment,
};
use crate::domain::offset::offset_shape;

/// How close to an end a crossing still counts as the end (0,1 mm).
pub(super) const END_TOLERANCE: f64 = 1e-4;
/// The shortest piece of drawing kept after trimming (a millimetre).
pub(super) const MIN_PIECE: f64 = 1e-3;
pub(super) const MIN_WALL_LENGTH: f64 = 0.25;

/// The stretch between the crossings `cuts` (positions along a path of
/// length `total`) around `at`.
fn span_around(cuts: &[f64], at: f64, total: f64) -> (f64, f64) {
    let before = cuts
        .iter()
        .copied()
        .filter(|cut| *cut < at)
        .fold(0.0, f64::max);
    let after = cuts
        .iter()
        .copied()
        .filter(|cut| *cut > at)
        .fold(total, f64::min);
    (before, after)
}

/// Positions along a path of its points, from 0 at the first.
pub(super) fn running_lengths(points: &[Point]) -> Vec<f64> {
    let mut lengths = Vec::with_capacity(points.len());
    let mut total = 0.0;
    for (index, point) in points.iter().enumerate() {
        if index > 0 {
            total += points[index - 1].distance(*point);
        }
        lengths.push(total);
    }
    lengths
}

/// The point at position `s` along the path.
pub(super) fn point_along(points: &[Point], lengths: &[f64], s: f64) -> Point {
    for i in 1..points.len() {
        if s <= lengths[i] || i == points.len() - 1 {
            let span = lengths[i] - lengths[i - 1];
            let t = if span > 0.0 {
                ((s - lengths[i - 1]) / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return points[i - 1].lerp(points[i], t);
        }
    }
    points[0]
}

/// The part of the path from position `from` to `to`.
pub(super) fn sub_path(points: &[Point], lengths: &[f64], from: f64, to: f64) -> Vec<Point> {
    let mut piece = vec![point_along(points, lengths, from).rounded()];
    for (point, length) in points.iter().zip(lengths) {
        if *length > from + END_TOLERANCE && *length < to - END_TOLERANCE {
            piece.push(*point);
        }
    }
    piece.push(point_along(points, lengths, to).rounded());
    piece
}

/// Where along the path its nearest point to `at` lies.
pub(super) fn position_on(points: &[Point], lengths: &[f64], at: Point) -> f64 {
    let mut best = (f64::INFINITY, 0.0);
    for i in 1..points.len() {
        let (foot, t) = nearest_point_on_segment(at, points[i - 1], points[i]);
        let distance = foot.distance(at);
        if distance < best.0 {
            best = (distance, lengths[i - 1] + t * (lengths[i] - lengths[i - 1]));
        }
    }
    best.1
}

/// Where the path crosses `edges`, as positions along it, ends left out.
fn path_cuts(points: &[Point], lengths: &[f64], edges: &[Curve]) -> Vec<f64> {
    let total = *lengths.last().unwrap_or(&0.0);
    let mut cuts = Vec::new();
    for i in 1..points.len() {
        let span = lengths[i] - lengths[i - 1];
        if span <= 0.0 {
            continue;
        }
        for edge in edges {
            for t in line_hits(points[i - 1], points[i], edge) {
                if (-1e-9..=1.0 + 1e-9).contains(&t) {
                    let s = lengths[i - 1] + t.clamp(0.0, 1.0) * span;
                    if s > END_TOLERANCE && s < total - END_TOLERANCE {
                        cuts.push(s);
                    }
                }
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    cuts
}

/// The crossings of the circle around `center` with `edges`, as angles
/// turned from `start` in the direction of `sign`, within `[0, limit)`.
fn arc_cuts(center: Point, radius: f64, start: f64, sign: f64, edges: &[Curve]) -> Vec<f64> {
    let mut cuts: Vec<f64> = edges
        .iter()
        .flat_map(|edge| circle_hits(center, radius, edge))
        .map(|angle| ((angle - start) * sign).rem_euclid(TAU))
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    cuts
}

impl Project {
    /// The edges that cut or stop `except`: wall centre lines, drawings and
    /// the terrain's sides.
    fn edges_except(&self, except: Element) -> Vec<Curve> {
        let mut edges: Vec<Curve> = self
            .walls
            .iter()
            .filter(|wall| except != Element::Wall(wall.id))
            .map(|wall| Curve::Segment(wall.start, wall.end))
            .collect();
        for drawing in &self.drawings {
            if except != Element::Drawing(drawing.id) {
                edges.extend(Curve::of_shape(&drawing.shape));
            }
        }
        // The terrain's sides, straight or slanted.
        if let Some(corners) = self.terrain_corners() {
            let count = corners.len();
            for i in 0..count {
                edges.push(Curve::Segment(corners[i], corners[(i + 1) % count]));
            }
        }
        edges
    }

    /// Offsets a wall (a parallel wall `distance` away, centre line to
    /// centre line, of the same material) or a drawing towards `toward`;
    /// returns the new element.
    pub fn offset_element(
        &mut self,
        element: Element,
        distance: f64,
        toward: Point,
    ) -> Result<Element, String> {
        match element {
            Element::Wall(id) => {
                let wall = self
                    .walls
                    .iter()
                    .find(|wall| wall.id == id)
                    .cloned()
                    .ok_or("Parede não encontrada.")?;
                let line = Shape::Line {
                    start: wall.start,
                    end: wall.end,
                };
                let Shape::Line { start, end } = offset_shape(&line, distance, toward)? else {
                    return Err("Deslocamento inválido.".to_owned());
                };
                self.check_wall_placement(
                    start,
                    end,
                    wall.thickness(),
                    &[],
                    &[],
                    crate::domain::collision::WallJoining::Placed,
                )
                .map_err(|conflict| conflict.message)?;
                let new_id = self
                    .add_wall(start, end)
                    .ok_or("A parede deslocada precisa caber dentro do terreno.")?;
                if let Some(added) = self.walls.iter_mut().find(|w| w.id == new_id) {
                    added.masonry = wall.masonry;
                    added.assembly = wall.assembly;
                    added.layer_id = wall.layer_id;
                    added.height_m = wall.height_m;
                    added.height_end_m = wall.height_end_m;
                }
                Ok(Element::Wall(new_id))
            }
            Element::Drawing(id) => {
                let shape = self
                    .drawing(id)
                    .ok_or("Desenho não encontrado.")?
                    .shape
                    .clone();
                let offset = offset_shape(&shape, distance, toward)?;
                Ok(Element::Drawing(self.add_drawing(offset)?))
            }
            _ => Err("Só paredes e desenhos 2D podem ser deslocados (offset).".to_owned()),
        }
    }

    /// Trims the piece of a wall or drawing around `at` back to the
    /// nearest crossings with other walls, drawings or the terrain's edge.
    pub fn trim_element(&mut self, element: Element, at: Point) -> Result<(), String> {
        let edges = self.edges_except(element);
        match element {
            Element::Wall(id) => self.trim_wall(id, at, &edges),
            Element::Drawing(id) => {
                let shape = self
                    .drawing(id)
                    .ok_or("Desenho não encontrado.")?
                    .shape
                    .clone();
                let pieces = trim_shape(&shape, at, &edges)?;
                let mut tx = self.clone();
                let mut rest = pieces.into_iter();
                let first = rest.next().ok_or("Nada sobraria do desenho.")?;
                tx.update_drawing(id, first)?;
                for piece in rest {
                    tx.add_drawing(piece)?;
                }
                *self = tx;
                Ok(())
            }
            _ => Err("Só paredes e desenhos 2D podem ser aparados.".to_owned()),
        }
    }

    fn trim_wall(&mut self, id: u64, at: Point, edges: &[Curve]) -> Result<(), String> {
        let wall = self
            .walls
            .iter()
            .find(|wall| wall.id == id)
            .cloned()
            .ok_or("Parede não encontrada.")?;
        // Cut along its chord, an arc would change its curve (T-22): arcs are
        // not cut into pieces, as when walls split at junctions.
        if wall.is_arc() {
            return Err("Paredes em arco não podem ser aparadas.".to_owned());
        }
        let points = [wall.start, wall.end];
        let lengths = running_lengths(&points);
        let length = lengths[1];
        let cuts = path_cuts(&points, &lengths, edges);
        let click = position_on(&points, &lengths, at);
        let (from, to) = span_around(&cuts, click, length);
        if from <= END_TOLERANCE && to >= length - END_TOLERANCE {
            return Err(
                "Nenhuma parede ou desenho corta este trecho; use Delete para apagar a parede."
                    .to_owned(),
            );
        }
        for opening in self.openings.iter().filter(|o| o.wall_id == id) {
            let center = opening.t * length;
            let half = opening.width() / 2.0;
            if center + half > from && center - half < to {
                return Err(
                    "Há uma porta ou janela no trecho a aparar; mova-a ou exclua-a antes."
                        .to_owned(),
                );
            }
        }
        let keep_start = from > END_TOLERANCE;
        let keep_end = to < length - END_TOLERANCE;
        if (keep_start && from < MIN_WALL_LENGTH - POINT_TOLERANCE)
            || (keep_end && length - to < MIN_WALL_LENGTH - POINT_TOLERANCE)
        {
            return Err("O trecho que sobra da parede ficaria menor que 0,25 m.".to_owned());
        }
        let cut_from = wall.start.lerp(wall.end, from / length).rounded();
        let cut_to = wall.start.lerp(wall.end, to / length).rounded();
        // A sloped top stays continuous on what is left (#145).
        let storey = self.wall_height;
        let head = wall.piece_heights(storey, 0.0, from / length);
        let tail = wall.piece_heights(storey, to / length, 1.0);
        let mut tx = self.clone();
        let mut touched = vec![id];
        let moved: Vec<(u64, f64)> = tx
            .openings
            .iter()
            .filter(|o| o.wall_id == id)
            .map(|o| (o.id, o.t * length))
            .collect();
        if keep_start {
            if let Some(kept) = tx.walls.iter_mut().find(|w| w.id == id) {
                kept.end = cut_from;
                (kept.height_m, kept.height_end_m) = head;
                kept.shape = wall.shape.piece(0.0, from, length);
            }
            let second = keep_end.then(|| tx.id());
            if let Some(new_id) = second {
                tx.walls.push(Wall {
                    id: new_id,
                    start: cut_to,
                    end: wall.end,
                    masonry: wall.masonry.clone(),
                    assembly: wall.assembly.clone(),
                    role: wall.role,
                    layer_id: wall.layer_id,
                    height_m: tail.0,
                    height_end_m: tail.1,
                    shape: wall.shape.piece(to, length, length),
                    framing: wall.framing.clone(),
                });
                touched.push(new_id);
            }
            for (opening_id, center) in moved {
                let Some(opening) = tx.openings.iter_mut().find(|o| o.id == opening_id) else {
                    continue;
                };
                if center < from {
                    opening.t = center / from;
                } else if let Some(new_id) = second {
                    opening.wall_id = new_id;
                    opening.t = (center - to) / (length - to);
                }
            }
        } else {
            if let Some(kept) = tx.walls.iter_mut().find(|w| w.id == id) {
                kept.start = cut_to;
                (kept.height_m, kept.height_end_m) = tail;
                kept.shape = wall.shape.piece(to, length, length);
            }
            for (opening_id, center) in moved {
                if let Some(opening) = tx.openings.iter_mut().find(|o| o.id == opening_id) {
                    opening.t = (center - to) / (length - to);
                }
            }
        }
        tx.revalidate_openings_on_walls(&touched)?;
        tx.validate_affected_rooms(&touched)?;
        *self = tx;
        Ok(())
    }

    /// Extends the open end of a wall or drawing nearest `at` up to the
    /// next wall, drawing or terrain edge.
    pub fn extend_element(&mut self, element: Element, at: Point) -> Result<(), String> {
        let edges = self.edges_except(element);
        match element {
            Element::Wall(id) => self.extend_wall(id, at, &edges),
            Element::Drawing(id) => {
                let shape = self
                    .drawing(id)
                    .ok_or("Desenho não encontrado.")?
                    .shape
                    .clone();
                let longer = extend_shape(&shape, at, &edges)?;
                self.update_drawing(id, longer)
            }
            _ => Err("Só paredes e desenhos 2D podem ser estendidos.".to_owned()),
        }
    }

    fn extend_wall(&mut self, id: u64, at: Point, edges: &[Curve]) -> Result<(), String> {
        let wall = self
            .walls
            .iter()
            .find(|wall| wall.id == id)
            .cloned()
            .ok_or("Parede não encontrada.")?;
        // Stretched along its chord, an arc would change its curve (T-22).
        if wall.is_arc() {
            return Err("Paredes em arco não podem ser estendidas.".to_owned());
        }
        let at_end = at.distance(wall.end) < at.distance(wall.start);
        let tip = if at_end { wall.end } else { wall.start };
        // An end that already meets a wall (an L, or a T on its side) stays.
        let joined = self.walls.iter().any(|other| {
            other.id != id && distance_to_segment(tip, other.start, other.end) <= JOIN_TOLERANCE
        });
        if joined {
            return Err("Esta ponta já encontra outra parede.".to_owned());
        }
        let reached = reach_along(wall.start, wall.end, at_end, edges)
            .ok_or("Nada para alcançar nessa direção: nenhuma parede, desenho ou divisa.")?
            .rounded();
        let other_end = if at_end { wall.start } else { wall.end };
        if !self.point_inside_buildable_limit(reached)
            || !self.point_inside_buildable_limit(reached.midpoint(other_end))
        {
            return Err(
                "A parede estendida sairia do limite de implantação do terreno.".to_owned(),
            );
        }
        let old_length = wall.length();
        let mut tx = self.clone();
        let Some(longer) = tx.walls.iter_mut().find(|w| w.id == id) else {
            return Err("Parede não encontrada.".to_owned());
        };
        if at_end {
            longer.end = reached;
        } else {
            longer.start = reached;
        }
        let new_length = longer.length();
        let added = new_length - old_length;
        // The profile counts from the start, so it follows a start that moved.
        if !at_end && let Some(profile) = longer.shape.profile.as_mut() {
            profile.shift_along(added);
        }
        // Doors and windows stay where they are on site.
        for opening in tx.openings.iter_mut().filter(|o| o.wall_id == id) {
            let center = opening.t * old_length + if at_end { 0.0 } else { added };
            opening.t = center / new_length;
        }
        tx.revalidate_openings_on_walls(&[id])?;
        tx.validate_affected_rooms(&[id])?;
        tx.validate_moved_walls(&[id], &[])
            .map_err(|conflict| conflict.message)?;
        *self = tx;
        Ok(())
    }
}

/// The point the line `start`–`end` reaches beyond its end (`at_end`) or
/// its start: the nearest crossing with `edges` in that direction.
fn reach_along(start: Point, end: Point, at_end: bool, edges: &[Curve]) -> Option<Point> {
    let length = start.distance(end);
    if length <= 0.0 {
        return None;
    }
    let tolerance = END_TOLERANCE / length;
    let hits = edges.iter().flat_map(|edge| line_hits(start, end, edge));
    let t = if at_end {
        hits.filter(|t| *t > 1.0 + tolerance)
            .fold(None, |best: Option<f64>, t| {
                Some(best.map_or(t, |b| b.min(t)))
            })?
    } else {
        hits.filter(|t| *t < -tolerance)
            .fold(None, |best: Option<f64>, t| {
                Some(best.map_or(t, |b| b.max(t)))
            })?
    };
    Some(start.lerp(end, t))
}

/// What is left of `shape` after removing the piece around `at` between
/// its nearest crossings with `edges`.
fn trim_shape(shape: &Shape, at: Point, edges: &[Curve]) -> Result<Vec<Shape>, String> {
    let nothing = || "Nada corta este trecho; use Delete para apagar o desenho inteiro.".to_owned();
    let pieces = match shape {
        Shape::Line { start, end } => {
            let points = [*start, *end];
            let lengths = running_lengths(&points);
            let total = lengths[1];
            let cuts = path_cuts(&points, &lengths, edges);
            let (from, to) = span_around(&cuts, position_on(&points, &lengths, at), total);
            if from <= END_TOLERANCE && to >= total - END_TOLERANCE {
                return Err(nothing());
            }
            let mut pieces = Vec::new();
            if from > MIN_PIECE {
                pieces.push(Shape::Line {
                    start: *start,
                    end: point_along(&points, &lengths, from).rounded(),
                });
            }
            if total - to > MIN_PIECE {
                pieces.push(Shape::Line {
                    start: point_along(&points, &lengths, to).rounded(),
                    end: *end,
                });
            }
            pieces
        }
        Shape::Polyline {
            points,
            closed: false,
        } => {
            let lengths = running_lengths(points);
            let total = *lengths.last().unwrap_or(&0.0);
            let cuts = path_cuts(points, &lengths, edges);
            let (from, to) = span_around(&cuts, position_on(points, &lengths, at), total);
            if from <= END_TOLERANCE && to >= total - END_TOLERANCE {
                return Err(nothing());
            }
            let mut pieces = Vec::new();
            if from > MIN_PIECE {
                pieces.push(Shape::Polyline {
                    points: sub_path(points, &lengths, 0.0, from),
                    closed: false,
                });
            }
            if total - to > MIN_PIECE {
                pieces.push(Shape::Polyline {
                    points: sub_path(points, &lengths, to, total),
                    closed: false,
                });
            }
            pieces
        }
        Shape::Polyline {
            points,
            closed: true,
        } => {
            let mut path = points.clone();
            path.push(points[0]);
            let lengths = running_lengths(&path);
            let total = *lengths.last().unwrap_or(&0.0);
            let mut cuts = path_cuts(&path, &lengths, edges);
            // The closing corner is a place like any other on a loop.
            for edge in edges {
                if line_hits(path[0], path[1], edge)
                    .iter()
                    .any(|t| t.abs() * lengths[1] <= END_TOLERANCE)
                {
                    cuts.insert(0, 0.0);
                    break;
                }
            }
            if cuts.len() < 2 {
                return Err("Uma forma fechada precisa de dois cortes para ser aparada.".to_owned());
            }
            let click = position_on(&path, &lengths, at);
            let after = cuts
                .iter()
                .copied()
                .find(|cut| *cut > click)
                .unwrap_or(cuts[0]);
            let before = cuts
                .iter()
                .copied()
                .rev()
                .find(|cut| *cut < click)
                .unwrap_or(cuts[cuts.len() - 1]);
            let kept = if after < before {
                sub_path(&path, &lengths, after, before)
            } else {
                let mut joined = sub_path(&path, &lengths, after, total);
                joined.pop();
                joined.extend(sub_path(&path, &lengths, 0.0, before));
                joined
            };
            vec![Shape::Polyline {
                points: kept,
                closed: false,
            }]
        }
        Shape::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let sign = sweep.signum();
            let total = sweep.abs();
            let tolerance = END_TOLERANCE / radius;
            let cuts: Vec<f64> = arc_cuts(*center, *radius, *start, sign, edges)
                .into_iter()
                .filter(|cut| *cut > tolerance && *cut < total - tolerance)
                .collect();
            let click = ((angle_of(*center, at) - start) * sign).rem_euclid(TAU);
            // A click beyond the arc's ends counts at the nearer end.
            let click = if click > total {
                if click - total < TAU - click {
                    total
                } else {
                    0.0
                }
            } else {
                click
            };
            let (from, to) = span_around(&cuts, click, total);
            if from <= tolerance && to >= total - tolerance {
                return Err(nothing());
            }
            let mut pieces = Vec::new();
            if from * radius > MIN_PIECE {
                pieces.push(Shape::Arc {
                    center: *center,
                    radius: *radius,
                    start: *start,
                    sweep: sign * from,
                });
            }
            if (total - to) * radius > MIN_PIECE {
                pieces.push(Shape::Arc {
                    center: *center,
                    radius: *radius,
                    start: start + sign * to,
                    sweep: sign * (total - to),
                });
            }
            pieces
        }
        Shape::Circle { center, radius } => {
            let cuts = arc_cuts(*center, *radius, 0.0, 1.0, edges);
            if cuts.len() < 2 {
                return Err("Um círculo precisa de dois cortes para ser aparado.".to_owned());
            }
            let click = angle_of(*center, at).rem_euclid(TAU);
            let after = cuts
                .iter()
                .copied()
                .find(|cut| *cut > click)
                .unwrap_or(cuts[0]);
            let before = cuts
                .iter()
                .copied()
                .rev()
                .find(|cut| *cut < click)
                .unwrap_or(cuts[cuts.len() - 1]);
            vec![Shape::Arc {
                center: *center,
                radius: *radius,
                start: after,
                sweep: (before - after).rem_euclid(TAU),
            }]
        }
        Shape::Spline { .. }
        | Shape::Ellipse { .. }
        | Shape::PointMarker { .. }
        | Shape::ConstructionLine { .. } => {
            return Err("Este tipo de desenho não pode ser aparado.".to_owned());
        }
    };
    if pieces.is_empty() {
        return Err(nothing());
    }
    for piece in &pieces {
        piece.validate()?;
    }
    Ok(pieces)
}

/// `shape` with its open end nearest `at` run up to the next of `edges`.
fn extend_shape(shape: &Shape, at: Point, edges: &[Curve]) -> Result<Shape, String> {
    let nothing = || "Nada para alcançar nessa direção.".to_owned();
    let longer = match shape {
        Shape::Line { start, end } => {
            let at_end = at.distance(*end) < at.distance(*start);
            let reached = reach_along(*start, *end, at_end, edges)
                .ok_or_else(nothing)?
                .rounded();
            if at_end {
                Shape::Line {
                    start: *start,
                    end: reached,
                }
            } else {
                Shape::Line {
                    start: reached,
                    end: *end,
                }
            }
        }
        Shape::Polyline {
            points,
            closed: false,
        } => {
            let n = points.len();
            let mut points = points.clone();
            if at.distance(points[n - 1]) < at.distance(points[0]) {
                points[n - 1] = reach_along(points[n - 2], points[n - 1], true, edges)
                    .ok_or_else(nothing)?
                    .rounded();
            } else {
                points[0] = reach_along(points[0], points[1], false, edges)
                    .ok_or_else(nothing)?
                    .rounded();
            }
            Shape::Polyline {
                points,
                closed: false,
            }
        }
        Shape::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let sign = sweep.signum();
            let end = start + sweep;
            let at_end = at.distance(point_at_angle(*center, *radius, end))
                < at.distance(point_at_angle(*center, *radius, *start));
            let tolerance = END_TOLERANCE / radius;
            let room = TAU - sweep.abs() - tolerance;
            let reach = if at_end {
                arc_cuts(*center, *radius, end, sign, edges)
            } else {
                arc_cuts(*center, *radius, *start, -sign, edges)
            }
            .into_iter()
            .find(|turn| *turn > tolerance && *turn < room)
            .ok_or_else(nothing)?;
            if at_end {
                Shape::Arc {
                    center: *center,
                    radius: *radius,
                    start: *start,
                    sweep: sweep + sign * reach,
                }
            } else {
                Shape::Arc {
                    center: *center,
                    radius: *radius,
                    start: start - sign * reach,
                    sweep: sweep + sign * reach,
                }
            }
        }
        _ => {
            return Err(
                "Só linhas, polilinhas abertas, arcos e paredes têm pontas para estender."
                    .to_owned(),
            );
        }
    };
    longer.validate()?;
    Ok(longer)
}

impl Project {
    /// Uniformly scales `elements` about `center` by `factor`.
    #[cfg(test)]
    pub fn scale_elements(
        &mut self,
        elements: &[Element],
        center: Point,
        factor: f64,
    ) -> Result<(), String> {
        let transform = crate::domain::transform::Transform::scale(center, factor)?;
        self.transform_elements(elements, &transform)
    }

    /// Explodes composite elements (groups, block instances, rooms, polylines,
    /// rectangles, polygons, splines, ellipses) into independent primitive
    /// elements, returning the resulting selection.
    pub fn explode_elements(&mut self, elements: &[Element]) -> Result<Vec<Element>, String> {
        if elements.is_empty() {
            return Err("Selecione algo para explodir.".to_owned());
        }
        let mut tx = self.clone();
        let mut out: Vec<Element> = Vec::new();
        let mut exploded_any = false;

        // 1. Dissolve any group containing selected elements.
        let ungrouped = tx.ungroup_elements(elements);
        if ungrouped > 0 {
            exploded_any = true;
        }

        // 2. Dissolve any block instance owning selected elements.
        let before_blocks = tx.block_instances.len();
        tx.block_instances
            .retain(|inst| !inst.members.iter().any(|m| elements.contains(m)));
        if tx.block_instances.len() < before_blocks {
            exploded_any = true;
        }

        // 3. Decompose rooms into their walls and compound 2D shapes into lines.
        for &elem in elements {
            match elem {
                Element::Room(id) => {
                    if let Some(pos) = tx.rooms.iter().position(|r| r.id == id) {
                        let room = tx.rooms.remove(pos);
                        for wall_id in room.wall_ids {
                            let w = Element::Wall(wall_id);
                            if !out.contains(&w) {
                                out.push(w);
                            }
                        }
                        exploded_any = true;
                    }
                }
                Element::Drawing(id) => {
                    let Some(drawing) = tx.drawing(id).cloned() else {
                        continue;
                    };
                    let segments: Option<Vec<(Point, Point)>> = match &drawing.shape {
                        Shape::Polyline { points, closed } if points.len() >= 2 => {
                            let mut segs: Vec<(Point, Point)> =
                                points.windows(2).map(|pair| (pair[0], pair[1])).collect();
                            if *closed
                                && let (Some(&last), Some(&first)) = (points.last(), points.first())
                            {
                                segs.push((last, first));
                            }
                            (segs.len() >= 2).then_some(segs)
                        }
                        Shape::Spline { .. } | Shape::Ellipse { .. } => {
                            let pts = drawing.shape.outline();
                            let segs: Vec<(Point, Point)> =
                                pts.windows(2).map(|pair| (pair[0], pair[1])).collect();
                            (segs.len() >= 2).then_some(segs)
                        }
                        _ => None,
                    };
                    if let Some(segs) = segments {
                        tx.delete_drawing(id);
                        for (a, b) in segs {
                            if a.distance(b) < MIN_PIECE {
                                continue;
                            }
                            if let Ok(new_id) = tx.add_drawing(Shape::Line { start: a, end: b }) {
                                if let Some(d) = tx.drawings.iter_mut().find(|d| d.id == new_id) {
                                    d.layer_id = drawing.layer_id;
                                }
                                out.push(Element::Drawing(new_id));
                            }
                        }
                        exploded_any = true;
                    } else if !out.contains(&elem) {
                        out.push(elem);
                    }
                }
                other => {
                    if !out.contains(&other) {
                        out.push(other);
                    }
                }
            }
        }

        if !exploded_any {
            return Err(
                "Nada para explodir: selecione uma polilinha, retângulo, polígono, elipse, spline, grupo, bloco ou cômodo."
                    .to_owned(),
            );
        }
        if let Some(reason) = tx.pinned_violation(self) {
            return Err(reason);
        }
        *self = tx;
        Ok(out)
    }

    /// Extracts endpoints of a straight wall or 2D line for Fillet/Chamfer.
    fn linear_endpoints(&self, elem: Element) -> Result<(Point, Point, bool), String> {
        match elem {
            Element::Wall(id) => {
                let wall = self
                    .walls
                    .iter()
                    .find(|w| w.id == id)
                    .ok_or("Parede não encontrada.")?;
                if wall.is_arc() {
                    return Err("Concordância e chanfro exigem paredes retas.".to_owned());
                }
                Ok((wall.start, wall.end, true))
            }
            Element::Drawing(id) => {
                let drawing = self.drawing(id).ok_or("Desenho não encontrado.")?;
                match drawing.shape {
                    Shape::Line { start, end } => Ok((start, end, false)),
                    _ => Err(
                        "Concordância e chanfro aplicam-se a paredes retas ou linhas 2D."
                            .to_owned(),
                    ),
                }
            }
            _ => Err("Concordância e chanfro aplicam-se a paredes retas ou linhas 2D.".to_owned()),
        }
    }

    /// Updates the endpoint of a wall or line closest to the corner while keeping
    /// the opposite endpoint fixed.
    fn trim_linear_end(
        &mut self,
        elem: Element,
        keep_start: bool,
        new_tip: Point,
    ) -> Result<(), String> {
        let tip = new_tip.rounded();
        match elem {
            Element::Wall(id) => {
                let wall = self
                    .walls
                    .iter_mut()
                    .find(|w| w.id == id)
                    .ok_or("Parede não encontrada.")?;
                let (ns, ne) = if keep_start {
                    (wall.start, tip)
                } else {
                    (tip, wall.end)
                };
                let new_len = ns.distance(ne);
                if new_len < MIN_WALL_LENGTH - POINT_TOLERANCE {
                    return Err("A parede ficaria menor que 0,25 m após o recorte.".to_owned());
                }
                let old_len = wall.length();
                wall.start = ns;
                wall.end = ne;
                // The tip stays on the wall's line, so doors and windows keep
                // their place on the ground: the same distance from the end
                // that does not move (their `t` is a share of the length).
                for opening in self.openings.iter_mut().filter(|o| o.wall_id == id) {
                    let from_kept = if keep_start {
                        opening.t * old_len
                    } else {
                        (1.0 - opening.t) * old_len
                    };
                    let half = opening.width() / 2.0;
                    if from_kept - half < -POINT_TOLERANCE
                        || from_kept + half > new_len + POINT_TOLERANCE
                    {
                        return Err(
                            "Há uma porta ou janela no trecho a aparar; mova-a ou exclua-a antes."
                                .to_owned(),
                        );
                    }
                    opening.t = if keep_start {
                        from_kept / new_len
                    } else {
                        1.0 - from_kept / new_len
                    };
                }
                Ok(())
            }
            Element::Drawing(id) => {
                let Some(existing) = self.drawing(id) else {
                    return Err("Desenho não encontrado.".to_owned());
                };
                let Shape::Line { start, end } = existing.shape else {
                    return Err("Apenas linhas 2D podem ser aparadas aqui.".to_owned());
                };
                let (ns, ne) = if keep_start { (start, tip) } else { (tip, end) };
                if ns.distance(ne) < MIN_PIECE {
                    return Err("A linha ficaria muito curta após o recorte.".to_owned());
                }
                self.update_drawing(id, Shape::Line { start: ns, end: ne })
            }
            _ => Err("Elemento incompatível.".to_owned()),
        }
    }

    /// After a fillet or chamfer of `a` and `b`: a room bounded by both walls
    /// takes the new corner wall `created`, or its outline would open at the
    /// corner and the room would lose its area; then the openings and rooms
    /// on every wall that changed are checked, as a trim does.
    fn finish_corner(
        &mut self,
        a: Element,
        b: Element,
        created: Option<Element>,
    ) -> Result<(), String> {
        let mut walls: Vec<u64> = [a, b]
            .into_iter()
            .filter_map(|element| match element {
                Element::Wall(id) => Some(id),
                _ => None,
            })
            .collect();
        if let Some(Element::Wall(new_id)) = created {
            if let [wall_a, wall_b] = walls[..] {
                for room in &mut self.rooms {
                    if room.wall_ids.contains(&new_id) {
                        continue;
                    }
                    if let Some(pos) = room.wall_ids.iter().position(|&id| id == wall_a)
                        && room.wall_ids.contains(&wall_b)
                    {
                        room.wall_ids.insert(pos + 1, new_id);
                    }
                }
            }
            walls.push(new_id);
        }
        if walls.is_empty() {
            return Ok(());
        }
        self.revalidate_openings_on_walls(&walls)?;
        self.validate_affected_rooms(&walls)
    }

    /// Connects two non-parallel straight walls or 2D lines with a tangent fillet arc
    /// of `radius` metres, or trims/extends them to a sharp corner when `radius == 0`.
    pub fn fillet_entities(
        &mut self,
        a: Element,
        b: Element,
        radius: f64,
        pick_a: Option<Point>,
        pick_b: Option<Point>,
    ) -> Result<Option<Element>, String> {
        if a == b {
            return Err("Escolha dois elementos diferentes para concordância (fillet).".to_owned());
        }
        if !radius.is_finite() || radius < 0.0 || radius > 500.0 {
            return Err("Raio de concordância inválido (use 0 ou um valor positivo).".to_owned());
        }
        let (a1, a2, a_is_wall) = self.linear_endpoints(a)?;
        let (b1, b2, b_is_wall) = self.linear_endpoints(b)?;
        let corner = infinite_line_intersection(a1, a2, b1, b2)
            .ok_or("Os dois elementos são paralelos e não se cruzam.")?;

        let (keep_a_start, far_a, dir_a) = kept_side(a1, a2, corner, pick_a)?;
        let (keep_b_start, far_b, dir_b) = kept_side(b1, b2, corner, pick_b)?;

        let mut tx = self.clone();
        if radius <= 1e-4 {
            tx.trim_linear_end(a, keep_a_start, corner)?;
            tx.trim_linear_end(b, keep_b_start, corner)?;
            tx.finish_corner(a, b, None)?;
            if let Some(reason) = tx.pinned_violation(self) {
                return Err(reason);
            }
            *self = tx;
            return Ok(None);
        }

        let cos_theta = dir_a.dot(dir_b).clamp(-1.0, 1.0);
        let theta = cos_theta.acos();
        if theta < 1e-3 || (std::f64::consts::PI - theta) < 1e-3 {
            return Err("Os dois elementos são colineares; não é possível concordar.".to_owned());
        }
        let half = theta * 0.5;
        let tangent_dist = radius / half.tan();
        if corner.distance(far_a) <= tangent_dist + MIN_PIECE
            || corner.distance(far_b) <= tangent_dist + MIN_PIECE
        {
            return Err(
                "Raio grande demais para o comprimento dos segmentos selecionados.".to_owned(),
            );
        }

        let tan_a = corner.translated(dir_a.scaled(tangent_dist)).rounded();
        let tan_b = corner.translated(dir_b.scaled(tangent_dist)).rounded();
        let bisector = dir_a
            .translated(dir_b)
            .normalized()
            .ok_or("Não foi possível calcular a bissetriz da concordância.")?;
        let center = corner
            .translated(bisector.scaled(radius / half.sin()))
            .rounded();

        tx.trim_linear_end(a, keep_a_start, tan_a)?;
        tx.trim_linear_end(b, keep_b_start, tan_b)?;

        let created = if a_is_wall && b_is_wall && tan_a.distance(tan_b) >= MIN_WALL_LENGTH {
            // Create a curved arc wall matching the fillet arc radius and tangent points.
            let mid_dir = corner
                .minus(center)
                .normalized()
                .unwrap_or(bisector.scaled(-1.0));
            let arc_mid = center.translated(mid_dir.scaled(radius));
            let sagitta =
                crate::domain::wall_shapes::sagitta_from_three_points(tan_a, arc_mid, tan_b);
            let tpl = self
                .walls
                .iter()
                .find(|w| Element::Wall(w.id) == a)
                .cloned();
            let new_id = tx.id();
            let arc_wall = Wall {
                id: new_id,
                start: tan_a,
                end: tan_b,
                masonry: tpl.as_ref().and_then(|w| w.masonry.clone()),
                assembly: tpl.as_ref().and_then(|w| w.assembly.clone()),
                role: tpl.as_ref().map(|w| w.role).unwrap_or_default(),
                layer_id: tpl.as_ref().and_then(|w| w.layer_id),
                height_m: tpl.as_ref().and_then(|w| w.height_m),
                height_end_m: tpl.as_ref().and_then(|w| w.height_end_m),
                shape: crate::domain::wall_shapes::WallShape {
                    sagitta_m: if sagitta.abs() > 1e-4 { sagitta } else { 0.0 },
                    ..Default::default()
                },
                framing: None,
            };
            tx.walls.push(arc_wall);
            Some(Element::Wall(new_id))
        } else {
            let start_ang = angle_of(center, tan_a);
            let end_ang = angle_of(center, tan_b);
            let mut sweep = (end_ang - start_ang).rem_euclid(TAU);
            if sweep > std::f64::consts::PI {
                sweep -= TAU;
            }
            let arc_id = tx.add_drawing(Shape::Arc {
                center,
                radius,
                start: start_ang,
                sweep,
            })?;
            Some(Element::Drawing(arc_id))
        };
        tx.finish_corner(a, b, created)?;

        if let Some(reason) = tx.pinned_violation(self) {
            return Err(reason);
        }
        *self = tx;
        Ok(created)
    }

    /// Bevels the corner between two non-parallel straight walls or 2D lines by
    /// cutting back `dist_a` along `a` and `dist_b` along `b` from their intersection.
    pub fn chamfer_entities(
        &mut self,
        a: Element,
        b: Element,
        dist_a: f64,
        dist_b: f64,
        pick_a: Option<Point>,
        pick_b: Option<Point>,
    ) -> Result<Option<Element>, String> {
        if a == b {
            return Err("Escolha dois elementos diferentes para chanfro (chamfer).".to_owned());
        }
        if !dist_a.is_finite()
            || !dist_b.is_finite()
            || dist_a < 0.0
            || dist_b < 0.0
            || dist_a > 500.0
            || dist_b > 500.0
        {
            return Err("Distâncias de chanfro inválidas.".to_owned());
        }
        let (a1, a2, a_is_wall) = self.linear_endpoints(a)?;
        let (b1, b2, b_is_wall) = self.linear_endpoints(b)?;
        let corner = infinite_line_intersection(a1, a2, b1, b2)
            .ok_or("Os dois elementos são paralelos e não se cruzam.")?;

        let (keep_a_start, far_a, dir_a) = kept_side(a1, a2, corner, pick_a)?;
        let (keep_b_start, far_b, dir_b) = kept_side(b1, b2, corner, pick_b)?;

        let mut tx = self.clone();
        if dist_a <= 1e-4 && dist_b <= 1e-4 {
            tx.trim_linear_end(a, keep_a_start, corner)?;
            tx.trim_linear_end(b, keep_b_start, corner)?;
            tx.finish_corner(a, b, None)?;
            if let Some(reason) = tx.pinned_violation(self) {
                return Err(reason);
            }
            *self = tx;
            return Ok(None);
        }
        if corner.distance(far_a) <= dist_a + MIN_PIECE
            || corner.distance(far_b) <= dist_b + MIN_PIECE
        {
            return Err(
                "Distância de chanfro maior que o comprimento disponível nos segmentos.".to_owned(),
            );
        }

        let p_a = corner.translated(dir_a.scaled(dist_a)).rounded();
        let p_b = corner.translated(dir_b.scaled(dist_b)).rounded();
        tx.trim_linear_end(a, keep_a_start, p_a)?;
        tx.trim_linear_end(b, keep_b_start, p_b)?;

        let created = if a_is_wall && b_is_wall && p_a.distance(p_b) >= MIN_WALL_LENGTH {
            let tpl = self
                .walls
                .iter()
                .find(|w| Element::Wall(w.id) == a)
                .cloned();
            let new_id = tx.id();
            tx.walls.push(Wall {
                id: new_id,
                start: p_a,
                end: p_b,
                masonry: tpl.as_ref().and_then(|w| w.masonry.clone()),
                assembly: tpl.as_ref().and_then(|w| w.assembly.clone()),
                role: tpl.as_ref().map(|w| w.role).unwrap_or_default(),
                layer_id: tpl.as_ref().and_then(|w| w.layer_id),
                height_m: tpl.as_ref().and_then(|w| w.height_m),
                height_end_m: tpl.as_ref().and_then(|w| w.height_end_m),
                shape: crate::domain::wall_shapes::WallShape::default(),
                framing: None,
            });
            Some(Element::Wall(new_id))
        } else if p_a.distance(p_b) >= MIN_PIECE {
            let line_id = tx.add_drawing(Shape::Line {
                start: p_a,
                end: p_b,
            })?;
            Some(Element::Drawing(line_id))
        } else {
            None
        };
        tx.finish_corner(a, b, created)?;

        if let Some(reason) = tx.pinned_violation(self) {
            return Err(reason);
        }
        *self = tx;
        Ok(created)
    }

    /// Bevels the corner by cutting `dist_a` along `a` and setting the bevel edge
    /// at `angle_deg` degrees from `a` (computing `dist_b` via the Law of Sines).
    pub fn chamfer_entities_distance_angle(
        &mut self,
        a: Element,
        b: Element,
        dist_a: f64,
        angle_deg: f64,
        pick_a: Option<Point>,
        pick_b: Option<Point>,
    ) -> Result<Option<Element>, String> {
        if !(1.0..179.0).contains(&angle_deg) {
            return Err("Ângulo do chanfro deve ficar entre 1° e 179°.".to_owned());
        }
        let (a1, a2, _) = self.linear_endpoints(a)?;
        let (b1, b2, _) = self.linear_endpoints(b)?;
        let corner = infinite_line_intersection(a1, a2, b1, b2)
            .ok_or("Os dois elementos são paralelos e não se cruzam.")?;
        let (_, _, dir_a) = kept_side(a1, a2, corner, pick_a)?;
        let (_, _, dir_b) = kept_side(b1, b2, corner, pick_b)?;
        let theta = dir_a.dot(dir_b).clamp(-1.0, 1.0).acos();
        let alpha = angle_deg.to_radians();
        let gamma = std::f64::consts::PI - theta - alpha;
        if gamma <= 1e-3 {
            return Err("Ângulo incompatível com a abertura do canto.".to_owned());
        }
        let dist_b = dist_a * alpha.sin() / gamma.sin();
        self.chamfer_entities(a, b, dist_a, dist_b, pick_a, pick_b)
    }

    /// Crossing-window Stretch: moves every vertex/endpoint falling inside the
    /// rectangle `(c1, c2)` by `delta`, keeping vertices outside anchored so
    /// connected walls, rooms, and CAD segments stretch cleanly.
    pub fn stretch_window(&mut self, c1: Point, c2: Point, delta: Point) -> Result<usize, String> {
        if !c1.is_finite() || !c2.is_finite() || !delta.is_finite() {
            return Err("Coordenadas inválidas para esticar (stretch).".to_owned());
        }
        if delta.length() < 1e-5 {
            return Err("Informe um deslocamento diferente de zero.".to_owned());
        }
        let min_x = c1.x.min(c2.x);
        let max_x = c1.x.max(c2.x);
        let min_y = c1.y.min(c2.y);
        let max_y = c1.y.max(c2.y);
        let inside = |p: Point| {
            p.x >= min_x - POINT_TOLERANCE
                && p.x <= max_x + POINT_TOLERANCE
                && p.y >= min_y - POINT_TOLERANCE
                && p.y <= max_y + POINT_TOLERANCE
        };

        let mut tx = self.clone();
        let mut modified = 0usize;
        let mut stretched_walls = Vec::new();

        for wall in &mut tx.walls {
            let s_in = inside(wall.start);
            let e_in = inside(wall.end);
            if !s_in && !e_in {
                continue;
            }
            let ns = if s_in {
                wall.start.translated(delta).rounded()
            } else {
                wall.start
            };
            let ne = if e_in {
                wall.end.translated(delta).rounded()
            } else {
                wall.end
            };
            if ns.distance(ne) < MIN_WALL_LENGTH - POINT_TOLERANCE {
                return Err("Uma parede ficaria menor que 0,25 m após esticar.".to_owned());
            }
            wall.start = ns;
            wall.end = ne;
            stretched_walls.push(wall.id);
            modified += 1;
        }
        // Like dragging a corner: the doors and windows must still fit the
        // walls whose length changed, and the rooms must stay closed.
        tx.revalidate_openings_on_walls(&stretched_walls)?;
        tx.validate_affected_rooms(&stretched_walls)?;

        for drawing in &mut tx.drawings {
            let mut touched = false;
            match &mut drawing.shape {
                Shape::Line { start, end } => {
                    if inside(*start) {
                        *start = start.translated(delta).rounded();
                        touched = true;
                    }
                    if inside(*end) {
                        *end = end.translated(delta).rounded();
                        touched = true;
                    }
                    if touched && start.distance(*end) < MIN_PIECE {
                        return Err("Uma linha 2D ficaria nula após esticar.".to_owned());
                    }
                }
                Shape::Polyline { points, .. } | Shape::Spline { points, .. } => {
                    for pt in points.iter_mut() {
                        if inside(*pt) {
                            *pt = pt.translated(delta).rounded();
                            touched = true;
                        }
                    }
                }
                Shape::Arc { center, .. }
                | Shape::Circle { center, .. }
                | Shape::Ellipse { center, .. } => {
                    if inside(*center) {
                        *center = center.translated(delta).rounded();
                        touched = true;
                    }
                }
                Shape::PointMarker { position } => {
                    if inside(*position) {
                        *position = position.translated(delta).rounded();
                        touched = true;
                    }
                }
                Shape::ConstructionLine { origin, .. } => {
                    if inside(*origin) {
                        *origin = origin.translated(delta).rounded();
                        touched = true;
                    }
                }
            }
            if touched {
                modified += 1;
            }
        }

        for room in &mut tx.rooms {
            if let Some(pts) = &mut room.frozen_outline {
                let mut touched = false;
                for pt in pts.iter_mut() {
                    if inside(*pt) {
                        *pt = pt.translated(delta).rounded();
                        touched = true;
                    }
                }
                if touched {
                    modified += 1;
                }
            }
        }

        for fixture in &mut tx.fixtures {
            if inside(fixture.center) {
                fixture.center = fixture.center.translated(delta).rounded();
                modified += 1;
            }
        }

        if modified == 0 {
            return Err("Nenhum vértice dentro da janela de seleção para esticar.".to_owned());
        }
        if let Some(reason) = tx.pinned_violation(self) {
            return Err(reason);
        }
        *self = tx;
        Ok(modified)
    }
}

/// Intersection of two infinite lines `(a1, a2)` and `(b1, b2)`.
fn infinite_line_intersection(a1: Point, a2: Point, b1: Point, b2: Point) -> Option<Point> {
    let da = a2.minus(a1);
    let db = b2.minus(b1);
    let denom = da.x * db.y - da.y * db.x;
    if denom.abs() < 1e-9 {
        return None;
    }
    let diff = b1.minus(a1);
    let t = (diff.x * db.y - diff.y * db.x) / denom;
    Some(Point::new(a1.x + da.x * t, a1.y + da.y * t))
}

/// Chooses which endpoint of `(start, end)` to keep relative to `corner` (using
/// optional `pick` hint if it lies cleanly on one side, else the farther endpoint).
fn kept_side(
    start: Point,
    end: Point,
    corner: Point,
    pick: Option<Point>,
) -> Result<(bool, Point, Point), String> {
    let keep_start = if let Some(p) = pick {
        let d_start = start.minus(corner);
        let d_end = end.minus(corner);
        let dp = p.minus(corner);
        let on_start = d_start.length() > 1e-5 && dp.dot(d_start) > 0.0;
        let on_end = d_end.length() > 1e-5 && dp.dot(d_end) > 0.0;
        if on_start && !on_end {
            true
        } else if on_end && !on_start {
            false
        } else {
            start.distance(corner) >= end.distance(corner)
        }
    } else {
        start.distance(corner) >= end.distance(corner)
    };
    let far = if keep_start { start } else { end };
    let dir = far
        .minus(corner)
        .normalized()
        .ok_or("Segmento com comprimento insuficiente no ponto de encontro.")?;
    Ok((keep_start, far, dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::model::OpeningKind;

    #[test]
    fn scale_and_explode_modify_elements_transactionally() {
        let mut project = Project::default();
        let rect_id = project
            .add_drawing(Shape::rectangle(Point::new(0.0, 0.0), Point::new(2.0, 1.0)))
            .unwrap();
        let circle_id = project
            .add_drawing(Shape::Circle {
                center: Point::new(4.0, 0.0),
                radius: 1.0,
            })
            .unwrap();
        project
            .scale_elements(
                &[Element::Drawing(rect_id), Element::Drawing(circle_id)],
                Point::ORIGIN,
                2.0,
            )
            .unwrap();
        assert!((project.drawing(rect_id).unwrap().shape.length() - 12.0).abs() < 1e-6);
        assert!(matches!(
            project.drawing(circle_id).unwrap().shape,
            Shape::Circle { center, radius }
                if center.near(Point::new(8.0, 0.0), 1e-6) && (radius - 2.0).abs() < 1e-6
        ));

        let pieces = project
            .explode_elements(&[Element::Drawing(rect_id)])
            .unwrap();
        assert_eq!(pieces.len(), 4);
        assert!(project.drawing(rect_id).is_none());
        assert!(pieces.iter().all(|e| matches!(e, Element::Drawing(_))));
    }

    /// A cross of two lines and a wall across them.
    fn cross() -> (Project, u64, u64) {
        let mut project = Project::default();
        let horizontal = project
            .add_drawing(Shape::Line {
                start: Point::new(0.0, 0.0),
                end: Point::new(6.0, 0.0),
            })
            .unwrap();
        let vertical = project
            .add_drawing(Shape::Line {
                start: Point::new(3.0, -2.0),
                end: Point::new(3.0, 2.0),
            })
            .unwrap();
        (project, horizontal, vertical)
    }

    #[test]
    fn trimming_a_line_removes_the_clicked_side_of_the_crossing() {
        let (mut project, horizontal, _) = cross();
        project
            .trim_element(Element::Drawing(horizontal), Point::new(5.0, 0.0))
            .unwrap();
        assert_eq!(
            project.drawing(horizontal).unwrap().shape,
            Shape::Line {
                start: Point::new(0.0, 0.0),
                end: Point::new(3.0, 0.0)
            }
        );
        // With a second cutter the middle piece goes and the line splits.
        let mut project = cross().0;
        project
            .add_drawing(Shape::Line {
                start: Point::new(5.0, -2.0),
                end: Point::new(5.0, 2.0),
            })
            .unwrap();
        project
            .trim_element(Element::Drawing(horizontal), Point::new(4.0, 0.0))
            .unwrap();
        let lines: Vec<f64> = project
            .drawings
            .iter()
            .filter(
                |d| matches!(d.shape, Shape::Line { start, end } if start.y == 0.0 && end.y == 0.0),
            )
            .map(|d| d.shape.length())
            .collect();
        assert_eq!(lines, vec![3.0, 1.0]);
        // With nothing crossing it, a line has nothing to be trimmed back to.
        let (mut lonely, horizontal, _) = cross();
        lonely.drawings.retain(|d| d.id == horizontal);
        assert!(
            lonely
                .trim_element(Element::Drawing(horizontal), Point::new(1.0, 0.0))
                .is_err()
        );
    }

    #[test]
    fn extending_runs_to_the_next_edge() {
        let (mut project, horizontal, vertical) = cross();
        project
            .update_drawing(
                horizontal,
                Shape::Line {
                    start: Point::new(0.0, 0.0),
                    end: Point::new(1.0, 0.0),
                },
            )
            .unwrap();
        project
            .extend_element(Element::Drawing(horizontal), Point::new(0.9, 0.1))
            .unwrap();
        assert_eq!(project.drawing(horizontal).unwrap().shape.length(), 3.0);
        // Nothing lies beyond the other end.
        assert!(
            project
                .extend_element(Element::Drawing(horizontal), Point::new(0.1, 0.0))
                .is_err()
        );
        // An arc runs along its circle up to the vertical line.
        let arc = project
            .add_drawing(Shape::Arc {
                center: Point::new(3.0, 5.0),
                radius: 1.0,
                start: 0.0,
                sweep: 0.5,
            })
            .unwrap();
        project
            .update_drawing(
                vertical,
                Shape::Line {
                    start: Point::new(1.0, 3.0),
                    end: Point::new(1.0, 8.0),
                },
            )
            .unwrap();
        assert!(
            project
                .extend_element(Element::Drawing(arc), Point::new(3.5, 5.9))
                .is_err()
        );
        project
            .update_drawing(
                vertical,
                Shape::Line {
                    start: Point::new(2.5, 3.0),
                    end: Point::new(2.5, 8.0),
                },
            )
            .unwrap();
        project
            .extend_element(Element::Drawing(arc), Point::new(3.5, 5.9))
            .unwrap();
        let Shape::Arc { sweep, .. } = project.drawing(arc).unwrap().shape else {
            panic!("an arc");
        };
        // It reaches x = 2,5 at 120° on its way round.
        assert!(
            (sweep - 2.0 * std::f64::consts::PI / 3.0).abs() < 1e-6,
            "{sweep}"
        );
    }

    #[test]
    fn circles_and_rectangles_trim_between_two_cuts() {
        let mut project = Project::default();
        let circle = project
            .add_drawing(Shape::Circle {
                center: Point::ORIGIN,
                radius: 2.0,
            })
            .unwrap();
        project
            .add_drawing(Shape::Line {
                start: Point::new(-3.0, 0.0),
                end: Point::new(3.0, 0.0),
            })
            .unwrap();
        // Remove the half below the line on screen (y > 0).
        project
            .trim_element(Element::Drawing(circle), Point::new(0.0, 2.0))
            .unwrap();
        let shape = project.drawing(circle).unwrap().shape.clone();
        assert!(matches!(shape, Shape::Arc { .. }));
        assert!(shape.distance_to(Point::new(0.0, -2.0)) < 1e-6);
        assert!(shape.distance_to(Point::new(0.0, 2.0)) > 1.0);

        let rectangle = project
            .add_drawing(Shape::rectangle(
                Point::new(-1.0, -1.0),
                Point::new(1.0, 1.0),
            ))
            .unwrap();
        project
            .trim_element(Element::Drawing(rectangle), Point::new(0.0, 1.0))
            .unwrap();
        let open = project.drawing(rectangle).unwrap().shape.clone();
        assert!(!open.is_closed());
        // The top side between the two cuts is gone: 4 m of the 8 m remain.
        assert!((open.length() - 4.0).abs() < 1e-6);
    }

    #[test]
    fn walls_trim_and_extend_keeping_doors_in_place() {
        let mut project = Project::default();
        let long = project
            .add_wall(Point::new(0.0, 0.0), Point::new(6.0, 0.0))
            .unwrap();
        project
            .add_wall(Point::new(4.0, -2.0), Point::new(4.0, 2.0))
            .unwrap();
        let door = project
            .add_opening_sized(long, OpeningKind::Door, 1.0 / 6.0, Some(0.8))
            .unwrap();
        project
            .trim_element(Element::Wall(long), Point::new(5.0, 0.0))
            .unwrap();
        let wall = project.walls.iter().find(|w| w.id == long).unwrap();
        assert_eq!(wall.end, Point::new(4.0, 0.0));
        let center = project.element_bounds(Element::Opening(door)).unwrap();
        assert!((center.0.midpoint(center.1).x - 1.0).abs() < 1e-6);
        // The door is in the way when trimming the left piece.
        project
            .add_wall(Point::new(2.0, -2.0), Point::new(2.0, 2.0))
            .unwrap();
        assert!(
            project
                .trim_element(Element::Wall(long), Point::new(1.0, 0.0))
                .is_err()
        );

        // A short wall runs up to the nearest wall's centre line.
        let short = project
            .add_wall(Point::new(-3.0, 1.0), Point::new(-1.0, 1.0))
            .unwrap();
        project
            .extend_element(Element::Wall(short), Point::new(-1.1, 1.0))
            .unwrap();
        let wall = project.walls.iter().find(|w| w.id == short).unwrap();
        assert_eq!(wall.end, Point::new(2.0, 1.0));
        // An end joined to another wall stays.
        assert!(
            project
                .extend_element(Element::Wall(short), Point::new(1.9, 1.0))
                .is_err()
        );
    }

    #[test]
    fn walls_and_drawings_offset_to_the_side_clicked() {
        let mut project = Project::default();
        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let Element::Wall(copy) = project
            .offset_element(Element::Wall(wall), 1.2, Point::new(2.0, -3.0))
            .unwrap()
        else {
            panic!("a wall");
        };
        let copy = project.walls.iter().find(|w| w.id == copy).unwrap();
        assert_eq!(copy.start, Point::new(0.0, -1.2));
        assert_eq!(copy.thickness(), project.walls[0].thickness());
        project.set_terrain(Point::new(-1.0, -1.5), Point::new(5.0, 1.0));
        assert!(
            project
                .offset_element(Element::Wall(wall), 2.0, Point::new(2.0, 3.0))
                .is_err()
        );
        assert!(
            project
                .offset_element(Element::Terrain(0), 1.0, Point::ORIGIN)
                .is_err()
        );
    }

    #[test]
    fn fillet_handles_sharp_corners_2d_arcs_and_curved_wall_joins() {
        // 1) Sharp corner (R = 0) extends two non-touching lines to meet at (4, 0)
        let mut project = Project::default();
        let l1 = project
            .add_drawing(Shape::Line {
                start: Point::new(0.0, 0.0),
                end: Point::new(3.0, 0.0),
            })
            .unwrap();
        let l2 = project
            .add_drawing(Shape::Line {
                start: Point::new(4.0, 1.0),
                end: Point::new(4.0, 4.0),
            })
            .unwrap();
        let created = project
            .fillet_entities(
                Element::Drawing(l1),
                Element::Drawing(l2),
                0.0,
                Some(Point::new(1.0, 0.0)),
                Some(Point::new(4.0, 3.0)),
            )
            .unwrap();
        assert!(created.is_none());
        assert_eq!(
            project.drawing(l1).unwrap().shape,
            Shape::Line {
                start: Point::new(0.0, 0.0),
                end: Point::new(4.0, 0.0),
            }
        );
        assert_eq!(
            project.drawing(l2).unwrap().shape,
            Shape::Line {
                start: Point::new(4.0, 0.0),
                end: Point::new(4.0, 4.0),
            }
        );

        // 2) Arc fillet R = 0.5 on those two lines
        let Some(Element::Drawing(arc_id)) = project
            .fillet_entities(
                Element::Drawing(l1),
                Element::Drawing(l2),
                0.5,
                Some(Point::new(1.0, 0.0)),
                Some(Point::new(4.0, 3.0)),
            )
            .unwrap()
        else {
            panic!("expected fillet arc drawing");
        };
        assert_eq!(
            project.drawing(l1).unwrap().shape,
            Shape::Line {
                start: Point::new(0.0, 0.0),
                end: Point::new(3.5, 0.0),
            }
        );
        assert_eq!(
            project.drawing(l2).unwrap().shape,
            Shape::Line {
                start: Point::new(4.0, 0.5),
                end: Point::new(4.0, 4.0),
            }
        );
        match &project.drawing(arc_id).unwrap().shape {
            Shape::Arc { center, radius, .. } => {
                assert_eq!(*center, Point::new(3.5, 0.5));
                assert!((radius - 0.5).abs() < 1e-6);
            }
            other => panic!("expected Arc, got {other:?}"),
        }

        // 3) Wall-to-wall fillet creates an arc wall
        let w1 = project
            .add_wall(Point::new(10.0, 0.0), Point::new(14.0, 0.0))
            .unwrap();
        let w2 = project
            .add_wall(Point::new(14.0, 0.0), Point::new(14.0, 4.0))
            .unwrap();
        let Some(Element::Wall(arc_wall_id)) = project
            .fillet_entities(
                Element::Wall(w1),
                Element::Wall(w2),
                0.8,
                Some(Point::new(11.0, 0.0)),
                Some(Point::new(14.0, 3.0)),
            )
            .unwrap()
        else {
            panic!("expected curved fillet wall");
        };
        let arc_wall = project.walls.iter().find(|w| w.id == arc_wall_id).unwrap();
        assert!(arc_wall.is_arc());
        assert_eq!(arc_wall.start, Point::new(13.2, 0.0));
        assert_eq!(arc_wall.end, Point::new(14.0, 0.8));
    }

    #[test]
    fn fillet_and_stretch_keep_doors_in_place_and_rooms_closed() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let wall_on = |project: &Project, f: fn(&Wall) -> bool| {
            project.walls.iter().find(|w| f(w)).unwrap().id
        };
        let bottom = wall_on(&project, |w| w.start.y == 0.0 && w.end.y == 0.0);
        let right = wall_on(&project, |w| w.start.x == 4.0 && w.end.x == 4.0);
        let center = |project: &Project, id: u64| {
            let opening = project.openings.iter().find(|o| o.id == id).unwrap();
            let wall = project
                .walls
                .iter()
                .find(|w| w.id == opening.wall_id)
                .unwrap();
            wall.start.lerp(wall.end, opening.t)
        };
        let wall = project.walls.iter().find(|w| w.id == bottom).unwrap();
        let t = wall.start.distance(Point::new(1.0, 0.0)) / wall.length();
        let door = project.add_opening(bottom, OpeningKind::Door, t).unwrap();
        let before = center(&project, door);

        let created = project
            .fillet_entities(
                Element::Wall(bottom),
                Element::Wall(right),
                0.8,
                Some(Point::new(1.0, 0.0)),
                Some(Point::new(4.0, 2.0)),
            )
            .unwrap();
        // The door stays where it was built, not at the same share of a
        // shorter wall.
        assert!(center(&project, door).distance(before) < 1e-6);
        // The corner wall closes the room, which keeps its area.
        let Some(Element::Wall(corner)) = created else {
            panic!("expected a corner wall");
        };
        let room = &project.rooms[0];
        assert!(room.wall_ids.contains(&corner));
        let area = project.room_area(room).unwrap();
        assert!((area - (12.0 - 0.32)).abs() < 1e-6, "area {area}");

        // A door in the piece a chamfer would cut is refused, untouched.
        let mut project = Project::default();
        let a = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let b = project
            .add_wall(Point::new(4.0, 0.0), Point::new(4.0, 4.0))
            .unwrap();
        project.add_opening(a, OpeningKind::Door, 0.85).unwrap();
        let untouched = project.clone();
        assert!(
            project
                .chamfer_entities(Element::Wall(a), Element::Wall(b), 1.5, 1.5, None, None)
                .is_err()
        );
        assert_eq!(project.walls, untouched.walls);

        // Stretching a wall too short for its two doors is refused.
        let mut project = Project::default();
        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        project.add_opening(wall, OpeningKind::Door, 0.3).unwrap();
        project.add_opening(wall, OpeningKind::Door, 0.7).unwrap();
        assert!(
            project
                .stretch_window(
                    Point::new(3.5, -0.5),
                    Point::new(4.5, 0.5),
                    Point::new(-2.2, 0.0),
                )
                .is_err()
        );
        assert_eq!(project.walls[0].end, Point::new(4.0, 0.0));
    }

    #[test]
    fn chamfer_supports_two_distances_and_distance_angle() {
        let mut project = Project::default();
        let l1 = project
            .add_drawing(Shape::Line {
                start: Point::new(0.0, 0.0),
                end: Point::new(4.0, 0.0),
            })
            .unwrap();
        let l2 = project
            .add_drawing(Shape::Line {
                start: Point::new(4.0, 0.0),
                end: Point::new(4.0, 4.0),
            })
            .unwrap();
        let Some(Element::Drawing(bevel_id)) = project
            .chamfer_entities(
                Element::Drawing(l1),
                Element::Drawing(l2),
                0.6,
                0.4,
                Some(Point::new(1.0, 0.0)),
                Some(Point::new(4.0, 3.0)),
            )
            .unwrap()
        else {
            panic!("expected bevel line");
        };
        assert_eq!(
            project.drawing(bevel_id).unwrap().shape,
            Shape::Line {
                start: Point::new(3.4, 0.0),
                end: Point::new(4.0, 0.4),
            }
        );

        // Distance + angle (45° on 90° wall corner => symmetric bevel)
        let w1 = project
            .add_wall(Point::new(10.0, 0.0), Point::new(14.0, 0.0))
            .unwrap();
        let w2 = project
            .add_wall(Point::new(14.0, 0.0), Point::new(14.0, 4.0))
            .unwrap();
        let Some(Element::Wall(bevel_w)) = project
            .chamfer_entities_distance_angle(
                Element::Wall(w1),
                Element::Wall(w2),
                0.5,
                45.0,
                Some(Point::new(11.0, 0.0)),
                Some(Point::new(14.0, 3.0)),
            )
            .unwrap()
        else {
            panic!("expected bevel wall");
        };
        let bw = project.walls.iter().find(|w| w.id == bevel_w).unwrap();
        assert_eq!(bw.start, Point::new(13.5, 0.0));
        assert_eq!(bw.end, Point::new(14.0, 0.5));
    }

    #[test]
    fn stretch_window_moves_interior_vertices_keeping_exterior_anchored() {
        let mut project = Project::default();
        let w_top = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let w_right = project
            .add_wall(Point::new(4.0, 0.0), Point::new(4.0, 3.0))
            .unwrap();
        let w_bottom = project
            .add_wall(Point::new(4.0, 3.0), Point::new(0.0, 3.0))
            .unwrap();
        let w_left = project
            .add_wall(Point::new(0.0, 3.0), Point::new(0.0, 0.0))
            .unwrap();
        let poly = project
            .add_drawing(Shape::Polyline {
                points: vec![
                    Point::new(0.0, 5.0),
                    Point::new(4.0, 5.0),
                    Point::new(4.0, 7.0),
                ],
                closed: false,
            })
            .unwrap();

        // Crossing window encloses x in [3.5, 4.5], stretching the right side by +1.5 m in X
        let count = project
            .stretch_window(
                Point::new(3.5, -1.0),
                Point::new(4.5, 8.0),
                Point::new(1.5, 0.0),
            )
            .unwrap();
        assert_eq!(count, 4); // w_top, w_right, w_bottom, poly (w_left untouched)
        let wt = project.walls.iter().find(|w| w.id == w_top).unwrap();
        let wr = project.walls.iter().find(|w| w.id == w_right).unwrap();
        let wb = project.walls.iter().find(|w| w.id == w_bottom).unwrap();
        let wl = project.walls.iter().find(|w| w.id == w_left).unwrap();
        assert_eq!(wt.start, Point::new(0.0, 0.0));
        assert_eq!(wt.end, Point::new(5.5, 0.0));
        assert_eq!(wr.start, Point::new(5.5, 0.0));
        assert_eq!(wr.end, Point::new(5.5, 3.0));
        assert_eq!(wb.start, Point::new(5.5, 3.0));
        assert_eq!(wb.end, Point::new(0.0, 3.0));
        assert_eq!(wl.start, Point::new(0.0, 3.0));
        assert_eq!(wl.end, Point::new(0.0, 0.0));
        if let Shape::Polyline { points, .. } = &project.drawing(poly).unwrap().shape {
            assert_eq!(points[0], Point::new(0.0, 5.0));
            assert_eq!(points[1], Point::new(5.5, 5.0));
            assert_eq!(points[2], Point::new(5.5, 7.0));
        } else {
            panic!("expected polyline");
        }
    }
}
