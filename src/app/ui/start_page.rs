//! Start Page (*Página Inicial*, T-06): entry screen with New / Open / Templates
//! actions, recent-project cards with embedded PNG thumbnails from `.trazo`
//! containers, user `.trazot` templates and autosave recovery actions
//! (*Recuperar / Descartar / Adiar*).

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, ColorImage, CornerRadius, Margin, RichText, Sense, Stroke, StrokeKind, TextureOptions,
    Ui, vec2,
};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::{self, Icon};
use super::widgets::{danger_button, icon_button_sized, primary_button, secondary_button};
use crate::io::templates::RecentEntry;

enum StartAction {
    NewBlank,
    OpenDialog,
    OpenTemplates,
    OpenPath(PathBuf),
    TogglePinRecent(PathBuf),
    RemoveRecent(PathBuf),
    RecoverDraft,
    DiscardDraft,
    DeferDraft,
    Dismiss,
}

impl FloorPlanApp {
    /// Loads and caches the preview of `path` as an `egui` texture: embedded
    /// in a `.trazo`, or kept in the data folder for a plain `.json`.
    fn thumbnail_texture(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureId> {
        if let Some(cached) = self.thumbnail_cache.get(path) {
            return cached.as_ref().map(|t| t.id());
        }
        let handle = crate::io::previews::load(path).and_then(|png_bytes| {
            let decoded = image::load_from_memory(&png_bytes).ok()?.to_rgba8();
            let (w, h) = decoded.dimensions();
            let color_image =
                ColorImage::from_rgba_unmultiplied([w as usize, h as usize], decoded.as_raw());
            Some(ctx.load_texture(
                format!("trazo_thumb_{}", path.display()),
                color_image,
                TextureOptions::LINEAR,
            ))
        });
        let id = handle.as_ref().map(|t| t.id());
        self.thumbnail_cache.insert(path.to_path_buf(), handle);
        id
    }

    /// A grid cell must explicitly lay out its contents vertically: inheriting
    /// the grid's horizontal layout places metadata beside the thumbnail and
    /// makes the cell wider than its assigned column.
    fn recent_project_card(
        &mut self,
        ui: &mut Ui,
        entry: &RecentEntry,
        outer_width: f32,
    ) -> Option<StartAction> {
        let mut action = None;
        let inner_width = (outer_width - 22.0).max(0.0);
        let thumbnail = self.thumbnail_texture(ui.ctx(), &entry.path);
        let card_id = ui.make_persistent_id(("recent_card", &entry.path));
        let hovered = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(card_id))
            .unwrap_or(false);
        let filename = entry.path.file_name().map_or_else(
            || entry.title.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
        let full_path = entry.path.display().to_string();
        let frame = egui::Frame::new()
            .fill(if hovered { CONTROL } else { PANEL })
            .stroke(Stroke::new(1.0, if hovered { ACCENT_RING } else { BORDER }))
            .corner_radius(10)
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_width);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let thumb_size = vec2(inner_width, (inner_width * 0.625).round());
                    let preview = if let Some(texture) = thumbnail {
                        ui.add(
                            egui::Image::new(egui::load::SizedTexture::new(texture, thumb_size))
                                .corner_radius(CornerRadius::same(6))
                                .sense(Sense::click()),
                        )
                    } else {
                        let (rect, response) = ui.allocate_exact_size(thumb_size, Sense::click());
                        ui.painter().rect(
                            rect,
                            6,
                            PANEL_ALT,
                            Stroke::new(1.0, BORDER),
                            StrokeKind::Inside,
                        );
                        icons::paint(
                            ui.painter(),
                            egui::Rect::from_center_size(
                                rect.center() - vec2(0.0, 10.0),
                                vec2(26.0, 26.0),
                            ),
                            Icon::Plan,
                            MUTED,
                            ACCENT,
                        );
                        ui.painter().text(
                            rect.center() + vec2(0.0, 14.0),
                            egui::Align2::CENTER_CENTER,
                            "Prévia indisponível",
                            regular(11.5),
                            MUTED,
                        );
                        response
                    };
                    if preview
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("Abrir {full_path}"))
                        .clicked()
                    {
                        action = Some(StartAction::OpenPath(entry.path.clone()));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        // Two 24 px buttons on the right; the name takes the
                        // rest, left-aligned like the lines under it (a sized
                        // label is centred).
                        let title_width = (inner_width - 2.0 * (24.0 + 4.0)).max(0.0);
                        let title = ui
                            .allocate_ui_with_layout(
                                vec2(title_width, 24.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_min_width(title_width);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&filename).font(strong(13.0)).color(TEXT),
                                        )
                                        .truncate()
                                        .sense(Sense::click()),
                                    )
                                },
                            )
                            .inner;
                        if title
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(&full_path)
                            .clicked()
                        {
                            action = Some(StartAction::OpenPath(entry.path.clone()));
                        }
                        let pin_tip = if entry.pinned {
                            format!("Desafixar {filename} do topo")
                        } else {
                            format!("Fixar {filename} no topo dos recentes")
                        };
                        // A drawn star, the size of the close button beside it:
                        // the ☆ glyph came from a fallback font and was tiny.
                        let pin_icon = if entry.pinned {
                            Icon::StarFilled
                        } else {
                            Icon::Star
                        };
                        let pin_btn = icon_button_sized(ui, pin_icon, &pin_tip, false, 24.0, 18.0);
                        pin_btn.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &pin_tip)
                        });
                        if pin_btn.clicked() {
                            action = Some(StartAction::TogglePinRecent(entry.path.clone()));
                        }
                        let remove_label = format!("Remover {filename} dos recentes");
                        let remove =
                            icon_button_sized(ui, Icon::Close, &remove_label, false, 24.0, 16.0);
                        remove.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                ui.is_enabled(),
                                &remove_label,
                            )
                        });
                        if remove.clicked() {
                            action = Some(StartAction::RemoveRecent(entry.path.clone()));
                        }
                    });
                    ui.add(
                        egui::Label::new(RichText::new(&entry.title).size(11.5).color(TEXT_2))
                            .truncate(),
                    )
                    .on_hover_text(&entry.title);
                    let folder = entry
                        .path
                        .parent()
                        .map_or_else(String::new, |p| p.display().to_string());
                    ui.add(
                        egui::Label::new(RichText::new(&folder).size(11.0).color(MUTED)).truncate(),
                    )
                    .on_hover_text(&full_path);
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{} parede(s) · {} cômodo(s)",
                                entry.wall_count, entry.room_count
                            ))
                            .size(11.0)
                            .color(MUTED),
                        )
                        .truncate(),
                    );
                });
            });
        ui.ctx()
            .data_mut(|d| d.insert_temp(card_id, frame.response.hovered()));
        action
    }

    fn start_page_content(&mut self, ui: &mut Ui, content_w: f32) -> Option<StartAction> {
        let mut action = None;
        egui::Frame::new()
            .inner_margin(Margin {
                left: 0,
                right: 0,
                top: 28,
                bottom: 32,
            })
            .show(ui, |ui| {
                ui.set_width(content_w);

                // Header
                ui.horizontal(|ui| {
                    ui.label(RichText::new(crate::i18n::tr("Trazo")).font(strong(26.0)).color(TEXT));
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if secondary_button(ui, "Ir para a planta").clicked() {
                                action = Some(StartAction::Dismiss);
                            }
                        },
                    );
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(crate::i18n::tr("Planeje sua casa com mais segurança: o Trazo confere os riscos e mostra quando pedir ajuda"))
                            .size(13.0)
                            .color(MUTED),
                    )
                    .wrap(),
                );

                ui.add_space(18.0);

                // Autosave recovery banner (Recuperar / Descartar / Adiar)
                if let Some(draft) = &self.pending_recovery {
                    let name = if draft.name.trim().is_empty() {
                        "Planta sem título"
                    } else {
                        draft.name.trim()
                    };
                    let summary = format!(
                        "\"{name}\" · {} parede(s), {} cômodo(s)",
                        draft.walls.len(),
                        draft.rooms.len()
                    );
                    egui::Frame::new()
                        .fill(WARNING_SOFT)
                        .stroke(Stroke::new(1.0, WARNING))
                        .corner_radius(10)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
                                ui.vertical(|ui| {
                                    ui.set_max_width((content_w - 310.0).max(220.0));
                                    ui.label(
                                        RichText::new(
                                            "Rascunho automático encontrado da última sessão",
                                        )
                                        .font(strong(13.5))
                                        .color(TEXT),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&summary)
                                                .size(12.0)
                                                .color(TEXT_2),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&summary);
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        if secondary_button(ui, "Adiar").clicked() {
                                            action = Some(StartAction::DeferDraft);
                                        }
                                        if danger_button(ui, "Descartar").clicked() {
                                            action = Some(StartAction::DiscardDraft);
                                        }
                                        if primary_button(ui, "Recuperar").clicked() {
                                            action = Some(StartAction::RecoverDraft);
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(16.0);
                }

                // Primary action bar
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
                    if primary_button(ui, "Nova planta").clicked() {
                        action = Some(StartAction::NewBlank);
                    }
                    if secondary_button(ui, "Abrir projeto...").clicked() {
                        action = Some(StartAction::OpenDialog);
                    }
                    if secondary_button(ui, "Modelos e exemplos...").clicked() {
                        action = Some(StartAction::OpenTemplates);
                    }
                });

                // User `.trazot` templates strip
                let shown_templates: Vec<PathBuf> =
                    self.user_templates.shown().to_vec();
                if !shown_templates.is_empty() {
                    ui.add_space(20.0);
                    ui.label(
                        RichText::new(crate::i18n::tr("MEUS MODELOS (.TRAZOT)"))
                            .font(strong(11.0))
                            .color(MUTED),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                        for tpl_path in shown_templates {
                            let label = tpl_path
                                .file_stem()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "Modelo".to_owned());
                            if secondary_button(ui, &label)
                                .on_hover_text(format!(
                                    "Criar novo projeto a partir de {}",
                                    tpl_path.display()
                                ))
                                .clicked()
                            {
                                action = Some(StartAction::OpenPath(tpl_path));
                            }
                        }
                    });
                }

                // Recent files grid with PNG thumbnails (responsive 1 / 2 / 3 columns)
                ui.add_space(22.0);
                ui.label(
                    RichText::new(crate::i18n::tr("PROJETOS RECENTES"))
                        .font(strong(11.0))
                        .color(MUTED),
                );
                ui.add_space(10.0);

                let recents = self.recent_files.entries.clone();
                if recents.is_empty() {
                    egui::Frame::new()
                        .fill(PANEL)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(10)
                        .inner_margin(Margin::same(18))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(
                                    "Nenhum projeto recente ainda. Crie uma nova planta ou abra um projeto pronto em \"Modelos e exemplos...\".",
                                )
                                .size(12.5)
                                .color(MUTED),
                            );
                        });
                } else {
                    let gap = 14.0;
                    let cols = (((content_w + gap) / (240.0 + gap)).floor() as usize).clamp(1, 3);
                    let card_width = (content_w - (cols - 1) as f32 * gap) / cols as f32;
                    egui::Grid::new("start_page_recent_grid")
                        .num_columns(cols)
                        .spacing([gap, gap])
                        .show(ui, |ui| {
                            for (index, entry) in recents.iter().enumerate() {
                                if let Some(card_action) = self.recent_project_card(ui, entry, card_width) {
                                    action = Some(card_action);
                                }
                                if (index + 1) % cols == 0 || index + 1 == recents.len() {
                                    ui.end_row();
                                }
                            }
                        });
                }
            });
        action
    }

    pub(super) fn start_page_view(&mut self, ui: &mut Ui) {
        let mut action: Option<StartAction> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail = ui.available_width();
                let content_w = (avail - 32.0).clamp(0.0, 960.0);
                let side_margin = (avail - content_w) * 0.5;
                // Egui margins use i8, which capped centering at 127 points on
                // wide windows. Allocate the horizontal offset as f32 space.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(side_margin);
                    ui.allocate_ui_with_layout(
                        vec2(content_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            action = self.start_page_content(ui, content_w);
                        },
                    );
                });
            });

        if let Some(act) = action {
            match act {
                StartAction::NewBlank => {
                    self.show_start_page = false;
                    self.new_project();
                }
                StartAction::OpenDialog => {
                    self.request_open();
                }
                StartAction::OpenTemplates => {
                    self.active_doc_dialog = DocDialog::Templates;
                }
                StartAction::OpenPath(path) => {
                    let _ = self.open_in_tab(&path);
                }
                StartAction::TogglePinRecent(path) => {
                    self.recent_files.toggle_pin(&path);
                    if !cfg!(test) {
                        let _ = self.recent_files.save();
                    }
                }
                StartAction::RemoveRecent(path) => {
                    self.recent_files.remove(&path);
                    self.thumbnail_cache.remove(&path);
                    if !cfg!(test) {
                        let _ = self.recent_files.save();
                        crate::io::previews::remove(&path);
                    }
                }
                StartAction::RecoverDraft => self.recover_pending_draft(),
                StartAction::DiscardDraft => self.discard_pending_draft(),
                StartAction::DeferDraft => self.defer_pending_draft(),
                StartAction::Dismiss => {
                    self.show_start_page = false;
                }
            }
        }
    }
}
