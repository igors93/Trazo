//! Physically based PBR shading, solar/sky atmosphere, and interior artificial
//! lighting for Trazo 3D views (4.5).
//!
//! - Sun direction & altitude come directly from [`crate::domain::comfort::solar`]
//!   (site latitude/longitude, true north, month, day, and solar hour).
//! - Interior artificial point lights come from placed electrical luminaires
//!   (`FixtureKind::CeilingLight`, `FixtureKind::WallLight`) and room targets
//!   from [`crate::domain::electrical::lighting`].
//! - Shared Cook-Torrance GGX microfacet PBR math guarantees parity between
//!   the `wgpu` shader (`gpu.wgsl`), CPU software rasterizer, and BVH ray-tracer.

use serde::{Deserialize, Serialize};

use super::{Vec3, textures::PbrProperties};
use crate::domain::{
    comfort::solar::{self, true_azimuth_to_plan_dir},
    fixtures::FixtureKind,
    model::Project,
};

/// Maximum interior point lights uploaded to the real-time GPU uniform buffer.
pub const MAX_GPU_POINT_LIGHTS: usize = 8;

/// An artificial interior point light derived from luminaires or room lighting targets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PointLight3D {
    pub position: Vec3,
    /// Linear RGB color tint derived from correlated color temperature (Kelvin).
    pub color: [f32; 3],
    /// Relative luminous intensity multiplier (`0.2..=3.0`).
    pub intensity: f32,
    /// Effective illumination radius, metres (`2.5..=14.0`).
    pub range_m: f32,
    /// Correlated color temperature (e.g. 2700K warm, 4000K neutral, 6500K cool).
    pub kelvin: u32,
}

/// Complete physical lighting environment (sun + sky + interior luminaires) for a 3D scene.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LightingEnv3D {
    /// Unit vector pointing *toward* the sun in Trazo 3D coordinates (+X east-plan, +Y north-plan, +Z up).
    pub sun_dir: Vec3,
    pub sun_altitude_deg: f32,
    pub sun_azimuth_deg: f32,
    /// Linear RGB sun radiance tint (warm at low altitude, crisp daylight at noon).
    pub sun_color: [f32; 3],
    /// Direct sun intensity (`0.0` at night, up to `1.15` at high sun).
    pub sun_intensity: f32,
    /// Upper hemisphere sky zenith RGB.
    pub sky_zenith: [f32; 3],
    /// Horizon / lower sky RGB.
    pub sky_horizon: [f32; 3],
    /// Warm ground bounce albedo RGB.
    pub ground_color: [f32; 3],
    /// Whether artificial interior point lights are switched on.
    pub interior_lights_on: bool,
    /// Exposure multiplier (`0.4..=2.5`, default `1.0`).
    pub exposure: f32,
    /// Active interior point lights synced from `fixtures` & `electrical/lighting.rs`.
    pub point_lights: Vec<PointLight3D>,
}

impl Default for LightingEnv3D {
    fn default() -> Self {
        Self {
            sun_dir: Vec3::new(0.45, -0.55, 0.70).normalized(),
            sun_altitude_deg: 44.0,
            sun_azimuth_deg: 45.0,
            sun_color: [1.0, 0.96, 0.90],
            sun_intensity: 0.95,
            sky_zenith: [0.64, 0.78, 0.96],
            sky_horizon: [0.92, 0.95, 0.99],
            ground_color: [0.48, 0.46, 0.43],
            interior_lights_on: true,
            exposure: 1.0,
            point_lights: Vec::new(),
        }
    }
}

/// Approximate blackbody RGB tint (normalized to `[0, 1]`) for correlated color
/// temperature `kelvin` (`2000K..=9000K`).
pub fn kelvin_to_rgb(kelvin: u32) -> [f32; 3] {
    let t = (kelvin.clamp(2000, 9000) as f32) / 100.0;
    let r = if t <= 66.0 {
        1.0
    } else {
        (1.292_936 * (t - 60.0).powf(-0.133_205)).clamp(0.0, 1.0)
    };
    let g = if t <= 66.0 {
        (0.390_082 * t.ln() - 0.631_841).clamp(0.0, 1.0)
    } else {
        (1.129_891 * (t - 60.0).powf(-0.075_515)).clamp(0.0, 1.0)
    };
    let b = if t >= 66.0 {
        1.0
    } else if t <= 19.0 {
        0.0
    } else {
        (0.543_207 * (t - 10.0).ln() - 1.196_254).clamp(0.0, 1.0)
    };
    [r, g, b]
}

impl LightingEnv3D {
    /// Builds the physical sun/sky + interior lighting environment from `project`.
    pub fn from_project(project: &Project) -> Self {
        let report = solar::solar_study_report(project);
        let alt_deg = report.position.altitude_deg as f32;
        let az_deg = report.position.azimuth_deg as f32;
        let (north_deg, _) = solar::resolve_north_plan_bearing(project);

        // Convert true solar azimuth & altitude into Trazo 3D space (+Z up, plan Y flipped).
        let plan_dir = true_azimuth_to_plan_dir(report.position.azimuth_deg, north_deg);
        let alt_rad = report.position.altitude_deg.to_radians();
        let cos_alt = alt_rad.cos();
        let raw_dir = Vec3::new(
            (plan_dir.x * cos_alt) as f32,
            (-plan_dir.y * cos_alt) as f32,
            alt_rad.sin() as f32,
        );
        let sun_dir = if raw_dir.length() > 1e-3 && alt_deg > 1.0 {
            raw_dir.normalized()
        } else {
            // Subtle moonlight/night zenith fill when sun is below horizon.
            Vec3::new(0.25, -0.35, 0.90).normalized()
        };

        // Physical sun/sky palette keyed by solar altitude.
        let (sun_color, sun_intensity, sky_zenith, sky_horizon, ground_color) = if alt_deg <= 0.0 {
            // Night / dusk
            (
                [0.36, 0.46, 0.72],
                0.18,
                [0.08, 0.12, 0.24],
                [0.18, 0.22, 0.34],
                [0.14, 0.15, 0.18],
            )
        } else if alt_deg < 15.0 {
            // Golden hour (sunrise / sunset)
            let f = (alt_deg / 15.0).clamp(0.0, 1.0);
            (
                [1.0, 0.62 + 0.30 * f, 0.32 + 0.48 * f],
                0.45 + 0.45 * f,
                [0.34 + 0.30 * f, 0.48 + 0.30 * f, 0.76 + 0.20 * f],
                [0.98, 0.76 + 0.18 * f, 0.60 + 0.36 * f],
                [0.38 + 0.10 * f, 0.34 + 0.12 * f, 0.30 + 0.12 * f],
            )
        } else {
            // Clear daylight
            let f = ((alt_deg - 15.0) / 55.0).clamp(0.0, 1.0);
            (
                [1.0, 0.94 + 0.05 * f, 0.84 + 0.14 * f],
                0.90 + 0.20 * f,
                [0.54 + 0.12 * f, 0.72 + 0.10 * f, 0.95],
                [0.90 + 0.06 * f, 0.94 + 0.04 * f, 0.99],
                [0.48, 0.46, 0.43],
            )
        };

        // Collect interior artificial point lights from placed electrical luminaires
        // across all storeys, with room-level fallback from `electrical/lighting.rs`.
        let mut point_lights = Vec::new();
        let active_id = project.floors.active_floor_id;
        let default_h = project.wall_height.max(2.4);

        let mut push_fixture_lights =
            |fixtures: &[crate::domain::fixtures::Fixture], elev: f64, ceil_h: f64| {
                for fix in fixtures {
                    let is_ceil = fix.kind == FixtureKind::CeilingLight;
                    let is_wall = fix.kind == FixtureKind::WallLight;
                    if !is_ceil && !is_wall {
                        continue;
                    }
                    let mount_z = if is_ceil {
                        elev + (ceil_h - 0.14).max(1.8)
                    } else {
                        elev + fix
                            .electrical
                            .map(|e| e.height_m)
                            .filter(|&h| h > 0.4)
                            .unwrap_or(2.10)
                    };
                    let power_va = fix
                        .electrical
                        .map(|e| e.power_va)
                        .filter(|&va| va > 1.0)
                        .unwrap_or(if is_ceil { 100.0 } else { 60.0 });
                    let kelvin = if is_wall { 3000 } else { 4000 };
                    let intensity = ((power_va / 100.0).sqrt() as f32).clamp(0.45, 2.2);
                    let range_m = (4.0 + (power_va / 40.0) as f32).clamp(4.0, 11.0);
                    point_lights.push(PointLight3D {
                        position: Vec3::from_plan(fix.center, mount_z),
                        color: kelvin_to_rgb(kelvin),
                        intensity,
                        range_m,
                        kelvin,
                    });
                }
            };

        if project.floors.levels.is_empty() {
            push_fixture_lights(&project.fixtures, 0.0, default_h);
        } else {
            for lvl in &project.floors.levels {
                let fixtures = if Some(lvl.id) == active_id {
                    project.fixtures.as_slice()
                } else {
                    lvl.data.fixtures.as_slice()
                };
                push_fixture_lights(fixtures, lvl.elevation_m, lvl.ceiling_height_m.max(2.0));
            }
        }

        // If no manual luminaires are placed yet, derive ambient room fixtures
        // from `electrical/lighting.rs` so interior rooms are illuminated accurately.
        if point_lights.is_empty() {
            let lrep = crate::domain::electrical::lighting::lighting_report(project);
            let active_elev = project.active_floor().map_or(0.0, |f| f.elevation_m);
            for rl in &lrep.rooms {
                if let Some(room) = project.rooms.iter().find(|r| r.id == rl.room_id)
                    && let Some(poly) = project.room_polygon(room)
                    && !poly.is_empty()
                {
                    let cx = poly.iter().map(|p| p.x).sum::<f64>() / poly.len() as f64;
                    let cy = poly.iter().map(|p| p.y).sum::<f64>() / poly.len() as f64;
                    let intensity = ((rl.target_lux / 250.0).sqrt() as f32).clamp(0.5, 1.6);
                    let kelvin = if rl.target_lux >= 300.0 { 4000 } else { 3000 };
                    point_lights.push(PointLight3D {
                        position: Vec3::from_plan(
                            crate::domain::geometry::Point::new(cx, cy),
                            active_elev + (default_h - 0.18).max(1.8),
                        ),
                        color: kelvin_to_rgb(kelvin),
                        intensity,
                        range_m: (rl.area_m2.sqrt() as f32 * 1.35).clamp(4.0, 10.0),
                        kelvin,
                    });
                }
            }
        }

        Self {
            sun_dir,
            sun_altitude_deg: alt_deg,
            sun_azimuth_deg: az_deg,
            sun_color,
            sun_intensity,
            sky_zenith,
            sky_horizon,
            ground_color,
            interior_lights_on: true,
            exposure: 1.0,
            point_lights,
        }
    }
}

/// Evaluates physically based Cook-Torrance GGX PBR direct + hemisphere + point-light
/// radiance on CPU (shared by CPU rasterizer and BVH ray-tracer for GPU parity).
#[allow(clippy::too_many_arguments)]
pub fn shade_pbr_cpu(
    world_pos: Vec3,
    normal: Vec3,
    view_dir: Vec3,
    albedo: [f32; 3],
    pbr: PbrProperties,
    env: &LightingEnv3D,
    sun_shadow: f32,
    ao: f32,
) -> [f32; 3] {
    let n = normal.normalized();
    let v = view_dir.normalized();
    let ndotv = n.dot(v).abs().max(0.001);
    let rough = pbr.roughness.clamp(0.06, 1.0);
    let metal = pbr.metallic.clamp(0.0, 1.0);
    let a = rough * rough;
    let a2 = a * a;

    // Base reflectance F0: dielectric from IOR, metals tinted by albedo.
    let f0_dielectric = ((pbr.ior - 1.0) / (pbr.ior + 1.0))
        .powi(2)
        .clamp(0.02, 0.16);
    let f0 = [
        f0_dielectric * (1.0 - metal) + albedo[0] * metal,
        f0_dielectric * (1.0 - metal) + albedo[1] * metal,
        f0_dielectric * (1.0 - metal) + albedo[2] * metal,
    ];

    let eval_light = |l: Vec3, light_col: [f32; 3], strength: f32| -> [f32; 3] {
        let ndotl = n.dot(l).max(0.0);
        if ndotl <= 0.0 || strength <= 0.0 {
            return [0.0; 3];
        }
        let h = l.add(v).normalized();
        let ndoth = n.dot(h).max(0.0);
        let hdotv = h.dot(v).max(0.0);

        // GGX normal distribution.
        let denom = ndoth * ndoth * (a2 - 1.0) + 1.0;
        let d = a2 / (std::f32::consts::PI * denom * denom).max(1e-5);
        // Schlick-GGX geometry term.
        let k = (rough + 1.0) * (rough + 1.0) * 0.125;
        let g = (ndotv / (ndotv * (1.0 - k) + k)) * (ndotl / (ndotl * (1.0 - k) + k));
        // Fresnel-Schlick.
        let fres_pow = (1.0 - hdotv).powi(5);
        let mut out = [0.0; 3];
        for c in 0..3 {
            let f = f0[c] + (1.0 - f0[c]) * fres_pow;
            let spec = (d * g * f) / (4.0 * ndotv * ndotl).max(0.004);
            let kd = (1.0 - f) * (1.0 - metal);
            let diff = kd * albedo[c] / std::f32::consts::PI;
            out[c] = (diff + spec.min(2.5)) * light_col[c] * strength * ndotl;
        }
        out
    };

    // Hemisphere ambient sky-to-ground illumination.
    let hemi = (0.5 + 0.5 * n.z).clamp(0.0, 1.0);
    let mut rgb = [0.0f32; 3];
    for c in 0..3 {
        let sky = env.ground_color[c] * (1.0 - hemi) + env.sky_horizon[c] * hemi;
        let amb = albedo[c] * (1.0 - 0.65 * metal) * sky * 0.52 * ao;
        rgb[c] = amb + albedo[c] * pbr.emissive;
    }

    // Directional physical sun contribution (modulated by shadow visibility).
    if sun_shadow > 0.0 {
        let sun = eval_light(
            env.sun_dir,
            env.sun_color,
            env.sun_intensity * 2.2 * sun_shadow,
        );
        for c in 0..3 {
            rgb[c] += sun[c];
        }
    }

    // Interior artificial point lights (smooth inverse-square window attenuation).
    if env.interior_lights_on {
        for pl in env.point_lights.iter().take(MAX_GPU_POINT_LIGHTS) {
            let to_l = pl.position.sub(world_pos);
            let dist = to_l.length();
            if dist < 0.02 || dist >= pl.range_m {
                continue;
            }
            let ratio = dist / pl.range_m;
            let window = (1.0 - ratio * ratio).max(0.0).powi(2);
            let atten = window / (0.65 + dist * dist * 0.35);
            let contrib = eval_light(to_l.scale(1.0 / dist), pl.color, pl.intensity * 3.0 * atten);
            for c in 0..3 {
                rgb[c] += contrib[c];
            }
        }
    }

    // Exposure + gentle ACES-like filmic tone mapping to prevent highlight clipping.
    let exp = env.exposure.clamp(0.3, 3.0);
    for c in &mut rgb {
        let x = (*c * exp).max(0.0);
        *c = ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0);
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn lighting_env_syncs_solar_altitude_and_interior_luminaires() {
        let mut p = Project::default();
        p.add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        p.add_fixture(FixtureKind::CeilingLight, Point::new(2.5, 2.0), 0.3, 0.3, 0)
            .unwrap();

        // Midday sun vs sunset sun produce distinct sun directions and warmer sunset tint.
        p.comfort.solar.hour = 12.0;
        let noon = LightingEnv3D::from_project(&p);
        assert!(noon.sun_altitude_deg > 25.0);
        assert!(noon.sun_intensity > 0.8);
        assert_eq!(noon.point_lights.len(), 1);
        assert!(noon.point_lights[0].position.z > 2.2);

        p.comfort.solar.hour = 22.0;
        let night = LightingEnv3D::from_project(&p);
        assert!(night.sun_altitude_deg <= 0.0);
        assert!(night.sun_intensity < 0.25);

        // Warm 2700K has higher red than blue; cool 6500K is near white.
        let warm = kelvin_to_rgb(2700);
        let cool = kelvin_to_rgb(6500);
        assert!(warm[0] > warm[2]);
        assert!(cool[2] > warm[2]);

        // Exterior point: sunlight is clearly brighter than shadow.
        let lit = shade_pbr_cpu(
            Vec3::new(15.0, 15.0, 0.0),
            Vec3::Z,
            Vec3::new(0.0, -1.0, 1.0).normalized(),
            [0.8, 0.8, 0.8],
            PbrProperties::for_material_id(1),
            &noon,
            1.0,
            1.0,
        );
        let shadowed = shade_pbr_cpu(
            Vec3::new(15.0, 15.0, 0.0),
            Vec3::Z,
            Vec3::new(0.0, -1.0, 1.0).normalized(),
            [0.8, 0.8, 0.8],
            PbrProperties::for_material_id(1),
            &noon,
            0.0,
            1.0,
        );
        assert!(
            lit[0] > shadowed[0] + 0.12,
            "lit={lit:?}, shadowed={shadowed:?}"
        );

        // Interior point directly under luminaire: turning interior lights on brightens the floor.
        let mut night_off = night.clone();
        night_off.interior_lights_on = false;
        let interior_on = shade_pbr_cpu(
            Vec3::new(2.5, -2.0, 0.0),
            Vec3::Z,
            Vec3::new(0.0, -1.0, 1.0).normalized(),
            [0.8, 0.8, 0.8],
            PbrProperties::for_material_id(3),
            &night,
            0.0,
            1.0,
        );
        let interior_off = shade_pbr_cpu(
            Vec3::new(2.5, -2.0, 0.0),
            Vec3::Z,
            Vec3::new(0.0, -1.0, 1.0).normalized(),
            [0.8, 0.8, 0.8],
            PbrProperties::for_material_id(3),
            &night_off,
            0.0,
            1.0,
        );
        assert!(
            interior_on[0] > interior_off[0] + 0.08,
            "on={interior_on:?}, off={interior_off:?}"
        );
    }
}
