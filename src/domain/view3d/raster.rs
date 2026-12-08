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

    // Physical sky-to-horizon vertical gradient synced from solar altitude (4.5).
    let env = &scene.lighting;
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        let t = y as f32 / hf;
        let r = ((env.sky_zenith[0] * (1.0 - t) + env.sky_horizon[0] * t).clamp(0.0, 1.0) * 255.0)
            as u8;
        let g = ((env.sky_zenith[1] * (1.0 - t) + env.sky_horizon[1] * t).clamp(0.0, 1.0) * 255.0)
            as u8;
        let b = ((env.sky_zenith[2] * (1.0 - t) + env.sky_horizon[2] * t).clamp(0.0, 1.0) * 255.0)
            as u8;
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

    let sun = env.sun_dir;
    let wireframe_only = opts.style == VisualStyle3D::Wireframe;

    // Pass 1: Opaque fragments + GPU-equivalent instanced boxes.
    for frag in scene.fragments.values() {
        if !frustum.intersects_aabb(frag.bounds)
            || !aabb_intersects_section_box(frag.bounds, opts.section_box)
        {
            frustum_culled += 1;
            continue;
        }
        let is_selected = opts.selected.is_some() && frag.element == opts.selected;
        let over_budget = opts
            .budget_ms
            .is_some_and(|b| t0.elapsed().as_secs_f64() * 1000.0 > b);
        if over_budget {
            draw_aabb_standin(
                clip_aabb_to_section_box(frag.bounds, opts.section_box),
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
            let (poly, poly_len) = clip_triangle_to_section_box(p0, p1, p2, opts.section_box);
            if poly_len < 3 {
                continue;
            }
            if wireframe_only {
                let col = if is_selected {
                    [33, 107, 214, 255]
                } else {
                    [45, 60, 78, 255]
                };
                for i in 0..poly_len {
                    draw_line_3d(
                        poly[i],
                        poly[(i + 1) % poly_len],
                        col,
                        vp,
                        w,
                        h,
                        &mut rgba,
                        &depth,
                    );
                }
                triangles_drawn += poly_len - 2;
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
            let tri_center = p0.add(p1).add(p2).scale(1.0 / 3.0);
            let lit = shade_color_pbr(
                base,
                tri_center,
                n,
                camera.eye,
                v0.material_id,
                env,
                opts.style,
            );
            for k in 1..(poly_len - 1) {
                raster_triangle(
                    poly[0],
                    poly[k],
                    poly[k + 1],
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
    }

    // Instanced unit boxes.
    for (inst, meta) in scene.instances.iter().zip(&scene.instance_meta) {
        if !frustum.intersects_aabb(meta.bounds)
            || !aabb_intersects_section_box(meta.bounds, opts.section_box)
        {
            frustum_culled += 1;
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
            let (poly, poly_len) = clip_triangle_to_section_box(p0, p1, p2, opts.section_box);
            if poly_len < 3 {
                continue;
            }
            if wireframe_only {
                let col = [45, 60, 78, 255];
                for i in 0..poly_len {
                    draw_line_3d(
                        poly[i],
                        poly[(i + 1) % poly_len],
                        col,
                        vp,
                        w,
                        h,
                        &mut rgba,
                        &depth,
                    );
                }
                continue;
            }
            let n = transform_normal(model, Vec3::new(na[0], na[1], na[2]));
            let lit = shade_color(base_col, n, sun, opts.style);
            for k in 1..(poly_len - 1) {
                raster_triangle(
                    poly[0],
                    poly[k],
                    poly[k + 1],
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
            if frag.translucent_indices.is_empty()
                || !frustum.intersects_aabb(frag.bounds)
                || !aabb_intersects_section_box(frag.bounds, opts.section_box)
            {
                continue;
            }
            for tri in frag.translucent_indices.as_chunks::<3>().0 {
                let v0 = frag.translucent_verts[tri[0] as usize];
                let v1 = frag.translucent_verts[tri[1] as usize];
                let v2 = frag.translucent_verts[tri[2] as usize];
                let p0 = Vec3::new(v0.pos[0], v0.pos[1], v0.pos[2]);
                let p1 = Vec3::new(v1.pos[0], v1.pos[1], v1.pos[2]);
                let p2 = Vec3::new(v2.pos[0], v2.pos[1], v2.pos[2]);
                let (poly, poly_len) = clip_triangle_to_section_box(p0, p1, p2, opts.section_box);
                if poly_len < 3 {
                    continue;
                }
                for k in 1..(poly_len - 1) {
                    raster_triangle(
                        poly[0],
                        poly[k],
                        poly[k + 1],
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

fn shade_color_pbr(
    base: [f32; 4],
    world_pos: Vec3,
    normal: Vec3,
    eye: Vec3,
    material_id: u32,
    env: &super::lighting::LightingEnv3D,
    style: VisualStyle3D,
) -> [f32; 4] {
    match style {
        VisualStyle3D::HiddenLine => [0.97, 0.98, 0.99, base[3]],
        VisualStyle3D::ConsistentColors => base,
        VisualStyle3D::Wireframe | VisualStyle3D::Shaded => {
            let pbr = super::textures::PbrProperties::for_material_id(material_id);
            let view_dir = eye.sub(world_pos).normalized();
            let rgb = super::lighting::shade_pbr_cpu(
                world_pos,
                normal,
                view_dir,
                [base[0], base[1], base[2]],
                pbr,
                env,
                1.0,
                1.0,
            );
            [rgb[0], rgb[1], rgb[2], base[3]]
        }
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

fn transform_normal(model: Mat4, n: Vec3) -> Vec3 {
    let c0 = Vec3::new(model.cols[0][0], model.cols[0][1], model.cols[0][2]);
    let c1 = Vec3::new(model.cols[1][0], model.cols[1][1], model.cols[1][2]);
    let c2 = Vec3::new(model.cols[2][0], model.cols[2][1], model.cols[2][2]);
    let cof0 = c1.cross(c2);
    let cof1 = c2.cross(c0);
    let cof2 = c0.cross(c1);
    let det = c0.dot(cof0);
    if det.abs() < 1e-12 {
        return n.normalized();
    }
    let sign = if det < 0.0 { -1.0 } else { 1.0 };
    cof0.scale(n.x * sign)
        .add(cof1.scale(n.y * sign))
        .add(cof2.scale(n.z * sign))
        .normalized()
}

fn aabb_intersects_section_box(aabb: Aabb3, sb: SectionBox3D) -> bool {
    if !sb.enabled {
        return true;
    }
    aabb.max.x >= sb.min.x
        && aabb.min.x <= sb.max.x
        && aabb.max.y >= sb.min.y
        && aabb.min.y <= sb.max.y
        && aabb.max.z >= sb.min.z
        && aabb.min.z <= sb.max.z
}

fn clip_aabb_to_section_box(aabb: Aabb3, sb: SectionBox3D) -> Aabb3 {
    if !sb.enabled {
        return aabb;
    }
    Aabb3 {
        min: Vec3::new(
            aabb.min.x.max(sb.min.x),
            aabb.min.y.max(sb.min.y),
            aabb.min.z.max(sb.min.z),
        ),
        max: Vec3::new(
            aabb.max.x.min(sb.max.x),
            aabb.max.y.min(sb.max.y),
            aabb.max.z.min(sb.max.z),
        ),
    }
}

/// Clips a world-space triangle against the 6 planes of `sb` (Sutherland-Hodgman)
/// into a stack buffer of up to 9 vertices (zero heap allocations).
fn clip_triangle_to_section_box(
    p0: Vec3,
    p1: Vec3,
    p2: Vec3,
    sb: SectionBox3D,
) -> ([Vec3; 9], usize) {
    let mut cur = [Vec3::new(0.0, 0.0, 0.0); 9];
    cur[0] = p0;
    cur[1] = p1;
    cur[2] = p2;
    let mut len = 3usize;
    if !sb.enabled {
        return (cur, len);
    }
    const EPS: f32 = 1e-4;
    let planes: [(usize, f32, f32); 6] = [
        (0, 1.0, sb.min.x - EPS),
        (0, -1.0, sb.max.x + EPS),
        (1, 1.0, sb.min.y - EPS),
        (1, -1.0, sb.max.y + EPS),
        (2, 1.0, sb.min.z - EPS),
        (2, -1.0, sb.max.z + EPS),
    ];
    let mut next = [Vec3::new(0.0, 0.0, 0.0); 9];
    for (axis, sign, bound) in planes {
        if len < 3 {
            return (cur, 0);
        }
        let dist = |p: Vec3| -> f32 {
            let coord = match axis {
                0 => p.x,
                1 => p.y,
                _ => p.z,
            };
            (coord - bound) * sign
        };
        let mut next_len = 0usize;
        for i in 0..len {
            let a = cur[i];
            let b = cur[(i + 1) % len];
            let da = dist(a);
            let db = dist(b);
            let a_in = da >= 0.0;
            let b_in = db >= 0.0;
            if a_in && next_len < next.len() {
                next[next_len] = a;
                next_len += 1;
            }
            if a_in != b_in && next_len < next.len() {
                let denom = da - db;
                let t = if denom.abs() > 1e-12 {
                    (da / denom).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                next[next_len] = Vec3::new(
                    a.x + (b.x - a.x) * t,
                    a.y + (b.y - a.y) * t,
                    a.z + (b.z - a.z) * t,
                );
                next_len += 1;
            }
        }
        cur = next;
        len = next_len;
    }
    (cur, len)
}

/// Clips a clip-space triangle against the WGPU near (`z >= 0`), positive-`w`
/// (`w >= 1e-4`), and far (`w - z >= 0`) planes so geometry extending behind the
/// camera renders cleanly instead of being dropped wholesale.
fn clip_triangle_near_far(c0: [f32; 4], c1: [f32; 4], c2: [f32; 4]) -> ([[f32; 4]; 6], usize) {
    let mut cur = [[0.0f32; 4]; 6];
    cur[0] = c0;
    cur[1] = c1;
    cur[2] = c2;
    let mut len = 3usize;
    let mut next = [[0.0f32; 4]; 6];
    let eval_plane = |plane: usize, c: [f32; 4]| -> f32 {
        match plane {
            0 => c[2],        // z >= 0 (near)
            1 => c[3] - 1e-4, // w >= 1e-4 (positive w guard)
            _ => c[3] - c[2], // z <= w (far)
        }
    };
    for plane in 0..3 {
        if len < 3 {
            return (cur, 0);
        }
        let mut next_len = 0usize;
        for i in 0..len {
            let a = cur[i];
            let b = cur[(i + 1) % len];
            let da = eval_plane(plane, a);
            let db = eval_plane(plane, b);
            let a_in = da >= 0.0;
            let b_in = db >= 0.0;
            if a_in && next_len < next.len() {
                next[next_len] = a;
                next_len += 1;
            }
            if a_in != b_in && next_len < next.len() {
                let denom = da - db;
                let t = if denom.abs() > 1e-12 {
                    (da / denom).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                next[next_len] = [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t,
                    a[2] + (b[2] - a[2]) * t,
                    a[3] + (b[3] - a[3]) * t,
                ];
                next_len += 1;
            }
        }
        cur = next;
        len = next_len;
    }
    (cur, len)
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
    let c0 = vp.mul_vec4([p0.x, p0.y, p0.z, 1.0]);
    let c1 = vp.mul_vec4([p1.x, p1.y, p1.z, 1.0]);
    let c2 = vp.mul_vec4([p2.x, p2.y, p2.z, 1.0]);
    let (clipped, count) = clip_triangle_near_far(c0, c1, c2);
    if count < 3 {
        return;
    }
    let mut screen = [[0.0f32; 3]; 6];
    for i in 0..count {
        let c = clipped[i];
        let inv = 1.0 / c[3];
        screen[i] = [
            (c[0] * inv * 0.5 + 0.5) * w as f32,
            (0.5 - c[1] * inv * 0.5) * h as f32,
            c[2] * inv,
        ];
    }
    for k in 1..(count - 1) {
        raster_screen_triangle(
            screen[0],
            screen[k],
            screen[k + 1],
            color,
            plane_id,
            w,
            h,
            rgba,
            depth,
            plane_buf,
            translucent,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn raster_screen_triangle(
    s0: [f32; 3],
    s1: [f32; 3],
    s2: [f32; 3],
    color: [f32; 4],
    plane_id: u32,
    w: usize,
    h: usize,
    rgba: &mut [u8],
    depth: &mut [f32],
    plane_buf: &mut [u32],
    translucent: bool,
) {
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
    let mut ca = vp.mul_vec4([a.x, a.y, a.z, 1.0]);
    let mut cb = vp.mul_vec4([b.x, b.y, b.z, 1.0]);
    let lerp4 = |u: [f32; 4], v: [f32; 4], t: f32| {
        [
            u[0] + (v[0] - u[0]) * t,
            u[1] + (v[1] - u[1]) * t,
            u[2] + (v[2] - u[2]) * t,
            u[3] + (v[3] - u[3]) * t,
        ]
    };
    for plane in 0..3 {
        let eval = |c: [f32; 4]| match plane {
            0 => c[2],
            1 => c[3] - 1e-4,
            _ => c[3] - c[2],
        };
        let da = eval(ca);
        let db = eval(cb);
        if da < 0.0 && db < 0.0 {
            return;
        }
        if da < 0.0 {
            let t = (da / (da - db)).clamp(0.0, 1.0);
            ca = lerp4(ca, cb, t);
        } else if db < 0.0 {
            let t = (da / (da - db)).clamp(0.0, 1.0);
            cb = lerp4(ca, cb, t);
        }
    }
    let project = |c: [f32; 4]| -> [f32; 3] {
        let inv = 1.0 / c[3];
        [
            (c[0] * inv * 0.5 + 0.5) * w as f32,
            (0.5 - c[1] * inv * 0.5) * h as f32,
            c[2] * inv,
        ]
    };
    let (p0, p1) = (project(ca), project(cb));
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

    #[test]
    fn rasterizer_clips_near_plane_section_box_and_rotates_instance_normals() {
        use super::super::{
            FragmentKey, Instance3D, InstanceMeta3D, Projection3D, SceneFragment, Vertex3D,
        };

        // 1. Rotated & non-uniformly scaled box normal transforms properly.
        let model = Mat4::from_box_transform(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 6.0, 1.0),
            std::f32::consts::FRAC_PI_2,
        );
        let nx = transform_normal(model, Vec3::new(1.0, 0.0, 0.0));
        assert!(nx.x.abs() < 1e-4 && (nx.y - 1.0).abs() < 1e-4 && nx.z.abs() < 1e-4);

        // 2. Large wall/floor triangle extending behind the camera still renders in front.
        let mut scene = Scene3D::default();
        let make_vert = |p: [f32; 3]| Vertex3D {
            pos: p,
            normal: [0.0, 0.0, 1.0],
            color: [0.9, 0.1, 0.1, 1.0],
            plane_id: 42,
            uv: [0.0, 0.0],
            material_id: 0,
        };
        let frag = SceneFragment {
            fingerprint: 1,
            element: None,
            bounds: Aabb3::new(Vec3::new(-4.0, -5.0, -0.1), Vec3::new(4.0, 6.0, 0.1)),
            opaque_verts: vec![
                make_vert([-4.0, -5.0, 0.0]),
                make_vert([4.0, -5.0, 0.0]),
                make_vert([4.0, 6.0, 0.0]),
                make_vert([-4.0, 6.0, 0.0]),
            ],
            opaque_indices: vec![0, 1, 2, 0, 2, 3],
            translucent_verts: Vec::new(),
            translucent_indices: Vec::new(),
            painted: false,
        };
        scene.fragments.insert(FragmentKey::Terrain, frag);
        scene.bounds = Aabb3::new(Vec3::new(-4.0, -5.0, -0.1), Vec3::new(4.0, 6.0, 0.1));

        let cam = Camera3D {
            eye: Vec3::new(0.0, 0.0, 1.5),
            target: Vec3::new(0.0, 4.0, 0.0),
            projection: Projection3D::default(),
            ..Default::default()
        };
        let buf = rasterize(
            &scene,
            &cam,
            RasterOptions {
                width: 120,
                height: 80,
                silhouettes: false,
                ambient_shadows: false,
                work_plane: WorkPlane3D {
                    visible: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        // Bottom center pixel must show the red floor, not sky blue!
        let center_px = ((65 * 120 + 60) * 4) as usize;
        assert!(
            buf.rgba[center_px] > 140 && buf.rgba[center_px + 2] < 80,
            "near-plane clipped floor should render red, got {:?}",
            &buf.rgba[center_px..center_px + 4]
        );

        // 3. Section box clipping cuts geometry accurately even when triangle centroid
        //    is outside the box, and leaves pixels outside the box untouched.
        let sb = SectionBox3D {
            enabled: true,
            min: Vec3::new(0.5, 1.0, -1.0),
            max: Vec3::new(4.0, 6.0, 1.0),
            sync_with_plan: false,
        };
        // Also add an instanced box whose center is outside `sb` (x = -1.0)
        // but whose right edge enters `sb` (x = 1.5).
        let inst_model =
            Mat4::from_box_transform(Vec3::new(-1.0, 3.0, 0.5), Vec3::new(5.0, 1.0, 1.0), 0.0);
        scene.instances.push(Instance3D {
            col0: inst_model.cols[0],
            col1: inst_model.cols[1],
            col2: inst_model.cols[2],
            col3: inst_model.cols[3],
            color: [0.1, 0.8, 0.1, 1.0],
            plane_id_offset: super::super::INSTANCE_PLANE_ID_BASE,
            material_id: 0,
            _pad: [0; 2],
        });
        let inst_bounds = Aabb3::new(Vec3::new(-3.5, 2.5, 0.0), Vec3::new(1.5, 3.5, 1.0));
        scene.instance_meta.push(InstanceMeta3D {
            element: None,
            bounds: inst_bounds,
        });

        let top_cam = Camera3D {
            eye: Vec3::new(0.0, 3.0, 12.0),
            target: Vec3::new(0.0, 3.0, 0.0),
            projection: Projection3D::Axonometric,
            ortho_half_height: 4.0,
            ..Default::default()
        };
        let sb_buf = rasterize(
            &scene,
            &top_cam,
            RasterOptions {
                width: 120,
                height: 80,
                silhouettes: false,
                ambient_shadows: false,
                work_plane: WorkPlane3D {
                    visible: false,
                    ..Default::default()
                },
                section_box: sb,
                ..Default::default()
            },
        );
        // Left side (x < 0) is outside section box -> must stay sky background (blue >= red).
        let left_px = ((40 * 120 + 25) * 4) as usize;
        assert!(
            sb_buf.rgba[left_px + 2] >= sb_buf.rgba[left_px],
            "pixels outside section box must be clipped, got {:?}",
            &sb_buf.rgba[left_px..left_px + 4]
        );
        // Right side near x=1.0, y=3.0 (inside section box) -> must show green instance box.
        let right_px = ((40 * 120 + 70) * 4) as usize;
        assert!(
            sb_buf.rgba[right_px + 1] > 120 && sb_buf.rgba[right_px + 1] > sb_buf.rgba[right_px],
            "clipped portion of instance inside section box must render green, got {:?}",
            &sb_buf.rgba[right_px..right_px + 4]
        );
    }
}
