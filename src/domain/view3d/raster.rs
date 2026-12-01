//! Headless CPU software reference rasterizer for Trazo 3D scenes (T-33, T-34).
//!
//! Used for headless PNG/PDF/memorial renders, CLI/MCP exports, automated tests,
//! and graceful fallback when a GPU adapter is unavailable or VRAM-constrained.
//! Mirrors the 5-pass `wgpu` pipeline:
//! 1. Opaque geometry + instanced boxes (with frustum culling, Section Box
//!    clipping, and progressive stand-in AABB fallback when over frame budget)
//! 2. Translucent geometry (depth-tested alpha blend)
//! 3. Post-process edge detection via `plane_id`, depth silhouettes & SSAO
//! 4. Level lines & wireframe overlay
//! 5. Work-plane 3D grid

use std::time::Instant;

use super::{
    Aabb3, Camera3D, LineVertex3D, Mat4, Scene3D, SectionBox3D, Vec3, VisualStyle3D, WorkPlane3D,
};
use crate::domain::element::Element;

/// Configuration for one CPU software rasterization frame.
#[derive(Clone, Copy, Debug)]
pub struct RasterOptions {
    pub width: u32,
    pub height: u32,
    pub style: VisualStyle3D,
    pub silhouettes: bool,
    pub ambient_shadows: bool,
    pub section_box: SectionBox3D,
    pub work_plane: WorkPlane3D,
    pub selected: Option<Element>,
    /// Optional frame budget in ms; once exceeded, remaining distant fragments
    /// degrade to fast stand-in AABB boxes so orbiting stays responsive.
    pub budget_ms: Option<f64>,
}

impl Default for RasterOptions {
    fn default() -> Self {
        Self {
            width: 640,
            height: 420,
            style: VisualStyle3D::Shaded,
            silhouettes: true,
            ambient_shadows: true,
            section_box: SectionBox3D::default(),
            work_plane: WorkPlane3D::default(),
            selected: None,
            budget_ms: None,
        }
    }
}

/// RGBA8 image rendered by the CPU reference rasterizer.
#[derive(Clone, Debug)]
pub struct RasterBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub triangles_drawn: usize,
    pub standins_drawn: usize,
    pub frustum_culled: usize,
    pub render_ms: f64,
}

impl RasterBuffer {
    /// Encodes the RGBA framebuffer to PNG bytes (for sheets, memorial & MCP).
    pub fn to_png_bytes(&self) -> Result<Vec<u8>, String> {
        let img = image::RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
            .ok_or("Dimensões inválidas para imagem 3D PNG.")?;
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Png)
            .map_err(|e| format!("Falha ao codificar PNG 3D: {e}"))?;
        Ok(cursor.into_inner())
    }
}

/// Unit cube vertices & indices shared with GPU instancing.
pub const UNIT_CUBE_VERTS: [([f32; 3], [f32; 3], u32); 24] = [
    // +Z top
    ([-0.5, -0.5, 0.5], [0.0, 0.0, 1.0], 0),
    ([0.5, -0.5, 0.5], [0.0, 0.0, 1.0], 0),
    ([0.5, 0.5, 0.5], [0.0, 0.0, 1.0], 0),
    ([-0.5, 0.5, 0.5], [0.0, 0.0, 1.0], 0),
    // -Z bottom
    ([-0.5, 0.5, -0.5], [0.0, 0.0, -1.0], 1),
    ([0.5, 0.5, -0.5], [0.0, 0.0, -1.0], 1),
    ([0.5, -0.5, -0.5], [0.0, 0.0, -1.0], 1),
    ([-0.5, -0.5, -0.5], [0.0, 0.0, -1.0], 1),
    // +X
    ([0.5, -0.5, -0.5], [1.0, 0.0, 0.0], 2),
    ([0.5, 0.5, -0.5], [1.0, 0.0, 0.0], 2),
    ([0.5, 0.5, 0.5], [1.0, 0.0, 0.0], 2),
    ([0.5, -0.5, 0.5], [1.0, 0.0, 0.0], 2),
    // -X
    ([-0.5, 0.5, -0.5], [-1.0, 0.0, 0.0], 3),
    ([-0.5, -0.5, -0.5], [-1.0, 0.0, 0.0], 3),
    ([-0.5, -0.5, 0.5], [-1.0, 0.0, 0.0], 3),
    ([-0.5, 0.5, 0.5], [-1.0, 0.0, 0.0], 3),
    // +Y
    ([0.5, 0.5, -0.5], [0.0, 1.0, 0.0], 4),
    ([-0.5, 0.5, -0.5], [0.0, 1.0, 0.0], 4),
    ([-0.5, 0.5, 0.5], [0.0, 1.0, 0.0], 4),
    ([0.5, 0.5, 0.5], [0.0, 1.0, 0.0], 4),
    // -Y
    ([-0.5, -0.5, -0.5], [0.0, -1.0, 0.0], 5),
    ([0.5, -0.5, -0.5], [0.0, -1.0, 0.0], 5),
    ([0.5, -0.5, 0.5], [0.0, -1.0, 0.0], 5),
    ([-0.5, -0.5, 0.5], [0.0, -1.0, 0.0], 5),
];

pub const UNIT_CUBE_INDICES: [u32; 36] = [
    0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 8, 9, 10, 8, 10, 11, 12, 13, 14, 12, 14, 15, 16, 17, 18,
    16, 18, 19, 20, 21, 22, 20, 22, 23,
];

/// Renders `scene` from `camera` on the CPU in 5 passes.
pub fn rasterize(scene: &Scene3D, camera: &Camera3D, opts: RasterOptions) -> RasterBuffer {
    let t0 = Instant::now();
    let w = opts.width.clamp(32, 2048) as usize;
    let h = opts.height.clamp(32, 2048) as usize;
    let wf = w as f32;
    let hf = h as f32;
    let vp = camera.view_proj(wf / hf);
    let frustum = camera.frustum(wf / hf);

    // Subtle sky-to-paper vertical gradient background.
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        let t = y as f32 / hf;
        let r = (232.0 + 20.0 * t) as u8;
        let g = (240.0 + 13.0 * t) as u8;
        let b = (249.0 + 6.0 * t) as u8;
        for x in 0..w {
            let idx = (y * w + x) * 4;
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }

    let mut depth = vec![f32::INFINITY; w * h];
    let mut plane_buf = vec![0u32; w * h];
    let mut triangles_drawn = 0usize;
    let mut standins_drawn = 0usize;
    let mut frustum_culled = 0usize;

    let sun = Vec3::new(0.45, -0.55, 0.70).normalized();
    let wireframe_only = opts.style == VisualStyle3D::Wireframe;

    // Pass 1: Opaque fragments + GPU-equivalent instanced boxes.
    for frag in scene.fragments.values() {
        if !frustum.intersects_aabb(frag.bounds) {
            frustum_culled += 1;
            continue;
        }
        let is_selected = opts.selected.is_some() && frag.element == opts.selected;
        let over_budget = opts
            .budget_ms
            .is_some_and(|b| t0.elapsed().as_secs_f64() * 1000.0 > b);
        if over_budget {
            draw_aabb_standin(
                frag.bounds,
                vp,
                w,
                h,
                &mut rgba,
                &mut depth,
                &mut plane_buf,
                [0.75, 0.80, 0.86, 1.0],
            );
            standins_drawn += 1;
            continue;
        }
        for tri in frag.opaque_indices.as_chunks::<3>().0 {
            let v0 = frag.opaque_verts[tri[0] as usize];
            let v1 = frag.opaque_verts[tri[1] as usize];
            let v2 = frag.opaque_verts[tri[2] as usize];
            let p0 = Vec3::new(v0.pos[0], v0.pos[1], v0.pos[2]);
            let p1 = Vec3::new(v1.pos[0], v1.pos[1], v1.pos[2]);
            let p2 = Vec3::new(v2.pos[0], v2.pos[1], v2.pos[2]);
            let centroid = p0.add(p1).add(p2).scale(1.0 / 3.0);
            if !opts.section_box.contains_point(centroid) {
                continue;
            }
            if wireframe_only {
                let col = if is_selected {
                    [33, 107, 214, 255]
                } else {
                    [45, 60, 78, 255]
                };
                draw_line_3d(p0, p1, col, vp, w, h, &mut rgba, &depth);
                draw_line_3d(p1, p2, col, vp, w, h, &mut rgba, &depth);
                draw_line_3d(p2, p0, col, vp, w, h, &mut rgba, &depth);
                triangles_drawn += 1;
                continue;
            }
            let n = Vec3::new(v0.normal[0], v0.normal[1], v0.normal[2]).normalized();
            let base = if is_selected {
                [0.16, 0.48, 0.90, 1.0]
            } else {
                let u_mid = (v0.uv[0] + v1.uv[0] + v2.uv[0]) / 3.0;
                let v_mid = (v0.uv[1] + v1.uv[1] + v2.uv[1]) / 3.0;
                let tex_kind = match v0.material_id {
                    1 => super::textures::TextureKind::Brick,
                    2 => super::textures::TextureKind::Wood,
                    3 => super::textures::TextureKind::FloorTile,
                    4 => super::textures::TextureKind::CeramicTile,
                    5 => super::textures::TextureKind::Concrete,
                    _ => super::textures::TextureKind::Flat,
                };
                super::textures::sample_procedural_texture(tex_kind, u_mid, v_mid, v0.color, 0.50)
            };
            let lit = shade_color(base, n, sun, opts.style);
            raster_triangle(
                p0,
                p1,
                p2,
                lit,
                v0.plane_id,
                vp,
                w,
                h,
                &mut rgba,
                &mut depth,
                &mut plane_buf,
                false,
            );
            triangles_drawn += 1;
        }
    }

    // Instanced unit boxes.
    for (inst, meta) in scene.instances.iter().zip(&scene.instance_meta) {
        if !frustum.intersects_aabb(meta.bounds) {
            frustum_culled += 1;
            continue;
        }
        if !opts.section_box.contains_point(meta.center) {
            continue;
        }
        let is_selected = opts.selected.is_some() && meta.element == opts.selected;
        let model = Mat4 {
            cols: [inst.col0, inst.col1, inst.col2, inst.col3],
        };
        let base_col = if is_selected {
            [0.16, 0.48, 0.90, 1.0]
        } else {
            inst.color
        };
        for tri in UNIT_CUBE_INDICES.as_chunks::<3>().0 {
            let (a, na, pid) = UNIT_CUBE_VERTS[tri[0] as usize];
            let (b, _, _) = UNIT_CUBE_VERTS[tri[1] as usize];
            let (c, _, _) = UNIT_CUBE_VERTS[tri[2] as usize];
            let p0 = model.transform_point(Vec3::new(a[0], a[1], a[2]));
            let p1 = model.transform_point(Vec3::new(b[0], b[1], b[2]));
            let p2 = model.transform_point(Vec3::new(c[0], c[1], c[2]));
            if wireframe_only {
                let col = [45, 60, 78, 255];
                draw_line_3d(p0, p1, col, vp, w, h, &mut rgba, &depth);
                draw_line_3d(p1, p2, col, vp, w, h, &mut rgba, &depth);
                continue;
            }
            let n = Vec3::new(na[0], na[1], na[2]);
            let lit = shade_color(base_col, n, sun, opts.style);
            raster_triangle(
                p0,
                p1,
                p2,
                lit,
                inst.plane_id_offset + pid,
                vp,
                w,
                h,
                &mut rgba,
                &mut depth,
                &mut plane_buf,
                false,
            );
            triangles_drawn += 1;
        }
    }

    // Section Box hatched caps (T-34).
    let section_caps = super::caps::build_section_box_caps(scene, opts.section_box);
    if !wireframe_only && !section_caps.cap_indices.is_empty() {
        for tri in section_caps.cap_indices.as_chunks::<3>().0 {
            let v0 = section_caps.cap_verts[tri[0] as usize];
            let v1 = section_caps.cap_verts[tri[1] as usize];
            let v2 = section_caps.cap_verts[tri[2] as usize];
            let n = Vec3::new(v0.normal[0], v0.normal[1], v0.normal[2]).normalized();
            let lit = shade_color(v0.color, n, sun, opts.style);
            raster_triangle(
                Vec3::new(v0.pos[0], v0.pos[1], v0.pos[2]),
                Vec3::new(v1.pos[0], v1.pos[1], v1.pos[2]),
                Vec3::new(v2.pos[0], v2.pos[1], v2.pos[2]),
                lit,
                v0.plane_id,
                vp,
                w,
                h,
                &mut rgba,
                &mut depth,
                &mut plane_buf,
                false,
            );
            triangles_drawn += 1;
        }
    }

    // Pass 2: Translucent geometry (glass, curtain panels, conceptual masses).
    if !wireframe_only {
        for frag in scene.fragments.values() {
            if frag.translucent_indices.is_empty() || !frustum.intersects_aabb(frag.bounds) {
                continue;
            }
            for tri in frag.translucent_indices.as_chunks::<3>().0 {
                let v0 = frag.translucent_verts[tri[0] as usize];
                let v1 = frag.translucent_verts[tri[1] as usize];
                let v2 = frag.translucent_verts[tri[2] as usize];
                let p0 = Vec3::new(v0.pos[0], v0.pos[1], v0.pos[2]);
                let p1 = Vec3::new(v1.pos[0], v1.pos[1], v1.pos[2]);
                let p2 = Vec3::new(v2.pos[0], v2.pos[1], v2.pos[2]);
                let centroid = p0.add(p1).add(p2).scale(1.0 / 3.0);
                if !opts.section_box.contains_point(centroid) {
                    continue;
                }
                raster_triangle(
                    p0,
                    p1,
                    p2,
                    v0.color,
                    v0.plane_id,
                    vp,
                    w,
                    h,
                    &mut rgba,
                    &mut depth,
                    &mut plane_buf,
                    true,
                );
                triangles_drawn += 1;
            }
        }
    }

    // Pass 3: Screen-space edge detection via `plane_id`, depth silhouettes & ambient shadows.
    if !wireframe_only
        && (opts.silhouettes || opts.ambient_shadows || opts.style == VisualStyle3D::HiddenLine)
    {
        apply_post_process(
            w,
            h,
            &mut rgba,
            &depth,
            &plane_buf,
            opts.silhouettes || opts.style == VisualStyle3D::HiddenLine,
            opts.ambient_shadows && opts.style == VisualStyle3D::Shaded,
        );
    }

    // Pass 4: Level lines & Section Box hatched cap lines.
    draw_line_list(&scene.level_lines, vp, w, h, &mut rgba, &depth);
    draw_line_list(
        &section_caps.hatch_and_box_lines,
        vp,
        w,
        h,
        &mut rgba,
        &depth,
    );

    // Pass 5: Work-plane grid.
    let wp_lines = scene.work_plane_lines(opts.work_plane);
    draw_line_list(&wp_lines, vp, w, h, &mut rgba, &depth);

    RasterBuffer {
        width: w as u32,
        height: h as u32,
        rgba,
        triangles_drawn,
        standins_drawn,
        frustum_culled,
        render_ms: t0.elapsed().as_secs_f64() * 1000.0,
    }
}

fn shade_color(base: [f32; 4], normal: Vec3, sun: Vec3, style: VisualStyle3D) -> [f32; 4] {
    match style {
        VisualStyle3D::HiddenLine => [0.97, 0.98, 0.99, base[3]],
        VisualStyle3D::ConsistentColors => base,
        VisualStyle3D::Wireframe | VisualStyle3D::Shaded => {
            let ndotl = normal.dot(sun).abs();
            let hemi = 0.5 + 0.5 * normal.z;
            let k = (0.48 + 0.38 * ndotl + 0.14 * hemi).clamp(0.32, 1.05);
            [
                (base[0] * k).min(1.0),
                (base[1] * k).min(1.0),
                (base[2] * k).min(1.0),
                base[3],
            ]
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn raster_triangle(
    p0: Vec3,
    p1: Vec3,
    p2: Vec3,
    color: [f32; 4],
    plane_id: u32,
    vp: Mat4,
    w: usize,
    h: usize,
    rgba: &mut [u8],
    depth: &mut [f32],
    plane_buf: &mut [u32],
    translucent: bool,
) {
    let project = |p: Vec3| -> Option<[f32; 3]> {
        let c = vp.mul_vec4([p.x, p.y, p.z, 1.0]);
        if c[3] <= 1e-4 {
            return None;
        }
        let inv = 1.0 / c[3];
        let sx = (c[0] * inv * 0.5 + 0.5) * w as f32;
        let sy = (0.5 - c[1] * inv * 0.5) * h as f32;
        let sz = c[2] * inv;
        if !(0.0..=1.0).contains(&sz) && (sz < -0.5 || sz > 1.5) {
            return None;
        }
        Some([sx, sy, sz])
    };

    let (Some(s0), Some(s1), Some(s2)) = (project(p0), project(p1), project(p2)) else {
        return;
    };

    let min_x = s0[0].min(s1[0]).min(s2[0]).floor().max(0.0) as usize;
    let max_x = s0[0].max(s1[0]).max(s2[0]).ceil().min((w - 1) as f32) as usize;
    let min_y = s0[1].min(s1[1]).min(s2[1]).floor().max(0.0) as usize;
    let max_y = s0[1].max(s1[1]).max(s2[1]).ceil().min((h - 1) as f32) as usize;
    if min_x > max_x || min_y > max_y {
        return;
    }

    let edge = |a: [f32; 3], b: [f32; 3], px: f32, py: f32| {
        (px - a[0]) * (b[1] - a[1]) - (py - a[1]) * (b[0] - a[0])
    };
    let area = edge(s0, s1, s2[0], s2[1]);
    if area.abs() < 1e-4 {
        return;
    }
    let inv_area = 1.0 / area;

    let sr = (color[0].clamp(0.0, 1.0) * 255.0) as u8;
    let sg = (color[1].clamp(0.0, 1.0) * 255.0) as u8;
    let sb = (color[2].clamp(0.0, 1.0) * 255.0) as u8;
    let sa = color[3].clamp(0.0, 1.0);

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        let row = y * w;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = edge(s1, s2, px, py) * inv_area;
            let w1 = edge(s2, s0, px, py) * inv_area;
            let w2 = edge(s0, s1, px, py) * inv_area;
            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                continue;
            }
            let z = w0 * s0[2] + w1 * s1[2] + w2 * s2[2];
            if z < 0.0 || z > 1.0 {
                continue;
            }
            let idx = row + x;
            if z >= depth[idx] {
                continue;
            }
            let p_idx = idx * 4;
            if translucent {
                let inv_a = 1.0 - sa;
                rgba[p_idx] = (f32::from(sr) * sa + f32::from(rgba[p_idx]) * inv_a) as u8;
                rgba[p_idx + 1] = (f32::from(sg) * sa + f32::from(rgba[p_idx + 1]) * inv_a) as u8;
                rgba[p_idx + 2] = (f32::from(sb) * sa + f32::from(rgba[p_idx + 2]) * inv_a) as u8;
            } else {
                depth[idx] = z;
                plane_buf[idx] = plane_id;
                rgba[p_idx] = sr;
                rgba[p_idx + 1] = sg;
                rgba[p_idx + 2] = sb;
                rgba[p_idx + 3] = 255;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_aabb_standin(
    aabb: Aabb3,
    vp: Mat4,
    w: usize,
    h: usize,
    rgba: &mut [u8],
    depth: &mut [f32],
    plane_buf: &mut [u32],
    color: [f32; 4],
) {
    let model = Mat4::from_box_transform(aabb.center(), aabb.size(), 0.0);
    for tri in UNIT_CUBE_INDICES.as_chunks::<3>().0 {
        let (a, _, pid) = UNIT_CUBE_VERTS[tri[0] as usize];
        let (b, _, _) = UNIT_CUBE_VERTS[tri[1] as usize];
        let (c, _, _) = UNIT_CUBE_VERTS[tri[2] as usize];
        raster_triangle(
            model.transform_point(Vec3::new(a[0], a[1], a[2])),
            model.transform_point(Vec3::new(b[0], b[1], b[2])),
            model.transform_point(Vec3::new(c[0], c[1], c[2])),
            color,
            9_000_000 + pid,
            vp,
            w,
            h,
            rgba,
            depth,
            plane_buf,
            false,
        );
    }
}

fn apply_post_process(
    w: usize,
    h: usize,
    rgba: &mut [u8],
    depth: &[f32],
    plane_buf: &[u32],
    edges: bool,
    ao: bool,
) {
    for y in 1..h.saturating_sub(1) {
        let row = y * w;
        for x in 1..w.saturating_sub(1) {
            let idx = row + x;
            let d = depth[idx];
            if !d.is_finite() {
                continue;
            }
            let pid = plane_buf[idx];
            let neighbors = [idx - 1, idx + 1, idx - w, idx + w];

            if edges {
                let mut is_crease = false;
                let mut is_silhouette = false;
                for n in neighbors {
                    let nd = depth[n];
                    if !nd.is_finite() || (nd - d).abs() > 0.015 {
                        is_silhouette = true;
                        break;
                    }
                    if plane_buf[n] != pid {
                        is_crease = true;
                    }
                }
                if is_silhouette {
                    let p = idx * 4;
                    rgba[p] = (u16::from(rgba[p]) * 35 / 100) as u8;
                    rgba[p + 1] = (u16::from(rgba[p + 1]) * 35 / 100) as u8;
                    rgba[p + 2] = (u16::from(rgba[p + 2]) * 35 / 100) as u8;
                    continue;
                } else if is_crease {
                    let p = idx * 4;
                    rgba[p] = (u16::from(rgba[p]) * 68 / 100) as u8;
                    rgba[p + 1] = (u16::from(rgba[p + 1]) * 68 / 100) as u8;
                    rgba[p + 2] = (u16::from(rgba[p + 2]) * 68 / 100) as u8;
                }
            }

            if ao {
                let mut occ = 0u32;
                for n in neighbors {
                    let nd = depth[n];
                    if nd.is_finite() && d - nd > 0.001 && d - nd < 0.025 {
                        occ += 1;
                    }
                }
                if occ > 0 {
                    let factor = 100 - occ * 7;
                    let p = idx * 4;
                    rgba[p] = (u32::from(rgba[p]) * factor / 100) as u8;
                    rgba[p + 1] = (u32::from(rgba[p + 1]) * factor / 100) as u8;
                    rgba[p + 2] = (u32::from(rgba[p + 2]) * factor / 100) as u8;
                }
            }
        }
    }
}

fn draw_line_list(
    lines: &[LineVertex3D],
    vp: Mat4,
    w: usize,
    h: usize,
    rgba: &mut [u8],
    depth: &[f32],
) {
    for pair in lines.as_chunks::<2>().0 {
        let a = Vec3::new(pair[0].pos[0], pair[0].pos[1], pair[0].pos[2]);
        let b = Vec3::new(pair[1].pos[0], pair[1].pos[1], pair[1].pos[2]);
        let c = pair[0].color;
        let col = [
            (c[0].clamp(0.0, 1.0) * 255.0) as u8,
            (c[1].clamp(0.0, 1.0) * 255.0) as u8,
            (c[2].clamp(0.0, 1.0) * 255.0) as u8,
            (c[3].clamp(0.0, 1.0) * 255.0) as u8,
        ];
        draw_line_3d(a, b, col, vp, w, h, rgba, depth);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line_3d(
    a: Vec3,
    b: Vec3,
    col: [u8; 4],
    vp: Mat4,
    w: usize,
    h: usize,
    rgba: &mut [u8],
    depth: &[f32],
) {
    let project = |p: Vec3| -> Option<[f32; 3]> {
        let c = vp.mul_vec4([p.x, p.y, p.z, 1.0]);
        if c[3] <= 1e-4 {
            return None;
        }
        let inv = 1.0 / c[3];
        Some([
            (c[0] * inv * 0.5 + 0.5) * w as f32,
            (0.5 - c[1] * inv * 0.5) * h as f32,
            c[2] * inv,
        ])
    };
    let (Some(p0), Some(p1)) = (project(a), project(b)) else {
        return;
    };
    let steps = (p1[0] - p0[0])
        .abs()
        .max((p1[1] - p0[1]).abs())
        .clamp(1.0, 2000.0) as usize;
    let alpha = f32::from(col[3]) / 255.0;
    let inv_a = 1.0 - alpha;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = (p0[0] + (p1[0] - p0[0]) * t).round() as isize;
        let y = (p0[1] + (p1[1] - p0[1]) * t).round() as isize;
        let z = p0[2] + (p1[2] - p0[2]) * t;
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize || !(0.0..=1.0).contains(&z) {
            continue;
        }
        let idx = y as usize * w + x as usize;
        if z > depth[idx] + 0.002 {
            continue;
        }
        let p = idx * 4;
        rgba[p] = (f32::from(col[0]) * alpha + f32::from(rgba[p]) * inv_a) as u8;
        rgba[p + 1] = (f32::from(col[1]) * alpha + f32::from(rgba[p + 1]) * inv_a) as u8;
        rgba[p + 2] = (f32::from(col[2]) * alpha + f32::from(rgba[p + 2]) * inv_a) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        geometry::Point, model::Project, samples::SampleProject, view3d::DisciplineFilter3D,
    };

    #[test]
    fn all_sample_projects_build_3d_scenes_and_rasterize_to_png() {
        for sample in [
            SampleProject::CasaTerrea,
            SampleProject::Sobrado,
            SampleProject::AreaGourmet,
        ] {
            let project = sample.build();
            let scene = Scene3D::build(&project, DisciplineFilter3D::All);
            assert!(scene.stats.opaque_triangles > 30, "{sample:?} opaque tris");
            assert!(scene.bounds.is_valid());

            let cam = Camera3D::fit_bounds(scene.bounds, Default::default());
            let buf = rasterize(
                &scene,
                &cam,
                RasterOptions {
                    width: 240,
                    height: 160,
                    ..Default::default()
                },
            );
            assert!(buf.triangles_drawn > 10);
            let png = buf.to_png_bytes().expect("valid PNG bytes");
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
    }

    #[test]
    fn bvh_picking_and_incremental_update_work_accurately() {
        let mut project = Project::default();
        let wall_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(5.0, 0.0))
            .unwrap();
        let mut scene = Scene3D::build(&project, DisciplineFilter3D::All);
        assert!(scene.stats.rebuilt_fragments >= 1);

        // Unchanged update reuses every fragment.
        scene.update_incremental(&project, DisciplineFilter3D::All);
        assert_eq!(scene.stats.rebuilt_fragments, 0);
        assert!(scene.stats.reused_fragments >= 1);

        // Pick ray aimed straight at the wall center (x=2.5, y=0, z=1.4).
        let ray = super::super::Ray3 {
            origin: Vec3::new(2.5, -4.0, 1.4),
            dir: Vec3::new(0.0, 1.0, 0.0),
        };
        let hit = scene.pick_ray(ray, None).expect("ray hits wall");
        assert_eq!(hit.element, Some(Element::Wall(wall_id)));
        assert!((hit.point.x - 2.5).abs() < 0.05);
        assert!((hit.point.z - 1.4).abs() < 0.05);

        // Structure filter activates traffic-light safety scene without panic.
        project.generate_structure();
        scene.update_incremental(&project, DisciplineFilter3D::Structure);
        assert_eq!(scene.filter, DisciplineFilter3D::Structure);
    }
}
