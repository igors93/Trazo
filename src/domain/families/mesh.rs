//! Family solids to triangles (T-27): extrusions on the plan, front and
//! side planes, revolves, blends, sweeps and swept blends, millimetres.

use super::csg::P3;
use crate::domain::geometry::{Point, triangulate_polygon};

/// Plan-oriented triangles of a simple polygon (`(u, v)` points).
fn cap(profile: &[[f64; 2]]) -> Vec<[usize; 3]> {
    let points: Vec<Point> = profile.iter().map(|p| Point::new(p[0], p[1])).collect();
    let tris = triangulate_polygon(&points);
    tris.iter()
        .filter_map(|t| {
            let index = |q: Point| points.iter().position(|p| p.distance(q) < 1e-9);
            let tri = [index(t[0])?, index(t[1])?, index(t[2])?];
            let turn = t[1].minus(t[0]).cross(t[2].minus(t[0]));
            Some(if turn < 0.0 {
                [tri[0], tri[2], tri[1]]
            } else {
                tri
            })
        })
        .collect()
}

/// The profile counter-clockwise.
fn ccw(profile: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let n = profile.len();
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (profile[i], profile[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    let mut out = profile.to_vec();
    if area < 0.0 {
        out.reverse();
    }
    out
}

/// Signed volume of a closed mesh.
fn volume(tris: &[[P3; 3]]) -> f64 {
    super::csg::volume(tris)
}

/// Flips the triangles of a closed mesh so its normals point out.
fn outward(mut tris: Vec<[P3; 3]>) -> Vec<[P3; 3]> {
    if volume(&tris) < 0.0 {
        for t in &mut tris {
            t.swap(1, 2);
        }
    }
    tris
}

/// The 2D profiles that cap a loft at its first and last ring.
pub type Caps<'a> = Option<(&'a [[f64; 2]], &'a [[f64; 2]])>;

/// A closed tube through `rings` (same vertex count), capped at both ends.
pub fn loft(rings: &[Vec<P3>], cap_profile: Caps<'_>) -> Vec<[P3; 3]> {
    let mut tris = Vec::new();
    if rings.len() < 2 {
        return tris;
    }
    let n = rings[0].len();
    for pair in rings.windows(2) {
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b, c, d) = (pair[0][i], pair[0][j], pair[1][j], pair[1][i]);
            tris.push([a, b, c]);
            tris.push([a, c, d]);
        }
    }
    let (first_cap, last_cap) = match cap_profile {
        Some((a, b)) => (cap(a), cap(b)),
        None => (Vec::new(), Vec::new()),
    };
    let first = &rings[0];
    let last = &rings[rings.len() - 1];
    for t in first_cap {
        tris.push([first[t[0]], first[t[2]], first[t[1]]]);
    }
    for t in last_cap {
        tris.push([last[t[0]], last[t[1]], last[t[2]]]);
    }
    outward(tris)
}

/// Which plane a profile is drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// `(x, y)`, extruded along z.
    Plan,
    /// `(x, z)`, extruded along y.
    Front,
    /// `(y, z)`, extruded along x.
    Side,
}

fn place(frame: Frame, u: f64, v: f64, w: f64) -> P3 {
    match frame {
        Frame::Plan => [u, v, w],
        Frame::Front => [u, w, v],
        Frame::Side => [w, u, v],
    }
}

/// An extrusion of `profile` on `frame` from `start` to `end`.
pub fn extrusion(frame: Frame, profile: &[[f64; 2]], start: f64, end: f64) -> Vec<[P3; 3]> {
    if profile.len() < 3 || (end - start).abs() < 1e-9 {
        return Vec::new();
    }
    let profile = ccw(profile);
    let ring = |w: f64| {
        profile
            .iter()
            .map(|p| place(frame, p[0], p[1], w))
            .collect::<Vec<_>>()
    };
    loft(&[ring(start), ring(end)], Some((&profile, &profile)))
}

/// `profile` of `(radius, z)` turned `angle_deg` around the vertical axis
/// through `centre`.
pub fn revolve(profile: &[[f64; 2]], centre: [f64; 2], angle_deg: f64) -> Vec<[P3; 3]> {
    if profile.len() < 3 {
        return Vec::new();
    }
    let profile = &ccw(profile)[..];
    let angle = angle_deg.abs().clamp(1.0, 360.0);
    let full = (angle - 360.0).abs() < 1e-9;
    let steps = ((angle / 15.0).ceil() as usize).max(3);
    let mut rings: Vec<Vec<P3>> = (0..=steps)
        .map(|k| {
            let a = (angle * k as f64 / steps as f64).to_radians();
            profile
                .iter()
                .map(|p| [centre[0] + p[0] * a.cos(), centre[1] + p[0] * a.sin(), p[1]])
                .collect()
        })
        .collect();
    if full {
        rings.pop();
        rings.push(rings[0].clone());
        let mut tris = loft(&rings, None);
        tris = outward(tris);
        return tris;
    }
    loft(&rings, Some((profile, profile)))
}

/// `points` resampled to `n` points evenly along their perimeter.
pub fn resample(points: &[[f64; 2]], n: usize) -> Vec<[f64; 2]> {
    if points.len() == n || points.len() < 2 {
        return points.to_vec();
    }
    let m = points.len();
    let mut cum = vec![0.0];
    for i in 0..m {
        let (a, b) = (points[i], points[(i + 1) % m]);
        cum.push(cum[i] + ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt());
    }
    let total = cum[m].max(1e-12);
    (0..n)
        .map(|k| {
            let s = total * k as f64 / n as f64;
            let i = (0..m).find(|i| s <= cum[i + 1]).unwrap_or(m - 1);
            let t = (s - cum[i]) / (cum[i + 1] - cum[i]).max(1e-12);
            let (a, b) = (points[i], points[(i + 1) % m]);
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        })
        .collect()
}

/// A blend from the `bottom` plan profile at `start` to `top` at `end`.
pub fn blend(bottom: &[[f64; 2]], top: &[[f64; 2]], start: f64, end: f64) -> Vec<[P3; 3]> {
    if bottom.len() < 3 || top.len() < 3 {
        return Vec::new();
    }
    let n = bottom.len().max(top.len());
    let (b, t) = (resample(&ccw(bottom), n), resample(&ccw(top), n));
    let ring = |p: &[[f64; 2]], z: f64| p.iter().map(|q| [q[0], q[1], z]).collect::<Vec<_>>();
    loft(&[ring(&b, start), ring(&t, end)], Some((&b, &t)))
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm(a: P3) -> Option<P3> {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    (l > 1e-12).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// A sweep along `path` with the profile going from `start` to `end`
/// (`(u, v)`: u across, v up of the path).
pub fn sweep(path: &[P3], start: &[[f64; 2]], end: &[[f64; 2]]) -> Vec<[P3; 3]> {
    if path.len() < 2 || start.len() < 3 || end.len() < 3 {
        return Vec::new();
    }
    let n = start.len().max(end.len());
    let (s, e) = (resample(&ccw(start), n), resample(&ccw(end), n));
    let count = path.len();
    let rings: Vec<Vec<P3>> = (0..count)
        .map(|i| {
            let before = if i > 0 {
                norm(sub(path[i], path[i - 1]))
            } else {
                None
            };
            let after = if i + 1 < count {
                norm(sub(path[i + 1], path[i]))
            } else {
                None
            };
            let t = match (before, after) {
                (Some(a), Some(b)) => norm([a[0] + b[0], a[1] + b[1], a[2] + b[2]]).unwrap_or(a),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => [1.0, 0.0, 0.0],
            };
            let u = norm(cross([0.0, 0.0, 1.0], t)).unwrap_or([1.0, 0.0, 0.0]);
            let v = cross(t, u);
            let f = i as f64 / (count - 1) as f64;
            (0..n)
                .map(|k| {
                    let pu = s[k][0] + (e[k][0] - s[k][0]) * f;
                    let pv = s[k][1] + (e[k][1] - s[k][1]) * f;
                    [
                        path[i][0] + u[0] * pu + v[0] * pv,
                        path[i][1] + u[1] * pu + v[1] * pv,
                        path[i][2] + u[2] * pu + v[2] * pv,
                    ]
                })
                .collect()
        })
        .collect();
    loft(&rings, Some((&s, &e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f64) -> Vec<[f64; 2]> {
        vec![[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]]
    }

    #[test]
    fn solids_have_the_right_volumes() {
        let cube = extrusion(Frame::Plan, &square(10.0), 0.0, 10.0);
        assert!((volume(&cube) - 1000.0).abs() < 1e-6);
        let front = extrusion(Frame::Front, &square(10.0), 0.0, 5.0);
        assert!((volume(&front) - 500.0).abs() < 1e-6);
        let side = extrusion(Frame::Side, &square(10.0), 0.0, 2.0);
        assert!((volume(&side) - 200.0).abs() < 1e-6);
        // A frustum blend between squares of 10 and 0.0001 approaches a pyramid.
        let pyramid = blend(
            &square(10.0),
            &[[5.0, 5.0], [5.001, 5.0], [5.001, 5.001], [5.0, 5.001]],
            0.0,
            30.0,
        );
        assert!(
            (volume(&pyramid) - 1000.0).abs() < 2.0,
            "{}",
            volume(&pyramid)
        );
        // A ring turned all round: a cylinder of radius 10, height 10.
        let ring = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let cylinder = revolve(&ring, [0.0, 0.0], 360.0);
        let v = volume(&cylinder);
        assert!(v > 3000.0 && v < std::f64::consts::PI * 1000.0, "{v}");
        let bar = sweep(
            &[[0.0, 0.0, 0.0], [100.0, 0.0, 0.0]],
            &[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
            &[[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
        );
        assert!((volume(&bar) - 400.0).abs() < 1e-6, "{}", volume(&bar));
    }
}
