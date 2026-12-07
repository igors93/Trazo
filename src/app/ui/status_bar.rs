use super::super::{FloorPlanApp, McpStatus, theme::*};
use super::icons::{self, Icon};
use super::inspector::format_point;
use super::widgets::{icon_button_sized, tip, toggle_pill};
use crate::mcp;
use eframe::egui::{self, Align, Pos2, RichText, Sense, Stroke, Ui, vec2};

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(11.0, 16.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top()),
            Pos2::new(rect.center().x, rect.bottom()),
        ],
        Stroke::new(1.0, BORDER_STRONG),
    );
}

impl FloorPlanApp {
    /// Whether AI assistants can reach Trazo, and the address to give them.
    fn mcp_pill(&mut self, ui: &mut Ui) {
        let (on, tooltip) = match &self.mcp_status {
            McpStatus::Listening(port) => (
                true,
                format!(
                    "Servidor MCP ativo em {}
{} ação(ões) da IA nesta sessão.
Clique para conectar o ChatGPT ou o Claude.",
                    mcp::local_url(*port),
                    self.mcp_actions
                ),
            ),
            McpStatus::Failed(error) => (
                false,
                format!(
                    "Servidor MCP desligado: {error}.
Clique para ver como conectar uma IA."
                ),
            ),
            McpStatus::Off => (false, "Servidor MCP desligado.".to_owned()),
        };
        if toggle_pill(ui, "IA", on, &tooltip).clicked() {
            self.show_mcp_dialog = true;
        }
    }

    pub(super) fn status_bar(&mut self, ui: &mut Ui) {
        let total_width = ui.available_width();
        let is_alert = self.message.starts_with("Não ")
            || self.message.starts_with("Erro")
            || self.message.starts_with("Informe ")
            || self.message.starts_with("Colisão:")
            || self.message.starts_with("Já existe ")
            || self.message.starts_with("Sem espaço")
            || self.message.starts_with("Girado,")
            || self.message.contains("inválid")
            || self.message.contains("fora do");
        ui.horizontal(|ui| {
            ui.set_min_height(22.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            let (rect, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
            if is_alert {
                icons::paint(ui.painter(), rect, Icon::Warning, DANGER, WARNING);
            } else {
                icons::paint(ui.painter(), rect, Icon::Info, MUTED, ACCENT);
            }
            ui.add_space(2.0);

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                if self.retained_canvas.is_gpu_ready() {
                    let st = self.retained_canvas.stats();
                    let label = if self.retained_canvas.busy() {
                        "GPU 2D…"
                    } else {
                        "GPU 2D"
                    };
                    let tip_txt = format!(
                        "Canvas 2D acelerado na GPU (wgpu + Sharp Zoom)\n{} triângulos retidos ({} vértices)\nÚltima tesselação: {:.1} ms · Retints in-place: {}",
                        st.cached_triangles,
                        st.cached_vertices,
                        st.last_build_ms,
                        st.retint_updates
                    );
                    let resp = ui.label(RichText::new(label).size(11.0).color(MUTED));
                    let _ = tip(resp, &tip_txt);
                    divider(ui);
                }
                if let Some(busy) = self.background.busy_label() {
                    ui.label(RichText::new(busy).size(12.0).color(ACCENT_TEXT));
                    divider(ui);
                }
                let total = self.project.elements().len();
                let selected = self.selection_count();
                if total_width >= 1120.0 || selected > 0 {
                    // Built from whole words: a "{} elemento" template would
                    // also catch other texts that end in that word.
                    let tr = crate::i18n::tr;
                    let count = if selected > 0 {
                        let word = if selected == 1 { "selecionado" } else { "selecionados" };
                        format!("{selected} {} {total} {}", tr("de"), tr(word))
                    } else {
                        let word = if total == 1 { "elemento" } else { "elementos" };
                        format!("{total} {}", tr(word))
                    };
                    ui.label(RichText::new(count).size(12.0).color(MUTED));
                    divider(ui);
                }

                if icon_button_sized(ui, Icon::ZoomFit, "Enquadrar tudo (F)", false, 22.0, 15.0)
                    .clicked()
                {
                    self.fit_view_requested();
                }
                if icon_button_sized(ui, Icon::ZoomIn, "Ampliar", false, 22.0, 15.0).clicked() {
                    self.zoom_by(1.25);
                }
                let zoom = format!("{:.0}%", self.zoom_percent());
                let response = ui.add(
                    egui::Label::new(RichText::new(zoom).monospace().size(12.0).color(TEXT_2))
                        .sense(Sense::click()),
                );
                if tip(response, "Clique para voltar a 100%")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.zoom_by(60.0 / self.scale);
                }
                if icon_button_sized(ui, Icon::ZoomOut, "Reduzir", false, 22.0, 15.0).clicked() {
                    self.zoom_by(0.8);
                }
                divider(ui);

                self.mcp_pill(ui);
                divider(ui);

                if toggle_pill(ui, "Encaixe", self.snap_enabled, "Encaixe magnético (F3)").clicked()
                {
                    self.toggle_snap();
                }
                if toggle_pill(ui, "Orto", self.ortho_enabled, "Modo orto (F8)").clicked() {
                    self.toggle_ortho();
                }
                if toggle_pill(
                    ui,
                    "TL",
                    self.thin_lines,
                    "Linhas finas na tela: todas as linhas com 1 px; as pranchas mantêm as penas",
                )
                .clicked()
                {
                    self.toggle_thin_lines();
                }
                if toggle_pill(
                    ui,
                    "Guias",
                    self.angle_guides_enabled,
                    "Guias angulares 5°/15°/30°/45°/90°, paralelas e perpendiculares, com régua (F9)",
                )
                .clicked()
                {
                    self.toggle_angle_guides();
                }
                if toggle_pill(ui, "Grade", self.show_grid, "Mostrar a grade (F7)").clicked() {
                    self.toggle_grid();
                }
                if toggle_pill(
                    ui,
                    "Cotas",
                    self.show_dimensions,
                    "Cotas em cm em volta da construção",
                )
                .clicked()
                {
                    self.show_dimensions = !self.show_dimensions;
                }
                divider(ui);

                let coordinates = self
                    .cursor_world
                    .map(|point| format!("{} m", format_point(point)))
                    .unwrap_or_else(|| "X —  Y —".to_owned());
                let galley = ui.painter().layout_no_wrap(coordinates, mono(12.0), TEXT_2);
                let width = galley.size().x.max(146.0);
                let (rect, response) =
                    ui.allocate_exact_size(vec2(width + 8.0, 20.0), Sense::hover());
                ui.painter().galley(
                    Pos2::new(
                        rect.right() - galley.size().x - 4.0,
                        rect.center().y - galley.size().y / 2.0,
                    ),
                    galley,
                    TEXT_2,
                );
                tip(response, "Coordenadas do cursor (Y para cima, em metros)");
                divider(ui);

                // The message takes whatever room is left, cleanly truncated with full hover tooltip.
                let room = ui.available_width().max(40.0);
                let msg_color = if is_alert { DANGER } else { TEXT_2 };
                ui.allocate_ui_with_layout(
                    vec2(room, 20.0),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        // Messages are written in the source language and
                        // shown in the interface's (templates fill values in).
                        let message = crate::i18n::tr_text(&self.message);
                        ui.add(
                            egui::Label::new(RichText::new(message.as_ref()).color(msg_color))
                                .truncate(),
                        )
                        .on_hover_text(message.as_ref());
                    },
                );
            });
        });
    }
}
