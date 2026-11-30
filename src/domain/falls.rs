//! Falls to drains (*caimentos para ralos*, T-24): the screed planes of a
//! waterproofed slab or terrace worked out from where its drains are and the
//! least fall it must have, the way a builder lays it out.
//!
//! Each drain takes the part of the slab nearer to it than to any other
//! (the lines halfway between drains are ridges, *divisores*, at the top
//! level, like the outline). From each drain a valley runs to every corner
//! of its part it sees; corners of openings (*shafts*, skylights) it can only
//! reach around another opening are reached by the shortest way (Dijkstra
//! over the corners that see each other) and sit on the drain's cone, so
//! water reaching them runs on down. The planes come from an exact
//! constrained Delaunay mesh of the slab with the ridges and valleys forced
//! in; each drain goes down just enough for every plane of its part to fall
//! at least the asked percentage. Whatever cannot drain — a corner hidden
//! behind the outline, a flat patch, a pond — is reported, never smoothed
//! over.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::geometry::{Point, cdt, polygon_area, polygon_contains_point};

/// The most drains on one slab.
pub const MAX_DRAINS: usize = 100;

fn default_fall() -> f64 {
    1.0
}
fn default_screed() -> f64 {
    0.02
}

/// A slab with falls to drains, stored in the project and drawn on the plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlabFalls {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    pub outline: Vec<Point>,
    /// Openings through the slab (shafts, skylights) the water goes around.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub openings: Vec<Vec<Point>>,
    pub drains: Vec<Point>,
    /// Least fall, percent (NBR 9575 asks 1 % towards the drains).
    #[serde(default = "default_fall")]
    pub fall_percent: f64,
    /// Extra ridges drawn by hand (split lines at the top level).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ridges: Vec<(Point, Point)>,
    /// Thinnest screed, at the drains, metres.
    #[serde(default = "default_screed")]
    pub min_screed_m: f64,
}

/// A plane of the screed: three corners with their level (0 at the top,
/// negative below).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FallPlane {
    pub corners: [(Point, f64); 3],
    /// Fall, percent, and the downhill direction in plan.
    pub fall_percent: f64,
    pub downhill: Point,
}

impl FallPlane {
    pub fn area(&self) -> f64 {
        let [a, b, c] = self.corners;
        (b.0.minus(a.0).cross(c.0.minus(a.0)) * 0.5).abs()
    }

    pub fn centroid(&self) -> Point {
        let [a, b, c] = self.corners;
        Point::new((a.0.x + b.0.x + c.0.x) / 3.0, (a.0.y + b.0.y + c.0.y) / 3.0)
    }
}

/// The solved falls.
#[derive(Clone, Debug, Default)]
pub struct FallsPlan {
    /// Each drain and how far below the top it sits, metres (positive).
    pub drains: Vec<(Point, f64)>,
    pub planes: Vec<FallPlane>,
    pub ridges: Vec<(Point, Point)>,
    pub valleys: Vec<(Point, Point)>,
    pub area_m2: f64,
    pub min_fall_percent: f64,
    /// Screed at the top level (thickest), metres.
    pub max_screed_m: f64,
    pub mortar_m3: f64,
    /// Area each drain takes, m².
    pub catchment_m2: Vec<f64>,
    /// What could not be made to drain.
    pub problems: Vec<String>,
}

fn at(p: Point) -> String {
    format!("({:.2}; {:.2})", p.x, p.y)
}

/// Whether the open segments cross at an inner point of both.
fn crosses(a: Point, b: Point, c: Point, d: Point) -> bool {
    let r = b.minus(a);
    let s = d.minus(c);
    let denom = r.cross(s);
    if denom.abs() < 1e-12 {
        return false;
    }
    let t = c.minus(a).cross(s) / denom;
    let u = c.minus(a).cross(r) / denom;
    t > 1e-7 && t < 1.0 - 1e-7 && u > 1e-7 && u < 1.0 - 1e-7
}

fn on_segment(p: Point, a: Point, b: Point) -> bool {
    super::geometry::distance_to_segment(p, a, b) < 1e-4
}

fn ring_edges(ring: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    (0..ring.len()).map(move |i| (ring[i], ring[(i + 1) % ring.len()]))
}

struct Region<'a> {
    outline: &'a [Point],
    openings: &'a [Vec<Point>],
}

impl Region<'_> {
    fn edges(&self) -> Vec<(Point, Point)> {
        std::iter::once(self.outline)
            .chain(self.openings.iter().map(Vec::as_slice))
            .flat_map(ring_edges)
            .collect()
    }

    fn inside(&self, p: Point) -> bool {
        polygon_contains_point(self.outline, p)
            && !self.openings.iter().any(|o| polygon_contains_point(o, p))
    }

    fn on_boundary(&self, p: Point) -> bool {
        self.edges().iter().any(|(a, b)| on_segment(p, *a, *b))
    }

    /// Pieces of `a-b` inside the region.
    fn clip(&self, a: Point, b: Point) -> Vec<(Point, Point)> {
        let mut ts = vec![0.0, 1.0];
        for (c, d) in self.edges() {
            if let Some((_, t, u)) = super::geometry::line_intersection(a, b, c, d)
                && (-1e-9..=1.0 + 1e-9).contains(&t)
                && (-1e-9..=1.0 + 1e-9).contains(&u)
            {
                ts.push(t.clamp(0.0, 1.0));
            }
        }
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
        ts.windows(2)
            .filter_map(|w| {
                let (p, q) = (a.lerp(b, w[0]), a.lerp(b, w[1]));
                (p.distance(q) > 1e-3 && self.inside(p.midpoint(q))).then_some((p, q))
            })
            .collect()
    }
}

/// Convex polygon clipped to the side of the bisector nearer `keep`.
fn clip_bisector(poly: &[Point], keep: Point, other: Point) -> Vec<Point> {
    let mid = keep.midpoint(other);
    let normal = keep.minus(other);
    let side = |p: Point| p.minus(mid).dot(normal);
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

impl SlabFalls {
    pub fn new(outline: Vec<Point>, drains: Vec<Point>) -> Self {
        Self {
            id: 0,
            name: String::new(),
            outline,
            openings: Vec::new(),
            drains,
            fall_percent: default_fall(),
            ridges: Vec::new(),
            min_screed_m: default_screed(),
        }
    }

    pub fn check(&self) -> Result<(), String> {
        if self.outline.len() < 3 || polygon_area(&self.outline) < 0.01 {
            return Err("O contorno da laje precisa de pelo menos 3 pontos e área.".to_owned());
        }
        if !super::geometry::polygon_is_simple(&self.outline) {
            return Err("O contorno da laje se cruza.".to_owned());
        }
        if self.drains.is_empty() {
            return Err("Informe pelo menos um ralo.".to_owned());
        }
        if self.drains.len() > MAX_DRAINS {
            return Err(format!("No máximo {MAX_DRAINS} ralos por laje."));
        }
        if !(self.fall_percent > 0.0 && self.fall_percent <= 20.0) {
            return Err("O caimento deve ficar entre 0 e 20 %.".to_owned());
        }
        if !(0.0..=0.2).contains(&self.min_screed_m) {
            return Err("A espessura mínima do contrapiso deve ficar entre 0 e 20 cm.".to_owned());
        }
        let region = Region {
            outline: &self.outline,
            openings: &self.openings,
        };
        for (k, d) in self.drains.iter().enumerate() {
            if !region.inside(*d) || region.on_boundary(*d) {
                return Err(format!(
                    "O ralo em {} está fora da laje ou numa abertura.",
                    at(*d)
                ));
            }
            if self.drains[k + 1..].iter().any(|e| e.distance(*d) < 0.05) {
                return Err(format!(
                    "Há dois ralos a menos de 5 cm em {}: um basta.",
                    at(*d)
                ));
            }
        }
        Ok(())
    }

    /// Works out the planes.
    pub fn solve(&self) -> Result<FallsPlan, String> {
        self.check()?;
        let f = self.fall_percent / 100.0;
        let region = Region {
            outline: &self.outline,
            openings: &self.openings,
        };
        let mut problems = Vec::new();
        if self.fall_percent < 1.0 {
            problems.push(
                "Caimento abaixo de 1 %: a NBR 9575 pede pelo menos 1 % para os ralos.".to_owned(),
            );
        }

        // Ridges: the Voronoi edges between drains, clipped to the slab.
        let (mut lo, mut hi) = (
            Point::new(f64::MAX, f64::MAX),
            Point::new(f64::MIN, f64::MIN),
        );
        for p in &self.outline {
            lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        let pad = lo.distance(hi) + 1.0;
        let frame = vec![
            Point::new(lo.x - pad, lo.y - pad),
            Point::new(hi.x + pad, lo.y - pad),
            Point::new(hi.x + pad, hi.y + pad),
            Point::new(lo.x - pad, hi.y + pad),
        ];
        let mut ridges: Vec<(Point, Point)> = Vec::new();
        for (i, d) in self.drains.iter().enumerate() {
            let mut cell = frame.clone();
            for (j, e) in self.drains.iter().enumerate() {
                if i != j {
                    cell = clip_bisector(&cell, *d, *e);
                }
            }
            for (a, b) in ring_edges(&cell) {
                let mid = a.midpoint(b);
                let mine = mid.distance(*d);
                let shared = self
                    .drains
                    .iter()
                    .enumerate()
                    .any(|(j, e)| j > i && (mid.distance(*e) - mine).abs() < 1e-6);
                if shared {
                    ridges.extend(region.clip(a, b));
                }
            }
        }
        for (a, b) in &self.ridges {
            ridges.extend(region.clip(*a, *b));
        }

        // Nodes that matter: drains, the slab's and openings' corners, ridge ends.
        let mut tops: Vec<Point> = self.outline.clone();
        for (a, b) in &ridges {
            for p in [*a, *b] {
                if !tops.iter().any(|q| q.distance(p) < 1e-4) {
                    tops.push(p);
                }
            }
        }
        let corners: Vec<Point> = self.openings.iter().flatten().copied().collect();
        let boundary = region.edges();
        let clear = |a: Point, b: Point| {
            a.distance(b) > 1e-6
                && !boundary.iter().any(|(c, d)| crosses(a, b, *c, *d))
                && !ridges.iter().any(|(c, d)| crosses(a, b, *c, *d))
                && region.inside(a.midpoint(b))
                && !region.on_boundary(a.midpoint(b))
        };
        let along_opening = |a: Point, b: Point| {
            let mid = a.midpoint(b);
            self.openings
                .iter()
                .any(|o| ring_edges(o).any(|(c, d)| on_segment(mid, c, d)))
        };
        let walkable = |a: Point, b: Point| {
            a.distance(b) > 1e-6
                && !boundary.iter().any(|(c, d)| crosses(a, b, *c, *d))
                && !ridges.iter().any(|(c, d)| crosses(a, b, *c, *d))
                && (along_opening(a, b)
                    || (region.inside(a.midpoint(b)) && !region.on_boundary(a.midpoint(b))))
        };
        let on_rim = |p: Point| ring_edges(&self.outline).any(|(a, b)| on_segment(p, a, b));
        let nearest = |p: Point| {
            (0..self.drains.len())
                .min_by(|x, y| {
                    p.distance(self.drains[*x])
                        .total_cmp(&p.distance(self.drains[*y]))
                })
                .unwrap_or(0)
        };

        // Shortest ways around the openings: Dijkstra from every drain over
        // the opening corners that see each other.
        let n_d = self.drains.len();
        let nodes: Vec<Point> = self.drains.iter().chain(&corners).copied().collect();
        let mut dist = vec![f64::INFINITY; nodes.len()];
        let mut owner = vec![usize::MAX; nodes.len()];
        let mut parent = vec![usize::MAX; nodes.len()];
        let mut done = vec![false; nodes.len()];
        for k in 0..n_d {
            dist[k] = 0.0;
            owner[k] = k;
        }
        loop {
            let next = (0..nodes.len())
                .filter(|k| !done[*k] && dist[*k].is_finite())
                .min_by(|a, b| dist[*a].total_cmp(&dist[*b]));
            let Some(u) = next else { break };
            done[u] = true;
            for v in n_d..nodes.len() {
                if done[v] || !walkable(nodes[u], nodes[v]) {
                    continue;
                }
                let alt = dist[u] + nodes[u].distance(nodes[v]);
                if alt < dist[v] - 1e-12 {
                    dist[v] = alt;
                    owner[v] = owner[u];
                    parent[v] = u;
                }
            }
        }

        // Valleys: drain to each top corner it sees; corners of openings by
        // their shortest way.
        let mut valleys: Vec<(Point, Point)> = Vec::new();
        let mut reach: HashMap<(i64, i64), (usize, f64)> = HashMap::new();
        let key = |p: Point| ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64);
        for top in &tops {
            let best = top.distance(self.drains[nearest(*top)]);
            let mut seen = false;
            for d in &self.drains {
                if (top.distance(*d) - best).abs() < 1e-6 && clear(*d, *top) {
                    valleys.push((*d, *top));
                    seen = true;
                }
            }
            // Ridge ends inside the slab need no valley of their own.
            if !seen && on_rim(*top) {
                // Reached only round a corner: through an opening's corner?
                let via = (n_d..nodes.len())
                    .filter(|v| dist[*v].is_finite() && clear(nodes[*v], *top))
                    .min_by(|a, b| {
                        (dist[*a] + nodes[*a].distance(*top))
                            .total_cmp(&(dist[*b] + nodes[*b].distance(*top)))
                    });
                match via {
                    Some(v) => valleys.push((nodes[v], *top)),
                    None => problems.push(format!(
                        "O canto {} não enxerga nenhum ralo (a água teria de contornar a borda): acrescente um ralo nessa parte ou uma cumeeira.",
                        at(*top)
                    )),
                }
            }
        }
        for v in n_d..nodes.len() {
            if !dist[v].is_finite() {
                problems.push(format!(
                    "O canto da abertura em {} não alcança nenhum ralo.",
                    at(nodes[v])
                ));
                continue;
            }
            let segment = (nodes[parent[v]], nodes[v]);
            let crossing = valleys
                .iter()
                .any(|(a, b)| crosses(segment.0, segment.1, *a, *b));
            if !crossing {
                valleys.push(segment);
            }
            reach.insert(key(nodes[v]), (owner[v], dist[v]));
        }
        for (k, d) in self.drains.iter().enumerate() {
            reach.insert(key(*d), (k, 0.0));
        }

        // Saddles on the openings' edges: where the ways round both corners
        // meet, the edge is highest, so no edge lies level.
        let mut openings = self.openings.clone();
        for ring in &mut openings {
            let mut out = Vec::new();
            for i in 0..ring.len() {
                let (c1, c2) = (ring[i], ring[(i + 1) % ring.len()]);
                out.push(c1);
                let (Some(&(o1, g1)), Some(&(_, g2))) = (reach.get(&key(c1)), reach.get(&key(c2)))
                else {
                    continue;
                };
                let length = c1.distance(c2);
                let s = (length + g2 - g1) * 0.5;
                if s > 0.05 && s < length - 0.05 {
                    let p = c1.lerp(c2, s / length);
                    reach.insert(key(p), (o1, g1 + s));
                    out.push(p);
                }
            }
            *ring = out;
        }

        // The mesh.
        let mut forced: Vec<(Point, Point)> = ridges.clone();
        forced.extend(valleys.iter().copied());
        let mut extra: Vec<Point> = self.drains.clone();
        extra.extend(tops.iter().copied());
        let mut mesh = cdt::triangulate(&self.outline, &openings, &extra, &forced)?;

        // Classify the mesh points: top (0), drain, or on a drain's cone.
        let ridge_or_rim = |p: Point| {
            ring_edges(&self.outline).any(|(a, b)| on_segment(p, a, b))
                || ridges.iter().any(|(a, b)| on_segment(p, *a, *b))
        };
        #[derive(Clone, Copy, PartialEq)]
        enum Level {
            Top,
            Cone(usize, f64),
        }
        let level: Vec<Level> = mesh
            .points
            .iter()
            .map(|p| {
                if let Some((owner, g)) = reach.get(&key(*p)) {
                    Level::Cone(*owner, *g)
                } else if ridge_or_rim(*p) {
                    Level::Top
                } else {
                    // A crossing of forced lines: on the cone of the nearest drain.
                    let k = nearest(*p);
                    Level::Cone(k, p.distance(self.drains[k]))
                }
            })
            .collect();

        // Flip flat triangles (three top corners) towards a lower corner.
        let is_top = |level: &[Level], i: usize| level[i] == Level::Top;
        for _ in 0..4 * mesh.triangles.len() {
            let flat = mesh
                .triangles
                .iter()
                .position(|t| t.iter().all(|v| is_top(&level, *v)));
            let Some(ti) = flat else { break };
            let t = mesh.triangles[ti];
            let mut flipped = false;
            for (u, v) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if mesh.is_constrained(u, v) {
                    continue;
                }
                let Some(ni) = mesh.triangles.iter().position(|n| {
                    (n[0] == v && n[1] == u) || (n[1] == v && n[2] == u) || (n[2] == v && n[0] == u)
                }) else {
                    continue;
                };
                let n = mesh.triangles[ni];
                let w = *n.iter().find(|x| **x != u && **x != v).unwrap_or(&u);
                let c = *t.iter().find(|x| **x != u && **x != v).unwrap_or(&u);
                if is_top(&level, w) {
                    continue;
                }
                let (pu, pv, pc, pw) = (
                    mesh.points[u],
                    mesh.points[v],
                    mesh.points[c],
                    mesh.points[w],
                );
                let convex = pc.minus(pw).cross(pu.minus(pw)) * pc.minus(pw).cross(pv.minus(pw))
                    < 0.0
                    && pv.minus(pu).cross(pc.minus(pu)) * pv.minus(pu).cross(pw.minus(pu)) < 0.0;
                if convex {
                    mesh.triangles[ti] = [u, w, c];
                    mesh.triangles[ni] = [w, v, c];
                    flipped = true;
                    break;
                }
            }
            if !flipped {
                break;
            }
        }
        // Keep the mesh triangles counter-clockwise after flips.
        for t in &mut mesh.triangles {
            let (a, b, c) = (mesh.points[t[0]], mesh.points[t[1]], mesh.points[t[2]]);
            if b.minus(a).cross(c.minus(a)) < 0.0 {
                t.swap(1, 2);
            }
        }

        // How deep each drain goes: deep enough for its cone to reach every
        // top corner of its part, and for every plane to fall `f`.
        let mut depth = vec![0.0f64; n_d];
        for l in &level {
            if let Level::Cone(k, g) = l {
                depth[*k] = depth[*k].max(f * g);
            }
        }
        // Every valley falls `f` at least: its top end is as far along it.
        for (a, b) in &valleys {
            for (low, high) in [(a, b), (b, a)] {
                if let (Some(&(k, g)), None) = (reach.get(&key(*low)), reach.get(&key(*high))) {
                    depth[k] = depth[k].max(f * (g + low.distance(*high)));
                }
            }
        }
        for t in &mesh.triangles {
            let k = t.iter().find_map(|v| match level[*v] {
                Level::Cone(k, _) => Some(k),
                Level::Top => None,
            });
            let Some(k) = k else { continue };
            // z_i = -H α_i + β_i: α = 1 on a cone, β = f g.
            let (p0, p1, p2) = (mesh.points[t[0]], mesh.points[t[1]], mesh.points[t[2]]);
            let alpha_beta = |v: usize| match level[v] {
                Level::Cone(_, g) => (-1.0, f * g),
                Level::Top => (0.0, 0.0),
            };
            let (a0, b0) = alpha_beta(t[0]);
            let (a1, b1) = alpha_beta(t[1]);
            let (a2, b2) = alpha_beta(t[2]);
            let (e1, e2) = (p1.minus(p0), p2.minus(p0));
            let det = e1.cross(e2);
            if det.abs() < 1e-12 {
                continue;
            }
            let gradient = |z0: f64, z1: f64, z2: f64| {
                let (dz1, dz2) = (z1 - z0, z2 - z0);
                Point::new(
                    (dz1 * e2.y - dz2 * e1.y) / det,
                    (e1.x * dz2 - e2.x * dz1) / det,
                )
            };
            let g1 = gradient(a0, a1, a2);
            let g0 = gradient(b0, b1, b2);
            let (qa, qb, qc) = (g1.dot(g1), 2.0 * g0.dot(g1), g0.dot(g0) - f * f);
            if qa > 1e-15 {
                let disc = qb * qb - 4.0 * qa * qc;
                if disc >= 0.0 {
                    let root = (-qb + disc.sqrt()) / (2.0 * qa);
                    depth[k] = depth[k].max(root);
                }
            }
        }
        let z_of = |level: &Level| match level {
            Level::Top => 0.0,
            Level::Cone(k, g) => -depth[*k] + f * g,
        };
        let z: Vec<f64> = level.iter().map(z_of).collect();

        let mut planes = Vec::new();
        let mut min_fall = f64::INFINITY;
        let mut catchment = vec![0.0; n_d];
        let mut mortar = 0.0;
        let deepest = depth.iter().copied().fold(0.0, f64::max);
        for t in &mesh.triangles {
            let (p0, p1, p2) = (mesh.points[t[0]], mesh.points[t[1]], mesh.points[t[2]]);
            let (z0, z1, z2) = (z[t[0]], z[t[1]], z[t[2]]);
            let (e1, e2) = (p1.minus(p0), p2.minus(p0));
            let det = e1.cross(e2);
            if det.abs() < 1e-12 {
                continue;
            }
            let (dz1, dz2) = (z1 - z0, z2 - z0);
            let grad = Point::new(
                (dz1 * e2.y - dz2 * e1.y) / det,
                (e1.x * dz2 - e2.x * dz1) / det,
            );
            let fall = grad.length() * 100.0;
            let plane = FallPlane {
                corners: [(p0, z0), (p1, z1), (p2, z2)],
                fall_percent: fall,
                downhill: grad.normalized().map_or(Point::ORIGIN, |g| g.scaled(-1.0)),
            };
            let area = plane.area();
            if fall < self.fall_percent * 0.999 {
                problems.push(format!(
                    "O plano perto de {} cai só {:.2} %: acrescente um ralo ou uma cumeeira ali.",
                    at(plane.centroid()),
                    fall
                ));
            }
            min_fall = min_fall.min(fall);
            let owner = t.iter().find_map(|v| match level[*v] {
                Level::Cone(k, _) => Some(k),
                Level::Top => None,
            });
            if let Some(k) = owner {
                catchment[k] += area;
            }
            mortar += area * (self.min_screed_m + deepest + (z0 + z1 + z2) / 3.0);
            planes.push(plane);
        }
        // Ponds: a corner with nothing lower around it that is not a drain.
        let mut lower = vec![false; mesh.points.len()];
        for (a, b) in mesh.edges() {
            if z[a] < z[b] - 1e-9 {
                lower[b] = true;
            }
            if z[b] < z[a] - 1e-9 {
                lower[a] = true;
            }
        }
        for (i, p) in mesh.points.iter().enumerate() {
            let is_drain = self.drains.iter().any(|d| d.distance(*p) < 1e-3);
            if !is_drain && !lower[i] && level[i] != Level::Top {
                problems.push(format!("Empoçamento no ponto {}.", at(*p)));
            }
        }
        problems.dedup();
        Ok(FallsPlan {
            drains: self
                .drains
                .iter()
                .copied()
                .zip(depth.iter().copied())
                .collect(),
            planes,
            ridges,
            valleys,
            area_m2: mesh.area(),
            min_fall_percent: if min_fall.is_finite() { min_fall } else { 0.0 },
            max_screed_m: self.min_screed_m + deepest,
            mortar_m3: mortar,
            catchment_m2: catchment,
            problems,
        })
    }
}

impl SlabFalls {
    /// This slab with the shafts through it (T-25) as openings.
    pub fn with_shafts(&self, project: &super::model::Project) -> SlabFalls {
        let mut out = self.clone();
        for hole in project.shaft_holes_inside(&self.outline) {
            if !out
                .openings
                .iter()
                .any(|o| super::shafts::overlap_area(o, &hole) > 1e-6)
            {
                out.openings.push(hole);
            }
        }
        out
    }
}

impl super::model::Project {
    /// Adds a slab with falls, returning its id.
    pub fn add_slab_falls(&mut self, mut falls: SlabFalls) -> Result<u64, String> {
        falls.solve()?;
        falls.id = self.id();
        let id = falls.id;
        self.slab_falls.push(falls);
        Ok(id)
    }

    /// Changes slab falls `id` through `edit`, kept only if it still solves.
    pub fn edit_slab_falls(
        &mut self,
        id: u64,
        edit: impl FnOnce(&mut SlabFalls),
    ) -> Result<(), String> {
        let slot = self
            .slab_falls
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or("Laje com caimentos não encontrada.")?;
        let mut changed = slot.clone();
        edit(&mut changed);
        changed.id = id;
        changed.solve()?;
        *slot = changed;
        Ok(())
    }

    /// Ridges, valleys, drains and fall arrows of every slab with falls.
    pub fn falls_marks(&self) -> Vec<super::roof::PlanMark> {
        use super::roof::{MarkStyle, PlanMark, arrow_marks, drain_marks};
        let mut out = Vec::new();
        for falls in &self.slab_falls {
            let Ok(plan) = falls.with_shafts(self).solve() else {
                continue;
            };
            for (a, b) in &plan.ridges {
                out.push(PlanMark {
                    a: *a,
                    b: *b,
                    style: MarkStyle::Ridge,
                });
            }
            for (a, b) in &plan.valleys {
                out.push(PlanMark {
                    a: *a,
                    b: *b,
                    style: MarkStyle::Valley,
                });
            }
            for (drain, _) in &plan.drains {
                out.extend(drain_marks(*drain, 0.15));
            }
            for plane in plan.planes.iter().filter(|p| p.area() > 0.4) {
                out.extend(arrow_marks(plane.centroid(), plane.downhill, 0.4));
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

    #[test]
    fn one_drain_in_the_middle_makes_an_inverted_hip() {
        let falls = SlabFalls::new(rect(4.0, 4.0), vec![Point::new(2.0, 2.0)]);
        let plan = falls.solve().unwrap();
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        assert_eq!(plan.planes.len(), 4);
        assert!(plan.min_fall_percent >= 0.999, "{}", plan.min_fall_percent);
        // Deep enough for the far corners: 1 % of 2.83 m.
        assert!(
            (plan.drains[0].1 - 0.02 * 2f64.sqrt()).abs() < 1e-6,
            "{}",
            plan.drains[0].1
        );
        assert!((plan.area_m2 - 16.0).abs() < 1e-6);
        assert!(plan.mortar_m3 > 16.0 * 0.02);
    }

    #[test]
    fn two_drains_split_by_a_ridge() {
        let mut falls = SlabFalls::new(
            rect(8.0, 3.0),
            vec![Point::new(2.0, 1.5), Point::new(6.0, 1.5)],
        );
        falls.fall_percent = 1.5;
        let plan = falls.solve().unwrap();
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        assert_eq!(plan.ridges.len(), 1);
        assert!((plan.ridges[0].0.x - 4.0).abs() < 1e-9);
        assert!(plan.min_fall_percent >= 1.5 * 0.999);
        assert!(
            (plan.catchment_m2[0] - 12.0).abs() < 1e-6,
            "{:?}",
            plan.catchment_m2
        );
    }

    #[test]
    fn a_shaft_is_walked_around_and_every_plane_falls() {
        let mut falls = SlabFalls::new(rect(6.0, 6.0), vec![Point::new(1.0, 3.0)]);
        falls.openings = vec![vec![
            Point::new(2.5, 2.0),
            Point::new(3.5, 2.0),
            Point::new(3.5, 4.0),
            Point::new(2.5, 4.0),
        ]];
        let plan = falls.solve().unwrap();
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        assert!(plan.min_fall_percent >= 0.999, "{}", plan.min_fall_percent);
        assert!((plan.area_m2 - 34.0).abs() < 1e-6, "{}", plan.area_m2);
    }

    #[test]
    fn a_hidden_corner_is_reported_not_hidden() {
        // L-shaped terrace with the drain at the end of one wing.
        let l = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(10.0, 2.0),
            Point::new(2.0, 2.0),
            Point::new(2.0, 10.0),
            Point::new(0.0, 10.0),
        ];
        let falls = SlabFalls::new(l, vec![Point::new(9.0, 1.0)]);
        let plan = falls.solve().unwrap();
        assert!(!plan.problems.is_empty());
        assert!(
            SlabFalls::new(rect(2.0, 2.0), vec![Point::new(5.0, 5.0)])
                .solve()
                .is_err()
        );
    }
}
