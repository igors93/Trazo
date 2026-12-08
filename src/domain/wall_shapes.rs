//! Advanced walls (T-22): arc walls, slanted walls, an edited elevation
//! profile with cut-outs, ends that refuse to join, and the corner of
//! layered walls where the structural core meets butt-jointed while the
//! plaster and finishes close in a clean mitre.
//!
//! A wall keeps its two ends (so it joins and is measured as before); its
//! shape says how it runs between them and how it stands.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use super::{
    geometry::{Point, polygon_area},
    model::{Project, Wall},
};

/// Segments an arc wall is drawn with.
pub const ARC_SEGMENTS: usize = 32;
/// The steepest a slanted wall may lean, in degrees.
pub const MAX_SLANT_DEG: f64 = 60.0;

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

fn no_flags(flags: &[bool; 2]) -> bool {
    !flags[0] && !flags[1]
}

/// A wall's elevation outline in its own axes: metres along the wall from
/// the start, metres up from the floor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallProfile {
    pub outline: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<[f64; 2]>>,
}

fn area_of(points: &[[f64; 2]]) -> f64 {
    let poly: Vec<Point> = points.iter().map(|p| Point::new(p[0], p[1])).collect();
    polygon_area(&poly)
}

impl WallProfile {
    /// The wall face's area: the outline less its holes.
    pub fn area(&self) -> f64 {
        (area_of(&self.outline) - self.holes.iter().map(|hole| area_of(hole)).sum::<f64>()).max(0.0)
    }

    pub fn validate(&self, length: f64) -> Result<(), String> {
        if self.outline.len() < 3 {
            return Err("O perfil precisa de pelo menos 3 pontos.".to_owned());
        }
        let inside = |p: &[f64; 2]| {
            p[0].is_finite()
                && p[1].is_finite()
                && p[0] >= -1e-6
                && p[0] <= length + 1e-6
                && p[1] >= -1e-6
                && p[1] <= 50.0
        };
        if !self.outline.iter().all(inside) || !self.holes.iter().flatten().all(inside) {
            return Err(format!(
                "Os pontos do perfil ficam entre 0 e {length:.2} m ao longo da parede e entre 0 e 50 m de altura."
            ));
        }
        if area_of(&self.outline) < 0.01 {
            return Err("O perfil não tem área.".to_owned());
        }
        if self.holes.iter().any(|hole| hole.len() < 3) {
            return Err("Cada recorte precisa de pelo menos 3 pontos.".to_owned());
        }
        Ok(())
    }

    /// The highest point of the outline.
    pub fn top(&self) -> f64 {
        self.outline.iter().map(|p| p[1]).fold(0.0, f64::max)
    }

    /// Moves the profile `metres` further along the wall: what the wall's
    /// start moving back by that much needs, since the profile counts from it.
    pub fn shift_along(&mut self, metres: f64) {
        for point in self
            .outline
            .iter_mut()
            .chain(self.holes.iter_mut().flatten())
        {
            point[0] += metres;
        }
    }

    /// The part of the profile between `from` and `to` metres along the
    /// wall, moved to start at 0: the profile of a piece cut from the wall.
    /// `None` when the outline leaves no face there.
    pub fn slice(&self, from: f64, to: f64) -> Option<WallProfile> {
        let cut = |ring: &[[f64; 2]]| -> Vec<[f64; 2]> {
            clip_to_band(ring, from, to)
                .into_iter()
                .map(|p| [p[0] - from, p[1]])
                .collect()
        };
        let outline = cut(&self.outline);
        if outline.len() < 3 || area_of(&outline) < 0.01 {
            return None;
        }
        let holes = self
            .holes
            .iter()
            .map(|hole| cut(hole))
            .filter(|hole| hole.len() >= 3 && area_of(hole) > 1e-6)
            .collect();
        Some(WallProfile { outline, holes })
    }
}

/// The ring clipped to `from <= x <= to` (Sutherland–Hodgman: exact for a
/// band, whatever the ring's shape).
fn clip_to_band(ring: &[[f64; 2]], from: f64, to: f64) -> Vec<[f64; 2]> {
    let right_of_start = clip_half(ring, from, |x| x >= from);
    clip_half(&right_of_start, to, |x| x <= to)
}

/// The ring clipped to the side of the vertical line `x = line` where
/// `inside` holds.
fn clip_half(ring: &[[f64; 2]], line: f64, inside: impl Fn(f64) -> bool) -> Vec<[f64; 2]> {
    let mut out = Vec::with_capacity(ring.len() + 2);
    for (i, &a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        let (a_in, b_in) = (inside(a[0]), inside(b[0]));
        if a_in {
            out.push(a);
        }
        if a_in != b_in {
            // One end on each side, so the edge is not vertical.
            let t = (line - a[0]) / (b[0] - a[0]);
            out.push([line, a[1] + t * (b[1] - a[1])]);
        }
    }
    out
}

/// How a wall runs and stands between its two ends.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WallShape {
    /// Arc walls: how far the arc's middle sits from the straight line
    /// between the ends, metres, to the left of start → end; 0 is straight.
    #[serde(skip_serializing_if = "is_zero")]
    pub sagitta_m: f64,
    /// Slanted walls: the lean from vertical, degrees, to the left of
    /// start → end (±60°).
    #[serde(skip_serializing_if = "is_zero")]
    pub slant_deg: f64,
    /// An edited elevation outline with cut-outs, instead of the rectangle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<WallProfile>,
    /// Ends (start, end) that do not join the walls they touch.
    #[serde(skip_serializing_if = "no_flags")]
    pub disallow_join: [bool; 2],
    /// A curtain wall: a grid of panels and mullions instead of masonry (T-23).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curtain: Option<super::curtain::CurtainSpec>,
    /// The wall does not bound rooms found automatically (T-25).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub not_room_bounding: bool,
}

impl WallShape {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// The shape of the piece between `from` and `to` metres along a
    /// straight wall `length` long, when the wall is cut: the profile is cut
    /// to that stretch, and an end that refuses to join keeps refusing only
    /// where it is still one of the wall's own ends, since a cut end must
    /// join the piece beside it. Slant, curtain and room bounding carry over.
    pub fn piece(&self, from: f64, to: f64, length: f64) -> WallShape {
        let keeps_start = from <= 1e-6;
        let keeps_end = to >= length - 1e-6;
        WallShape {
            profile: self
                .profile
                .as_ref()
                .and_then(|profile| profile.slice(from, to)),
            disallow_join: [
                keeps_start && self.disallow_join[0],
                keeps_end && self.disallow_join[1],
            ],
            ..self.clone()
        }
    }
}

/// Computes the signed arc sagitta (`sagitta_m`) for a curved wall running
/// between `start` and `end` whose circular arc passes through `through`.
///
/// Returns `0.0` when `through` is nearly collinear with the chord, and clamps
/// to ±half the chord length (semi-circle limit).
pub fn sagitta_from_three_points(start: Point, end: Point, through: Point) -> f64 {
    let chord = start.distance(end);
    if chord < 1e-6 {
        return 0.0;
    }
    let Some(dir) = end.minus(start).normalized() else {
        return 0.0;
    };
    // Positive sagitta curves to the left of start -> end in user Y-up space,
    // which is `(dir.y, -dir.x)` in plan Y-down coordinates.
    let left = Point::new(dir.y, -dir.x);
    let ax = start.x;
    let ay = start.y;
    let bx = end.x;
    let by = end.y;
    let cx = through.x;
    let cy = through.y;
    let denom = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if denom.abs() < 1e-8 {
        return 0.0;
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / denom;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / denom;
    let center = Point::new(ux, uy);
    let radius = center.distance(start);
    if !radius.is_finite() || radius < chord * 0.5 - 1e-6 {
        return 0.0;
    }
    let mid = start.midpoint(end);
    let through_side = through.minus(mid).dot(left);
    if through_side.abs() < 1e-4 {
        return 0.0;
    }
    let sign = through_side.signum();
    // Distance from chord midpoint to center along `left`.
    let center_side = center.minus(mid).dot(left);
    // The arc midpoint lies on the circle on the same side as `through`.
    let sagitta = if sign * center_side >= 0.0 {
        // Center is on the same side as through (arc > 180 deg would exceed half-chord; clamp to semicircle).
        sign * (radius + center_side.abs())
    } else {
        sign * (radius - center_side.abs())
    };
    let max_sag = chord * 0.495;
    sagitta.clamp(-max_sag, max_sag)
}

/// An arc wall's circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallArc {
    pub center: Point,
    pub radius: f64,
    /// Angle of the start, radians (plan axes).
    pub start_angle: f64,
    /// Signed sweep from start to end, radians.
    pub sweep: f64,
}

impl Wall {
    pub fn is_arc(&self) -> bool {
        self.shape.sagitta_m.abs() > 1e-4
    }

    /// The circle of an arc wall.
    pub fn arc(&self) -> Option<WallArc> {
        if !self.is_arc() {
            return None;
        }
        let chord = self.start.distance(self.end);
        let dir = self.end.minus(self.start).normalized()?;
        // Project coordinates have Y downward; a positive sagitta curves to
        // the left in the user-facing Y-up coordinate system.
        let left = Point::new(dir.y, -dir.x);
        let s = self.shape.sagitta_m;
        let radius = (chord * chord / 4.0 + s * s) / (2.0 * s.abs());
        let middle = self.start.midpoint(self.end);
        let center = middle.translated(left.scaled(s - s.signum() * radius));
        let start_angle = (self.start.y - center.y).atan2(self.start.x - center.x);
        let end_angle = (self.end.y - center.y).atan2(self.end.x - center.x);
        let arc_mid = middle.translated(left.scaled(s));
        let mid_angle = (arc_mid.y - center.y).atan2(arc_mid.x - center.x);
        // The sweep that passes through the arc's middle.
        let mut sweep = (end_angle - start_angle).rem_euclid(2.0 * PI);
        let through = (mid_angle - start_angle).rem_euclid(2.0 * PI);
        if through > sweep {
            sweep -= 2.0 * PI;
        }
        Some(WallArc {
            center,
            radius,
            start_angle,
            sweep,
        })
    }

    /// The length along the wall: the arc for arc walls.
    pub fn true_length(&self) -> f64 {
        self.arc()
            .map(|arc| arc.radius * arc.sweep.abs())
            .unwrap_or_else(|| self.length())
    }

    /// The point at fraction `t` of the way along the wall.
    pub fn point_at(&self, t: f64) -> Point {
        match self.arc() {
            Some(arc) => {
                let angle = arc.start_angle + arc.sweep * t;
                Point::new(
                    arc.center.x + arc.radius * angle.cos(),
                    arc.center.y + arc.radius * angle.sin(),
                )
            }
            None => self.start.lerp(self.end, t),
        }
    }

    /// The centre line, as points (two for a straight wall).
    pub fn centerline(&self) -> Vec<Point> {
        if !self.is_arc() {
            return vec![self.start, self.end];
        }
        (0..=ARC_SEGMENTS)
            .map(|i| self.point_at(i as f64 / ARC_SEGMENTS as f64))
            .collect()
    }

    /// The wall's footprint between fractions `from` and `to` of its
    /// length, as a closed outline (for arc walls and partial pieces).
    pub fn band(&self, from: f64, to: f64) -> Vec<Point> {
        let half = self.thickness() * 0.5;
        let steps = if self.is_arc() {
            ((ARC_SEGMENTS as f64 * (to - from).abs()).ceil() as usize).max(2)
        } else {
            1
        };
        let mut left = Vec::with_capacity(steps + 1);
        let mut right = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = from + (to - from) * i as f64 / steps as f64;
            let p = self.point_at(t);
            let tangent = {
                let a = self.point_at((t - 1e-4).max(0.0));
                let b = self.point_at((t + 1e-4).min(1.0));
                b.minus(a).normalized().unwrap_or(Point::new(1.0, 0.0))
            };
            let normal = Point::new(-tangent.y, tangent.x);
            left.push(p.translated(normal.scaled(half)));
            right.push(p.translated(normal.scaled(-half)));
        }
        right.reverse();
        left.extend(right);
        left
    }

    /// How far the top of a slanted wall moves in plan, metres.
    pub fn slant_offset(&self, height: f64) -> f64 {
        height * self.shape.slant_deg.to_radians().tan()
    }

    /// The face area of one side, metres², before openings: the profile's,
    /// or length × mean height, stretched by the slant.
    pub fn face_area(&self, storey: f64) -> f64 {
        let flat = match &self.shape.profile {
            Some(profile) => profile.area(),
            None => self.true_length() * self.mean_height(storey),
        };
        flat / self.shape.slant_deg.to_radians().cos().max(0.5)
    }

    /// The top of the wall `along` metres from the start, by its profile
    /// when it has one.
    pub fn profile_top_at(&self, along: f64) -> Option<f64> {
        let profile = self.shape.profile.as_ref()?;
        let n = profile.outline.len();
        let mut top: Option<f64> = None;
        for i in 0..n {
            let a = profile.outline[i];
            let b = profile.outline[(i + 1) % n];
            let (lo, hi) = if a[0] <= b[0] { (a, b) } else { (b, a) };
            if along >= lo[0] - 1e-9 && along <= hi[0] + 1e-9 {
                let y = if (hi[0] - lo[0]).abs() < 1e-9 {
                    lo[1].max(hi[1])
                } else {
                    lo[1] + (hi[1] - lo[1]) * (along - lo[0]) / (hi[0] - lo[0])
                };
                top = Some(top.map_or(y, |t: f64| t.max(y)));
            }
        }
        top
    }

    /// Whether the end at `start` (true) or the other refuses to join.
    pub fn join_disallowed(&self, start: bool) -> bool {
        self.shape.disallow_join[usize::from(!start)]
    }
}

/// One layer at a corner of two layered walls.
#[derive(Clone, Debug, PartialEq)]
pub struct CornerLayer {
    pub name: String,
    pub structural: bool,
    /// How the layer meets at the corner: butt (`true`) or mitre.
    pub butt: bool,
    /// The layer's outline on each wall near the corner.
    pub outlines: [Vec<Point>; 2],
}

impl Project {
    /// The corner of two layered walls meeting at their ends: the
    /// structural core of the first runs through and the second's core
    /// stops against it (butt), while every other layer is cut on the
    /// bisector (mitre) so plaster and finishes close cleanly.
    pub fn layered_corner(&self, first: u64, second: u64) -> Result<Vec<CornerLayer>, String> {
        let a = self
            .walls
            .iter()
            .find(|w| w.id == first)
            .ok_or("Parede não encontrada.")?;
        let b = self
            .walls
            .iter()
            .find(|w| w.id == second)
            .ok_or("Parede não encontrada.")?;
        let tolerance = super::geometry::JOIN_TOLERANCE;
        // The shared corner and each wall's direction away from it.
        let ends = [(a.start, a.end), (a.end, a.start)];
        let (corner, a_far) = ends
            .iter()
            .find(|(near, _)| near.near(b.start, tolerance) || near.near(b.end, tolerance))
            .copied()
            .ok_or("As paredes não se encontram numa ponta.")?;
        let b_far = if b.start.near(corner, tolerance) {
            b.end
        } else {
            b.start
        };
        let ua = a_far
            .minus(corner)
            .normalized()
            .ok_or("Parede sem comprimento.")?;
        let ub = b_far
            .minus(corner)
            .normalized()
            .ok_or("Parede sem comprimento.")?;
        if ua.cross(ub).abs() < 0.05 {
            return Err("As paredes estão alinhadas: não formam canto.".to_owned());
        }
        let layers_of = |wall: &Wall| -> Vec<(String, f64, bool)> {
            match &wall.assembly {
                Some(assembly) if !assembly.layers.is_empty() => assembly
                    .layers
                    .iter()
                    .map(|layer| {
                        (
                            layer.name.clone(),
                            layer.thickness_m,
                            layer.role == super::wall_layers::WallLayerRole::Structure,
                        )
                    })
                    .collect(),
                _ => vec![("Núcleo".to_owned(), wall.thickness(), true)],
            }
        };
        let la = layers_of(a);
        let lb = layers_of(b);
        let total_a: f64 = la.iter().map(|l| l.1).sum();
        let total_b: f64 = lb.iter().map(|l| l.1).sum();
        // Normals of each wall pointing into the corner's inside.
        let side = ua.cross(ub).signum();
        let na = Point::new(-ua.y, ua.x).scaled(side);
        let nb = Point::new(ub.y, -ub.x).scaled(side);
        let length = 0.6_f64.min(a.length()).min(b.length());
        let mut out = Vec::new();
        let mut offset_a = -total_a / 2.0;
        let mut offset_b = -total_b / 2.0;
        for index in 0..la.len().max(lb.len()) {
            let (name, ta, structural) =
                la.get(index)
                    .cloned()
                    .unwrap_or(("".to_owned(), 0.0, false));
            let tb = lb.get(index).map(|l| l.1).unwrap_or(0.0);
            let (o0a, o1a) = (offset_a, offset_a + ta);
            let (o0b, o1b) = (offset_b, offset_b + tb);
            offset_a += ta;
            offset_b += tb;
            // A strip of wall `u` (normal `n`) between offsets, from `start` along u.
            let strip = |u: Point, n: Point, o0: f64, o1: f64, start0: f64, start1: f64| {
                vec![
                    corner.translated(n.scaled(o0)).translated(u.scaled(start0)),
                    corner.translated(n.scaled(o0)).translated(u.scaled(length)),
                    corner.translated(n.scaled(o1)).translated(u.scaled(length)),
                    corner.translated(n.scaled(o1)).translated(u.scaled(start1)),
                ]
            };
            // Where a line at offset o on one wall crosses the line at
            // offset p on the other, measured along the first.
            let cos = ua.dot(ub);
            let sin = ua.cross(ub).abs().max(1e-9);
            let meet = |o: f64, p: f64| (p + o * cos) / sin;
            let butt = structural && index == la.iter().position(|l| l.2).unwrap_or(0);
            let outlines = if butt {
                // A's core runs to the far face of B; B's core stops at A's.
                [
                    strip(
                        ua,
                        na,
                        o0a,
                        o1a,
                        -meet(o0a, total_b / 2.0).abs().min(total_b),
                        -meet(o1a, total_b / 2.0).abs().min(total_b),
                    ),
                    strip(
                        ub,
                        nb,
                        o0b,
                        o1b,
                        meet(o0b, total_a / 2.0).max(0.0),
                        meet(o1b, total_a / 2.0).max(0.0),
                    ),
                ]
            } else {
                // Mitre: both stop on the bisector.
                [
                    strip(ua, na, o0a, o1a, meet(o0a, o0b), meet(o1a, o1b)),
                    strip(ub, nb, o0b, o1b, meet(o0b, o0a), meet(o1b, o1a)),
                ]
            };
            out.push(CornerLayer {
                name,
                structural,
                butt,
                outlines,
            });
        }
        Ok(out)
    }

    /// Sets an arc wall's bulge (0 makes it straight again).
    pub fn set_wall_arc(&mut self, id: u64, sagitta_m: f64) -> Result<(), String> {
        let wall = self
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or("Parede não encontrada.")?;
        let chord = wall.length();
        if !sagitta_m.is_finite() || sagitta_m.abs() > chord * 0.5 + 1e-9 {
            return Err(format!(
                "A flecha do arco vai até metade do vão ({:.2} m): mais que isso é mais de meio círculo.",
                chord * 0.5
            ));
        }
        wall.shape.sagitta_m = sagitta_m;
        Ok(())
    }

    pub fn set_wall_slant(&mut self, id: u64, degrees: f64) -> Result<(), String> {
        if !degrees.is_finite() || degrees.abs() > MAX_SLANT_DEG {
            return Err("A inclinação vai de -60° a 60°.".to_owned());
        }
        let wall = self
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or("Parede não encontrada.")?;
        wall.shape.slant_deg = degrees;
        Ok(())
    }

    pub fn set_wall_profile(
        &mut self,
        id: u64,
        profile: Option<WallProfile>,
    ) -> Result<(), String> {
        let wall = self
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or("Parede não encontrada.")?;
        if let Some(profile) = &profile {
            profile.validate(wall.true_length())?;
        }
        wall.shape.profile = profile;
        Ok(())
    }

    pub fn set_wall_join(&mut self, id: u64, start: bool, allowed: bool) -> Result<(), String> {
        let wall = self
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or("Parede não encontrada.")?;
        wall.shape.disallow_join[usize::from(!start)] = !allowed;
        Ok(())
    }

    /// Whether a wall draws as a straight run with mitred joints (arc
    /// walls draw on their own).
    pub fn is_wall_drawn_straight(&self, wall: &Wall) -> bool {
        self.is_wall_visible(wall) && !wall.is_arc() && wall.shape.curtain.is_none()
    }
}

/// A curtain wall seen from the front: panels, mullions and doors (SVG).
pub fn curtain_elevation_svg(project: &Project, id: u64) -> Option<String> {
    use std::fmt::Write as _;
    let wall = project.walls.iter().find(|w| w.id == id)?;
    let spec = wall.shape.curtain.as_ref()?;
    let layout = project.curtain_layout(id)?;
    let length = wall.true_length();
    let height = wall.mean_height(project.wall_height);
    let scale = 80.0;
    let margin = 40.0;
    let (w, h) = (length * scale + margin * 2.0, height * scale + margin * 2.0);
    let pt = |x: f64, y: f64| (margin + x * scale, margin + (height - y) * scale);
    let mut svg = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\"><rect width=\"{w:.0}\" height=\"{h:.0}\" fill=\"#ffffff\"/>\n"
    );
    for panel in &layout.panels {
        let (x0, y1) = pt(panel.x0, panel.y0);
        let (x1, y0) = pt(panel.x1, panel.y1);
        let fill = match panel.kind {
            super::curtain::PanelKind::Glass => "#d6ecfa",
            super::curtain::PanelKind::Opaque => "#c9ced6",
            super::curtain::PanelKind::Door => "#f5e6c8",
            super::curtain::PanelKind::Empty => "#ffffff",
        };
        let _ = writeln!(
            svg,
            "<rect x=\"{x0:.1}\" y=\"{y0:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"{fill}\" stroke=\"#1d2836\" stroke-width=\"{:.1}\"/>",
            x1 - x0,
            y1 - y0,
            spec.mullion_width_m * scale
        );
        if panel.kind == super::curtain::PanelKind::Door {
            let _ = writeln!(
                svg,
                "<polyline points=\"{x0:.1},{y1:.1} {:.1},{y0:.1} {x1:.1},{y1:.1}\" fill=\"none\" stroke=\"#8ea2b8\" stroke-width=\"1\" stroke-dasharray=\"5 4\"/>",
                (x0 + x1) / 2.0
            );
        }
    }
    let _ = writeln!(
        svg,
        "<text x=\"{margin:.0}\" y=\"{:.0}\" font-family=\"Arial\" font-size=\"12\" fill=\"#1d2836\">Fachada cortina · vidro {:.2} m² · opaco {:.2} m² · portas {} · montantes {:.2} m</text>\n</svg>",
        h - 12.0,
        layout.glass_m2,
        layout.opaque_m2,
        layout.doors,
        layout.mullion_m
    );
    Some(svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(start: Point, end: Point) -> Wall {
        let mut project = Project::default();
        let id = project.add_wall(start, end).unwrap();
        project.walls.into_iter().find(|w| w.id == id).unwrap()
    }

    #[test]
    fn a_half_circle_wall_measures_its_arc_and_passes_through_its_middle() {
        let mut w = wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0));
        w.shape.sagitta_m = 2.0;
        let arc = w.arc().unwrap();
        assert!((arc.radius - 2.0).abs() < 1e-9);
        assert!(arc.center.distance(Point::new(2.0, 0.0)) < 1e-9);
        assert!((w.true_length() - 2.0 * PI).abs() < 1e-9);
        // The middle is 2 m to the left of start → end (plan Y down: -Y).
        let middle = w.point_at(0.5);
        assert!(middle.distance(Point::new(2.0, -2.0)) < 1e-9, "{middle:?}");
        assert!(w.point_at(1.0).distance(w.end) < 1e-9);
        w.shape.sagitta_m = -2.0;
        assert!(w.point_at(0.5).distance(Point::new(2.0, 2.0)) < 1e-9);
        w.shape.sagitta_m = 2.0;
        let band = w.band(0.0, 1.0);
        assert_eq!(band.len(), 2 * (ARC_SEGMENTS + 1));
        assert!(polygon_area(&band) > 0.0);
    }

    #[test]
    fn slant_and_profile_change_the_face_area() {
        let mut w = wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0));
        let plain = w.face_area(2.8);
        assert!((plain - 4.0 * 2.8).abs() < 1e-9);
        w.shape.slant_deg = 60.0;
        assert!((w.face_area(2.8) - plain * 2.0).abs() < 1e-6);
        w.shape.slant_deg = 0.0;
        w.shape.profile = Some(WallProfile {
            outline: vec![[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [2.0, 3.0], [0.0, 2.0]],
            holes: vec![vec![[1.0, 1.0], [1.5, 1.0], [1.5, 1.5], [1.0, 1.5]]],
        });
        assert!((w.face_area(2.8) - (8.0 + 2.0 - 0.25)).abs() < 1e-9);
        assert!(w.shape.profile.as_ref().unwrap().validate(4.0).is_ok());
        assert!(
            WallProfile {
                outline: vec![[0.0, 0.0], [9.0, 0.0], [0.0, 1.0]],
                holes: vec![]
            }
            .validate(4.0)
            .is_err()
        );
    }

    #[test]
    fn a_split_wall_gives_each_piece_its_own_stretch_of_the_profile() {
        let mut project = Project::default();
        let id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let storey = project.wall_height;
        let whole_area = {
            let wall = project.walls.iter_mut().find(|w| w.id == id).unwrap();
            wall.shape.disallow_join = [true, true];
            wall.shape.slant_deg = 10.0;
            // A gable with a small cut-out near the start.
            wall.shape.profile = Some(WallProfile {
                outline: vec![[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [2.0, 3.0], [0.0, 2.0]],
                holes: vec![vec![[1.0, 1.0], [1.5, 1.0], [1.5, 1.5], [1.0, 1.5]]],
            });
            wall.face_area(storey)
        };

        let tail_id = project.split_wall_at(id, Point::new(1.5, 0.0)).unwrap();

        let head = project.walls.iter().find(|w| w.id == id).unwrap();
        let tail = project.walls.iter().find(|w| w.id == tail_id).unwrap();
        // Nothing of the face is lost or counted twice.
        let pieces = head.face_area(storey) + tail.face_area(storey);
        assert!(
            (pieces - whole_area).abs() < 1e-9,
            "{pieces} vs {whole_area}"
        );
        for piece in [head, tail] {
            let profile = piece.shape.profile.as_ref().unwrap();
            assert!(profile.validate(piece.length()).is_ok());
            assert!((piece.shape.slant_deg - 10.0).abs() < 1e-12);
        }
        // The cut ends join; the wall's own ends still refuse to.
        assert_eq!(head.shape.disallow_join, [true, false]);
        assert_eq!(tail.shape.disallow_join, [false, true]);
    }

    #[test]
    fn an_arc_wall_is_not_trimmed_along_its_chord() {
        use crate::domain::element::Element;
        let mut project = Project::default();
        let arc = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        project
            .add_wall(Point::new(2.0, -2.0), Point::new(2.0, 2.0))
            .unwrap();
        project
            .walls
            .iter_mut()
            .find(|w| w.id == arc)
            .unwrap()
            .shape
            .sagitta_m = 0.5;
        let before = project.walls.clone();

        let result = project.trim_element(Element::Wall(arc), Point::new(1.0, 0.0));

        assert!(result.is_err_and(|e| e.contains("arco")));
        assert_eq!(project.walls, before);
    }

    #[test]
    fn extending_a_wall_from_its_start_carries_the_profile_along() {
        use crate::domain::element::Element;
        let mut project = Project::default();
        let id = project
            .add_wall(Point::new(1.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        project
            .add_wall(Point::new(-0.5, -2.0), Point::new(-0.5, 2.0))
            .unwrap();
        project
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .unwrap()
            .shape
            .profile = Some(WallProfile {
            outline: vec![[0.0, 0.0], [3.0, 0.0], [3.0, 2.0], [0.0, 2.0]],
            holes: vec![],
        });

        project
            .extend_element(Element::Wall(id), Point::new(1.1, 0.0))
            .unwrap();

        let wall = project.walls.iter().find(|w| w.id == id).unwrap();
        let added = wall.length() - 3.0;
        assert!(added > 1.0);
        let profile = wall.shape.profile.as_ref().unwrap();
        // The face stays over the same stretch of ground, now further along.
        assert!((profile.outline[0][0] - added).abs() < 1e-9);
        assert!(profile.validate(wall.length()).is_ok());
    }

    #[test]
    fn an_arc_wall_is_not_extended_along_its_chord() {
        use crate::domain::element::Element;
        let mut project = Project::default();
        let arc = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        project
            .add_wall(Point::new(6.0, -2.0), Point::new(6.0, 2.0))
            .unwrap();
        project
            .walls
            .iter_mut()
            .find(|w| w.id == arc)
            .unwrap()
            .shape
            .sagitta_m = 0.5;
        let before = project.walls.clone();

        let result = project.extend_element(Element::Wall(arc), Point::new(3.9, 0.0));

        assert!(result.is_err_and(|e| e.contains("arco")));
        assert_eq!(project.walls, before);
    }

    #[test]
    fn layered_corners_butt_the_core_and_mitre_the_finishes() {
        use crate::domain::wall_layers::{WallAssembly, WallLayer, WallLayerRole};
        let mut project = Project::default();
        let a = project
            .add_wall(Point::new(0.0, 0.0), Point::new(3.0, 0.0))
            .unwrap();
        let b = project
            .add_wall(Point::new(0.0, 0.0), Point::new(0.0, 3.0))
            .unwrap();
        let assembly = WallAssembly {
            name: "Bloco rebocado".to_owned(),
            layers: vec![
                WallLayer::new("Reboco", WallLayerRole::Plaster, 2.0),
                WallLayer::new("Bloco", WallLayerRole::Structure, 14.0),
                WallLayer::new("Reboco", WallLayerRole::Plaster, 2.0),
            ],
        };
        for wall in &mut project.walls {
            wall.assembly = Some(assembly.clone());
        }
        let corner = project.layered_corner(a, b).unwrap();
        assert_eq!(corner.len(), 3);
        assert!(corner[1].butt && corner[1].structural);
        assert!(!corner[0].butt && !corner[2].butt);
        assert!(project.layered_corner(a, a).is_err());

        project.set_wall_join(a, true, false).unwrap();
        assert!(
            project
                .walls
                .iter()
                .find(|w| w.id == a)
                .unwrap()
                .join_disallowed(true)
        );
        assert!(project.set_wall_arc(a, 5.0).is_err());
        assert!(project.set_wall_slant(a, 75.0).is_err());
    }

    #[test]
    fn sagitta_from_three_points_recovers_arc_passing_through_point() {
        let start = Point::new(0.0, 0.0);
        let end = Point::new(4.0, 0.0);
        // Through midpoint (2, -1) -> positive sagitta = 1.0 (plan -Y is left of +X).
        let s = sagitta_from_three_points(start, end, Point::new(2.0, -1.0));
        assert!((s - 1.0).abs() < 1e-6, "expected 1.0, got {s}");
        // Through midpoint (2, +1) -> negative sagitta = -1.0.
        let s_neg = sagitta_from_three_points(start, end, Point::new(2.0, 1.0));
        assert!((s_neg + 1.0).abs() < 1e-6, "expected -1.0, got {s_neg}");
        // Collinear point gives 0.
        assert_eq!(
            sagitta_from_three_points(start, end, Point::new(2.0, 0.0)),
            0.0
        );
        // Arbitrary off-center point lies on the resulting wall arc.
        let through = Point::new(1.0, -0.75);
        let sag = sagitta_from_three_points(start, end, through);
        let mut w = wall(start, end);
        w.shape.sagitta_m = sag;
        let arc = w.arc().unwrap();
        assert!((arc.center.distance(through) - arc.radius).abs() < 1e-4);
    }
}
