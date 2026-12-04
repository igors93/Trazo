//! Line intersections and projections onto segments.

use super::{EPSILON, POINT_TOLERANCE, Point};

/// Where the lines through `a`-`b` and `c`-`d` cross, with the parameters
/// along each (`a + t(b - a)`, `c + u(d - c)`); `None` when parallel.
pub fn line_intersection(a: Point, b: Point, c: Point, d: Point) -> Option<(Point, f64, f64)> {
    let r = b.minus(a);
    let s = d.minus(c);
    let denominator = r.cross(s);
    // Parallel within a micro-radian.
    if denominator.abs() <= 1e-6 * r.length() * s.length() {
        return None;
    }
    let offset = c.minus(a);
    let t = offset.cross(s) / denominator;
    let u = offset.cross(r) / denominator;
    Some((a.lerp(b, t), t, u))
}

/// Distance from `point` to the segment `start`-`end`.
pub fn distance_to_segment(point: Point, start: Point, end: Point) -> f64 {
    nearest_point_on_segment(point, start, end)
        .0
        .distance(point)
}

pub fn nearest_point_on_segment(point: Point, start: Point, end: Point) -> (Point, f64) {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let length_squared = dx * dx + dy * dy;
    if length_squared <= EPSILON * EPSILON {
        return (start, 0.0);
    }
    let t =
        (((point.x - start.x) * dx + (point.y - start.y) * dy) / length_squared).clamp(0.0, 1.0);
    (Point::new(start.x + t * dx, start.y + t * dy), t)
}

/// Whether the segments cross at a point inside both (touching ends do
/// not count).
pub(super) fn segments_cross(p1: Point, p2: Point, p3: Point, p4: Point) -> bool {
    let Some((_, t, u)) = line_intersection(p1, p2, p3, p4) else {
        return false;
    };
    let inner = |value: f64, length: f64| {
        let margin = POINT_TOLERANCE / length.max(EPSILON);
        value > margin && value < 1.0 - margin
    };
    inner(t, p1.distance(p2)) && inner(u, p3.distance(p4))
}
