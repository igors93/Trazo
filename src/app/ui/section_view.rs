//! Interactive Section & Elevation viewer window with background worker
//! reprojection, in-place `Retint` hover/selection and direct in-section editing (T-32).

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2};

use crate::app::{FloorPlanApp, Selection, section_worker::SectionEditTool, theme::*};
use crate::domain::section_engine::{SectionPrimKind, SectionTarget};

struct PendingOpeningEdit {
    opening_id: u64,
    delta_u_m: f64,
    sill_m: Option<f64>,
    height_m: Option<f64>,
    u_dir: crate::domain::geometry::Point,
}

impl FloorPlanApp {
    pub(super) fn section_viewer_window(&mut self, ctx: &egui::Context) {
        let Some(target) = self.section_view.active else {
            return;
        };
        let _ = self.section_view.sync(&self.project, ctx);

        let title = self
            .section_view
            .current()
            .map(|w| format!("{} (Corte / Fachada interativo)", w.title))
            .unwrap_or_else(|| "Corte / Fachada".to_owned());

        let mut open = true;
        let mut pending_opening_edit: Option<PendingOpeningEdit> = None;
        let mut pending_wall_height: Option<(u64, f64)> = None;
        let mut pending_storey_height: Option<f64> = None;
        let mut pending_detail_line: Option<(f64, f64, f64, f64)> = None;
        let mut pending_level_dim: Option<(f64, f64, f64)> = None;
        let mut toggle_hidden: Option<bool> = None;
        let mut set_far_clip: Option<Option<f64>> = None;
        let mut export_svg_requested = false;

        egui::Window::new(title)
            .id(egui::Id::unique("trazo_section_viewer"))
            .open(&mut open)
            .resizable(true)
            .default_size([760.0, 500.0])
            .show(ctx, |ui| {
                // Top toolbar: tools, far clip, hidden lines, telemetry.
                ui.horizontal_wrapped(|ui| {
                    for (tool, label) in [
                        (SectionEditTool::Select, "Selecionar / Editar"),
                        (SectionEditTool::DetailLine, "Linha de detalhe"),
                        (SectionEditTool::LevelDim, "Cota vertical"),
                    ] {
                        let active = self.section_view.edit_mode == tool;
                        if ui.selectable_label(active, label).clicked() {
                            self.section_view.edit_mode = tool;
                            self.section_view.draft_start = None;
                        }
                    }
                    ui.separator();

                    let (cur_hidden, cur_far) = match target {
                        SectionTarget::Section(id) => self
                            .project
                            .views
                            .sections
                            .iter()
                            .find(|s| s.id == id)
                            .map(|s| (s.show_hidden_lines, s.far_clip_m))
                            .unwrap_or((true, None)),
                        SectionTarget::Elevation(id) => self
                            .project
                            .views
                            .elevations
                            .iter()
                            .find(|e| e.id == id)
                            .map(|e| (e.show_hidden_lines, e.far_clip_m))
                            .unwrap_or((false, None)),
                    };
                    let mut hidden = cur_hidden;
                    if ui.checkbox(&mut hidden, "Linhas ocultas").changed() {
                        toggle_hidden = Some(hidden);
                    }
                    ui.separator();
                    let mut storey_h = self.project.wall_height;
                    ui.label("Pé-direito:");
                    if ui
                        .add(
                            egui::DragValue::new(&mut storey_h)
                                .speed(0.05)
                                .range(2.0..=8.0)
                                .suffix(" m"),
                        )
                        .on_hover_text("Ajuste bidirecional do pé-direito diretamente no corte")
                        .changed()
                    {
                        pending_storey_height = Some(storey_h);
                    }
                    let mut use_far = cur_far.is_some();
                    if ui.checkbox(&mut use_far, "Recorte de profundidade:").changed() {
                        set_far_clip = Some(if use_far { Some(8.0) } else { None });
                    }
                    if let Some(mut far_m) = cur_far
                        && ui
                            .add(
                                egui::DragValue::new(&mut far_m)
                                    .speed(0.25)
                                    .range(0.5..=80.0)
                                    .suffix(" m"),
                            )
                            .changed()
                    {
                        set_far_clip = Some(Some(far_m));
                    }

                    if let Some(work) = self.section_view.current() {
                        if ui.small_button("Exportar SVG").clicked() {
                            export_svg_requested = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let badge = if self.section_view.busy() {
                                "Atualizando…".to_owned()
                            } else {
                                format!(
                                    "{} pav. · {:.1} ms · {} culled vol / {} oclusão",
                                    work.stats.storeys_processed,
                                    work.stats.build_ms,
                                    work.stats.culled_by_volume,
                                    work.stats.culled_by_occlusion
                                )
                            };
                            ui.label(RichText::new(badge).size(11.0).color(MUTED));
                        });
                    }
                });

                // Contextual inline editor when an opening is selected in the section
                // (searches both the active floor and inactive storeys).
                if let Some(Selection::Opening(op_id)) = self.selection
                    && let Some(op) = self
                        .project
                        .openings
                        .iter()
                        .find(|o| o.id == op_id)
                        .or_else(|| {
                            let active_id = self.project.floors.active_floor_id;
                            self.project
                                .floors
                                .levels
                                .iter()
                                .filter(|lvl| Some(lvl.id) != active_id)
                                .find_map(|lvl| lvl.data.openings.iter().find(|o| o.id == op_id))
                        })
                        .cloned()
                    && let Some(work) = self.section_view.current()
                {
                    let u_dir = work.u_dir;
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Editar {} #{op_id} no corte:", op.kind.label()))
                                .font(strong(11.5))
                                .color(ACCENT_TEXT),
                        );
                        if ui.small_button("← -10 cm").clicked() {
                            pending_opening_edit = Some(PendingOpeningEdit {
                                opening_id: op_id,
                                delta_u_m: -0.10,
                                sill_m: None,
                                height_m: None,
                                u_dir,
                            });
                        }
                        if ui.small_button("+10 cm →").clicked() {
                            pending_opening_edit = Some(PendingOpeningEdit {
                                opening_id: op_id,
                                delta_u_m: 0.10,
                                sill_m: None,
                                height_m: None,
                                u_dir,
                            });
                        }
                        let mut sill = op.sill();
                        ui.label("Peitoril:");
                        if ui
                            .add(
                                egui::DragValue::new(&mut sill)
                                    .speed(0.05)
                                    .range(0.0..=2.4)
                                    .suffix(" m"),
                            )
                            .changed()
                        {
                            pending_opening_edit = Some(PendingOpeningEdit {
                                opening_id: op_id,
                                delta_u_m: 0.0,
                                sill_m: Some(sill),
                                height_m: None,
                                u_dir,
                            });
                        }
                        let mut height = op.height().unwrap_or(2.10);
                        ui.label("Altura:");
                        if ui
                            .add(
                                egui::DragValue::new(&mut height)
                                    .speed(0.05)
                                    .range(0.4..=3.5)
                                    .suffix(" m"),
                            )
                            .changed()
                        {
                            pending_opening_edit = Some(PendingOpeningEdit {
                                opening_id: op_id,
                                delta_u_m: 0.0,
                                sill_m: None,
                                height_m: Some(height),
                                u_dir,
                            });
                        }
                    });
                } else if let Some(Selection::Wall(wall_id)) = self.selection
                    && let Some(wall) = self
                        .project
                        .walls
                        .iter()
                        .find(|w| w.id == wall_id)
                        .or_else(|| {
                            let active_id = self.project.floors.active_floor_id;
                            self.project
                                .floors
                                .levels
                                .iter()
                                .filter(|lvl| Some(lvl.id) != active_id)
                                .find_map(|lvl| lvl.data.walls.iter().find(|w| w.id == wall_id))
                        })
                        .cloned()
                {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Editar Parede #{wall_id} no corte:"))
                                .font(strong(11.5))
                                .color(ACCENT_TEXT),
                        );
                        let mut h = wall.height_m.unwrap_or(self.project.wall_height);
                        ui.label("Altura:");
                        if ui
                            .add(
                                egui::DragValue::new(&mut h)
                                    .speed(0.05)
                                    .range(0.4..=12.0)
                                    .suffix(" m"),
                            )
                            .changed()
                        {
                            pending_wall_height = Some((wall_id, h));
                        }
                    });
                }

                ui.add_space(4.0);

                // Interactive section canvas.
                let avail = ui.available_size().max(Vec2::new(320.0, 260.0));
                let (response, painter) = ui.allocate_painter(avail, Sense::click_and_drag());
                let rect = response.rect;
                painter.rect_filled(rect, 4.0, CANVAS);
                painter.rect_stroke(
                    rect,
                    4.0,
                    Stroke::new(1.0, BORDER),
                    egui::StrokeKind::Inside,
                );

                // Smooth scroll zoom and middle/right pan.
                if response.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll.abs() > 0.0 {
                        self.section_view.zoom_px_per_m = (self.section_view.zoom_px_per_m
                            * (scroll * 0.0015).exp())
                        .clamp(12.0, 260.0);
                    }
                }
                if response.dragged_by(egui::PointerButton::Middle)
                    || response.dragged_by(egui::PointerButton::Secondary)
                {
                    self.section_view.pan += ui.input(|i| i.pointer.delta());
                }

                let zoom = self.section_view.zoom_px_per_m.max(12.0);
                let pan = self.section_view.pan;
                let edit_mode = self.section_view.edit_mode;
                let mut draft_start = self.section_view.draft_start;
                let mut next_hovered = None;
                let mut pending_select: Option<Selection> = None;
                let selected_slice: Vec<Selection> = self.selected();

                if let Some(work) = self.section_view.current_mut() {
                    let u_mid = (work.u_min_m + work.u_max_m) * 0.5;
                    let z_mid = (work.z_min_m + work.z_max_m) * 0.5;
                    let to_screen = |u: f64, z: f64| -> Pos2 {
                        Pos2::new(
                            rect.center().x + pan.x + ((u - u_mid) as f32) * zoom,
                            rect.center().y + pan.y - ((z - z_mid) as f32) * zoom,
                        )
                    };
                    let to_section = |p: Pos2| -> (f64, f64) {
                        let u = u_mid + f64::from((p.x - rect.center().x - pan.x) / zoom);
                        let z = z_mid - f64::from((p.y - rect.center().y - pan.y) / zoom);
                        (u, z)
                    };

                    // Hover pick + in-place retint (zero rebuild!).
                    let hovered_el = response.hover_pos().and_then(|pos| {
                        let (u, z) = to_section(pos);
                        work.pick(u, z, f64::from(10.0 / zoom))
                    });
                    next_hovered = hovered_el;
                    work.retint(hovered_el, &selected_slice);

                    if response.clicked()
                        && let Some(pos) = response.interact_pointer_pos()
                    {
                        let (u, z) = to_section(pos);
                        match edit_mode {
                            SectionEditTool::Select => {
                                if let Some(el) = hovered_el {
                                    pending_select = Some(el);
                                }
                            }
                            SectionEditTool::DetailLine => {
                                if let Some([u1, z1]) = draft_start.take() {
                                    pending_detail_line = Some((u1, z1, u, z));
                                } else {
                                    draft_start = Some([u, z]);
                                }
                            }
                            SectionEditTool::LevelDim => {
                                if let Some([u1, z1]) = draft_start.take() {
                                    pending_level_dim = Some((u1, z1, z));
                                } else {
                                    draft_start = Some([u, z]);
                                }
                            }
                        }
                    }

                    // Render every primitive inside the clipped viewport.
                    let clipped = painter.with_clip_rect(rect.shrink(2.0));
                    for prim in &work.primitives {
                        if prim.points.len() < 2 {
                            continue;
                        }
                        let screen_pts: Vec<Pos2> = prim
                            .points
                            .iter()
                            .map(|p| to_screen(p[0], p[1]))
                            .collect();
                        let fill = prim
                            .effective_fill()
                            .map(|[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a));
                        let stroke = prim
                            .effective_stroke()
                            .map(|[r, g, b, a]| {
                                Stroke::new(
                                    prim.stroke_px.max(0.7),
                                    Color32::from_rgba_unmultiplied(r, g, b, a),
                                )
                            })
                            .unwrap_or(Stroke::NONE);

                        if prim.closed && screen_pts.len() >= 3 {
                            if let Some(f) = fill {
                                if screen_pts.len() > 4 || prim.kind == SectionPrimKind::TerrainCut
                                {
                                    // Terrain cuts and arbitrary multi-vertex shapes can be concave;
                                    // ear-clip triangulate so valleys are never bridged across.
                                    let poly: Vec<crate::domain::geometry::Point> = screen_pts
                                        .iter()
                                        .map(|p| {
                                            crate::domain::geometry::Point::new(
                                                f64::from(p.x),
                                                f64::from(p.y),
                                            )
                                        })
                                        .collect();
                                    let tris = crate::domain::geometry::triangulate_polygon(&poly);
                                    if !tris.is_empty() {
                                        let mut mesh = egui::Mesh::default();
                                        for tri in tris {
                                            let base = mesh.vertices.len() as u32;
                                            for pt in tri {
                                                mesh.colored_vertex(
                                                    Pos2::new(pt.x as f32, pt.y as f32),
                                                    f,
                                                );
                                            }
                                            mesh.add_triangle(base, base + 1, base + 2);
                                        }
                                        clipped.add(Shape::mesh(mesh));
                                    } else {
                                        clipped.add(Shape::convex_polygon(
                                            screen_pts.clone(),
                                            f,
                                            Stroke::NONE,
                                        ));
                                    }
                                } else {
                                    clipped.add(Shape::convex_polygon(
                                        screen_pts.clone(),
                                        f,
                                        Stroke::NONE,
                                    ));
                                }
                            }
                            if stroke != Stroke::NONE {
                                if prim.dashed {
                                    let mut closed = screen_pts.clone();
                                    closed.push(screen_pts[0]);
                                    clipped.extend(Shape::dashed_line(&closed, stroke, 6.0, 4.0));
                                } else {
                                    clipped.add(Shape::closed_line(screen_pts.clone(), stroke));
                                }
                            }
                        } else if stroke != Stroke::NONE {
                            if prim.dashed {
                                clipped.extend(Shape::dashed_line(&screen_pts, stroke, 6.0, 4.0));
                            } else {
                                clipped.add(Shape::line(screen_pts.clone(), stroke));
                            }
                        }

                        if prim.kind == SectionPrimKind::LevelGuide
                            && let Some(lbl) = &prim.label
                            && let Some(&last) = screen_pts.last()
                        {
                            clipped.text(
                                Pos2::new(last.x + 4.0, last.y),
                                egui::Align2::LEFT_CENTER,
                                lbl,
                                regular(10.5),
                                TEXT_2,
                            );
                        } else if prim.kind == SectionPrimKind::Annotation
                            && let Some(lbl) = &prim.label
                            && screen_pts.len() >= 2
                        {
                            let mid = Pos2::new(
                                (screen_pts[0].x + screen_pts[1].x) * 0.5 + 5.0,
                                (screen_pts[0].y + screen_pts[1].y) * 0.5,
                            );
                            clipped.text(
                                mid,
                                egui::Align2::LEFT_CENTER,
                                lbl,
                                strong(10.5),
                                ACCENT_TEXT,
                            );
                        }
                    }

                    // Draft preview while placing a detail line or level dim.
                    if let (Some([u1, z1]), Some(hover)) = (draft_start, response.hover_pos()) {
                        let p1 = to_screen(u1, z1);
                        let p2 = match edit_mode {
                            SectionEditTool::LevelDim => Pos2::new(p1.x, hover.y),
                            _ => hover,
                        };
                        clipped.line_segment([p1, p2], Stroke::new(1.5, ACCENT));
                    }

                    // Subtle bottom-left hint bar.
                    let hint = match edit_mode {
                        SectionEditTool::Select => {
                            "Scroll: zoom · Botão meio/direito: mover · Clique numa janela/porta para editar"
                        }
                        SectionEditTool::DetailLine => {
                            "Clique no ponto inicial e final para traçar linha de detalhe no corte"
                        }
                        SectionEditTool::LevelDim => {
                            "Clique na cota inferior e superior para inserir cota vertical no corte"
                        }
                    };
                    let hint_rect = Rect::from_min_size(
                        Pos2::new(rect.left() + 8.0, rect.bottom() - 22.0),
                        Vec2::new(rect.width() - 16.0, 18.0),
                    );
                    clipped.text(
                        hint_rect.left_center(),
                        egui::Align2::LEFT_CENTER,
                        hint,
                        regular(10.5),
                        MUTED,
                    );
                }
                self.section_view.draft_start = draft_start;
                self.section_view.hovered = next_hovered;
                if let Some(el) = pending_select {
                    self.select(el);
                }
            });

        if !open {
            self.section_view.close();
        }
        if let Some(show) = toggle_hidden {
            let prev = self.project.clone();
            match target {
                SectionTarget::Section(id) => {
                    if let Some(s) = self.project.views.sections.iter_mut().find(|s| s.id == id) {
                        s.show_hidden_lines = show;
                    }
                }
                SectionTarget::Elevation(id) => {
                    if let Some(e) = self
                        .project
                        .views
                        .elevations
                        .iter_mut()
                        .find(|e| e.id == id)
                    {
                        e.show_hidden_lines = show;
                    }
                }
            }
            self.record_change(prev);
        }
        if let Some(far) = set_far_clip {
            let prev = self.project.clone();
            match target {
                SectionTarget::Section(id) => {
                    if let Some(s) = self.project.views.sections.iter_mut().find(|s| s.id == id) {
                        s.far_clip_m = far;
                    }
                }
                SectionTarget::Elevation(id) => {
                    if let Some(e) = self
                        .project
                        .views
                        .elevations
                        .iter_mut()
                        .find(|e| e.id == id)
                    {
                        e.far_clip_m = far;
                    }
                }
            }
            self.record_change(prev);
        }
        if export_svg_requested && let Some(work) = self.section_view.current() {
            let svg = work.to_svg(&self.project);
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("SVG", &["svg"])
                .set_file_name(format!(
                    "{}.svg",
                    work.title.to_lowercase().replace(' ', "-")
                ))
                .save_file()
            {
                match crate::domain::views::export_view_svg(&svg, &path) {
                    Ok(()) => self.message = format!("Corte exportado em {}.", path.display()),
                    Err(err) => self.message = err,
                }
            }
        }
        if let Some((wall_id, new_h)) = pending_wall_height {
            let prev = self.project.clone();
            match self.project.edit_wall_height_in_section(wall_id, new_h) {
                Ok(()) => {
                    if self.record_change(prev) {
                        self.view3d.invalidate_scene();
                        self.message = format!(
                            "Altura da parede #{wall_id} ajustada para {new_h:.2} m no corte."
                        )
                        .replace('.', ",");
                    }
                }
                Err(err) => self.message = err,
            }
        }
        if let Some(new_storey_h) = pending_storey_height {
            let prev = self.project.clone();
            self.project.wall_height = new_storey_h.clamp(2.0, 8.0);
            if let Some(active_id) = self.project.floors.active_floor_id
                && let Some(lvl) = self
                    .project
                    .floors
                    .levels
                    .iter_mut()
                    .find(|l| l.id == active_id)
            {
                lvl.ceiling_height_m = self.project.wall_height;
            }
            if self.record_change(prev) {
                self.view3d.invalidate_scene();
                self.message = format!(
                    "Pé-direito ajustado para {:.2} m no corte.",
                    self.project.wall_height
                )
                .replace('.', ",");
            }
        }
        if let Some(edit) = pending_opening_edit {
            let prev = self.project.clone();
            match self.project.edit_opening_in_section(
                edit.opening_id,
                edit.delta_u_m,
                edit.sill_m,
                edit.height_m,
                edit.u_dir,
            ) {
                Ok(()) => {
                    if self.record_change(prev) {
                        self.message = "Abertura ajustada diretamente no corte.".to_owned();
                    }
                }
                Err(err) => self.message = err,
            }
        }
        if let Some((u1, z1, u2, z2)) = pending_detail_line {
            let prev = self.project.clone();
            match self.project.add_section_detail_line(target, u1, z1, u2, z2) {
                Ok(_) => {
                    if self.record_change(prev) {
                        self.message = "Linha de detalhe adicionada ao corte.".to_owned();
                    }
                }
                Err(err) => self.message = err,
            }
        }
        if let Some((u, z1, z2)) = pending_level_dim {
            let prev = self.project.clone();
            match self
                .project
                .add_section_level_dim(target, u, z1, z2, String::new())
            {
                Ok(_) => {
                    if self.record_change(prev) {
                        self.message = "Cota vertical adicionada ao corte.".to_owned();
                    }
                }
                Err(err) => self.message = err,
            }
        }
    }
}
