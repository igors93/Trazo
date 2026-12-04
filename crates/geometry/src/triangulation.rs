//! Ear-clipping triangulation for simple polygons.

use super::{Point, polygon_area, segment::segments_cross};

fn triangle_contains_point(a: Point, b: Point, c: Point, p: Point) -> bool {
    let sign = |p1: Point, p2: Point, p3: Point| -> f64 {
        (p1.x - p3.x) * (p2.y - p3.y) - (p2.x - p3.x) * (p1.y - p3.y)
    };
    let d1 = sign(p, a, b);
    let d2 = sign(p, b, c);
    let d3 = sign(p, c, a);
    let has_neg = (d1 < -1e-5) || (d2 < -1e-5) || (d3 < -1e-5);
    let has_pos = (d1 > 1e-5) || (d2 > 1e-5) || (d3 > 1e-5);
    !(has_neg && has_pos)
}

pub fn triangulate_polygon(vertices: &[Point]) -> Vec<[Point; 3]> {
    let n = vertices.len();
    if n < 3 {
        return Vec::new();
    }
    let total_area = polygon_area(vertices);
    if total_area < 1e-4 {
        return Vec::new();
    }

    // Check for self-intersection between non-adjacent edges
    for i in 0..n {
        let p1 = vertices[i];
        let p2 = vertices[(i + 1) % n];
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let p3 = vertices[j];
            let p4 = vertices[(j + 1) % n];
            if segments_cross(p1, p2, p3, p4) {
                return Vec::new();
            }
        }
    }

    if n == 3 {
        return vec![[vertices[0], vertices[1], vertices[2]]];
    }

    // Ear clipping triangulation for simple polygons
    let mut indices: Vec<usize> = (0..n).collect();
    let mut triangles = Vec::with_capacity(n - 2);

    // Determine winding orientation
    let mut signed_area = 0.0;
    for i in 0..n {
        let j = (i + 1) % n;
        signed_area += vertices[i].x * vertices[j].y - vertices[j].x * vertices[i].y;
    }
    let ccw = signed_area >= 0.0;

    let mut iterations = 0;
    let max_iterations = n * n;
    while indices.len() > 3 && iterations < max_iterations {
        iterations += 1;
        let mut ear_found = false;
        let count = indices.len();
        for i in 0..count {
            let prev = indices[(i + count - 1) % count];
            let curr = indices[i];
            let next = indices[(i + 1) % count];
            let a = vertices[prev];
            let b = vertices[curr];
            let c = vertices[next];

            let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
            let convex = if ccw { cross > 1e-5 } else { cross < -1e-5 };
            if !convex {
                continue;
            }

            // Check if any other vertex lies inside the candidate ear
            let mut has_inside = false;
            for &idx in &indices {
                if idx != prev
                    && idx != curr
                    && idx != next
                    && triangle_contains_point(a, b, c, vertices[idx])
                {
                    has_inside = true;
                    break;
                }
            }
            if !has_inside {
                triangles.push([a, b, c]);
                indices.remove(i);
                ear_found = true;
                break;
            }
        }
        if !ear_found {
            return Vec::new();
        }
    }

    if indices.len() == 3 {
        triangles.push([
            vertices[indices[0]],
            vertices[indices[1]],
            vertices[indices[2]],
        ]);
    }

    if triangles.len() != n - 2 {
        return Vec::new();
    }

    let tri_sum: f64 = triangles
        .iter()
        .map(|t| {
            ((t[1].x - t[0].x) * (t[2].y - t[0].y) - (t[1].y - t[0].y) * (t[2].x - t[0].x)).abs()
                / 2.0
        })
        .sum();
    if (tri_sum - total_area).abs() > 0.05 {
        return Vec::new();
    }

    triangles
}
