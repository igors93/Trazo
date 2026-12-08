//! CAD object snaps (OSNAP): endpoint, midpoint, intersection, centre,
//! perpendicular, tangent, extension and grid.
//!
//! Pure geometry over the project and active draft points, with no UI
//! dependencies.

use serde::{Deserialize, Serialize};

use super::{
    drawing::{Shape, angle_of, angle_within, point_at_angle},
    geometry::{EPSILON, GRID_METERS, POINT_TOLERANCE, Point, line_intersection},
    model::Project,
};

/// A persistent horizontal or vertical user drafting guide line on the plan.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuideLine {
    pub id: u64,
    /// `true` for a horizontal guide (`y = position_m`), `false` for vertical (`x = position_m`).
    pub horizontal: bool,
    /// Position in world plan metres (Y-down internal coordinate).
    pub position_m: f64,
}

impl Project {
    /// Adds a persistent horizontal or vertical drafting guide line.
    pub fn add_guide_line(&mut self, horizontal: bool, position_m: f64) -> Result<u64, String> {
        if !position_m.is_finite() {
            return Err("Posição de linha-guia inválida.".to_owned());
        }
        let id = self.guide_lines.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        self.guide_lines.push(GuideLine {
            id,
            horizontal,
            position_m: (position_m * 1000.0).round() / 1000.0,
        });
        Ok(id)
    }

    #[allow(dead_code)]
    pub fn remove_guide_line(&mut self, id: u64) -> bool {
        let before = self.guide_lines.len();
        self.guide_lines.retain(|g| g.id != id);
        self.guide_lines.len() < before
    }

    pub fn clear_guide_lines(&mut self) -> usize {
        let count = self.guide_lines.len();
        self.guide_lines.clear();
        count
    }
}

/// Which object snap modes are active. All are enabled by default so
/// beginners benefit automatically while professionals can fine-tune them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OsnapSettings {
    pub endpoint: bool,
    pub midpoint: bool,
    pub intersection: bool,
    pub center: bool,
    pub quadrant: bool,
    pub perpendicular: bool,
    pub tangent: bool,
    pub nearest: bool,
    pub extension: bool,
    /// Custom polar tracking increment in degrees (`0` = adaptive 90/45/30/15/5°).
    pub polar_step_deg: u16,
}

impl Default for OsnapSettings {
    fn default() -> Self {
        Self {
            endpoint: true,
            midpoint: true,
            intersection: true,
            center: true,
            quadrant: true,
            perpendicular: true,
            tangent: true,
            nearest: true,
            extension: true,
            polar_step_deg: 0,
        }
    }
}

impl OsnapSettings {
    pub fn any_enabled(self) -> bool {
        self.endpoint
            || self.midpoint
            || self.intersection
            || self.center
            || self.quadrant
            || self.perpendicular
            || self.tangent
            || self.nearest
            || self.extension
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapKind {
    /// End of a wall, corner of a room/terrain, or vertex of a CAD shape.
    Endpoint,
    /// Midpoint of a wall, terrain side, CAD segment or arc.
    Midpoint,
    /// Crossing between two segments, or between a segment/circle and a circle/arc.
    Intersection,
    /// Centre of a circle, arc, ellipse, rectangle or room.
    Center,
    /// Cardinal quadrant point (0°/90°/180°/270°) on a circle, arc or ellipse.
    Quadrant,
    /// Foot of the perpendicular from the active draft start onto a segment or circle.
    Perpendicular,
    /// Point of tangency from the active draft start onto a circle or arc.
    Tangent,
    /// Alignment along the extension of an existing segment or the draft start axes.
    Extension,
    /// A point on the face of a wall (used in measure mode).
    Face,
    /// Nearest point along any wall, CAD segment, guide line or curve.
    Nearest,
    /// A grid intersection.
    Grid,
    /// A magnetic direction from the draft start: a round angle (5°, 15°,
    /// 30°, 45°, 90°...) or parallel/perpendicular to a nearby line (T-12).
    Angle,
}

impl SnapKind {
    pub fn label(self) -> &'static str {
        match self {
            SnapKind::Endpoint => "Ponta",
            SnapKind::Midpoint => "Meio",
            SnapKind::Intersection => "Interseção",
            SnapKind::Center => "Centro",
            SnapKind::Quadrant => "Quadrante",
            SnapKind::Perpendicular => "Perpendicular",
            SnapKind::Tangent => "Tangente",
            SnapKind::Extension => "Prolongamento",
            SnapKind::Face => "Face",
            SnapKind::Nearest => "Mais próximo",
            SnapKind::Grid => "Grade",
            SnapKind::Angle => "Guia",
        }
    }

    fn priority_bias(self, threshold: f64) -> f64 {
        match self {
            SnapKind::Endpoint => 0.0,
            SnapKind::Intersection => 0.05 * threshold,
            SnapKind::Midpoint | SnapKind::Center | SnapKind::Quadrant => 0.10 * threshold,
            SnapKind::Perpendicular | SnapKind::Tangent => 0.15 * threshold,
            SnapKind::Extension => 0.35 * threshold,
            SnapKind::Face => 0.20 * threshold,
            SnapKind::Nearest => 0.40 * threshold,
            SnapKind::Grid => threshold,
            SnapKind::Angle => 0.30 * threshold,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapResult {
    pub point: Point,
    pub kind: SnapKind,
    /// Optional reference segment rendered as a thin dashed tracking line.
    pub guide: Option<(Point, Point)>,
}

struct CircleRef {
    center: Point,
    radius: f64,
    /// `(start_angle, sweep)` when this is an arc; `None` for a full circle.
    arc: Option<(f64, f64)>,
}

impl CircleRef {
    fn contains_angle(&self, angle: f64) -> bool {
        match self.arc {
            Some((start, sweep)) => angle_within(angle, start, sweep),
            None => true,
        }
    }
}

/// Finds the best object snap for `cursor` within `threshold` metres, falling
/// back to the 0.25 m grid when no object snap is in range.
pub fn find_snap(
    project: &Project,
    draft_points: &[Point],
    cursor: Point,
    start: Option<Point>,
    threshold: f64,
    settings: OsnapSettings,
) -> SnapResult {
    let mut segments: Vec<(Point, Point)> = Vec::new();
    let mut endpoints: Vec<Point> = Vec::new();
    let mut midpoints: Vec<Point> = Vec::new();
    let mut centers: Vec<Point> = Vec::new();
    let mut circles: Vec<CircleRef> = Vec::new();

    collect_geometry(
        project,
        draft_points,
        cursor,
        start,
        threshold,
        &mut segments,
        &mut endpoints,
        &mut midpoints,
        &mut centers,
        &mut circles,
    );

    let mut best: Option<(f64, SnapResult)> = None;
    let mut consider = |point: Point, kind: SnapKind, guide: Option<(Point, Point)>| {
        if !point.is_finite() {
            return;
        }
        let distance = cursor.distance(point);
        if distance >= threshold {
            return;
        }
        let score = distance + kind.priority_bias(threshold);
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score < *best_score)
        {
            best = Some((score, SnapResult { point, kind, guide }));
        }
    };

    if settings.endpoint {
        for &pt in &endpoints {
            consider(pt, SnapKind::Endpoint, None);
        }
    }

    if settings.midpoint {
        for &pt in &midpoints {
            consider(pt, SnapKind::Midpoint, None);
        }
    }

    if settings.center {
        for &pt in &centers {
            consider(pt, SnapKind::Center, None);
        }
    }

    if settings.quadrant {
        for circle in &circles {
            for angle in [
                0.0,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
                3.0 * std::f64::consts::FRAC_PI_2,
            ] {
                if circle.contains_angle(angle) {
                    let pt = point_at_angle(circle.center, circle.radius, angle).rounded();
                    consider(pt, SnapKind::Quadrant, None);
                }
            }
        }
        for drawing in &project.drawings {
            if !project.is_drawing_visible(drawing) {
                continue;
            }
            if let Shape::Ellipse {
                center,
                rx,
                ry,
                rotation,
            } = drawing.shape
            {
                let (sin_r, cos_r) = rotation.sin_cos();
                for (lx, ly) in [(rx, 0.0), (-rx, 0.0), (0.0, ry), (0.0, -ry)] {
                    let pt = Point::new(
                        center.x + lx * cos_r - ly * sin_r,
                        center.y + lx * sin_r + ly * cos_r,
                    )
                    .rounded();
                    consider(pt, SnapKind::Quadrant, None);
                }
            }
        }
    }

    if settings.intersection {
        collect_intersections(&segments, &circles, |pt| {
            consider(pt, SnapKind::Intersection, None);
        });
        for (pt, _, _) in project.structural_axis_intersections() {
            consider(pt, SnapKind::Intersection, None);
        }
    }

    if settings.perpendicular
        && let Some(from) = start
    {
        for &(a, b) in &segments {
            if let Some(foot) = perpendicular_foot_on_segment(from, a, b)
                && foot.distance(from) > POINT_TOLERANCE
            {
                consider(foot, SnapKind::Perpendicular, Some((from, foot)));
            }
        }
        for circle in &circles {
            if let Some(dir) = from.minus(circle.center).normalized() {
                for sign in [1.0, -1.0] {
                    let pt = circle.center.translated(dir.scaled(sign * circle.radius));
                    if circle.contains_angle(angle_of(circle.center, pt))
                        && pt.distance(from) > POINT_TOLERANCE
                    {
                        consider(pt, SnapKind::Perpendicular, Some((from, pt)));
                    }
                }
            }
        }
    }

    if settings.tangent
        && let Some(from) = start
    {
        for circle in &circles {
            for pt in tangent_points(from, circle) {
                consider(pt, SnapKind::Tangent, Some((from, pt)));
            }
        }
    }

    if settings.extension {
        let ext_threshold = threshold * 0.85;
        for &(a, b) in &segments {
            if let Some((anchor, projected)) = segment_extension_point(cursor, a, b)
                && cursor.distance(projected) < ext_threshold
            {
                consider(projected, SnapKind::Extension, Some((anchor, projected)));
            }
        }
    }

    if settings.nearest {
        // Nearest point along any wall, CAD segment, guide line, circle or arc.
        let near_threshold = threshold * 0.65;
        for &(a, b) in &segments {
            let (proj, t) = super::geometry::nearest_point_on_segment(cursor, a, b);
            if t > 0.01 && t < 0.99 && cursor.distance(proj) < near_threshold {
                consider(proj.rounded(), SnapKind::Nearest, None);
            }
        }
        for circle in &circles {
            if let Some(dir) = cursor.minus(circle.center).normalized() {
                let pt = circle.center.translated(dir.scaled(circle.radius));
                if circle.contains_angle(angle_of(circle.center, pt))
                    && cursor.distance(pt) < near_threshold
                {
                    consider(pt.rounded(), SnapKind::Nearest, None);
                }
            }
        }
    }

    if let Some((_, result)) = best {
        return result;
    }

    // Fallback: grid snap, with optional axis alignment (extension) to `start`
    // or to nearby wall/room endpoints (smart alignment tracking).
    let mut grid_point = cursor.snapped_to(GRID_METERS);
    if settings.extension {
        if let Some(from) = start {
            let mut aligned = false;
            if (cursor.x - from.x).abs() < threshold {
                grid_point.x = from.x;
                aligned = true;
            }
            if (cursor.y - from.y).abs() < threshold {
                grid_point.y = from.y;
                aligned = true;
            }
            if aligned && grid_point.distance(from) > POINT_TOLERANCE {
                return SnapResult {
                    point: grid_point,
                    kind: SnapKind::Extension,
                    guide: Some((from, grid_point)),
                };
            }
        }

        // Remote X/Y alignment tracking to nearby existing endpoints (within 15 m).
        let align_tol = threshold * 0.65;
        let mut best_x: Option<(f64, Point)> = None;
        let mut best_y: Option<(f64, Point)> = None;
        for &pt in &endpoints {
            if pt.distance(cursor) > 15.0 {
                continue;
            }
            let dx = (cursor.x - pt.x).abs();
            if dx < align_tol
                && (cursor.y - pt.y).abs() > threshold
                && best_x.is_none_or(|(d, _)| dx < d)
            {
                best_x = Some((dx, pt));
            }
            let dy = (cursor.y - pt.y).abs();
            if dy < align_tol
                && (cursor.x - pt.x).abs() > threshold
                && best_y.is_none_or(|(d, _)| dy < d)
            {
                best_y = Some((dy, pt));
            }
        }
        match (best_x, best_y) {
            (Some((_, ax)), Some((_, ay))) => {
                let pt = Point::new(ax.x, ay.y).rounded();
                return SnapResult {
                    point: pt,
                    kind: SnapKind::Extension,
                    guide: Some((ax, pt)),
                };
            }
            (Some((_, ax)), None) => {
                let pt = Point::new(ax.x, grid_point.y).rounded();
                return SnapResult {
                    point: pt,
                    kind: SnapKind::Extension,
                    guide: Some((ax, pt)),
                };
            }
            (None, Some((_, ay))) => {
                let pt = Point::new(grid_point.x, ay.y).rounded();
                return SnapResult {
                    point: pt,
                    kind: SnapKind::Extension,
                    guide: Some((ay, pt)),
                };
            }
            (None, None) => {}
        }
    }

    SnapResult {
        point: grid_point,
        kind: SnapKind::Grid,
        guide: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_geometry(
    project: &Project,
    draft_points: &[Point],
    cursor: Point,
    start: Option<Point>,
    threshold: f64,
    segments: &mut Vec<(Point, Point)>,
    endpoints: &mut Vec<Point>,
    midpoints: &mut Vec<Point>,
    centers: &mut Vec<Point>,
    circles: &mut Vec<CircleRef>,
) {
    let use_spatial = project.walls.len() + project.drawings.len() + project.rooms.len() >= 24;
    let (query_min, query_max) = {
        let pad = threshold.abs().max(1.5) * 4.0;
        let mut min = Point::new(cursor.x - pad, cursor.y - pad);
        let mut max = Point::new(cursor.x + pad, cursor.y + pad);
        if let Some(from) = start {
            min.x = min.x.min(from.x - pad);
            min.y = min.y.min(from.y - pad);
            max.x = max.x.max(from.x + pad);
            max.y = max.y.max(from.y + pad);
        }
        (min, max)
    };
    let spatial = use_spatial.then(|| project.cached_spatial_index());

    let wall_indices: Option<Vec<usize>> = spatial
        .as_ref()
        .map(|idx| idx.wall_candidates_in_box(query_min, query_max));
    if let Some(indices) = &wall_indices {
        for &i in indices {
            if let Some(wall) = project.walls.get(i) {
                segments.push((wall.start, wall.end));
                endpoints.push(wall.start);
                endpoints.push(wall.end);
                midpoints.push(wall.start.midpoint(wall.end));
            }
        }
    } else {
        for wall in &project.walls {
            segments.push((wall.start, wall.end));
            endpoints.push(wall.start);
            endpoints.push(wall.end);
            midpoints.push(wall.start.midpoint(wall.end));
        }
    }

    if let Some(terrain) = &project.terrain {
        let corners = terrain.outline();
        endpoints.extend_from_slice(&corners);
        for i in 0..corners.len() {
            let a = corners[i];
            let b = corners[(i + 1) % corners.len()];
            segments.push((a, b));
            midpoints.push(a.midpoint(b));
        }
    }

    // Vector PDF / SVG underlay segments become direct OSNAP targets (Phase 3.8).
    for underlay in &project.underlays {
        if !underlay.visible || underlay.vector_segments.is_empty() {
            continue;
        }
        for (a, b) in underlay.world_vector_segments() {
            segments.push((a, b));
            endpoints.push(a);
            endpoints.push(b);
            midpoints.push(a.midpoint(b));
        }
    }

    let push_room_center = |room: &super::model::Room, centers: &mut Vec<Point>| {
        if let Some(poly) = project.room_polygon(room)
            && !poly.is_empty()
        {
            let (mut sx, mut sy) = (0.0, 0.0);
            for pt in &poly {
                sx += pt.x;
                sy += pt.y;
            }
            centers.push(Point::new(sx / poly.len() as f64, sy / poly.len() as f64));
        }
    };
    if let Some(idx) = &spatial {
        for i in idx.room_candidates_in_box(query_min, query_max) {
            if let Some(room) = project.rooms.get(i) {
                push_room_center(room, centers);
            }
        }
    } else {
        for room in &project.rooms {
            push_room_center(room, centers);
        }
    }

    let drawing_indices: Option<Vec<usize>> = spatial
        .as_ref()
        .map(|idx| idx.drawing_candidates_in_box(query_min, query_max));
    let drawing_iter: Vec<&super::drawing::Drawing> = match &drawing_indices {
        Some(indices) => indices
            .iter()
            .filter_map(|&i| project.drawings.get(i))
            .collect(),
        None => project.drawings.iter().collect(),
    };
    for drawing in drawing_iter {
        match &drawing.shape {
            Shape::Line { start, end } => {
                segments.push((*start, *end));
                endpoints.push(*start);
                endpoints.push(*end);
                midpoints.push(start.midpoint(*end));
            }
            Shape::Polyline { points, closed } => {
                endpoints.extend(points.iter().copied());
                for pair in points.windows(2) {
                    segments.push((pair[0], pair[1]));
                    midpoints.push(pair[0].midpoint(pair[1]));
                }
                if *closed
                    && points.len() >= 2
                    && let Some(&a) = points.last()
                {
                    let b = points[0];
                    segments.push((a, b));
                    midpoints.push(a.midpoint(b));
                }
                if drawing.shape.is_rectangle() && points.len() == 4 {
                    centers.push(points[0].midpoint(points[2]));
                }
            }
            Shape::Circle { center, radius } => {
                centers.push(*center);
                circles.push(CircleRef {
                    center: *center,
                    radius: *radius,
                    arc: None,
                });
            }
            Shape::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                centers.push(*center);
                endpoints.push(point_at_angle(*center, *radius, *start));
                endpoints.push(point_at_angle(*center, *radius, *start + *sweep));
                midpoints.push(point_at_angle(*center, *radius, *start + *sweep * 0.5));
                circles.push(CircleRef {
                    center: *center,
                    radius: *radius,
                    arc: Some((*start, *sweep)),
                });
            }
            Shape::Ellipse { center, .. } => {
                centers.push(*center);
            }
            Shape::Spline { points, .. } => {
                endpoints.extend(points.iter().copied());
            }
            Shape::PointMarker { position } => {
                endpoints.push(*position);
            }
            Shape::ConstructionLine { origin, direction } => {
                let dir = direction.normalized().unwrap_or(Point::new(1.0, 0.0));
                endpoints.push(*origin);
                segments.push((
                    origin.translated(dir.scaled(-50.0)),
                    origin.translated(dir.scaled(50.0)),
                ));
            }
        }
    }

    for guide in &project.guide_lines {
        if guide.horizontal {
            segments.push((
                Point::new(cursor.x - 100.0, guide.position_m),
                Point::new(cursor.x + 100.0, guide.position_m),
            ));
        } else {
            segments.push((
                Point::new(guide.position_m, cursor.y - 100.0),
                Point::new(guide.position_m, cursor.y + 100.0),
            ));
        }
    }

    endpoints.extend(draft_points.iter().copied());
    for pair in draft_points.windows(2) {
        segments.push((pair[0], pair[1]));
        midpoints.push(pair[0].midpoint(pair[1]));
    }
}

fn collect_intersections(
    segments: &[(Point, Point)],
    circles: &[CircleRef],
    mut emit: impl FnMut(Point),
) {
    const PARAM_TOL: f64 = 1e-6;
    for i in 0..segments.len() {
        let (a, b) = segments[i];
        for &(c, d) in &segments[(i + 1)..] {
            if let Some((pt, t, u)) = line_intersection(a, b, c, d)
                && (-PARAM_TOL..=1.0 + PARAM_TOL).contains(&t)
                && (-PARAM_TOL..=1.0 + PARAM_TOL).contains(&u)
            {
                emit(pt);
            }
        }
        for circle in circles {
            for pt in segment_circle_intersections(a, b, circle) {
                emit(pt);
            }
        }
    }
    for i in 0..circles.len() {
        for other in &circles[(i + 1)..] {
            for pt in circle_circle_intersections(&circles[i], other) {
                emit(pt);
            }
        }
    }
}

fn segment_circle_intersections(a: Point, b: Point, circle: &CircleRef) -> Vec<Point> {
    let d = b.minus(a);
    let f = a.minus(circle.center);
    let qa = d.dot(d);
    if qa <= EPSILON * EPSILON {
        return Vec::new();
    }
    let qb = 2.0 * f.dot(d);
    let qc = f.dot(f) - circle.radius * circle.radius;
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < -EPSILON {
        return Vec::new();
    }
    let root = disc.max(0.0).sqrt();
    let mut out = Vec::new();
    for sign in [-1.0, 1.0] {
        let t = (-qb + sign * root) / (2.0 * qa);
        if (-1e-6..=1.0 + 1e-6).contains(&t) {
            let pt = a.lerp(b, t.clamp(0.0, 1.0));
            if circle.contains_angle(angle_of(circle.center, pt)) {
                out.push(pt);
            }
        }
        if root <= EPSILON {
            break;
        }
    }
    out
}

fn circle_circle_intersections(c1: &CircleRef, c2: &CircleRef) -> Vec<Point> {
    let d = c1.center.distance(c2.center);
    if d <= EPSILON
        || d > c1.radius + c2.radius + EPSILON
        || d < (c1.radius - c2.radius).abs() - EPSILON
    {
        return Vec::new();
    }
    let a = (c1.radius * c1.radius - c2.radius * c2.radius + d * d) / (2.0 * d);
    let h = (c1.radius * c1.radius - a * a).max(0.0).sqrt();
    let dir = c2.center.minus(c1.center).scaled(1.0 / d);
    let mid = c1.center.translated(dir.scaled(a));
    let perp = Point::new(-dir.y, dir.x);
    let mut out = Vec::new();
    for sign in [-1.0, 1.0] {
        let pt = mid.translated(perp.scaled(sign * h));
        if c1.contains_angle(angle_of(c1.center, pt)) && c2.contains_angle(angle_of(c2.center, pt))
        {
            out.push(pt);
        }
        if h <= EPSILON {
            break;
        }
    }
    out
}

fn perpendicular_foot_on_segment(from: Point, a: Point, b: Point) -> Option<Point> {
    let d = b.minus(a);
    let len_sq = d.dot(d);
    if len_sq <= EPSILON * EPSILON {
        return None;
    }
    let t = from.minus(a).dot(d) / len_sq;
    (0.0..=1.0).contains(&t).then(|| a.lerp(b, t))
}

fn tangent_points(from: Point, circle: &CircleRef) -> Vec<Point> {
    let d = from.distance(circle.center);
    if d <= circle.radius + POINT_TOLERANCE {
        return Vec::new();
    }
    let base = angle_of(circle.center, from);
    let alpha = (circle.radius / d).clamp(-1.0, 1.0).acos();
    let mut out = Vec::new();
    for angle in [base + alpha, base - alpha] {
        if circle.contains_angle(angle) {
            out.push(point_at_angle(circle.center, circle.radius, angle));
        }
    }
    out
}

/// Projects `cursor` onto the extension of segment `a`-`b` beyond its endpoints.
/// Returns `(nearest_endpoint, projected_point)`.
fn segment_extension_point(cursor: Point, a: Point, b: Point) -> Option<(Point, Point)> {
    let d = b.minus(a);
    let len_sq = d.dot(d);
    if len_sq <= EPSILON * EPSILON {
        return None;
    }
    let t = cursor.minus(a).dot(d) / len_sq;
    if (-1e-4..=1.0 + 1e-4).contains(&t) {
        return None;
    }
    let anchor = if t < 0.0 { a } else { b };
    Some((anchor, a.lerp(b, t)))
}

/// Angle steps the drafting guides lock to, coarsest first (T-12).
pub const GUIDE_STEPS_DEG: [f64; 5] = [90.0, 45.0, 30.0, 15.0, 5.0];
/// How close (degrees) a direction must come to a guide to lock to it.
pub const GUIDE_TOLERANCE_DEG: f64 = 2.0;
/// Below this length (metres) the direction is too unsteady to guide.
const GUIDE_MIN_LENGTH: f64 = 0.20;
/// Lines farther than this from the start and the pointer are not neighbours.
const GUIDE_NEIGHBOUR_M: f64 = 1.5;

/// What a drafting guide locked the direction to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuideKind {
    /// A whole multiple of this step, in degrees.
    Step(f64),
    /// Parallel to a nearby line.
    Parallel,
    /// Perpendicular to a nearby line.
    Perpendicular,
}

/// A direction from the draft start locked by the magnetic guides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngleGuide {
    /// The pointer moved onto the guide.
    pub point: Point,
    /// The guide's direction in [0, 360): degrees counter-clockwise from +X
    /// as seen on the plan (its Y grows downwards), like typed polar input.
    pub angle_deg: f64,
    pub kind: GuideKind,
    /// The neighbouring line a parallel or perpendicular guide follows.
    pub reference: Option<(Point, Point)>,
}

/// An angle as the ruler shows it: −180° to 180°, whole degrees when round.
pub fn format_guide_angle(degrees: f64) -> String {
    let folded = if degrees > 180.0 {
        degrees - 360.0
    } else {
        degrees
    };
    if (folded - folded.round()).abs() < 0.05 {
        format!("{:.0}°", folded.round())
    } else {
        format!("{folded:.1}°").replace('.', ",")
    }
}

/// The smaller difference between two directions, in degrees (opposite
/// directions are 180° apart).
fn angle_gap(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// A guide direction: how far off it is, its angle, kind and line.
type Candidate = (f64, f64, GuideKind, Option<(Point, Point)>);

fn consider(
    best: &mut Option<Candidate>,
    current: f64,
    angle: f64,
    kind: GuideKind,
    reference: Option<(Point, Point)>,
    slack: f64,
) {
    let gap = angle_gap(current, angle);
    if gap <= slack && best.is_none_or(|(best_gap, ..)| gap < best_gap - 1e-9) {
        *best = Some((gap, angle.rem_euclid(360.0), kind, reference));
    }
}

/// Locks the direction from `start` to `cursor` to the nearest magnetic
/// guide within `tolerance_deg`: parallel or perpendicular to a line that
/// passes near the start or the pointer (the draft's previous side
/// included), else a whole multiple of 90°, 45°, 30°, 15° or 5°. `None`
/// when the pointer is too close to the start or no guide is near.
#[cfg(test)]
pub fn angle_guide(
    project: &Project,
    draft_points: &[Point],
    start: Point,
    cursor: Point,
    tolerance_deg: f64,
) -> Option<AngleGuide> {
    angle_guide_with_step(project, draft_points, start, cursor, tolerance_deg, 0)
}

/// Like [`angle_guide`], but when `polar_step_deg > 0` locks polar tracking
/// strictly to multiples of `polar_step_deg` degrees (e.g. 5°, 15°, 30°, 45°, 90°).
pub fn angle_guide_with_step(
    project: &Project,
    draft_points: &[Point],
    start: Point,
    cursor: Point,
    tolerance_deg: f64,
    polar_step_deg: u16,
) -> Option<AngleGuide> {
    let offset = cursor.minus(start);
    let length = offset.length();
    if !length.is_finite() || length < GUIDE_MIN_LENGTH {
        return None;
    }
    let current = (-offset.y).atan2(offset.x).to_degrees().rem_euclid(360.0);
    let tolerance = tolerance_deg.clamp(0.1, 10.0);

    let mut neighbours: Vec<(Point, Point)> = Vec::new();
    if let [.., before, last] = draft_points
        && last.near(start, POINT_TOLERANCE * 4.0)
    {
        neighbours.push((*before, *last));
    }
    let near = |a: Point, b: Point| {
        super::geometry::distance_to_segment(start, a, b) <= GUIDE_NEIGHBOUR_M
            || super::geometry::distance_to_segment(cursor, a, b) <= GUIDE_NEIGHBOUR_M
    };
    for wall in &project.walls {
        if near(wall.start, wall.end) {
            neighbours.push((wall.start, wall.end));
        }
    }
    for drawing in &project.drawings {
        if let Shape::Line { start: a, end: b } = drawing.shape
            && near(a, b)
        {
            neighbours.push((a, b));
        }
    }

    let mut best: Option<Candidate> = None;
    for (a, b) in &neighbours {
        let along = b.minus(*a);
        if along.length() <= EPSILON {
            continue;
        }
        let base = (-along.y).atan2(along.x).to_degrees();
        for (turn, kind) in [
            (0.0, GuideKind::Parallel),
            (180.0, GuideKind::Parallel),
            (90.0, GuideKind::Perpendicular),
            (270.0, GuideKind::Perpendicular),
        ] {
            consider(
                &mut best,
                current,
                base + turn,
                kind,
                Some((*a, *b)),
                tolerance,
            );
        }
    }
    // A line guide wins over a round angle; coarse steps win over fine ones.
    if best.is_none() {
        if polar_step_deg > 0 {
            let step = f64::from(polar_step_deg.clamp(1, 90));
            let nearest = (current / step).round() * step;
            consider(
                &mut best,
                current,
                nearest,
                GuideKind::Step(step),
                None,
                tolerance,
            );
        } else {
            for step in GUIDE_STEPS_DEG {
                let slack = if step >= 15.0 {
                    tolerance
                } else {
                    tolerance * 0.5
                };
                let nearest = (current / step).round() * step;
                consider(
                    &mut best,
                    current,
                    nearest,
                    GuideKind::Step(step),
                    None,
                    slack,
                );
                if best.is_some() {
                    break;
                }
            }
        }
    }
    let (gap, angle, kind, reference) = best?;
    let radians = angle.to_radians();
    let direction = Point::new(radians.cos(), -radians.sin());
    let reach = length * gap.to_radians().cos();
    Some(AngleGuide {
        point: start.translated(direction.scaled(reach)),
        angle_deg: angle,
        kind,
        reference,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quadrant_nearest_polar_step_and_guide_lines_work() {
        let mut project = Project::default();
        project
            .add_drawing(Shape::Circle {
                center: Point::new(0.0, 0.0),
                radius: 2.0,
            })
            .unwrap();
        let hit = find_snap(
            &project,
            &[],
            Point::new(2.05, 0.02),
            None,
            0.3,
            OsnapSettings::default(),
        );
        assert_eq!(hit.kind, SnapKind::Quadrant);
        assert!(hit.point.near(Point::new(2.0, 0.0), 1e-4));

        // General nearest snap on a 2D CAD line.
        project
            .add_drawing(Shape::Line {
                start: Point::new(10.0, 0.0),
                end: Point::new(14.0, 0.0),
            })
            .unwrap();
        let near_hit = find_snap(
            &project,
            &[],
            Point::new(11.1, 0.03),
            None,
            0.3,
            OsnapSettings::default(),
        );
        assert_eq!(near_hit.kind, SnapKind::Nearest);
        assert!(near_hit.point.near(Point::new(11.1, 0.0), 1e-3));

        // Persistent guide lines intersect and snap cleanly.
        project.add_guide_line(true, 5.0).unwrap();
        project.add_guide_line(false, 6.0).unwrap();
        let guide_hit = find_snap(
            &project,
            &[],
            Point::new(6.02, 5.02),
            None,
            0.3,
            OsnapSettings::default(),
        );
        assert_eq!(guide_hit.kind, SnapKind::Intersection);
        assert!(guide_hit.point.near(Point::new(6.0, 5.0), 1e-3));

        // Custom polar tracking step (45° ignores 30°).
        let at_30 = Point::new(
            3.0 * 30f64.to_radians().cos(),
            -3.0 * 30f64.to_radians().sin(),
        );
        assert!(angle_guide_with_step(&project, &[], Point::ORIGIN, at_30, 2.0, 45).is_none());
        let at_45 = Point::new(
            3.0 * 45f64.to_radians().cos(),
            -3.0 * 45f64.to_radians().sin(),
        );
        let g45 = angle_guide_with_step(&project, &[], Point::ORIGIN, at_45, 2.0, 45).unwrap();
        assert!((g45.angle_deg - 45.0).abs() < 1e-6);
    }
    use crate::domain::drawing::Shape;

    #[test]
    fn snaps_to_midpoint_intersection_center_perpendicular_tangent_and_extension() {
        let mut project = Project::default();
        // Two crossing walls: (0,0)-(4,0) and (2,-2)-(2,2).
        project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        project
            .add_wall(Point::new(2.0, -2.0), Point::new(2.0, 2.0))
            .unwrap();
        // A circle centred at (10, 0) with radius 2.
        project
            .add_drawing(Shape::Circle {
                center: Point::new(10.0, 0.0),
                radius: 2.0,
            })
            .unwrap();
        let all = OsnapSettings::default();

        // Intersection at (2, 0) (also midpoint of both walls; intersection has higher priority).
        let hit = find_snap(&project, &[], Point::new(2.02, 0.01), None, 0.2, all);
        assert_eq!(hit.kind, SnapKind::Intersection);
        assert!(hit.point.near(Point::new(2.0, 0.0), 1e-4));

        // Midpoint of a non-intersecting wall (0, 6)-(4, 6) -> (2, 6).
        project
            .add_wall(Point::new(0.0, 6.0), Point::new(4.0, 6.0))
            .unwrap();
        let mid = find_snap(&project, &[], Point::new(2.03, 5.98), None, 0.2, all);
        assert_eq!(mid.kind, SnapKind::Midpoint);
        assert!(mid.point.near(Point::new(2.0, 6.0), 1e-4));

        // Circle centre at (10, 0).
        let center = find_snap(&project, &[], Point::new(10.04, 0.02), None, 0.2, all);
        assert_eq!(center.kind, SnapKind::Center);
        assert!(center.point.near(Point::new(10.0, 0.0), 1e-4));

        // Perpendicular from (1, 4) onto wall (0, 6)-(4, 6) -> (1, 6).
        let perp = find_snap(
            &project,
            &[],
            Point::new(1.02, 6.03),
            Some(Point::new(1.0, 4.0)),
            0.2,
            all,
        );
        assert_eq!(perp.kind, SnapKind::Perpendicular);
        assert!(perp.point.near(Point::new(1.0, 6.0), 1e-4));
        assert!(perp.guide.is_some());

        // Tangent from (6, 0) to circle (10, 0), r = 2:
        // cos(alpha) = 2/4 = 0.5 -> alpha = 60°, x = 10 - 1 = 9, y = ±sqrt(3).
        let tan = find_snap(
            &project,
            &[],
            Point::new(9.02, 1.72),
            Some(Point::new(6.0, 0.0)),
            0.2,
            all,
        );
        assert_eq!(tan.kind, SnapKind::Tangent);
        assert!(tan.point.near(Point::new(9.0, 3.0_f64.sqrt()), 1e-3));

        // Extension beyond wall (0, 6)-(4, 6) at (5.3, 6.04) -> (5.3, 6.0).
        let ext = find_snap(&project, &[], Point::new(5.3, 6.04), None, 0.2, all);
        assert_eq!(ext.kind, SnapKind::Extension);
        assert!((ext.point.y - 6.0).abs() < 1e-4);
        assert!(ext.guide.is_some());
    }

    #[test]
    fn snaps_circle_and_arc_intersections_and_respects_arc_span() {
        let mut project = Project::default();
        // Horizontal line y = 0 from x = -5 to x = 5.
        project
            .add_drawing(Shape::Line {
                start: Point::new(-5.0, 0.0),
                end: Point::new(5.0, 0.0),
            })
            .unwrap();
        // Upper-half arc around (0, 0) with radius 2: angles 0..=PI (in plan coords: +y side).
        project
            .add_drawing(Shape::Arc {
                center: Point::new(0.0, 0.0),
                radius: 2.0,
                start: 0.0,
                sweep: std::f64::consts::PI,
            })
            .unwrap();
        // Full circle centred at (3, 0) with radius 2 (intersects arc at x = 1.5, y = +sqrt(1.75)).
        project
            .add_drawing(Shape::Circle {
                center: Point::new(3.0, 0.0),
                radius: 2.0,
            })
            .unwrap();

        let all = OsnapSettings::default();
        // Arc midpoint at angle PI/2 -> (0, 2).
        let arc_mid = find_snap(&project, &[], Point::new(0.02, 2.01), None, 0.2, all);
        assert_eq!(arc_mid.kind, SnapKind::Midpoint);
        assert!(arc_mid.point.near(Point::new(0.0, 2.0), 1e-4));

        // Circle-arc intersection on the arc's valid half (y > 0).
        let y = (4.0_f64 - 2.25).sqrt();
        let hit_valid = find_snap(&project, &[], Point::new(1.51, y + 0.01), None, 0.2, all);
        assert_eq!(hit_valid.kind, SnapKind::Intersection);
        assert!(hit_valid.point.near(Point::new(1.5, y), 1e-3));

        // Symmetric point (1.5, -y) is NOT on the arc, so it must not snap as Intersection.
        let hit_outside = find_snap(&project, &[], Point::new(1.51, -y - 0.01), None, 0.2, all);
        assert_ne!(hit_outside.kind, SnapKind::Intersection);

        // Segment-circle intersection at (5, 0) is also the line endpoint -> Endpoint wins priority.
        let corner = find_snap(&project, &[], Point::new(5.01, 0.01), None, 0.2, all);
        assert_eq!(corner.kind, SnapKind::Endpoint);
        assert!(corner.point.near(Point::new(5.0, 0.0), 1e-4));

        // Segment-circle intersection at (1, 0) is strictly interior -> Intersection.
        let seg_circ = find_snap(&project, &[], Point::new(1.01, 0.02), None, 0.2, all);
        assert_eq!(seg_circ.kind, SnapKind::Intersection);
        assert!(seg_circ.point.near(Point::new(1.0, 0.0), 1e-4));
    }

    #[test]
    fn disabling_individual_osnap_modes_and_snapping_to_draft_points() {
        let mut project = Project::default();
        project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let no_mid = OsnapSettings {
            midpoint: false,
            extension: false,
            nearest: false,
            ..Default::default()
        };
        // Midpoint at (2, 0) is ignored when midpoint OSNAP is disabled; falls back to grid.
        let hit = find_snap(&project, &[], Point::new(2.03, 0.02), None, 0.2, no_mid);
        assert_eq!(hit.kind, SnapKind::Grid);

        // Active polygon/polyline draft points expose endpoints and midpoints.
        let draft = [Point::new(1.0, 3.0), Point::new(5.0, 3.0)];
        let draft_end = find_snap(
            &project,
            &draft,
            Point::new(1.02, 3.01),
            None,
            0.2,
            OsnapSettings::default(),
        );
        assert_eq!(draft_end.kind, SnapKind::Endpoint);
        assert!(draft_end.point.near(Point::new(1.0, 3.0), 1e-4));

        let draft_mid = find_snap(
            &project,
            &draft,
            Point::new(3.01, 3.02),
            None,
            0.2,
            OsnapSettings::default(),
        );
        assert_eq!(draft_mid.kind, SnapKind::Midpoint);
        assert!(draft_mid.point.near(Point::new(3.0, 3.0), 1e-4));
    }

    fn polar(degrees: f64, length: f64) -> Point {
        let radians = degrees.to_radians();
        Point::new(radians.cos() * length, -radians.sin() * length)
    }

    #[test]
    fn drafting_guides_lock_to_round_angles_and_neighbouring_lines() {
        let empty = Project::default();
        let start = Point::new(0.0, 0.0);
        // 31° is near 30°: the pointer moves onto the 30° ray.
        let guide = angle_guide(&empty, &[], start, polar(31.0, 3.0), GUIDE_TOLERANCE_DEG).unwrap();
        assert!((guide.angle_deg - 30.0).abs() < 1e-9);
        assert_eq!(guide.kind, GuideKind::Step(30.0));
        assert_eq!(format_guide_angle(guide.angle_deg), "30°");
        assert_eq!(format_guide_angle(270.0), "-90°");
        // About 1° off the horizontal: back on 0°.
        let flat = angle_guide(
            &empty,
            &[],
            start,
            Point::new(4.0, 0.07),
            GUIDE_TOLERANCE_DEG,
        )
        .unwrap();
        assert!(flat.point.y.abs() < 1e-9 && (flat.point.x - 4.0).abs() < 0.01);
        // 22,6° is near no 15°/30° step and more than half the slack from 20° or 25°.
        assert!(angle_guide(&empty, &[], start, polar(22.6, 2.0), GUIDE_TOLERANCE_DEG).is_none());
        // Too close to the start: no guide.
        assert!(
            angle_guide(
                &empty,
                &[],
                start,
                Point::new(0.1, 0.01),
                GUIDE_TOLERANCE_DEG
            )
            .is_none()
        );

        // A slanted wall nearby: drawing alongside locks parallel to it even
        // though 37° is no round angle, and across it locks perpendicular.
        let mut project = Project::default();
        let far = polar(37.0, 5.0);
        project
            .add_wall(Point::new(0.0, 1.0), Point::new(far.x, far.y + 1.0))
            .unwrap();
        let parallel =
            angle_guide(&project, &[], start, polar(36.0, 3.0), GUIDE_TOLERANCE_DEG).unwrap();
        assert_eq!(parallel.kind, GuideKind::Parallel);
        assert!((parallel.angle_deg - 37.0).abs() < 1e-6);
        let square =
            angle_guide(&project, &[], start, polar(126.0, 2.0), GUIDE_TOLERANCE_DEG).unwrap();
        assert_eq!(square.kind, GuideKind::Perpendicular);
        assert!((square.angle_deg - 127.0).abs() < 1e-6);
    }

    #[test]
    fn nearest_on_wall_and_remote_alignment_tracking_work() {
        let mut project = Project::default();
        // Diagonal wall from (0, 0) to (4, 3): interior point (1.2, 0.9) is off the 0.25 m grid.
        assert!(
            project
                .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 3.0))
                .is_some()
        );
        let near_hit = find_snap(
            &project,
            &[],
            Point::new(1.22, 0.88),
            None,
            0.20,
            OsnapSettings::default(),
        );
        assert_eq!(near_hit.kind, SnapKind::Nearest);
        assert!(near_hit.point.distance(Point::new(1.2, 0.9)) < 0.03);

        // Remote X alignment tracking to wall endpoint (4, 3) when cursor is at (4.04, 7.0).
        let align_hit = find_snap(
            &project,
            &[],
            Point::new(4.04, 7.0),
            None,
            0.20,
            OsnapSettings::default(),
        );
        assert_eq!(align_hit.kind, SnapKind::Extension);
        assert!((align_hit.point.x - 4.0).abs() < 1e-6);
        assert!(align_hit.guide.is_some());
    }

    #[test]
    fn osnap_snaps_directly_to_vector_underlay_segments() {
        let mut project = Project::default();
        let uid = project.add_underlay(
            "PDF Vetorial".to_owned(),
            "planta.pdf".to_owned(),
            1,
            200,
            100,
            Point::new(0.0, 0.0),
            10.0, // world size: 10.0 m × 5.0 m
            None,
        );
        // Segment from (0.1, 0.2) to (0.9, 0.2) => world (1.0, 1.0) to (9.0, 1.0), midpoint (5.0, 1.0)
        project.set_underlay_vector_segments(uid, vec![([0.1, 0.2], [0.9, 0.2])]);

        let end_hit = find_snap(
            &project,
            &[],
            Point::new(1.04, 1.03),
            None,
            0.20,
            OsnapSettings::default(),
        );
        assert_eq!(end_hit.kind, SnapKind::Endpoint);
        assert!(end_hit.point.near(Point::new(1.0, 1.0), 1e-3));

        let mid_hit = find_snap(
            &project,
            &[],
            Point::new(5.02, 0.98),
            None,
            0.20,
            OsnapSettings::default(),
        );
        assert_eq!(mid_hit.kind, SnapKind::Midpoint);
        assert!(mid_hit.point.near(Point::new(5.0, 1.0), 1e-3));
    }
}
