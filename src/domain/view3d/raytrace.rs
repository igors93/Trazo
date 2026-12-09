//! Progressive CPU BVH ray-traced still renderer & batch camera PNG exporter (4.7).
//!
//! Traces primary rays, soft directional sunlight shadows (passing cleanly through
//! translucent glazing), multi-ray cosine-weighted ambient occlusion, specular
//! reflections on smooth/metallic surfaces, and Fresnel glass transmission over
//! Trazo's existing [`super::Bvh3D`] acceleration structure.

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::{
    Camera3D, DisciplineFilter3D, Projection3D, Ray3, Scene3D, SectionBox3D, Vec3,
    lighting::{LightingEnv3D, shade_pbr_cpu},
    raster::{RasterOptions, rasterize},
    textures::{PbrProperties, TextureKind, sample_procedural_texture},
};
use crate::domain::model::Project;

/// Film tone-mapping operator applied to final rendered radiance (4.7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToneMapMode {
    #[default]
    AcesFilmic,
    Reinhard,
    Linear,
}

impl ToneMapMode {
    pub const ALL: [Self; 3] = [Self::AcesFilmic, Self::Reinhard, Self::Linear];

    pub fn label(self) -> &'static str {
        match self {
            Self::AcesFilmic => "ACES Fílmico",
            Self::Reinhard => "Reinhard",
            Self::Linear => "Linear",
        }
    }

    pub fn map_rgb(self, rgb: [f32; 3], exposure: f32) -> [f32; 3] {
        let e = exposure.clamp(0.25, 3.5);
        let mut out = [0.0f32; 3];
        for c in 0..3 {
            let x = (rgb[c] * e).max(0.0);
            out[c] = match self {
                Self::AcesFilmic => {
                    ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
                }
                Self::Reinhard => (x / (1.0 + x)).clamp(0.0, 1.0),
                Self::Linear => x.clamp(0.0, 1.0),
            };
        }
        out
    }
}

/// Configuration for one progressive BVH ray-traced still render.
#[derive(Clone, Copy, Debug)]
pub struct RaytraceOptions {
    pub width: u32,
    pub height: u32,
    /// Anti-aliasing & stochastic samples per pixel (`1..=16`).
    pub samples_per_pixel: u32,
    /// Hemisphere ambient-occlusion probe rays per hit (`0..=16`).
    pub ao_rays: u32,
    /// Maximum reflection / glass transmission depth (`0..=3`).
    pub max_bounces: u32,
    /// Soft sun disk angular radius in radians (e.g. `0.025`).
    pub soft_shadow_radius: f32,
    pub section_box: SectionBox3D,
    pub tone_map: ToneMapMode,
    pub exposure: f32,
}

impl Default for RaytraceOptions {
    fn default() -> Self {
        Self {
            width: 800,
            height: 500,
            samples_per_pixel: 2,
            ao_rays: 6,
            max_bounces: 2,
            soft_shadow_radius: 0.025,
            section_box: SectionBox3D::default(),
            tone_map: ToneMapMode::AcesFilmic,
            exposure: 1.0,
        }
    }
}

/// Output framebuffer from [`raytrace_still`].
#[derive(Clone, Debug)]
pub struct RaytraceBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub samples_done: u32,
    pub rays_cast: u64,
    pub render_ms: f64,
}

impl RaytraceBuffer {
    /// Encodes the RGBA8 ray-traced still to PNG bytes.
    pub fn to_png_bytes(&self) -> Result<Vec<u8>, String> {
        let img = image::RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
            .ok_or("Dimensões inválidas para imagem ray-traced PNG.")?;
        let mut cursor = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Png)
            .map_err(|e| format!("Falha ao codificar PNG ray-traced: {e}"))?;
        Ok(cursor.into_inner())
    }
}

/// Fast deterministic hash for stratified sub-pixel, AO, and soft-shadow sampling.
fn hash_u32(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x as f32) / (u32::MAX as f32)
}

fn orthonormal_basis(n: Vec3) -> (Vec3, Vec3) {
    let up = if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::Y };
    let t = up.cross(n).normalized();
    let b = n.cross(t).normalized();
    (t, b)
}

fn sky_color(dir: Vec3, env: &LightingEnv3D) -> [f32; 3] {
    let t = dir.z.clamp(0.0, 1.0);
    let sun_dot = dir.normalized().dot(env.sun_dir).max(0.0);
    let sun_glow = sun_dot.powf(48.0) * env.sun_intensity * 0.65;
    [
        env.sky_horizon[0] * (1.0 - t) + env.sky_zenith[0] * t + env.sun_color[0] * sun_glow,
        env.sky_horizon[1] * (1.0 - t) + env.sky_zenith[1] * t + env.sun_color[1] * sun_glow,
        env.sky_horizon[2] * (1.0 - t) + env.sky_zenith[2] * t + env.sun_color[2] * sun_glow,
    ]
}

fn material_texture_kind(material_id: u32) -> TextureKind {
    match material_id {
        1 => TextureKind::Brick,
        2 => TextureKind::Wood,
        3 => TextureKind::FloorTile,
        4 => TextureKind::CeramicTile,
        5 => TextureKind::Concrete,
        _ => TextureKind::Flat,
    }
}

#[allow(clippy::too_many_arguments)]
fn trace_radiance(
    scene: &Scene3D,
    ray: Ray3,
    depth: u32,
    seed: u32,
    opts: &RaytraceOptions,
    rays_cast: &mut u64,
) -> [f32; 3] {
    *rays_cast += 1;
    let sb = opts.section_box.enabled.then_some(opts.section_box);
    let Some(hit) = scene.bvh.trace_surface(
        ray,
        &scene.fragments,
        &scene.instance_meta,
        &scene.instances,
        sb,
        500.0,
        true,
    ) else {
        return sky_color(ray.dir, &scene.lighting);
    };

    let env = &scene.lighting;
    let pbr = PbrProperties::for_material_id(hit.material_id);
    let sampled = if hit.material_id == 0 {
        hit.color
    } else {
        sample_procedural_texture(
            material_texture_kind(hit.material_id),
            hit.uv[0],
            hit.uv[1],
            hit.color,
            0.50,
        )
    };
    let albedo = [sampled[0], sampled[1], sampled[2]];
    let origin_bias = hit.point.add(hit.normal.scale(0.004));
    let view_dir = ray.dir.scale(-1.0).normalized();

    // Glass transmission + Fresnel reflection for translucent glazing.
    if hit.translucent && depth < opts.max_bounces {
        let ndotv = hit.normal.dot(view_dir).abs().clamp(0.0, 1.0);
        let fres = 0.04 + 0.96 * (1.0 - ndotv).powi(5);
        let through_ray = Ray3 {
            origin: hit.point.add(ray.dir.scale(0.008)),
            dir: ray.dir,
        };
        let transmitted = trace_radiance(
            scene,
            through_ray,
            depth + 1,
            seed.wrapping_add(17),
            opts,
            rays_cast,
        );
        let refl_dir = ray
            .dir
            .sub(hit.normal.scale(2.0 * ray.dir.dot(hit.normal)))
            .normalized();
        let reflected = trace_radiance(
            scene,
            Ray3 {
                origin: origin_bias,
                dir: refl_dir,
            },
            depth + 1,
            seed.wrapping_add(31),
            opts,
            rays_cast,
        );
        let tint_a = hit.color[3].clamp(0.08, 0.55);
        let mut out = [0.0f32; 3];
        for c in 0..3 {
            let body = transmitted[c] * (1.0 - tint_a) + albedo[c] * tint_a * 0.75;
            out[c] = body * (1.0 - fres) + reflected[c] * fres;
        }
        return out;
    }

    // Soft directional sun shadow ray (early-exit BVH query).
    let (st, sb_vec) = orthonormal_basis(env.sun_dir);
    let r1 = hash_u32(seed.wrapping_mul(747_796_405).wrapping_add(1));
    let r2 = hash_u32(seed.wrapping_mul(2_891_336_453).wrapping_add(7));
    let ang = r1 * std::f32::consts::TAU;
    let rad = r2.sqrt() * opts.soft_shadow_radius;
    let sun_sample = env
        .sun_dir
        .add(st.scale(ang.cos() * rad))
        .add(sb_vec.scale(ang.sin() * rad))
        .normalized();
    *rays_cast += 1;
    let sun_vis = if hit.normal.dot(sun_sample) <= 0.0
        || scene.bvh.is_occluded(
            Ray3 {
                origin: origin_bias,
                dir: sun_sample,
            },
            &scene.fragments,
            &scene.instance_meta,
            &scene.instances,
            sb,
            250.0,
        ) {
        0.0
    } else {
        1.0
    };

    // Multi-ray cosine-weighted hemisphere ambient occlusion (radius 2.2 m).
    let ao = if opts.ao_rays == 0 {
        1.0
    } else {
        let (nt, nb) = orthonormal_basis(hit.normal);
        let mut unoccluded = 0u32;
        for k in 0..opts.ao_rays {
            let s_k = seed.wrapping_add(k.wrapping_mul(2_654_435_761));
            let u1 = hash_u32(s_k ^ 0xA511_E9B3);
            let u2 = hash_u32(s_k ^ 0x63D8_3595);
            let phi = u1 * std::f32::consts::TAU;
            let r = u2.sqrt();
            let z = (1.0 - u2).max(0.0).sqrt();
            let dir = nt
                .scale(phi.cos() * r)
                .add(nb.scale(phi.sin() * r))
                .add(hit.normal.scale(z))
                .normalized();
            *rays_cast += 1;
            if !scene.bvh.is_occluded(
                Ray3 {
                    origin: origin_bias,
                    dir,
                },
                &scene.fragments,
                &scene.instance_meta,
                &scene.instances,
                sb,
                2.2,
            ) {
                unoccluded += 1;
            }
        }
        0.35 + 0.65 * (unoccluded as f32 / opts.ao_rays as f32)
    };

    // Direct PBR radiance (linear before final filmic tone-map; use exposure=1.0 internally).
    let mut linear_env = env.clone();
    linear_env.exposure = 1.0;
    let mut rgb = shade_pbr_cpu(
        hit.point,
        hit.normal,
        view_dir,
        albedo,
        pbr,
        &linear_env,
        sun_vis,
        ao,
    );

    // Glossy specular reflection bounce on polished porcelain, metal, and smooth paint.
    if depth < opts.max_bounces && pbr.roughness < 0.48 {
        let refl_weight = ((0.48 - pbr.roughness) * 0.55 + pbr.metallic * 0.45).clamp(0.0, 0.72);
        if refl_weight > 0.03 {
            let refl_dir = ray
                .dir
                .sub(hit.normal.scale(2.0 * ray.dir.dot(hit.normal)))
                .normalized();
            let refl = trace_radiance(
                scene,
                Ray3 {
                    origin: origin_bias,
                    dir: refl_dir,
                },
                depth + 1,
                seed.wrapping_add(97),
                opts,
                rays_cast,
            );
            for c in 0..3 {
                rgb[c] = rgb[c] * (1.0 - refl_weight) + refl[c] * refl_weight;
            }
        }
    }

    rgb
}

/// Renders a crisp BVH ray-traced architectural still of `scene` from `camera` (4.7).
pub fn raytrace_still(scene: &Scene3D, camera: &Camera3D, opts: RaytraceOptions) -> RaytraceBuffer {
    let t0 = Instant::now();
    let w = opts.width.clamp(32, 3840) as usize;
    let h = opts.height.clamp(32, 2160) as usize;
    let spp = opts.samples_per_pixel.clamp(1, 16);
    let aspect = w as f32 / h as f32;
    let mut rgba = vec![0u8; w * h * 4];
    let mut rays_cast = 0u64;

    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for s in 0..spp {
                let seed = ((y as u32) << 16) ^ (x as u32) ^ s.wrapping_mul(0x9E37_79B9);
                let jx = if spp == 1 {
                    0.5
                } else {
                    hash_u32(seed ^ 0x1234_5678)
                };
                let jy = if spp == 1 {
                    0.5
                } else {
                    hash_u32(seed ^ 0x8765_4321)
                };
                let ndc_x = ((x as f32 + jx) / w as f32) * 2.0 - 1.0;
                let ndc_y = 1.0 - ((y as f32 + jy) / h as f32) * 2.0;
                let ray = camera.ray_for_ndc(ndc_x, ndc_y, aspect);
                let col = trace_radiance(scene, ray, 0, seed, &opts, &mut rays_cast);
                for c in 0..3 {
                    acc[c] += col[c];
                }
            }
            let inv = 1.0 / spp as f32;
            let avg = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
            let mapped = opts.tone_map.map_rgb(avg, opts.exposure);
            let idx = (y * w + x) * 4;
            rgba[idx] = (mapped[0] * 255.0).round() as u8;
            rgba[idx + 1] = (mapped[1] * 255.0).round() as u8;
            rgba[idx + 2] = (mapped[2] * 255.0).round() as u8;
            rgba[idx + 3] = 255;
        }
    }

    RaytraceBuffer {
        width: w as u32,
        height: h as u32,
        rgba,
        samples_done: spp,
        rays_cast,
        render_ms: t0.elapsed().as_secs_f64() * 1000.0,
    }
}

fn sanitize_filename(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('-');
    if trimmed.is_empty() {
        "camera".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Batch-renders every saved [`crate::domain::views::Camera3DView`] (or a default
/// fitted perspective when none are saved) to PNG files in `out_dir` (4.7).
pub fn batch_render_cameras(
    project: &Project,
    filter: DisciplineFilter3D,
    out_dir: &Path,
    width: u32,
    height: u32,
    use_raytrace: bool,
) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(out_dir).map_err(|e| {
        format!(
            "Não foi possível criar diretório {}: {e}",
            out_dir.display()
        )
    })?;
    let scene = Scene3D::build(project, filter);
    let mut written = Vec::new();

    let jobs: Vec<(String, Camera3D, super::VisualStyle3D)> = if project.views.cameras_3d.is_empty()
    {
        vec![(
            "vista-principal".to_owned(),
            Camera3D::fit_bounds(scene.bounds, Projection3D::default()),
            super::VisualStyle3D::Shaded,
        )]
    } else {
        project
            .views
            .cameras_3d
            .iter()
            .map(|c| {
                let cam = Camera3D {
                    eye: Vec3::from_plan(c.eye_plan, c.eye_height_m),
                    target: Vec3::from_plan(c.target_plan, c.target_height_m),
                    up: Vec3::Z,
                    projection: if c.orthographic {
                        Projection3D::Axonometric
                    } else {
                        Projection3D::from_focal_mm(c.focal_length_mm)
                    },
                    ortho_half_height: scene.bounds.radius().max(3.0) * 1.2,
                    near: 0.1,
                    far: 250.0,
                };
                (sanitize_filename(&c.name), cam, c.style)
            })
            .collect()
    };

    for (idx, (slug, cam, style)) in jobs.iter().enumerate() {
        let png = if use_raytrace {
            raytrace_still(
                &scene,
                cam,
                RaytraceOptions {
                    width,
                    height,
                    samples_per_pixel: 2,
                    ao_rays: 4,
                    max_bounces: 2,
                    exposure: scene.lighting.exposure,
                    ..Default::default()
                },
            )
            .to_png_bytes()?
        } else {
            rasterize(
                &scene,
                cam,
                RasterOptions {
                    width,
                    height,
                    style: *style,
                    ..Default::default()
                },
            )
            .to_png_bytes()?
        };
        let path = out_dir.join(format!("{:02}-{slug}.png", idx + 1));
        std::fs::write(&path, png)
            .map_err(|e| format!("Falha ao gravar {}: {e}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn bvh_raytracer_renders_shadows_ao_and_batch_camera_pngs() {
        let mut p = Project::default();
        p.add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        p.add_camera_3d(
            "Fachada Frontal",
            Point::new(-4.0, 8.0),
            1.7,
            Point::new(2.5, 2.0),
            1.4,
            35.0,
            false,
            super::super::VisualStyle3D::Shaded,
            None,
        )
        .unwrap();
        p.comfort.solar.hour = 10.5;
        let scene = Scene3D::build(&p, DisciplineFilter3D::Architecture);
        let cam = Camera3D::fit_bounds(scene.bounds, Projection3D::default());

        let buf = raytrace_still(
            &scene,
            &cam,
            RaytraceOptions {
                width: 96,
                height: 64,
                samples_per_pixel: 1,
                ao_rays: 2,
                max_bounces: 1,
                ..Default::default()
            },
        );
        assert_eq!(buf.rgba.len(), 96 * 64 * 4);
        assert!(buf.rays_cast >= 96 * 64);
        let png = buf.to_png_bytes().unwrap();
        assert_eq!(&png[0..4], b"\x89PNG");

        // Tone mapping modes map HDR highlights into [0, 1].
        for mode in ToneMapMode::ALL {
            let mapped = mode.map_rgb([2.5, 1.0, 0.2], 1.2);
            assert!(mapped.iter().all(|v| (0.0..=1.0).contains(v)));
        }

        // Batch camera render writes valid PNGs to disk.
        let out_dir = std::env::temp_dir().join("trazo-batch-render-test-47");
        let _ = std::fs::remove_dir_all(&out_dir);
        let files =
            batch_render_cameras(&p, DisciplineFilter3D::Architecture, &out_dir, 96, 64, true)
                .unwrap();
        assert_eq!(files.len(), 1);
        let bytes = std::fs::read(&files[0]).unwrap();
        assert_eq!(&bytes[0..4], b"\x89PNG");
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}
