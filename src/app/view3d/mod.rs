//! Interactive Native 3D Viewport integrated into `FloorPlanApp` (T-33).
//!
//! Uses the 5-pass `wgpu` pipeline (`gpu.rs`) when a GPU adapter is attached,
//! degrading seamlessly to the headless CPU reference rasterizer (`raster.rs`)
//! on low-VRAM or headless setups. Syncs live with 2D plan edits & selection.

pub(crate) mod gpu;

use std::sync::Arc;

use eframe::egui::{self, ColorImage, Pos2, RichText, Sense, Stroke, TextureHandle, Vec2};
use eframe::egui_wgpu;

use crate::app::{FloorPlanApp, theme::*};
use crate::domain::view3d::{
    Camera3D, DisciplineFilter3D, Projection3D, RasterOptions, Scene3D, SectionBox3D, Vec3,
    VisualStyle3D, WorkPlane3D, raster::rasterize,
};

/// Persistent state of the interactive 3D viewport inside `FloorPlanApp`.
pub(crate) struct View3DState {
    pub open: bool,
    pub scene: Scene3D,
    pub camera: Camera3D,
    pub filter: DisciplineFilter3D,
    pub style: VisualStyle3D,
    pub silhouettes: bool,
    pub ambient_shadows: bool,
    pub section_box: SectionBox3D,
    pub work_plane: WorkPlane3D,
    pub force_cpu: bool,
    /// `PT` Paint mode: clicking a 3D face paints it with `active_paint` (T-34).
    pub paint_mode: bool,
    pub active_paint: crate::domain::view3d::textures::MaterialPaintSpec,
    pub paint_palette: Vec<crate::domain::view3d::textures::MaterialPaintSpec>,
    pub new_camera_name: String,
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
            scene: Scene3D::default(),
            camera: Camera3D::default(),
            filter: DisciplineFilter3D::All,
            style: VisualStyle3D::Shaded,
            silhouettes: true,
            ambient_shadows: true,
            section_box: SectionBox3D::default(),
            work_plane: WorkPlane3D::default(),
            force_cpu: false,
            paint_mode: false,
            active_paint: crate::domain::view3d::textures::MaterialPaintSpec::default(),
            paint_palette: crate::domain::view3d::textures::MaterialPaintSpec::preset_palette(),
            new_camera_name: String::new(),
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

    pub(crate) fn fit_camera(&mut self) {
        self.camera = Camera3D::fit_bounds(self.scene.bounds, self.camera.projection);
        self.section_box = SectionBox3D::from_bounds(self.scene.bounds);
        self.fitted_once = true;
    }

    pub(crate) fn orbit_by(&mut self, dx: f32, dy: f32) {
        let offset = self.camera.eye.sub(self.camera.target);
        let dist = offset.length().max(0.5);
        let yaw = offset.y.atan2(offset.x) - dx * 0.008;
        let horiz = offset.x.hypot(offset.y);
        let pitch = (offset.z.atan2(horiz) + dy * 0.008).clamp(-1.48, 1.48);
        let (sp, cp) = pitch.sin_cos();
        let (sy, cy) = yaw.sin_cos();
        self.camera.eye = self
            .camera
            .target
            .add(Vec3::new(cp * cy, cp * sy, sp).scale(dist));
    }

    pub(crate) fn pan_by(&mut self, dx: f32, dy: f32) {
        let fwd = self.camera.target.sub(self.camera.eye).normalized();
        let right = fwd.cross(Vec3::Z).normalized();
        let up = right.cross(fwd).normalized();
        let dist = self.camera.eye.sub(self.camera.target).length().max(1.0);
        let scale = dist * 0.0018;
        let shift = right.scale(-dx * scale).add(up.scale(dy * scale));
        self.camera.eye = self.camera.eye.add(shift);
        self.camera.target = self.camera.target.add(shift);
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
        let fp = crate::app::canvas::retained::RetainedPlanCache::fingerprint(
            &self.project,
            false,
            false,
        ) ^ (self.view3d.filter as u64).wrapping_mul(0x9E37_79B9)
            ^ (self.project.views.face_paints.len() as u64).wrapping_mul(0x517C_C1B7);
        if fp != self.view3d.last_project_fp {
            self.view3d.last_project_fp = fp;
            self.view3d
                .scene
                .update_incremental(&self.project, self.view3d.filter);
            if !self.view3d.fitted_once {
                self.view3d.fit_camera();
            }
        }
    }

    pub(crate) fn view3d_window(&mut self, ctx: &egui::Context) {
        if !self.view3d.open {
            return;
        }
        self.sync_3d_scene();
        let mut open = self.view3d.open;

        egui::Window::new("Vista 3D Nativa (wgpu)")
            .id(egui::Id::unique("trazo_view_3d"))
            .open(&mut open)
            .resizable(true)
            .default_size([860.0, 560.0])
            .show(ctx, |ui| {
                // Top 3D control bar: discipline filter, fit, projection, GPU/CPU status.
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

                    let is_persp = matches!(self.view3d.camera.projection, Projection3D::Perspective { .. });
                    if ui
                        .selectable_label(is_persp, if is_persp { "Perspectiva" } else { "Axonométrica" })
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
                                Ok(()) => {
                                    self.message = format!("Vista 3D salva em {}.", path.display())
                                }
                                Err(e) => self.message = format!("Erro ao salvar PNG 3D: {e}"),
                            }
                        }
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
                        ui.label(
                            RichText::new(format!(
                                "{mode} · {} tri · {} inst · {:.1} ms",
                                st.opaque_triangles + st.translucent_triangles,
                                st.instances,
                                st.build_ms
                            ))
                            .size(11.0)
                            .color(MUTED),
                        );
                    });
                });

                // Second bar (T-34): Perspective lens + Saved Cameras + Section Box 6 faces + Paint palette.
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
                            self.view3d.camera.projection =
                                Projection3D::from_focal_mm(focal_length_mm);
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
                            Projection3D::Perspective { focal_length_mm, .. } => {
                                (false, focal_length_mm)
                            }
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
                                    "Câmera 3D salva na planta (exportável para prancha PDF)."
                                        .to_owned();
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
                                .set_file_name(format!(
                                    "{}.pdf",
                                    cam.name.to_lowercase().replace(' ', "-")
                                ))
                                .save_file()
                        {
                            match crate::domain::views::export_view_pdf(&svg, &path) {
                                Ok(()) => {
                                    self.message =
                                        format!("Prancha 3D PDF salva em {}.", path.display())
                                }
                                Err(e) => self.message = e,
                            }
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
                        if ui
                            .checkbox(&mut sb.sync_with_plan, "Sincronizar com Planta")
                            .changed()
                            && sb.sync_with_plan
                            && let Some(fl) = self.project.active_floor()
                        {
                            sb.min.z = (fl.elevation_m - 0.25) as f32;
                            sb.max.z = (fl.elevation_m + fl.ceiling_height_m + 0.25) as f32;
                        }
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
                let avail = ui.available_size().max(Vec2::new(320.0, 260.0));
                let (response, painter) = ui.allocate_painter(avail, Sense::click_and_drag());
                let rect = response.rect;

                // Orbit (right drag or left drag), Pan (middle drag), Zoom (scroll).
                if response.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll.abs() > 0.0 {
                        self.view3d.zoom_by(scroll);
                    }
                }
                let delta = ui.input(|i| i.pointer.delta());
                if response.dragged_by(egui::PointerButton::Secondary)
                    || (response.dragged_by(egui::PointerButton::Primary)
                        && ui.input(|i| i.modifiers.alt))
                {
                    self.view3d.orbit_by(delta.x, delta.y);
                } else if response.dragged_by(egui::PointerButton::Middle) {
                    self.view3d.pan_by(delta.x, delta.y);
                }

                // BVH 3D click picking: paints face in `PT` mode, else selects element in 2D+3D!
                if response.clicked_by(egui::PointerButton::Primary)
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
                            if ui.input(|i| i.modifiers.shift) {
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
                                self.message = format!(
                                    "Face revestida com '{}' (Shift+clique remove).",
                                    mat.name
                                );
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

                let ppp = ui.ctx().pixels_per_point();
                let px_w = (rect.width() * ppp).round().clamp(64.0, 2048.0) as u32;
                let px_h = (rect.height() * ppp).round().clamp(64.0, 2048.0) as u32;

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
                        self.view3d.section_box,
                        &self.view3d.scene,
                        self.view3d.work_plane,
                    ));
                    true
                } else {
                    false
                };

                if !used_gpu {
                    // Graceful CPU reference fallback (progressive budget when dragging).
                    let render_w = (rect.width() as u32).clamp(160, 720);
                    let render_h = (rect.height() as u32).clamp(120, 480);
                    let key = self.view3d_render_key(render_w, render_h);
                    if self.view3d.last_render_key != key || self.view3d.cpu_texture.is_none() {
                        self.view3d.last_render_key = key;
                        let dragging = response.dragged();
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
                            egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    }
                }

                painter.rect_stroke(
                    rect,
                    3.0,
                    Stroke::new(1.0, BORDER),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    Pos2::new(rect.left() + 8.0, rect.bottom() - 10.0),
                    egui::Align2::LEFT_BOTTOM,
                    "Botão direito: orbitar · Meio: mover · Scroll: zoom · Clique: selecionar 3D (BVH)",
                    regular(10.5),
                    MUTED,
                );
            });
        self.view3d.open = open;
    }

    fn view3d_render_key(&self, w: u32, h: u32) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.view3d.scene.revision.hash(&mut hasher);
        w.hash(&mut hasher);
        h.hash(&mut hasher);
        self.view3d.camera.eye.x.to_bits().hash(&mut hasher);
        self.view3d.camera.eye.y.to_bits().hash(&mut hasher);
        self.view3d.camera.eye.z.to_bits().hash(&mut hasher);
        self.view3d.camera.target.x.to_bits().hash(&mut hasher);
        self.view3d.camera.target.y.to_bits().hash(&mut hasher);
        self.view3d.camera.target.z.to_bits().hash(&mut hasher);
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
        self.selection.hash(&mut hasher);
        hasher.finish()
    }
}
