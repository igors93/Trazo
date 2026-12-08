//! Exact-scale Print dialog with live sheet preview, multi-discipline /
//! sheet-set selection, 1:1 A4/A3 poster tiling (puzzle assembly) and native
//! system print dialog dispatch (#70).

use std::{
    hash::{Hash, Hasher},
    sync::mpsc,
    thread,
};

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, vec2,
};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{primary_button, secondary_button, toggle_pill};
use crate::{
    domain::{
        discipline::Discipline,
        sheet::{DrawingScale, Orientation, PaperSize, SheetMargins},
    },
    io::{
        print::{self, PrintFloorScope, PrintOptions, PrintTarget},
        print_tiling::{TileJoinMode, TileOrientation, TilePaper, TilePlan},
    },
};

pub(in crate::app) struct PrintPreviewMeta {
    pub sheet_title: String,
    pub sheet_index: usize,
    pub sheet_count: usize,
    pub sheet_mm: (f64, f64),
    pub paper_label: String,
    pub requested_scale_label: String,
    pub scale_label: String,
    pub mm_per_meter: f64,
    pub fits: bool,
    pub scale_was_shrunk: bool,
    pub sheet_expanded_for_scale: bool,
    pub tile_plan: Option<TilePlan>,
    pub tile_page_count: usize,
    pub tile_index: Option<usize>,
    pub tile_label: Option<String>,
    pub total_job_pages: usize,
}

#[derive(Default)]
pub(in crate::app) struct PrintDialogState {
    pub options: PrintOptions,
    pub multi_discipline: bool,
    pub preview_sheet_index: usize,
    pub preview_tile_index: Option<usize>,
    pub printers: Vec<String>,
    pub printers_loaded: bool,
    pub preview_texture: Option<TextureHandle>,
    pub preview_key: u64,
    pub preview_meta: Option<PrintPreviewMeta>,
    pub preview_error: Option<String>,
    pub job_receiver: Option<mpsc::Receiver<Result<String, String>>>,
    pub status: Option<(bool, String)>,
}

impl FloorPlanApp {
    pub(in crate::app) fn open_print_dialog(&mut self) {
        self.print_state.options.monochrome = self.project.doc_style.monochrome;
        self.print_state.options.target = PrintTarget::Disciplines(vec![self.discipline]);
        self.print_state.options.floor_scope = PrintFloorScope::Active;
        self.print_state.multi_discipline = false;
        self.print_state.preview_sheet_index = 0;
        self.print_state.preview_tile_index = None;
        self.print_state.status = None;
        if !self.print_state.printers_loaded {
            self.print_state.printers = print::list_printers();
            self.print_state.printers_loaded = true;
        }
        self.active_doc_dialog = DocDialog::Print;
    }

    fn compute_print_preview_key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.plan_log.revision.hash(&mut h);
        self.project.name.hash(&mut h);
        self.project.walls.len().hash(&mut h);
        self.project.rooms.len().hash(&mut h);
        self.project.openings.len().hash(&mut h);
        self.project.fixtures.len().hash(&mut h);
        self.project.floors.active_floor_id.hash(&mut h);
        self.project.floors.levels.len().hash(&mut h);
        self.project.sheet_set.sheets.len().hash(&mut h);
        let (sw, sh) = self.project.sheet.sheet_mm();
        sw.to_bits().hash(&mut h);
        sh.to_bits().hash(&mut h);
        self.project
            .sheet
            .scale
            .denominator()
            .to_bits()
            .hash(&mut h);
        self.print_state.options.monochrome.hash(&mut h);
        self.print_state.options.target.hash(&mut h);
        self.print_state.options.floor_scope.hash(&mut h);
        self.print_state.options.tiling.hash(&mut h);
        self.print_state.preview_sheet_index.hash(&mut h);
        self.print_state.preview_tile_index.hash(&mut h);
        self.project.doc_style.monochrome.hash(&mut h);
        (self.project.doc_style.preset as u8).hash(&mut h);
        h.finish()
    }

    fn ensure_print_preview(&mut self, ctx: &egui::Context) {
        let key = self.compute_print_preview_key();
        if self.print_state.preview_texture.is_some() && self.print_state.preview_key == key {
            return;
        }
        match print::render_print_preview(
            &self.project,
            &self.print_state.options,
            self.print_state.preview_sheet_index,
            self.print_state.preview_tile_index,
            560,
        ) {
            Ok(preview) => {
                let image = ColorImage::from_rgba_unmultiplied(
                    [preview.width, preview.height],
                    &preview.rgba,
                );
                let handle = ctx.load_texture("trazo_print_preview", image, TextureOptions::LINEAR);
                self.print_state.preview_sheet_index = preview.sheet_index;
                self.print_state.preview_tile_index = preview.tile_index;
                self.print_state.preview_texture = Some(handle);
                self.print_state.preview_meta = Some(PrintPreviewMeta {
                    sheet_title: preview.sheet_title,
                    sheet_index: preview.sheet_index,
                    sheet_count: preview.sheet_count,
                    sheet_mm: preview.sheet_mm,
                    paper_label: preview.paper_label,
                    requested_scale_label: preview.requested_scale_label,
                    scale_label: preview.scale_label,
                    mm_per_meter: preview.mm_per_meter,
                    fits: preview.fits,
                    scale_was_shrunk: preview.scale_was_shrunk,
                    sheet_expanded_for_scale: preview.sheet_expanded_for_scale,
                    tile_plan: preview.tile_plan,
                    tile_page_count: preview.tile_page_count,
                    tile_index: preview.tile_index,
                    tile_label: preview.tile_label,
                    total_job_pages: preview.total_job_pages,
                });
                self.print_state.preview_error = None;
                self.print_state.preview_key = key;
            }
            Err(error) => {
                self.print_state.preview_texture = None;
                self.print_state.preview_meta = None;
                self.print_state.preview_error = Some(error);
                self.print_state.preview_key = key;
            }
        }
    }

    fn start_print_job(&mut self, ctx: &egui::Context) {
        if self.print_state.job_receiver.is_some() {
            return;
        }
        let project = self.project.clone();
        let options = self.print_state.options.clone();
        let wake = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.print_state.job_receiver = Some(rx);
        self.print_state.status = Some((
            true,
            if options.tiling.enabled {
                format!(
                    "Preparando mosaico {} em escala exata...",
                    options.tiling.paper.short_name()
                )
            } else {
                "Preparando prancha(s) em escala exata...".to_owned()
            },
        ));
        let _ = thread::Builder::new()
            .name("trazo-print-job".to_owned())
            .spawn(move || {
                let res = print::dispatch_print(&project, &options);
                let _ = tx.send(res);
                wake.request_repaint();
            });
    }

    fn export_print_dialog_pdf(&mut self) {
        let opts = &self.print_state.options;
        let scope_slug = match &opts.target {
            PrintTarget::Disciplines(discs) if discs.len() == 1 => discs[0].key().to_owned(),
            PrintTarget::Disciplines(_) => "pranchas".to_owned(),
            PrintTarget::SheetSet(_) => "conjunto".to_owned(),
        };
        let tile_suffix = if opts.tiling.enabled {
            format!("-mosaico-{}", opts.tiling.paper.short_name().to_lowercase())
        } else {
            String::new()
        };
        let default_name = format!(
            "prancha-{scope_slug}-{}-{}{tile_suffix}.pdf",
            self.project.sheet.size.short_name().to_lowercase(),
            self.project.sheet.scale.label().replace(':', "-"),
        );
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Prancha PDF em escala", &["pdf"])
            .set_file_name(&default_name)
            .save_file()
        else {
            return;
        };
        match print::export_print_pdf(&self.project, opts, &path) {
            Ok(pages) => {
                let msg = if opts.tiling.enabled && pages > 1 {
                    format!(
                        "PDF em mosaico {} salvo ({pages} páginas em escala exata {}).",
                        opts.tiling.paper.short_name(),
                        self.project.sheet.scale.label()
                    )
                } else if pages > 1 {
                    format!(
                        "PDF em escala exata {} salvo ({pages} pranchas).",
                        self.project.sheet.scale.label()
                    )
                } else {
                    format!(
                        "Prancha {} em escala {} salva em PDF.",
                        self.project.sheet.size.short_name(),
                        self.project.sheet.scale.label()
                    )
                };
                self.message = msg.clone();
                self.print_state.status = Some((true, msg));
            }
            Err(error) => {
                let msg = format!("Não foi possível salvar PDF em escala: {error}");
                self.message = msg.clone();
                self.print_state.status = Some((false, msg));
            }
        }
    }

    /// Draws the interactive 1:1 tile grid overlay (`A1`, `A2`, `B1`, ...) on top
    /// of the full-sheet preview image; clicking a cell inspects that individual tile.
    fn paint_tiling_grid_overlay(
        ui: &egui::Ui,
        img_rect: Rect,
        plan: &TilePlan,
        include_assembly_map: bool,
        hover_pos: Option<Pos2>,
        click_pos: Option<Pos2>,
    ) -> (Option<usize>, Option<String>) {
        let painter = ui.painter().with_clip_rect(img_rect);
        let sw = plan.sheet_mm.0.max(1.0) as f32;
        let sh = plan.sheet_mm.1.max(1.0) as f32;
        let to_screen = |x_mm: f64, y_mm: f64| -> Pos2 {
            Pos2::new(
                img_rect.left() + (x_mm as f32 / sw) * img_rect.width(),
                img_rect.top() + (y_mm as f32 / sh) * img_rect.height(),
            )
        };
        let line_color = Color32::from_rgba_unmultiplied(33, 107, 214, 210);
        let overlap_fill = Color32::from_rgba_unmultiplied(33, 107, 214, 34);
        let hover_fill = Color32::from_rgba_unmultiplied(33, 107, 214, 44);
        let badge_bg = Color32::from_rgba_unmultiplied(255, 255, 255, 228);

        let mut clicked_tile = None;
        let mut hovered_code = None;
        let map_offset = usize::from(include_assembly_map);

        for (i, cell) in plan.cells.iter().enumerate() {
            let x_start = if cell.col > 0 {
                cell.src_x + plan.fold_mm
            } else {
                cell.src_x
            };
            let y_start = if cell.row > 0 {
                cell.src_y + plan.fold_mm
            } else {
                cell.src_y
            };
            let x_end = cell.src_x + cell.join_right_x.unwrap_or(cell.vis_w);
            let y_end = cell.src_y + cell.join_bottom_y.unwrap_or(cell.vis_h);
            let p0 = to_screen(x_start, y_start);
            let p1 = to_screen(x_end, y_end);
            let cell_rect = Rect::from_min_max(p0, p1);
            let is_hovered = hover_pos.is_some_and(|pos| cell_rect.contains(pos));

            if is_hovered {
                painter.rect_filled(cell_rect, 0.0, hover_fill);
                hovered_code = Some(cell.code.clone());
            }

            // Soft tint showing the right/bottom overlap gluing strips.
            if let Some(jx) = cell.join_right_x {
                let ov0 = to_screen(cell.src_x + jx, y_start);
                let ov1 = to_screen(cell.src_x + cell.vis_w, y_end);
                painter.rect_filled(Rect::from_min_max(ov0, ov1), 0.0, overlap_fill);
            }
            if let Some(jy) = cell.join_bottom_y {
                let ov0 = to_screen(x_start, cell.src_y + jy);
                let ov1 = to_screen(x_end, cell.src_y + cell.vis_h);
                painter.rect_filled(Rect::from_min_max(ov0, ov1), 0.0, overlap_fill);
            }

            painter.rect_stroke(
                cell_rect,
                0.0,
                Stroke::new(if is_hovered { 1.8 } else { 1.1 }, line_color),
                StrokeKind::Inside,
            );

            // Centered pill badge (`A1`, `A2`, ...) inside each grid cell.
            let badge_w = (cell_rect.width() * 0.65).clamp(20.0, 34.0);
            let badge_h = (cell_rect.height() * 0.45).clamp(14.0, 20.0);
            let badge_rect = Rect::from_center_size(cell_rect.center(), vec2(badge_w, badge_h));
            painter.rect_filled(
                badge_rect,
                CornerRadius::same(4),
                if is_hovered { ACCENT } else { badge_bg },
            );
            painter.rect_stroke(
                badge_rect,
                CornerRadius::same(4),
                Stroke::new(0.8, line_color),
                StrokeKind::Inside,
            );
            painter.text(
                badge_rect.center(),
                Align2::CENTER_CENTER,
                &cell.code,
                strong(10.5),
                if is_hovered {
                    Color32::WHITE
                } else {
                    ACCENT_TEXT
                },
            );

            if let Some(pos) = click_pos
                && cell_rect.contains(pos)
            {
                clicked_tile = Some(i + map_offset);
            }
        }
        (clicked_tile, hovered_code)
    }

    pub(super) fn print_dialog(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.print_state.job_receiver {
            match rx.try_recv() {
                Ok(result) => {
                    self.print_state.job_receiver = None;
                    match result {
                        Ok(msg) => {
                            self.message = msg.clone();
                            self.print_state.status = Some((true, msg));
                        }
                        Err(err) => {
                            self.message = err.clone();
                            self.print_state.status = Some((false, err));
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.print_state.job_receiver = None;
                    let msg =
                        "O processo de impressão foi interrompido inesperadamente.".to_owned();
                    self.message = msg.clone();
                    self.print_state.status = Some((false, msg));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if self.active_doc_dialog != DocDialog::Print {
            return;
        }
        self.ensure_print_preview(ctx);

        let mut close = false;
        let mut open_sheet_setup = false;
        let mut trigger_print = false;
        let mut export_pdf = false;
        let busy = self.print_state.job_receiver.is_some();
        let viewport = ctx.content_rect();
        let modal_w = (viewport.width() - 48.0).clamp(740.0, 920.0);
        let max_body_h = (viewport.height() - 195.0).clamp(260.0, 560.0);

        let response = egui::Modal::new(egui::Id::unique("print_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(modal_w);
                super::dialogs::dialog_title(
                    ui,
                    Icon::Print,
                    "Imprimir em escala exata",
                    "Escolha as pranchas desejadas, ajuste papel/escala e divida folhas grandes em mosaico A4/A3 (1:1 em milímetros).",
                );

                ui.columns(2, |cols| {
                    // Left column: live exact-scale sheet / tile preview.
                    cols[0].vertical(|ui| {
                        let mut scroll = egui::style::ScrollStyle::solid();
                        scroll.bar_width = 8.0;
                        scroll.handle_min_length = 24.0;
                        scroll.bar_inner_margin = 4.0;
                        ui.spacing_mut().scroll = scroll;
                        egui::ScrollArea::vertical()
                            .id_salt("print_dialog_preview_scroll")
                            .max_height(max_body_h)
                            .auto_shrink([false, true])
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                            )
                            .show(ui, |ui| {
                        egui::Frame::new()
                            .fill(BAND)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(8)
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_min_size(vec2(350.0, 320.0));

                                // Multi-sheet and individual-tile navigation strip.
                                let nav_info = self.print_state.preview_meta.as_ref().map(|m| {
                                    (
                                        m.sheet_title.clone(),
                                        m.sheet_index,
                                        m.sheet_count,
                                        m.tile_plan.as_ref().is_some_and(TilePlan::needs_tiling),
                                        m.tile_page_count,
                                        m.tile_index,
                                        m.tile_label.clone(),
                                    )
                                });
                                if let Some((
                                    sheet_title,
                                    s_idx,
                                    s_count,
                                    has_tiles,
                                    t_count,
                                    t_idx,
                                    t_label,
                                )) = nav_info
                                {
                                    if s_count > 1 {
                                        ui.horizontal(|ui| {
                                            if ui.small_button("◀").clicked() {
                                                self.print_state.preview_sheet_index =
                                                    if s_idx == 0 { s_count - 1 } else { s_idx - 1 };
                                                self.print_state.preview_tile_index = None;
                                            }
                                            ui.label(
                                                RichText::new(format!(
                                                    "Prancha {}/{s_count} · {sheet_title}",
                                                    s_idx + 1
                                                ))
                                                .font(strong(11.5))
                                                .color(TEXT),
                                            );
                                            if ui.small_button("▶").clicked() {
                                                self.print_state.preview_sheet_index =
                                                    (s_idx + 1) % s_count;
                                                self.print_state.preview_tile_index = None;
                                            }
                                        });
                                        ui.add_space(4.0);
                                    } else {
                                        ui.label(
                                            RichText::new(format!("Prancha: {sheet_title}"))
                                                .font(strong(11.5))
                                                .color(TEXT_2),
                                        );
                                        ui.add_space(4.0);
                                    }

                                    if has_tiles {
                                        ui.horizontal_wrapped(|ui| {
                                            if toggle_pill(
                                                ui,
                                                "Grade completa",
                                                t_idx.is_none(),
                                                "Ver a prancha inteira com a grade do mosaico",
                                            )
                                            .clicked()
                                            {
                                                self.print_state.preview_tile_index = None;
                                            }
                                            let tile_btn_label = format!(
                                                "Folha {} individual",
                                                self.print_state.options.tiling.paper.short_name()
                                            );
                                            if toggle_pill(
                                                ui,
                                                &tile_btn_label,
                                                t_idx.is_some(),
                                                "Inspecionar cada peça individual com marcas de alinhamento e mini-mapa",
                                            )
                                            .clicked()
                                            {
                                                self.print_state.preview_tile_index = Some(0);
                                            }
                                            if let Some(cur_t) = t_idx {
                                                if ui.small_button("◀").clicked() {
                                                    let next = if cur_t == 0 {
                                                        t_count.saturating_sub(1)
                                                    } else {
                                                        cur_t - 1
                                                    };
                                                    self.print_state.preview_tile_index = Some(next);
                                                }
                                                if ui.small_button("▶").clicked() {
                                                    let next = (cur_t + 1) % t_count.max(1);
                                                    self.print_state.preview_tile_index = Some(next);
                                                }
                                                let lbl = t_label.as_deref().unwrap_or("Peça");
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{}/{t_count} · {lbl}",
                                                        cur_t + 1
                                                    ))
                                                    .size(11.0)
                                                    .color(ACCENT_TEXT),
                                                );
                                            }
                                        });
                                        ui.add_space(6.0);
                                    }
                                }

                                let mut clicked_tile_from_grid = None;
                                ui.vertical_centered(|ui| {
                                    if let Some(tex) = &self.print_state.preview_texture {
                                        let tex_size = tex.size_vec2();
                                        let max_w = (ui.available_width() - 16.0).clamp(260.0, 390.0);
                                        let max_h = 295.0;
                                        let scale = (max_w / tex_size.x.max(1.0))
                                            .min(max_h / tex_size.y.max(1.0));
                                        let draw_size = tex_size * scale;
                                        egui::Frame::new()
                                            .fill(PANEL)
                                            .stroke(Stroke::new(1.0, BORDER_STRONG))
                                            .shadow(egui::Shadow {
                                                offset: [0, 3],
                                                blur: 10,
                                                spread: 0,
                                                color: Color32::from_black_alpha(28),
                                            })
                                            .show(ui, |ui| {
                                                let img_resp = ui.add(
                                                    egui::Image::new((tex.id(), draw_size))
                                                        .sense(Sense::click()),
                                                );
                                                if let Some(meta) = &self.print_state.preview_meta
                                                    && meta.tile_index.is_none()
                                                    && let Some(plan) = &meta.tile_plan
                                                    && plan.needs_tiling()
                                                {
                                                    let hover_pos = img_resp.hover_pos();
                                                    let click_pos = img_resp
                                                        .clicked()
                                                        .then(|| img_resp.interact_pointer_pos())
                                                        .flatten();
                                                    let (clicked, hovered_code) =
                                                        Self::paint_tiling_grid_overlay(
                                                            ui,
                                                            img_resp.rect,
                                                            plan,
                                                            self.print_state
                                                                .options
                                                                .tiling
                                                                .include_assembly_map,
                                                            hover_pos,
                                                            click_pos,
                                                        );
                                                    clicked_tile_from_grid = clicked;
                                                    if let Some(code) = hovered_code {
                                                        img_resp
                                                            .on_hover_cursor(
                                                                egui::CursorIcon::PointingHand,
                                                            )
                                                            .on_hover_text(format!(
                                                                "Clique para inspecionar a peça {code} ({} 1:1)",
                                                                plan.paper.short_name()
                                                            ));
                                                    }
                                                }
                                            });
                                    } else if let Some(err) = &self.print_state.preview_error {
                                        ui.label(RichText::new(err).size(12.0).color(DANGER));
                                    } else {
                                        ui.label(
                                            RichText::new(crate::i18n::tr("Gerando prévia da prancha..."))
                                                .size(12.0)
                                                .color(MUTED),
                                        );
                                    }
                                });
                                if let Some(tile_idx) = clicked_tile_from_grid {
                                    self.print_state.preview_tile_index = Some(tile_idx);
                                }

                                if let Some(meta) = &self.print_state.preview_meta {
                                    ui.add_space(8.0);
                                    let (sw, sh) = meta.sheet_mm;
                                    ui.label(
                                        RichText::new(
                                            format!(
                                                "Folha {} ({sw:.0} × {sh:.0} mm) · Escala {} (1,00 m = {:.1} mm no papel)",
                                                meta.paper_label, meta.scale_label, meta.mm_per_meter
                                            )
                                            .replace('.', ","),
                                        )
                                        .size(11.5)
                                        .color(TEXT_2),
                                    );
                                    let (fit_text, fit_color) = if meta.sheet_expanded_for_scale {
                                        (
                                            format!(
                                                "Mosaico ajustado automaticamente ({}) para manter a escala {} exata sem encolher a planta.",
                                                meta.paper_label, meta.scale_label
                                            ),
                                            SUCCESS,
                                        )
                                    } else if meta.scale_was_shrunk {
                                        (
                                            format!(
                                                "Atenção: a escala pedida ({}) não coube nesta folha e foi reduzida para {}. Gire o papel, escolha folha maior ou ative o mosaico mantendo a escala.",
                                                meta.requested_scale_label, meta.scale_label
                                            ),
                                            WARNING,
                                        )
                                    } else if meta.fits {
                                        (
                                            "A planta cabe integralmente na área útil da prancha."
                                                .to_owned(),
                                            SUCCESS,
                                        )
                                    } else {
                                        (
                                            "Atenção: a planta excede a folha atual. Escolha uma folha maior ou clique em Melhor escala."
                                                .to_owned(),
                                            WARNING,
                                        )
                                    };
                                    ui.label(RichText::new(fit_text).size(11.5).color(fit_color));

                                    if let Some(plan) = &meta.tile_plan
                                        && plan.needs_tiling()
                                    {
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "Mosaico {} ({}): grade {} × {} = {} folhas por prancha · Total do lote: {} folha(s) 1:1",
                                                plan.paper.short_name(),
                                                plan.orientation_label(),
                                                plan.cols,
                                                plan.rows,
                                                plan.tile_count(),
                                                meta.total_job_pages
                                            ))
                                            .font(strong(11.5))
                                            .color(ACCENT_TEXT),
                                        );
                                        if meta.tile_index.is_none() {
                                            ui.label(
                                                RichText::new(
                                                    "Dica: clique em uma peça (A1, A2...) na prévia para inspecionar as marcas de montagem.",
                                                )
                                                .size(10.8)
                                                .color(MUTED),
                                            );
                                        }
                                    }
                                }
                            });
                            });
                    });

                    // Right column: sheet/discipline picker, paper/scale, A4 tiling, printer.
                    cols[1].vertical(|ui| {
                        let mut scroll = egui::style::ScrollStyle::solid();
                        scroll.bar_width = 10.0;
                        scroll.handle_min_length = 28.0;
                        scroll.bar_inner_margin = 6.0;
                        ui.spacing_mut().scroll = scroll;
                        egui::ScrollArea::vertical()
                            .id_salt("print_dialog_options_scroll")
                            .max_height(max_body_h)
                            .auto_shrink([false, false])
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                            )
                            .show(ui, |ui| {
                                self.print_dialog_sheets_card(ui);
                                ui.add_space(8.0);
                                self.print_dialog_paper_scale_card(ui);
                                ui.add_space(8.0);
                                self.print_dialog_tiling_card(ui);
                                ui.add_space(8.0);
                                self.print_dialog_printer_card(ui);
                                ui.add_space(10.0);
                            });
                    });
                });

                if let Some((ok, ref msg)) = self.print_state.status {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(msg)
                            .size(12.0)
                            .color(if ok { ACCENT_TEXT } else { DANGER }),
                    );
                }

                ui.add_space(12.0);
                let total_pages = self
                    .print_state
                    .preview_meta
                    .as_ref()
                    .map_or(1, |m| m.total_job_pages);
                ui.horizontal(|ui| {
                    let print_label = if busy {
                        "Imprimindo...".to_owned()
                    } else if self.print_state.options.use_system_dialog {
                        if total_pages > 1 {
                            format!("Imprimir ({total_pages} folhas)...")
                        } else {
                            "Imprimir (diálogo do sistema)...".to_owned()
                        }
                    } else if total_pages > 1 {
                        format!("Imprimir agora ({total_pages} folhas)")
                    } else {
                        "Imprimir agora".to_owned()
                    };
                    let can_print = !busy && self.print_state.preview_meta.is_some();
                    if ui
                        .add_enabled_ui(can_print, |ui| primary_button(ui, &print_label))
                        .inner
                        .clicked()
                    {
                        trigger_print = true;
                    }
                    let pdf_label = if self.print_state.options.tiling.enabled && total_pages > 1 {
                        format!(
                            "Salvar PDF mosaico {} ({total_pages} pág.)...",
                            self.print_state.options.tiling.paper.short_name()
                        )
                    } else {
                        "Salvar PDF em escala...".to_owned()
                    };
                    if ui
                        .add_enabled_ui(can_print, |ui| secondary_button(ui, &pdf_label))
                        .inner
                        .clicked()
                    {
                        export_pdf = true;
                    }
                    if secondary_button(ui, "Carimbo e margens...").clicked() {
                        open_sheet_setup = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, "Fechar").clicked() {
                            close = true;
                        }
                    });
                });
            });

        if trigger_print {
            self.start_print_job(ctx);
        }
        if export_pdf {
            self.export_print_dialog_pdf();
        }
        if open_sheet_setup {
            self.active_doc_dialog = DocDialog::Sheet;
        } else if close || response.should_close() {
            self.active_doc_dialog = DocDialog::None;
        }
    }

    fn print_dialog_sheets_card(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(PANEL_ALT)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(8)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(crate::i18n::tr("Pranchas a imprimir"))
                            .font(strong(13.0))
                            .color(TEXT),
                    );
                    if !self.project.sheet_set.sheets.is_empty() {
                        let is_set = matches!(self.print_state.options.target, PrintTarget::SheetSet(_));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_pill(
                                ui,
                                &format!("Conjunto ({})", self.project.sheet_set.sheets.len()),
                                is_set,
                                "Imprimir pranchas cadastradas no Conjunto de Pranchas",
                            )
                            .clicked()
                                && !is_set
                            {
                                let all_ids: Vec<u64> = self
                                    .project
                                    .sheet_set
                                    .sheets
                                    .iter()
                                    .map(|s| s.id)
                                    .collect();
                                self.print_state.options.target = PrintTarget::SheetSet(all_ids);
                                self.print_state.preview_sheet_index = 0;
                                self.print_state.preview_tile_index = None;
                            }
                            if toggle_pill(
                                ui,
                                "Por disciplina",
                                !is_set,
                                "Escolher pranchas individuais por disciplina (Elétrica, Fundações, etc.)",
                            )
                            .clicked()
                                && is_set
                            {
                                self.print_state.options.target =
                                    PrintTarget::Disciplines(vec![self.discipline]);
                                self.print_state.preview_sheet_index = 0;
                                self.print_state.preview_tile_index = None;
                            }
                        });
                    }
                });
                ui.add_space(6.0);

                let shift_down = ui.input(|i| i.modifiers.shift);
                match &mut self.print_state.options.target {
                    PrintTarget::Disciplines(selected) => {
                        ui.horizontal_wrapped(|ui| {
                            for disc in Discipline::ALL {
                                let active = selected.contains(&disc);
                                let resp = toggle_pill(
                                    ui,
                                    disc.label(),
                                    active,
                                    &format!(
                                        "Prancha {} (Shift+clique para combinar várias)",
                                        disc.label()
                                    ),
                                );
                                if resp.clicked() {
                                    if self.print_state.multi_discipline || shift_down {
                                        if active {
                                            if selected.len() > 1 {
                                                selected.retain(|&d| d != disc);
                                            }
                                        } else {
                                            selected.push(disc);
                                        }
                                    } else {
                                        selected.clear();
                                        selected.push(disc);
                                    }
                                    self.print_state.preview_sheet_index = 0;
                                    self.print_state.preview_tile_index = None;
                                }
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(
                                &mut self.print_state.multi_discipline,
                                "Selecionar várias pranchas",
                            );
                            if ui.small_button(crate::i18n::tr("Todas")).clicked() {
                                *selected = Discipline::ALL.to_vec();
                                self.print_state.multi_discipline = true;
                                self.print_state.preview_sheet_index = 0;
                                self.print_state.preview_tile_index = None;
                            }
                            if ui.small_button(crate::i18n::tr("Só aba atual")).clicked() {
                                *selected = vec![self.discipline];
                                self.print_state.multi_discipline = false;
                                self.print_state.preview_sheet_index = 0;
                                self.print_state.preview_tile_index = None;
                            }
                        });

                        if self.project.floors.levels.len() > 1 {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(crate::i18n::tr("Pavimento:")).size(12.0).color(TEXT_2));
                                let active_floor_name = self
                                    .project
                                    .active_floor()
                                    .map(|f| format!("Ativo ({})", f.name))
                                    .unwrap_or_else(|| "Ativo".to_owned());
                                let scope_label = match self.print_state.options.floor_scope {
                                    PrintFloorScope::Active => active_floor_name.clone(),
                                    PrintFloorScope::Floor(id) => self
                                        .project
                                        .floors
                                        .levels
                                        .iter()
                                        .find(|l| l.id == id)
                                        .map(|l| l.name.clone())
                                        .unwrap_or_else(|| active_floor_name.clone()),
                                    PrintFloorScope::AllFloors => format!(
                                        "Todos ({} pavimentos)",
                                        self.project.floors.levels.len()
                                    ),
                                };
                                let prev_scope = self.print_state.options.floor_scope;
                                egui::ComboBox::from_id_salt("print_floor_scope_combo")
                                    .width(200.0)
                                    .selected_text(scope_label)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut self.print_state.options.floor_scope,
                                            PrintFloorScope::Active,
                                            active_floor_name,
                                        );
                                        for lvl in &self.project.floors.levels {
                                            ui.selectable_value(
                                                &mut self.print_state.options.floor_scope,
                                                PrintFloorScope::Floor(lvl.id),
                                                lvl.label_with_elevation(),
                                            );
                                        }
                                        ui.selectable_value(
                                            &mut self.print_state.options.floor_scope,
                                            PrintFloorScope::AllFloors,
                                            "Todos os pavimentos",
                                        );
                                    });
                                if self.print_state.options.floor_scope != prev_scope {
                                    self.print_state.preview_sheet_index = 0;
                                    self.print_state.preview_tile_index = None;
                                }
                            });
                        }
                    }
                    PrintTarget::SheetSet(selected_ids) => {
                        let sheets: Vec<(u64, String)> = self
                            .project
                            .sheet_set
                            .sheets
                            .iter()
                            .map(|s| {
                                let name = if s.title.trim().is_empty() {
                                    s.content.label()
                                } else {
                                    s.title.trim()
                                };
                                (
                                    s.id,
                                    format!(
                                        "{} · {} ({})",
                                        s.code,
                                        name,
                                        s.layout.size.short_name()
                                    ),
                                )
                            })
                            .collect();
                        for (id, label) in &sheets {
                            let mut checked = selected_ids.contains(id);
                            if ui.checkbox(&mut checked, label).changed() {
                                if checked {
                                    if !selected_ids.contains(id) {
                                        selected_ids.push(*id);
                                    }
                                } else if selected_ids.len() > 1 {
                                    selected_ids.retain(|&x| x != *id);
                                }
                                self.print_state.preview_sheet_index = 0;
                                self.print_state.preview_tile_index = None;
                            }
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.small_button(crate::i18n::tr("Marcar todas")).clicked() {
                                *selected_ids = sheets.iter().map(|(id, _)| *id).collect();
                                self.print_state.preview_sheet_index = 0;
                                self.print_state.preview_tile_index = None;
                            }
                            if let Some((first_id, _)) = sheets.first()
                                && ui.small_button(crate::i18n::tr("Só primeira")).clicked()
                            {
                                *selected_ids = vec![*first_id];
                                self.print_state.preview_sheet_index = 0;
                                self.print_state.preview_tile_index = None;
                            }
                        });
                    }
                }
            });
    }

    fn print_dialog_paper_scale_card(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(PANEL_ALT)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(8)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(crate::i18n::tr("Papel e escala"))
                        .font(strong(13.0))
                        .color(TEXT),
                );
                if matches!(self.print_state.options.target, PrintTarget::SheetSet(_)) {
                    ui.label(
                        RichText::new(
                            "Pranchas do Conjunto usam o papel e a escala individuais de cada prancha.",
                        )
                        .size(11.0)
                        .color(MUTED),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for standard in PaperSize::STANDARD {
                        if toggle_pill(
                            ui,
                            standard.short_name(),
                            self.project.sheet.size == standard,
                            &standard.label(),
                        )
                        .clicked()
                        {
                            let prev = self.project.clone();
                            self.project.sheet.size = standard;
                            self.project.sheet.margins = SheetMargins::for_size(
                                standard,
                                self.project.sheet.margins.has_binding(),
                            );
                            self.record_change(prev);
                            self.print_state.preview_tile_index = None;
                        }
                    }
                });
                ui.add_space(4.0);
                let mut binding = self.project.sheet.margins.has_binding();
                if ui
                    .checkbox(
                        &mut binding,
                        crate::i18n::tr("Margem de encadernação (25 mm à esquerda, ABNT)"),
                    )
                    .on_hover_text(crate::i18n::tr("Desligue para folhas que não vão ser furadas e arquivadas: a margem esquerda fica igual às outras e o desenho ganha a largura."))
                    .changed()
                {
                    let prev = self.project.clone();
                    self.project.sheet.margins =
                        SheetMargins::for_size(self.project.sheet.size, binding);
                    self.record_change(prev);
                    self.print_state.preview_tile_index = None;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for orient in [Orientation::Landscape, Orientation::Portrait] {
                        if toggle_pill(
                            ui,
                            orient.label(),
                            self.project.sheet.orientation == orient,
                            orient.label(),
                        )
                        .clicked()
                        {
                            let prev = self.project.clone();
                            self.project.sheet.orientation = orient;
                            self.record_change(prev);
                            self.print_state.preview_tile_index = None;
                        }
                    }
                    if secondary_button(ui, "Melhor escala")
                        .on_hover_text(
                            "Escolhe a maior escala (e orientação) que cabe inteira na folha selecionada",
                        )
                        .clicked()
                    {
                        let mut best_orient = self.project.sheet.orientation;
                        let mut best_scale = DrawingScale::S1_250;
                        let mut best_eff = f64::INFINITY;
                        for orient in [self.project.sheet.orientation, Orientation::Landscape, Orientation::Portrait] {
                            let mut probe = self.project.sheet.clone();
                            probe.orientation = orient;
                            let (candidate, eff) = self.best_scale_for_layout(&probe);
                            if eff + 1e-6 < best_eff {
                                best_eff = eff;
                                best_orient = orient;
                                best_scale = candidate;
                            }
                        }
                        let prev = self.project.clone();
                        self.project.sheet.orientation = best_orient;
                        self.set_sheet_scale(best_scale);
                        self.record_change(prev);
                        self.print_state.preview_tile_index = None;
                    }
                });
                ui.add_space(6.0);
                let mut probe = self.project.sheet.clone();
                let mosaic_exact = self.print_state.options.tiling.enabled
                    && self.print_state.options.tiling.keep_exact_scale;
                ui.horizontal_wrapped(|ui| {
                    for scale in DrawingScale::SHEET_OPTIONS {
                        probe.scale = scale;
                        let eff = crate::io::export::sheet::effective_scale_denominator(
                            &self.project,
                            &probe,
                        );
                        let eff_label = DrawingScale::Custom { denominator: eff }.label();
                        let mm_txt = format!("{:.1}", scale.mm_per_meter()).replace('.', ",");
                        let tip = if eff <= scale.denominator() + 1e-6 {
                            format!(
                                "1,00 m real = {mm_txt} mm no papel (cabe inteira na folha fixa {})",
                                self.project.sheet.size.short_name()
                            )
                        } else if mosaic_exact {
                            format!(
                                "1,00 m real = {mm_txt} mm no papel (em Mosaico mantém {}; na folha fixa reduz para {eff_label})",
                                scale.label()
                            )
                        } else {
                            format!(
                                "1,00 m real = {mm_txt} mm no papel (excede a folha fixa {} — reduz para {eff_label})",
                                self.project.sheet.size.short_name()
                            )
                        };
                        if toggle_pill(
                            ui,
                            &scale.label(),
                            self.project.sheet.scale == scale,
                            &tip,
                        )
                        .clicked()
                        {
                            let prev = self.project.clone();
                            self.set_sheet_scale(scale);
                            self.record_change(prev);
                            self.print_state.preview_tile_index = None;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Imperiais:")
                            .size(11.0)
                            .color(MUTED),
                    );
                    for scale in DrawingScale::IMPERIAL_OPTIONS {
                        let mm_txt = format!("{:.2}", scale.mm_per_meter()).replace('.', ",");
                        let tip = format!(
                            "Escala arquitetônica imperial (1:{:.0} · 1,00 m = {mm_txt} mm)",
                            scale.denominator()
                        );
                        if toggle_pill(
                            ui,
                            &scale.label(),
                            self.project.sheet.scale == scale,
                            &tip,
                        )
                        .clicked()
                        {
                            let prev = self.project.clone();
                            self.set_sheet_scale(scale);
                            self.record_change(prev);
                            self.print_state.preview_tile_index = None;
                        }
                    }
                });
                let pens = self
                    .project
                    .graphics
                    .scaled_doc_style(&self.project.doc_style, self.project.sheet.scale);
                let m = self.project.sheet.margins;
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        format!(
                            "Espessuras WYSIWYG na escala {}: paredes {:.2} mm · aberturas {:.2} mm · cotas {:.2} mm · margens E/D/S/I {:.0}/{:.0}/{:.0}/{:.0} mm",
                            self.project.sheet.scale.label(),
                            pens.wall_pen_mm,
                            pens.opening_pen_mm,
                            pens.dimension_pen_mm,
                            m.left_mm,
                            m.right_mm,
                            m.top_mm,
                            m.bottom_mm
                        )
                        .replace('.', ","),
                    )
                    .size(11.0)
                    .color(MUTED),
                );
                if let Some(meta) = &self.print_state.preview_meta {
                    ui.add_space(5.0);
                    let mm_txt = format!("{:.1}", meta.mm_per_meter).replace('.', ",");
                    let (scale_status, status_color) = if meta.sheet_expanded_for_scale {
                        (
                            format!(
                                "Mosaico ativo mantendo {} na impressão (1,00 m = {mm_txt} mm).",
                                meta.scale_label
                            ),
                            SUCCESS,
                        )
                    } else if meta.scale_was_shrunk {
                        (
                            format!(
                                "Folha fixa reduziu {} para {} (ative Mosaico abaixo para manter a escala).",
                                meta.requested_scale_label, meta.scale_label
                            ),
                            WARNING,
                        )
                    } else {
                        (
                            format!(
                                "Escala efetiva na impressão: {} (1,00 m = {mm_txt} mm).",
                                meta.scale_label
                            ),
                            TEXT_2,
                        )
                    };
                    ui.label(RichText::new(scale_status).size(11.5).color(status_color));
                }
            });
    }

    fn print_dialog_tiling_card(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(PANEL_ALT)
            .stroke(Stroke::new(
                1.0,
                if self.print_state.options.tiling.enabled {
                    ACCENT
                } else {
                    BORDER
                },
            ))
            .corner_radius(8)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(crate::i18n::tr("Mosaico em folhas menores (sem recortar)"))
                        .font(strong(13.0))
                        .color(TEXT),
                );
                ui.add_space(4.0);
                let tiling = &mut self.print_state.options.tiling;
                if ui
                    .checkbox(
                        &mut tiling.enabled,
                        "Dividir prancha grande (A3/A2/A1/A0) em folhas A4/A3 em escala 1:1",
                    )
                    .changed()
                {
                    self.print_state.preview_tile_index = None;
                }

                if !tiling.enabled {
                    ui.label(
                        RichText::new(
                            "Ideal quando você não tem plotter A2/A1: imprime em folhas A4 comuns em escala 1:1 para juntar com fita por trás ou com cola, sem precisar recortar nenhuma folha.",
                        )
                        .size(11.0)
                        .color(MUTED),
                    );
                    return;
                }

                let active_sheet_mm = self
                    .print_state
                    .preview_meta
                    .as_ref()
                    .map_or_else(|| self.project.sheet.sheet_mm(), |m| m.sheet_mm);
                let plan = TilePlan::compute(active_sheet_mm, *tiling);

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(crate::i18n::tr("Papel da impressora:")).size(11.5).color(TEXT_2));
                    for paper in TilePaper::ALL {
                        if toggle_pill(ui, paper.short_name(), tiling.paper == paper, paper.label())
                            .clicked()
                        {
                            tiling.paper = paper;
                            self.print_state.preview_tile_index = None;
                        }
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new(crate::i18n::tr("Peças:")).size(11.5).color(TEXT_2));
                    for orient in TileOrientation::ALL {
                        if toggle_pill(
                            ui,
                            orient.label(),
                            tiling.orientation == orient,
                            "Orientação das folhas do mosaico",
                        )
                        .clicked()
                        {
                            tiling.orientation = orient;
                            self.print_state.preview_tile_index = None;
                        }
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(crate::i18n::tr("Montagem:")).size(11.5).color(TEXT_2));
                    for mode in TileJoinMode::ALL {
                        if toggle_pill(ui, mode.label(), tiling.join_mode == mode, mode.hint())
                            .clicked()
                        {
                            tiling.join_mode = mode;
                            self.print_state.preview_tile_index = None;
                        }
                    }
                });
                ui.label(RichText::new(tiling.join_mode.hint()).size(10.8).color(MUTED));

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if tiling.join_mode == TileJoinMode::GlueOverlap {
                        ui.label(
                            RichText::new(crate::i18n::tr("Faixa de cola:"))
                                .size(11.5)
                                .color(TEXT_2),
                        );
                        if ui
                            .add(
                                egui::DragValue::new(&mut tiling.overlap_mm)
                                    .range(5..=30)
                                    .suffix(" mm"),
                            )
                            .on_hover_text(
                                "Largura da faixa azul onde você passa cola e encosta a borda original da folha vizinha (sem cortar)",
                            )
                            .changed()
                        {
                            self.print_state.preview_tile_index = None;
                        }
                        ui.add_space(10.0);
                    }
                    let (margin_label, margin_range, margin_tip) =
                        if tiling.join_mode == TileJoinMode::GlueOverlap {
                            (
                                "Margem de dobra:",
                                5..=12,
                                "Largura da margem branca dobrada para trás com régua (sem tesoura). 6 mm elimina o espaço em branco de impressoras HP/Epson.",
                            )
                        } else {
                            (
                                "Recuo das marcas:",
                                4..=15,
                                "Distância das marcas azuis em relação à borda da folha para ficarem dentro da área imprimível (não altera a escala 1:1)",
                            )
                        };
                    ui.label(RichText::new(margin_label).size(11.5).color(TEXT_2));
                    if ui
                        .add(
                            egui::DragValue::new(&mut tiling.margin_mm)
                                .range(margin_range)
                                .suffix(" mm"),
                        )
                        .on_hover_text(margin_tip)
                        .changed()
                    {
                        self.print_state.preview_tile_index = None;
                    }
                });

                ui.add_space(4.0);
                if ui
                    .checkbox(
                        &mut tiling.keep_exact_scale,
                        "Manter escala escolhida sem reduzir (ajustar grade de folhas)",
                    )
                    .on_hover_text(
                        "Se a planta na escala escolhida (ex.: 1:50) não couber no formato selecionado, ajusta automaticamente a grade de folhas A4/A3 para imprimir na escala exata 1:1 sem encolher o desenho.",
                    )
                    .changed()
                {
                    self.print_state.preview_tile_index = None;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut tiling.alignment_marks, crate::i18n::tr("Marcas de alinhamento"));
                    ui.checkbox(&mut tiling.show_minimap, crate::i18n::tr("Mini-mapa em cada folha"));
                });
                if ui
                    .checkbox(
                        &mut tiling.include_assembly_map,
                        "Incluir página guia de montagem (mapa completo numerado)",
                    )
                    .changed()
                {
                    self.print_state.preview_tile_index = None;
                }

                ui.add_space(4.0);
                if plan.needs_tiling() {
                    let extra = if tiling.include_assembly_map {
                        " + 1 mapa guia"
                    } else {
                        ""
                    };
                    let mode_info = match plan.join_mode {
                        TileJoinMode::TapeBack => "fita atrás".to_owned(),
                        TileJoinMode::GlueOverlap => {
                            format!("cola {:.0} mm", plan.overlap_mm)
                        }
                    };
                    ui.label(
                        RichText::new(format!(
                            "Resultado: {} × {} = {} folhas {} ({}) · {mode_info}{extra}, 1:1 sem recortar.",
                            plan.cols,
                            plan.rows,
                            plan.tile_count(),
                            plan.paper.short_name(),
                            plan.orientation_label(),
                        ))
                        .font(strong(11.5))
                        .color(ACCENT_TEXT),
                    );
                } else {
                    ui.label(
                        RichText::new(format!(
                            "A prancha atual já cabe em 1 folha {}. Escolha uma folha maior (A3, A2, A1 ou A0) acima para dividir em mosaico.",
                            tiling.paper.short_name()
                        ))
                        .size(11.2)
                        .color(WARNING),
                    );
                }
            });
    }

    fn print_dialog_printer_card(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(PANEL_ALT)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(8)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(crate::i18n::tr("Impressora e qualidade"))
                        .font(strong(13.0))
                        .color(TEXT),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(crate::i18n::tr("Impressora:"))
                            .size(12.0)
                            .color(TEXT_2),
                    );
                    let current_label = self
                        .print_state
                        .options
                        .printer
                        .as_deref()
                        .unwrap_or("Padrão do sistema");
                    egui::ComboBox::from_id_salt("print_printer_combo")
                        .width(210.0)
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.print_state.options.printer,
                                None,
                                "Padrão do sistema",
                            );
                            for name in &self.print_state.printers {
                                ui.selectable_value(
                                    &mut self.print_state.options.printer,
                                    Some(name.clone()),
                                    name,
                                );
                            }
                        });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(crate::i18n::tr("Cópias:"))
                            .size(12.0)
                            .color(TEXT_2),
                    );
                    ui.add(
                        egui::DragValue::new(&mut self.print_state.options.copies).range(1..=99),
                    );
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(crate::i18n::tr("Resolução:"))
                            .size(12.0)
                            .color(TEXT_2),
                    );
                    for dpi in [150u32, 300u32] {
                        if toggle_pill(
                            ui,
                            &format!("{dpi} DPI"),
                            self.print_state.options.dpi == dpi,
                            "Qualidade de rasterização",
                        )
                        .clicked()
                        {
                            self.print_state.options.dpi = dpi;
                        }
                    }
                });
                ui.add_space(6.0);
                ui.checkbox(
                    &mut self.print_state.options.monochrome,
                    "Impressão monocromática (P&B técnico)",
                );
                ui.checkbox(
                    &mut self.print_state.options.use_system_dialog,
                    "Abrir diálogo de impressão do sistema antes de imprimir",
                );
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{geometry::Point, sheet::SheetLayout};

    #[test]
    fn print_dialog_renders_headlessly_with_discipline_selection_and_a4_tiling() {
        let ctx = egui::Context::default();
        let mut app = FloorPlanApp::new(&ctx);
        app.project.sheet = SheetLayout::standard(PaperSize::A2, Orientation::Portrait);
        app.project.sheet.scale = DrawingScale::S1_100;
        app.project
            .add_room(Point::new(0.0, 0.0), Point::new(6.0, 8.0), "Sala")
            .unwrap();
        app.project.generate_structure();
        app.project.generate_electrical_points();

        // Opening Print from Electrical tab preselects Electrical.
        app.discipline = Discipline::Electrical;
        app.open_print_dialog();
        assert_eq!(
            app.print_state.options.target,
            PrintTarget::Disciplines(vec![Discipline::Electrical])
        );

        // Enable A4 poster tiling with assembly map and render full grid + single tile.
        app.print_state.options.tiling.enabled = true;
        app.print_state.options.tiling.include_assembly_map = true;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw.clone(), |_| {
            app.print_dialog(&ctx);
        });
        out.textures_delta.clear();
        let meta = app
            .print_state
            .preview_meta
            .as_ref()
            .expect("preview should render");
        assert_eq!(meta.sheet_title, "Elétrica");
        // A2 Portrait in GlueOverlap (default: 12 mm overlap + 6 mm fold) = 1 map + 6 A4 sheets = 7 pages.
        assert_eq!(meta.total_job_pages, 7);
        assert!(meta.tile_plan.as_ref().is_some_and(TilePlan::needs_tiling));

        // Switch preview to an individual A4 tile and render again without panic.
        app.print_state.preview_tile_index = Some(1);
        let mut out2 = ctx.run_ui(raw.clone(), |_| {
            app.print_dialog(&ctx);
        });
        out2.textures_delta.clear();
        let tile_meta = app.print_state.preview_meta.as_ref().unwrap();
        assert_eq!(tile_meta.tile_index, Some(1));
        assert!(tile_meta.tile_label.as_deref().unwrap().contains("A1"));

        // Selecting both Electrical and Foundations doubles the tiled job page count (7 + 7 = 14).
        app.print_state.options.target =
            PrintTarget::Disciplines(vec![Discipline::Electrical, Discipline::Foundations]);
        app.print_state.preview_sheet_index = 1;
        app.print_state.preview_tile_index = None;
        let mut out3 = ctx.run_ui(raw, |_| {
            app.print_dialog(&ctx);
        });
        out3.textures_delta.clear();
        let bundle_meta = app.print_state.preview_meta.as_ref().unwrap();
        assert_eq!(bundle_meta.sheet_count, 2);
        assert_eq!(bundle_meta.sheet_index, 1);
        assert_eq!(bundle_meta.sheet_title, "Fundações");
        assert_eq!(bundle_meta.total_job_pages, 14);
    }
}
