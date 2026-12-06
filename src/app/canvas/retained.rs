//! GPU-retained 2D plan rendering with `wgpu`, parallel background tessellation
//! (`rayon`), Sharp Zoom shader (`motion.rs`), and in-place vertex retinting
//! for hover/selection changes (T-31).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Vec2, epaint};
use eframe::egui_wgpu::{self, wgpu};
use rayon::prelude::*;

use crate::app::{Selection, theme};
use crate::domain::model::Project;

use super::motion::{self, MotionMesh, pack_color};
use super::view_worker::{Cancel, Latest};
use super::{PaintOptions, ViewTransform};

/// Matches egui's default framebuffer dithering setting.
const DITHERING: bool = true;
/// `epaint::Vertex` stride in bytes (`pos: [f32; 2]`, `uv: [f32; 2]`, `color: Color32` = 20).
const EXACT_STRIDE: u64 = 20;
/// Size of `Locals` uniform buffer in `retained.wgsl` (32 bytes, 16-byte aligned).
const LOCALS_BYTES: u64 = 32;
/// Number of shapes per parallel tessellation chunk.
const CHUNK_SHAPES: usize = 512;

/// A vector shape tagged with its owning domain element (if any) so hover and
/// selection can retint just that element's vertex slice on the GPU.
#[derive(Clone)]
pub(crate) struct TaggedShape {
    pub element: Option<Selection>,
    pub shape: Shape,
}

/// Vertex range belonging to one element in both exact and Sharp Zoom buffers.
#[derive(Clone, Debug)]
pub(crate) struct ElementSpan {
    pub exact_start: usize,
    pub exact_len: usize,
    pub exact_base_colors: Vec<Color32>,
    pub motion_start: usize,
    pub motion_len: usize,
    pub motion_base_colors: Vec<u32>,
}

/// CPU-side tessellated 2D plan ready to upload to GPU buffers.
#[derive(Clone)]
pub(crate) struct BuiltPlanMesh {
    pub baked_view: ViewTransform,
    pub exact: epaint::Mesh,
    pub motion: MotionMesh,
    pub spans: HashMap<Selection, Vec<ElementSpan>>,
    pub build_ms: f64,
}

/// Shared `wgpu` pipelines for exact retained triangles and Sharp Zoom motion.
pub(crate) struct RetainedPipeline {
    device: wgpu::Device,
    queue: wgpu::Queue,
    exact_pipeline: wgpu::RenderPipeline,
    motion_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl RetainedPipeline {
    pub(crate) fn from_render_state(state: &egui_wgpu::RenderState) -> Arc<Self> {
        Arc::new(Self::new(&state.device, &state.queue, state.target_format))
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("retained.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("trazo retained 2d locals layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(LOCALS_BYTES),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("trazo retained 2d pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let exact_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 16,
                shader_location: 2,
            },
        ];
        let motion_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 8,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 16,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 20,
                shader_location: 3,
            },
        ];

        let linear = format.is_srgb();
        let make = |label, vs, fs, stride, attributes: &[wgpu::VertexAttribute]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: stride,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    unclipped_depth: false,
                    conservative: false,
                    cull_mode: None,
                    front_face: wgpu::FrontFace::default(),
                    polygon_mode: wgpu::PolygonMode::default(),
                    strip_index_format: None,
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState {
                    alpha_to_coverage_enabled: false,
                    count: 1,
                    mask: !0,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let exact_pipeline = make(
            "trazo retained 2d exact",
            "vs_main",
            if linear {
                "fs_main_linear_framebuffer"
            } else {
                "fs_main_gamma_framebuffer"
            },
            EXACT_STRIDE,
            &exact_attrs,
        );
        let motion_pipeline = make(
            "trazo retained 2d sharp zoom",
            "vs_motion",
            if linear {
                "fs_motion_linear_framebuffer"
            } else {
                "fs_motion_gamma_framebuffer"
            },
            motion::STRIDE,
            &motion_attrs,
        );

        Self {
            device: device.clone(),
            queue: queue.clone(),
            exact_pipeline,
            motion_pipeline,
            layout,
        }
    }
}

/// GPU-resident buffers for one baked 2D plan snapshot.
pub(crate) struct GpuPlanMesh {
    exact_vertices: wgpu::Buffer,
    exact_indices: wgpu::Buffer,
    exact_count: u32,
    motion_buffers: Option<(wgpu::Buffer, wgpu::Buffer, u32)>,
    locals: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl GpuPlanMesh {
    fn upload(pipeline: &RetainedPipeline, built: &BuiltPlanMesh) -> Option<Self> {
        if built.exact.indices.is_empty() || built.exact.vertices.is_empty() {
            return None;
        }
        let device = &pipeline.device;
        let limit = device.limits().max_buffer_size;
        let v_bytes = (built.exact.vertices.len() as u64).checked_mul(EXACT_STRIDE)?;
        let i_bytes = (built.exact.indices.len() as u64).checked_mul(4)?;
        let exact_count = u32::try_from(built.exact.indices.len()).ok()?;
        if v_bytes.max(i_bytes) > limit {
            return None;
        }

        let make_buf = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        let exact_vertices = make_buf("trazo 2d vertices", v_bytes, wgpu::BufferUsages::VERTEX);
        let exact_indices = make_buf("trazo 2d indices", i_bytes, wgpu::BufferUsages::INDEX);
        pipeline.queue.write_buffer(
            &exact_vertices,
            0,
            bytemuck::cast_slice(&built.exact.vertices),
        );
        pipeline.queue.write_buffer(
            &exact_indices,
            0,
            bytemuck::cast_slice(&built.exact.indices),
        );

        let motion_buffers = if !built.motion.indices.is_empty()
            && !built.motion.vertices.is_empty()
        {
            let mv_bytes = (built.motion.vertices.len() as u64).saturating_mul(motion::STRIDE);
            let mi_bytes = (built.motion.indices.len() as u64).saturating_mul(4);
            if let Ok(m_count) = u32::try_from(built.motion.indices.len())
                && mv_bytes.max(mi_bytes) <= limit
            {
                let mv = make_buf(
                    "trazo 2d motion vertices",
                    mv_bytes,
                    wgpu::BufferUsages::VERTEX,
                );
                let mi = make_buf(
                    "trazo 2d motion indices",
                    mi_bytes,
                    wgpu::BufferUsages::INDEX,
                );
                pipeline
                    .queue
                    .write_buffer(&mv, 0, bytemuck::cast_slice(&built.motion.vertices));
                pipeline
                    .queue
                    .write_buffer(&mi, 0, bytemuck::cast_slice(&built.motion.indices));
                Some((mv, mi, m_count))
            } else {
                None
            }
        } else {
            None
        };

        let locals = make_buf("trazo 2d locals", LOCALS_BYTES, wgpu::BufferUsages::UNIFORM);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trazo 2d locals bind group"),
            layout: &pipeline.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: locals.as_entire_binding(),
            }],
        });

        Some(Self {
            exact_vertices,
            exact_indices,
            exact_count,
            motion_buffers,
            locals,
            bind_group,
        })
    }
}

struct RetainedDrawCallback {
    pipeline: Arc<RetainedPipeline>,
    mesh: Arc<GpuPlanMesh>,
    k: f32,
    moved: Vec2,
}

impl egui_wgpu::CallbackTrait for RetainedDrawCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        _resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let w = screen.size_in_pixels[0] as f32 / screen.pixels_per_point;
        let h = screen.size_in_pixels[1] as f32 / screen.pixels_per_point;
        let mut locals = [0u8; LOCALS_BYTES as usize];
        locals[0..4].copy_from_slice(&w.to_ne_bytes());
        locals[4..8].copy_from_slice(&h.to_ne_bytes());
        locals[8..12].copy_from_slice(&u32::from(DITHERING).to_ne_bytes());
        locals[12..16].copy_from_slice(&self.k.to_ne_bytes());
        locals[16..20].copy_from_slice(&self.moved.x.to_ne_bytes());
        locals[20..24].copy_from_slice(&self.moved.y.to_ne_bytes());
        locals[24..28].copy_from_slice(&screen.pixels_per_point.to_ne_bytes());
        queue.write_buffer(&self.mesh.locals, 0, &locals);
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        pass.set_viewport(
            0.0,
            0.0,
            info.screen_size_px[0] as f32,
            info.screen_size_px[1] as f32,
            0.0,
            1.0,
        );
        pass.set_bind_group(0, &self.mesh.bind_group, &[]);
        let zooming = (self.k - 1.0).abs() > MOTION_ZOOM_THRESHOLD;
        match &self.mesh.motion_buffers {
            Some((mv, mi, count)) if zooming => {
                pass.set_pipeline(&self.pipeline.motion_pipeline);
                pass.set_vertex_buffer(0, mv.slice(..));
                pass.set_index_buffer(mi.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..*count, 0, 0..1);
            }
            _ => {
                pass.set_pipeline(&self.pipeline.exact_pipeline);
                pass.set_vertex_buffer(0, self.mesh.exact_vertices.slice(..));
                pass.set_index_buffer(self.mesh.exact_indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.mesh.exact_count, 0, 0..1);
            }
        }
    }
}

/// Relative scale delta above which Sharp Zoom switches to `motion_pipeline`.
/// Strictly coarser than `scale_bucket` resolution (~0.05%) so small zoom steps
/// can never lock onto the un-AA'd motion pipeline without triggering a rebuild.
const MOTION_ZOOM_THRESHOLD: f32 = 5e-3;

fn scale_bucket(scale: f32) -> u32 {
    ((scale.max(0.01).ln() + 10.0) * 2000.0).round() as u32
}

/// Computes `(k, moved)` mapping coordinates baked in `baked` to `current`
/// screen space: `current_pos = baked_pos * k + moved`.
pub(crate) fn reproject_transform(baked: ViewTransform, current: ViewTransform) -> (f32, Vec2) {
    let k = if baked.scale.abs() > 1e-6 {
        current.scale / baked.scale
    } else {
        1.0
    };
    let baked_origin = baked.rect.center() + baked.pan;
    let current_origin = current.rect.center() + current.pan;
    let moved = Vec2::new(
        current_origin.x - baked_origin.x * k,
        current_origin.y - baked_origin.y * k,
    );
    (k, moved)
}

/// Tessellates tagged shapes in parallel chunks (`rayon`) into exact `epaint::Mesh`
/// triangles and Sharp Zoom `MotionMesh` quads while recording per-element vertex
/// spans for O(1) GPU retinting on hover/selection.
pub(crate) fn tessellate_tagged_shapes(
    shapes: &[TaggedShape],
    baked_view: ViewTransform,
    pixels_per_point: f32,
    cancel: Option<&Cancel>,
) -> Option<BuiltPlanMesh> {
    let t0 = Instant::now();
    if cancel.is_some_and(Cancel::cancelled) {
        return None;
    }

    struct ChunkOut {
        exact: epaint::Mesh,
        motion: MotionMesh,
        spans: Vec<(Selection, ElementSpan)>,
    }

    let chunks: Vec<&[TaggedShape]> = shapes.chunks(CHUNK_SHAPES.max(1)).collect();
    let results: Vec<Option<ChunkOut>> = chunks
        .par_iter()
        .map(|chunk| {
            if cancel.is_some_and(Cancel::cancelled) {
                return None;
            }
            let mut tess = Tessellator::new(
                pixels_per_point,
                epaint::TessellationOptions::default(),
                [1, 1],
                vec![],
            );
            let mut exact = epaint::Mesh::default();
            let mut motion = MotionMesh::default();
            let mut spans = Vec::new();

            for tagged in *chunk {
                if cancel.is_some_and(Cancel::cancelled) {
                    return None;
                }
                let exact_start = exact.vertices.len();
                let motion_start = motion.vertices.len();

                let mut tmp = epaint::Mesh::default();
                let mut prims = Vec::with_capacity(1);
                tess.tessellate_clipped_shape(
                    epaint::ClippedShape::new(Rect::EVERYTHING, tagged.shape.clone()),
                    &mut prims,
                );
                for prim in prims {
                    if let epaint::Primitive::Mesh(mesh) = prim.primitive {
                        tmp.append(mesh);
                    }
                }
                exact.append(tmp);
                motion.add(&tagged.shape);

                let exact_len = exact.vertices.len() - exact_start;
                let motion_len = motion.vertices.len() - motion_start;
                if let Some(el) = tagged.element
                    && (exact_len > 0 || motion_len > 0)
                {
                    let exact_base_colors = exact.vertices[exact_start..exact_start + exact_len]
                        .iter()
                        .map(|v| v.color)
                        .collect();
                    let motion_base_colors = motion.vertices
                        [motion_start..motion_start + motion_len]
                        .iter()
                        .map(|v| v.color)
                        .collect();
                    spans.push((
                        el,
                        ElementSpan {
                            exact_start,
                            exact_len,
                            exact_base_colors,
                            motion_start,
                            motion_len,
                            motion_base_colors,
                        },
                    ));
                }
            }
            Some(ChunkOut {
                exact,
                motion,
                spans,
            })
        })
        .collect();

    if results.iter().any(Option::is_none) || cancel.is_some_and(Cancel::cancelled) {
        return None;
    }

    let mut exact = epaint::Mesh::default();
    let mut motion = MotionMesh::default();
    let mut spans: HashMap<Selection, Vec<ElementSpan>> = HashMap::new();

    for mut chunk in results.into_iter().flatten() {
        let exact_base = exact.vertices.len();
        let motion_base = motion.vertices.len();
        exact.append(chunk.exact);
        chunk.motion.offset(motion_base as u32);
        motion.vertices.extend(chunk.motion.vertices);
        motion.indices.extend(chunk.motion.indices);
        for (el, mut span) in chunk.spans {
            span.exact_start += exact_base;
            span.motion_start += motion_base;
            spans.entry(el).or_default().push(span);
        }
    }

    Some(BuiltPlanMesh {
        baked_view,
        exact,
        motion,
        spans,
        build_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

use epaint::Tessellator;

/// Tint color applied in-place to an element's vertex slice when hovered or selected.
fn retint_color(base: Color32, tint: Color32) -> Color32 {
    let [br, bg, bb, ba] = base.to_array();
    if ba == 0 {
        return base;
    }
    let [tr, tg, tb, _] = tint.to_array();
    // `base` is premultiplied (egui::Color32). Premultiply `tint` by `ba / 255`
    // before blending so semi-transparent fills stay valid premultiplied colors
    // (`r, g, b <= a`) instead of overflowing into additive glow.
    let ptr = (u16::from(tr) * u16::from(ba) + 127) / 255;
    let ptg = (u16::from(tg) * u16::from(ba) + 127) / 255;
    let ptb = (u16::from(tb) * u16::from(ba) + 127) / 255;
    let blend =
        |b: u8, pt: u16| -> u8 { ((u16::from(b) * 35 + pt * 65) / 100).min(u16::from(ba)) as u8 };
    Color32::from_rgba_premultiplied(blend(br, ptr), blend(bg, ptg), blend(bb, ptb), ba)
}

/// Runtime telemetry for the retained 2D GPU cache.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RetainedStats {
    pub gpu_enabled: bool,
    pub full_rebuilds: u64,
    pub retint_updates: u64,
    pub cached_vertices: usize,
    pub cached_triangles: usize,
    pub last_build_ms: f64,
}

struct TessellateJob {
    project: Project,
    view: ViewTransform,
    pixels_per_point: f32,
    show_grid: bool,
    dimensions: bool,
}

/// Per-canvas retained 2D GPU cache with asynchronous background tessellation
/// and O(1) GPU vertex-range retinting on hover/selection.
#[derive(Default)]
pub(crate) struct RetainedPlanCache {
    pipeline: Option<Arc<RetainedPipeline>>,
    gpu_mesh: Option<Arc<GpuPlanMesh>>,
    built: Option<BuiltPlanMesh>,
    worker: Option<Latest<TessellateJob, BuiltPlanMesh>>,
    requested_key: Option<(u64, u32, u32)>,
    highlighted: HashMap<Selection, Color32>,
    stats: RetainedStats,
}

impl RetainedPlanCache {
    pub(crate) fn attach_wgpu(&mut self, state: &egui_wgpu::RenderState, ctx: &egui::Context) {
        self.pipeline = Some(RetainedPipeline::from_render_state(state));
        self.stats.gpu_enabled = true;
        let wake_ctx = ctx.clone();
        self.worker = Some(Latest::new(
            |job: TessellateJob, cancel: &Cancel| {
                if cancel.cancelled() {
                    return None;
                }
                let shapes = collect_static_plan_shapes(
                    &job.project,
                    job.view,
                    job.show_grid,
                    job.dimensions,
                );
                tessellate_tagged_shapes(&shapes, job.view, job.pixels_per_point, Some(cancel))
            },
            move || wake_ctx.request_repaint(),
        ));
    }

    pub(crate) fn is_gpu_ready(&self) -> bool {
        self.pipeline.is_some()
    }

    pub(crate) fn busy(&self) -> bool {
        self.worker.as_ref().is_some_and(Latest::busy)
    }

    pub(crate) fn stats(&self) -> RetainedStats {
        self.stats
    }

    pub(crate) fn invalidate(&mut self) {
        self.requested_key = None;
        self.gpu_mesh = None;
        self.built = None;
        self.highlighted.clear();
        if let Some(worker) = &self.worker {
            worker.cancel_all();
        }
    }

    /// Computes a fast structural fingerprint of static 2D plan content so edits
    /// trigger background re-tessellation while pan/zoom/hover reuse the GPU buffer.
    pub(crate) fn fingerprint(project: &Project, show_grid: bool, dimensions: bool) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        project.floors.active_floor_id.hash(&mut h);
        project.walls.len().hash(&mut h);
        project.rooms.len().hash(&mut h);
        project.openings.len().hash(&mut h);
        project.fixtures.len().hash(&mut h);
        project.drawings.len().hash(&mut h);
        project.layers.len().hash(&mut h);
        for l in &project.layers {
            l.visible.hash(&mut h);
        }
        show_grid.hash(&mut h);
        dimensions.hash(&mut h);
        project.comfort.solar.show_shadows_on_plan.hash(&mut h);
        project.comfort.solar.month.hash(&mut h);
        project.comfort.solar.day.hash(&mut h);
        project.comfort.solar.hour.to_bits().hash(&mut h);
        project.masonry.thickness().to_bits().hash(&mut h);
        project.graphics.grid.is_default().hash(&mut h);
        if !project.graphics.grid.is_default() {
            project.graphics.grid.spacing_m.to_bits().hash(&mut h);
            project.graphics.grid.step_m().to_bits().hash(&mut h);
            project.graphics.grid.origin.x.to_bits().hash(&mut h);
            project.graphics.grid.origin.y.to_bits().hash(&mut h);
        }
        if let Some(t) = &project.terrain {
            t.id.hash(&mut h);
            t.min.x.to_bits().hash(&mut h);
            t.min.y.to_bits().hash(&mut h);
            t.max.x.to_bits().hash(&mut h);
            t.max.y.to_bits().hash(&mut h);
            t.vertices.len().hash(&mut h);
            for v in &t.vertices {
                v.x.to_bits().hash(&mut h);
                v.y.to_bits().hash(&mut h);
            }
        }
        for w in &project.walls {
            w.id.hash(&mut h);
            w.start.x.to_bits().hash(&mut h);
            w.start.y.to_bits().hash(&mut h);
            w.end.x.to_bits().hash(&mut h);
            w.end.y.to_bits().hash(&mut h);
            w.thickness().to_bits().hash(&mut h);
            w.assembly.is_some().hash(&mut h);
            w.shape.sagitta_m.to_bits().hash(&mut h);
            w.shape.curtain.is_some().hash(&mut h);
            w.layer_id.hash(&mut h);
        }
        for r in &project.rooms {
            r.id.hash(&mut h);
            r.wall_ids.len().hash(&mut h);
            if let Some(hatch) = r.hatch {
                (hatch.pattern as u8).hash(&mut h);
                hatch.color.hash(&mut h);
                hatch.spacing_m.to_bits().hash(&mut h);
                hatch.angle_deg.to_bits().hash(&mut h);
            }
            if let Some(fill) = &r.fill {
                fill.pattern.hash(&mut h);
                fill.color.hash(&mut h);
                fill.background.hash(&mut h);
                fill.scale.to_bits().hash(&mut h);
                fill.angle_deg.to_bits().hash(&mut h);
            }
        }
        for o in &project.openings {
            o.id.hash(&mut h);
            o.wall_id.hash(&mut h);
            o.t.to_bits().hash(&mut h);
            o.width().to_bits().hash(&mut h);
            (o.kind as u8).hash(&mut h);
            o.flip_side.hash(&mut h);
            o.flip_hinge.hash(&mut h);
            o.door_type.map(|d| d as u8).hash(&mut h);
            o.window_type.map(|w| w as u8).hash(&mut h);
        }
        h.finish()
    }

    /// Updates hover/selection colors directly in the GPU vertex buffers without
    /// rebuilding the mesh. Returns how many element vertex slices were rewritten.
    pub(crate) fn apply_retint(
        &mut self,
        selected: &[Selection],
        hovered: Option<Selection>,
        pending: &[Selection],
    ) -> usize {
        let mut desired: HashMap<Selection, Color32> = HashMap::new();
        for &item in pending {
            desired.insert(item, theme::HOVER);
        }
        if let Some(item) = hovered {
            desired.insert(item, theme::HOVER);
        }
        for &item in selected {
            desired.insert(item, theme::SELECTION);
        }

        if desired == self.highlighted {
            return 0;
        }

        let Some(built) = self.built.as_mut() else {
            self.highlighted = desired;
            return 0;
        };

        let mut dirty: HashSet<Selection> = self.highlighted.keys().copied().collect();
        dirty.extend(desired.keys().copied());

        let mut updated = 0usize;
        for el in dirty {
            let new_tint = desired.get(&el).copied();
            if self.highlighted.get(&el).copied() == new_tint {
                continue;
            }
            let Some(spans) = built.spans.get(&el) else {
                continue;
            };
            for span in spans {
                // 1. Update exact vertices in CPU mirror & GPU buffer slice.
                if span.exact_len > 0
                    && span.exact_start + span.exact_len <= built.exact.vertices.len()
                {
                    let slice = &mut built.exact.vertices
                        [span.exact_start..span.exact_start + span.exact_len];
                    for (v, &base) in slice.iter_mut().zip(&span.exact_base_colors) {
                        v.color = match new_tint {
                            Some(t) => retint_color(base, t),
                            None => base,
                        };
                    }
                    if let (Some(pipe), Some(gpu)) = (&self.pipeline, &self.gpu_mesh) {
                        let byte_offset = span.exact_start as u64 * EXACT_STRIDE;
                        pipe.queue.write_buffer(
                            &gpu.exact_vertices,
                            byte_offset,
                            bytemuck::cast_slice(slice),
                        );
                    }
                }
                // 2. Update Sharp Zoom motion vertices in CPU mirror & GPU buffer slice.
                if span.motion_len > 0
                    && span.motion_start + span.motion_len <= built.motion.vertices.len()
                {
                    let slice = &mut built.motion.vertices
                        [span.motion_start..span.motion_start + span.motion_len];
                    for (v, &base) in slice.iter_mut().zip(&span.motion_base_colors) {
                        v.color = match new_tint {
                            Some(t) => {
                                let c = Color32::from_rgba_premultiplied(
                                    (base & 0xff) as u8,
                                    ((base >> 8) & 0xff) as u8,
                                    ((base >> 16) & 0xff) as u8,
                                    ((base >> 24) & 0xff) as u8,
                                );
                                pack_color(retint_color(c, t))
                            }
                            None => base,
                        };
                    }
                    if let (Some(pipe), Some(gpu)) = (&self.pipeline, &self.gpu_mesh)
                        && let Some((mv_buf, _, _)) = &gpu.motion_buffers
                    {
                        let byte_offset = span.motion_start as u64 * motion::STRIDE;
                        pipe.queue
                            .write_buffer(mv_buf, byte_offset, bytemuck::cast_slice(slice));
                    }
                }
                updated += 1;
            }
        }

        self.highlighted = desired;
        if updated > 0 {
            self.stats.retint_updates += updated as u64;
        }
        updated
    }

    /// Paints the retained 2D static plan layer via a single `egui_wgpu::Callback`,
    /// reprojecting with uniform-only pan or Sharp Zoom while background workers
    /// bake updated scales/edits. Returns `true` when GPU rendering was used.
    pub(crate) fn paint_static_layer(
        &mut self,
        painter: &Painter,
        view: ViewTransform,
        project: &Project,
        options: PaintOptions<'_>,
        pixels_per_point: f32,
    ) -> bool {
        let Some(pipeline) = self.pipeline.as_ref().map(Arc::clone) else {
            return false;
        };
        // Projects with active raster underlays stay on immediate-mode path so
        // underlay textures interleave in exact z-order under rooms/walls.
        if !options.underlay_textures.is_empty() {
            return false;
        }

        // 1. Adopt completed worker mesh if available (including clearing stale
        //    GPU buffers when all geometry was deleted and the fresh mesh is empty).
        if let Some(worker) = &self.worker
            && let Some(fresh) = worker.take()
        {
            self.stats.full_rebuilds += 1;
            self.stats.last_build_ms = fresh.build_ms;
            self.highlighted.clear();
            if let Some(gpu) = GpuPlanMesh::upload(&pipeline, &fresh) {
                self.stats.cached_vertices = fresh.exact.vertices.len();
                self.stats.cached_triangles = fresh.exact.indices.len() / 3;
                self.gpu_mesh = Some(Arc::new(gpu));
                self.built = Some(fresh);
            } else {
                self.stats.cached_vertices = 0;
                self.stats.cached_triangles = 0;
                self.gpu_mesh = None;
                self.built = None;
            }
        }

        let fp = Self::fingerprint(project, options.show_grid, options.dimensions);
        let scale_b = scale_bucket(view.scale);
        let ppp_bucket = (pixels_per_point * 100.0).round() as u32;
        let key = (fp, scale_b, ppp_bucket);

        // 2. If no GPU mesh exists yet (and we haven't already built empty for `key`),
        //    build synchronously on first frame so there is zero blank flash;
        //    subsequent edits/zooms run in the worker.
        if self.gpu_mesh.is_none() && self.requested_key != Some(key) {
            let shapes =
                collect_static_plan_shapes(project, view, options.show_grid, options.dimensions);
            self.requested_key = Some(key);
            if let Some(fresh) = tessellate_tagged_shapes(&shapes, view, pixels_per_point, None) {
                self.stats.full_rebuilds += 1;
                self.stats.last_build_ms = fresh.build_ms;
                self.highlighted.clear();
                if let Some(gpu) = GpuPlanMesh::upload(&pipeline, &fresh) {
                    self.stats.cached_vertices = fresh.exact.vertices.len();
                    self.stats.cached_triangles = fresh.exact.indices.len() / 3;
                    self.gpu_mesh = Some(Arc::new(gpu));
                    self.built = Some(fresh);
                } else {
                    self.stats.cached_vertices = 0;
                    self.stats.cached_triangles = 0;
                    self.gpu_mesh = None;
                    self.built = None;
                }
            }
        } else if self.requested_key != Some(key) {
            // Queue non-blocking background rebuild while keeping the current
            // GPU buffers live for instant pan / Sharp Zoom!
            self.requested_key = Some(key);
            if let Some(worker) = &self.worker {
                worker.request(TessellateJob {
                    project: project.clone(),
                    view,
                    pixels_per_point,
                    show_grid: options.show_grid,
                    dimensions: options.dimensions,
                });
                if matches!(worker.start(), Ok(false)) {
                    painter.ctx().request_repaint();
                }
            }
        } else if let Some(worker) = &self.worker
            && matches!(worker.start(), Ok(false))
        {
            // Retry starting a previously deferred pending job when the shared
            // pool channel was temporarily full.
            painter.ctx().request_repaint();
        }

        // 3. Apply in-place GPU vertex retinting for selection/hover (including a
        //    selected or hovered room's boundary walls to match immediate mode).
        let mut all_selected: Vec<Selection> = options.extra_selection.to_vec();
        if let Some(sel) = options.selection {
            all_selected.push(sel);
        }
        let selected_room_walls: Vec<Selection> = all_selected
            .iter()
            .filter_map(|sel| match sel {
                Selection::Room(rid) => project.rooms.iter().find(|r| r.id == *rid),
                _ => None,
            })
            .flat_map(|room| room.wall_ids.iter().copied().map(Selection::Wall))
            .collect();
        all_selected.extend(selected_room_walls);

        let mut all_pending: Vec<Selection> = options.pending.to_vec();
        if let Some(Selection::Room(rid)) = options.hover
            && let Some(room) = project.rooms.iter().find(|r| r.id == rid)
        {
            all_pending.extend(room.wall_ids.iter().copied().map(Selection::Wall));
        }
        self.apply_retint(&all_selected, options.hover, &all_pending);

        let (Some(gpu_mesh), Some(built)) = (&self.gpu_mesh, &self.built) else {
            return false;
        };

        let (k, moved) = reproject_transform(built.baked_view, view);
        painter.rect_filled(view.rect, 0.0, theme::CANVAS);
        painter.add(egui_wgpu::Callback::new_paint_callback(
            view.rect,
            RetainedDrawCallback {
                pipeline,
                mesh: Arc::clone(gpu_mesh),
                k,
                moved,
            },
        ));
        true
    }
}

/// Collects the static vector geometry of the plan (rooms, walls, junctions,
/// openings, fixtures, drawings) as [`TaggedShape`]s suitable for parallel
/// GPU tessellation and per-element hover/selection retinting.
pub(crate) fn collect_static_plan_shapes(
    project: &Project,
    view: ViewTransform,
    show_grid: bool,
    _dimensions: bool,
) -> Vec<TaggedShape> {
    let mut out = Vec::with_capacity(project.walls.len() * 6 + project.rooms.len() * 4 + 64);

    // 1. Subtle world grid lines when enabled (untagged; custom grids paint dynamically).
    if show_grid && project.graphics.grid.is_default() && view.scale >= 6.0 {
        let step = if view.scale < 18.0 {
            5.0
        } else if view.scale < 45.0 {
            1.0
        } else {
            0.5
        };
        let min_w = view.to_world(view.rect.min);
        let max_w = view.to_world(view.rect.max);
        let x0 = (min_w.x / step).floor() as i64 - 8;
        let x1 = (max_w.x / step).ceil() as i64 + 8;
        let y0 = (min_w.y / step).floor() as i64 - 8;
        let y1 = (max_w.y / step).ceil() as i64 + 8;
        if (x1 - x0) <= 400 && (y1 - y0) <= 400 {
            let minor = egui::Stroke::new(0.6, theme::GRID_MINOR);
            let major = egui::Stroke::new(0.9, theme::GRID_MAJOR);
            for ix in x0..=x1 {
                let x = ix as f64 * step;
                let a =
                    view.to_screen(crate::domain::geometry::Point::new(x, min_w.y - step * 8.0));
                let b =
                    view.to_screen(crate::domain::geometry::Point::new(x, max_w.y + step * 8.0));
                let stroke = if ix % 5 == 0 { major } else { minor };
                out.push(TaggedShape {
                    element: None,
                    shape: Shape::line_segment([a, b], stroke),
                });
            }
            for iy in y0..=y1 {
                let y = iy as f64 * step;
                let a =
                    view.to_screen(crate::domain::geometry::Point::new(min_w.x - step * 8.0, y));
                let b =
                    view.to_screen(crate::domain::geometry::Point::new(max_w.x + step * 8.0, y));
                let stroke = if iy % 5 == 0 { major } else { minor };
                out.push(TaggedShape {
                    element: None,
                    shape: Shape::line_segment([a, b], stroke),
                });
            }
        }
    }

    // 2. Terrain fill & boundary.
    if project.category_visible(crate::domain::layers::LayerCategory::Terrain)
        && let Some(terrain) = &project.terrain
    {
        let outline = terrain.outline();
        for tri in crate::domain::geometry::triangulate_polygon(&outline) {
            out.push(TaggedShape {
                element: Some(Selection::Terrain(terrain.id)),
                shape: Shape::convex_polygon(
                    tri.into_iter().map(|p| view.to_screen(p)).collect(),
                    theme::TERRAIN_FILL,
                    egui::Stroke::NONE,
                ),
            });
        }
        let closed: Vec<Pos2> = outline.iter().map(|p| view.to_screen(*p)).collect();
        if closed.len() >= 2 {
            out.push(TaggedShape {
                element: Some(Selection::Terrain(terrain.id)),
                shape: Shape::closed_line(closed, egui::Stroke::new(1.5, theme::TERRAIN_LINE)),
            });
        }
    }

    // 3. Rooms (polygons + hatches).
    if project.category_visible(crate::domain::layers::LayerCategory::Rooms) {
        for room in &project.rooms {
            let Some(poly) = project.room_polygon(room) else {
                continue;
            };
            // Same fill as the immediate painter: the two-layer hatch's
            // background, else a solid hatch's colour (T-19).
            let fill = match (room.fill.as_ref().and_then(|f| f.background), room.hatch) {
                (Some([r, g, b]), _) => Color32::from_rgba_unmultiplied(r, g, b, 190),
                (None, Some(style))
                    if style.pattern == crate::domain::hatch::HatchPattern::Solid =>
                {
                    let [r, g, b] = style.color;
                    Color32::from_rgba_unmultiplied(r, g, b, 175)
                }
                _ => theme::ROOM_FILL,
            };
            for tri in crate::domain::geometry::triangulate_polygon(&poly) {
                out.push(TaggedShape {
                    element: Some(Selection::Room(room.id)),
                    shape: Shape::convex_polygon(
                        tri.into_iter().map(|p| view.to_screen(p)).collect(),
                        fill,
                        egui::Stroke::NONE,
                    ),
                });
            }
            if let Some(style) = room.hatch {
                let [r, g, b] = style.color;
                let stroke = egui::Stroke::new(0.9, Color32::from_rgba_unmultiplied(r, g, b, 180));
                for (a, b) in crate::domain::hatch::hatch_segments_in_polygon(&poly, &style) {
                    out.push(TaggedShape {
                        element: Some(Selection::Room(room.id)),
                        shape: Shape::line_segment([view.to_screen(a), view.to_screen(b)], stroke),
                    });
                }
            }
            if let Some(fill_spec) = &room.fill {
                let [r, g, b] = fill_spec.color;
                let stroke = egui::Stroke::new(0.8, Color32::from_rgba_unmultiplied(r, g, b, 190));
                for (a, b) in project.room_fill_segments(room, &poly) {
                    out.push(TaggedShape {
                        element: Some(Selection::Room(room.id)),
                        shape: Shape::line_segment([view.to_screen(a), view.to_screen(b)], stroke),
                    });
                }
            }
        }
    }

    // 4. Walls (outer contour + hollow inner core + arc walls) tagged per Wall ID.
    if project.category_visible(crate::domain::layers::LayerCategory::Walls) {
        let base_w = super::wall_screen_width(view.scale, project.masonry.thickness());
        let border_px = super::wall_border_width(base_w);
        let draw_hollow = base_w >= 2.0 * border_px + 1.0;

        for junction in project.wall_junctions() {
            out.push(TaggedShape {
                element: None,
                shape: Shape::convex_polygon(
                    junction
                        .outline
                        .into_iter()
                        .map(|p| view.to_screen(p))
                        .collect(),
                    theme::WALL,
                    egui::Stroke::NONE,
                ),
            });
        }

        let straight_walls: Vec<_> = project
            .walls
            .iter()
            .filter(|w| project.is_wall_drawn_straight(w))
            .collect();

        for wall in &straight_walls {
            let width = super::wall_screen_width(view.scale, wall.thickness());
            let runs = super::walls::wall_solid_runs(wall, project, view, width);
            for &(from, to) in &runs {
                if let Some(quad) = wall_run_quad(from, to, width) {
                    out.push(TaggedShape {
                        element: Some(Selection::Wall(wall.id)),
                        shape: Shape::convex_polygon(quad, theme::WALL, egui::Stroke::NONE),
                    });
                }
            }
        }

        if draw_hollow && view.scale > 1e-3 {
            let border_m = (border_px / view.scale) as f64;
            for junction in project.wall_junctions_with_inset(border_m) {
                out.push(TaggedShape {
                    element: None,
                    shape: Shape::convex_polygon(
                        junction
                            .outline
                            .into_iter()
                            .map(|p| view.to_screen(p))
                            .collect(),
                        theme::WALL_FILL,
                        egui::Stroke::NONE,
                    ),
                });
            }
            for wall in &straight_walls {
                if wall.assembly.is_some() {
                    continue;
                }
                let width = super::wall_screen_width(view.scale, wall.thickness());
                let inner_w = (width - 2.0 * border_px).max(0.0);
                if inner_w < 1.0 {
                    continue;
                }
                let runs = super::walls::wall_solid_runs(wall, project, view, width);
                for &(from, to) in &runs {
                    if let Some(quad) = wall_core_quad(from, to, inner_w, border_px) {
                        out.push(TaggedShape {
                            element: Some(Selection::Wall(wall.id)),
                            shape: Shape::convex_polygon(
                                quad,
                                theme::WALL_FILL,
                                egui::Stroke::NONE,
                            ),
                        });
                    }
                }
            }
        }

        // Arc walls.
        for wall in project
            .walls
            .iter()
            .filter(|w| w.is_arc() && project.is_wall_visible(w))
        {
            let band = wall.band(0.0, 1.0);
            for tri in crate::domain::geometry::triangulate_polygon(&band) {
                out.push(TaggedShape {
                    element: Some(Selection::Wall(wall.id)),
                    shape: Shape::convex_polygon(
                        tri.iter().map(|p| view.to_screen(*p)).collect(),
                        theme::WALL,
                        egui::Stroke::NONE,
                    ),
                });
            }
        }
    }

    // Openings (full door/window symbols) and Fixtures (full architectural symbols)
    // render in `paint_dynamic_overlays` so every typology and interactive state
    // matches immediate-mode rendering with zero visual degradation.

    out
}

fn wall_core_quad(from: Pos2, to: Pos2, inner_width: f32, border: f32) -> Option<Vec<Pos2>> {
    let d = to - from;
    let len = d.length();
    if len <= 2.0 * border + 0.5 || inner_width <= 0.0 {
        return None;
    }
    let dir = d / len;
    wall_run_quad(from + dir * border, to - dir * border, inner_width)
}

fn wall_run_quad(from: Pos2, to: Pos2, width: f32) -> Option<Vec<Pos2>> {
    let d = to - from;
    let len = d.length();
    if len < 1e-3 || width <= 0.0 {
        return None;
    }
    let n = Vec2::new(-d.y / len, d.x / len) * (width * 0.5);
    Some(vec![from + n, to + n, to - n, from - n])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::build_stress_project;
    use crate::domain::geometry::Point;

    #[test]
    fn reproject_transform_matches_exact_world_to_screen_under_pan_and_zoom() {
        let baked = ViewTransform {
            rect: Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(800.0, 600.0)),
            scale: 40.0,
            pan: Vec2::new(20.0, -15.0),
        };
        let current = ViewTransform {
            rect: Rect::from_min_size(Pos2::new(120.0, 40.0), Vec2::new(900.0, 650.0)),
            scale: 135.0,
            pan: Vec2::new(-85.0, 42.0),
        };
        let (k, moved) = reproject_transform(baked, current);
        for p in [
            Point::new(0.0, 0.0),
            Point::new(12.5, -7.25),
            Point::new(-4.0, 31.0),
        ] {
            let bp = baked.to_screen(p);
            let mapped = Pos2::new(bp.x * k + moved.x, bp.y * k + moved.y);
            let exact = current.to_screen(p);
            assert!((mapped.x - exact.x).abs() < 1e-3);
            assert!((mapped.y - exact.y).abs() < 1e-3);
        }
    }

    #[test]
    fn parallel_tessellation_and_in_place_retint_work_on_500_wall_building() {
        let project = build_stress_project();
        let view = ViewTransform {
            rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0)),
            scale: 25.0,
            pan: Vec2::ZERO,
        };
        let _fp = RetainedPlanCache::fingerprint(&project, true, false);
        let shapes = collect_static_plan_shapes(&project, view, true, false);
        assert!(shapes.len() > 200);

        let built =
            tessellate_tagged_shapes(&shapes, view, 1.0, None).expect("tessellation succeeds");
        assert!(built.exact.vertices.len() > 500);
        assert!(built.exact.indices.len() > 500);
        assert!(built.motion.vertices.len() > 500);
        assert!(!built.spans.is_empty());

        let first_wall = Selection::Wall(project.walls[0].id);
        let mut cache = RetainedPlanCache {
            built: Some(built),
            ..Default::default()
        };

        let base_color = cache
            .built
            .as_ref()
            .unwrap()
            .spans
            .get(&first_wall)
            .unwrap()[0]
            .exact_base_colors[0];

        // Hover retints ONLY that element's vertex slice.
        let updated = cache.apply_retint(&[], Some(first_wall), &[]);
        assert!(updated >= 1);
        let span_start = cache.built.as_ref().unwrap().spans[&first_wall][0].exact_start;
        let hovered_color = cache.built.as_ref().unwrap().exact.vertices[span_start].color;
        assert_ne!(hovered_color, base_color);

        // Clearing hover restores original vertex colors without rebuild.
        let restored = cache.apply_retint(&[], None, &[]);
        assert!(restored >= 1);
        let after_color = cache.built.as_ref().unwrap().exact.vertices[span_start].color;
        assert_eq!(after_color, base_color);
        assert_eq!(cache.stats().full_rebuilds, 0);
    }

    #[test]
    fn a_solid_room_hatch_fills_the_room_as_the_immediate_painter_does() {
        use crate::domain::hatch::{HatchPattern, HatchStyle};
        let mut project = Project::default();
        let pool = project
            .add_room(Point::new(0.0, 0.0), Point::new(2.5, 8.0), "Piscina")
            .expect("room");
        project
            .set_room_hatch(
                pool,
                Some(HatchStyle {
                    color: [159, 212, 242],
                    ..HatchStyle::for_pattern(HatchPattern::Solid)
                }),
            )
            .expect("hatch");
        let view = ViewTransform {
            rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
            scale: 40.0,
            pan: Vec2::ZERO,
        };
        let fills: Vec<Color32> = collect_static_plan_shapes(&project, view, false, false)
            .into_iter()
            .filter(|s| s.element == Some(Selection::Room(pool)))
            .filter_map(|s| match s.shape {
                Shape::Path(path) => Some(path.fill),
                _ => None,
            })
            .collect();
        let water = Color32::from_rgba_unmultiplied(159, 212, 242, 175);
        assert!(!fills.is_empty());
        assert!(fills.iter().all(|fill| *fill == water), "{fills:?}");
    }

    #[test]
    fn retint_preserves_premultiplied_alpha_and_scale_bucket_avoids_motion_lockin() {
        // Semi-transparent fill tinted with opaque selection blue must never exceed alpha.
        let semi = Color32::from_rgba_unmultiplied(180, 200, 220, 32);
        let tinted = retint_color(semi, theme::SELECTION);
        let [r, g, b, a] = tinted.to_array();
        assert_eq!(a, 32);
        assert!(
            r <= a && g <= a && b <= a,
            "premultiplied RGB ({r},{g},{b}) must not exceed alpha {a}"
        );

        // Any zoom step large enough to enter motion_pipeline (> MOTION_ZOOM_THRESHOLD)
        // must land in a distinct scale_bucket and therefore trigger an exact rebuild.
        for base_scale in [0.5_f32, 5.0, 25.0, 50.0, 250.0] {
            let zoomed = base_scale * (1.0 + MOTION_ZOOM_THRESHOLD * 1.1);
            assert_ne!(
                scale_bucket(base_scale),
                scale_bucket(zoomed),
                "scale {base_scale} -> {zoomed} would stick on motion_pipeline"
            );
        }
    }
}
