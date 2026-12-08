//! The tab strip above the plan, and a second tab's plan shown beside the
//! active one with its own tab strip, draggable divider and navigation bar.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CursorIcon, Galley, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, vec2,
};

use super::super::canvas::{self, PaintOptions, ViewTransform, overlay};
use super::super::tabs::{TabInfo, TabPane};
use super::super::{FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{
    icon_button_sized, menu_check, menu_item, menu_separator, submenu, tip, truncated_galley,
};

/// Height of the tab strip.
const STRIP: f32 = 31.0;

/// Horizontal run of a tab's slanted sides. Neighbouring tabs overlap by
/// this much, like file folders.
const SLANT: f32 = 8.0;

/// What sits at the right end of a tab.
enum TabMark {
    None,
    Close { hot: bool },
    Unsaved,
}

/// Everything needed to paint one tab, so the shown and the dragged tab
/// can be painted after the others, on top of the neighbours they overlap.
struct TabFace {
    rect: Rect,
    fill: Color32,
    stroke: Stroke,
    accent_top: bool,
    raised: bool,
    label: Arc<Galley>,
    ink: Color32,
    close: Rect,
    mark: TabMark,
}

impl TabFace {
    fn paint(self, painter: &egui::Painter) {
        let r = self.rect;
        let top = r.top() + 0.5;
        let outline = vec![
            r.left_bottom(),
            Pos2::new(r.left() + SLANT, top),
            Pos2::new(r.right() - SLANT, top),
            r.right_bottom(),
        ];
        painter.add(Shape::convex_polygon(
            outline.clone(),
            self.fill,
            Stroke::NONE,
        ));
        // Sides and top only: the strip's bottom edge closes the tab, and
        // stays open under the shown one.
        painter.add(Shape::line(outline, self.stroke));
        if self.accent_top {
            painter.line_segment(
                [
                    Pos2::new(r.left() + SLANT + 1.0, r.top() + 1.5),
                    Pos2::new(r.right() - SLANT - 1.0, r.top() + 1.5),
                ],
                Stroke::new(2.0, ACCENT),
            );
        }

        let y = r.center().y;
        painter.galley(
            Pos2::new(r.left() + SLANT + 7.0, y - self.label.size().y / 2.0),
            self.label,
            self.ink,
        );

        let c = self.close.center();
        match self.mark {
            TabMark::Close { hot } => {
                if hot {
                    painter.circle_filled(c, 8.0, ACCENT_SOFT);
                }
                let arm = 3.5;
                let stroke = Stroke::new(1.3, if hot { TEXT } else { MUTED });
                painter.line_segment([c + vec2(-arm, -arm), c + vec2(arm, arm)], stroke);
                painter.line_segment([c + vec2(-arm, arm), c + vec2(arm, -arm)], stroke);
            }
            TabMark::Unsaved => {
                painter.circle_filled(c, 3.5, WARNING);
            }
            TabMark::None => {}
        }
    }
}

/// What a click in a tab strip asks for, applied after drawing it.
enum TabAction {
    Switch(usize),
    Rename(usize),
    Close(usize),
    Reorder(usize, usize),
    New(TabPane),
    NewLinked(usize, crate::domain::discipline::Discipline, TabPane),
    SetDiscipline(usize, crate::domain::discipline::Discipline),
    Duplicate(usize, TabPane),
    MoveToPane(usize, TabPane),
    SideBySide(Option<usize>),
}

impl FloorPlanApp {
    /// The plan area: one tab strip + canvas, Linked 2D + 3D side-by-side
    /// (`TD`, T-35), or two resizable side-by-side plan panes.
    pub(super) fn plan_area(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();

        if self.view3d.linked_split {
            let vertical =
                self.view3d.split_orientation == crate::app::view3d::Split3DOrientation::Vertical;
            let (plan_strip, plan_body, view3d_strip, view3d_body, split_pos) = if vertical {
                let height = full.height().max(1.0);
                let min_pane = (height * 0.22).min(180.0);
                let min_y = full.top() + min_pane;
                let max_y = (full.bottom() - min_pane).max(min_y);
                let middle = (full.top() + height * self.split_ratio())
                    .clamp(min_y, max_y)
                    .round();
                let top_strip =
                    Rect::from_min_max(full.min, Pos2::new(full.right(), full.top() + STRIP));
                let top_body = Rect::from_min_max(
                    Pos2::new(full.left(), top_strip.bottom()),
                    Pos2::new(full.right(), middle - 1.0),
                );
                let bot_strip = Rect::from_min_max(
                    Pos2::new(full.left(), middle + 1.0),
                    Pos2::new(full.right(), middle + 1.0 + STRIP),
                );
                let bot_body =
                    Rect::from_min_max(Pos2::new(full.left(), bot_strip.bottom()), full.max);
                (top_strip, top_body, bot_strip, bot_body, middle)
            } else {
                let width = full.width().max(1.0);
                let min_pane = (width * 0.22).min(220.0);
                let min_x = full.left() + min_pane;
                let max_x = (full.right() - min_pane).max(min_x);
                let middle = (full.left() + width * self.split_ratio())
                    .clamp(min_x, max_x)
                    .round();
                let left_strip =
                    Rect::from_min_max(full.min, Pos2::new(middle - 1.0, full.top() + STRIP));
                let left_body = Rect::from_min_max(
                    Pos2::new(full.left(), left_strip.bottom()),
                    Pos2::new(middle - 1.0, full.bottom()),
                );
                let right_strip = Rect::from_min_max(
                    Pos2::new(middle + 1.0, full.top()),
                    Pos2::new(full.right(), full.top() + STRIP),
                );
                let right_body =
                    Rect::from_min_max(Pos2::new(middle + 1.0, right_strip.bottom()), full.max);
                (left_strip, left_body, right_strip, right_body, middle)
            };

            self.view3d.last_plan_rect = Some(plan_body);

            let action = ui
                .scope_builder(egui::UiBuilder::new().max_rect(plan_strip), |ui| {
                    self.render_tab_strip(ui, None, false)
                })
                .inner;
            self.apply_tab_action(action);

            ui.scope_builder(egui::UiBuilder::new().max_rect(plan_body), |ui| {
                self.canvas(ui)
            });

            // Header strip for the live linked 3D docked viewport.
            ui.painter().rect_filled(view3d_strip, 0.0, BAND);
            ui.painter().line_segment(
                [view3d_strip.left_bottom(), view3d_strip.right_bottom()],
                Stroke::new(1.0, BORDER),
            );
            let mut close_linked = false;
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(view3d_strip.shrink2(vec2(8.0, 3.0))),
                |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.label(
                            egui::RichText::new(crate::i18n::tr("Vista 3D Vinculada (ao vivo)"))
                                .font(strong(12.0))
                                .color(ACCENT_TEXT),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("×")
                                .on_hover_text(crate::i18n::tr("Fechar vista 3D vinculada (TD)"))
                                .clicked()
                            {
                                close_linked = true;
                            }
                            if ui
                                .small_button("Destacar janela")
                                .on_hover_text(crate::i18n::tr(
                                    "Mover Vista 3D para janela flutuante",
                                ))
                                .clicked()
                            {
                                self.view3d.linked_split = false;
                                self.view3d.open = true;
                            }
                            let orient_label = if vertical { "⬌ Lado a lado" } else { "⬍ Empilhado" };
                            if ui
                                .small_button(orient_label)
                                .on_hover_text(crate::i18n::tr(
                                    "Alternar divisão horizontal / vertical da vista 2D + 3D",
                                ))
                                .clicked()
                            {
                                self.view3d.split_orientation = if vertical {
                                    crate::app::view3d::Split3DOrientation::Horizontal
                                } else {
                                    crate::app::view3d::Split3DOrientation::Vertical
                                };
                            }
                            if ui
                                .selectable_label(self.view3d.follow_selection, "Seguir seleção")
                                .on_hover_text(crate::i18n::tr(
                                    "Centralizar câmera 3D automaticamente ao selecionar um elemento na planta 2D",
                                ))
                                .clicked()
                            {
                                self.view3d.follow_selection = !self.view3d.follow_selection;
                            }
                            if let Some(el) = self.selection
                                && ui
                                    .small_button("Focar")
                                    .on_hover_text(crate::i18n::tr(
                                        "Enquadrar o elemento selecionado na Vista 3D",
                                    ))
                                    .clicked()
                                && let Some(bounds) = self.view3d.scene.element_bounds(el)
                            {
                                self.view3d.focus_on_bounds(bounds);
                            }
                        });
                    });
                },
            );
            if close_linked {
                self.view3d.linked_split = false;
                self.view3d.open = false;
            } else {
                ui.painter().rect_filled(view3d_body, 0.0, PANEL);
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(view3d_body.shrink(4.0)),
                    |ui| {
                        self.show_view3d_contents(ui);
                    },
                );
            }

            if vertical {
                self.paint_horizontal_split_divider(ui, full, split_pos);
            } else {
                self.paint_split_divider(ui, full, split_pos);
            }
            return;
        }

        let side = self
            .split_tab
            .filter(|index| *index != self.active_tab() && self.tab_view(*index).is_some());

        match side {
            None => {
                let strip = Rect::from_min_size(full.min, vec2(full.width(), STRIP));
                let body = Rect::from_min_max(Pos2::new(full.left(), strip.bottom()), full.max);
                self.view3d.last_plan_rect = Some(body);
                let action = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(strip), |ui| {
                        self.render_tab_strip(ui, None, true)
                    })
                    .inner;
                self.apply_tab_action(action);
                ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| self.canvas(ui));
            }
            Some(side_index) => {
                let width = full.width().max(1.0);
                let min_pane = (width * 0.20).min(180.0);
                let min_x = full.left() + min_pane;
                let max_x = (full.right() - min_pane).max(min_x);
                let middle = (full.left() + width * self.split_ratio())
                    .clamp(min_x, max_x)
                    .round();

                let left_strip =
                    Rect::from_min_max(full.min, Pos2::new(middle - 1.0, full.top() + STRIP));
                let right_strip = Rect::from_min_max(
                    Pos2::new(middle + 1.0, full.top()),
                    Pos2::new(full.right(), full.top() + STRIP),
                );
                let left_body = Rect::from_min_max(
                    Pos2::new(full.left(), left_strip.bottom()),
                    Pos2::new(middle - 1.0, full.bottom()),
                );
                let right_body =
                    Rect::from_min_max(Pos2::new(middle + 1.0, right_strip.bottom()), full.max);

                // Render both tab strips before applying any click action.
                let left_action = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(left_strip), |ui| {
                        self.render_tab_strip(ui, Some(TabPane::Left), false)
                    })
                    .inner;
                let right_action = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(right_strip), |ui| {
                        self.render_tab_strip(ui, Some(TabPane::Right), true)
                    })
                    .inner;

                // Render the active editable canvas on its own side and the
                // matching companion canvas on the opposite side.
                let active_pane = self.active_pane();
                let mut switch_to_side = false;
                if active_pane == TabPane::Left {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(left_body), |ui| {
                        self.canvas(ui)
                    });
                    if self.side_plan(ui, right_body, side_index) {
                        switch_to_side = true;
                    }
                } else {
                    if self.side_plan(ui, left_body, side_index) {
                        switch_to_side = true;
                    }
                    ui.scope_builder(egui::UiBuilder::new().max_rect(right_body), |ui| {
                        self.canvas(ui)
                    });
                }

                // Draggable vertical divider spanning tab strips and canvases.
                self.paint_split_divider(ui, full, middle);

                if let Some(action) = left_action.or(right_action) {
                    self.apply_tab_action(Some(action));
                } else if switch_to_side {
                    self.switch_tab(side_index);
                }
            }
        }
    }

    fn paint_split_divider(&mut self, ui: &mut Ui, full: Rect, middle: f32) {
        let hit = Rect::from_center_size(
            Pos2::new(middle, full.center().y),
            vec2(10.0, full.height()),
        );
        let response = ui
            .interact(
                hit,
                ui.scope_id().with("split_divider"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeHorizontal);

        if response.dragged()
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
            && full.width() > 1.0
        {
            self.set_split_ratio((pointer.x - full.left()) / full.width());
        }
        if response.double_clicked() {
            self.set_split_ratio(0.5);
        }

        let active = response.hovered() || response.dragged();
        let line_color = if active { ACCENT } else { BORDER_STRONG };
        let line_width = if active { 2.5 } else { 1.5 };
        let painter = ui.painter();
        painter.line_segment(
            [
                Pos2::new(middle, full.top()),
                Pos2::new(middle, full.bottom()),
            ],
            Stroke::new(line_width, line_color),
        );

        // Tactile center grip pill along the canvas portion of the divider.
        let canvas_mid_y = (full.top() + STRIP + full.bottom()) * 0.5;
        let grip = Rect::from_center_size(Pos2::new(middle, canvas_mid_y), vec2(8.0, 28.0));
        painter.rect(
            grip,
            4.0,
            if active { ACCENT_SOFT } else { PANEL },
            Stroke::new(1.0, if active { ACCENT } else { BORDER_STRONG }),
            StrokeKind::Inside,
        );
        let dot_color = if active { ACCENT_TEXT } else { MUTED };
        for dy in [-6.0_f32, 0.0, 6.0] {
            painter.circle_filled(Pos2::new(middle, canvas_mid_y + dy), 1.15, dot_color);
        }

        let _ = tip(
            response,
            "Arraste para redimensionar os lados · duplo clique volta para 50/50",
        );
    }

    fn paint_horizontal_split_divider(&mut self, ui: &mut Ui, full: Rect, middle_y: f32) {
        let hit = Rect::from_center_size(
            Pos2::new(full.center().x, middle_y),
            vec2(full.width(), 10.0),
        );
        let response = ui
            .interact(
                hit,
                ui.scope_id().with("split_divider_h"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeVertical);

        if response.dragged()
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
            && full.height() > 1.0
        {
            self.set_split_ratio((pointer.y - full.top()) / full.height());
        }
        if response.double_clicked() {
            self.set_split_ratio(0.5);
        }

        let active = response.hovered() || response.dragged();
        let line_color = if active { ACCENT } else { BORDER_STRONG };
        let line_width = if active { 2.5 } else { 1.5 };
        let painter = ui.painter();
        painter.line_segment(
            [
                Pos2::new(full.left(), middle_y),
                Pos2::new(full.right(), middle_y),
            ],
            Stroke::new(line_width, line_color),
        );
        let grip = Rect::from_center_size(Pos2::new(full.center().x, middle_y), vec2(28.0, 8.0));
        painter.rect(
            grip,
            4.0,
            if active { ACCENT_SOFT } else { PANEL },
            Stroke::new(1.0, if active { ACCENT } else { BORDER_STRONG }),
            StrokeKind::Inside,
        );
        let dot_color = if active { ACCENT_TEXT } else { MUTED };
        for dx in [-6.0_f32, 0.0, 6.0] {
            painter.circle_filled(Pos2::new(full.center().x + dx, middle_y), 1.15, dot_color);
        }
        let _ = tip(
            response,
            "Arraste para redimensionar topo/base · duplo clique volta para 50/50",
        );
    }

    fn render_tab_strip(
        &self,
        ui: &mut Ui,
        pane_filter: Option<TabPane>,
        show_split_button: bool,
    ) -> Option<TabAction> {
        let strip = ui.max_rect();
        let painter = ui.painter();
        painter.rect_filled(strip, 0.0, BAND);
        let infos = self.tab_infos();
        let split = self.split_tab.is_some();
        let target_pane = pane_filter.unwrap_or(TabPane::Left);

        let visible_tabs: Vec<(usize, &TabInfo)> = infos
            .iter()
            .enumerate()
            .filter(|(_, info)| pane_filter.is_none_or(|pane| info.pane == pane))
            .collect();

        // Reserve room on the right for the compact action icons so tabs never
        // overlap them even when a pane is narrowed.
        let right_actions_w = if show_split_button { 62.0 } else { 34.0 };
        let tabs_rect = Rect::from_min_max(
            strip.min,
            Pos2::new(
                (strip.right() - right_actions_w).max(strip.left()),
                strip.bottom(),
            ),
        );
        let actions_rect =
            Rect::from_min_max(Pos2::new(tabs_rect.right(), strip.top() + 5.0), strip.max);

        let mut action = None;
        let mut shown_span: Option<(f32, f32)> = None;

        let pane_focused = pane_filter.is_none_or(|pane| pane == self.active_pane());
        let drag_key = ui.make_persistent_id(("tab_strip_drag_tab_id", pane_filter));
        if !ui.input(|input| input.pointer.primary_down()) {
            ui.ctx().data_mut(|data| data.remove_temp::<u64>(drag_key));
        }
        let mut active_drag_id: Option<u64> = ui.ctx().data(|data| data.get_temp(drag_key));
        let mut tab_rects: Vec<(usize, u64, Rect)> = Vec::with_capacity(visible_tabs.len());

        // Left side of the strip: tabs + '+' button (horizontally scrollable if narrow).
        ui.scope_builder(egui::UiBuilder::new().max_rect(tabs_rect), |ui| {
            egui::ScrollArea::horizontal()
                .id_salt(("tab_strip_scroll", pane_filter))
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Never,
                    ..Default::default()
                })
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // Negative spacing: each tab's left slant overlaps the
                        // previous tab's right slant.
                        ui.spacing_mut().item_spacing = vec2(-SLANT, 0.0);
                        ui.add_space(6.0);
                        let max_title_w = if split { 140.0 } else { 180.0 };
                        let mut on_top: Vec<TabFace> = Vec::new();

                        for &(index, info) in &visible_tabs {
                            let is_shown = if split { info.shown } else { info.active };
                            let ink = if info.active {
                                TEXT
                            } else if is_shown {
                                TEXT_2
                            } else {
                                MUTED
                            };
                            let label = truncated_galley(
                                ui.painter(),
                                &info.title,
                                regular(12.5),
                                ink,
                                max_title_w,
                            );
                            let text_width = label.size().x.min(max_title_w);
                            let (slot, response) = ui
                                .push_id(("tab_item", info.tab_id), |ui| {
                                    ui.allocate_exact_size(
                                        vec2(text_width + 2.0 * SLANT + 34.0, STRIP),
                                        Sense::click_and_drag(),
                                    )
                                })
                                .inner;
                            let tab = Rect::from_min_max(
                                Pos2::new(slot.left(), slot.top() + 5.0),
                                slot.max,
                            );
                            let close = Rect::from_center_size(
                                Pos2::new(tab.right() - SLANT - 11.0, tab.center().y),
                                vec2(18.0, 18.0),
                            );
                            let pointer_on_tab = response
                                .hover_pos()
                                .or_else(|| response.interact_pointer_pos());
                            let over_close =
                                pointer_on_tab.is_some_and(|position| close.contains(position));

                            if response.drag_started() && !over_close {
                                active_drag_id = Some(info.tab_id);
                                ui.ctx()
                                    .data_mut(|data| data.insert_temp(drag_key, info.tab_id));
                            }
                            if response.drag_stopped() && active_drag_id == Some(info.tab_id) {
                                active_drag_id = None;
                                ui.ctx().data_mut(|data| data.remove_temp::<u64>(drag_key));
                            }
                            let is_dragged =
                                active_drag_id == Some(info.tab_id) && response.dragged();

                            let hovered = response.hovered();

                            let outline = Stroke::new(1.0, BORDER_STRONG);
                            let (fill, stroke) = if is_dragged {
                                (
                                    if is_shown { CANVAS } else { ACCENT_SOFTER },
                                    Stroke::new(1.4, ACCENT),
                                )
                            } else if is_shown {
                                (CANVAS, outline)
                            } else if hovered {
                                (ACCENT_SOFTER, outline)
                            } else {
                                (PANEL_ALT, outline)
                            };
                            let mark = if hovered || (is_shown && !info.dirty) {
                                TabMark::Close { hot: over_close }
                            } else if info.dirty {
                                TabMark::Unsaved
                            } else {
                                TabMark::None
                            };
                            let face = TabFace {
                                rect: tab,
                                fill,
                                stroke,
                                // Accent top bar: the dragged tab, and the active
                                // tab of the focused pane.
                                accent_top: is_dragged
                                    || (is_shown && info.active && pane_focused),
                                raised: is_dragged,
                                label,
                                ink,
                                close,
                                mark,
                            };
                            if is_shown {
                                shown_span = Some((
                                    tab.left().max(tabs_rect.left()),
                                    tab.right().min(tabs_rect.right()),
                                ));
                            }
                            if is_shown || is_dragged {
                                on_top.push(face);
                            } else {
                                face.paint(ui.painter());
                            }

                            tab_rects.push((index, info.tab_id, tab));

                            let cursor = if is_dragged {
                                CursorIcon::Grabbing
                            } else {
                                CursorIcon::PointingHand
                            };
                            let response = tip(
                                response.on_hover_cursor(cursor),
                                &format!(
                                    "{}{}{} · arraste para reordenar · clique direito para opções · Ctrl+W fecha",
                                    info.title,
                                    if info.linked {
                                        " [visão sincronizada]"
                                    } else {
                                        ""
                                    },
                                    if info.dirty {
                                        " (alterações não salvas)"
                                    } else {
                                        ""
                                    }
                                ),
                            );
                            if response.clicked() {
                                action = Some(if over_close {
                                    TabAction::Close(index)
                                } else {
                                    TabAction::Switch(index)
                                });
                            }
                            if response.middle_clicked() {
                                action = Some(TabAction::Close(index));
                            }
                            response.context_menu(|ui| {
                                use crate::domain::discipline::Discipline;
                                if menu_item(ui, None, "Renomear guia", "").clicked() {
                                    action = Some(TabAction::Rename(index));
                                    ui.close();
                                }
                                menu_separator(ui);
                                submenu(
                                    ui,
                                    Icon::DuplicateTab,
                                    "Nova visão vinculada (mesmo projeto)",
                                    |ui| {
                                        for discipline in Discipline::ALL {
                                            if menu_item(ui, None, discipline.label(), "").clicked()
                                            {
                                                action = Some(TabAction::NewLinked(
                                                    index,
                                                    discipline,
                                                    target_pane,
                                                ));
                                                ui.close();
                                            }
                                        }
                                    },
                                );
                                submenu(ui, Icon::Layers, "Disciplina desta aba", |ui| {
                                    for discipline in Discipline::ALL {
                                        let checked = info.discipline == discipline;
                                        if menu_check(ui, discipline.label(), "", checked).clicked()
                                        {
                                            action =
                                                Some(TabAction::SetDiscipline(index, discipline));
                                            ui.close();
                                        }
                                    }
                                });
                                menu_separator(ui);
                                if split {
                                    let move_label = match target_pane {
                                        TabPane::Left => "Mover para a direita",
                                        TabPane::Right => "Mover para a esquerda",
                                    };
                                    if menu_item(ui, Some(Icon::SplitView), move_label, "").clicked()
                                    {
                                        action = Some(TabAction::MoveToPane(
                                            index,
                                            target_pane.opposite(),
                                        ));
                                        ui.close();
                                    }
                                } else if !info.active
                                    && menu_item(
                                        ui,
                                        Some(Icon::SplitView),
                                        "Mostrar ao lado",
                                        "",
                                    )
                                    .clicked()
                                {
                                    action = Some(TabAction::SideBySide(Some(index)));
                                    ui.close();
                                }
                                if menu_item(
                                    ui,
                                    Some(Icon::DuplicateTab),
                                    "Duplicar como cópia independente",
                                    "",
                                )
                                .clicked()
                                {
                                    action = Some(TabAction::Duplicate(index, target_pane));
                                    ui.close();
                                }
                                menu_separator(ui);
                                if menu_item(ui, Some(Icon::Close), "Fechar aba", "Ctrl+W")
                                    .clicked()
                                {
                                    action = Some(TabAction::Close(index));
                                    ui.close();
                                }
                            });
                        }

                        // The dragged tab goes over the shown one.
                        on_top.sort_by_key(|face| face.raised);
                        for face in on_top {
                            face.paint(ui.painter());
                        }

                        // New tab button ('+') right after the last tab of this
                        // strip; the space undoes the negative tab spacing.
                        ui.add_space(SLANT + 4.0);
                        let (slot, response) =
                            ui.allocate_exact_size(vec2(26.0, STRIP), Sense::click());
                        let button = Rect::from_center_size(
                            slot.center() + vec2(0.0, 2.5),
                            vec2(22.0, 22.0),
                        );
                        let painter = ui.painter();
                        if response.hovered() {
                            painter.rect_filled(button, 6.0, ACCENT_SOFT);
                        }
                        let c = button.center();
                        let stroke =
                            Stroke::new(1.6, if response.hovered() { TEXT } else { TEXT_2 });
                        painter.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], stroke);
                        painter.line_segment([c + vec2(0.0, -5.0), c + vec2(0.0, 5.0)], stroke);
                        if tip(
                            response.on_hover_cursor(CursorIcon::PointingHand),
                            "Nova aba (Ctrl+T)",
                        )
                        .clicked()
                        {
                            action = Some(TabAction::New(target_pane));
                        }
                    });
                });
        });

        // Live drag-to-reorder: swap with the left/right neighbor once the
        // pointer crosses that neighbor's horizontal midpoint.
        if action.is_none()
            && let Some(dragged_id) = active_drag_id
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
            && let Some(drag_pos) = tab_rects.iter().position(|(_, tid, _)| *tid == dragged_id)
        {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            if drag_pos + 1 < tab_rects.len() && pointer.x > tab_rects[drag_pos + 1].2.center().x {
                action = Some(TabAction::Reorder(
                    tab_rects[drag_pos].0,
                    tab_rects[drag_pos + 1].0,
                ));
            } else if drag_pos > 0 && pointer.x < tab_rects[drag_pos - 1].2.center().x {
                action = Some(TabAction::Reorder(
                    tab_rects[drag_pos].0,
                    tab_rects[drag_pos - 1].0,
                ));
            }
        }

        // Right edge of the strip: sleek icon buttons for Duplicate Tab & Split View.
        let source_for_duplicate = visible_tabs
            .iter()
            .find(|(_, info)| if split { info.shown } else { info.active })
            .map(|(index, _)| *index)
            .unwrap_or_else(|| self.active_tab());

        ui.scope_builder(egui::UiBuilder::new().max_rect(actions_rect), |ui| {
            ui.push_id(("tab_strip_actions", pane_filter), |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                    ui.add_space(6.0);
                    if show_split_button {
                        let split_tip = if split {
                            "Fechar vista lado a lado (voltar para vista única)"
                        } else {
                            "Ver lado a lado: compara duas abas simultaneamente"
                        };
                        if icon_button_sized(ui, Icon::SplitView, split_tip, split, 24.0, 16.0)
                            .clicked()
                        {
                            let other = (0..infos.len()).find(|index| *index != self.active_tab());
                            action = Some(TabAction::SideBySide(if split { None } else { other }));
                        }
                    }
                    if icon_button_sized(
                        ui,
                        Icon::DuplicateTab,
                        "Nova visão vinculada do mesmo projeto (outra disciplina sincronizada)",
                        false,
                        24.0,
                        16.0,
                    )
                    .clicked()
                    {
                        use crate::domain::discipline::Discipline;
                        let current = infos
                            .get(source_for_duplicate)
                            .map(|i| i.discipline)
                            .unwrap_or(Discipline::All);
                        let next_discipline = match current {
                            Discipline::All | Discipline::Architecture => Discipline::Electrical,
                            Discipline::Electrical => Discipline::Plumbing,
                            Discipline::Plumbing => Discipline::Structure,
                            Discipline::Structure => Discipline::Foundations,
                            Discipline::Foundations => Discipline::Architecture,
                        };
                        action = Some(TabAction::NewLinked(
                            source_for_duplicate,
                            next_discipline,
                            target_pane,
                        ));
                    }
                });
            });
        });

        // Bottom edge of this tab strip, open under the active/shown tab.
        let y = strip.bottom() - 0.5;
        let edge = Stroke::new(1.0, BORDER);
        match shown_span {
            Some((left, right)) if right > left => {
                ui.painter()
                    .line_segment([Pos2::new(strip.left(), y), Pos2::new(left, y)], edge);
                ui.painter()
                    .line_segment([Pos2::new(right, y), Pos2::new(strip.right(), y)], edge);
            }
            _ => {
                ui.painter().line_segment(
                    [Pos2::new(strip.left(), y), Pos2::new(strip.right(), y)],
                    edge,
                );
            }
        }

        action
    }

    fn apply_tab_action(&mut self, action: Option<TabAction>) {
        match action {
            Some(TabAction::Switch(index)) => self.switch_tab(index),
            Some(TabAction::Rename(index)) => self.start_tab_rename(index),
            Some(TabAction::Close(index)) => self.request_close_tab(index),
            Some(TabAction::Reorder(from, to)) => self.reorder_tab(from, to),
            Some(TabAction::New(pane)) => self.new_tab_in_pane(pane),
            Some(TabAction::NewLinked(index, discipline, pane)) => {
                self.new_linked_tab_in_pane(index, discipline, None, None, pane);
            }
            Some(TabAction::SetDiscipline(index, discipline)) => {
                let _ = self.configure_view_tab(index, Some(discipline), None, None);
            }
            Some(TabAction::Duplicate(index, pane)) => self.duplicate_tab_in_pane(index, pane),
            Some(TabAction::MoveToPane(index, pane)) => self.move_tab_to_pane(index, pane),
            Some(TabAction::SideBySide(Some(index))) => self.toggle_side_by_side(Some(index)),
            Some(TabAction::SideBySide(None)) => {
                if self.split_tab.is_none() && self.tab_count() < 2 {
                    self.message =
                        "Abra outra aba ou crie uma visão vinculada para ver lado a lado."
                            .to_owned();
                } else {
                    self.toggle_side_by_side(None);
                }
            }
            None => {}
        }
    }

    /// Companion tab's plan shown beside the active one, with matching floating
    /// zoom/grid navigation, view plate, scale bar and north arrow. Returns
    /// `true` when the user clicks the canvas area to switch editing focus.
    fn side_plan(&mut self, ui: &mut Ui, rect: Rect, index: usize) -> bool {
        let navigation = overlay::navigation_rect(rect);

        // Allocate the canvas hit region BEFORE the floating navigation buttons
        // so the buttons on top receive hover, tooltips and clicks first.
        let response = ui.interact(
            rect,
            ui.scope_id().with(("side_plan_canvas", index)),
            Sense::click(),
        );
        let pointer_over_nav = response
            .hover_pos()
            .or_else(|| response.interact_pointer_pos())
            .is_some_and(|pos| navigation.contains(pos));

        // Paint plan and static overlays directly from the live shared project.
        {
            let Some(side) = self.side_plan_view(index) else {
                return false;
            };
            let painter = ui.painter_at(rect);
            let view = ViewTransform {
                rect,
                scale: self.scale,
                pan: self.pan,
            };
            let bg_project = if side.discipline.focus().is_some() {
                side.base_project.for_underlay(side.discipline, &[])
            } else {
                std::borrow::Cow::Borrowed(side.shown_project.as_ref())
            };
            canvas::paint(
                &painter,
                view,
                &bg_project,
                PaintOptions {
                    selection: None,
                    extra_selection: &[],
                    hover: None,
                    pending: &[],
                    preview: None,
                    show_grid: self.show_grid,
                    ghost: None,
                    dimensions: self.show_dimensions,
                    wall_reference: self.wall_reference,
                    underlay_textures: &[],
                    linked_dimensions: &[],
                    structure_reference: side.discipline.focus().is_none(),
                },
            );
            if side.discipline.focus().is_some() {
                painter.rect_filled(rect, 0.0, egui::Color32::from_white_alpha(195));
                let none_selected = |_: u64| false;
                canvas::paint_discipline_overlay(
                    &painter,
                    view,
                    &side.base_project,
                    side.discipline,
                    &none_selected,
                );
            }
            self.paint_side_view_label(&painter, rect, &side.floor_name, side.discipline);
            overlay::paint_scale_bar(&painter, view, &side.base_project.units);
            overlay::paint_north_arrow(&painter, rect);
        }

        if response.hovered() && !pointer_over_nav {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                let factor = (1.0 + scroll * 0.0025).clamp(0.75, 1.35);
                self.zoom_by(factor);
            }
            ui.painter_at(rect).rect_stroke(
                rect.shrink(1.0),
                0.0,
                Stroke::new(2.0, ACCENT_SOFT),
                StrokeKind::Inside,
            );
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        // Floating zoom / fit / grid toolbar on top, identical to the active canvas.
        ui.push_id(("side_plan_navigation", index), |ui| {
            self.canvas_navigation(ui, navigation);
        });

        response.clicked() && !pointer_over_nav
    }
}
