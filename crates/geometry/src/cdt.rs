//! Exact constrained Delaunay triangulation (T-24, reused by T-25's shape
//! editing).
//!
//! Coordinates are snapped to a 0.01 mm grid (from the centre of their
//! extent) and every predicate
//! (orientation, in-circle) is evaluated in `i128`, so the triangulation
//! never disagrees with itself: no sliver flips back and forth, no constraint
//! is lost to rounding. Points are inserted with Lawson flips; constraint
//! segments are recovered by flipping the edges they cross (Sloan) and the
//! Delaunay property is restored around them. Boundary rings (the outline
//! and its holes) decide what is inside by parity; inner constraints
//! (ridges, valleys, split lines) only divide.

use std::collections::{HashMap, VecDeque};

use super::Point;

/// Grid step: hundredths of a millimetre.
const GRID: f64 = 100_000.0;

/// The widest extent accepted, metres: with coordinates taken from the
/// centre of the extent, 2 km keeps the in-circle determinant inside `i128`.
const EXTENT_M: f64 = 2_000.0;

type Q = (i64, i64);

/// A finished triangulation: the points (input ones first, deduplicated on
/// the millimetre grid, then the crossings of constraints), the triangles
/// inside the boundary (counter-clockwise in plan, x right / y up) and the
/// constrained edges.
#[derive(Clone, Debug, Default)]
pub struct Triangulation {
    pub points: Vec<Point>,
    pub triangles: Vec<[usize; 3]>,
    /// Constrained edges (index pairs, smaller first) and whether each is on
    /// a boundary ring.
    pub constrained: Vec<(usize, usize, bool)>,
}

impl Triangulation {
    /// Index of the point at `p` (same millimetre).
    pub fn index_of(&self, p: Point) -> Option<usize> {
        self.points.iter().position(|v| v.distance(p) < 0.5 / GRID)
    }

    /// Whether the edge between `a` and `b` is constrained.
    pub fn is_constrained(&self, a: usize, b: usize) -> bool {
        let key = (a.min(b), a.max(b));
        self.constrained.iter().any(|(x, y, _)| (*x, *y) == key)
    }

    /// Unique edges of the inside triangles.
    pub fn edges(&self) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = self
            .triangles
            .iter()
            .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
            .map(|(a, b)| (a.min(b), a.max(b)))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Total area of the inside triangles, m².
    pub fn area(&self) -> f64 {
        self.triangles
            .iter()
            .map(|t| {
                let (a, b, c) = (self.points[t[0]], self.points[t[1]], self.points[t[2]]);
                b.minus(a).cross(c.minus(a)) * 0.5
            })
            .sum()
    }
}

fn quantize(p: Point, origin: Point) -> Q {
    (
        ((p.x - origin.x) * GRID).round() as i64,
        ((p.y - origin.y) * GRID).round() as i64,
    )
}

fn unquantize(q: Q, origin: Point) -> Point {
    Point::new(q.0 as f64 / GRID + origin.x, q.1 as f64 / GRID + origin.y)
}

fn orient(a: Q, b: Q, c: Q) -> i128 {
    let (ax, ay) = ((b.0 - a.0) as i128, (b.1 - a.1) as i128);
    let (bx, by) = ((c.0 - a.0) as i128, (c.1 - a.1) as i128);
    (ax * by - ay * bx).signum()
}

/// Positive when `d` is strictly inside the circle through the
/// counter-clockwise `a`, `b`, `c`.
fn incircle(a: Q, b: Q, c: Q, d: Q) -> i128 {
    let rel = |p: Q| ((p.0 - d.0) as i128, (p.1 - d.1) as i128);
    let (ax, ay) = rel(a);
    let (bx, by) = rel(b);
    let (cx, cy) = rel(c);
    let (a2, b2, c2) = (ax * ax + ay * ay, bx * bx + by * by, cx * cx + cy * cy);
    let det = a2 * (bx * cy - by * cx) - b2 * (ax * cy - ay * cx) + c2 * (ax * by - ay * bx);
    det.signum()
}

fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// Whether the open segments `a-b` and `c-d` cross at a single inner point.
fn proper_cross(a: Q, b: Q, c: Q, d: Q) -> bool {
    let (o1, o2) = (orient(a, b, c), orient(a, b, d));
    let (o3, o4) = (orient(c, d, a), orient(c, d, b));
    o1 * o2 < 0 && o3 * o4 < 0
}

struct Mesh {
    origin: Point,
    p: Vec<Q>,
    tri: Vec<[usize; 3]>,
    dead: Vec<bool>,
    edges: HashMap<(usize, usize), usize>,
    fixed: HashMap<(usize, usize), bool>,
}

impl Mesh {
    fn add(&mut self, t: [usize; 3]) -> usize {
        let index = self.tri.len();
        self.tri.push(t);
        self.dead.push(false);
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            self.edges.insert((a, b), index);
        }
        index
    }

    fn kill(&mut self, index: usize) {
        let t = self.tri[index];
        self.dead[index] = true;
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if self.edges.get(&(a, b)) == Some(&index) {
                self.edges.remove(&(a, b));
            }
        }
    }

    /// The vertex opposite the directed edge `a → b`.
    fn third(&self, a: usize, b: usize) -> Option<usize> {
        let t = self.tri[*self.edges.get(&(a, b))?];
        t.iter().copied().find(|v| *v != a && *v != b)
    }

    /// Flips edge `a-b`; returns the new edge's ends.
    fn flip(&mut self, a: usize, b: usize) -> Option<(usize, usize)> {
        let t1 = *self.edges.get(&(a, b))?;
        let t2 = *self.edges.get(&(b, a))?;
        let c = self.third(a, b)?;
        let d = self.third(b, a)?;
        self.kill(t1);
        self.kill(t2);
        self.add([a, d, c]);
        self.add([d, b, c]);
        Some((c, d))
    }

    fn legalize(&mut self, mut stack: Vec<(usize, usize)>, apex: usize) {
        let mut guard = 0;
        while let Some((a, b)) = stack.pop() {
            guard += 1;
            if guard > 100_000 {
                break;
            }
            if self.fixed.contains_key(&key(a, b)) {
                continue;
            }
            let Some(d) = self.third(b, a) else {
                continue;
            };
            if incircle(self.p[a], self.p[b], self.p[apex], self.p[d]) > 0
                && self.flip(a, b).is_some()
            {
                stack.push((a, d));
                stack.push((d, b));
            }
        }
    }

    fn insert(&mut self, index: usize) -> Result<(), String> {
        let q = self.p[index];
        let found = (0..self.tri.len()).find(|&t| {
            if self.dead[t] {
                return false;
            }
            let [a, b, c] = self.tri[t];
            orient(self.p[a], self.p[b], q) >= 0
                && orient(self.p[b], self.p[c], q) >= 0
                && orient(self.p[c], self.p[a], q) >= 0
        });
        let t = found.ok_or("Ponto fora da triangulação.")?;
        let [a, b, c] = self.tri[t];
        let zeros = [
            orient(self.p[a], self.p[b], q) == 0,
            orient(self.p[b], self.p[c], q) == 0,
            orient(self.p[c], self.p[a], q) == 0,
        ];
        let on_edge = zeros.iter().position(|z| *z);
        match on_edge {
            None => {
                self.kill(t);
                self.add([a, b, index]);
                self.add([b, c, index]);
                self.add([c, a, index]);
                self.legalize(vec![(a, b), (b, c), (c, a)], index);
            }
            Some(k) => {
                let (a, b, c) = match k {
                    0 => (a, b, c),
                    1 => (b, c, a),
                    _ => (c, a, b),
                };
                let neighbour = self.edges.get(&(b, a)).copied();
                self.kill(t);
                self.add([a, index, c]);
                self.add([index, b, c]);
                let mut stack = vec![(c, a), (b, c)];
                if let Some(t2) = neighbour {
                    let d = self.third(b, a).ok_or("Malha inconsistente.")?;
                    self.kill(t2);
                    self.add([b, index, d]);
                    self.add([index, a, d]);
                    stack.extend([(d, b), (a, d)]);
                }
                if let Some(boundary) = self.fixed.remove(&key(a, b)) {
                    self.fixed.insert(key(a, index), boundary);
                    self.fixed.insert(key(index, b), boundary);
                }
                self.legalize(stack, index);
            }
        }
        Ok(())
    }

    fn has_edge(&self, a: usize, b: usize) -> bool {
        self.edges.contains_key(&(a, b)) || self.edges.contains_key(&(b, a))
    }

    fn constrain(
        &mut self,
        a: usize,
        b: usize,
        boundary: bool,
        depth: usize,
    ) -> Result<(), String> {
        if a == b {
            return Ok(());
        }
        if depth > 64 {
            return Err("Restrição degenerada.".to_owned());
        }
        if self.has_edge(a, b) {
            let entry = self.fixed.entry(key(a, b)).or_insert(boundary);
            *entry |= boundary;
            return Ok(());
        }
        let (qa, qb) = (self.p[a], self.p[b]);
        // A vertex on the segment splits it.
        let along = |q: Q| {
            let (dx, dy) = ((qb.0 - qa.0) as i128, (qb.1 - qa.1) as i128);
            (q.0 - qa.0) as i128 * dx + (q.1 - qa.1) as i128 * dy
        };
        let length2 = along(qb);
        let on = (0..self.p.len())
            .filter(|&v| v != a && v != b)
            .filter(|&v| orient(qa, qb, self.p[v]) == 0)
            .filter(|&v| {
                let s = along(self.p[v]);
                s > 0 && s < length2
            })
            .min_by_key(|&v| along(self.p[v]));
        if let Some(v) = on {
            self.constrain(a, v, boundary, depth + 1)?;
            return self.constrain(v, b, boundary, depth + 1);
        }
        let mut crossing: VecDeque<(usize, usize)> = VecDeque::new();
        let mut seen = std::collections::HashSet::new();
        for &(u, v) in self.edges.keys() {
            if seen.insert(key(u, v)) && proper_cross(qa, qb, self.p[u], self.p[v]) {
                if self.fixed.contains_key(&key(u, v)) {
                    return Err(format!(
                        "Duas linhas obrigatórias se cruzam perto de ({:.2}; {:.2}).",
                        (unquantize(self.p[u], self.origin).x
                            + unquantize(self.p[v], self.origin).x)
                            / 2.0,
                        (unquantize(self.p[u], self.origin).y
                            + unquantize(self.p[v], self.origin).y)
                            / 2.0
                    ));
                }
                crossing.push_back((u, v));
            }
        }
        let mut created = Vec::new();
        let mut guard = 0;
        while let Some((u, v)) = crossing.pop_front() {
            guard += 1;
            if guard > 200_000 {
                return Err("Não foi possível impor uma linha obrigatória.".to_owned());
            }
            let (Some(x), Some(y)) = (self.third(u, v), self.third(v, u)) else {
                continue;
            };
            let (px, py) = (self.p[x], self.p[y]);
            let convex = orient(px, py, self.p[u]) * orient(px, py, self.p[v]) < 0;
            if !convex {
                crossing.push_back((u, v));
                continue;
            }
            let (c, d) = self.flip(u, v).ok_or("Malha inconsistente.")?;
            if proper_cross(qa, qb, self.p[c], self.p[d]) {
                crossing.push_back((c, d));
            } else {
                created.push((c, d));
            }
        }
        self.fixed.insert(key(a, b), boundary);
        // Restore the Delaunay property around the new edges.
        let mut changed = true;
        let mut rounds = 0;
        while changed && rounds < 64 {
            changed = false;
            rounds += 1;
            for slot in created.iter_mut() {
                let (u, v) = *slot;
                if self.fixed.contains_key(&key(u, v)) || !self.edges.contains_key(&(u, v)) {
                    continue;
                }
                let (Some(c), Some(d)) = (self.third(u, v), self.third(v, u)) else {
                    continue;
                };
                if incircle(self.p[u], self.p[v], self.p[c], self.p[d]) > 0
                    && let Some(edge) = self.flip(u, v)
                {
                    *slot = edge;
                    changed = true;
                }
            }
        }
        Ok(())
    }
}

/// Splits every segment where another crosses it or ends on it.
fn split_segments(segments: &[(Point, Point, bool)]) -> Vec<(Point, Point, bool)> {
    let mut cuts: Vec<Vec<f64>> = vec![Vec::new(); segments.len()];
    for i in 0..segments.len() {
        for j in (i + 1)..segments.len() {
            let (a, b, _) = segments[i];
            let (c, d, _) = segments[j];
            let r = b.minus(a);
            let s = d.minus(c);
            let denom = r.cross(s);
            if denom.abs() < 1e-12 {
                continue;
            }
            let t = c.minus(a).cross(s) / denom;
            let u = c.minus(a).cross(r) / denom;
            let inside = |v: f64| (-1e-9..=1.0 + 1e-9).contains(&v);
            if inside(t) && inside(u) {
                if t > 1e-9 && t < 1.0 - 1e-9 {
                    cuts[i].push(t);
                }
                if u > 1e-9 && u < 1.0 - 1e-9 {
                    cuts[j].push(u);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (index, (a, b, boundary)) in segments.iter().enumerate() {
        let mut ts = cuts[index].clone();
        ts.push(0.0);
        ts.push(1.0);
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
        for pair in ts.windows(2) {
            let (p, q) = (a.lerp(*b, pair[0]), a.lerp(*b, pair[1]));
            if p.distance(q) >= 1.0 / GRID {
                out.push((p, q, *boundary));
            }
        }
    }
    out
}

/// Triangulates the region inside `outer` and outside every ring of
/// `holes`, with extra `points` and inner constraint `segments` (both
/// clipped by the caller to the region). Rings may wind either way.
pub fn triangulate(
    outer: &[Point],
    holes: &[Vec<Point>],
    points: &[Point],
    segments: &[(Point, Point)],
) -> Result<Triangulation, String> {
    if outer.len() < 3 {
        return Err("O contorno precisa de pelo menos 3 pontos.".to_owned());
    }
    let all = outer
        .iter()
        .chain(holes.iter().flatten())
        .chain(points)
        .chain(segments.iter().flat_map(|(a, b)| [a, b]));
    let mut bounds = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in all {
        if !p.is_finite() || p.x.abs() > 1e6 || p.y.abs() > 1e6 {
            return Err("Coordenada inválida.".to_owned());
        }
        bounds = (
            bounds.0.min(p.x),
            bounds.1.min(p.y),
            bounds.2.max(p.x),
            bounds.3.max(p.y),
        );
    }
    let mut raw: Vec<(Point, Point, bool)> = Vec::new();
    for ring in std::iter::once(outer).chain(holes.iter().map(Vec::as_slice)) {
        for i in 0..ring.len() {
            raw.push((ring[i], ring[(i + 1) % ring.len()], true));
        }
    }
    raw.extend(segments.iter().map(|(a, b)| (*a, *b, false)));
    let pieces = split_segments(&raw);

    let extent = (bounds.2 - bounds.0).max(bounds.3 - bounds.1).max(1.0);
    if extent > EXTENT_M {
        return Err("A triangulação aceita até 2 km de extensão.".to_owned());
    }
    let origin = Point::new((bounds.0 + bounds.2) * 0.5, (bounds.1 + bounds.3) * 0.5);
    let mut mesh = Mesh {
        origin,
        p: Vec::new(),
        tri: Vec::new(),
        dead: Vec::new(),
        edges: HashMap::new(),
        fixed: HashMap::new(),
    };
    // A super-triangle three extents wide holds every point; the boundary
    // constraints keep it out of the result.
    let size = (extent * GRID).ceil() as i64;
    mesh.p.push((-3 * size, -2 * size));
    mesh.p.push((3 * size, -2 * size));
    mesh.p.push((0, 3 * size));
    mesh.add([0, 1, 2]);

    let mut lookup: HashMap<Q, usize> = HashMap::new();
    let mut vertex = |mesh: &mut Mesh, p: Point| -> Result<usize, String> {
        let q = quantize(p, origin);
        if let Some(index) = lookup.get(&q) {
            return Ok(*index);
        }
        let index = mesh.p.len();
        mesh.p.push(q);
        lookup.insert(q, index);
        mesh.insert(index)?;
        Ok(index)
    };
    for p in outer.iter().chain(holes.iter().flatten()).chain(points) {
        vertex(&mut mesh, *p)?;
    }
    let mut constraints = Vec::new();
    for (a, b, boundary) in &pieces {
        let (ia, ib) = (vertex(&mut mesh, *a)?, vertex(&mut mesh, *b)?);
        constraints.push((ia, ib, *boundary));
    }
    for (a, b, boundary) in constraints {
        mesh.constrain(a, b, boundary, 0)?;
    }

    // Inside by parity of boundary edges crossed from the far outside.
    let mut depth: Vec<Option<u32>> = vec![None; mesh.tri.len()];
    let mut queue = VecDeque::new();
    for (t, slot) in depth.iter_mut().enumerate() {
        if !mesh.dead[t] && mesh.tri[t].iter().any(|v| *v < 3) {
            *slot = Some(0);
            queue.push_back(t);
        }
    }
    while let Some(t) = queue.pop_front() {
        let here = depth[t].unwrap_or(0);
        let [a, b, c] = mesh.tri[t];
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let Some(&n) = mesh.edges.get(&(v, u)) else {
                continue;
            };
            let wall = mesh.fixed.get(&key(u, v)).copied().unwrap_or(false);
            let next = here + u32::from(wall);
            if depth[n].is_some_and(|d| d <= next) {
                continue;
            }
            depth[n] = Some(next);
            if wall {
                queue.push_back(n);
            } else {
                queue.push_front(n);
            }
        }
    }
    let triangles: Vec<[usize; 3]> = (0..mesh.tri.len())
        .filter(|&t| !mesh.dead[t] && depth[t].is_some_and(|d| d % 2 == 1))
        .map(|t| {
            let [a, b, c] = mesh.tri[t];
            [a - 3, b - 3, c - 3]
        })
        .collect();
    let constrained = mesh
        .fixed
        .iter()
        .filter(|((a, b), _)| *a >= 3 && *b >= 3)
        .map(|((a, b), boundary)| (a - 3, b - 3, *boundary))
        .collect();
    Ok(Triangulation {
        points: mesh.p[3..].iter().map(|q| unquantize(*q, origin)).collect(),
        triangles,
        constrained,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f64) -> Vec<Point> {
        vec![
            Point::new(0.0, 0.0),
            Point::new(size, 0.0),
            Point::new(size, size),
            Point::new(0.0, size),
        ]
    }

    #[test]
    fn square_with_a_hole_keeps_the_hole_empty() {
        let hole = vec![
            Point::new(4.0, 4.0),
            Point::new(6.0, 4.0),
            Point::new(6.0, 6.0),
            Point::new(4.0, 6.0),
        ];
        let mesh = triangulate(&square(10.0), &[hole], &[], &[]).unwrap();
        assert!((mesh.area() - 96.0).abs() < 1e-6, "{}", mesh.area());
        assert!(mesh.triangles.iter().all(|t| {
            let c = Point::new(
                (mesh.points[t[0]].x + mesh.points[t[1]].x + mesh.points[t[2]].x) / 3.0,
                (mesh.points[t[0]].y + mesh.points[t[1]].y + mesh.points[t[2]].y) / 3.0,
            );
            !(c.x > 4.0 && c.x < 6.0 && c.y > 4.0 && c.y < 6.0)
        }));
    }

    #[test]
    fn crossing_constraints_are_split_and_kept() {
        let segments = [
            (Point::new(0.0, 0.0), Point::new(10.0, 10.0)),
            (Point::new(0.0, 10.0), Point::new(10.0, 0.0)),
        ];
        let mesh = triangulate(&square(10.0), &[], &[], &segments).unwrap();
        let centre = mesh
            .index_of(Point::new(5.0, 5.0))
            .expect("crossing inserted");
        let corner = mesh.index_of(Point::new(0.0, 0.0)).unwrap();
        assert!(mesh.is_constrained(centre, corner));
        assert!((mesh.area() - 100.0).abs() < 1e-6);
        assert_eq!(mesh.triangles.len(), 4);
    }

    #[test]
    fn interior_points_make_a_delaunay_mesh() {
        let points = [Point::new(5.0, 5.0), Point::new(2.0, 7.0)];
        let mesh = triangulate(&square(10.0), &[], &points, &[]).unwrap();
        assert!((mesh.area() - 100.0).abs() < 1e-6);
        // Every triangle is counter-clockwise and none has a point inside its circle.
        for t in &mesh.triangles {
            let q: Vec<Q> = t
                .iter()
                .map(|i| quantize(mesh.points[*i], Point::ORIGIN))
                .collect();
            assert!(orient(q[0], q[1], q[2]) > 0);
            for p in &mesh.points {
                assert!(incircle(q[0], q[1], q[2], quantize(*p, Point::ORIGIN)) <= 0);
            }
        }
    }

    #[test]
    fn clockwise_outline_and_l_shape_work() {
        let mut l = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(10.0, 4.0),
            Point::new(4.0, 4.0),
            Point::new(4.0, 10.0),
            Point::new(0.0, 10.0),
        ];
        l.reverse();
        let mesh = triangulate(&l, &[], &[], &[]).unwrap();
        assert!((mesh.area() - 64.0).abs() < 1e-6, "{}", mesh.area());
    }
}
