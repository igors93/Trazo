//! Free-form roofs (T-24): the weighted straight skeleton of any outline —
//! L, U, with courtyards (*pátios*) — with each eave edge at its own pitch
//! or standing as a gable (*oitão*), plus extruded profiles.
//!
//! The wavefront starts on the eave line and moves in, each edge at its own
//! horizontal speed (metres per metre of rise), so time is height. Corners
//! leave the hips (*espigões*, convex corners), valleys (*rincões*, reflex
//! corners) and rakes (along a gable); edges shrinking away, a reflex corner
//! running into an edge (split, or a courtyard joining the outer ring) and
//! the wavefront collapsing flat (ridges, *cumeeiras*) are found step by
//! step: every step advances to the earliest event and settles the rings.
//! Each edge's swept trapezoids are its roof face; their areas come out
//! exactly from the lengths at both ends.

use serde::{Deserialize, Serialize};

use super::{Roof, RoofSide, TileKind, TimberClass};
use crate::domain::geometry::Point;

/// Kind of line on the roof plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoofLineKind {
    /// Convex corner path (*espigão*).
    Hip,
    /// Reflex corner path (*rincão*, a gutter).
    Valley,
    /// Level line where the wavefront closes (*cumeeira*).
    Ridge,
    /// Corner path along a gable (*empena*).
    Rake,
}

impl RoofLineKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hip => "espigão",
            Self::Valley => "rincão",
            Self::Ridge => "cumeeira",
            Self::Rake => "empena",
        }
    }
}

/// A line of the skeleton, with heights above the eave at both ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoofLine {
    pub a: Point,
    pub za: f64,
    pub b: Point,
    pub zb: f64,
    pub kind: RoofLineKind,
}

impl RoofLine {
    /// True length, metres.
    pub fn length(&self) -> f64 {
        let plan = self.a.distance(self.b);
        (plan * plan + (self.zb - self.za).powi(2)).sqrt()
    }
}

/// One trapezoid swept by an edge between two events.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoofPiece {
    /// Input edge index (rings flattened in order).
    pub edge: usize,
    /// Plan corners: the edge at `t0` (start, end) then at `t1` (end, start).
    pub quad: [Point; 4],
    pub t0: f64,
    pub t1: f64,
    pub len0: f64,
    pub len1: f64,
}

/// The straight skeleton of a set of rings.
#[derive(Clone, Debug, Default)]
pub struct Skeleton {
    pub lines: Vec<RoofLine>,
    pub pieces: Vec<RoofPiece>,
    /// Highest rise above the eave, metres.
    pub top: f64,
}

#[derive(Clone, Copy)]
struct Edge {
    a: Point,
    d: Point,
    n: Point,
    s: f64,
}

#[derive(Clone, Copy)]
struct Corner {
    p: Point,
    e: usize,
    left: usize,
    right: usize,
    from: Point,
    from_t: f64,
}

fn signed_area(ring: &[Point]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| ring[i].cross(ring[(i + 1) % n]))
        .sum::<f64>()
        * 0.5
}

/// Rings oriented with the inside on the left of every edge (outer ring
/// counter-clockwise, the others clockwise), consecutive duplicates removed,
/// and for each oriented edge the input edge it came from.
pub fn oriented_rings(rings: &[Vec<Point>]) -> Result<(Vec<Vec<Point>>, Vec<usize>), String> {
    let mut out = Vec::new();
    let mut map = Vec::new();
    let mut offset = 0;
    for (index, ring) in rings.iter().enumerate() {
        let n = ring.len();
        let mut kept: Vec<(Point, usize)> = Vec::new();
        for i in 0..n {
            let next = ring[(i + 1) % n];
            if ring[i].distance(next) > 1e-6 {
                kept.push((ring[i], offset + i));
            }
        }
        offset += n;
        if kept.len() < 3 {
            return Err(format!(
                "O anel {} precisa de pelo menos 3 pontos distintos.",
                index + 1
            ));
        }
        let points: Vec<Point> = kept.iter().map(|(p, _)| *p).collect();
        let area = signed_area(&points);
        if area.abs() < 1e-6 {
            return Err(format!("O anel {} não tem área.", index + 1));
        }
        let want_positive = index == 0;
        if (area > 0.0) == want_positive {
            map.extend(kept.iter().map(|(_, e)| *e));
            out.push(points);
        } else {
            // Reversed, edge k runs from w_k = v_{m-1-k} to v_{m-2-k}: the
            // input edge leaving v_{m-2-k}.
            let m = kept.len();
            let reversed: Vec<Point> = points.iter().rev().copied().collect();
            for k in 0..m {
                map.push(kept[(2 * m - 2 - k) % m].1);
            }
            out.push(reversed);
        }
    }
    Ok((out, map))
}

/// Moves every edge of oriented rings outwards by `distance` (eaves).
pub fn offset_rings(rings: &[Vec<Point>], distance: f64) -> Vec<Vec<Point>> {
    rings
        .iter()
        .map(|ring| {
            let n = ring.len();
            (0..n)
                .map(|i| {
                    let prev = ring[(i + n - 1) % n];
                    let here = ring[i];
                    let next = ring[(i + 1) % n];
                    let d1 = here
                        .minus(prev)
                        .normalized()
                        .unwrap_or(Point::new(1.0, 0.0));
                    let d2 = next.minus(here).normalized().unwrap_or(d1);
                    let n1 = Point::new(-d1.y, d1.x);
                    let n2 = Point::new(-d2.y, d2.x);
                    let a1 = prev.minus(n1.scaled(distance));
                    let a2 = here.minus(n2.scaled(distance));
                    let denom = d1.cross(d2);
                    if denom.abs() < 1e-9 {
                        here.minus(n1.scaled(distance))
                    } else {
                        let t = a2.minus(a1).cross(d2) / denom;
                        a1.translated(d1.scaled(t))
                    }
                })
                .collect()
        })
        .collect()
}

fn velocity(edges: &[Edge], left: usize, right: usize) -> Point {
    let (l, r) = (edges[left], edges[right]);
    let det = l.n.cross(r.n);
    if det.abs() > 1e-9 {
        Point::new(
            (l.s * r.n.y - l.n.y * r.s) / det,
            (l.n.x * r.s - l.s * r.n.x) / det,
        )
    } else if l.n.dot(r.n) > 0.0 {
        l.n.scaled((l.s + r.s) * 0.5)
    } else {
        Point::ORIGIN
    }
}

fn kind_of(edges: &[Edge], left: usize, right: usize) -> Option<RoofLineKind> {
    let (l, r) = (edges[left], edges[right]);
    if l.s <= 1e-12 || r.s <= 1e-12 {
        return Some(RoofLineKind::Rake);
    }
    let turn = l.d.cross(r.d);
    if turn > 1e-9 {
        Some(RoofLineKind::Hip)
    } else if turn < -1e-9 {
        Some(RoofLineKind::Valley)
    } else {
        None
    }
}

struct Solver {
    edges: Vec<Edge>,
    rings: Vec<Vec<Corner>>,
    t: f64,
    eps: f64,
    lines: Vec<RoofLine>,
    pieces: Vec<RoofPiece>,
}

impl Solver {
    fn retire(&mut self, c: Corner) {
        let moved = c.from.distance(c.p) > self.eps || (self.t - c.from_t).abs() > self.eps;
        if moved && let Some(kind) = kind_of(&self.edges, c.left, c.right) {
            self.lines.push(RoofLine {
                a: c.from,
                za: c.from_t,
                b: c.p,
                zb: self.t,
                kind,
            });
        }
    }

    fn ridge(&mut self, a: Point, b: Point) {
        if a.distance(b) > self.eps {
            self.lines.push(RoofLine {
                a,
                za: self.t,
                b,
                zb: self.t,
                kind: RoofLineKind::Ridge,
            });
        }
    }

    fn fresh(&self, p: Point, e: usize) -> Corner {
        Corner {
            p,
            e,
            left: usize::MAX,
            right: e,
            from: p,
            from_t: self.t,
        }
    }

    /// Retires corners whose edges changed and starts them anew.
    fn refresh(&mut self) {
        for r in 0..self.rings.len() {
            let m = self.rings[r].len();
            for i in 0..m {
                let left = self.rings[r][(i + m - 1) % m].e;
                let c = self.rings[r][i];
                if c.left != left || c.right != c.e {
                    if c.left != usize::MAX {
                        self.retire(c);
                    }
                    let corner = &mut self.rings[r][i];
                    corner.left = left;
                    corner.right = corner.e;
                    corner.from = corner.p;
                    corner.from_t = self.t;
                }
            }
        }
    }

    fn reflex(&self, left: usize, right: usize) -> bool {
        self.edges[left].d.cross(self.edges[right].d) < -1e-9
    }

    fn settle(&mut self) -> Result<(), String> {
        for _ in 0..100_000 {
            if !self.settle_once() {
                self.refresh();
                return Ok(());
            }
        }
        Err("O telhado não se resolveu (geometria degenerada).".to_owned())
    }

    fn settle_once(&mut self) -> bool {
        let eps = self.eps;
        // Corners that met (an edge shrank away).
        for r in 0..self.rings.len() {
            let m = self.rings[r].len();
            if m < 2 {
                continue;
            }
            for i in 0..m {
                let j = (i + 1) % m;
                if self.rings[r][i].p.distance(self.rings[r][j].p) <= eps {
                    let (ci, cj) = (self.rings[r][i], self.rings[r][j]);
                    self.retire(ci);
                    self.retire(cj);
                    let mut merged = self.fresh(cj.p, cj.e);
                    merged.left = ci.left;
                    merged.right = usize::MAX;
                    self.rings[r][i] = merged;
                    self.rings[r].remove(j);
                    return true;
                }
            }
        }
        // Rings down to a point or a segment.
        for r in 0..self.rings.len() {
            if self.rings[r].len() <= 2 {
                let ring = self.rings.remove(r);
                if ring.len() == 2 {
                    self.ridge(ring[0].p, ring[1].p);
                }
                for c in ring {
                    self.retire(c);
                }
                return true;
            }
        }
        // Spikes: two edges folded back on one line.
        for r in 0..self.rings.len() {
            let m = self.rings[r].len();
            for i in 0..m {
                let prev = self.rings[r][(i + m - 1) % m];
                let tip = self.rings[r][i];
                let next = self.rings[r][(i + 1) % m];
                let (dl, dr) = (self.edges[prev.e].d, self.edges[tip.e].d);
                if dl.dot(dr) > -1.0 + 1e-9 {
                    continue;
                }
                let off_line = |q: Point| dl.cross(q.minus(tip.p)).abs();
                if off_line(prev.p) > eps || off_line(next.p) > eps {
                    continue;
                }
                self.retire(tip);
                if prev.p.distance(tip.p) <= next.p.distance(tip.p) {
                    self.ridge(tip.p, prev.p);
                    let p = (i + m - 1) % m;
                    self.rings[r][p].e = tip.e;
                } else {
                    self.ridge(tip.p, next.p);
                }
                self.rings[r].remove(i);
                return true;
            }
        }
        // Splits: a reflex corner on another edge.
        for r in 0..self.rings.len() {
            let m = self.rings[r].len();
            for i in 0..m {
                let c = self.rings[r][i];
                let left = self.rings[r][(i + m - 1) % m].e;
                if !self.reflex(left, c.e) {
                    continue;
                }
                for o in 0..self.rings.len() {
                    let mo = self.rings[o].len();
                    for j in 0..mo {
                        let k = (j + 1) % mo;
                        if o == r && (j == i || k == i) {
                            continue;
                        }
                        let (a, b) = (self.rings[o][j].p, self.rings[o][k].p);
                        let e = self.edges[self.rings[o][j].e];
                        let along = c.p.minus(a).dot(e.d);
                        let length = b.minus(a).dot(e.d);
                        let off = e.d.cross(c.p.minus(a)).abs();
                        if off <= eps && along >= -eps && along <= length + eps {
                            self.split(r, i, o, j);
                            return true;
                        }
                    }
                }
            }
        }
        // Rings collapsed flat.
        for r in 0..self.rings.len() {
            let points: Vec<Point> = self.rings[r].iter().map(|c| c.p).collect();
            let perimeter: f64 = (0..points.len())
                .map(|i| points[i].distance(points[(i + 1) % points.len()]))
                .sum();
            if signed_area(&points).abs() <= eps * perimeter.max(1.0) {
                let ring = self.rings.remove(r);
                let n = ring.len();
                let mut seen: Vec<(Point, Point)> = Vec::new();
                for i in 0..n {
                    let (a, b) = (ring[i].p, ring[(i + 1) % n].p);
                    if !seen.iter().any(|(x, y)| {
                        (x.distance(a) <= eps && y.distance(b) <= eps)
                            || (x.distance(b) <= eps && y.distance(a) <= eps)
                    }) {
                        seen.push((a, b));
                        self.ridge(a, b);
                    }
                }
                for c in ring {
                    self.retire(c);
                }
                return true;
            }
        }
        false
    }

    /// Reflex corner `i` of ring `r` touches edge `j → j+1` of ring `o`.
    fn split(&mut self, r: usize, i: usize, o: usize, j: usize) {
        let c = self.rings[r][i];
        self.retire(c);
        let e = self.rings[o][j].e;
        let mut va = self.fresh(c.p, c.e);
        va.right = usize::MAX;
        let mut vb = self.fresh(c.p, e);
        vb.right = usize::MAX;
        if o == r {
            let ring = self.rings.remove(r);
            let m = ring.len();
            let mut a = vec![va];
            let mut x = (i + 1) % m;
            loop {
                a.push(ring[x]);
                if x == j {
                    break;
                }
                x = (x + 1) % m;
            }
            let mut b = vec![vb];
            let mut x = (j + 1) % m;
            while x != i {
                b.push(ring[x]);
                x = (x + 1) % m;
            }
            self.rings.push(a);
            self.rings.push(b);
        } else {
            let first = self.rings[r].clone();
            let second = self.rings[o].clone();
            let (m, mo) = (first.len(), second.len());
            let mut merged = vec![va];
            for step in 1..m {
                merged.push(first[(i + step) % m]);
            }
            merged.push(vb);
            for step in 1..=mo {
                merged.push(second[(j + step) % mo]);
            }
            let (lo, hi) = (r.min(o), r.max(o));
            self.rings.remove(hi);
            self.rings.remove(lo);
            self.rings.push(merged);
        }
    }

    fn velocities(&self) -> Vec<Vec<Point>> {
        self.rings
            .iter()
            .map(|ring| {
                let m = ring.len();
                (0..m)
                    .map(|i| velocity(&self.edges, ring[(i + m - 1) % m].e, ring[i].e))
                    .collect()
            })
            .collect()
    }

    fn next_event(&self, vel: &[Vec<Point>]) -> f64 {
        let mut dt = f64::INFINITY;
        for (r, ring) in self.rings.iter().enumerate() {
            let m = ring.len();
            for i in 0..m {
                let j = (i + 1) % m;
                let d = self.edges[ring[i].e].d;
                let c = ring[j].p.minus(ring[i].p).dot(d);
                let k = vel[r][j].minus(vel[r][i]).dot(d);
                if k < -1e-12 {
                    dt = dt.min((-c / k).max(0.0));
                }
            }
        }
        for (r, ring) in self.rings.iter().enumerate() {
            let m = ring.len();
            for i in 0..m {
                let left = ring[(i + m - 1) % m].e;
                if !self.reflex(left, ring[i].e) {
                    continue;
                }
                let (p, v) = (ring[i].p, vel[r][i]);
                for (o, other) in self.rings.iter().enumerate() {
                    let mo = other.len();
                    for j in 0..mo {
                        let k = (j + 1) % mo;
                        if o == r && (j == i || k == i) {
                            continue;
                        }
                        let e = self.edges[other[j].e];
                        let dist = p.minus(e.a).dot(e.n) - e.s * self.t;
                        let closing = v.dot(e.n) - e.s;
                        if closing >= -1e-12 || dist < -self.eps {
                            continue;
                        }
                        let h = dist.max(0.0) / -closing;
                        if h >= dt {
                            continue;
                        }
                        let q = p.translated(v.scaled(h));
                        let a = other[j].p.translated(vel[o][j].scaled(h));
                        let b = other[k].p.translated(vel[o][k].scaled(h));
                        let along = q.minus(a).dot(e.d);
                        if along >= -self.eps && along <= b.minus(a).dot(e.d) + self.eps {
                            dt = h;
                        }
                    }
                }
            }
        }
        dt
    }
}

/// The straight skeleton of `rings` (the first the outline, the others
/// holes, any winding) with `speeds[e]` horizontal metres per metre of rise
/// for each input edge (0 = gable). Lines and pieces use input edge indices.
pub fn straight_skeleton(rings: &[Vec<Point>], speeds: &[f64]) -> Result<Skeleton, String> {
    let total: usize = rings.iter().map(Vec::len).sum();
    if speeds.len() != total {
        return Err("Uma velocidade por aresta.".to_owned());
    }
    if speeds.iter().any(|s| !s.is_finite() || *s < 0.0) {
        return Err("Inclinações inválidas.".to_owned());
    }
    if speeds.iter().all(|s| *s <= 1e-12) {
        return Err("Todas as arestas são oitão: o telhado não fecha.".to_owned());
    }
    let (oriented, map) = oriented_rings(rings)?;
    let mut edges = Vec::new();
    for ring in &oriented {
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let d = b.minus(a).normalized().ok_or("Aresta nula.")?;
            edges.push(Edge {
                a,
                d,
                n: Point::new(-d.y, d.x),
                s: speeds[map[edges.len()]],
            });
        }
    }
    let (mut lo, mut hi) = (
        Point::new(f64::MAX, f64::MAX),
        Point::new(f64::MIN, f64::MIN),
    );
    for p in oriented.iter().flatten() {
        lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    let size = lo.distance(hi).max(1.0);
    let mut solver = Solver {
        edges,
        rings: Vec::new(),
        t: 0.0,
        eps: 1e-7 * size,
        lines: Vec::new(),
        pieces: Vec::new(),
    };
    let mut index = 0;
    for ring in &oriented {
        let corners = ring
            .iter()
            .map(|p| {
                let corner = Corner {
                    p: *p,
                    e: index,
                    left: usize::MAX,
                    right: usize::MAX,
                    from: *p,
                    from_t: 0.0,
                };
                index += 1;
                corner
            })
            .collect();
        solver.rings.push(corners);
    }
    solver.refresh();
    let limit = 20 * total + 200;
    for _ in 0..limit {
        solver.settle()?;
        if solver.rings.is_empty() {
            break;
        }
        let vel = solver.velocities();
        let dt = solver.next_event(&vel);
        if !dt.is_finite() {
            return Err("O telhado não fecha: confira as inclinações e os oitões.".to_owned());
        }
        let t1 = solver.t + dt;
        let mut swept = Vec::new();
        for (r, ring) in solver.rings.iter().enumerate() {
            let m = ring.len();
            for i in 0..m {
                let j = (i + 1) % m;
                let (a0, b0) = (ring[i].p, ring[j].p);
                let (a1, b1) = (
                    a0.translated(vel[r][i].scaled(dt)),
                    b0.translated(vel[r][j].scaled(dt)),
                );
                if dt > 0.0 {
                    swept.push(RoofPiece {
                        edge: map[ring[i].e],
                        quad: [a0, b0, b1, a1],
                        t0: solver.t,
                        t1,
                        len0: a0.distance(b0),
                        len1: a1.distance(b1),
                    });
                }
            }
        }
        solver.pieces.extend(swept);
        for (r, ring) in solver.rings.iter_mut().enumerate() {
            for (i, corner) in ring.iter_mut().enumerate() {
                corner.p = corner.p.translated(vel[r][i].scaled(dt));
            }
        }
        solver.t = t1;
    }
    if !solver.rings.is_empty() {
        return Err("O telhado não se resolveu no limite de passos.".to_owned());
    }
    Ok(Skeleton {
        top: solver.t,
        lines: solver.lines,
        pieces: solver.pieces,
    })
}

/// A profile extruded across the outline (barrel, shed or saw-tooth roofs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoofExtrusion {
    /// Direction the profile runs along (its ridges lie across it), degrees
    /// from the plan x axis.
    pub axis_deg: f64,
    /// (distance across the outline from its first edge, rise above the
    /// eave), metres, increasing distances.
    pub profile: Vec<(f64, f64)>,
}

fn default_pitch() -> f64 {
    30.0
}
fn default_eave() -> f64 {
    2.8
}

/// A free-form roof over an outline (T-24).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkeletonRoof {
    pub id: u64,
    /// Wall line, plan coordinates.
    pub outline: Vec<Point>,
    /// Courtyards (*pátios*), open to the sky.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub courtyards: Vec<Vec<Point>>,
    /// Default pitch of every edge, percent.
    #[serde(default = "default_pitch")]
    pub pitch_percent: f64,
    /// Edges (rings flattened) with their own pitch, percent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge_pitch: Vec<(usize, f64)>,
    /// Edges standing as gables (*oitões*).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gables: Vec<usize>,
    /// Eave overhang past the wall line, metres.
    #[serde(default)]
    pub overhang_m: f64,
    /// Height of the eave line, metres.
    #[serde(default = "default_eave")]
    pub eave_m: f64,
    #[serde(default)]
    pub tile: TileKind,
    #[serde(default)]
    pub timber: TimberClass,
    /// Profile extruded instead of the skeleton.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extrusion: Option<RoofExtrusion>,
    /// Downpipes (*condutores*) drawn on the roof plan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub downpipes: Vec<Point>,
    /// Optional Wood Frame / Light Steel Frame rafter & ridge framing specification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<crate::domain::framing::FramingSpec>,
}

/// One face (*água*) of a solved roof.
#[derive(Clone, Debug, PartialEq)]
pub struct RoofFace {
    pub edge: usize,
    pub pitch_percent: f64,
    pub gable: bool,
    pub plan_m2: f64,
    /// Sloped area (vertical area for a gable wall), m².
    pub area_m2: f64,
    /// Largest horizontal run from its eave, metres.
    pub run_m: f64,
    pub eave_length_m: f64,
    /// Point on the face for the fall arrow and the downhill direction.
    pub arrow: Option<(Point, Point)>,
}

/// A solved free-form roof: absolute heights.
#[derive(Clone, Debug, Default)]
pub struct RoofPlan {
    pub eaves: Vec<Vec<Point>>,
    pub lines: Vec<RoofLine>,
    pub faces: Vec<RoofFace>,
    pub pieces: Vec<RoofPiece>,
    pub ridge_height_m: f64,
    pub plan_m2: f64,
    pub roof_m2: f64,
    pub gable_wall_m2: f64,
    pub hips_m: f64,
    pub valleys_m: f64,
    pub ridges_m: f64,
    pub rakes_m: f64,
    pub eaves_m: f64,
}

fn quad_contains(quad: &[Point; 4], p: Point) -> bool {
    let mut sign = 0.0;
    for i in 0..4 {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        if a.distance(b) < 1e-12 {
            continue;
        }
        let c = b.minus(a).cross(p.minus(a));
        if c.abs() < 1e-9 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

fn clip_half_plane(poly: &[Point], origin: Point, normal: Point, keep_above: f64) -> Vec<Point> {
    let side = |p: Point| p.minus(origin).dot(normal) - keep_above;
    let mut out = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let (sa, sb) = (side(a), side(b));
        if sa >= 0.0 {
            out.push(a);
        }
        if (sa >= 0.0) != (sb >= 0.0) {
            out.push(a.lerp(b, sa / (sa - sb)));
        }
    }
    out
}

impl SkeletonRoof {
    pub fn new(outline: Vec<Point>) -> Self {
        Self {
            id: 0,
            outline,
            courtyards: Vec::new(),
            pitch_percent: default_pitch(),
            edge_pitch: Vec::new(),
            gables: Vec::new(),
            overhang_m: 0.5,
            eave_m: default_eave(),
            tile: TileKind::default(),
            timber: TimberClass::default(),
            extrusion: None,
            downpipes: Vec::new(),
            framing: None,
        }
    }

    pub fn edge_count(&self) -> usize {
        self.outline.len() + self.courtyards.iter().map(Vec::len).sum::<usize>()
    }

    /// Pitch of edge `e` in percent, `None` for a gable.
    pub fn pitch_of(&self, e: usize) -> Option<f64> {
        if self.gables.contains(&e) {
            return None;
        }
        Some(
            self.edge_pitch
                .iter()
                .find(|(edge, _)| *edge == e)
                .map_or(self.pitch_percent, |(_, p)| *p),
        )
    }

    pub fn check(&self) -> Result<(), String> {
        if self.outline.len() < 3 {
            return Err("O contorno do telhado precisa de pelo menos 3 pontos.".to_owned());
        }
        let finite = self
            .outline
            .iter()
            .chain(self.courtyards.iter().flatten())
            .all(|p| p.is_finite());
        if !finite {
            return Err("Coordenadas inválidas.".to_owned());
        }
        if !crate::domain::geometry::polygon_is_simple(&self.outline) {
            return Err("O contorno do telhado se cruza.".to_owned());
        }
        for (i, yard) in self.courtyards.iter().enumerate() {
            if yard.len() < 3
                || !yard
                    .iter()
                    .all(|p| crate::domain::geometry::polygon_contains_point(&self.outline, *p))
            {
                return Err(format!(
                    "O pátio {} precisa ficar dentro do contorno.",
                    i + 1
                ));
            }
        }
        let pitches =
            std::iter::once(self.pitch_percent).chain(self.edge_pitch.iter().map(|e| e.1));
        for pitch in pitches {
            if !(5.0..=200.0).contains(&pitch) {
                return Err("A inclinação deve ficar entre 5 % e 200 %.".to_owned());
            }
        }
        let n = self.edge_count();
        if self.edge_pitch.iter().any(|(e, _)| *e >= n) || self.gables.iter().any(|e| *e >= n) {
            return Err(format!("O telhado tem {n} arestas (0 a {}).", n - 1));
        }
        if !(0.0..=1.5).contains(&self.overhang_m) {
            return Err("O beiral deve ficar entre 0 e 1,50 m.".to_owned());
        }
        if !(1.5..=30.0).contains(&self.eave_m) {
            return Err("A altura do beiral deve ficar entre 1,50 e 30 m.".to_owned());
        }
        if let Some(extrusion) = &self.extrusion
            && (extrusion.profile.len() < 2
                || extrusion.profile.windows(2).any(|w| w[1].0 <= w[0].0)
                || extrusion
                    .profile
                    .iter()
                    .any(|(d, z)| !d.is_finite() || !z.is_finite() || *z < 0.0))
        {
            return Err(
                "O perfil extrudado precisa de 2 ou mais pontos com distâncias crescentes e alturas ≥ 0."
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// Solves the roof: eaves, skeleton lines, faces and totals.
    pub fn solve(&self) -> Result<RoofPlan, String> {
        self.check()?;
        let mut rings = vec![self.outline.clone()];
        rings.extend(self.courtyards.iter().cloned());
        let (oriented, map) = oriented_rings(&rings)?;
        let eaves = offset_rings(&oriented, self.overhang_m);
        if let Some(extrusion) = &self.extrusion {
            return Ok(self.solve_extrusion(extrusion, eaves));
        }
        let speeds_input: Vec<f64> = (0..self.edge_count())
            .map(|e| self.pitch_of(e).map_or(0.0, |p| 100.0 / p))
            .collect();
        // Skeleton over the eaves (same edge order as `oriented`).
        let oriented_speeds: Vec<f64> = map.iter().map(|e| speeds_input[*e]).collect();
        let skeleton = straight_skeleton(&eaves, &oriented_speeds)?;
        let mut plan = RoofPlan {
            eaves: eaves.clone(),
            ridge_height_m: self.eave_m + skeleton.top,
            ..RoofPlan::default()
        };
        for line in &skeleton.lines {
            let mut line = *line;
            line.za += self.eave_m;
            line.zb += self.eave_m;
            let length = line.length();
            match line.kind {
                RoofLineKind::Hip => plan.hips_m += length,
                RoofLineKind::Valley => plan.valleys_m += length,
                RoofLineKind::Ridge => plan.ridges_m += length,
                RoofLineKind::Rake => plan.rakes_m += length,
            }
            plan.lines.push(line);
        }
        let oriented_edges: Vec<(Point, Point)> = eaves
            .iter()
            .flat_map(|ring| (0..ring.len()).map(move |i| (ring[i], ring[(i + 1) % ring.len()])))
            .collect();
        for (k, (a, b)) in oriented_edges.iter().enumerate() {
            // `skeleton.pieces[..].edge` indexes the oriented eave edges here.
            let pieces: Vec<&RoofPiece> = skeleton.pieces.iter().filter(|p| p.edge == k).collect();
            let speed = oriented_speeds[k];
            let pitch = self.pitch_of(map[k]);
            let (mut plan_m2, mut area, mut top) = (0.0, 0.0, 0.0f64);
            let mut centroid = Point::ORIGIN;
            for piece in &pieces {
                let mean = (piece.len0 + piece.len1) * 0.5;
                let dt = piece.t1 - piece.t0;
                let flat = mean * speed * dt;
                plan_m2 += flat;
                area += mean * dt * (1.0 + speed * speed).sqrt();
                top = top.max(piece.t1);
                let c = Point::new(
                    piece.quad.iter().map(|p| p.x).sum::<f64>() / 4.0,
                    piece.quad.iter().map(|p| p.y).sum::<f64>() / 4.0,
                );
                centroid = centroid.translated(c.scaled(flat));
            }
            let d = b.minus(*a).normalized().unwrap_or(Point::new(1.0, 0.0));
            let inward = Point::new(-d.y, d.x);
            let arrow =
                (plan_m2 > 1e-6).then(|| (centroid.scaled(1.0 / plan_m2), inward.scaled(-1.0)));
            plan.plan_m2 += plan_m2;
            if pitch.is_some() {
                plan.roof_m2 += area;
                plan.eaves_m += a.distance(*b);
            } else {
                plan.gable_wall_m2 += area;
            }
            plan.faces.push(RoofFace {
                edge: map[k],
                pitch_percent: pitch.unwrap_or(0.0),
                gable: pitch.is_none(),
                plan_m2,
                area_m2: area,
                run_m: top * speed,
                eave_length_m: a.distance(*b),
                arrow,
            });
        }
        plan.pieces = skeleton
            .pieces
            .iter()
            .map(|p| RoofPiece {
                edge: map[p.edge],
                ..*p
            })
            .collect();
        plan.faces.sort_by_key(|f| f.edge);
        Ok(plan)
    }

    fn solve_extrusion(&self, extrusion: &RoofExtrusion, eaves: Vec<Vec<Point>>) -> RoofPlan {
        let axis = Point::new(
            extrusion.axis_deg.to_radians().cos(),
            extrusion.axis_deg.to_radians().sin(),
        );
        let across = Point::new(-axis.y, axis.x);
        let outer = &eaves[0];
        let start = outer
            .iter()
            .map(|p| p.dot(across))
            .fold(f64::INFINITY, f64::min);
        let (lo, hi) = outer
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |acc, p| {
                (acc.0.min(p.dot(axis)), acc.1.max(p.dot(axis)))
            });
        let mut plan = RoofPlan {
            eaves: eaves.clone(),
            ..RoofPlan::default()
        };
        let profile = &extrusion.profile;
        for w in profile.windows(2) {
            let ((d0, z0), (d1, z1)) = (w[0], w[1]);
            let mut strip = clip_half_plane(outer, Point::ORIGIN, across, start + d0);
            strip = clip_half_plane(&strip, Point::ORIGIN, across.scaled(-1.0), -(start + d1));
            let mut flat = crate::domain::geometry::polygon_area(&strip);
            for yard in &eaves[1..] {
                let mut cut = clip_half_plane(yard, Point::ORIGIN, across, start + d0);
                cut = clip_half_plane(&cut, Point::ORIGIN, across.scaled(-1.0), -(start + d1));
                flat -= crate::domain::geometry::polygon_area(&cut);
            }
            let slope = (z1 - z0) / (d1 - d0);
            plan.plan_m2 += flat;
            plan.roof_m2 += flat * (1.0 + slope * slope).sqrt();
            if flat > 1e-6 {
                let mid = start + (d0 + d1) * 0.5;
                let centre = Point::ORIGIN
                    .translated(across.scaled(mid))
                    .translated(axis.scaled((lo + hi) * 0.5));
                let down = if slope > 0.0 {
                    across.scaled(-1.0)
                } else {
                    across
                };
                plan.faces.push(RoofFace {
                    edge: plan.faces.len(),
                    pitch_percent: slope.abs() * 100.0,
                    gable: false,
                    plan_m2: flat,
                    area_m2: flat * (1.0 + slope * slope).sqrt(),
                    run_m: d1 - d0,
                    eave_length_m: hi - lo,
                    arrow: (slope.abs() > 1e-9).then_some((centre, down)),
                });
            }
        }
        for (i, (d, z)) in profile.iter().enumerate() {
            let before = i.checked_sub(1).map(|k| profile[k].1);
            let after = profile.get(i + 1).map(|p| p.1);
            let kind = match (before, after) {
                (Some(b), Some(a)) if *z > b && *z > a => RoofLineKind::Ridge,
                (Some(b), Some(a)) if *z < b && *z < a => RoofLineKind::Valley,
                _ => continue,
            };
            let base = Point::ORIGIN.translated(across.scaled(start + d));
            let line = RoofLine {
                a: base.translated(axis.scaled(lo)),
                za: self.eave_m + z,
                b: base.translated(axis.scaled(hi)),
                zb: self.eave_m + z,
                kind,
            };
            match kind {
                RoofLineKind::Ridge => plan.ridges_m += line.length(),
                _ => plan.valleys_m += line.length(),
            }
            plan.lines.push(line);
        }
        plan.ridge_height_m = self.eave_m + profile.iter().map(|p| p.1).fold(0.0, f64::max);
        plan
    }

    /// Height of the roof over `p`, metres, if `p` is under it.
    pub fn height_at(&self, plan: &RoofPlan, p: Point) -> Option<f64> {
        if let Some(extrusion) = &self.extrusion {
            let axis = Point::new(
                extrusion.axis_deg.to_radians().cos(),
                extrusion.axis_deg.to_radians().sin(),
            );
            let across = Point::new(-axis.y, axis.x);
            let start = plan.eaves[0]
                .iter()
                .map(|q| q.dot(across))
                .fold(f64::INFINITY, f64::min);
            let d = p.dot(across) - start;
            return extrusion.profile.windows(2).find_map(|w| {
                (d >= w[0].0 && d <= w[1].0).then(|| {
                    let t = (d - w[0].0) / (w[1].0 - w[0].0);
                    self.eave_m + w[0].1 + (w[1].1 - w[0].1) * t
                })
            });
        }
        let piece = plan
            .pieces
            .iter()
            .filter(|piece| self.pitch_of(piece.edge).is_some())
            .find(|piece| quad_contains(&piece.quad, p))?;
        let (a, b) = (piece.quad[0], piece.quad[1]);
        let d = b.minus(a).normalized()?;
        let inward = Point::new(-d.y, d.x);
        let speed = 100.0 / self.pitch_of(piece.edge)?;
        let rise = piece.t0 + p.minus(a).dot(inward) / speed;
        Some(self.eave_m + rise.clamp(piece.t0, piece.t1))
    }

    /// The face with the longest run as a mono-pitch roof the NBR 7190
    /// sizing already knows: same pitch, run and eave length.
    pub fn sizing_roof(&self, plan: &RoofPlan) -> Result<Roof, String> {
        let face = plan
            .faces
            .iter()
            .filter(|f| !f.gable && f.run_m > 0.0)
            .max_by(|a, b| a.run_m.total_cmp(&b.run_m))
            .ok_or("O telhado não tem águas inclinadas.")?;
        let run = face.run_m.max(1.0);
        let eaves = face.eave_length_m.max(1.0);
        let low = self.eave_m;
        let high = low + run * face.pitch_percent / 100.0;
        let mut roof = Roof::new(
            Point::new(0.0, 0.0),
            Point::new(eaves, run),
            RoofSide::North,
            high,
            low,
        );
        roof.tile = self.tile;
        roof.timber = self.timber;
        roof.check()?;
        Ok(roof)
    }
}

/// How a line of the roof or falls plan is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkStyle {
    /// Eave line (*beirada*).
    Eave,
    /// Wall line under the eave (hidden, dashed).
    Wall,
    Hip,
    /// Valleys (*rincões*, gutters) and the falls' valleys.
    Valley,
    /// Ridges (*cumeeiras*) and the falls' water dividers.
    Ridge,
    Rake,
    /// Fall arrows.
    Arrow,
    /// Drains and downpipes.
    Drain,
}

/// A line of the roof or falls plan, for the canvas and the sheets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanMark {
    pub a: Point,
    pub b: Point,
    pub style: MarkStyle,
}

/// An arrow through `centre` pointing along `dir`, `length` long.
pub fn arrow_marks(centre: Point, dir: Point, length: f64) -> Vec<PlanMark> {
    let Some(d) = dir.normalized() else {
        return Vec::new();
    };
    let tail = centre.minus(d.scaled(length * 0.5));
    let head = centre.translated(d.scaled(length * 0.5));
    let side = Point::new(-d.y, d.x);
    let barb = length * 0.25;
    let back = head.minus(d.scaled(barb));
    vec![
        PlanMark {
            a: tail,
            b: head,
            style: MarkStyle::Arrow,
        },
        PlanMark {
            a: head,
            b: back.translated(side.scaled(barb * 0.5)),
            style: MarkStyle::Arrow,
        },
        PlanMark {
            a: head,
            b: back.minus(side.scaled(barb * 0.5)),
            style: MarkStyle::Arrow,
        },
    ]
}

/// A drain or downpipe: a small square with a cross.
pub fn drain_marks(centre: Point, size: f64) -> Vec<PlanMark> {
    let h = size * 0.5;
    let c = [
        Point::new(centre.x - h, centre.y - h),
        Point::new(centre.x + h, centre.y - h),
        Point::new(centre.x + h, centre.y + h),
        Point::new(centre.x - h, centre.y + h),
    ];
    let mut out: Vec<PlanMark> = (0..4)
        .map(|i| PlanMark {
            a: c[i],
            b: c[(i + 1) % 4],
            style: MarkStyle::Drain,
        })
        .collect();
    out.push(PlanMark {
        a: c[0],
        b: c[2],
        style: MarkStyle::Drain,
    });
    out.push(PlanMark {
        a: c[1],
        b: c[3],
        style: MarkStyle::Drain,
    });
    out
}

impl crate::domain::model::Project {
    /// Adds a free-form roof, returning its id.
    pub fn add_skeleton_roof(&mut self, mut roof: SkeletonRoof) -> Result<u64, String> {
        roof.solve()?;
        roof.id = self.id();
        let id = roof.id;
        self.skeleton_roofs.push(roof);
        Ok(id)
    }

    /// Changes free-form roof `id` through `edit`, kept only if it still solves.
    pub fn edit_skeleton_roof(
        &mut self,
        id: u64,
        edit: impl FnOnce(&mut SkeletonRoof),
    ) -> Result<(), String> {
        let slot = self
            .skeleton_roofs
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or("Telhado livre não encontrado.")?;
        let mut changed = slot.clone();
        edit(&mut changed);
        changed.id = id;
        changed.solve()?;
        *slot = changed;
        Ok(())
    }

    /// The roof plan (*planta de cobertura*) of every free-form roof:
    /// eaves, hidden wall line, hips, valleys, ridges, rakes, fall arrows
    /// and downpipes.
    pub fn skeleton_roof_marks(&self) -> Vec<PlanMark> {
        let mut out = Vec::new();
        for roof in &self.skeleton_roofs {
            let Ok(plan) = roof.solve() else {
                continue;
            };
            let ring_marks = |ring: &[Point], style: MarkStyle| {
                (0..ring.len())
                    .map(|i| PlanMark {
                        a: ring[i],
                        b: ring[(i + 1) % ring.len()],
                        style,
                    })
                    .collect::<Vec<_>>()
            };
            for ring in &plan.eaves {
                out.extend(ring_marks(ring, MarkStyle::Eave));
            }
            if roof.overhang_m > 0.0 {
                out.extend(ring_marks(&roof.outline, MarkStyle::Wall));
                for yard in &roof.courtyards {
                    out.extend(ring_marks(yard, MarkStyle::Wall));
                }
            }
            for line in &plan.lines {
                let style = match line.kind {
                    RoofLineKind::Hip => MarkStyle::Hip,
                    RoofLineKind::Valley => MarkStyle::Valley,
                    RoofLineKind::Ridge => MarkStyle::Ridge,
                    RoofLineKind::Rake => MarkStyle::Rake,
                };
                out.push(PlanMark {
                    a: line.a,
                    b: line.b,
                    style,
                });
            }
            for face in &plan.faces {
                if let Some((centre, dir)) = face.arrow {
                    out.extend(arrow_marks(centre, dir, 0.8));
                }
            }
            for pipe in &roof.downpipes {
                out.extend(drain_marks(*pipe, 0.15));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Vec<Point> {
        vec![
            Point::new(0.0, 0.0),
            Point::new(w, 0.0),
            Point::new(w, h),
            Point::new(0.0, h),
        ]
    }

    fn count(lines: &[RoofLine], kind: RoofLineKind) -> usize {
        lines.iter().filter(|l| l.kind == kind).count()
    }

    #[test]
    fn rectangle_hip_roof_has_four_hips_and_one_ridge() {
        let sk = straight_skeleton(&[rect(10.0, 6.0)], &[1.0; 4]).unwrap();
        assert!((sk.top - 3.0).abs() < 1e-9, "{}", sk.top);
        assert_eq!(count(&sk.lines, RoofLineKind::Hip), 4);
        let ridges: Vec<&RoofLine> = sk
            .lines
            .iter()
            .filter(|l| l.kind == RoofLineKind::Ridge)
            .collect();
        assert_eq!(ridges.len(), 1);
        assert!((ridges[0].a.distance(ridges[0].b) - 4.0).abs() < 1e-9);
        // Plan area of the swept pieces is the rectangle.
        let plan: f64 = sk
            .pieces
            .iter()
            .map(|p| (p.len0 + p.len1) * 0.5 * (p.t1 - p.t0))
            .sum();
        assert!((plan - 60.0).abs() < 1e-6, "{plan}");
    }

    #[test]
    fn gable_ends_make_a_two_water_roof() {
        // Edges: 0 bottom, 1 right, 2 top, 3 left; right and left are gables.
        let sk = straight_skeleton(&[rect(10.0, 6.0)], &[1.0, 0.0, 1.0, 0.0]).unwrap();
        assert_eq!(count(&sk.lines, RoofLineKind::Hip), 0);
        assert_eq!(count(&sk.lines, RoofLineKind::Rake), 4);
        let ridge = sk
            .lines
            .iter()
            .find(|l| l.kind == RoofLineKind::Ridge)
            .unwrap();
        assert!((ridge.a.distance(ridge.b) - 10.0).abs() < 1e-9);
    }

    #[test]
    fn l_shaped_house_gets_a_valley_at_the_reflex_corner() {
        let l = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(10.0, 4.0),
            Point::new(4.0, 4.0),
            Point::new(4.0, 10.0),
            Point::new(0.0, 10.0),
        ];
        let sk = straight_skeleton(&[l], &[1.0; 6]).unwrap();
        let valleys: Vec<&RoofLine> = sk
            .lines
            .iter()
            .filter(|l| l.kind == RoofLineKind::Valley)
            .collect();
        assert_eq!(valleys.len(), 1);
        assert!(valleys[0].a.distance(Point::new(4.0, 4.0)) < 1e-9);
        assert!(valleys[0].b.distance(Point::new(2.0, 2.0)) < 1e-6);
        assert_eq!(count(&sk.lines, RoofLineKind::Hip), 5);
        let ridge: f64 = sk
            .lines
            .iter()
            .filter(|l| l.kind == RoofLineKind::Ridge)
            .map(|l| l.a.distance(l.b))
            .sum();
        assert!((ridge - 12.0).abs() < 1e-6, "{ridge}");
        let plan: f64 = sk
            .pieces
            .iter()
            .map(|p| (p.len0 + p.len1) * 0.5 * (p.t1 - p.t0))
            .sum();
        assert!((plan - 64.0).abs() < 1e-6, "{plan}");
    }

    #[test]
    fn unequal_wings_split_and_courtyards_join() {
        let l = vec![
            Point::new(0.0, 0.0),
            Point::new(12.0, 0.0),
            Point::new(12.0, 4.0),
            Point::new(6.0, 4.0),
            Point::new(6.0, 10.0),
            Point::new(0.0, 10.0),
        ];
        let sk = straight_skeleton(&[l], &[1.0; 6]).unwrap();
        assert!((sk.top - 3.0).abs() < 1e-9);
        let plan: f64 = sk
            .pieces
            .iter()
            .map(|p| (p.len0 + p.len1) * 0.5 * (p.t1 - p.t0))
            .sum();
        assert!((plan - 84.0).abs() < 1e-6, "{plan}");

        let yard = vec![
            Point::new(4.0, 4.0),
            Point::new(8.0, 4.0),
            Point::new(8.0, 8.0),
            Point::new(4.0, 8.0),
        ];
        let sk = straight_skeleton(&[rect(12.0, 12.0), yard], &[1.0; 8]).unwrap();
        assert!((sk.top - 2.0).abs() < 1e-9, "{}", sk.top);
        let plan: f64 = sk
            .pieces
            .iter()
            .map(|p| (p.len0 + p.len1) * 0.5 * (p.t1 - p.t0))
            .sum();
        assert!((plan - 128.0).abs() < 1e-6, "{plan}");
        assert_eq!(count(&sk.lines, RoofLineKind::Valley), 4);
    }

    #[test]
    fn roof_element_reports_areas_heights_and_sizing() {
        let mut roof = SkeletonRoof::new(rect(10.0, 6.0));
        roof.pitch_percent = 50.0;
        roof.overhang_m = 0.0;
        let plan = roof.solve().unwrap();
        assert!((plan.plan_m2 - 60.0).abs() < 1e-6);
        assert!((plan.roof_m2 - 60.0 * (1.25f64).sqrt()).abs() < 1e-6);
        assert!((plan.ridge_height_m - (2.8 + 1.5)).abs() < 1e-9);
        let centre = roof.height_at(&plan, Point::new(5.0, 3.0)).unwrap();
        assert!((centre - 4.3).abs() < 1e-6, "{centre}");
        let edge = roof.height_at(&plan, Point::new(5.0, 0.5)).unwrap();
        assert!((edge - 3.05).abs() < 1e-6, "{edge}");
        assert!(roof.sizing_roof(&plan).is_ok());
        // Gable on the short ends: the faces there become walls.
        roof.gables = vec![1, 3];
        let plan = roof.solve().unwrap();
        assert!(plan.gable_wall_m2 > 0.0);
        assert!((plan.plan_m2 - 60.0).abs() < 1e-6);
        // Overhang widens the eaves.
        roof.overhang_m = 0.5;
        let plan = roof.solve().unwrap();
        assert!((plan.plan_m2 - 77.0).abs() < 1e-6, "{}", plan.plan_m2);
    }

    #[test]
    fn extruded_profile_reports_its_strips() {
        let mut roof = SkeletonRoof::new(rect(10.0, 6.0));
        roof.overhang_m = 0.0;
        roof.extrusion = Some(RoofExtrusion {
            axis_deg: 0.0,
            profile: vec![(0.0, 0.0), (3.0, 1.0), (6.0, 0.0)],
        });
        let plan = roof.solve().unwrap();
        assert!((plan.plan_m2 - 60.0).abs() < 1e-6, "{}", plan.plan_m2);
        assert_eq!(plan.lines.len(), 1);
        assert_eq!(plan.lines[0].kind, RoofLineKind::Ridge);
        assert!((plan.ridge_height_m - 3.8).abs() < 1e-9);
    }
}
