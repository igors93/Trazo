//! Technical sheet configuration dialog: paper size (A4–A0 and custom),
//! orientation and ABNT NBR 16752 margins.

use eframe::egui::{self, Margin, RichText, Stroke};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{FixedWidth, field_width_for, primary_button, secondary_button, toggle_pill};
use crate::domain::{
    doc_style::{DimensionTick, DimensionUnit, DocStyle, DocStylePreset, NBR_6492_DISCLAIMER},
    sheet::{DrawingScale, Orientation, PaperSize, SheetMargins},
};

impl FloorPlanApp {
    pub(super) fn sheet_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Sheet {
            return;
        }
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("sheet_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(600.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::ExportPdf,
                    "Prancha técnica",
                    "Configure o formato da folha (A4 a A0 ou personalizado), orientação e margens ABNT.",
                );

                egui::ScrollArea::vertical()
                    .max_height(460.0)
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .fill(PANEL_ALT)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(8)
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Formato da folha")
                                        .font(strong(13.0))
                                        .color(TEXT),
                                );
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for standard in PaperSize::STANDARD {
                                let selected = self.project.sheet.size == standard;
                                if toggle_pill(ui, standard.short_name(), selected, &standard.label())
                                    .clicked()
                                {
                                    let prev = self.project.clone();
                                    self.project.sheet.size = standard;
                                    self.project.sheet.margins = SheetMargins::for_size(
                                        standard,
                                        self.project.sheet.margins.has_binding(),
                                    );
                                    self.record_change(prev);
                                }
                            }
                            let is_custom = matches!(self.project.sheet.size, PaperSize::Custom { .. });
                            if toggle_pill(
                                ui,
                                "Personalizado",
                                is_custom,
                                "Definir largura e altura em milímetros",
                            )
                            .clicked()
                                && !is_custom
                            {
                                let prev = self.project.clone();
                                let (w, h) = self.project.sheet.sheet_mm();
                                self.project.sheet.size = PaperSize::Custom {
                                    width_mm: w,
                                    height_mm: h,
                                };
                                self.record_change(prev);
                            }
                        });

                        if let PaperSize::Custom {
                            mut width_mm,
                            mut height_mm,
                        } = self.project.sheet.size
                        {
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Largura (mm):").size(12.0).color(TEXT_2));
                                let w_resp = ui.add(
                                    egui::DragValue::new(&mut width_mm)
                                        .range(100.0..=5000.0)
                                        .speed(5.0),
                                );
                                ui.label(RichText::new("Altura (mm):").size(12.0).color(TEXT_2));
                                let h_resp = ui.add(
                                    egui::DragValue::new(&mut height_mm)
                                        .range(100.0..=5000.0)
                                        .speed(5.0),
                                );
                                if w_resp.changed() || h_resp.changed() {
                                    self.project.sheet.size = PaperSize::Custom {
                                        width_mm,
                                        height_mm,
                                    };
                                    self.mark_edited_outside_history();
                                }
                            });
                        }

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Orientação:").size(12.0).color(TEXT_2));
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
                                }
                            }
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
                            }
                        });

                        ui.add_space(8.0);
                        let (sw, sh) = self.project.sheet.sheet_mm();
                        let (_, _, pw, ph) = self.project.sheet.printable_rect_mm();
                        ui.label(
                            RichText::new(format!(
                                "Folha: {sw:.0} × {sh:.0} mm · Área útil de desenho: {pw:.0} × {ph:.0} mm (margem esquerda {:.0} mm)",
                                self.project.sheet.margins.left_mm
                            ))
                            .size(12.0)
                            .color(MUTED),
                        );
                    });

                ui.add_space(10.0);
                egui::Frame::new()
                    .fill(PANEL_ALT)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(8)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Escala desejada")
                                .font(strong(13.0))
                                .color(TEXT),
                        );
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for scale in DrawingScale::SHEET_OPTIONS {
                                if toggle_pill(
                                    ui,
                                    &scale.label(),
                                    self.project.sheet.scale == scale,
                                    &format!(
                                        "1,00 m real = {:.1} mm no papel",
                                        scale.mm_per_meter()
                                    ),
                                )
                                .clicked()
                                {
                                    let prev = self.project.clone();
                                    self.set_sheet_scale(scale);
                                    self.record_change(prev);
                                }
                            }
                            if self.project.bounds().is_some()
                                && secondary_button(ui, "Melhor escala").clicked()
                            {
                                let (best, _) = self.best_scale_for_layout(&self.project.sheet);
                                let prev = self.project.clone();
                                self.set_sheet_scale(best);
                                self.record_change(prev);
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Imperiais:").size(11.5).color(MUTED));
                            for scale in DrawingScale::IMPERIAL_OPTIONS {
                                if toggle_pill(
                                    ui,
                                    &scale.label(),
                                    self.project.sheet.scale == scale,
                                    &format!(
                                        "1:{:.0} · 1,00 m real = {:.2} mm no papel",
                                        scale.denominator(),
                                        scale.mm_per_meter()
                                    ),
                                )
                                .clicked()
                                {
                                    let prev = self.project.clone();
                                    self.set_sheet_scale(scale);
                                    self.record_change(prev);
                                }
                            }
                        });
                        if let Some((min, max)) = self.project.bounds() {
                            let plan_w = (max.x - min.x).max(0.5);
                            let plan_h = (max.y - min.y).max(0.5);
                            let eff = crate::io::export::sheet::effective_scale_denominator(
                                &self.project,
                                &self.project.sheet,
                            );
                            let fits = eff <= self.project.sheet.scale.denominator() + 1e-6;
                            let eff_label = DrawingScale::Custom { denominator: eff }.label();
                            ui.add_space(4.0);
                            let (status, color) = if fits {
                                let w_txt = format!("{plan_w:.1}").replace('.', ",");
                                let h_txt = format!("{plan_h:.1}").replace('.', ",");
                                (
                                    format!(
                                        "Planta de {w_txt} × {h_txt} m na folha {}. A escala efetiva é {}.",
                                        self.project.sheet.size.short_name(),
                                        self.project.sheet.scale.label()
                                    ),
                                    TEXT_2,
                                )
                            } else {
                                (
                                    format!(
                                        "A planta excede o espaço da folha {} em {}: sem Mosaico, a exportação reduz para {}.",
                                        self.project.sheet.size.short_name(),
                                        self.project.sheet.scale.label(),
                                        eff_label
                                    ),
                                    WARNING,
                                )
                            };
                            ui.label(RichText::new(status).size(12.0).color(color));
                        }
                        ui.label(
                            RichText::new("A escala efetiva aparece no carimbo da prancha.")
                                .size(12.0)
                                .color(TEXT_2),
                        );
                    });

                ui.add_space(10.0);
                egui::Frame::new()
                    .fill(PANEL_ALT)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(8)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Carimbo, identificação, legenda e paginação")
                                .font(strong(13.0))
                                .color(TEXT),
                        );
                        ui.add_space(6.0);
                        let tb = &mut self.project.sheet.title_block;
                        let mut changed = false;
                        // The right column holds a CAU/CREA registration and a
                        // date, which 80 px clipped ("A123456-7", "19/11/2026").
                        // Fixed widths: the grid would keep the left column's
                        // fields at 34 px.
                        let right_width = field_width_for(ui, "CREA 5060123456");
                        egui::Grid::new("title_block_grid")
                            .num_columns(4)
                            .spacing([8.0, 6.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Desenho:").size(12.0).color(TEXT_2));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut tb.drawing_title)
                                            .fixed_width(170.0),
                                    )
                                    .changed();
                                ui.label(RichText::new("Prancha:").size(12.0).color(TEXT_2));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut tb.sheet_number)
                                            .fixed_width(right_width)
                                            .hint_text("01/03"),
                                    )
                                    .changed();
                                ui.end_row();

                                ui.label(RichText::new("Cliente:").size(12.0).color(TEXT_2));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut tb.client)
                                            .fixed_width(170.0),
                                    )
                                    .changed();
                                ui.label(RichText::new("Revisão:").size(12.0).color(TEXT_2));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut tb.revision)
                                            .fixed_width(right_width)
                                            .hint_text("R00"),
                                    )
                                    .changed();
                                ui.end_row();

                                ui.label(RichText::new("Responsável:").size(12.0).color(TEXT_2));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut tb.author)
                                            .fixed_width(170.0),
                                    )
                                    .changed();
                                ui.label(RichText::new("CAU/CREA:").size(12.0).color(TEXT_2));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut tb.registration)
                                            .fixed_width(right_width),
                                    )
                                    .changed();
                                ui.end_row();

                                ui.label(RichText::new("Endereço:").size(12.0).color(TEXT_2));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut tb.address)
                                            .fixed_width(170.0),
                                    )
                                    .changed();
                                ui.label(RichText::new("Data:").size(12.0).color(TEXT_2));
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut tb.date)
                                            .fixed_width(right_width)
                                            .hint_text("19/11/2026"),
                                    )
                                    .changed();
                                ui.end_row();
                            });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            changed |= toggle_pill(
                                ui,
                                "Carimbo",
                                tb.show_title_block,
                                "Incluir carimbo ABNT no canto inferior direito",
                            )
                            .clicked()
                            .then(|| tb.show_title_block = !tb.show_title_block)
                            .is_some();
                            changed |= toggle_pill(
                                ui,
                                "Legenda",
                                tb.show_legend,
                                "Incluir legenda de símbolos técnicos",
                            )
                            .clicked()
                            .then(|| tb.show_legend = !tb.show_legend)
                            .is_some();
                            changed |= toggle_pill(
                                ui,
                                "Norte",
                                tb.show_north,
                                "Incluir indicação do Norte",
                            )
                            .clicked()
                            .then(|| tb.show_north = !tb.show_north)
                            .is_some();
                            changed |= toggle_pill(
                                ui,
                                "Escala gráfica",
                                tb.show_scale_bar,
                                "Incluir barra de escala gráfica proporcional",
                            )
                            .clicked()
                            .then(|| tb.show_scale_bar = !tb.show_scale_bar)
                            .is_some();
                        });
                        if changed {
                            self.mark_edited_outside_history();
                        }
                    });

                        ui.add_space(10.0);
                        egui::Frame::new()
                            .fill(PANEL_ALT)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(8)
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Estilo de documentação (Normas Brasileiras)")
                                        .font(strong(13.0))
                                        .color(TEXT),
                                );
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    for preset in DocStylePreset::ALL {
                                        if toggle_pill(
                                            ui,
                                            preset.label(),
                                            self.project.doc_style.preset == preset,
                                            preset.label(),
                                        )
                                        .clicked()
                                        {
                                            let prev = self.project.clone();
                                            self.project.doc_style = DocStyle::from_preset(preset);
                                            self.record_change(prev);
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("Terminal de cota:").size(12.0).color(TEXT_2));
                                    for tick in DimensionTick::ALL {
                                        if toggle_pill(
                                            ui,
                                            tick.label(),
                                            self.project.doc_style.tick == tick,
                                            tick.label(),
                                        )
                                        .clicked()
                                        {
                                            let prev = self.project.clone();
                                            self.project.doc_style.tick = tick;
                                            self.record_change(prev);
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Unidade das cotas:").size(12.0).color(TEXT_2));
                                    for unit in [DimensionUnit::Centimetres, DimensionUnit::Metres] {
                                        if toggle_pill(
                                            ui,
                                            unit.label(),
                                            self.project.doc_style.unit == unit,
                                            unit.label(),
                                        )
                                        .clicked()
                                        {
                                            let prev = self.project.clone();
                                            self.project.doc_style.unit = unit;
                                            self.record_change(prev);
                                        }
                                    }
                                    if ui
                                        .checkbox(
                                            &mut self.project.doc_style.monochrome,
                                            "Monocromático (P&B)",
                                        )
                                        .changed()
                                    {
                                        self.mark_edited_outside_history();
                                    }
                                });
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(NBR_6492_DISCLAIMER)
                                        .size(11.0)
                                        .color(MUTED),
                                );
                            });

                        ui.add_space(10.0);
                        egui::Frame::new()
                            .fill(PANEL_ALT)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(8)
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Modelo de carimbo, escritório e logotipo")
                                        .font(strong(13.0))
                                        .color(TEXT),
                                );
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    for tpl in crate::domain::sheet::TitleBlockTemplate::ALL {
                                        if toggle_pill(
                                            ui,
                                            tpl.label(),
                                            self.project.sheet.title_block.template == tpl,
                                            tpl.label(),
                                        )
                                        .clicked()
                                        {
                                            let prev = self.project.clone();
                                            self.project.sheet.title_block.template = tpl;
                                            self.record_change(prev);
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Escritório:").size(12.0).color(TEXT_2));
                                    if ui
                                        .add(
                                            egui::TextEdit::singleline(
                                                &mut self.project.sheet.title_block.office_name,
                                            )
                                            .desired_width(210.0),
                                        )
                                        .changed()
                                    {
                                        self.mark_edited_outside_history();
                                    }
                                    if secondary_button(ui, "Logo PNG/SVG…").clicked()
                                        && let Some(path) = rfd::FileDialog::new()
                                            .add_filter("Logo", &["png", "svg", "jpg", "jpeg"])
                                            .pick_file()
                                        && let Ok(bytes) = std::fs::read(&path)
                                        && bytes.len() <= 512 * 1024
                                    {
                                        use base64::Engine;
                                        let mime = match path
                                            .extension()
                                            .and_then(|e| e.to_str())
                                            .unwrap_or("")
                                            .to_lowercase()
                                            .as_str()
                                        {
                                            "svg" => "image/svg+xml",
                                            "jpg" | "jpeg" => "image/jpeg",
                                            _ => "image/png",
                                        };
                                        let encoded =
                                            base64::engine::general_purpose::STANDARD.encode(bytes);
                                        let prev = self.project.clone();
                                        self.project.sheet.title_block.logo_data_uri =
                                            format!("data:{mime};base64,{encoded}");
                                        self.record_change(prev);
                                        self.message = "Logotipo incorporado ao carimbo.".to_owned();
                                    }
                                    if !self.project.sheet.title_block.logo_data_uri.is_empty()
                                        && ui.small_button("Limpar logo").clicked()
                                    {
                                        let prev = self.project.clone();
                                        self.project.sheet.title_block.logo_data_uri.clear();
                                        self.record_change(prev);
                                    }
                                });
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    if secondary_button(ui, "Sincronizar nuvens de revisão")
                                        .on_hover_text("Vincula marcações abertas da planta como novas linhas na tabela de revisões da prancha")
                                        .clicked()
                                    {
                                        let prev = self.project.clone();
                                        let sid = self.project.sheet_set.ensure_default_sheet(
                                            &self.project.sheet,
                                            &self.project.name,
                                        );
                                        match self.project.sync_revision_clouds_to_sheet(sid) {
                                            Ok(n) if n > 0 => {
                                                self.record_change(prev);
                                                self.message = format!(
                                                    "{n} nuvem(ns) de revisão vinculada(s) ao carimbo."
                                                );
                                            }
                                            Ok(_) => {
                                                self.message =
                                                    "Nenhuma nova nuvem de revisão pendente."
                                                        .to_owned();
                                            }
                                            Err(err) => self.message = err,
                                        }
                                    }
                                });
                            });

                        ui.add_space(10.0);
                        egui::Frame::new()
                            .fill(PANEL_ALT)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(8)
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                use crate::domain::sheet::SheetViewportKind;
                                ui.label(
                                    RichText::new("Compositor de Prancha (Paper Space · arraste as vistas)")
                                        .font(strong(13.0))
                                        .color(TEXT),
                                );
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    if secondary_button(ui, "Auto-compor").clicked() {
                                        let prev = self.project.clone();
                                        self.project.sheet.auto_compose_default_viewports();
                                        self.record_change(prev);
                                    }
                                    if secondary_button(ui, "+ Planta").clicked() {
                                        let prev = self.project.clone();
                                        let sc = Some(self.project.sheet.scale);
                                        self.project.sheet.add_viewport(
                                            "Planta Baixa",
                                            SheetViewportKind::FloorPlan,
                                            5.0,
                                            5.0,
                                            160.0,
                                            120.0,
                                            sc,
                                        );
                                        self.record_change(prev);
                                    }
                                    if secondary_button(ui, "+ Quadro").clicked() {
                                        let prev = self.project.clone();
                                        self.project.sheet.add_viewport(
                                            "Quadro de Áreas",
                                            SheetViewportKind::Schedule,
                                            170.0,
                                            5.0,
                                            95.0,
                                            90.0,
                                            None,
                                        );
                                        self.record_change(prev);
                                    }
                                    if secondary_button(ui, "+ Detalhe").clicked() {
                                        let prev = self.project.clone();
                                        self.project.sheet.add_viewport(
                                            "Ampliação / Detalhe",
                                            SheetViewportKind::DetailCallout { detail_id: 1 },
                                            170.0,
                                            100.0,
                                            90.0,
                                            70.0,
                                            Some(DrawingScale::S1_20),
                                        );
                                        self.record_change(prev);
                                    }
                                    if !self.project.sheet.viewports.is_empty()
                                        && ui.small_button("Limpar vistas").clicked()
                                    {
                                        let prev = self.project.clone();
                                        self.project.sheet.viewports.clear();
                                        self.record_change(prev);
                                    }
                                });
                                ui.add_space(6.0);
                                // Interactive scaled preview canvas of the sheet
                                let (sw, sh) = self.project.sheet.sheet_mm();
                                let (mx, my, fw, fh) = self.project.sheet.printable_rect_mm();
                                let preview_w = 540.0_f32;
                                let px_per_mm = (preview_w / sw.max(100.0) as f32).min(220.0 / sh.max(100.0) as f32);
                                let canvas_size = egui::vec2(sw as f32 * px_per_mm, sh as f32 * px_per_mm);
                                let (rect, resp) = ui.allocate_exact_size(canvas_size, egui::Sense::drag());
                                let painter = ui.painter_at(rect);
                                painter.rect(
                                    rect,
                                    2.0,
                                    egui::Color32::WHITE,
                                    Stroke::new(1.2, BORDER_STRONG),
                                    egui::StrokeKind::Inside,
                                );
                                let frame_rect = egui::Rect::from_min_size(
                                    rect.min + egui::vec2(mx as f32 * px_per_mm, my as f32 * px_per_mm),
                                    egui::vec2(fw as f32 * px_per_mm, fh as f32 * px_per_mm),
                                );
                                painter.rect_stroke(
                                    frame_rect,
                                    0.0,
                                    Stroke::new(1.0, TEXT),
                                    egui::StrokeKind::Inside,
                                );
                                // Title block preview box
                                if self.project.sheet.title_block.show_title_block {
                                    let (tw, th) = self.project.sheet.title_block.template.dimensions_mm();
                                    let tb_w = (tw.min(fw) as f32) * px_per_mm;
                                    let tb_h = (th.min(fh * 0.45) as f32) * px_per_mm;
                                    let tb_rect = egui::Rect::from_min_size(
                                        egui::pos2(frame_rect.max.x - tb_w, frame_rect.max.y - tb_h),
                                        egui::vec2(tb_w, tb_h),
                                    );
                                    painter.rect(
                                        tb_rect,
                                        1.0,
                                        egui::Color32::from_rgb(241, 245, 249),
                                        Stroke::new(1.0, TEXT_2),
                                        egui::StrokeKind::Inside,
                                    );
                                    painter.text(
                                        tb_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        format!("Carimbo ({})", self.project.sheet.title_block.template.label()),
                                        regular(9.0),
                                        TEXT_2,
                                    );
                                }
                                // Paint & drag paper-space viewports
                                let mut moved_vp: Option<(u64, f64, f64)> = None;
                                let pointer = resp.interact_pointer_pos();
                                let delta = resp.drag_delta();
                                for vp in &self.project.sheet.viewports {
                                    let vr = egui::Rect::from_min_size(
                                        frame_rect.min + egui::vec2(vp.x_mm as f32 * px_per_mm, vp.y_mm as f32 * px_per_mm),
                                        egui::vec2(vp.width_mm as f32 * px_per_mm, vp.height_mm as f32 * px_per_mm),
                                    );
                                    painter.rect(
                                        vr,
                                        2.0,
                                        egui::Color32::from_rgba_unmultiplied(40, 120, 210, 26),
                                        Stroke::new(1.1, ACCENT),
                                        egui::StrokeKind::Inside,
                                    );
                                    painter.text(
                                        vr.center(),
                                        egui::Align2::CENTER_CENTER,
                                        format!("{} [{}]", vp.title, vp.kind.label()),
                                        strong(9.5),
                                        ACCENT_TEXT,
                                    );
                                    if resp.dragged()
                                        && let Some(p) = pointer
                                        && vr.expand(4.0).contains(p)
                                    {
                                        moved_vp = Some((
                                            vp.id,
                                            vp.x_mm + (delta.x / px_per_mm) as f64,
                                            vp.y_mm + (delta.y / px_per_mm) as f64,
                                        ));
                                    }
                                }
                                if let Some((id, nx, ny)) = moved_vp {
                                    self.project.sheet.move_viewport(id, nx, ny);
                                    self.mark_edited_outside_history();
                                }
                            });
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, "Imprimir em escala...").clicked() {
                        self.open_print_dialog();
                    }
                    let multi_tab = self.project_tab_count(self.active_project_id) > 1;
                    let pdf_sheet_label = if multi_tab {
                        "Exportar PDF (todas as abas)"
                    } else {
                        "Exportar PDF (escala exata)"
                    };
                    if secondary_button(ui, pdf_sheet_label).clicked() {
                        self.export_sheet_pdf();
                    }
                    if multi_tab && secondary_button(ui, "PDF (aba atual)").clicked() {
                        self.export_active_tab_sheet_pdf();
                    }
                    if secondary_button(ui, "Exportar SVG").clicked() {
                        self.export_sheet_svg();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, "Fechar").clicked() {
                            close = true;
                        }
                    });
                });
            });
        if close || response.should_close() {
            self.active_doc_dialog = DocDialog::None;
        }
    }

    /// Updates both sheet scale and matching active plan view scale so sheet previews stay synced.
    pub(super) fn set_sheet_scale(&mut self, scale: DrawingScale) {
        self.project.sheet.scale = scale;
        let active_floor = self.project.floors.active_floor_id;
        let sync_view_id = self.project.graphics.active_view.filter(|&id| {
            self.project
                .graphics
                .view(id)
                .is_some_and(|pv| pv.floor_id.is_none() || pv.floor_id == active_floor)
        });
        if let Some(id) = sync_view_id {
            let _ = self.project.graphics.set_view_scale(id, scale);
        }
    }

    /// Returns the largest standard sheet scale (or continuous fallback) that actually fits `base_layout`.
    pub(super) fn best_scale_for_layout(
        &self,
        base_layout: &crate::domain::sheet::SheetLayout,
    ) -> (DrawingScale, f64) {
        let mut probe = base_layout.clone();
        if let Some(standard) = DrawingScale::SHEET_OPTIONS.into_iter().find(|&sc| {
            probe.scale = sc;
            crate::io::export::sheet::effective_scale_denominator(&self.project, &probe)
                <= sc.denominator() + 1e-6
        }) {
            probe.scale = standard;
            let eff = crate::io::export::sheet::effective_scale_denominator(&self.project, &probe);
            return (standard, eff);
        }
        probe.scale = DrawingScale::S1_250;
        let eff = crate::io::export::sheet::effective_scale_denominator(&self.project, &probe);
        (DrawingScale::Custom { denominator: eff }, eff)
    }
}
