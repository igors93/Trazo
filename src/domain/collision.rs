//! Exact 2D convex collision detection (SAT + MTV + Sutherland–Hodgman clipping),
//! vertical Z-layer separation, and placement/movement conflict prevention for
//! fixtures, walls, and openings.
//!
//! Replaces AABB approximations and discrete centerline sampling with exact
//! oriented bounding box (OBB) / convex polygon tests accelerated by
//! [`crate::domain::spatial::SpatialIndex`].

use super::{
    fixtures::{Fixture, FixtureKind},
    geometry::{
        EPSILON, JOIN_TOLERANCE, POINT_TOLERANCE, Point, distance_to_segment, line_intersection,
        nearest_point_on_segment, polygon_area,
    },
    model::{Opening, OpeningKind, Project, Wall},
    openings::DoorType,
};

/// Penetration depth (metres) below which two fixtures are considered merely
/// touching side-by-side rather than colliding (8 mm).
pub const FIXTURE_PENETRATION_TOL: f64 = 0.008;
/// Minimum convex overlap area (m²) required to classify two fixtures as
/// colliding (5 cm² — avoids corner-grazing false positives).
pub const FIXTURE_OVERLAP_AREA_TOL: f64 = 0.0005;
/// Penetration depth (metres) below which a floor fixture is considered flush
/// against a wall face rather than intruding into the masonry (1.2 cm).
pub const WALL_INTRUSION_TOL: f64 = 0.012;
/// Minimum thickness overlap (metres) between parallel/near-parallel walls
/// that counts as masonry overlap (1.5 cm).
pub const WALL_PARALLEL_OVERLAP_TOL: f64 = 0.015;
/// Cosine threshold (~12°) separating near-parallel walls from valid L/T/X
/// intersections.
const PARALLEL_COS_THRESHOLD: f64 = 0.978;
/// Minimum axial overlap (metres) for two parallel/near-parallel walls to be
/// treated as overlapping rather than meeting end-to-end.
const WALL_AXIAL_OVERLAP_TOL: f64 = 0.05;
/// Safety margin (metres) around an opening's width along its host wall.
const OPENING_CONFLICT_MARGIN: f64 = 0.02;
/// Number of convex quadrilateral pieces used to approximate an arc wall.
const ARC_COLLISION_SEGMENTS: usize = 16;

/// How a wall being placed may meet the walls already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallJoining {
    /// A wall drawn by hand: it may cross walls (both are split there, away
    /// from openings) and run over stretches already walled, since only the
    /// missing pieces get built.
    Drawn,
    /// A wall moved, resized, offset or pasted: it may neither cross another
    /// wall nor run over one.
    Placed,
}

impl WallJoining {
    fn allows_crossings(self) -> bool {
        self == Self::Drawn
    }

    fn allows_collinear_overlap(self) -> bool {
        self == Self::Drawn
    }
}

/// Vertical occupation layer of a fixture, separating buried foundations,
/// floor-standing furniture/equipment, in-wall structural posts, wall-mounted
/// electrical/telecom points, ceiling fixtures, and roof water tanks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementLayer {
    /// Below grade (`Footing`, `PileCap`).
    Buried,
    /// Standing on the floor slab (furniture, appliances, sanitary ware,
    /// `TelecomRack`, `HeavyEquipment`, vehicles, etc.).
    Floor,
    /// Structural vertical elements intentionally built into walls (`Column`,
    /// `TimberPost`).
    StructuralInWall,
    /// Electrical / telecom devices mounted on wall faces at a specific height.
    WallMounted,
    /// Ceiling-mounted luminaires and access points (`CeilingLight`, `WifiAp`).
    Ceiling,
    /// Roof / attic equipment (`WaterTank`).
    Roof,
    /// Structural concentrated load markers (`HeavyEquipment`) that may sit
    /// directly over beams/walls.
    StructuralLoad,
}

/// Classifies `kind` into its physical occupation layer.
pub fn fixture_layer(kind: FixtureKind) -> PlacementLayer {
    match kind {
        FixtureKind::Footing | FixtureKind::PileCap => PlacementLayer::Buried,
        FixtureKind::Column | FixtureKind::TimberPost => PlacementLayer::StructuralInWall,
        FixtureKind::WaterTank => PlacementLayer::Roof,
        FixtureKind::HeavyEquipment => PlacementLayer::StructuralLoad,
        FixtureKind::CeilingLight | FixtureKind::WifiAp => PlacementLayer::Ceiling,
        FixtureKind::TelecomRack => PlacementLayer::Floor,
        k if k.is_electrical() => PlacementLayer::WallMounted,
        _ => PlacementLayer::Floor,
    }
}

/// Whether two fixtures on layers `a` and `b` can physically collide.
pub fn layers_can_collide(a: PlacementLayer, b: PlacementLayer) -> bool {
    matches!(
        (a, b),
        (PlacementLayer::Floor, PlacementLayer::Floor)
            | (PlacementLayer::Floor, PlacementLayer::StructuralInWall)
            | (PlacementLayer::StructuralInWall, PlacementLayer::Floor)
            | (
                PlacementLayer::StructuralInWall,
                PlacementLayer::StructuralInWall
            )
            | (PlacementLayer::Buried, PlacementLayer::Buried)
            | (PlacementLayer::WallMounted, PlacementLayer::WallMounted)
            | (PlacementLayer::Ceiling, PlacementLayer::Ceiling)
            | (PlacementLayer::Roof, PlacementLayer::Roof)
            | (
                PlacementLayer::StructuralLoad,
                PlacementLayer::StructuralLoad
            )
    )
}

/// Approximate vertical Z-span `(z_min, z_max)` in metres relative to the
/// active storey's finished floor level.
pub fn fixture_z_span(fixture: &Fixture, storey_height: f64) -> (f64, f64) {
    let h_storey = storey_height.clamp(1.5, 12.0);
    match fixture.kind {
        FixtureKind::Footing | FixtureKind::PileCap => (-1.50, 0.0),
        FixtureKind::Column | FixtureKind::TimberPost => (0.0, h_storey),
        FixtureKind::WaterTank => (h_storey, h_storey + 1.50),
        FixtureKind::CeilingLight | FixtureKind::WifiAp => (h_storey - 0.25, h_storey),
        FixtureKind::TelecomRack => (0.0, 2.00),
        FixtureKind::OutletLow
        | FixtureKind::OutletMid
        | FixtureKind::OutletHigh
        | FixtureKind::OutletSpecific
        | FixtureKind::Switch
        | FixtureKind::SwitchTwoWay
        | FixtureKind::SwitchIntermediate
        | FixtureKind::WallLight
        | FixtureKind::Panel
        | FixtureKind::DataPoint
        | FixtureKind::VoicePoint => {
            let k = fixture.kind;
            let z = fixture
                .electrical
                .map(|e| e.height_m)
                .or_else(|| k.default_electrical().map(|e| e.height_m))
                .unwrap_or(1.10);
            let half_h = match k {
                FixtureKind::Panel => 0.22,
                FixtureKind::WallLight => 0.12,
                _ => 0.08,
            };
            ((z - half_h).max(0.0), (z + half_h).min(h_storey))
        }
        FixtureKind::Wardrobe => (0.0, 2.20),
        FixtureKind::Fridge => (0.0, 1.85),
        FixtureKind::Shower => (0.0, 2.10),
        FixtureKind::Shelves => (0.0, 1.80),
        FixtureKind::Car => (0.0, 1.65),
        FixtureKind::Umbrella => (0.0, 2.30),
        FixtureKind::Counter
        | FixtureKind::KitchenSink
        | FixtureKind::Stove
        | FixtureKind::WoodStove
        | FixtureKind::Grill
        | FixtureKind::Washbasin
        | FixtureKind::Washer => (0.0, 0.90),
        FixtureKind::Table | FixtureKind::DiningSet | FixtureKind::Desk => (0.0, 0.78),
        FixtureKind::Sofa | FixtureKind::Armchair | FixtureKind::Toilet => (0.0, 0.85),
        FixtureKind::BedDouble | FixtureKind::BedSingle | FixtureKind::TvStand => (0.0, 0.65),
        FixtureKind::Bathtub | FixtureKind::SunLounger => (0.0, 0.60),
        FixtureKind::AcSplit => (2.10, 2.40),
        FixtureKind::HvacCondenser => (0.0, 0.80),
        FixtureKind::AirConditionedZone | FixtureKind::WheelchairTurn => {
            ((h_storey - 0.04).max(0.0), h_storey)
        }
        FixtureKind::AccessibleToilet => (0.0, 0.85),
        FixtureKind::Tree => (0.0, 2.60),
        FixtureKind::Planter => (0.0, 0.65),
        FixtureKind::ConferenceTable | FixtureKind::Workstation => (0.0, 0.78),
        FixtureKind::ReceptionDesk => (0.0, 1.15),
        FixtureKind::HeavyEquipment => (0.0, 1.50),
    }
}

/// Whether two vertical Z-intervals overlap beyond `tol`.
#[inline]
pub fn z_spans_overlap(a: (f64, f64), b: (f64, f64), tol: f64) -> bool {
    a.0.max(b.0) < a.1.min(b.1) - tol
}

// ---------------------------------------------------------------------------
// Exact 2D convex geometry (SAT + MTV + Sutherland–Hodgman clipping)
// ---------------------------------------------------------------------------

/// Result of an exact Separating Axis Theorem (SAT) overlap test between two
/// convex polygons `A` and `B`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SatOverlap {
    /// Minimum Translation Vector that pushes polygon `A` out of polygon `B`.
    pub mtv: Point,
    /// Penetration depth in metres (`mtv.length()`).
    pub depth: f64,
    /// Representative contact / overlap center point.
    pub contact: Point,
}

#[inline]
pub fn aabb_of(poly: &[Point]) -> Option<(Point, Point)> {
    let first = *poly.first()?;
    let mut min = first;
    let mut max = first;
    for &p in &poly[1..] {
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    }
    Some((min, max))
}

#[inline]
fn aabb_disjoint(a: (Point, Point), b: (Point, Point)) -> bool {
    a.1.x <= b.0.x + EPSILON
        || b.1.x <= a.0.x + EPSILON
        || a.1.y <= b.0.y + EPSILON
        || b.1.y <= a.0.y + EPSILON
}

fn poly_centroid(poly: &[Point]) -> Point {
    if poly.is_empty() {
        return Point::new(0.0, 0.0);
    }
    let inv = 1.0 / poly.len() as f64;
    let (mut sx, mut sy) = (0.0, 0.0);
    for &p in poly {
        sx += p.x;
        sy += p.y;
    }
    Point::new(sx * inv, sy * inv)
}

#[inline]
fn project_polygon(poly: &[Point], axis: Point) -> (f64, f64) {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for &p in poly {
        let d = p.x * axis.x + p.y * axis.y;
        min = min.min(d);
        max = max.max(d);
    }
    (min, max)
}

fn signed_area(poly: &[Point]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    sum * 0.5
}

fn normalized_ccw(poly: &[Point]) -> Vec<Point> {
    let mut out = poly.to_vec();
    if signed_area(&out) < 0.0 {
        out.reverse();
    }
    out
}

/// Exact convex polygon intersection via Sutherland–Hodgman clipping.
/// Works regardless of vertex winding order (CW or CCW).
pub fn convex_intersection(a: &[Point], b: &[Point]) -> Vec<Point> {
    if a.len() < 3 || b.len() < 3 {
        return Vec::new();
    }
    let (Some(ab_a), Some(ab_b)) = (aabb_of(a), aabb_of(b)) else {
        return Vec::new();
    };
    if aabb_disjoint(ab_a, ab_b) {
        return Vec::new();
    }
    let mut output = normalized_ccw(a);
    let clip = normalized_ccw(b);

    for i in 0..clip.len() {
        if output.is_empty() {
            break;
        }
        let cp1 = clip[i];
        let cp2 = clip[(i + 1) % clip.len()];
        let edge = cp2.minus(cp1);
        let inside = |p: Point| edge.x * (p.y - cp1.y) - edge.y * (p.x - cp1.x) >= -1e-11;

        let input = std::mem::take(&mut output);
        let Some(mut s) = input.last().copied() else {
            break;
        };
        let mut s_in = inside(s);

        for &e in &input {
            let e_in = inside(e);
            if e_in {
                if !s_in && let Some(ix) = clip_line_intersection(s, e, cp1, cp2) {
                    output.push(ix);
                }
                output.push(e);
            } else if s_in && let Some(ix) = clip_line_intersection(s, e, cp1, cp2) {
                output.push(ix);
            }
            s = e;
            s_in = e_in;
        }
    }
    output
}

fn clip_line_intersection(a: Point, b: Point, c: Point, d: Point) -> Option<Point> {
    let ab = b.minus(a);
    let cd = d.minus(c);
    let denom = ab.x * cd.y - ab.y * cd.x;
    if denom.abs() <= 1e-15 {
        return None;
    }
    let ac = c.minus(a);
    let t = (ac.x * cd.y - ac.y * cd.x) / denom;
    Some(Point::new(a.x + ab.x * t, a.y + ab.y * t))
}

/// Exact overlap area (m²) between two convex polygons `a` and `b`.
pub fn convex_intersection_area(a: &[Point], b: &[Point]) -> f64 {
    let clipped = convex_intersection(a, b);
    if clipped.len() < 3 {
        0.0
    } else {
        polygon_area(&clipped)
    }
}

/// Exact Separating Axis Theorem test between two convex polygons `a` and `b`.
/// Returns `None` if separated (or merely touching within `EPSILON`).
pub fn sat_convex_overlap(a: &[Point], b: &[Point]) -> Option<SatOverlap> {
    if a.len() < 3 || b.len() < 3 {
        return None;
    }
    let (ab_a, ab_b) = (aabb_of(a)?, aabb_of(b)?);
    if aabb_disjoint(ab_a, ab_b) {
        return None;
    }

    let mut min_overlap = f64::INFINITY;
    let mut best_axis = Point::new(0.0, 0.0);

    for poly in [a, b] {
        let n = poly.len();
        for i in 0..n {
            let p0 = poly[i];
            let p1 = poly[(i + 1) % n];
            let edge = p1.minus(p0);
            let len = edge.length();
            if len <= EPSILON {
                continue;
            }
            let axis = Point::new(-edge.y / len, edge.x / len);
            let (min_a, max_a) = project_polygon(a, axis);
            let (min_b, max_b) = project_polygon(b, axis);
            let overlap = max_a.min(max_b) - min_a.max(min_b);
            if overlap <= EPSILON {
                return None;
            }
            if overlap < min_overlap {
                min_overlap = overlap;
                best_axis = axis;
            }
        }
    }

    if !min_overlap.is_finite() || min_overlap <= EPSILON {
        return None;
    }

    let ca = poly_centroid(a);
    let cb = poly_centroid(b);
    let dir = ca.minus(cb);
    if dir.dot(best_axis) < 0.0 {
        best_axis = Point::new(-best_axis.x, -best_axis.y);
    }

    let clipped = convex_intersection(a, b);
    let contact = if clipped.len() >= 3 {
        poly_centroid(&clipped)
    } else {
        ca.midpoint(cb)
    };

    Some(SatOverlap {
        mtv: best_axis.scaled(min_overlap),
        depth: min_overlap,
        contact,
    })
}

/// Exact Euclidean minimum distance between two convex polygons (`0.0` when
/// touching or overlapping).
pub fn convex_min_distance(a: &[Point], b: &[Point]) -> f64 {
    if a.len() < 3 || b.len() < 3 {
        return f64::INFINITY;
    }
    if sat_convex_overlap(a, b).is_some() {
        return 0.0;
    }
    let mut best = f64::INFINITY;
    for &p in a {
        for i in 0..b.len() {
            let d = distance_to_segment(p, b[i], b[(i + 1) % b.len()]);
            best = best.min(d);
        }
    }
    for &p in b {
        for i in 0..a.len() {
            let d = distance_to_segment(p, a[i], a[(i + 1) % a.len()]);
            best = best.min(d);
        }
    }
    best
}

/// Exact 4-corner OBB of a straight wall segment `start -> end` with full
/// thickness `thickness`.
pub fn straight_wall_obb(start: Point, end: Point, thickness: f64) -> Option<[Point; 4]> {
    let dir = end.minus(start).normalized()?;
    let normal = Point::new(-dir.y, dir.x).scaled(thickness * 0.5);
    Some([
        start.translated(normal),
        end.translated(normal),
        end.translated(Point::new(-normal.x, -normal.y)),
        start.translated(Point::new(-normal.x, -normal.y)),
    ])
}

/// Decomposes a wall (straight or arc) into convex 4-corner quadrilateral pieces
/// representing its exact physical masonry footprint.
pub fn wall_convex_pieces(wall: &Wall) -> Vec<[Point; 4]> {
    let half = wall.thickness() * 0.5;
    if !wall.is_arc() {
        return straight_wall_obb(wall.start, wall.end, wall.thickness())
            .map(|q| vec![q])
            .unwrap_or_default();
    }
    let Some(arc) = wall.arc() else {
        return straight_wall_obb(wall.start, wall.end, wall.thickness())
            .map(|q| vec![q])
            .unwrap_or_default();
    };
    let steps = ((arc.sweep.abs() / (std::f64::consts::FRAC_PI_2 / 4.0)).ceil() as usize)
        .clamp(4, ARC_COLLISION_SEGMENTS);
    let r_out = arc.radius + half;
    let r_in = (arc.radius - half).max(0.01);
    let mut pieces = Vec::with_capacity(steps);
    for i in 0..steps {
        let a0 = arc.start_angle + arc.sweep * (i as f64 / steps as f64);
        let a1 = arc.start_angle + arc.sweep * ((i + 1) as f64 / steps as f64);
        let p0_out = Point::new(
            arc.center.x + r_out * a0.cos(),
            arc.center.y + r_out * a0.sin(),
        );
        let p1_out = Point::new(
            arc.center.x + r_out * a1.cos(),
            arc.center.y + r_out * a1.sin(),
        );
        let p1_in = Point::new(
            arc.center.x + r_in * a1.cos(),
            arc.center.y + r_in * a1.sin(),
        );
        let p0_in = Point::new(
            arc.center.x + r_in * a0.cos(),
            arc.center.y + r_in * a0.sin(),
        );
        pieces.push([p0_out, p1_out, p1_in, p0_in]);
    }
    pieces
}

/// Exact world AABB of a wall, accounting for both wall thickness and arc
/// curvature (`sagitta_m`).
pub fn wall_world_bounds(wall: &Wall, pad: f64) -> (Point, Point) {
    let pieces = wall_convex_pieces(wall);
    let mut min = Point::new(f64::INFINITY, f64::INFINITY);
    let mut max = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for quad in &pieces {
        for &p in quad {
            min.x = min.x.min(p.x);
            min.y = min.y.min(p.y);
            max.x = max.x.max(p.x);
            max.y = max.y.max(p.y);
        }
    }
    if !min.x.is_finite() {
        let r = wall.thickness() * 0.5 + pad;
        return (
            Point::new(
                wall.start.x.min(wall.end.x) - r,
                wall.start.y.min(wall.end.y) - r,
            ),
            Point::new(
                wall.start.x.max(wall.end.x) + r,
                wall.start.y.max(wall.end.y) + r,
            ),
        );
    }
    (
        Point::new(min.x - pad, min.y - pad),
        Point::new(max.x + pad, max.y + pad),
    )
}

/// Exact OBB of an opening's physical cutout within its host wall.
pub fn opening_cutout_obb(
    wall: &Wall,
    opening: &Opening,
    width_pad: f64,
    extra_thickness: f64,
) -> Option<[Point; 4]> {
    let len = wall.true_length();
    if len <= EPSILON {
        return None;
    }
    let center = wall.point_at(opening.t);
    let tangent = if wall.is_arc() {
        let a = wall.point_at((opening.t - 1e-4).max(0.0));
        let b = wall.point_at((opening.t + 1e-4).min(1.0));
        b.minus(a).normalized()?
    } else {
        wall.end.minus(wall.start).normalized()?
    };
    let half_w = opening.width() * 0.5 + width_pad;
    let p0 = center.translated(tangent.scaled(-half_w));
    let p1 = center.translated(tangent.scaled(half_w));
    straight_wall_obb(p0, p1, wall.thickness() + extra_thickness)
}

/// Exact convex polygon(s) representing the swept arc(s) of a swinging door
/// opening, respecting `DoorType`, `flip_side`, and `flip_hinge`.
pub fn door_swing_polygons(wall: &Wall, opening: &Opening) -> Vec<Vec<Point>> {
    if !matches!(opening.kind, OpeningKind::Door | OpeningKind::SaloonDoor) {
        return Vec::new();
    }
    let door_type = if opening.kind == OpeningKind::SaloonDoor {
        DoorType::DoubleSwing
    } else {
        opening.effective_door_type()
    };
    if door_type.is_sliding_kind() {
        return Vec::new();
    }
    let Some(dir) = wall.end.minus(wall.start).normalized() else {
        return Vec::new();
    };
    let base_normal = Point::new(-dir.y, dir.x);
    let side = if opening.flip_side {
        Point::new(-base_normal.x, -base_normal.y)
    } else {
        base_normal
    };
    let center = wall.point_at(opening.t);
    let w = opening.width();
    let half_w = w * 0.5;
    let jamb_a = center.translated(dir.scaled(-half_w));
    let jamb_b = center.translated(dir.scaled(half_w));

    let quarter_sector = |hinge: Point, along: Point, outward: Point, radius: f64| -> Vec<Point> {
        let steps = 8;
        let mut poly = Vec::with_capacity(steps + 2);
        poly.push(hinge);
        for i in 0..=steps {
            let theta = std::f64::consts::FRAC_PI_2 * (i as f64 / steps as f64);
            let (s, c) = theta.sin_cos();
            poly.push(Point::new(
                hinge.x + (along.x * c + outward.x * s) * radius,
                hinge.y + (along.y * c + outward.y * s) * radius,
            ));
        }
        poly
    };

    match door_type {
        DoorType::Swing => {
            let (hinge, along) = if opening.flip_hinge {
                (jamb_b, Point::new(-dir.x, -dir.y))
            } else {
                (jamb_a, dir)
            };
            vec![quarter_sector(hinge, along, side, w)]
        }
        DoorType::DoubleSwing => {
            let mut polys = vec![
                quarter_sector(jamb_a, dir, side, half_w),
                quarter_sector(jamb_b, Point::new(-dir.x, -dir.y), side, half_w),
            ];
            if opening.kind == OpeningKind::SaloonDoor {
                let opp = Point::new(-side.x, -side.y);
                polys.push(quarter_sector(jamb_a, dir, opp, half_w));
                polys.push(quarter_sector(
                    jamb_b,
                    Point::new(-dir.x, -dir.y),
                    opp,
                    half_w,
                ));
            }
            polys
        }
        DoorType::UnevenSwing => {
            let main_w = w * 0.67;
            let minor_w = w * 0.33;
            let (major_j, major_dir, minor_j, minor_dir) = if opening.flip_hinge {
                (jamb_b, Point::new(-dir.x, -dir.y), jamb_a, dir)
            } else {
                (jamb_a, dir, jamb_b, Point::new(-dir.x, -dir.y))
            };
            vec![
                quarter_sector(major_j, major_dir, side, main_w),
                quarter_sector(minor_j, minor_dir, side, minor_w),
            ]
        }
        DoorType::OpposingSwing => {
            let opp = Point::new(-side.x, -side.y);
            vec![
                quarter_sector(jamb_a, dir, side, half_w),
                quarter_sector(jamb_b, Point::new(-dir.x, -dir.y), opp, half_w),
            ]
        }
        DoorType::Pivot => {
            let pivot_offset = w * 0.20;
            let (pivot, along) = if opening.flip_hinge {
                (
                    jamb_b.translated(dir.scaled(-pivot_offset)),
                    Point::new(-dir.x, -dir.y),
                )
            } else {
                (jamb_a.translated(dir.scaled(pivot_offset)), dir)
            };
            vec![quarter_sector(pivot, along, side, w * 0.80)]
        }
        DoorType::Bifold | DoorType::DoubleBifold => {
            let reach = w * 0.35;
            vec![vec![
                jamb_a,
                jamb_b,
                jamb_b.translated(side.scaled(reach)),
                jamb_a.translated(side.scaled(reach)),
            ]]
        }
        DoorType::OverheadGarage => {
            let reach = (w * 0.55).min(1.60);
            vec![vec![
                jamb_a,
                jamb_b,
                jamb_b.translated(side.scaled(reach)),
                jamb_a.translated(side.scaled(reach)),
            ]]
        }
        DoorType::Revolving => {
            let r = half_w;
            let steps = 12;
            let poly: Vec<Point> = (0..steps)
                .map(|i| {
                    let a = std::f64::consts::TAU * (i as f64 / steps as f64);
                    Point::new(center.x + r * a.cos(), center.y + r * a.sin())
                })
                .collect();
            vec![poly]
        }
        DoorType::Sliding
        | DoorType::DoubleSliding
        | DoorType::BypassSliding
        | DoorType::PocketSliding
        | DoorType::SlidingGlass => Vec::new(),
    }
}

/// Exact oriented functional clearance rectangle in front of `fixture`.
pub fn fixture_clearance_obb(fixture: Fixture) -> [Point; 4] {
    let clearance = fixture.kind.front_clearance_m();
    let hw = fixture.width * 0.5;
    let hd = fixture.depth * 0.5;
    [
        fixture.to_world(Point::new(-hw, hd)),
        fixture.to_world(Point::new(hw, hd)),
        fixture.to_world(Point::new(hw, hd + clearance)),
        fixture.to_world(Point::new(-hw, hd + clearance)),
    ]
}

// ---------------------------------------------------------------------------
// High-level Placement Conflict Types & Project Validation API
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    /// Two fixtures overlap in both plan footprint and vertical Z-layer.
    FixtureOverlap,
    /// A floor fixture intrudes into a wall's physical thickness.
    WallIntrusion,
    /// A fixture (column, wall device, or floor item) overlaps an opening cutout.
    OpeningObstruction,
    /// Two walls overlap in thickness (collinear or near-parallel).
    WallOverlap,
    /// A moved/transformed wall crosses another unconnected wall without joining.
    WallCrossing,
    /// A wall intersects or cuts directly through an existing door or window.
    WallCutsOpening,
    /// A wall intrudes into an existing floor fixture.
    WallHitsFixture,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacementConflict {
    pub kind: ConflictKind,
    pub location: Point,
    pub penetration_m: f64,
    /// Minimum translation vector separating the candidate from the obstacle
    /// (meaningful for fixture collisions).
    pub mtv: Point,
    pub message: String,
}

/// Checks whether two fixtures physically collide using exact SAT + convex
/// overlap area + vertical Z-layer separation.
pub fn fixture_pair_overlap(
    a: &Fixture,
    b: &Fixture,
    storey_height: f64,
) -> Option<(SatOverlap, f64)> {
    let layer_a = fixture_layer(a.kind);
    let layer_b = fixture_layer(b.kind);
    if !layers_can_collide(layer_a, layer_b) {
        return None;
    }
    let za = fixture_z_span(a, storey_height);
    let zb = fixture_z_span(b, storey_height);
    if !z_spans_overlap(za, zb, 0.01) {
        return None;
    }
    // Fast AABB broad phase.
    if aabb_disjoint(a.bounds(), b.bounds()) {
        return None;
    }
    let poly_a = a.footprint();
    let poly_b = b.footprint();
    let sat = sat_convex_overlap(&poly_a, &poly_b)?;
    if sat.depth <= FIXTURE_PENETRATION_TOL {
        return None;
    }
    let area = convex_intersection_area(&poly_a, &poly_b);
    if area <= FIXTURE_OVERLAP_AREA_TOL {
        return None;
    }
    Some((sat, area))
}

/// Checks whether `fixture` (footprint polygon `poly`) intrudes into `wall`'s
/// physical masonry band beyond `tolerance`.
pub fn fixture_wall_overlap(poly: &[Point], wall: &Wall, tolerance: f64) -> Option<SatOverlap> {
    let f_aabb = aabb_of(poly)?;
    let w_aabb = wall_world_bounds(wall, 0.0);
    if aabb_disjoint(f_aabb, w_aabb) {
        return None;
    }
    let mut deepest: Option<SatOverlap> = None;
    for piece in wall_convex_pieces(wall) {
        if let Some(hit) = sat_convex_overlap(poly, &piece)
            && hit.depth > tolerance
            && deepest.is_none_or(|prev| hit.depth > prev.depth)
        {
            deepest = Some(hit);
        }
    }
    deepest
}

/// Checks if a straight wall segment `a0 -> a1` (with thickness `t_a`) conflicts
/// with an existing wall `other`, distinguishing valid L-corners, T-junctions,
/// end-to-end collinear continuations, and (optionally) X-crossings from
/// illegal overlaps or crossings.
fn check_straight_wall_pair(
    a0: Point,
    a1: Point,
    t_a: f64,
    other: &Wall,
    other_openings: &[&Opening],
    allow_crossings: bool,
    allow_collinear_overlap: bool,
) -> Option<PlacementConflict> {
    let len_a = a0.distance(a1);
    let u_a = a1.minus(a0).normalized()?;
    let n_a = Point::new(-u_a.y, u_a.x);
    let half_sum = (t_a + other.thickness()) * 0.5;

    // Arc wall: test straight OBB against each convex arc segment, skipping
    // pieces that meet at a shared endpoint within JOIN_TOLERANCE.
    if other.is_arc() {
        let obb_a = straight_wall_obb(a0, a1, t_a)?;
        for piece in wall_convex_pieces(other) {
            if let Some(hit) = sat_convex_overlap(&obb_a, &piece) {
                let near_shared_end = [a0, a1].iter().any(|&p| {
                    p.near(other.start, JOIN_TOLERANCE + half_sum)
                        || p.near(other.end, JOIN_TOLERANCE + half_sum)
                }) && hit
                    .contact
                    .distance(other.start)
                    .min(hit.contact.distance(other.end))
                    <= half_sum + 0.04;
                if !near_shared_end && hit.depth > WALL_PARALLEL_OVERLAP_TOL {
                    return Some(PlacementConflict {
                        kind: ConflictKind::WallOverlap,
                        location: hit.contact,
                        penetration_m: hit.depth,
                        mtv: hit.mtv,
                        message: "Colisão: a parede sobrepõe uma parede curva existente."
                            .to_owned(),
                    });
                }
            }
        }
        return None;
    }

    let (b0, b1) = (other.start, other.end);
    let u_b = b1.minus(b0).normalized()?;
    let abs_cos = u_a.dot(u_b).abs();

    // Case 1: Parallel or near-parallel walls (angle <= ~12°).
    if abs_cos >= PARALLEL_COS_THRESHOLD {
        let p0 = b0.minus(a0).dot(u_a);
        let p1 = b1.minus(a0).dot(u_a);
        let (ov_min, ov_max) = (p0.min(p1).max(0.0), p0.max(p1).min(len_a));
        let axial_overlap = ov_max - ov_min;

        if axial_overlap > WALL_AXIAL_OVERLAP_TOL {
            // Evaluate perpendicular separation across the overlapping axial span.
            let sample_mid = (ov_min + ov_max) * 0.5;
            let mid_on_a = a0.translated(u_a.scaled(sample_mid));
            let (closest_on_b, _) = nearest_point_on_segment(mid_on_a, b0, b1);
            let perp_mid = closest_on_b.minus(mid_on_a).dot(n_a).abs();
            let d0 = distance_to_segment(a0.translated(u_a.scaled(ov_min)), b0, b1);
            let d1 = distance_to_segment(a0.translated(u_a.scaled(ov_max)), b0, b1);
            let min_perp = perp_mid.min(d0).min(d1);

            if min_perp < half_sum - WALL_PARALLEL_OVERLAP_TOL {
                // When drawing a new wall via `add_wall_connected`, exact collinear
                // stretches (perp <= 2 cm) are subtracted by `uncovered_stretches`.
                let collinear =
                    b0.minus(a0).dot(n_a).abs() <= 0.02 && b1.minus(a0).dot(n_a).abs() <= 0.02;
                if !(allow_collinear_overlap && collinear) {
                    let depth = (half_sum - min_perp).max(0.0);
                    return Some(PlacementConflict {
                        kind: ConflictKind::WallOverlap,
                        location: mid_on_a.midpoint(closest_on_b),
                        penetration_m: depth,
                        mtv: Point::new(0.0, 0.0),
                        message: "Colisão: a parede sobrepõe ou invade outra parede existente."
                            .to_owned(),
                    });
                }
            }
        }
        return None;
    }

    // Case 2: Non-parallel walls (L-corner, T-junction, or X-crossing).
    let shares_endpoint = a0.near(b0, JOIN_TOLERANCE)
        || a0.near(b1, JOIN_TOLERANCE)
        || a1.near(b0, JOIN_TOLERANCE)
        || a1.near(b1, JOIN_TOLERANCE);

    if let Some((ix, t, u)) = line_intersection(a0, a1, b0, b1) {
        let on_a = (-1e-4..=1.0 + 1e-4).contains(&t);
        let on_b = (-1e-4..=1.0 + 1e-4).contains(&u);
        if on_a && on_b {
            let strict_a = !ix.near(a0, JOIN_TOLERANCE) && !ix.near(a1, JOIN_TOLERANCE);
            let strict_b = !ix.near(b0, JOIN_TOLERANCE) && !ix.near(b1, JOIN_TOLERANCE);

            // Check if the intersection (T-junction or X-crossing) hits any
            // opening on `other`.
            if strict_b {
                let len_b = b0.distance(b1);
                let hit_dist = b0.distance(ix);
                for op in other_openings {
                    let op_center = op.t * len_b;
                    let half_w = op.width() * 0.5 + 0.04;
                    if (hit_dist - op_center).abs() < half_w {
                        return Some(PlacementConflict {
                            kind: ConflictKind::WallCutsOpening,
                            location: ix,
                            penetration_m: t_a * 0.5,
                            mtv: Point::new(0.0, 0.0),
                            message: format!(
                                "Colisão: a parede cruzaria uma {} existente.",
                                op.kind.label().to_lowercase()
                            ),
                        });
                    }
                }
            }

            // Interior X-crossing without joining: forbidden during move/resize/paste.
            if strict_a && strict_b && !allow_crossings {
                return Some(PlacementConflict {
                    kind: ConflictKind::WallCrossing,
                    location: ix,
                    penetration_m: t_a * 0.5,
                    mtv: Point::new(0.0, 0.0),
                    message: "Colisão: a parede cruzaria outra parede existente.".to_owned(),
                });
            }
        }
    }

    // Even if centerlines don't intersect, check if an endpoint of `a` pokes
    // partway into the thickness of `other` right over an opening.
    if !shares_endpoint {
        for &tip in &[a0, a1] {
            let (proj, u) = nearest_point_on_segment(tip, b0, b1);
            if u > 0.0 && u < 1.0 && proj.distance(tip) < half_sum - WALL_PARALLEL_OVERLAP_TOL {
                let len_b = b0.distance(b1);
                let hit_dist = u * len_b;
                for op in other_openings {
                    let op_center = op.t * len_b;
                    let half_w = op.width() * 0.5 + 0.04;
                    if (hit_dist - op_center).abs() < half_w {
                        return Some(PlacementConflict {
                            kind: ConflictKind::WallCutsOpening,
                            location: proj,
                            penetration_m: half_sum - proj.distance(tip),
                            mtv: Point::new(0.0, 0.0),
                            message: format!(
                                "Colisão: a parede invade uma {} existente.",
                                op.kind.label().to_lowercase()
                            ),
                        });
                    }
                }
            }
        }
    }

    None
}

impl Project {
    /// Validates whether `fixture` can be placed without colliding with any
    /// existing wall, opening cutout, or compatible fixture (ignoring
    /// `ignore_fixture_id`, e.g. when editing/moving an existing fixture).
    ///
    /// Uses [`crate::domain::spatial::SpatialIndex`] to restrict candidate
    /// checks to the local neighbourhood before running exact SAT tests.
    pub fn check_fixture_placement(
        &self,
        fixture: &Fixture,
        ignore_fixture_id: Option<u64>,
    ) -> Result<(), PlacementConflict> {
        let buf;
        let ignore: &[u64] = if let Some(id) = ignore_fixture_id {
            buf = [id];
            &buf
        } else {
            &[]
        };
        self.check_fixture_placement_ignoring(fixture, ignore, &[])
    }

    /// Like [`Self::check_fixture_placement`], ignoring arbitrary sets of
    /// fixture and wall IDs (used for multi-element moves, transforms and
    /// fragment pastes).
    pub fn check_fixture_placement_ignoring(
        &self,
        fixture: &Fixture,
        ignore_fixtures: &[u64],
        ignore_walls: &[u64],
    ) -> Result<(), PlacementConflict> {
        let layer = fixture_layer(fixture.kind);
        let poly = fixture.footprint();
        let (f_min, f_max) = fixture.bounds();
        let use_spatial = self.fixtures.len() + self.walls.len() >= 12;
        let spatial = use_spatial.then(|| self.cached_spatial_index());

        // 1. Fixture-vs-fixture collision (same/interacting Z-layers).
        let fixture_indices: Vec<usize> = if let Some(ref idx) = spatial {
            idx.fixture_candidates_in_box(
                Point::new(f_min.x - 0.05, f_min.y - 0.05),
                Point::new(f_max.x + 0.05, f_max.y + 0.05),
            )
        } else {
            (0..self.fixtures.len()).collect()
        };

        for fi in fixture_indices {
            let Some(other) = self.fixtures.get(fi) else {
                continue;
            };
            if ignore_fixtures.contains(&other.id) {
                continue;
            }
            if let Some((sat, _area)) = fixture_pair_overlap(fixture, other, self.wall_height) {
                return Err(PlacementConflict {
                    kind: ConflictKind::FixtureOverlap,
                    location: sat.contact,
                    penetration_m: sat.depth,
                    mtv: sat.mtv,
                    message: format!(
                        "Colisão: {} sobrepõe {}.",
                        fixture.kind.label(),
                        other.kind.label()
                    ),
                });
            }
        }

        // 2. Fixture-vs-wall & opening checks.
        let checks_walls = layer == PlacementLayer::Floor;
        let checks_openings = matches!(
            layer,
            PlacementLayer::Floor | PlacementLayer::StructuralInWall | PlacementLayer::WallMounted
        );

        if checks_walls || checks_openings {
            let wall_indices: Vec<usize> = if let Some(ref idx) = spatial {
                idx.wall_candidates_in_box(
                    Point::new(f_min.x - 0.25, f_min.y - 0.25),
                    Point::new(f_max.x + 0.25, f_max.y + 0.25),
                )
            } else {
                (0..self.walls.len()).collect()
            };

            let f_z = fixture_z_span(fixture, self.wall_height);

            for wi in wall_indices {
                let Some(wall) = self.walls.get(wi) else {
                    continue;
                };
                if ignore_walls.contains(&wall.id) {
                    continue;
                }

                if checks_openings {
                    let wall_opening_indices: Vec<usize> = if let Some(ref idx) = spatial {
                        idx.openings_on_wall(wall.id).to_vec()
                    } else {
                        self.openings
                            .iter()
                            .enumerate()
                            .filter_map(|(i, o)| (o.wall_id == wall.id).then_some(i))
                            .collect()
                    };
                    for oi in wall_opening_indices {
                        let Some(op) = self.openings.get(oi) else {
                            continue;
                        };
                        let op_sill = op.sill();
                        let op_top = op_sill + op.height().unwrap_or(self.wall_height);
                        if !z_spans_overlap(f_z, (op_sill, op_top), 0.02) {
                            continue;
                        }
                        let extra_t = if layer == PlacementLayer::WallMounted {
                            0.02
                        } else {
                            0.0
                        };
                        if let Some(op_obb) =
                            opening_cutout_obb(wall, op, OPENING_CONFLICT_MARGIN, extra_t)
                            && let Some(sat) = sat_convex_overlap(&poly, &op_obb)
                        {
                            let tol = match layer {
                                PlacementLayer::WallMounted => 0.005,
                                PlacementLayer::StructuralInWall => 0.010,
                                _ => WALL_INTRUSION_TOL,
                            };
                            if sat.depth > tol {
                                return Err(PlacementConflict {
                                    kind: ConflictKind::OpeningObstruction,
                                    location: sat.contact,
                                    penetration_m: sat.depth,
                                    mtv: sat.mtv,
                                    message: format!(
                                        "Colisão: {} invade uma {}.",
                                        fixture.kind.label(),
                                        op.kind.label().to_lowercase()
                                    ),
                                });
                            }
                        }
                    }
                }

                if checks_walls
                    && let Some(sat) = fixture_wall_overlap(&poly, wall, WALL_INTRUSION_TOL)
                {
                    return Err(PlacementConflict {
                        kind: ConflictKind::WallIntrusion,
                        location: sat.contact,
                        penetration_m: sat.depth,
                        mtv: sat.mtv,
                        message: format!("Colisão: {} invade uma parede.", fixture.kind.label()),
                    });
                }
            }
        }

        Ok(())
    }

    /// Validates a straight wall segment `start -> end` with `thickness` against
    /// existing walls, openings, and floor fixtures; `joining` says whether
    /// it may cross walls and run over walled stretches (see [`WallJoining`]).
    pub fn check_wall_placement(
        &self,
        start: Point,
        end: Point,
        thickness: f64,
        ignore_walls: &[u64],
        ignore_fixtures: &[u64],
        joining: WallJoining,
    ) -> Result<(), PlacementConflict> {
        let Some(obb) = straight_wall_obb(start, end, thickness) else {
            return Ok(());
        };
        let Some((w_min, w_max)) = aabb_of(&obb) else {
            return Ok(());
        };
        let use_spatial = self.fixtures.len() + self.walls.len() >= 12;
        let spatial = use_spatial.then(|| self.cached_spatial_index());

        // 1. Wall-vs-wall checks.
        let wall_indices: Vec<usize> = if let Some(ref idx) = spatial {
            idx.wall_candidates_in_box(
                Point::new(w_min.x - thickness - 0.10, w_min.y - thickness - 0.10),
                Point::new(w_max.x + thickness + 0.10, w_max.y + thickness + 0.10),
            )
        } else {
            (0..self.walls.len()).collect()
        };

        for wi in wall_indices {
            let Some(other) = self.walls.get(wi) else {
                continue;
            };
            if ignore_walls.contains(&other.id) {
                continue;
            }
            let openings: Vec<&Opening> = if let Some(ref idx) = spatial {
                idx.openings_on_wall(other.id)
                    .iter()
                    .filter_map(|&oi| self.openings.get(oi))
                    .collect()
            } else {
                self.openings
                    .iter()
                    .filter(|o| o.wall_id == other.id)
                    .collect()
            };
            if let Some(conflict) = check_straight_wall_pair(
                start,
                end,
                thickness,
                other,
                &openings,
                joining.allows_crossings(),
                joining.allows_collinear_overlap(),
            ) {
                return Err(conflict);
            }
        }

        // 2. Wall-vs-floor-fixture checks.
        let fixture_indices: Vec<usize> = if let Some(ref idx) = spatial {
            idx.fixture_candidates_in_box(
                Point::new(w_min.x - 0.05, w_min.y - 0.05),
                Point::new(w_max.x + 0.05, w_max.y + 0.05),
            )
        } else {
            (0..self.fixtures.len()).collect()
        };

        for fi in fixture_indices {
            let Some(fixture) = self.fixtures.get(fi) else {
                continue;
            };
            if ignore_fixtures.contains(&fixture.id) {
                continue;
            }
            if fixture_layer(fixture.kind) != PlacementLayer::Floor {
                continue;
            }
            let poly = fixture.footprint();
            if let Some(sat) = sat_convex_overlap(&obb, &poly)
                && sat.depth > WALL_INTRUSION_TOL
            {
                return Err(PlacementConflict {
                    kind: ConflictKind::WallHitsFixture,
                    location: sat.contact,
                    penetration_m: sat.depth,
                    mtv: sat.mtv,
                    message: format!("Colisão: a parede invade {}.", fixture.kind.label()),
                });
            }
        }

        Ok(())
    }

    /// Validates a set of walls that have already been updated inside a
    /// transactional clone `self` (e.g. after `translate_wall_anchors`,
    /// `move_wall_corner`, or `resize_wall_length`), ensuring none of the moved
    /// walls overlap/cross stationary walls or invade floor fixtures.
    pub fn validate_moved_walls(
        &self,
        moved_wall_ids: &[u64],
        ignore_fixtures: &[u64],
    ) -> Result<(), PlacementConflict> {
        for &wid in moved_wall_ids {
            let Some(wall) = self.walls.iter().find(|w| w.id == wid) else {
                continue;
            };
            self.check_wall_placement(
                wall.start,
                wall.end,
                wall.thickness(),
                &[wid],
                ignore_fixtures,
                WallJoining::Placed,
            )?;
        }
        Ok(())
    }

    /// Iteratively nudges `fixture` out of nearby wall/fixture penetrations
    /// along the exact SAT Minimum Translation Vector (up to `max_shift` metres
    /// total). Ideal for L-corner magnetic snapping so a fixture placed against
    /// one wall automatically sits flush against the adjacent perpendicular wall
    /// without invading it.
    pub fn resolve_fixture_corner_snap(&self, fixture: Fixture, max_shift: f64) -> Fixture {
        let mut candidate = fixture;
        let origin = fixture.center;
        for _ in 0..4 {
            match self.check_fixture_placement(&candidate, None) {
                Ok(()) => {
                    if self.fixture_fits(&candidate) {
                        return candidate;
                    }
                    return fixture;
                }
                Err(conflict) => {
                    let mtv_len = conflict.mtv.length();
                    if mtv_len <= EPSILON || mtv_len > max_shift {
                        return fixture;
                    }
                    let push = conflict.mtv.scaled((mtv_len + 0.002) / mtv_len);
                    candidate.center = candidate.center.translated(push).rounded();
                    if candidate.center.distance(origin) > max_shift + POINT_TOLERANCE {
                        return fixture;
                    }
                }
            }
        }
        if self.check_fixture_placement(&candidate, None).is_ok() && self.fixture_fits(&candidate) {
            candidate
        } else {
            fixture
        }
    }

    /// Computes a collision-free translation delta for fixture `id` when moving
    /// by `requested_delta`.
    ///
    /// - If the target position is clear, returns `requested_delta` (clamped to
    ///   the terrain).
    /// - If the target collides, projects the movement along the obstacle's
    ///   tangent (smooth wall/furniture sliding) and binary-searches contact so
    ///   the fixture glides flush along the obstacle instead of penetrating it.
    /// - If the fixture is *already* overlapping something (e.g. from a legacy
    ///   file), permits moves that strictly reduce penetration so the user can
    ///   always pull it free.
    pub fn slide_fixture_delta(&self, id: u64, requested_delta: Point) -> Option<Point> {
        let current = self.fixtures.iter().find(|f| f.id == id).copied()?;
        let (low, high) = current.bounds();
        let clamped = self.clamp_delta_to_terrain(low, high, requested_delta);
        if clamped.x.abs() <= 1e-9 && clamped.y.abs() <= 1e-9 {
            return None;
        }

        let try_delta = |d: Point| -> Result<Point, PlacementConflict> {
            let mut moved = current;
            moved.center = current.center.translated(d);
            if !self.fixture_fits(&moved) {
                return Err(PlacementConflict {
                    kind: ConflictKind::WallIntrusion,
                    location: moved.center,
                    penetration_m: f64::INFINITY,
                    mtv: Point::new(0.0, 0.0),
                    message: "Fora do terreno.".to_owned(),
                });
            }
            self.check_fixture_placement(&moved, Some(id))?;
            Ok(d)
        };

        // Sweep along `from -> from + step` in <= 4 cm increments to prevent
        // large drag/nudge steps from tunneling across thin walls or fixtures.
        let sweep_clear = |from: Point, step: Point| -> Result<Point, (f64, PlacementConflict)> {
            let dist = step.length();
            let substeps = ((dist / 0.04).ceil() as usize).clamp(1, 64);
            for i in 1..=substeps {
                let t = i as f64 / substeps as f64;
                let probe = from.translated(step.scaled(t));
                if let Err(err) = try_delta(probe) {
                    return Err((t, err));
                }
            }
            Ok(from.translated(step))
        };

        // 1. Escape hatch for pre-existing (legacy/imported) collisions: allow
        //    moves that strictly reduce penetration depth or exit collision.
        if let Err(cur_err) = self.check_fixture_placement(&current, Some(id)) {
            let mut moved = current;
            moved.center = current.center.translated(clamped);
            if self.fixture_fits(&moved) {
                match self.check_fixture_placement(&moved, Some(id)) {
                    Ok(()) => return Some(clamped),
                    Err(next_err) if next_err.penetration_m < cur_err.penetration_m - 1e-4 => {
                        return Some(clamped);
                    }
                    _ => {}
                }
            }
        }

        // 2. Direct swept path is completely clear (no tunneling).
        let (first_hit_t, first_err) = match sweep_clear(Point::new(0.0, 0.0), clamped) {
            Ok(ok) => return Some(ok),
            Err(hit) => hit,
        };

        // 3. Binary-search exact contact fraction in `[0, first_hit_t]` so the
        //    fixture stops within < 0.2 mm of the obstacle face, then slide the
        //    remaining motion along the obstacle tangent (also swept).
        let mut candidates: Vec<Point> = Vec::with_capacity(8);

        let (mut lo, mut hi) = (0.0_f64, first_hit_t);
        for _ in 0..9 {
            let mid = (lo + hi) * 0.5;
            if try_delta(clamped.scaled(mid)).is_ok() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let contact_delta = clamped.scaled(lo);
        if lo > 1e-4 {
            candidates.push(contact_delta);
        }

        // Sample obstacle normal right past contact for accurate tangential slide.
        let hit_err = try_delta(clamped.scaled(hi)).err().unwrap_or(first_err);
        let mtv_len = hit_err.mtv.length();
        if mtv_len > EPSILON && mtv_len < 2.0 {
            let n = hit_err.mtv.scaled(1.0 / mtv_len);
            let rem = clamped.scaled(1.0 - lo);
            let tangent_rem = rem.minus(n.scaled(rem.dot(n)));
            if tangent_rem.length() > 1e-4 {
                if let Ok(ok) = sweep_clear(contact_delta, tangent_rem) {
                    candidates.push(ok);
                } else {
                    // Partial slide along the tangent up to a secondary obstacle (e.g. L-corner).
                    let (mut slo, mut shi) = (0.0_f64, 1.0_f64);
                    for _ in 0..8 {
                        let smid = (slo + shi) * 0.5;
                        if sweep_clear(contact_delta, tangent_rem.scaled(smid)).is_ok() {
                            slo = smid;
                        } else {
                            shi = smid;
                        }
                    }
                    if slo > 1e-4 {
                        candidates.push(contact_delta.translated(tangent_rem.scaled(slo)));
                    }
                }
            }
        }

        // Fallback axis-separated swept slides (dx, 0) and (0, dy).
        if clamped.x.abs() > 1e-5
            && let Ok(ok) = sweep_clear(Point::new(0.0, 0.0), Point::new(clamped.x, 0.0))
        {
            candidates.push(ok);
        }
        if clamped.y.abs() > 1e-5
            && let Ok(ok) = sweep_clear(Point::new(0.0, 0.0), Point::new(0.0, clamped.y))
        {
            candidates.push(ok);
        }

        candidates
            .into_iter()
            .filter(|d| d.length() > 1e-5)
            .min_by(|a, b| a.distance(clamped).total_cmp(&b.distance(clamped)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        element::Element,
        ergonomics::{ErgonomicsIssueKind, analyze_ergonomics},
        transform::Transform,
    };

    fn make_fixture(
        kind: FixtureKind,
        center: Point,
        width: f64,
        depth: f64,
        quarter_turns: u8,
        angle_rad: f64,
    ) -> Fixture {
        Fixture {
            id: 0,
            kind,
            center,
            width,
            depth,
            quarter_turns,
            angle_rad,
            electrical: kind.default_electrical(),
            structural_load_kn: kind.default_structural_load_kn(),
            pile: (kind == FixtureKind::PileCap)
                .then(crate::domain::fixtures::PileCapSpec::default),
        }
    }

    #[test]
    fn rotated_obbs_with_overlapping_aabbs_do_not_false_positive() {
        // Two 2.0 x 0.6 m tables rotated 45° placed parallel to each other with a
        // 15 cm true gap: their AABBs overlap substantially, but SAT sees no collision.
        let angle = std::f64::consts::FRAC_PI_4;
        let normal = Point::new(-angle.sin(), angle.cos());
        let a = make_fixture(FixtureKind::Table, Point::new(5.0, 5.0), 2.0, 0.6, 0, angle);
        let b = make_fixture(
            FixtureKind::Table,
            Point::new(5.0, 5.0).translated(normal.scaled(0.75)),
            2.0,
            0.6,
            0,
            angle,
        );
        // Confirm AABBs actually overlap (old algorithm would false-positive).
        let (a_min, a_max) = a.bounds();
        let (b_min, b_max) = b.bounds();
        assert!(a_max.x > b_min.x && b_max.x > a_min.x);
        assert!(a_max.y > b_min.y && b_max.y > a_min.y);

        // Exact SAT reports no overlap and exact distance ~0.15 m.
        assert!(fixture_pair_overlap(&a, &b, 2.8).is_none());
        let dist = convex_min_distance(&a.footprint(), &b.footprint());
        assert!(
            (dist - 0.15).abs() < 1e-3,
            "expected ~0.15 m gap, got {dist}"
        );

        // Adding both into a project succeeds and ergonomics flags zero collisions.
        let mut project = Project::default();
        let id_a = project
            .add_fixture_checked(FixtureKind::Table, a.center, a.width, a.depth, 0, angle)
            .unwrap();
        let id_b = project
            .add_fixture_checked(FixtureKind::Table, b.center, b.width, b.depth, 0, angle)
            .unwrap();
        assert_ne!(id_a, id_b);
        let report = analyze_ergonomics(&project, 0.60);
        assert!(
            !report
                .issues
                .iter()
                .any(|i| i.kind == ErgonomicsIssueKind::FixtureCollision),
            "rotated parallel tables should not report collision: {:?}",
            report.issues
        );
    }

    #[test]
    fn blocks_fixture_overlapping_another_fixture_and_allows_flush_placement() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(6.0, 5.0), "Sala")
            .unwrap();
        let face = project.masonry.thickness() * 0.5;
        // Place a sofa flush against top wall.
        let sofa_id = project
            .add_fixture_checked(
                FixtureKind::Sofa,
                Point::new(2.0, face + 0.425),
                2.0,
                0.85,
                0,
                0.0,
            )
            .expect("flush sofa against wall must succeed");

        // Trying to place an armchair overlapping the sofa fails.
        let err = project
            .add_fixture_checked(
                FixtureKind::Armchair,
                Point::new(2.2, face + 0.45),
                0.85,
                0.85,
                0,
                0.0,
            )
            .unwrap_err();
        assert!(err.starts_with("Colisão:"), "unexpected error: {err}");

        // Placing an armchair flush side-by-side next to the sofa succeeds.
        project
            .add_fixture_checked(
                FixtureKind::Armchair,
                Point::new(3.425, face + 0.425),
                0.85,
                0.85,
                0,
                0.0,
            )
            .expect("flush side-by-side armchair must succeed");

        // Resizing the sofa so it eats into the armchair fails.
        assert!(
            project
                .update_fixture(sofa_id, None, Some((2.5, 0.85)), None)
                .is_err()
        );
    }

    #[test]
    fn detects_fixture_intruding_long_wall_and_arc_wall() {
        let mut project = Project::default();
        // 15 m long wall: old 12-point discrete sampling had 1.25 m gaps and could miss small objects!
        project
            .add_wall_connected_checked(Point::new(0.0, 0.0), Point::new(15.0, 0.0))
            .unwrap();
        // Place a 0.40 m wide toilet centered on the wall at x = 4.37 m (between 12-sample points).
        let err = project
            .add_fixture_checked(
                FixtureKind::Toilet,
                Point::new(4.37, 0.0),
                0.40,
                0.65,
                0,
                0.0,
            )
            .unwrap_err();
        assert!(err.contains("parede"), "unexpected error: {err}");

        // Arc wall: curvature bulges upward (-Y in screen coords); object placed inside arc fails.
        let arc_wall_id = project
            .add_wall_connected_checked(Point::new(0.0, 5.0), Point::new(4.0, 5.0))
            .unwrap();
        project
            .walls
            .iter_mut()
            .find(|w| w.id == arc_wall_id)
            .unwrap()
            .shape
            .sagitta_m = 0.80;
        let arc_mid = project
            .walls
            .iter()
            .find(|w| w.id == arc_wall_id)
            .unwrap()
            .point_at(0.5);
        assert!(
            project
                .add_fixture_checked(FixtureKind::Table, arc_mid, 0.8, 0.8, 0, 0.0)
                .is_err(),
            "fixture overlapping curved wall belly must be rejected"
        );
    }

    #[test]
    fn respects_vertical_z_layers_and_opening_cutouts() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Quarto")
            .unwrap();
        let top_wall = project
            .walls
            .iter()
            .find(|w| w.start.y.abs() < 1e-4 && w.end.y.abs() < 1e-4)
            .unwrap()
            .id;
        project
            .add_opening(top_wall, OpeningKind::Door, 0.5)
            .unwrap();

        // Footing under column: different Z-layers (Buried vs StructuralInWall) -> allowed.
        project
            .add_fixture_checked(
                FixtureKind::Column,
                Point::new(0.0, 2.0),
                0.20,
                0.20,
                0,
                0.0,
            )
            .unwrap();
        project
            .add_fixture_checked(
                FixtureKind::Footing,
                Point::new(0.0, 2.0),
                0.80,
                0.80,
                0,
                0.0,
            )
            .unwrap();

        // Second column stacked on first column -> blocked.
        assert!(
            project
                .add_fixture_checked(
                    FixtureKind::Column,
                    Point::new(0.02, 2.0),
                    0.20,
                    0.20,
                    0,
                    0.0
                )
                .is_err()
        );

        // Column placed inside the door opening -> blocked.
        assert!(
            project
                .add_fixture_checked(
                    FixtureKind::Column,
                    Point::new(2.5, 0.0),
                    0.20,
                    0.20,
                    0,
                    0.0
                )
                .is_err()
        );

        // Table + CeilingLight at the same XY -> allowed (Floor vs Ceiling).
        project
            .add_fixture_checked(FixtureKind::Table, Point::new(3.5, 2.5), 1.0, 1.0, 0, 0.0)
            .unwrap();
        project
            .add_fixture_checked(
                FixtureKind::CeilingLight,
                Point::new(3.5, 2.5),
                0.4,
                0.4,
                0,
                0.0,
            )
            .unwrap();

        // Low outlet (0.30 m) and High outlet (2.20 m) at same XY -> allowed (disjoint Z).
        let (ow, od) = FixtureKind::OutletLow.default_size();
        project
            .add_fixture_checked(
                FixtureKind::OutletLow,
                Point::new(1.0, 0.16),
                ow,
                od,
                0,
                0.0,
            )
            .unwrap();
        project
            .add_fixture_checked(
                FixtureKind::OutletHigh,
                Point::new(1.0, 0.16),
                ow,
                od,
                0,
                0.0,
            )
            .unwrap();

        // Duplicate low outlet at the exact same XY and height -> blocked.
        assert!(
            project
                .add_fixture_checked(
                    FixtureKind::OutletLow,
                    Point::new(1.0, 0.16),
                    ow,
                    od,
                    0,
                    0.0
                )
                .is_err()
        );

        // Floor-standing TelecomRack colliding with Table -> blocked.
        assert!(
            project
                .add_fixture_checked(
                    FixtureKind::TelecomRack,
                    Point::new(3.5, 2.5),
                    0.6,
                    0.6,
                    0,
                    0.0
                )
                .is_err()
        );
    }

    #[test]
    fn prevents_wall_thickness_overlap_opening_cuts_and_fixture_invasion() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(6.0, 4.0), "Sala")
            .unwrap();
        let top_wall = project
            .walls
            .iter()
            .find(|w| w.start.y.abs() < 1e-4 && w.end.y.abs() < 1e-4)
            .unwrap()
            .id;
        project
            .add_opening(top_wall, OpeningKind::Window, 0.5)
            .unwrap();

        // 1. Parallel wall only 6 cm off-axis (within masonry thickness): blocked!
        let err = project
            .add_wall_connected_checked(Point::new(0.5, 0.06), Point::new(5.5, 0.06))
            .unwrap_err();
        assert!(err.starts_with("Colisão:"), "unexpected error: {err}");

        // 2. Partition wall cutting straight through the window at x = 3.0: blocked!
        let err = project
            .add_wall_connected_checked(Point::new(3.0, 0.0), Point::new(3.0, 4.0))
            .unwrap_err();
        assert!(err.contains("janela"), "unexpected error: {err}");

        // 3. Place a sofa in the room, then try to draw a wall right through it: blocked!
        project
            .add_fixture_checked(FixtureKind::Sofa, Point::new(1.5, 2.0), 1.8, 0.8, 0, 0.0)
            .unwrap();
        let err = project
            .add_wall_connected_checked(Point::new(1.5, 0.0), Point::new(1.5, 4.0))
            .unwrap_err();
        assert!(err.contains("Sofá"), "unexpected error: {err}");

        // 4. Valid partition away from window and sofa at x = 4.5 succeeds!
        project
            .add_wall_connected_checked(Point::new(4.5, 0.0), Point::new(4.5, 4.0))
            .expect("clean T-junction partition must succeed");

        // 5. Offsetting a wall by 5 cm (overlapping its host thickness) fails!
        assert!(
            project
                .offset_element(Element::Wall(top_wall), 0.05, Point::new(3.0, 2.0))
                .is_err()
        );
    }

    #[test]
    fn corner_snap_and_smooth_slide_keep_fixtures_flush_without_penetrating() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Cozinha")
            .unwrap();
        let half = project.masonry.thickness() * 0.5;

        // Corner-snap: a 1.0 x 0.6 counter snapped against the top wall too close to
        // the left wall (x = 0.30 -> left edge at -0.20, invading left wall) gets
        // pushed cleanly right so it sits flush in the L-corner.
        let invading = make_fixture(
            FixtureKind::Counter,
            Point::new(0.30, half + 0.30),
            1.0,
            0.6,
            0,
            0.0,
        );
        assert!(project.check_fixture_placement(&invading, None).is_err());
        let snapped = project.resolve_fixture_corner_snap(invading, 0.85);
        assert!(
            project.check_fixture_placement(&snapped, None).is_ok(),
            "corner-snapped counter must be collision-free: {snapped:?}"
        );
        assert!(
            (snapped.center.x - (half + 0.50)).abs() < 0.015,
            "expected counter flush with left wall at x={}, got {}",
            half + 0.50,
            snapped.center.x
        );

        // Smooth sliding: drag a table diagonally into the top wall -> it stops flush
        // on Y while gliding along X.
        let table_id = project
            .add_fixture_checked(FixtureKind::Table, Point::new(2.5, 1.5), 1.0, 0.8, 0, 0.0)
            .unwrap();
        project.move_fixture(table_id, Point::new(0.8, -2.0));
        let moved = project.fixtures.iter().find(|f| f.id == table_id).unwrap();
        assert!(
            project
                .check_fixture_placement(moved, Some(table_id))
                .is_ok(),
            "slid table must never penetrate the wall"
        );
        assert!(
            moved.center.x > 2.9,
            "table should slide along X while constrained on Y, got x={}",
            moved.center.x
        );
        assert!(
            moved.center.y >= half + 0.40 - WALL_INTRUSION_TOL,
            "table must stop flush at top wall face, got y={}",
            moved.center.y
        );
    }

    #[test]
    fn a_fixture_blocked_on_its_way_is_not_reported_as_moved() {
        let mut project = Project::default();
        project
            .add_wall_connected_checked(Point::new(3.0, 0.0), Point::new(3.0, 4.0))
            .unwrap();
        let face = 3.0 - project.masonry.thickness() * 0.5;
        // Pressed into the wall face right up to the intrusion it tolerates.
        let center = Point::new(face - 0.5 + WALL_INTRUSION_TOL - 0.000_05, 2.0);
        let table = project
            .add_fixture_checked(FixtureKind::Table, center, 1.0, 0.8, 0, 0.0)
            .unwrap();

        // Two metres on is free floor beyond the wall, but the wall is in the way.
        let result = project.move_fixture_checked(table, Point::new(2.0, 0.0));

        assert!(
            result.is_err(),
            "a move that did not happen was reported as done"
        );
        let after = project.fixtures.iter().find(|f| f.id == table).unwrap();
        assert!(after.center.near(center, 1e-6));
        // Standing still stays a quiet no-op.
        assert!(
            project
                .move_fixture_checked(table, Point::new(0.0, 0.0))
                .is_ok()
        );
    }

    #[test]
    fn legacy_overlapping_fixture_can_escape_out_of_collision() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        let a = project
            .add_fixture_unchecked(FixtureKind::Sofa, Point::new(2.5, 2.0), 1.8, 0.8, 0)
            .unwrap();
        let b = project
            .add_fixture_unchecked(FixtureKind::Armchair, Point::new(2.6, 2.1), 0.8, 0.8, 0)
            .unwrap();
        let _ = a;

        // Pulling armchair away (+Y) reduces penetration and succeeds.
        let before = project.fixtures.iter().find(|f| f.id == b).unwrap().center;
        project.move_fixture(b, Point::new(0.0, 1.2));
        let after = project.fixtures.iter().find(|f| f.id == b).unwrap().center;
        assert!(after.y > before.y + 1.0);
        let moved = project.fixtures.iter().find(|f| f.id == b).unwrap();
        assert!(project.check_fixture_placement(moved, Some(b)).is_ok());
    }

    #[test]
    fn moving_room_and_its_furniture_together_works_while_overlapping_paste_is_blocked() {
        let mut project = Project::default();
        let room = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Quarto")
            .unwrap();
        let bed = project
            .add_fixture_checked(
                FixtureKind::BedSingle,
                Point::new(2.0, 1.5),
                0.9,
                1.9,
                0,
                0.0,
            )
            .unwrap();

        // Moving room + bed together by (+2, +1) succeeds.
        project
            .move_elements(
                &[Element::Room(room), Element::Fixture(bed)],
                Point::new(2.0, 1.0),
            )
            .expect("moving room and contained fixture together must succeed");

        // Trying to copy/paste the bed slightly shifted (overlapping itself) fails.
        assert!(
            project
                .copy_elements(
                    &[Element::Fixture(bed)],
                    &Transform::Translate(Point::new(0.2, 0.0))
                )
                .is_err()
        );
    }
}
