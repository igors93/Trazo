//! "Atalhos e interface" (T-21): the two-letter codes, editable and saved,
//! the interface scale, the minimap and the floating properties panel.
//! There is no dark theme: Trazo keeps its light white and blue look.

use eframe::egui::{self, RichText};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{primary_button, secondary_button};

impl FloorPlanApp {
    pub(super) fn shortcuts_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Shortcuts {
            return;
        }
        let mut close = false;
        let mut save = false;
        let response = egui::Modal::new(egui::Id::unique("shortcuts_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(520.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::Layers,
                    "Atalhos e interface",
                    "Códigos de 2 letras (digite as duas letras na planta), escala da interface, minimapa e painel de propriedades.",
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Escala").size(12.0).color(TEXT_2));
                    ui.add(egui::Slider::new(&mut self.ui_scale, 0.8..=1.6).step_by(0.05));
                    ui.checkbox(&mut self.show_minimap, "Minimapa");
                    ui.checkbox(&mut self.properties_floating, "Propriedades em janela flutuante");
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    egui::Grid::new("keymap_grid").striped(true).num_columns(2).show(ui, |ui| {
                        for (code, command) in &mut self.keymap {
                            let response = ui.add(egui::TextEdit::singleline(code).desired_width(40.0).char_limit(2));
                            if response.changed() {
                                *code = code.to_uppercase();
                            }
                            ui.label(RichText::new(super::super::key_sequences::command_label(command)).size(12.0));
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if secondary_button(ui, "Restaurar padrões").clicked() {
                        self.keymap = super::super::key_sequences::DEFAULT_KEYMAP
                            .iter()
                            .map(|(code, command)| ((*code).to_owned(), (*command).to_owned()))
                            .collect();
                        save = true;
                    }
                    if primary_button(ui, "Salvar atalhos").clicked() {
                        save = true;
                    }
                });
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Fechar").clicked() {
                        close = true;
                    }
                });
            });
        if save {
            let mut codes: Vec<&str> = self.keymap.iter().map(|(code, _)| code.as_str()).collect();
            codes.sort_unstable();
            let valid = self
                .keymap
                .iter()
                .all(|(code, _)| code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()));
            let unique = codes.windows(2).all(|pair| pair[0] != pair[1]);
            self.message = if !valid {
                "Cada código tem 2 letras.".to_owned()
            } else if !unique {
                "Há códigos repetidos.".to_owned()
            } else {
                match crate::io::keymap::save(&self.keymap) {
                    Ok(()) => "Atalhos salvos.".to_owned(),
                    Err(error) => format!("Não foi possível salvar os atalhos: {error}"),
                }
            };
        }
        if close || response.should_close() {
            self.active_doc_dialog = DocDialog::None;
        }
    }
}
