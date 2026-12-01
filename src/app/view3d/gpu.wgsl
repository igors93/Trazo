// Native 3D 5-Pass WGPU Shader Suite (T-33, T-34):
// Pass 1: Opaque geometry + GPU-instanced boxes -> offscreen color + G-buffer (plane_id, depth)
// Pass 2: Translucent geometry (glass, curtain panels, masses) -> alpha blend with depth test
// Pass 3: Screen-space post-processing -> plane_id crease edges, depth silhouettes, SSAO -> egui target
// Pass 4: Level lines, axes & wireframe
// Pass 5: Interactive 3D work-plane grid

struct SceneUniforms {
    view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    clip_min: vec4<f32>, // .w > 0.5 enables Section Box clipping
    clip_max: vec4<f32>,
    flags: vec4<u32>,    // x=style, y=silhouettes, z=ao, w=linear_target
    inv_size: vec4<f32>, // x=1/w, y=1/h
};

@group(0) @binding(0) var<uniform> u_scene: SceneUniforms;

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

fn shade_surface(in: SurfOut) -> vec4<f32> {
    var base = in.color.rgb;
    // Subtle metric procedural surface pattern by material_id (brick/wood/tile/roof/concrete).
    if in.material_id == 1u {
        let row = floor(in.uv.y * 5.0);
        let brick = fract(in.uv.x * 2.5 + 0.5 * (row - 2.0 * floor(row * 0.5)));
        let mortar = step(0.94, brick) + step(0.90, fract(in.uv.y * 5.0));
        base = mix(base, base * 0.90, clamp(mortar, 0.0, 1.0) * 0.35);
    } else if in.material_id == 2u {
        let grain = sin(in.uv.x * 28.0 + sin(in.uv.y * 6.0) * 1.8) * 0.5 + 0.5;
        base = base * (0.92 + 0.12 * grain);
    } else if in.material_id == 3u {
        let gx = step(0.95, fract(in.uv.x * 1.66));
        let gy = step(0.95, fract(in.uv.y * 1.66));
        base = mix(base, base * 0.85, clamp(gx + gy, 0.0, 1.0) * 0.45);
    } else if in.material_id == 4u {
        let wave = sin(in.uv.x * 24.0) * 0.5 + 0.5;
        base = base * (0.88 + 0.18 * wave);
    } else if in.material_id == 5u {
        let seam_x = step(0.97, fract(in.uv.x * 0.83));
        let seam_y = step(0.97, fract(in.uv.y * 0.83));
        let grain = sin(in.uv.x * 17.0 + in.uv.y * 13.0) * 0.03;
        base = mix(base * (1.0 + grain), base * 0.86, clamp(seam_x + seam_y, 0.0, 1.0) * 0.35);
    }

    let style = u_scene.flags.x;
    if style == 1u {
        return vec4<f32>(0.97, 0.98, 0.99, in.color.a);
    }
    if style == 3u {
        return vec4<f32>(base, in.color.a);
    }
    let n = normalize(in.normal);
    let sun = normalize(u_scene.sun_dir.xyz);
    let ndotl = abs(dot(n, sun));
    let hemi = 0.5 + 0.5 * n.z;
    let k = clamp(0.46 + 0.40 * ndotl + 0.14 * hemi, 0.30, 1.05);
    return vec4<f32>(min(base * k, vec3<f32>(1.0)), in.color.a);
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
        let sky = mix(vec3<f32>(0.91, 0.94, 0.98), vec3<f32>(0.99, 0.995, 1.0), uv.y);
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
