use eframe::egui::{self, Margin, Ui};

mod browser;
mod circulation;
mod classification;
mod codes;
mod comfort;
mod command_palette;
mod compare;
pub(in crate::app) use compare::CompareUiState;
mod connect;
mod constraints;
mod construction_plan;
mod dialogs;
mod dimensions;
mod electrical;
mod electrical_advanced;
mod electrical_beyond;
mod ergonomics;
mod floors;
mod foundations;
mod frames;
mod graphics;
pub(in crate::app) use graphics::GraphicsDraft;
mod grid;
mod header;
mod help_panel;
mod hypotheses;
pub(super) mod icons;
pub(in crate::app) use icons::Glyph;
mod inspector;
mod layers;
mod library;
mod loads;
mod markups;
mod modify_menu;
mod notes;
mod options_bar;
mod parameters;
pub(in crate::app) use parameters::ParametersDraft;
mod phasing;
pub(in crate::app) use phasing::PhasingDraft;
mod families;
mod location_map;
mod plumbing;
mod print;
mod publishing;
mod shortcuts_dialog;
pub(in crate::app) use publishing::{PublishDraft, PublishTask};
mod quantities;
pub(in crate::app) use print::PrintDialogState;
mod repeat;
mod report_problem;
mod ribbon;
mod roof;
mod safety;
mod schedules;
pub(in crate::app) use schedules::SchedulesDraft;
mod section_view;
mod selection;
mod sheet;
mod sheet_set;
mod site_risks_panel;
mod stages_panel;
mod start_page;
mod status_bar;
mod structure;
mod tabs;
mod templates;
mod toolbar;
mod underlay;
pub(in crate::app) use underlay::{UnderlayUiState, paint_image_underlays};
mod updates;
mod view;
mod view_graphics;
pub(in crate::app) use view_graphics::ViewsDraft;
mod views;
mod whatif;
pub(in crate::app) mod widgets;
mod xref;

use super::{FloorPlanApp, theme};

impl FloorPlanApp {
    pub(super) fn show_layout(&mut self, ui: &mut Ui) {
        let context = ui.ctx().clone();

        if context.input(|i| i.viewport().close_requested())
            && self.any_tab_dirty()
            && self.pending_action.is_none()
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request_close(&context);
        }

        self.handle_shortcuts(&context);
        self.update_window_title(&context);
        self.browser_hover = None;

        egui::Panel::top("menu_bar")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::APP_BAR)
                    .inner_margin(Margin::symmetric(10, 4)),
            )
            .show(ui, |ui| self.menu_bar(ui));

        if !self.show_start_page {
            self.show_ribbon_panel(ui);

            egui::Panel::top("options_bar")
                .frame(
                    egui::Frame::new()
                        .fill(theme::PANEL)
                        .inner_margin(Margin::symmetric(10, 3)),
                )
                .show(ui, |ui| self.options_bar(ui));

            egui::Panel::bottom("status")
                .frame(
                    egui::Frame::new()
                        .fill(theme::BAND)
                        .inner_margin(Margin::symmetric(10, 2)),
                )
                .show(ui, |ui| self.status_bar(ui));

            if self.show_browser {
                egui::Panel::left("project_browser")
                    .resizable(true)
                    .default_size(232.0)
                    .size_range(190.0..=420.0)
                    .frame(egui::Frame::new().fill(theme::PANEL))
                    .show(ui, |ui| self.project_browser(ui));
            }

            if self.show_properties && !self.properties_floating {
                egui::Panel::right("properties")
                    .resizable(true)
                    .default_size(292.0)
                    .size_range(250.0..=480.0)
                    .frame(egui::Frame::new().fill(theme::PANEL))
                    .show(ui, |ui| self.show_inspector(ui));
            }
            // The properties panel floating in its own window (T-21).
            if self.show_properties && self.properties_floating {
                let context = ui.ctx().clone();
                egui::Window::new("Propriedades")
                    .default_width(292.0)
                    .default_height(420.0)
                    .resizable(true)
                    .collapsible(true)
                    .show(&context, |ui| self.show_inspector(ui));
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(if self.show_start_page {
                theme::PANEL_ALT
            } else {
                theme::BAND
            }))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                if self.show_start_page {
                    self.start_page_view(ui);
                } else {
                    self.plan_area(ui);
                }
            });
        self.command_palette(&context);
        self.room_name_dialog(ui);
        self.rename_tab_dialog(&context);
        self.unsaved_changes_dialog(&context);
        self.help_dialog(&context);
        self.report_problem_dialog(&context);
        self.updates_dialog(&context);
        self.repeat_dialog(&context);
        self.connect_dialog(&context);
        self.assistant_dock_panel(&context);
        self.layers_dialog(&context);
        self.dimensions_dialog(&context);
        self.graphics_dialog(&context);
        self.phasing_dialog(&context);
        self.parameters_dialog(&context);
        self.classification_dialog(&context);
        self.publish_dialog(&context);
        self.shortcuts_dialog(&context);
        self.families_dialog(&context);
        self.location_map_dialog(&context);
        // The interface scale (T-21).
        if (context.zoom_factor() - self.ui_scale).abs() > 1e-3 {
            context.set_zoom_factor(self.ui_scale);
        }
        self.notes_dialog(&context);
        self.markups_dialog(&context);
        self.sheet_dialog(&context);
        self.print_dialog(&context);
        self.schedules_dialog(&context);
        self.templates_dialog(&context);
        self.views_dialog(&context);
        self.sheet_set_dialog(&context);
        self.circulation_dialog(&context);
        self.floors_dialog(&context);
        self.library_dialog(&context);
        self.ergonomics_dialog(&context);
        self.electrical_dialog(&context);
        self.plumbing_dialog(&context);
        self.structure_dialog(&context);
        self.safety_dialog(&context);
        self.quantities_dialog(&context);
        self.underlay_dialog(&context);
        self.poll_xrefs(&context);
        self.xref_dialog(&context);
        self.compare_dialog(&context);
        self.codes_dialog(&context);
        self.comfort_dialog(&context);
        self.section_viewer_window(&context);
        self.view3d_window(&context);
        self.plugin_permission_modal(&context);
        self.poll_plugin_run(&context);
    }

    fn show_ribbon_panel(&mut self, ui: &mut Ui) -> egui::InnerResponse<()> {
        egui::Panel::top("ribbon")
            // Reserve room for the tab strip, 82 px ribbon groups and thin scroll bar.
            // Constant height guarantees zero canvas jump when switching tabs.
            .exact_size(if self.ribbon_collapsed { 27.0 } else { 122.0 })
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::PANEL))
            .show(ui, |ui| self.ribbon(ui))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::RibbonTab;

    #[test]
    fn ribbon_keeps_the_same_height_across_tabs_and_window_widths() {
        let context = egui::Context::default();
        let mut app = FloorPlanApp::new(&context);
        let tabs = [
            RibbonTab::Architecture,
            RibbonTab::Edit,
            RibbonTab::Interiors,
            RibbonTab::Electrical,
            RibbonTab::Plumbing,
            RibbonTab::Structure,
            RibbonTab::Drafting,
            RibbonTab::Markups,
            RibbonTab::View,
            RibbonTab::Output,
        ];

        for width in [1000.0, 1280.0] {
            for tab in tabs {
                app.ribbon_tab = tab;
                context.begin_pass(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 600.0),
                    )),
                    ..Default::default()
                });
                let mut height = 0.0;
                egui::Area::new(egui::Id::unique("ribbon_test")).show(&context, |ui| {
                    ui.set_width(width);
                    height = app.show_ribbon_panel(ui).response.rect.height();
                });
                context.end_pass().textures_delta.clear();
                assert_eq!(height, 122.0, "tab {tab:?} at width {width}");
            }
        }

        app.ribbon_collapsed = true;
        context.begin_pass(egui::RawInput::default());
        egui::Area::new(egui::Id::unique("ribbon_test")).show(&context, |ui| {
            assert_eq!(app.show_ribbon_panel(ui).response.rect.height(), 27.0);
        });
        context.end_pass().textures_delta.clear();
    }
}
