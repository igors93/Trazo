//! Section Box (`BX`) hatched cross-section cap geometry generator (T-34).
//!
//! When a 6-face [`SectionBox3D`] cuts through solid architectural/structural
//! volumes (walls, slabs, beams, columns), this module generates:
//! 1. Solid tinted cut-cap quads on each active clipping plane
//! 2. 45° NBR 6492 diagonal hatch lines across every cut cap
//! 3. Wireframe box outline for the Section Box handles

use super::{Aabb3, LineVertex3D, Scene3D, SectionBox3D, Vec3, Vertex3D};

/// Generated Section Box cut caps + diagonal hatch lines + box wireframe.
#[derive(Clone, Debug, Default)]
pub struct SectionBoxCaps {
    pub cap_verts: Vec<Vertex3D>,
    pub cap_indices: Vec<u32>,
    pub hatch_and_box_lines: Vec<LineVertex3D>,
    pub cut_faces_count: usize,
}

/// Builds hatched cross-section caps for every solid volume straddling any of
/// the 6 faces of `section_box`.
pub fn build_section_box_caps(scene: &Scene3D, sb: SectionBox3D) -> SectionBoxCaps {
    let mut out = SectionBoxCaps::default();
    if !sb.enabled {
        return out;
    }

    // 1. Draw the 12 wireframe edges of the Section Box itself (Trazo blue).
    let box_col = [0.13, 0.42, 0.84, 0.90];
    let c = [
        Vec3::new(sb.min.x, sb.min.y, sb.min.z),
        Vec3::new(sb.max.x, sb.min.y, sb.min.z),
        Vec3::new(sb.max.x, sb.max.y, sb.min.z),
        Vec3::new(sb.min.x, sb.max.y, sb.min.z),
        Vec3::new(sb.min.x, sb.min.y, sb.max.z),
        Vec3::new(sb.max.x, sb.min.y, sb.max.z),
        Vec3::new(sb.max.x, sb.max.y, sb.max.z),
        Vec3::new(sb.min.x, sb.max.y, sb.max.z),
    ];
    for (i, j) in [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ] {
        out.hatch_and_box_lines.push(LineVertex3D {
            pos: c[i].to_array(),
            color: box_col,
        });
        out.hatch_and_box_lines.push(LineVertex3D {
            pos: c[j].to_array(),
            color: box_col,
        });
    }

    // 2. Collect every solid element's bounding box clipped against the 6 Section Box faces.
    let mut solid_boxes: Vec<Aabb3> =
        Vec::with_capacity(scene.fragments.len() + scene.instance_meta.len());
    for frag in scene.fragments.values() {
        if !frag.opaque_indices.is_empty() && frag.bounds.is_valid() {
            solid_boxes.push(frag.bounds);
        }
    }
    for meta in &scene.instance_meta {
        if meta.bounds.is_valid() {
            solid_boxes.push(meta.bounds);
        }
    }

    let cap_fill = [0.85, 0.89, 0.95, 1.0];
    let hatch_col = [0.16, 0.24, 0.34, 0.92];
    let hatch_step = 0.22f32;
    let mut plane_id = 7_500_000u32;

    for aabb in solid_boxes {
        // Skip very thin ground planes (> 20 m wide flat terrain) from full-box caps.
        let size = aabb.size();
        if size.z < 0.04 && (size.x > 12.0 || size.y > 12.0) {
            continue;
        }
        // Clip X-min and X-max planes.
        for &(x_plane, nx) in &[(sb.min.x, -1.0f32), (sb.max.x, 1.0f32)] {
            if aabb.min.x < x_plane - 0.01 && aabb.max.x > x_plane + 0.01 {
                let y0 = aabb.min.y.max(sb.min.y);
                let y1 = aabb.max.y.min(sb.max.y);
                let z0 = aabb.min.z.max(sb.min.z);
                let z1 = aabb.max.z.min(sb.max.z);
                if y1 - y0 > 0.02 && z1 - z0 > 0.02 {
                    plane_id += 1;
                    push_cap_quad(
                        &mut out,
                        Vec3::new(x_plane, y0, z0),
                        Vec3::new(x_plane, y1, z0),
                        Vec3::new(x_plane, y1, z1),
                        Vec3::new(x_plane, y0, z1),
                        Vec3::new(nx, 0.0, 0.0),
                        cap_fill,
                        hatch_col,
                        hatch_step,
                        plane_id,
                    );
                }
            }
        }
        // Clip Y-min and Y-max planes.
        for &(y_plane, ny) in &[(sb.min.y, -1.0f32), (sb.max.y, 1.0f32)] {
            if aabb.min.y < y_plane - 0.01 && aabb.max.y > y_plane + 0.01 {
                let x0 = aabb.min.x.max(sb.min.x);
                let x1 = aabb.max.x.min(sb.max.x);
                let z0 = aabb.min.z.max(sb.min.z);
                let z1 = aabb.max.z.min(sb.max.z);
                if x1 - x0 > 0.02 && z1 - z0 > 0.02 {
                    plane_id += 1;
                    push_cap_quad(
                        &mut out,
                        Vec3::new(x0, y_plane, z0),
                        Vec3::new(x1, y_plane, z0),
                        Vec3::new(x1, y_plane, z1),
                        Vec3::new(x0, y_plane, z1),
                        Vec3::new(0.0, ny, 0.0),
                        cap_fill,
                        hatch_col,
                        hatch_step,
                        plane_id,
                    );
                }
            }
        }
        // Clip Z-min and Z-max planes (horizontal plan cut in 3D!).
        for &(z_plane, nz) in &[(sb.min.z, -1.0f32), (sb.max.z, 1.0f32)] {
            if aabb.min.z < z_plane - 0.01 && aabb.max.z > z_plane + 0.01 {
                let x0 = aabb.min.x.max(sb.min.x);
                let x1 = aabb.max.x.min(sb.max.x);
                let y0 = aabb.min.y.max(sb.min.y);
                let y1 = aabb.max.y.min(sb.max.y);
                if x1 - x0 > 0.02 && y1 - y0 > 0.02 {
                    plane_id += 1;
                    push_cap_quad(
                        &mut out,
                        Vec3::new(x0, y0, z_plane),
                        Vec3::new(x1, y0, z_plane),
                        Vec3::new(x1, y1, z_plane),
                        Vec3::new(x0, y1, z_plane),
                        Vec3::new(0.0, 0.0, nz),
                        cap_fill,
                        hatch_col,
                        hatch_step,
                        plane_id,
                    );
                }
            }
        }
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn push_cap_quad(
    out: &mut SectionBoxCaps,
    p0: Vec3,
    p1: Vec3,
    p2: Vec3,
    p3: Vec3,
    normal: Vec3,
    fill: [f32; 4],
    hatch: [f32; 4],
    step: f32,
    plane_id: u32,
) {
    let base = out.cap_verts.len() as u32;
    let u_vec = p1.sub(p0);
    let v_vec = p3.sub(p0);
    let u_len = u_vec.length();
    let v_len = v_vec.length();
    if u_len < 1e-3 || v_len < 1e-3 {
        return;
    }

    for (p, uv) in [
        (p0, [0.0, 0.0]),
        (p1, [u_len, 0.0]),
        (p2, [u_len, v_len]),
        (p3, [0.0, v_len]),
    ] {
        out.cap_verts.push(Vertex3D {
            pos: p.to_array(),
            normal: normal.to_array(),
            uv,
            color: fill,
            plane_id,
            material_id: 0,
        });
    }
    out.cap_indices
        .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    out.cut_faces_count += 1;

    // Border outline + 45° diagonal NBR 6492 hatch lines offset slightly along outward normal.
    let eps = normal.scale(0.004);
    let q = [p0.add(eps), p1.add(eps), p2.add(eps), p3.add(eps)];
    for i in 0..4 {
        out.hatch_and_box_lines.push(LineVertex3D {
            pos: q[i].to_array(),
            color: hatch,
        });
        out.hatch_and_box_lines.push(LineVertex3D {
            pos: q[(i + 1) % 4].to_array(),
            color: hatch,
        });
    }

    let u_dir = u_vec.scale(1.0 / u_len);
    let v_dir = v_vec.scale(1.0 / v_len);
    let mut d = step;
    let max_d = (u_len + v_len).min(step * 40.0);
    while d < max_d {
        // Line u + v = d clipped to [0..u_len] x [0..v_len].
        let u_start = (d - v_len).max(0.0);
        let u_end = d.min(u_len);
        if u_end - u_start > 0.01 {
            let v_start = d - u_start;
            let v_end = d - u_end;
            let a = q[0].add(u_dir.scale(u_start)).add(v_dir.scale(v_start));
            let b = q[0].add(u_dir.scale(u_end)).add(v_dir.scale(v_end));
            out.hatch_and_box_lines.push(LineVertex3D {
                pos: a.to_array(),
                color: hatch,
            });
            out.hatch_and_box_lines.push(LineVertex3D {
                pos: b.to_array(),
                color: hatch,
            });
        }
        d += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{samples::SampleProject, view3d::DisciplineFilter3D};

    #[test]
    fn section_box_cutting_through_house_generates_hatched_caps() {
        let project = SampleProject::Sobrado.build();
        let scene = Scene3D::build(&project, DisciplineFilter3D::All);
        let mid = scene.bounds.center();
        let sb = SectionBox3D {
            enabled: true,
            min: Vec3::new(
                scene.bounds.min.x - 0.5,
                scene.bounds.min.y - 0.5,
                scene.bounds.min.z - 0.2,
            ),
            max: Vec3::new(mid.x, scene.bounds.max.y + 0.5, mid.z),
            sync_with_plan: false,
        };
        let caps = build_section_box_caps(&scene, sb);
        assert!(caps.cut_faces_count >= 2, "expected cut wall/slab caps");
        assert!(!caps.cap_indices.is_empty());
        assert!(caps.hatch_and_box_lines.len() > 24);
    }
}
