//! Native 5-pass `wgpu` 3D renderer with GPU instancing, G-buffer edge/SSAO
//! post-processing, and graceful VRAM budget fallback to CPU rasterizer (T-33).

use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};

use crate::domain::view3d::{
    Camera3D, Instance3D, LineVertex3D, Scene3D, SectionBox3D, Vertex3D, VisualStyle3D,
    WorkPlane3D,
    raster::{UNIT_CUBE_INDICES, UNIT_CUBE_VERTS},
};

/// Soft VRAM ceiling (128 MiB) above which the renderer degrades gracefully.
const MAX_SCENE_VRAM_BYTES: u64 = 128 * 1024 * 1024;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SceneUniforms {
    view_proj: [[f32; 4]; 4],
    light_view_proj: [[f32; 4]; 4],
    camera_eye: [f32; 4],
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    sky_zenith: [f32; 4],
    sky_horizon: [f32; 4],
    ground_color: [f32; 4],
    clip_min: [f32; 4],
    clip_max: [f32; 4],
    flags: [u32; 4],
    inv_size: [f32; 4],
    point_pos: [[f32; 4]; 8],
    point_col: [[f32; 4]; 8],
}

struct OffscreenTargets {
    width: u32,
    height: u32,
    color_view: wgpu::TextureView,
    gbuf_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    post_bind_group: wgpu::BindGroup,
}

struct UploadedScene {
    revision: u64,
    opaque_vb: Option<wgpu::Buffer>,
    opaque_ib: Option<wgpu::Buffer>,
    opaque_count: u32,
    translucent_vb: Option<wgpu::Buffer>,
    translucent_ib: Option<wgpu::Buffer>,
    translucent_count: u32,
    instance_vb: Option<wgpu::Buffer>,
    instance_count: u32,
    vram_bytes: u64,
}

/// Shared 5-pass `wgpu` 3D pipeline and lazily resized offscreen G-buffer targets.
pub(crate) struct Gpu3DPipeline {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target_linear: bool,
    shadow_opaque_pipe: wgpu::RenderPipeline,
    shadow_instanced_pipe: wgpu::RenderPipeline,
    shadow_depth_view: wgpu::TextureView,
    shadow_group: wgpu::BindGroup,
    opaque_pipe: wgpu::RenderPipeline,
    instanced_pipe: wgpu::RenderPipeline,
    translucent_pipe: wgpu::RenderPipeline,
    line_pipe: wgpu::RenderPipeline,
    post_pipe: wgpu::RenderPipeline,
    post_layout: wgpu::BindGroupLayout,
    post_sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    cube_vb: wgpu::Buffer,
    cube_ib: wgpu::Buffer,
    targets: Mutex<Option<OffscreenTargets>>,
    uploaded: Mutex<Option<UploadedScene>>,
}

impl Gpu3DPipeline {
    pub(crate) fn from_render_state(state: &egui_wgpu::RenderState) -> Arc<Self> {
        Arc::new(Self::new(&state.device, &state.queue, state.target_format))
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("gpu.wgsl"));

        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("trazo 3d uniforms layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<SceneUniforms>() as u64
                    ),
                },
                count: None,
            }],
        });

        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("trazo 3d post layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("trazo 3d shadow sample layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });

        let shadow_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("trazo 3d shadow depth layout"),
            bind_group_layouts: &[Some(&uniform_layout)],
            immediate_size: 0,
        });
        let geom_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("trazo 3d geom layout"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&shadow_layout)],
            immediate_size: 0,
        });
        let post_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("trazo 3d post pipe layout"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&post_layout)],
            immediate_size: 0,
        });

        let vert_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 24,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 32,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 48,
                shader_location: 4,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 52,
                shader_location: 5,
            },
        ];
        let vert_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex3D>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &vert_attrs,
        };

        let inst_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 0,
                shader_location: 6,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 16,
                shader_location: 7,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 32,
                shader_location: 8,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 48,
                shader_location: 9,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 64,
                shader_location: 10,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 80,
                shader_location: 11,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 84,
                shader_location: 12,
            },
        ];
        let inst_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Instance3D>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &inst_attrs,
        };

        let depth_write = wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let depth_readonly = wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };

        let color_fmt = wgpu::TextureFormat::Rgba8Unorm;
        let gbuf_fmt = wgpu::TextureFormat::Rgba32Float;

        let shadow_depth_state = wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 2.0,
                clamp: 0.0,
            },
        };
        let shadow_opaque_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("trazo 3d pass0 shadow opaque"),
            layout: Some(&shadow_pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow_opaque"),
                compilation_options: Default::default(),
                buffers: &[Some(vert_layout.clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(shadow_depth_state.clone()),
            multisample: wgpu::MultisampleState::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let shadow_instanced_pipe =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("trazo 3d pass0 shadow instanced"),
                layout: Some(&shadow_pipe_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_shadow_instanced"),
                    compilation_options: Default::default(),
                    buffers: &[Some(vert_layout.clone()), Some(inst_layout.clone())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(shadow_depth_state),
                multisample: wgpu::MultisampleState::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            });

        let opaque_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("trazo 3d pass1 opaque"),
            layout: Some(&geom_pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_opaque"),
                compilation_options: Default::default(),
                buffers: &[Some(vert_layout.clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth_write.clone()),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_opaque_gbuffer"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: color_fmt,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: gbuf_fmt,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            multiview_mask: None,
            cache: None,
        });

        let instanced_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("trazo 3d pass1 instanced"),
            layout: Some(&geom_pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_instanced"),
                compilation_options: Default::default(),
                buffers: &[Some(vert_layout.clone()), Some(inst_layout)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth_write),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_opaque_gbuffer"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: color_fmt,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: gbuf_fmt,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            multiview_mask: None,
            cache: None,
        });

        let translucent_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("trazo 3d pass2 translucent"),
            layout: Some(&geom_pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_opaque"),
                compilation_options: Default::default(),
                buffers: &[Some(vert_layout)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth_readonly.clone()),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_translucent"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_fmt,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let line_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 12,
                shader_location: 1,
            },
        ];
        let line_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("trazo 3d pass4+5 lines"),
            layout: Some(&shadow_pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_line"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<LineVertex3D>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &line_attrs,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: Some(depth_readonly),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_line"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_fmt,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let post_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("trazo 3d pass3 post composite"),
            layout: Some(&post_pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_composite_post"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("trazo 3d uniforms"),
            size: std::mem::size_of::<SceneUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trazo 3d uniforms group"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let post_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("trazo 3d post sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let cube_verts: Vec<Vertex3D> = UNIT_CUBE_VERTS
            .iter()
            .map(|&(pos, normal, pid)| Vertex3D {
                pos,
                normal,
                uv: [pos[0] + 0.5, pos[1] + 0.5],
                color: [1.0, 1.0, 1.0, 1.0],
                plane_id: pid,
                material_id: 0,
            })
            .collect();
        let cube_vb = create_init_buffer(
            device,
            queue,
            "trazo 3d unit cube vb",
            wgpu::BufferUsages::VERTEX,
            bytemuck::cast_slice(&cube_verts),
        );
        let cube_ib = create_init_buffer(
            device,
            queue,
            "trazo 3d unit cube ib",
            wgpu::BufferUsages::INDEX,
            bytemuck::cast_slice(&UNIT_CUBE_INDICES),
        );

        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("trazo 3d shadow map 1024"),
            size: wgpu::Extent3d {
                width: 1024,
                height: 1024,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_depth_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("trazo 3d shadow compare sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trazo 3d shadow bind group"),
            layout: &shadow_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&shadow_depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });

        Self {
            device: device.clone(),
            queue: queue.clone(),
            target_linear: target_format.is_srgb(),
            shadow_opaque_pipe,
            shadow_instanced_pipe,
            shadow_depth_view,
            shadow_group,
            opaque_pipe,
            instanced_pipe,
            translucent_pipe,
            line_pipe,
            post_pipe,
            post_layout,
            post_sampler,
            uniform_buf,
            uniform_group,
            cube_vb,
            cube_ib,
            targets: Mutex::new(None),
            uploaded: Mutex::new(None),
        }
    }

    /// Uploads the scene buffers to GPU when `scene.revision` changed, respecting VRAM budget.
    pub(crate) fn sync_scene(&self, scene: &Scene3D) -> bool {
        if let Ok(guard) = self.uploaded.lock()
            && guard.as_ref().is_some_and(|u| u.revision == scene.revision)
        {
            return true;
        }
        let mut op_v: Vec<Vertex3D> = Vec::new();
        let mut op_i: Vec<u32> = Vec::new();
        let mut tr_v: Vec<Vertex3D> = Vec::new();
        let mut tr_i: Vec<u32> = Vec::new();

        for frag in scene.fragments.values() {
            let ob = op_v.len() as u32;
            op_v.extend_from_slice(&frag.opaque_verts);
            op_i.extend(frag.opaque_indices.iter().map(|i| ob + i));

            let tb = tr_v.len() as u32;
            tr_v.extend_from_slice(&frag.translucent_verts);
            tr_i.extend(frag.translucent_indices.iter().map(|i| tb + i));
        }

        let vram_bytes = (op_v.len() as u64 + tr_v.len() as u64)
            * std::mem::size_of::<Vertex3D>() as u64
            + (op_i.len() as u64 + tr_i.len() as u64) * 4
            + scene.instances.len() as u64 * std::mem::size_of::<Instance3D>() as u64;
        if vram_bytes > MAX_SCENE_VRAM_BYTES.min(self.device.limits().max_buffer_size) {
            return false;
        }

        let opaque_vb = (!op_v.is_empty()).then(|| {
            create_init_buffer(
                &self.device,
                &self.queue,
                "trazo 3d opaque vb",
                wgpu::BufferUsages::VERTEX,
                bytemuck::cast_slice(&op_v),
            )
        });
        let opaque_ib = (!op_i.is_empty()).then(|| {
            create_init_buffer(
                &self.device,
                &self.queue,
                "trazo 3d opaque ib",
                wgpu::BufferUsages::INDEX,
                bytemuck::cast_slice(&op_i),
            )
        });
        let translucent_vb = (!tr_v.is_empty()).then(|| {
            create_init_buffer(
                &self.device,
                &self.queue,
                "trazo 3d translucent vb",
                wgpu::BufferUsages::VERTEX,
                bytemuck::cast_slice(&tr_v),
            )
        });
        let translucent_ib = (!tr_i.is_empty()).then(|| {
            create_init_buffer(
                &self.device,
                &self.queue,
                "trazo 3d translucent ib",
                wgpu::BufferUsages::INDEX,
                bytemuck::cast_slice(&tr_i),
            )
        });
        let instance_vb = (!scene.instances.is_empty()).then(|| {
            create_init_buffer(
                &self.device,
                &self.queue,
                "trazo 3d instance vb",
                wgpu::BufferUsages::VERTEX,
                bytemuck::cast_slice(&scene.instances),
            )
        });

        if let Ok(mut guard) = self.uploaded.lock() {
            *guard = Some(UploadedScene {
                revision: scene.revision,
                opaque_vb,
                opaque_ib,
                opaque_count: op_i.len() as u32,
                translucent_vb,
                translucent_ib,
                translucent_count: tr_i.len() as u32,
                instance_vb,
                instance_count: scene.instances.len() as u32,
                vram_bytes,
            });
            true
        } else {
            false
        }
    }

    pub(crate) fn vram_bytes(&self) -> u64 {
        self.uploaded
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|u| u.vram_bytes))
            .unwrap_or(0)
    }

    fn ensure_targets(&self, width: u32, height: u32) {
        let w = width.clamp(16, 4096);
        let h = height.clamp(16, 4096);
        let Ok(mut guard) = self.targets.lock() else {
            return;
        };
        if guard
            .as_ref()
            .is_some_and(|t| t.width == w && t.height == h)
        {
            return;
        }
        let make_tex = |label, format, usage| {
            self.device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let color_view = make_tex(
            "trazo 3d offscreen color",
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let gbuf_view = make_tex(
            "trazo 3d offscreen gbuf",
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth_view = make_tex(
            "trazo 3d offscreen depth",
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let post_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trazo 3d post bind group"),
            layout: &self.post_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&gbuf_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                },
            ],
        });
        *guard = Some(OffscreenTargets {
            width: w,
            height: h,
            color_view,
            gbuf_view,
            depth_view,
            post_bind_group,
        });
    }
}

fn create_init_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    usage: wgpu::BufferUsages,
    bytes: &[u8],
) -> wgpu::Buffer {
    let size = (bytes.len() as u64).max(16);
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !bytes.is_empty() {
        queue.write_buffer(&buf, 0, bytes);
    }
    buf
}

/// Parameters for one GPU 5-pass 3D frame.
pub(crate) struct Gpu3DCallback {
    pub pipeline: Arc<Gpu3DPipeline>,
    pub camera: Camera3D,
    pub viewport_px: [u32; 2],
    pub style: VisualStyle3D,
    pub silhouettes: bool,
    pub ambient_shadows: bool,
    pub real_time_shadows: bool,
    pub tone_map: crate::domain::view3d::raytrace::ToneMapMode,
    pub scene_bounds: crate::domain::view3d::Aabb3,
    pub section_box: SectionBox3D,
    pub cap_verts: Vec<Vertex3D>,
    pub cap_indices: Vec<u32>,
    pub level_lines: Vec<LineVertex3D>,
    pub work_plane_lines: Vec<LineVertex3D>,
    pub lighting: crate::domain::view3d::lighting::LightingEnv3D,
}

impl egui_wgpu::CallbackTrait for Gpu3DCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        _resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let w = self.viewport_px[0].clamp(16, 4096);
        let h = self.viewport_px[1].clamp(16, 4096);
        self.pipeline.ensure_targets(w, h);

        let aspect = w as f32 / h as f32;
        let vp = self.camera.view_proj(aspect);
        let style_id = match self.style {
            VisualStyle3D::Shaded => 0,
            VisualStyle3D::HiddenLine => 1,
            VisualStyle3D::Wireframe => 2,
            VisualStyle3D::ConsistentColors => 3,
        };
        let mut point_pos = [[0.0f32; 4]; 8];
        let mut point_col = [[0.0f32; 4]; 8];
        let active_lights = if self.lighting.interior_lights_on {
            self.lighting.point_lights.len().min(8)
        } else {
            0
        };
        for (i, pl) in self
            .lighting
            .point_lights
            .iter()
            .take(active_lights)
            .enumerate()
        {
            point_pos[i] = [pl.position.x, pl.position.y, pl.position.z, pl.range_m];
            point_col[i] = [pl.color[0], pl.color[1], pl.color[2], pl.intensity];
        }
        let center = self.scene_bounds.center();
        let radius = self.scene_bounds.radius().clamp(4.0, 120.0) * 1.35;
        let sun = self.lighting.sun_dir.normalized();
        let light_eye = center.add(sun.scale(radius * 2.2));
        let light_up = if sun.z.abs() > 0.94 {
            crate::domain::view3d::Vec3::Y
        } else {
            crate::domain::view3d::Vec3::Z
        };
        let light_vp = crate::domain::view3d::Mat4::orthographic(radius, radius, 0.2, radius * 5.0)
            .mul(crate::domain::view3d::Mat4::look_at(
                light_eye, center, light_up,
            ));
        let tm_code = match self.tone_map {
            crate::domain::view3d::raytrace::ToneMapMode::AcesFilmic => 0.0,
            crate::domain::view3d::raytrace::ToneMapMode::Reinhard => 1.0,
            crate::domain::view3d::raytrace::ToneMapMode::Linear => 2.0,
        };
        let uniforms = SceneUniforms {
            view_proj: vp.cols,
            light_view_proj: light_vp.cols,
            camera_eye: [
                self.camera.eye.x,
                self.camera.eye.y,
                self.camera.eye.z,
                self.lighting.exposure,
            ],
            sun_dir: [
                self.lighting.sun_dir.x,
                self.lighting.sun_dir.y,
                self.lighting.sun_dir.z,
                self.lighting.sun_intensity,
            ],
            sun_color: [
                self.lighting.sun_color[0],
                self.lighting.sun_color[1],
                self.lighting.sun_color[2],
                active_lights as f32,
            ],
            sky_zenith: [
                self.lighting.sky_zenith[0],
                self.lighting.sky_zenith[1],
                self.lighting.sky_zenith[2],
                0.0,
            ],
            sky_horizon: [
                self.lighting.sky_horizon[0],
                self.lighting.sky_horizon[1],
                self.lighting.sky_horizon[2],
                0.0,
            ],
            ground_color: [
                self.lighting.ground_color[0],
                self.lighting.ground_color[1],
                self.lighting.ground_color[2],
                0.0,
            ],
            clip_min: [
                self.section_box.min.x,
                self.section_box.min.y,
                self.section_box.min.z,
                if self.section_box.enabled { 1.0 } else { 0.0 },
            ],
            clip_max: [
                self.section_box.max.x,
                self.section_box.max.y,
                self.section_box.max.z,
                0.0,
            ],
            flags: [
                style_id,
                u32::from(self.silhouettes),
                u32::from(self.ambient_shadows),
                u32::from(self.pipeline.target_linear),
            ],
            inv_size: [
                1.0 / w as f32,
                1.0 / h as f32,
                if self.real_time_shadows && self.lighting.sun_altitude_deg > 1.0 {
                    1.0
                } else {
                    0.0
                },
                tm_code,
            ],
            point_pos,
            point_col,
        };
        queue.write_buffer(&self.pipeline.uniform_buf, 0, bytemuck::bytes_of(&uniforms));

        let Ok(t_guard) = self.pipeline.targets.lock() else {
            return Vec::new();
        };
        let Some(targets) = t_guard.as_ref() else {
            return Vec::new();
        };
        let Ok(u_guard) = self.pipeline.uploaded.lock() else {
            return Vec::new();
        };

        // Pass 0: Real-time directional sun shadow map (1024×1024 Depth32Float) (4.7).
        if self.real_time_shadows && self.lighting.sun_altitude_deg > 1.0 {
            let mut spass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("trazo 3d pass0 shadow map"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.pipeline.shadow_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            spass.set_bind_group(0, &self.pipeline.uniform_group, &[]);
            if let Some(up) = u_guard.as_ref() {
                if let (Some(vb), Some(ib)) = (&up.opaque_vb, &up.opaque_ib)
                    && up.opaque_count > 0
                {
                    spass.set_pipeline(&self.pipeline.shadow_opaque_pipe);
                    spass.set_vertex_buffer(0, vb.slice(..));
                    spass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                    spass.draw_indexed(0..up.opaque_count, 0, 0..1);
                }
                if let Some(inst_vb) = &up.instance_vb
                    && up.instance_count > 0
                {
                    spass.set_pipeline(&self.pipeline.shadow_instanced_pipe);
                    spass.set_vertex_buffer(0, self.pipeline.cube_vb.slice(..));
                    spass.set_vertex_buffer(1, inst_vb.slice(..));
                    spass.set_index_buffer(
                        self.pipeline.cube_ib.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    spass.draw_indexed(0..UNIT_CUBE_INDICES.len() as u32, 0, 0..up.instance_count);
                }
            }
        }

        // Pass 1: Opaque + GPU-instanced geometry -> Color + G-buffer + Depth.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("trazo 3d pass1 opaque"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &targets.color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &targets.gbuf_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.pipeline.uniform_group, &[]);
            pass.set_bind_group(1, &self.pipeline.shadow_group, &[]);
            if let Some(up) = u_guard.as_ref() {
                if let (Some(vb), Some(ib)) = (&up.opaque_vb, &up.opaque_ib)
                    && up.opaque_count > 0
                {
                    pass.set_pipeline(&self.pipeline.opaque_pipe);
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..up.opaque_count, 0, 0..1);
                }
                if let Some(inst_vb) = &up.instance_vb
                    && up.instance_count > 0
                {
                    pass.set_pipeline(&self.pipeline.instanced_pipe);
                    pass.set_vertex_buffer(0, self.pipeline.cube_vb.slice(..));
                    pass.set_vertex_buffer(1, inst_vb.slice(..));
                    pass.set_index_buffer(
                        self.pipeline.cube_ib.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    pass.draw_indexed(0..UNIT_CUBE_INDICES.len() as u32, 0, 0..up.instance_count);
                }
            }
            // Section Box hatched caps (T-34) drawn right into Pass 1 color + G-buffer.
            if !self.cap_verts.is_empty() && !self.cap_indices.is_empty() {
                let cvb = create_init_buffer(
                    device,
                    queue,
                    "trazo 3d section caps vb",
                    wgpu::BufferUsages::VERTEX,
                    bytemuck::cast_slice(&self.cap_verts),
                );
                let cib = create_init_buffer(
                    device,
                    queue,
                    "trazo 3d section caps ib",
                    wgpu::BufferUsages::INDEX,
                    bytemuck::cast_slice(&self.cap_indices),
                );
                pass.set_pipeline(&self.pipeline.opaque_pipe);
                pass.set_vertex_buffer(0, cvb.slice(..));
                pass.set_index_buffer(cib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.cap_indices.len() as u32, 0, 0..1);
            }
        }

        // Pass 2: Translucent geometry (depth test, no depth write, alpha blend).
        if let Some(up) = u_guard.as_ref()
            && let (Some(vb), Some(ib)) = (&up.translucent_vb, &up.translucent_ib)
            && up.translucent_count > 0
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("trazo 3d pass2 translucent"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline.translucent_pipe);
            pass.set_bind_group(0, &self.pipeline.uniform_group, &[]);
            pass.set_bind_group(1, &self.pipeline.shadow_group, &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..up.translucent_count, 0, 0..1);
        }

        // Pass 4 (level lines) & Pass 5 (work plane grid).
        for (label, lines) in [
            ("trazo 3d pass4 level lines", &self.level_lines),
            ("trazo 3d pass5 work plane", &self.work_plane_lines),
        ] {
            if lines.is_empty() {
                continue;
            }
            let vb = create_init_buffer(
                device,
                queue,
                label,
                wgpu::BufferUsages::VERTEX,
                bytemuck::cast_slice(lines),
            );
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline.line_pipe);
            pass.set_bind_group(0, &self.pipeline.uniform_group, &[]);
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.draw(0..lines.len() as u32, 0..1);
        }

        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        // Pass 3: Screen-space edge detection (plane_id + depth silhouette) + SSAO -> egui framebuffer.
        let Ok(t_guard) = self.pipeline.targets.lock() else {
            return;
        };
        let Some(targets) = t_guard.as_ref() else {
            return;
        };
        pass.set_pipeline(&self.pipeline.post_pipe);
        pass.set_bind_group(0, &self.pipeline.uniform_group, &[]);
        pass.set_bind_group(1, &targets.post_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Convenience builder wrapping [`Gpu3DCallback`] into an `egui::PaintCallback`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_callback(
    rect: egui::Rect,
    pipeline: Arc<Gpu3DPipeline>,
    camera: Camera3D,
    viewport_px: [u32; 2],
    style: VisualStyle3D,
    silhouettes: bool,
    ambient_shadows: bool,
    real_time_shadows: bool,
    tone_map: crate::domain::view3d::raytrace::ToneMapMode,
    section_box: SectionBox3D,
    scene: &Scene3D,
    work_plane: WorkPlane3D,
    extra_lines: Vec<LineVertex3D>,
) -> egui::PaintCallback {
    let caps = crate::domain::view3d::caps::build_section_box_caps(scene, section_box);
    let mut level_lines = scene.level_lines.clone();
    level_lines.extend(caps.hatch_and_box_lines);
    level_lines.extend(extra_lines);
    egui_wgpu::Callback::new_paint_callback(
        rect,
        Gpu3DCallback {
            pipeline,
            camera,
            viewport_px,
            style,
            silhouettes,
            ambient_shadows,
            real_time_shadows,
            tone_map,
            scene_bounds: scene.bounds,
            section_box,
            cap_verts: caps.cap_verts,
            cap_indices: caps.cap_indices,
            level_lines,
            work_plane_lines: scene.work_plane_lines(work_plane),
            lighting: scene.lighting.clone(),
        },
    )
}
