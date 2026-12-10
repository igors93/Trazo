//! Interactive Native 3D Viewport integrated into `FloorPlanApp` (T-33, T-34, T-35).
//!
//! Uses the 5-pass `wgpu` pipeline (`gpu.rs`) when a GPU adapter is attached,
//! degrading seamlessly to the headless CPU reference rasterizer (`raster.rs`)
//! on low-VRAM or headless setups. Syncs live with 2D plan edits & selection,
//! supports Smart Orbit, 3D Window/Crossing selection, Fly Mode (`FY`),
//! interactive Axis Triad, Linked Side-by-Side 2D+3D view (`TD`) and optional
//! 3Dconnexion SpaceMouse HID navigation.

pub(crate) mod fly;
pub(crate) mod gizmo;
pub(crate) mod gpu;
pub(crate) mod orbit;
pub(crate) mod spacemouse;
pub(crate) mod triad;

use std::sync::Arc;

use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Vec2,
};
use eframe::egui_wgpu;

use crate::app::{FloorPlanApp, canvas::ViewTransform, theme::*};
use crate::domain::view3d::{
    Camera3D, DisciplineFilter3D, Projection3D, RasterOptions, Scene3D, SectionBox3D, Vec3,
    VisualStyle3D, WorkPlane3D, raster::rasterize,
};

/// Docked split-screen layout orientation for Linked 2D ↔ 3D mode (4.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Split3DOrientation {
    /// 2D plan on the left, live 3D viewport on the right.
    #[default]
    Horizontal,
    /// 2D plan on top, live 3D viewport on the bottom.
    Vertical,
}

/// Persistent state of the interactive 3D viewport inside `FloorPlanApp`.
pub(crate) struct View3DState {
    pub open: bool,
    /// Side-by-side or stacked 2D plan + live 3D viewport split (`TD`, T-35 / 4.2).
    pub linked_split: bool,
    pub split_orientation: Split3DOrientation,
    /// When enabled, selecting an element in 2D focuses the 3D camera target on it.
    pub follow_selection: bool,
    last_followed_selection: Option<crate::domain::element::Element>,
    pub scene: Scene3D,
    pub camera: Camera3D,
    pub filter: DisciplineFilter3D,
    pub style: VisualStyle3D,
    pub silhouettes: bool,
    pub ambient_shadows: bool,
    /// Real-time GPU directional sun shadow map (1024×1024 PCF) (4.7).
    pub real_time_shadows: bool,
    /// Tone-mapping operator (ACES Filmic / Reinhard / Linear) (4.7).
    pub tone_map: crate::domain::view3d::raytrace::ToneMapMode,
    pub section_box: SectionBox3D,
    pub work_plane: WorkPlane3D,
    pub force_cpu: bool,
    /// `PT` Paint mode: clicking a 3D face paints it with `active_paint` (T-34).
    pub paint_mode: bool,
    pub active_paint: crate::domain::view3d::textures::MaterialPaintSpec,
    pub paint_palette: Vec<crate::domain::view3d::textures::MaterialPaintSpec>,
    pub new_camera_name: String,
    /// `FY` FPS-style Fly Mode navigation (T-35).
    pub fly: fly::FlyModeState,
    /// Active 3D smart-orbit pivot point while dragging (T-35).
    orbit_pivot: Option<Vec3>,
    /// Active 3D Window/Crossing box-selection drag (T-35).
    box_select: Option<orbit::BoxSelect3D>,
    /// Direct 3D transform gizmos (wall height, opening sill/header, roof pitch, fixture XY) (4.1).
    pub show_gizmos: bool,
    gizmo: gizmo::Gizmo3DState,
    /// Read-only decimated point-cloud underlays (`PTS`, `XYZ`, `PLY`, `LAS`, `E57`) (4.8).
    pub point_clouds: Vec<crate::io::pointcloud::PointCloudUnderlay>,
    /// Interactive 4D construction schedule playback (Phase 6.5).
    pub timeline_4d_enabled: bool,
    pub timeline_4d_week: f32,
    pub timeline_4d_playing: bool,
    last_timeline_4d_key: u64,
    /// Optional 3Dconnexion SpaceMouse HID controller (T-35).
    spacemouse: spacemouse::SpaceMouseHandle,
    /// Last rendered 2D plan canvas rect for Linked 3D plan-crop synchronization.
    pub last_plan_rect: Option<Rect>,
    pub gpu: Option<Arc<gpu::Gpu3DPipeline>>,
    cpu_texture: Option<TextureHandle>,
    last_project_fp: u64,
    last_render_key: u64,
    fitted_once: bool,
}

impl Default for View3DState {
    fn default() -> Self {
        Self {
            open: false,
            linked_split: false,
            split_orientation: Split3DOrientation::Horizontal,
            follow_selection: false,
            last_followed_selection: None,
            scene: Scene3D::default(),
            camera: Camera3D::default(),
            filter: DisciplineFilter3D::All,
            style: VisualStyle3D::Shaded,
            silhouettes: true,
            ambient_shadows: true,
            real_time_shadows: true,
            tone_map: crate::domain::view3d::raytrace::ToneMapMode::AcesFilmic,
            section_box: SectionBox3D::default(),
            work_plane: WorkPlane3D::default(),
            force_cpu: false,
            paint_mode: false,
            active_paint: crate::domain::view3d::textures::MaterialPaintSpec::default(),
            paint_palette: crate::domain::view3d::textures::MaterialPaintSpec::preset_palette(),
            new_camera_name: String::new(),
            fly: fly::FlyModeState::default(),
            orbit_pivot: None,
            box_select: None,
            show_gizmos: true,
            gizmo: gizmo::Gizmo3DState::default(),
            point_clouds: Vec::new(),
            timeline_4d_enabled: false,
            timeline_4d_week: 0.0,
            timeline_4d_playing: false,
            last_timeline_4d_key: 0,
            spacemouse: spacemouse::SpaceMouseHandle::default(),
            last_plan_rect: None,
            gpu: None,
            cpu_texture: None,
            last_project_fp: 0,
            last_render_key: 0,
            fitted_once: false,
        }
    }
}

impl View3DState {
    pub(crate) fn attach_wgpu(&mut self, state: &egui_wgpu::RenderState) {
        self.gpu = Some(gpu::Gpu3DPipeline::from_render_state(state));
    }

    pub(crate) fn invalidate_scene(&mut self) {
        self.last_project_fp = 0;
        self.last_render_key = 0;
    }

    pub(crate) fn reset_for_project(&mut self) {
        self.invalidate_scene();
        self.scene = Scene3D::default();
        self.cpu_texture = None;
        self.fitted_once = false;
        self.orbit_pivot = None;
        self.box_select = None;
        self.gizmo.cancel();
    }

    pub(crate) fn fit_camera(&mut self) {
        self.camera = Camera3D::fit_bounds(self.scene.bounds, self.camera.projection);
        self.section_box = SectionBox3D::from_bounds(self.scene.bounds);
        self.fitted_once = true;
    }

    pub(crate) fn pan_by(&mut self, dx: f32, dy: f32) {
        let (_, right, up) = self.camera.basis();
        let dist = self.camera.eye.sub(self.camera.target).length().max(1.0);
        let scale = dist * 0.0018;
        let shift = right.scale(-dx * scale).add(up.scale(dy * scale));
        self.camera.eye = self.camera.eye.add(shift);
        self.camera.target = self.camera.target.add(shift);
    }

    pub(crate) fn focus_on_bounds(&mut self, bounds: crate::domain::view3d::Aabb3) {
        if !bounds.is_valid() {
            return;
        }
        let center = bounds.center();
        let radius = bounds.radius().max(1.2);
        let dir = self.camera.eye.sub(self.camera.target).normalized();
        let dir = if dir.length() > 1e-3 {
            dir
        } else {
            Vec3::new(0.62, -0.62, 0.48).normalized()
        };
        let dist = (radius * 2.8).clamp(2.2, 45.0);
        self.camera.target = center;
        self.camera.eye = center.add(dir.scale(dist));
        self.camera.ortho_half_height = (radius * 1.6).clamp(1.5, 40.0);
    }

    pub(crate) fn zoom_by(&mut self, scroll_y: f32) {
        let factor = (-scroll_y * 0.0018).exp().clamp(0.5, 2.0);
        match self.camera.projection {
            Projection3D::Axonometric => {
                self.camera.ortho_half_height =
                    (self.camera.ortho_half_height * factor).clamp(1.0, 120.0);
            }
            Projection3D::Perspective { .. } => {
                let offset = self.camera.eye.sub(self.camera.target);
                let next_dist = (offset.length() * factor).clamp(0.8, 250.0);
                self.camera.eye = self.camera.target.add(offset.normalized().scale(next_dist));
            }
        }
    }
}

impl FloorPlanApp {
    pub(crate) fn sync_3d_scene(&mut self) {
        let fp = Scene3D::project_fingerprint(&self.project, self.view3d.filter);
        let timeline_key = if self.view3d.timeline_4d_enabled {
            1_u64 | (((self.view3d.timeline_4d_week * 4.0).round() as u64) << 1)
        } else {
            0
        };
        if fp != self.view3d.last_project_fp || timeline_key != self.view3d.last_timeline_4d_key {
            self.view3d.last_project_fp = fp;
            self.view3d.last_timeline_4d_key = timeline_key;
            if self.view3d.timeline_4d_enabled {
                // Rebuild fresh geometry before applying 4D week filter so earlier
                // hidden/tinted fragments restore cleanly when scrubbing backwards.
                self.view3d.scene = Scene3D::build(&self.project, self.view3d.filter);
                self.view3d
                    .scene
                    .apply_4d_week_filter(&self.project, f64::from(self.view3d.timeline_4d_week));
            } else {
                self.view3d
                    .scene
                    .update_incremental(&self.project, self.view3d.filter);
            }
            if !self.view3d.fitted_once {
                self.view3d.fit_camera();
            }
        }
        if self.view3d.follow_selection && self.selection != self.view3d.last_followed_selection {
            self.view3d.last_followed_selection = self.selection;
            if let Some(el) = self.selection
                && let Some(bounds) = self.view3d.scene.element_bounds(el)
            {
                self.view3d.focus_on_bounds(bounds);
            }
        }
    }

    pub(crate) fn view3d_window(&mut self, ctx: &egui::Context) {
        if !self.view3d.open || self.view3d.linked_split {
            return;
        }
        let mut open = self.view3d.open;
        egui::Window::new("Vista 3D Nativa (wgpu)")
            .id(egui::Id::unique("trazo_view_3d"))
            .open(&mut open)
            .resizable(true)
            .default_size([860.0, 560.0])
            .show(ctx, |ui| {
                self.show_view3d_contents(ui);
            });
        self.view3d.open = open;
    }

    /// Renders the full interactive 3D viewport (controls + GPU/CPU canvas +
    /// Smart Orbit + 3D Box Select + Fly Mode + Axis Triad + SpaceMouse),
    /// reusable both inside the floating window and docked side-by-side in
    /// Linked 3D mode (`TD`).
    pub(crate) fn show_view3d_contents(&mut self, ui: &mut egui::Ui) {
        self.sync_3d_scene();

        // Linked 3D plan-crop sync: keep Section Box aligned with active floor
        // and visible 2D canvas crop when `sync_with_plan` is enabled (T-35).
        if self.view3d.section_box.enabled && self.view3d.section_box.sync_with_plan {
            if let Some(fl) = self.project.active_floor() {
                self.view3d.section_box.min.z = (fl.elevation_m - 0.25) as f32;
                self.view3d.section_box.max.z =
                    (fl.elevation_m + fl.ceiling_height_m + 0.25) as f32;
            }
            if self.view3d.linked_split
                && let Some(plan_rect) = self.view3d.last_plan_rect
                && self.scale > 1e-3
            {
                let view = ViewTransform {
                    rect: plan_rect,
                    scale: self.scale,
                    pan: self.pan,
                };
                let tl = view.to_world(plan_rect.min);
                let br = view.to_world(plan_rect.max);
                self.view3d.section_box.min.x = tl.x.min(br.x) as f32;
                self.view3d.section_box.max.x = tl.x.max(br.x) as f32;
                self.view3d.section_box.min.y = (-tl.y.max(br.y)) as f32;
                self.view3d.section_box.max.y = (-tl.y.min(br.y)) as f32;
            }
        }

        // Poll optional 3Dconnexion SpaceMouse HID controller (non-blocking).
        if let Some(sample) = self.view3d.spacemouse.poll()
            && sample.is_active()
        {
            let dt = ui.input(|i| i.stable_dt);
            spacemouse::apply_spacemouse(&mut self.view3d.camera, sample, dt);
            ui.ctx().request_repaint();
        }

        // Top 3D control bar: discipline filter, visual style, navigation modes, status.
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Disciplina:").size(11.5).color(TEXT_2));
            egui::ComboBox::from_id_salt("view3d_discipline")
                .selected_text(self.view3d.filter.label())
                .show_ui(ui, |ui| {
                    for f in DisciplineFilter3D::ALL {
                        ui.selectable_value(&mut self.view3d.filter, f, f.label());
                    }
                });

            egui::ComboBox::from_id_salt("view3d_style")
                .selected_text(self.view3d.style.label())
                .show_ui(ui, |ui| {
                    for s in VisualStyle3D::ALL {
                        ui.selectable_value(&mut self.view3d.style, s, s.label());
                    }
                });

            if ui.small_button("Enquadrar").clicked() {
                self.view3d.fit_camera();
            }

            let is_persp = matches!(
                self.view3d.camera.projection,
                Projection3D::Perspective { .. }
            );
            if ui
                .selectable_label(
                    is_persp,
                    if is_persp {
                        "Perspectiva"
                    } else {
                        "Axonométrica"
                    },
                )
                .clicked()
            {
                self.view3d.camera.projection = if is_persp {
                    Projection3D::Axonometric
                } else {
                    Projection3D::default()
                };
            }

            ui.checkbox(&mut self.view3d.silhouettes, "Silhuetas");
            ui.checkbox(&mut self.view3d.ambient_shadows, "SSAO");
            ui.checkbox(&mut self.view3d.real_time_shadows, "Sombras")
                .on_hover_text("Mapa de sombras solar em tempo real na GPU (PCF 3×3)");
            ui.checkbox(&mut self.view3d.timeline_4d_enabled, "4D Obra")
                .on_hover_text("Simulação 4D semana a semana do cronograma de obra no modelo 3D");
            egui::ComboBox::from_id_salt("view3d_tonemap")
                .selected_text(self.view3d.tone_map.label())
                .width(92.0)
                .show_ui(ui, |ui| {
                    for tm in crate::domain::view3d::raytrace::ToneMapMode::ALL {
                        ui.selectable_value(&mut self.view3d.tone_map, tm, tm.label());
                    }
                });
            ui.checkbox(
                &mut self.view3d.scene.lighting.interior_lights_on,
                "Luzes internas",
            )
            .on_hover_text("Iluminação artificial interna vinculada às luminárias elétricas");
            ui.label(RichText::new("Sol:").size(11.0).color(TEXT_2));
            if ui
                .add(
                    egui::DragValue::new(&mut self.project.comfort.solar.hour)
                        .range(5.0..=22.0)
                        .speed(0.15)
                        .max_decimals(1)
                        .suffix("h"),
                )
                .on_hover_text("Hora solar física (azimute/altitude sincronizados com o Estudo Solar)")
                .changed()
            {
                self.view3d.invalidate_scene();
            }
            ui.label(RichText::new("Exp.:").size(11.0).color(TEXT_2));
            ui.add(
                egui::DragValue::new(&mut self.view3d.scene.lighting.exposure)
                    .range(0.4..=2.2)
                    .speed(0.03)
                    .max_decimals(2),
            );
            if ui
                .selectable_label(self.view3d.section_box.enabled, "Section Box (BX)")
                .clicked()
            {
                self.view3d.section_box.enabled = !self.view3d.section_box.enabled;
            }
            if ui
                .selectable_label(self.view3d.paint_mode, "Pintar Face (PT)")
                .clicked()
            {
                self.view3d.paint_mode = !self.view3d.paint_mode;
            }
            if ui
                .selectable_label(self.view3d.show_gizmos, "Gizmo 3D")
                .on_hover_text(
                    "Alças interativas 3D para altura de paredes, peitoril/topo de aberturas, cumeeira e posição de mobiliário",
                )
                .clicked()
            {
                self.view3d.show_gizmos = !self.view3d.show_gizmos;
            }
            if ui
                .selectable_label(self.view3d.fly.active, "Fly Mode (FY)")
                .on_hover_text("Navegação FPS: WASD/QE + arraste para olhar + roda para velocidade")
                .clicked()
            {
                self.view3d.fly.toggle(&mut self.view3d.camera);
            }
            if ui
                .selectable_label(self.view3d.linked_split, "3D Vinculado (TD)")
                .on_hover_text("Dividir a tela lado a lado: Planta 2D + Vista 3D ao vivo")
                .clicked()
            {
                self.view3d.linked_split = !self.view3d.linked_split;
                if self.view3d.linked_split {
                    self.view3d.open = true;
                }
            }
            ui.checkbox(&mut self.view3d.force_cpu, "CPU ref.");

            if ui.small_button("Exportar PNG").clicked() {
                let buf = rasterize(
                    &self.view3d.scene,
                    &self.view3d.camera,
                    RasterOptions {
                        width: 1280,
                        height: 800,
                        style: self.view3d.style,
                        silhouettes: self.view3d.silhouettes,
                        ambient_shadows: self.view3d.ambient_shadows,
                        section_box: self.view3d.section_box,
                        work_plane: self.view3d.work_plane,
                        selected: self.selection,
                        budget_ms: None,
                    },
                );
                if let Ok(png) = buf.to_png_bytes()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("PNG", &["png"])
                        .set_file_name("vista-3d.png")
                        .save_file()
                {
                    match std::fs::write(&path, png) {
                        Ok(()) => self.message = format!("Vista 3D salva em {}.", path.display()),
                        Err(e) => self.message = format!("Erro ao salvar PNG 3D: {e}"),
                    }
                }
            }
            if ui
                .small_button("Ray-Trace PNG")
                .on_hover_text(
                    "Renderizar imagem arquitetônica com BVH Ray-Tracing (sombras suaves, AO e reflexos)",
                )
                .clicked()
            {
                let buf = crate::domain::view3d::raytrace::raytrace_still(
                    &self.view3d.scene,
                    &self.view3d.camera,
                    crate::domain::view3d::raytrace::RaytraceOptions {
                        width: 960,
                        height: 600,
                        samples_per_pixel: 2,
                        ao_rays: 6,
                        max_bounces: 2,
                        section_box: self.view3d.section_box,
                        tone_map: self.view3d.tone_map,
                        exposure: self.view3d.scene.lighting.exposure,
                        ..Default::default()
                    },
                );
                if let Ok(png) = buf.to_png_bytes()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("PNG", &["png"])
                        .set_file_name("render-raytrace.png")
                        .save_file()
                {
                    match std::fs::write(&path, png) {
                        Ok(()) => {
                            self.message = format!(
                                "Render Ray-Trace salvo em {} ({} spp · {:.0} ms · {} raios).",
                                path.display(),
                                buf.samples_done,
                                buf.render_ms,
                                buf.rays_cast
                            );
                        }
                        Err(e) => self.message = format!("Erro ao salvar Ray-Trace PNG: {e}"),
                    }
                }
            }
            if ui
                .small_button("Lote Câmeras")
                .on_hover_text("Renderizar em lote todas as câmeras 3D salvas em PNG de alta resolução")
                .clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                match crate::domain::view3d::raytrace::batch_render_cameras(
                    &self.project,
                    self.view3d.filter,
                    &dir,
                    1280,
                    800,
                    true,
                ) {
                    Ok(files) => {
                        self.message = format!(
                            "{} render(s) exportado(s) em {}.",
                            files.len(),
                            dir.display()
                        );
                    }
                    Err(e) => self.message = e,
                }
            }
            ui.menu_button("Exportar 3D ▾", |ui| {
                if ui.button("glTF Binário (.glb — PBR)").clicked() {
                    ui.close();
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("glTF Binary", &["glb"])
                        .set_file_name("modelo-3d.glb")
                        .save_file()
                    {
                        match crate::io::mesh_export::export_glb_scene(&self.view3d.scene, &path) {
                            Ok(st) => {
                                self.message = format!(
                                    "GLB exportado em {} ({} nós, {} triângulos).",
                                    path.display(),
                                    st.nodes,
                                    st.triangles
                                );
                            }
                            Err(e) => self.message = e,
                        }
                    }
                }
                if ui.button("glTF JSON (.gltf)").clicked() {
                    ui.close();
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("glTF JSON", &["gltf"])
                        .set_file_name("modelo-3d.gltf")
                        .save_file()
                    {
                        match crate::io::mesh_export::export_gltf_scene(&self.view3d.scene, &path) {
                            Ok(st) => {
                                self.message = format!(
                                    "glTF exportado em {} ({} nós, {} triângulos).",
                                    path.display(),
                                    st.nodes,
                                    st.triangles
                                );
                            }
                            Err(e) => self.message = e,
                        }
                    }
                }
                if ui.button("Wavefront OBJ + MTL (.obj)").clicked() {
                    ui.close();
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Wavefront OBJ", &["obj"])
                        .set_file_name("modelo-3d.obj")
                        .save_file()
                    {
                        match crate::io::mesh_export::export_obj_scene(&self.view3d.scene, &path) {
                            Ok(st) => {
                                self.message = format!(
                                    "OBJ + MTL exportado em {} ({} triângulos).",
                                    path.display(),
                                    st.triangles
                                );
                            }
                            Err(e) => self.message = e,
                        }
                    }
                }
                if ui.button("STL Binário (.stl — Impressão 3D)").clicked() {
                    ui.close();
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Binary STL", &["stl"])
                        .set_file_name("modelo-3d.stl")
                        .save_file()
                    {
                        match crate::io::mesh_export::export_stl_scene(&self.view3d.scene, &path) {
                            Ok(st) => {
                                self.message = format!(
                                    "STL exportado em {} ({} triângulos).",
                                    path.display(),
                                    st.triangles
                                );
                            }
                            Err(e) => self.message = e,
                        }
                    }
                }
            });
            if ui
                .small_button("Nuvem de Pontos…")
                .on_hover_text("Importar nuvem de pontos (PTS, XYZ, PLY, LAS, E57) com decimação octree")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Nuvem de Pontos", &["pts", "xyz", "ply", "las", "e57"])
                    .pick_file()
            {
                match crate::io::pointcloud::import_point_cloud(
                    &path,
                    crate::io::pointcloud::PointCloudBudget::default(),
                    self.project.georeference.site(),
                ) {
                    Ok(cloud) => {
                        let note_suffix: String = [cloud.notes.clone(), cloud.placement_note()]
                            .into_iter()
                            .flatten()
                            .map(|n| format!(" [{n}]"))
                            .collect();
                        let dims = cloud.bounds.size();
                        self.message = format!(
                            "Nuvem {} ({}, {}) carregada: {} pontos decimados de {} (voxel {:.0} cm, {:.1}×{:.1}×{:.1} m).{}",
                            cloud.name,
                            cloud.format.label(),
                            cloud.source_path.display(),
                            cloud.points.len(),
                            cloud.original_count,
                            cloud.voxel_size_m * 100.0,
                            dims.x,
                            dims.y,
                            dims.z,
                            note_suffix,
                        );
                        self.view3d.point_clouds.push(cloud);
                    }
                    Err(e) => self.message = e,
                }
            }
            if !self.view3d.point_clouds.is_empty()
                && ui.small_button("Limpar nuvens").clicked()
            {
                self.view3d.point_clouds.clear();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let st = self.view3d.scene.stats;
                let mode = if !self.view3d.force_cpu && self.view3d.gpu.is_some() {
                    let kb = self
                        .view3d
                        .gpu
                        .as_ref()
                        .map_or(0, |g| g.vram_bytes() / 1024);
                    format!("wgpu 5-pass · {kb} KB VRAM")
                } else {
                    "CPU ref.".to_owned()
                };
                let sm_badge = self
                    .view3d
                    .spacemouse
                    .connected_name()
                    .map(|n| format!(" · {n}"))
                    .unwrap_or_default();
                ui.label(
                    RichText::new(format!(
                        "{mode}{sm_badge} · {} tri · {} inst · {:.1} ms",
                        st.opaque_triangles + st.translucent_triangles,
                        st.instances,
                        st.build_ms
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
            });
        });

        // Interactive 4D construction schedule playback bar (Phase 6.5).
        if self.view3d.timeline_4d_enabled {
            let sched = self.project.construction_schedule();
            let max_w = (sched.total_weeks.max(1)) as f32;
            if self.view3d.timeline_4d_playing {
                let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.25);
                self.view3d.timeline_4d_week += dt * 1.25;
                if self.view3d.timeline_4d_week >= max_w {
                    self.view3d.timeline_4d_week = max_w;
                    self.view3d.timeline_4d_playing = false;
                }
                ui.ctx().request_repaint();
            }
            self.view3d.timeline_4d_week = self.view3d.timeline_4d_week.clamp(0.0, max_w);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Linha do Tempo 4D:")
                        .font(strong(11.5))
                        .color(ACCENT_TEXT),
                );
                if ui
                    .small_button(if self.view3d.timeline_4d_playing {
                        "⏸ Pausar"
                    } else {
                        "▶ Reproduzir"
                    })
                    .clicked()
                {
                    if !self.view3d.timeline_4d_playing
                        && self.view3d.timeline_4d_week >= max_w - 0.05
                    {
                        self.view3d.timeline_4d_week = 0.0;
                    }
                    self.view3d.timeline_4d_playing = !self.view3d.timeline_4d_playing;
                }
                if ui.small_button("⏮ S0").clicked() {
                    self.view3d.timeline_4d_playing = false;
                    self.view3d.timeline_4d_week = 0.0;
                }
                ui.add(
                    egui::Slider::new(&mut self.view3d.timeline_4d_week, 0.0..=max_w)
                        .prefix("Semana ")
                        .max_decimals(1),
                );
                let cur_w = f64::from(self.view3d.timeline_4d_week);
                let active_stages: Vec<&str> =
                    crate::domain::construction::shopping::ConstructionStage::ALL
                        .iter()
                        .filter(|&&st| {
                            let (s, e) = crate::domain::construction::schedule::stage_week_window(
                                &sched, st,
                            );
                            cur_w >= s && cur_w <= e
                        })
                        .map(|st| st.label())
                        .collect();
                let stage_text = if active_stages.is_empty() {
                    "Obra concluída".to_owned()
                } else {
                    format!("Em execução (âmbar): {}", active_stages.join(" · "))
                };
                ui.label(RichText::new(stage_text).size(11.0).color(WARNING));
            });
        }

        // Second bar (T-34): Perspective lens + Saved Cameras + Work Plane toggle.
        ui.horizontal_wrapped(|ui| {
            if let Projection3D::Perspective {
                mut focal_length_mm,
                ..
            } = self.view3d.camera.projection
            {
                ui.label(RichText::new("Foco:").size(11.0).color(TEXT_2));
                if ui
                    .add(
                        egui::DragValue::new(&mut focal_length_mm)
                            .speed(1.0)
                            .range(16.0..=120.0)
                            .suffix(" mm"),
                    )
                    .changed()
                {
                    self.view3d.camera.projection = Projection3D::from_focal_mm(focal_length_mm);
                }
                ui.label(RichText::new("Olho Z:").size(11.0).color(TEXT_2));
                ui.add(
                    egui::DragValue::new(&mut self.view3d.camera.eye.z)
                        .speed(0.1)
                        .range(0.3..=30.0)
                        .suffix(" m"),
                );
                ui.separator();
            }

            ui.add(
                egui::TextEdit::singleline(&mut self.view3d.new_camera_name)
                    .desired_width(110.0)
                    .hint_text("Nome da câmera"),
            );
            if ui.small_button("+ Salvar Câmera").clicked() {
                let eye_plan = crate::domain::geometry::Point::new(
                    f64::from(self.view3d.camera.eye.x),
                    -f64::from(self.view3d.camera.eye.y),
                );
                let target_plan = crate::domain::geometry::Point::new(
                    f64::from(self.view3d.camera.target.x),
                    -f64::from(self.view3d.camera.target.y),
                );
                let (ortho, focal) = match self.view3d.camera.projection {
                    Projection3D::Axonometric => (true, 35.0),
                    Projection3D::Perspective {
                        focal_length_mm, ..
                    } => (false, focal_length_mm),
                };
                let prev = self.project.clone();
                let cam_name = self.view3d.new_camera_name.clone();
                match self.project.add_camera_3d(
                    &cam_name,
                    eye_plan,
                    f64::from(self.view3d.camera.eye.z),
                    target_plan,
                    f64::from(self.view3d.camera.target.z),
                    focal,
                    ortho,
                    self.view3d.style,
                    None,
                ) {
                    Ok(_) => {
                        self.view3d.new_camera_name.clear();
                        self.record_change(prev);
                        self.message =
                            "Câmera 3D salva na planta (exportável para prancha PDF).".to_owned();
                    }
                    Err(e) => self.message = e,
                }
            }

            if !self.project.views.cameras_3d.is_empty() {
                let cams = self.project.views.cameras_3d.clone();
                egui::ComboBox::from_id_salt("view3d_saved_cams")
                    .selected_text(format!("Câmeras ({})", cams.len()))
                    .show_ui(ui, |ui| {
                        for cam in &cams {
                            ui.horizontal(|ui| {
                                if ui.button(&cam.name).clicked() {
                                    self.view3d.camera = cam.to_camera_3d();
                                    self.view3d.style = cam.style;
                                }
                                if ui.small_button("×").clicked() {
                                    let prev = self.project.clone();
                                    if self.project.remove_camera_3d(cam.id) {
                                        self.record_change(prev);
                                    }
                                }
                            });
                        }
                    });
                if ui.small_button("Prancha PDF (Câmera)").clicked()
                    && let Some(cam) = cams.last()
                    && let Ok(svg) = crate::domain::views::camera_3d_svg(&self.project, cam)
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("PDF", &["pdf"])
                        .set_file_name(format!("{}.pdf", cam.name.to_lowercase().replace(' ', "-")))
                        .save_file()
                {
                    match crate::domain::views::export_view_pdf(&svg, &path) {
                        Ok(()) => {
                            self.message = format!("Prancha 3D PDF salva em {}.", path.display())
                        }
                        Err(e) => self.message = e,
                    }
                }
            }

            if self.view3d.work_plane.visible {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "Plano de Trabalho: {:?} ({:.2} m)",
                        self.view3d.work_plane.axis, self.view3d.work_plane.offset_m
                    ))
                    .size(11.0)
                    .color(ACCENT_TEXT),
                );
                if ui.small_button("Ocultar plano").clicked() {
                    self.view3d.work_plane.visible = false;
                }
            }
        });

        // Section Box 6-face interactive handles & plan sync (T-34).
        if self.view3d.section_box.enabled {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Section Box:")
                        .font(strong(11.0))
                        .color(ACCENT_TEXT),
                );
                let sb = &mut self.view3d.section_box;
                ui.label("X:");
                ui.add(egui::DragValue::new(&mut sb.min.x).speed(0.1).suffix("m"));
                ui.add(egui::DragValue::new(&mut sb.max.x).speed(0.1).suffix("m"));
                ui.label("Y:");
                ui.add(egui::DragValue::new(&mut sb.min.y).speed(0.1).suffix("m"));
                ui.add(egui::DragValue::new(&mut sb.max.y).speed(0.1).suffix("m"));
                ui.label("Z:");
                ui.add(egui::DragValue::new(&mut sb.min.z).speed(0.1).suffix("m"));
                ui.add(egui::DragValue::new(&mut sb.max.z).speed(0.1).suffix("m"));
                if ui.small_button("Resetar").clicked() {
                    let mut fresh = SectionBox3D::from_bounds(self.view3d.scene.bounds);
                    fresh.enabled = true;
                    *sb = fresh;
                }
                ui.checkbox(&mut sb.sync_with_plan, "Sincronizar com Planta");
            });
        }

        // `PT` Paint palette bar (T-34).
        if self.view3d.paint_mode {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Pintar Face (PT):")
                        .font(strong(11.0))
                        .color(ACCENT_TEXT),
                );
                for mat in &self.view3d.paint_palette {
                    let selected = self.view3d.active_paint.name == mat.name;
                    if ui.selectable_label(selected, &mat.name).clicked() {
                        self.view3d.active_paint = mat.clone();
                    }
                }
                if ui.small_button("Carregar PNG/JPEG…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Textura", &["png", "jpg", "jpeg"])
                        .pick_file()
                    && let Ok(bytes) = std::fs::read(&path)
                {
                    let name = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Textura")
                        .to_owned();
                    match crate::domain::view3d::textures::MaterialPaintSpec::from_image_bytes(
                        name, &bytes, 0.60,
                    ) {
                        Ok(spec) => {
                            self.view3d.active_paint = spec.clone();
                            self.view3d.paint_palette.push(spec);
                        }
                        Err(e) => self.message = e,
                    }
                }
            });
        }

        ui.add_space(4.0);
        let avail = ui.available_size().max(Vec2::new(260.0, 220.0));
        let (response, painter) = ui.allocate_painter(avail, Sense::click_and_drag());
        let rect = response.rect;

        let scroll = if response.hovered() {
            ui.input(|i| i.smooth_scroll_delta.y)
        } else {
            0.0
        };
        let delta = ui.input(|i| i.pointer.delta());
        let alt_down = ui.input(|i| i.modifiers.alt);
        let shift_down = ui.input(|i| i.modifiers.shift);

        // Navigation mode: Fly Mode (`FY`) vs Smart Orbit + Pan + Zoom + 3D Box Select.
        if self.view3d.fly.active {
            let look_delta = if response.dragged_by(egui::PointerButton::Primary)
                || response.dragged_by(egui::PointerButton::Secondary)
            {
                delta
            } else {
                Vec2::ZERO
            };
            if self.view3d.fly.update_from_egui(
                ui.ctx(),
                &mut self.view3d.camera,
                look_delta,
                scroll,
            ) {
                ui.ctx().request_repaint();
            }
            self.view3d.orbit_pivot = None;
            self.view3d.box_select = None;
        } else {
            if scroll.abs() > 0.0 {
                self.view3d.zoom_by(scroll);
            }

            let orbiting = response.dragged_by(egui::PointerButton::Secondary)
                || (response.dragged_by(egui::PointerButton::Primary) && alt_down);
            if orbiting {
                let pivot = match self.view3d.orbit_pivot {
                    Some(p) => p,
                    None => {
                        let pointer = ui.input(|i| i.pointer.interact_pos());
                        let selected = self.selected();
                        let p = orbit::resolve_orbit_pivot(
                            &self.view3d.scene,
                            &self.view3d.camera,
                            rect,
                            pointer,
                            &selected,
                            self.view3d.section_box,
                        );
                        self.view3d.orbit_pivot = Some(p);
                        p
                    }
                };
                orbit::orbit_around_pivot(&mut self.view3d.camera, pivot, delta.x, delta.y);
            } else {
                self.view3d.orbit_pivot = None;
                if response.dragged_by(egui::PointerButton::Middle) {
                    self.view3d.pan_by(delta.x, delta.y);
                } else if !self.view3d.paint_mode && !self.view3d.gizmo.is_dragging() {
                    // 3D Window (left→right, blue) / Crossing (right→left, green) box selection.
                    if response.drag_started_by(egui::PointerButton::Primary)
                        && let Some(pos) = response.interact_pointer_pos()
                        && !(self.view3d.show_gizmos
                            && gizmo::hits_any_handle(
                                &self.project,
                                self.selection,
                                &self.view3d.camera,
                                rect,
                                pos,
                            ))
                    {
                        self.view3d.box_select = Some(orbit::BoxSelect3D {
                            start: pos,
                            end: pos,
                        });
                    } else if response.dragged_by(egui::PointerButton::Primary)
                        && let Some(pos) = response.interact_pointer_pos()
                        && let Some(bs) = self.view3d.box_select.as_mut()
                    {
                        bs.end = pos;
                    } else if response.drag_stopped_by(egui::PointerButton::Primary)
                        && let Some(bs) = self.view3d.box_select.take()
                        && bs.start.distance(bs.end) >= 6.0
                    {
                        let mut picked = orbit::elements_in_box_3d(
                            &self.view3d.scene,
                            &self.view3d.camera,
                            rect,
                            bs,
                            self.view3d.section_box,
                        );
                        picked.retain(|el| self.selection_allowed_in_discipline(*el));
                        if shift_down {
                            let mut combined = self.selected();
                            for el in picked {
                                if !combined.contains(&el) {
                                    combined.push(el);
                                }
                            }
                            picked = combined;
                        }
                        let mode = if bs.is_crossing() {
                            "Crossing"
                        } else {
                            "Window"
                        };
                        let count = picked.len();
                        self.set_selection_set(picked);
                        self.sync_inspector_fields();
                        self.message = format!("Seleção 3D ({mode}): {count} elemento(s).");
                    }
                }
            }
        }

        let ppp = ui.ctx().pixels_per_point();
        let raw_w = (rect.width() * ppp).max(64.0);
        let raw_h = (rect.height() * ppp).max(64.0);
        // Scale uniformly when clamping to 2048 px so ultrawide/4K HiDPI
        // viewports keep exact aspect ratio and BVH picking alignment.
        let downscale = (2048.0 / raw_w.max(raw_h)).min(1.0);
        let px_w = (raw_w * downscale).round().clamp(64.0, 2048.0) as u32;
        let px_h = (raw_h * downscale).round().clamp(64.0, 2048.0) as u32;

        let mut cloud_lines = Vec::new();
        for cloud in &self.view3d.point_clouds {
            cloud_lines.extend(cloud.to_3d_line_ticks(20_000, 0.03));
        }

        let used_gpu = if !self.view3d.force_cpu
            && let Some(gpu_pipe) = self.view3d.gpu.as_ref().map(Arc::clone)
            && gpu_pipe.sync_scene(&self.view3d.scene)
        {
            painter.add(gpu::paint_callback(
                rect,
                gpu_pipe,
                self.view3d.camera,
                [px_w, px_h],
                self.view3d.style,
                self.view3d.silhouettes,
                self.view3d.ambient_shadows,
                self.view3d.real_time_shadows,
                self.view3d.tone_map,
                self.view3d.section_box,
                &self.view3d.scene,
                self.view3d.work_plane,
                cloud_lines,
            ));
            true
        } else {
            false
        };

        if !used_gpu {
            // Graceful CPU reference fallback (progressive budget when dragging).
            let cpu_scale = (720.0 / rect.width().max(rect.height()).max(1.0)).min(1.0);
            let render_w = (rect.width() * cpu_scale).round().clamp(160.0, 720.0) as u32;
            let render_h = (rect.height() * cpu_scale).round().clamp(120.0, 720.0) as u32;
            let dragging = response.dragged();
            let key = self.view3d_render_key(render_w, render_h, dragging);
            if self.view3d.last_render_key != key || self.view3d.cpu_texture.is_none() {
                self.view3d.last_render_key = key;
                let buf = rasterize(
                    &self.view3d.scene,
                    &self.view3d.camera,
                    RasterOptions {
                        width: render_w,
                        height: render_h,
                        style: self.view3d.style,
                        silhouettes: self.view3d.silhouettes,
                        ambient_shadows: self.view3d.ambient_shadows,
                        section_box: self.view3d.section_box,
                        work_plane: self.view3d.work_plane,
                        selected: self.selection,
                        budget_ms: dragging.then_some(25.0),
                    },
                );
                let img = ColorImage::from_rgba_unmultiplied(
                    [buf.width as usize, buf.height as usize],
                    &buf.rgba,
                );
                self.view3d.cpu_texture = Some(ui.ctx().load_texture(
                    "trazo_view3d_cpu",
                    img,
                    egui::TextureOptions::LINEAR,
                ));
            }
            if let Some(tex) = &self.view3d.cpu_texture {
                painter.image(
                    tex.id(),
                    rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        }

        // Paint active 3D Window / Crossing selection marquee overlay.
        if let Some(bs) = self.view3d.box_select
            && bs.start.distance(bs.end) >= 3.0
        {
            let sel_rect = bs.rect().intersect(rect);
            let (fill, stroke_col) = if bs.is_crossing() {
                (
                    Color32::from_rgba_unmultiplied(46, 160, 88, 36),
                    Color32::from_rgb(38, 145, 78),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(42, 118, 220, 36),
                    Color32::from_rgb(35, 108, 210),
                )
            };
            painter.rect_filled(sel_rect, 1.0, fill);
            painter.rect_stroke(
                sel_rect,
                1.0,
                Stroke::new(1.25, stroke_col),
                egui::StrokeKind::Inside,
            );
        }

        // Interactive 3D Transform Gizmos (wall height, opening sill/header,
        // roof ridge pitch, and fixture XY position) (4.1).
        let gizmo_enabled =
            self.view3d.show_gizmos && !self.view3d.fly.active && !self.view3d.paint_mode;
        let gizmo_outcome = gizmo::paint_and_handle_gizmos(
            &mut self.view3d.gizmo,
            &mut self.project,
            self.selection,
            &self.view3d.camera,
            rect,
            &response,
            &painter,
            gizmo_enabled,
        );
        if gizmo_outcome.mutated {
            self.view3d.invalidate_scene();
            self.sync_inspector_fields();
            ui.ctx().request_repaint();
        }
        if let Some((before_project, msg)) = gizmo_outcome.committed {
            self.record_change(before_project);
            self.view3d.invalidate_scene();
            self.sync_inspector_fields();
            self.message = msg;
        }

        // Interactive X/Y/Z Axis Triad in the top-right corner of the viewport (T-35).
        let triad_action = triad::paint_triad(ui, &painter, rect, &self.view3d.camera);
        if let Some(action) = triad_action {
            triad::apply_triad_action(
                action,
                &mut self.view3d.camera,
                &mut self.view3d.work_plane,
                self.view3d.scene.bounds,
            );
            self.message = match action {
                triad::TriadAction::SnapView(_) => {
                    "Vista 3D alinhada pela tríade de eixos.".to_owned()
                }
                triad::TriadAction::SetWorkPlane(axis) => {
                    format!("Plano de Trabalho 3D definido em {axis:?}.")
                }
            };
        }

        // BVH 3D click picking: paints face in `PT` mode, else selects element in 2D+3D!
        if triad_action.is_none()
            && !gizmo_outcome.consumed
            && !self.view3d.fly.active
            && response.clicked_by(egui::PointerButton::Primary)
            && let Some(pos) = response.interact_pointer_pos()
        {
            let ndc_x = ((pos.x - rect.left()) / rect.width().max(1.0)) * 2.0 - 1.0;
            let ndc_y = 1.0 - ((pos.y - rect.top()) / rect.height().max(1.0)) * 2.0;
            let aspect = rect.width() / rect.height().max(1.0);
            let ray = self.view3d.camera.ray_for_ndc(ndc_x, ndc_y, aspect);
            if let Some(hit) = self
                .view3d
                .scene
                .pick_ray(ray, Some(self.view3d.section_box))
                && let Some(el) = hit.element
            {
                if self.view3d.paint_mode {
                    let prev = self.project.clone();
                    if shift_down {
                        if self.project.clear_face_paint_3d(el, hit.plane_id) {
                            self.record_change(prev);
                            self.view3d.last_project_fp = 0;
                            self.message = "Pintura removida da face.".to_owned();
                        }
                    } else {
                        let mat = self.view3d.active_paint.clone();
                        self.project.paint_face_3d(el, hit.plane_id, mat.clone());
                        self.record_change(prev);
                        self.view3d.last_project_fp = 0;
                        self.message =
                            format!("Face revestida com '{}' (Shift+clique remove).", mat.name);
                    }
                } else {
                    self.select(el);
                    self.message = format!(
                        "Selecionado em 3D ({:.2} m, {:.2} m, z={:.2} m).",
                        hit.point.x, -hit.point.y, hit.point.z
                    );
                }
            }
        }

        // Fly Mode HUD pill when active.
        if self.view3d.fly.active {
            let hud_pos = Pos2::new(rect.left() + 10.0, rect.top() + 10.0);
            let label = format!(
                "Fly Mode · {:.1} m/s · WASD/QE · Shift: correr · Roda: velocidade",
                self.view3d.fly.speed_mps
            )
            .replace('.', ",");
            let galley = painter.layout_no_wrap(label, strong(11.0), Color32::WHITE);
            let pill = Rect::from_min_size(hud_pos, galley.size() + Vec2::new(14.0, 8.0));
            painter.rect_filled(pill, 4.0, Color32::from_rgba_unmultiplied(24, 34, 48, 215));
            painter.galley(hud_pos + Vec2::new(7.0, 4.0), galley, Color32::WHITE);
        }

        painter.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0, BORDER),
            egui::StrokeKind::Inside,
        );
        let hint = if self.view3d.fly.active {
            "Fly Mode (FY): WASD/QE voa · Arraste: olhar · Roda: velocidade · FY: sair"
        } else {
            "Botão direito: orbitar no cursor · Arraste esq.: caixa Window/Crossing · Meio: mover · Scroll: zoom"
        };
        painter.text(
            Pos2::new(rect.left() + 8.0, rect.bottom() - 10.0),
            egui::Align2::LEFT_BOTTOM,
            hint,
            regular(10.5),
            MUTED,
        );
    }

    fn view3d_render_key(&self, w: u32, h: u32, dragging: bool) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.view3d.scene.revision.hash(&mut hasher);
        w.hash(&mut hasher);
        h.hash(&mut hasher);
        dragging.hash(&mut hasher);
        self.view3d.camera.eye.x.to_bits().hash(&mut hasher);
        self.view3d.camera.eye.y.to_bits().hash(&mut hasher);
        self.view3d.camera.eye.z.to_bits().hash(&mut hasher);
        self.view3d.camera.target.x.to_bits().hash(&mut hasher);
        self.view3d.camera.target.y.to_bits().hash(&mut hasher);
        self.view3d.camera.target.z.to_bits().hash(&mut hasher);
        match self.view3d.camera.projection {
            Projection3D::Axonometric => 0u8.hash(&mut hasher),
            Projection3D::Perspective {
                fov_deg,
                focal_length_mm,
            } => {
                1u8.hash(&mut hasher);
                fov_deg.to_bits().hash(&mut hasher);
                focal_length_mm.to_bits().hash(&mut hasher);
            }
        }
        self.view3d
            .camera
            .ortho_half_height
            .to_bits()
            .hash(&mut hasher);
        (self.view3d.style as u8).hash(&mut hasher);
        self.view3d.silhouettes.hash(&mut hasher);
        self.view3d.ambient_shadows.hash(&mut hasher);
        self.view3d.section_box.enabled.hash(&mut hasher);
        self.view3d.section_box.min.x.to_bits().hash(&mut hasher);
        self.view3d.section_box.max.x.to_bits().hash(&mut hasher);
        self.view3d.section_box.min.y.to_bits().hash(&mut hasher);
        self.view3d.section_box.max.y.to_bits().hash(&mut hasher);
        self.view3d.section_box.min.z.to_bits().hash(&mut hasher);
        self.view3d.section_box.max.z.to_bits().hash(&mut hasher);
        self.view3d.work_plane.visible.hash(&mut hasher);
        (self.view3d.work_plane.axis as u8).hash(&mut hasher);
        self.view3d.work_plane.offset_m.to_bits().hash(&mut hasher);
        self.view3d.work_plane.spacing_m.to_bits().hash(&mut hasher);
        self.view3d
            .scene
            .lighting
            .sun_dir
            .x
            .to_bits()
            .hash(&mut hasher);
        self.view3d
            .scene
            .lighting
            .sun_dir
            .y
            .to_bits()
            .hash(&mut hasher);
        self.view3d
            .scene
            .lighting
            .sun_dir
            .z
            .to_bits()
            .hash(&mut hasher);
        self.view3d
            .scene
            .lighting
            .interior_lights_on
            .hash(&mut hasher);
        self.view3d
            .scene
            .lighting
            .exposure
            .to_bits()
            .hash(&mut hasher);
        self.selection.hash(&mut hasher);
        hasher.finish()
    }
}

#[cfg(test)]
mod render_key_tests {
    use super::*;

    #[test]
    fn cpu_render_key_changes_on_projection_work_plane_and_drag_release() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        let k0 = app.view3d_render_key(640, 480, false);
        let k_drag = app.view3d_render_key(640, 480, true);
        assert_ne!(
            k0, k_drag,
            "releasing drag must invalidate progressive cache"
        );

        app.view3d.camera.projection = Projection3D::Axonometric;
        let k_ortho = app.view3d_render_key(640, 480, false);
        assert_ne!(k0, k_ortho, "switching projection must invalidate cache");

        app.view3d.camera.projection = Projection3D::from_focal_mm(50.0);
        let k_lens = app.view3d_render_key(640, 480, false);
        assert_ne!(k0, k_lens, "changing focal length must invalidate cache");

        app.view3d.work_plane.visible = !app.view3d.work_plane.visible;
        let k_wp = app.view3d_render_key(640, 480, false);
        assert_ne!(k_lens, k_wp, "toggling work plane must invalidate cache");
    }
}
