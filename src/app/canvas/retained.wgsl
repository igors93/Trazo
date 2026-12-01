// Retained 2D canvas GPU shaders (T-31):
// 1. `vs_main` / `fs_main_*`: exact egui-compatible tessellated triangles kept in GPU buffers
//    (idle frames = single draw call, pan = uniform update only).
// 2. `vs_motion` / `fs_motion_*`: Sharp Zoom shader expanding line quads in screen pixels
//    with 1 px analytical anti-aliasing so continuous zooming stays razor sharp.

struct VertexOutput {
    @location(0) color: vec4<f32>,
    @builtin(position) position: vec4<f32>,
};

struct Locals {
    screen_size: vec2<f32>,
    dithering: u32,
    k: f32,
    moved: vec2<f32>,
    pixels_per_point: f32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> r_locals: Locals;

fn interleaved_gradient_noise(n: vec2<f32>) -> f32 {
    let f = 0.06711056 * n.x + 0.00583715 * n.y;
    return fract(52.9829189 * fract(f));
}

fn dither_interleaved(rgb: vec3<f32>, levels: f32, frag_coord: vec4<f32>) -> vec3<f32> {
    var noise = interleaved_gradient_noise(frag_coord.xy);
    noise = (noise - 0.5) * 0.95;
    return rgb + noise / (levels - 1.0);
}

fn linear_from_gamma_rgb(srgb: vec3<f32>) -> vec3<f32> {
    let cutoff = srgb < vec3<f32>(0.04045);
    let lower = srgb / vec3<f32>(12.92);
    let higher = pow((srgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

fn unpack_color(color: u32) -> vec4<f32> {
    return vec4<f32>(
        f32(color & 255u),
        f32((color >> 8u) & 255u),
        f32((color >> 16u) & 255u),
        f32((color >> 24u) & 255u),
    ) / 255.0;
}

@vertex
fn vs_main(@location(0) a_pos: vec2<f32>, @location(2) a_color: u32) -> VertexOutput {
    var out: VertexOutput;
    out.color = unpack_color(a_color);
    let at = a_pos * r_locals.k + r_locals.moved;
    out.position = vec4<f32>(
        2.0 * at.x / r_locals.screen_size.x - 1.0,
        1.0 - 2.0 * at.y / r_locals.screen_size.y,
        0.0,
        1.0,
    );
    return out;
}

@fragment
fn fs_main_linear_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    var c = in.color;
    if r_locals.dithering == 1u {
        c = vec4<f32>(dither_interleaved(c.rgb, 256.0, in.position), c.a);
    }
    return vec4<f32>(linear_from_gamma_rgb(c.rgb), c.a);
}

@fragment
fn fs_main_gamma_framebuffer(in: VertexOutput) -> @location(0) vec4<f32> {
    var c = in.color;
    if r_locals.dithering == 1u {
        c = vec4<f32>(dither_interleaved(c.rgb, 256.0, in.position), c.a);
    }
    return c;
}

// Sharp Zoom pass (motion.rs): segments expand in constant screen pixels with 1 px AA.
struct MotionOutput {
    @location(0) color: vec4<f32>,
    @location(1) across: f32,
    @location(2) half: f32,
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_motion(
    @location(0) a_pos: vec2<f32>,
    @location(1) a_out: vec2<f32>,
    @location(2) a_half: f32,
    @location(3) a_color: u32,
) -> MotionOutput {
    var out: MotionOutput;
    out.color = unpack_color(a_color);
    let fade = 1.0 / r_locals.pixels_per_point;
    let half = abs(a_half);
    let reach = select(half + fade, 0.0, a_half == 0.0);
    let at = a_pos * r_locals.k + r_locals.moved + a_out * reach;
    out.across = reach * sign(a_half);
    out.half = select(half, -1.0, a_half == 0.0);
    out.position = vec4<f32>(
        2.0 * at.x / r_locals.screen_size.x - 1.0,
        1.0 - 2.0 * at.y / r_locals.screen_size.y,
        0.0,
        1.0,
    );
    return out;
}

fn motion_cover(in: MotionOutput) -> f32 {
    if in.half < 0.0 {
        return 1.0;
    }
    let ppp = r_locals.pixels_per_point;
    return clamp((in.half - abs(in.across)) * ppp + 0.5, 0.0, 1.0);
}

@fragment
fn fs_motion_linear_framebuffer(in: MotionOutput) -> @location(0) vec4<f32> {
    var c = in.color * motion_cover(in);
    if c.a <= 0.0001 {
        discard;
    }
    if r_locals.dithering == 1u {
        let dithered = clamp(dither_interleaved(c.rgb, 256.0, in.position), vec3<f32>(0.0), vec3<f32>(c.a));
        c = vec4<f32>(dithered, c.a);
    }
    return vec4<f32>(linear_from_gamma_rgb(c.rgb), c.a);
}

@fragment
fn fs_motion_gamma_framebuffer(in: MotionOutput) -> @location(0) vec4<f32> {
    var c = in.color * motion_cover(in);
    if c.a <= 0.0001 {
        discard;
    }
    if r_locals.dithering == 1u {
        let dithered = clamp(dither_interleaved(c.rgb, 256.0, in.position), vec3<f32>(0.0), vec3<f32>(c.a));
        c = vec4<f32>(dithered, c.a);
    }
    return c;
}
