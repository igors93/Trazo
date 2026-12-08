// Native 3D 5-Pass WGPU Shader Suite (T-33, T-34):
// Pass 1: Opaque geometry + GPU-instanced boxes -> offscreen color + G-buffer (plane_id, depth)
// Pass 2: Translucent geometry (glass, curtain panels, masses) -> alpha blend with depth test
// Pass 3: Screen-space post-processing -> plane_id crease edges, depth silhouettes, SSAO -> egui target
// Pass 4: Level lines, axes & wireframe
// Pass 5: Interactive 3D work-plane grid

struct SceneUniforms {
    view_proj: mat4x4<f32>,
    light_view_proj: mat4x4<f32>, // Directional sun orthographic shadow matrix (4.7)
    camera_eye: vec4<f32>,        // .xyz = camera eye, .w = exposure
    sun_dir: vec4<f32>,           // .xyz = unit sun dir, .w = sun intensity
    sun_color: vec4<f32>,         // .xyz = physical sun RGB, .w = active point light count
    sky_zenith: vec4<f32>,        // .xyz = sky zenith RGB
    sky_horizon: vec4<f32>,       // .xyz = sky horizon RGB
    ground_color: vec4<f32>,      // .xyz = warm ground bounce RGB
    clip_min: vec4<f32>,          // .w > 0.5 enables Section Box clipping
    clip_max: vec4<f32>,
    flags: vec4<u32>,             // x=style, y=silhouettes, z=ao, w=linear_target
    inv_size: vec4<f32>,          // x=1/w, y=1/h, z=shadows_enabled, w=tone_map_mode
    point_pos: array<vec4<f32>, 8>, // .xyz = world pos, .w = range_m
    point_col: array<vec4<f32>, 8>, // .xyz = RGB tint, .w = intensity
};

@group(0) @binding(0) var<uniform> u_scene: SceneUniforms;
@group(1) @binding(3) var t_shadow: texture_depth_2d;
@group(1) @binding(4) var s_shadow: sampler_comparison;

struct OpaqueIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) plane_id: u32,
    @location(5) material_id: u32,
};

struct InstanceIn {
    @location(6) col0: vec4<f32>,
    @location(7) col1: vec4<f32>,
    @location(8) col2: vec4<f32>,
    @location(9) col3: vec4<f32>,
    @location(10) inst_color: vec4<f32>,
    @location(11) plane_offset: u32,
    @location(12) material_id: u32,
};

struct SurfOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) @interpolate(flat) plane_id: u32,
    @location(5) @interpolate(flat) material_id: u32,
};

struct GBufferOut {
    @location(0) color: vec4<f32>,
    @location(1) gbuf: vec4<f32>, // r=plane_id, g=depth, b=nx, a=nz
};

fn pbr_params(material_id: u32) -> vec3<f32> {
    // Returns (roughness, metallic, ior)
    if material_id == 1u {
        return vec3<f32>(0.86, 0.0, 1.50); // brick / masonry / plaster
    } else if material_id == 2u {
        return vec3<f32>(0.56, 0.0, 1.48); // satin wood
    } else if material_id == 3u {
        return vec3<f32>(0.28, 0.0, 1.54); // porcelain / polished tile
    } else if material_id == 4u {
        return vec3<f32>(0.68, 0.0, 1.52); // ceramic roof tile
    } else if material_id == 5u {
        return vec3<f32>(0.82, 0.0, 1.50); // architectural concrete
    } else if material_id == 6u {
        return vec3<f32>(0.32, 0.88, 1.50); // brushed steel / aluminum
    }
    return vec3<f32>(0.42, 0.0, 1.52); // smooth paint / glazing
}

fn eval_pbr_light(
    n: vec3<f32>,
    v: vec3<f32>,
    l: vec3<f32>,
    albedo: vec3<f32>,
    f0: vec3<f32>,
    rough: f32,
    metal: f32,
    light_col: vec3<f32>,
    strength: f32,
) -> vec3<f32> {
    let ndotl = max(dot(n, l), 0.0);
    if ndotl <= 0.0 || strength <= 0.0 {
        return vec3<f32>(0.0);
    }
    let ndotv = max(abs(dot(n, v)), 0.001);
    let h = normalize(l + v);
    let ndoth = max(dot(n, h), 0.0);
    let hdotv = max(dot(h, v), 0.0);
    let a = rough * rough;
    let a2 = a * a;
    let denom = ndoth * ndoth * (a2 - 1.0) + 1.0;
    let d = a2 / max(3.14159265 * denom * denom, 1e-5);
    let k = (rough + 1.0) * (rough + 1.0) * 0.125;
    let g = (ndotv / (ndotv * (1.0 - k) + k)) * (ndotl / (ndotl * (1.0 - k) + k));
    let fres = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - hdotv, 5.0);
    let spec = min((d * g * fres) / max(4.0 * ndotv * ndotl, 0.004), vec3<f32>(2.5));
    let kd = (vec3<f32>(1.0) - fres) * (1.0 - metal);
    let diff = kd * albedo / 3.14159265;
    return (diff + spec) * light_col * strength * ndotl;
}

fn sample_sun_shadow(world_pos: vec3<f32>, n: vec3<f32>) -> f32 {
    if u_scene.inv_size.z < 0.5 {
        return 1.0;
    }
    let biased = world_pos + n * 0.04;
    let light_clip = u_scene.light_view_proj * vec4<f32>(biased, 1.0);
    let ndc = light_clip.xyz / max(light_clip.w, 1e-5);
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let in_bounds = uv.x >= 0.002 && uv.x <= 0.998 && uv.y >= 0.002 && uv.y <= 0.998 && ndc.z >= 0.0 && ndc.z <= 1.0;
    let texel = 1.0 / 1024.0;
    let ref_depth = clamp(ndc.z - 0.0025, 0.0, 1.0);
    var sum = 0.0;
    for (var ox = -1; ox <= 1; ox = ox + 1) {
        for (var oy = -1; oy <= 1; oy = oy + 1) {
            let off = vec2<f32>(f32(ox), f32(oy)) * texel;
            sum = sum + textureSampleCompare(t_shadow, s_shadow, clamp(uv + off, vec2<f32>(0.0), vec2<f32>(1.0)), ref_depth);
        }
    }
    return select(1.0, sum / 9.0, in_bounds);
}

fn shade_surface(in: SurfOut) -> vec4<f32> {
    var base = in.color.rgb;
    var bump = 0.0;
    // Metric procedural surface pattern & subtle normal micro-bump by material_id.
    if in.material_id == 1u {
        let row = floor(in.uv.y * 5.0);
        let brick = fract(in.uv.x * 2.5 + 0.5 * (row - 2.0 * floor(row * 0.5)));
        let mortar = step(0.94, brick) + step(0.90, fract(in.uv.y * 5.0));
        let m = clamp(mortar, 0.0, 1.0);
        base = mix(base, base * 0.90, m * 0.35);
        bump = -m * 0.14;
    } else if in.material_id == 2u {
        let grain = sin(in.uv.x * 28.0 + sin(in.uv.y * 6.0) * 1.8) * 0.5 + 0.5;
        base = base * (0.92 + 0.12 * grain);
        bump = (grain - 0.5) * 0.08;
    } else if in.material_id == 3u {
        let gx = step(0.95, fract(in.uv.x * 1.66));
        let gy = step(0.95, fract(in.uv.y * 1.66));
        let g = clamp(gx + gy, 0.0, 1.0);
        base = mix(base, base * 0.85, g * 0.45);
        bump = -g * 0.10;
    } else if in.material_id == 4u {
        let wave = sin(in.uv.x * 24.0) * 0.5 + 0.5;
        base = base * (0.88 + 0.18 * wave);
        bump = (wave - 0.5) * 0.18;
    } else if in.material_id == 5u {
        let seam_x = step(0.97, fract(in.uv.x * 0.83));
        let seam_y = step(0.97, fract(in.uv.y * 0.83));
        let grain = sin(in.uv.x * 17.0 + in.uv.y * 13.0) * 0.03;
        base = mix(base * (1.0 + grain), base * 0.86, clamp(seam_x + seam_y, 0.0, 1.0) * 0.35);
        bump = grain * 1.2;
    }

    let style = u_scene.flags.x;
    if style == 1u {
        return vec4<f32>(0.97, 0.98, 0.99, in.color.a);
    }
    if style == 3u {
        return vec4<f32>(base, in.color.a);
    }

    let pbr = pbr_params(in.material_id);
    let rough = pbr.x;
    let metal = pbr.y;
    let ior = pbr.z;
    let n = normalize(in.normal + vec3<f32>(bump * 0.25, -bump * 0.20, bump * 0.15));
    let v = normalize(u_scene.camera_eye.xyz - in.world_pos);
    let f0_d = pow((ior - 1.0) / (ior + 1.0), 2.0);
    let f0 = mix(vec3<f32>(f0_d), base, metal);

    // Physical hemisphere ambient sky-to-ground illumination.
    let hemi = clamp(0.5 + 0.5 * n.z, 0.0, 1.0);
    let sky_amb = mix(u_scene.ground_color.rgb, u_scene.sky_horizon.rgb, hemi);
    var rgb = base * (1.0 - 0.65 * metal) * sky_amb * 0.52;

    // Physical directional sunlight modulated by 3×3 PCF GPU shadow map (4.7).
    let sun = normalize(u_scene.sun_dir.xyz);
    let sun_vis = sample_sun_shadow(in.world_pos, n);
    rgb = rgb + eval_pbr_light(
        n,
        v,
        sun,
        base,
        f0,
        rough,
        metal,
        u_scene.sun_color.rgb,
        u_scene.sun_dir.w * 2.2 * sun_vis,
    );

    // Interior artificial point lights from `electrical/lighting.rs` & fixtures.
    let light_count = min(u32(max(u_scene.sun_color.w, 0.0)), 8u);
    for (var i = 0u; i < light_count; i = i + 1u) {
        let pl_pos = u_scene.point_pos[i];
        let pl_col = u_scene.point_col[i];
        let to_l = pl_pos.xyz - in.world_pos;
        let dist = length(to_l);
        if dist > 0.02 && dist < pl_pos.w {
            let ratio = dist / pl_pos.w;
            let win = max(1.0 - ratio * ratio, 0.0);
            let atten = (win * win) / (0.65 + dist * dist * 0.35);
            rgb = rgb + eval_pbr_light(
                n,
                v,
                to_l / dist,
                base,
                f0,
                rough,
                metal,
                pl_col.rgb,
                pl_col.w * 3.0 * atten,
            );
        }
    }

    // View-dependent Fresnel opacity boost on architectural glazing.
    var alpha = in.color.a;
    if alpha < 0.95 {
        let fres_glass = f0_d + (1.0 - f0_d) * pow(1.0 - abs(dot(n, v)), 4.0);
        alpha = clamp(alpha + fres_glass * 0.45, alpha, 0.92);
        rgb = mix(rgb, u_scene.sky_zenith.rgb * 1.1, fres_glass * 0.55);
    }

    // Exposure + selectable tone mapping (0=ACES Filmic, 1=Reinhard, 2=Linear) (4.7).
    let exp = clamp(u_scene.camera_eye.w, 0.3, 3.0);
    let x = max(rgb * exp, vec3<f32>(0.0));
    let tm = u_scene.inv_size.w;
    var mapped: vec3<f32>;
    if tm > 1.5 {
        mapped = clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
    } else if tm > 0.5 {
        mapped = clamp(x / (vec3<f32>(1.0) + x), vec3<f32>(0.0), vec3<f32>(1.0));
    } else {
        mapped = clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return vec4<f32>(mapped, alpha);
}

// Pass 0: Directional shadow-map depth-only vertex shaders (4.7).
@vertex
fn vs_shadow_opaque(v: OpaqueIn) -> @builtin(position) vec4<f32> {
    return u_scene.light_view_proj * vec4<f32>(v.pos, 1.0);
}

@vertex
fn vs_shadow_instanced(v: OpaqueIn, inst: InstanceIn) -> @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(inst.col0, inst.col1, inst.col2, inst.col3);
    let wp = (model * vec4<f32>(v.pos, 1.0)).xyz;
    return u_scene.light_view_proj * vec4<f32>(wp, 1.0);
}

fn check_section_box(world_pos: vec3<f32>) -> bool {
    if u_scene.clip_min.w < 0.5 {
        return true;
    }
    // Small epsilon prevents interpolation drift from discarding cut-cap quads
    // that sit exactly on the section-box boundary planes.
    let eps = vec3<f32>(1.5e-3);
    return all(world_pos >= u_scene.clip_min.xyz - eps)
        && all(world_pos <= u_scene.clip_max.xyz + eps);
}

@vertex
fn vs_opaque(v: OpaqueIn) -> SurfOut {
    var out: SurfOut;
    out.clip_pos = u_scene.view_proj * vec4<f32>(v.pos, 1.0);
    out.world_pos = v.pos;
    out.normal = v.normal;
    out.uv = v.uv;
    out.color = v.color;
    out.plane_id = v.plane_id;
    out.material_id = v.material_id;
    return out;
}

@vertex
fn vs_instanced(v: OpaqueIn, inst: InstanceIn) -> SurfOut {
    let model = mat4x4<f32>(inst.col0, inst.col1, inst.col2, inst.col3);
    let wp = (model * vec4<f32>(v.pos, 1.0)).xyz;
    let wn = normalize((model * vec4<f32>(v.normal, 0.0)).xyz);
    var out: SurfOut;
    out.clip_pos = u_scene.view_proj * vec4<f32>(wp, 1.0);
    out.world_pos = wp;
    out.normal = wn;
    out.uv = v.uv;
    out.color = inst.inst_color;
    out.plane_id = inst.plane_offset + v.plane_id;
    out.material_id = inst.material_id;
    return out;
}

@fragment
fn fs_opaque_gbuffer(in: SurfOut) -> GBufferOut {
    if !check_section_box(in.world_pos) {
        discard;
    }
    var out: GBufferOut;
    out.color = shade_surface(in);
    let n = normalize(in.normal);
    out.gbuf = vec4<f32>(f32(in.plane_id), in.clip_pos.z, n.x, n.z);
    return out;
}

@fragment
fn fs_translucent(in: SurfOut) -> @location(0) vec4<f32> {
    if !check_section_box(in.world_pos) {
        discard;
    }
    return shade_surface(in);
}

// Pass 4 & Pass 5: 3D lines (level lines, axes, wireframe, work plane).
struct LineIn {
    @location(0) pos: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct LineOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_line(v: LineIn) -> LineOut {
    var out: LineOut;
    out.clip_pos = u_scene.view_proj * vec4<f32>(v.pos, 1.0);
    out.color = v.color;
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    return in.color;
}

// Pass 3: Screen-space composite + plane_id crease/silhouette edge detection + SSAO.
@group(1) @binding(0) var t_color: texture_2d<f32>;
@group(1) @binding(1) var t_gbuf: texture_2d<f32>;
@group(1) @binding(2) var s_post: sampler;

struct PostOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) idx: u32) -> PostOut {
    let x = f32((idx << 1u) & 2u);
    let y = f32(idx & 2u);
    var out: PostOut;
    out.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

fn linear_from_srgb(c: vec3<f32>) -> vec3<f32> {
    let cutoff = c < vec3<f32>(0.04045);
    let lo = c / vec3<f32>(12.92);
    let hi = pow((c + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(hi, lo, cutoff);
}

@fragment
fn fs_composite_post(in: PostOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.pos.xy);
    let dims = vec2<i32>(textureDimensions(t_color));
    let uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let c_px = clamp(vec2<i32>(uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
    var col = textureLoad(t_color, c_px, 0);
    let g0 = textureLoad(t_gbuf, c_px, 0);

    // Background sky-to-paper gradient where no opaque surface was rasterized.
    // Translucent glass or line overlays drawn onto transparent black already
    // store premultiplied `src.rgb * src.a`, so composite them over the sky.
    if g0.r < 0.5 {
        let sky = mix(u_scene.sky_zenith.rgb, u_scene.sky_horizon.rgb, uv.y);
        let comp = select(
            clamp(col.rgb + sky * (1.0 - col.a), vec3<f32>(0.0), vec3<f32>(1.0)),
            sky,
            col.a < 0.004,
        );
        let out_rgb = select(comp, linear_from_srgb(comp), u_scene.flags.w == 1u);
        return vec4<f32>(out_rgb, 1.0);
    }

    let do_edges = u_scene.flags.y == 1u || u_scene.flags.x == 1u;
    let do_ao = u_scene.flags.z == 1u && u_scene.flags.x == 0u;
    var rgb = col.rgb;

    if g0.r > 0.5 && (do_edges || do_ao) {
        let offsets = array<vec2<i32>, 4>(
            vec2<i32>(-1, 0),
            vec2<i32>(1, 0),
            vec2<i32>(0, -1),
            vec2<i32>(0, 1),
        );
        var silhouette = false;
        var crease = false;
        var occ = 0.0;
        for (var i = 0; i < 4; i = i + 1) {
            let np = clamp(c_px + offsets[i], vec2<i32>(0), dims - vec2<i32>(1));
            let gn = textureLoad(t_gbuf, np, 0);
            if do_edges {
                if gn.r < 0.5 || abs(gn.g - g0.g) > 0.014 {
                    silhouette = true;
                } else if abs(gn.r - g0.r) > 0.5 {
                    crease = true;
                }
            }
            if do_ao && gn.r > 0.5 {
                let dz = g0.g - gn.g;
                if dz > 0.0005 && dz < 0.020 {
                    occ = occ + 1.0;
                }
            }
        }
        if silhouette {
            rgb = rgb * 0.34;
        } else if crease {
            rgb = rgb * 0.68;
        } else if do_ao && occ > 0.0 {
            rgb = rgb * (1.0 - occ * 0.065);
        }
    }

    let _unused_px = px;
    let _unused_s = s_post;
    let out_rgb = select(rgb, linear_from_srgb(rgb), u_scene.flags.w == 1u);
    return vec4<f32>(out_rgb, 1.0);
}
