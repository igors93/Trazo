//! Boolean voids on family solids (T-27): solids as BSP trees, built and
//! walked with explicit stacks (no recursion to blow on hostile geometry)
//! and a polygon budget, so a family that would explode into millions of
//! pieces is refused instead of freezing the editor.

/// A point or vector in family space, millimetres.
pub type P3 = [f64; 3];

/// Most polygons one boolean may produce.
pub const POLYGON_BUDGET: usize = 200_000;

const EPS: f64 = 1e-5;

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn lerp(a: P3, b: P3, t: f64) -> P3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Plane {
    normal: P3,
    w: f64,
}

impl Plane {
    fn from_points(a: P3, b: P3, c: P3) -> Option<Plane> {
        let n = cross(sub(b, a), sub(c, a));
        let len = dot(n, n).sqrt();
        if len < 1e-12 {
            return None;
        }
        let normal = [n[0] / len, n[1] / len, n[2] / len];
        Some(Plane {
            normal,
            w: dot(normal, a),
        })
    }

    fn flip(&mut self) {
        self.normal = [-self.normal[0], -self.normal[1], -self.normal[2]];
        self.w = -self.w;
    }
}

/// A convex planar polygon.
#[derive(Clone, Debug, PartialEq)]
pub struct Polygon {
    pub vertices: Vec<P3>,
    plane: Plane,
}

impl Polygon {
    pub fn new(vertices: Vec<P3>) -> Option<Polygon> {
        if vertices.len() < 3 {
            return None;
        }
        let plane = Plane::from_points(vertices[0], vertices[1], vertices[2])?;
        Some(Polygon { vertices, plane })
    }

    fn flip(&mut self) {
        self.vertices.reverse();
        self.plane.flip();
    }
}

const COPLANAR: u8 = 0;
const FRONT: u8 = 1;
const BACK: u8 = 2;
const SPANNING: u8 = 3;

/// Splits `poly` by `plane` into the four lists.
fn split(
    plane: &Plane,
    poly: Polygon,
    coplanar_front: &mut Vec<Polygon>,
    coplanar_back: &mut Vec<Polygon>,
    front: &mut Vec<Polygon>,
    back: &mut Vec<Polygon>,
) {
    let mut kind = 0;
    let types: Vec<u8> = poly
        .vertices
        .iter()
        .map(|v| {
            let t = dot(plane.normal, *v) - plane.w;
            let k = if t < -EPS {
                BACK
            } else if t > EPS {
                FRONT
            } else {
                COPLANAR
            };
            kind |= k;
            k
        })
        .collect();
    match kind {
        COPLANAR => {
            if dot(plane.normal, poly.plane.normal) > 0.0 {
                coplanar_front.push(poly);
            } else {
                coplanar_back.push(poly);
            }
        }
        FRONT => front.push(poly),
        BACK => back.push(poly),
        _ => {
            let (mut f, mut b) = (Vec::new(), Vec::new());
            let n = poly.vertices.len();
            for i in 0..n {
                let j = (i + 1) % n;
                let (ti, tj) = (types[i], types[j]);
                let (vi, vj) = (poly.vertices[i], poly.vertices[j]);
                if ti != BACK {
                    f.push(vi);
                }
                if ti != FRONT {
                    b.push(vi);
                }
                if (ti | tj) == SPANNING {
                    let t = (plane.w - dot(plane.normal, vi)) / dot(plane.normal, sub(vj, vi));
                    let v = lerp(vi, vj, t);
                    f.push(v);
                    b.push(v);
                }
            }
            if f.len() >= 3 {
                front.push(Polygon {
                    vertices: f,
                    plane: poly.plane,
                });
            }
            if b.len() >= 3 {
                back.push(Polygon {
                    vertices: b,
                    plane: poly.plane,
                });
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Node {
    plane: Option<Plane>,
    front: Option<usize>,
    back: Option<usize>,
    polygons: Vec<Polygon>,
}

/// A BSP tree in an arena.
#[derive(Clone, Debug, Default)]
struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    fn new(polygons: Vec<Polygon>) -> Result<Tree, String> {
        let mut tree = Tree {
            nodes: vec![Node::default()],
        };
        tree.build(0, polygons)?;
        Ok(tree)
    }

    fn count(&self) -> usize {
        self.nodes.iter().map(|n| n.polygons.len()).sum()
    }

    fn build(&mut self, root: usize, polygons: Vec<Polygon>) -> Result<(), String> {
        let mut stack = vec![(root, polygons)];
        while let Some((index, polys)) = stack.pop() {
            if polys.is_empty() {
                continue;
            }
            if self.nodes.len() > POLYGON_BUDGET {
                return Err(
                    "Geometria complexa demais para os vazios (limite de polígonos).".to_owned(),
                );
            }
            let plane = *self.nodes[index].plane.get_or_insert(polys[0].plane);
            let (mut cf, mut cb, mut f, mut b) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for p in polys {
                split(&plane, p, &mut cf, &mut cb, &mut f, &mut b);
            }
            self.nodes[index].polygons.extend(cf);
            self.nodes[index].polygons.extend(cb);
            if !f.is_empty() {
                let child = match self.nodes[index].front {
                    Some(c) => c,
                    None => {
                        self.nodes.push(Node::default());
                        let c = self.nodes.len() - 1;
                        self.nodes[index].front = Some(c);
                        c
                    }
                };
                stack.push((child, f));
            }
            if !b.is_empty() {
                let child = match self.nodes[index].back {
                    Some(c) => c,
                    None => {
                        self.nodes.push(Node::default());
                        let c = self.nodes.len() - 1;
                        self.nodes[index].back = Some(c);
                        c
                    }
                };
                stack.push((child, b));
            }
        }
        Ok(())
    }

    fn invert(&mut self) {
        for node in &mut self.nodes {
            for p in &mut node.polygons {
                p.flip();
            }
            if let Some(plane) = &mut node.plane {
                plane.flip();
            }
            std::mem::swap(&mut node.front, &mut node.back);
        }
    }

    /// The parts of `polygons` outside this solid.
    fn clip_polygons(&self, polygons: Vec<Polygon>) -> Vec<Polygon> {
        let mut out = Vec::new();
        let mut stack = vec![(0usize, polygons)];
        while let Some((index, polys)) = stack.pop() {
            let node = &self.nodes[index];
            let Some(plane) = node.plane else {
                out.extend(polys);
                continue;
            };
            let (mut cf, mut cb, mut f, mut b) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for p in polys {
                split(&plane, p, &mut cf, &mut cb, &mut f, &mut b);
            }
            f.extend(cf);
            b.extend(cb);
            match node.front {
                Some(c) => stack.push((c, f)),
                None => out.extend(f),
            }
            if let Some(c) = node.back {
                stack.push((c, b));
            }
        }
        out
    }

    fn clip_to(&mut self, other: &Tree) {
        for i in 0..self.nodes.len() {
            let polys = std::mem::take(&mut self.nodes[i].polygons);
            self.nodes[i].polygons = other.clip_polygons(polys);
        }
    }

    fn all_polygons(&self) -> Vec<Polygon> {
        self.nodes
            .iter()
            .flat_map(|n| n.polygons.iter().cloned())
            .collect()
    }
}

/// `a` minus `b`.
pub fn subtract(a: Vec<Polygon>, b: Vec<Polygon>) -> Result<Vec<Polygon>, String> {
    let mut a = Tree::new(a)?;
    let mut b = Tree::new(b)?;
    a.invert();
    a.clip_to(&b);
    b.clip_to(&a);
    b.invert();
    b.clip_to(&a);
    b.invert();
    let rest = b.all_polygons();
    a.build(0, rest)?;
    a.invert();
    if a.count() > POLYGON_BUDGET {
        return Err("Geometria complexa demais para os vazios (limite de polígonos).".to_owned());
    }
    Ok(a.all_polygons())
}

/// Triangles of convex polygons (fans).
pub fn triangles(polygons: &[Polygon]) -> Vec<[P3; 3]> {
    polygons
        .iter()
        .flat_map(|p| {
            (1..p.vertices.len() - 1)
                .map(move |i| [p.vertices[0], p.vertices[i], p.vertices[i + 1]])
        })
        .collect()
}

/// Polygons of a triangle soup.
pub fn from_triangles(tris: &[[P3; 3]]) -> Vec<Polygon> {
    tris.iter()
        .filter_map(|t| Polygon::new(t.to_vec()))
        .collect()
}

/// Signed volume of a closed triangle mesh, mm³.
pub fn volume(tris: &[[P3; 3]]) -> f64 {
    tris.iter()
        .map(|t| dot(t[0], cross(t[1], t[2])) / 6.0)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn cube(min: P3, max: P3) -> Vec<[P3; 3]> {
        let p = |x: usize, y: usize, z: usize| {
            [
                if x == 0 { min[0] } else { max[0] },
                if y == 0 { min[1] } else { max[1] },
                if z == 0 { min[2] } else { max[2] },
            ]
        };
        let quads = [
            [p(0, 0, 0), p(0, 1, 0), p(1, 1, 0), p(1, 0, 0)],
            [p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)],
            [p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)],
            [p(0, 1, 0), p(0, 1, 1), p(1, 1, 1), p(1, 1, 0)],
            [p(0, 0, 0), p(0, 0, 1), p(0, 1, 1), p(0, 1, 0)],
            [p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)],
        ];
        quads
            .iter()
            .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
            .collect()
    }

    #[test]
    fn a_void_takes_its_volume_out() {
        let a = from_triangles(&cube([0.0; 3], [10.0; 3]));
        let b = from_triangles(&cube([5.0, 5.0, -1.0], [15.0, 15.0, 11.0]));
        let rest = subtract(a, b).unwrap();
        let v = volume(&triangles(&rest));
        assert!((v - 750.0).abs() < 1e-6, "{v}");
        // A void elsewhere leaves the solid whole.
        let a = from_triangles(&cube([0.0; 3], [10.0; 3]));
        let far = from_triangles(&cube([20.0; 3], [30.0; 3]));
        let v = volume(&triangles(&subtract(a, far).unwrap()));
        assert!((v - 1000.0).abs() < 1e-6);
    }
}
