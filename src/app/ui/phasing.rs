//! "Fases e opções" (T-16): the phases of a reform, the phase filter of the
//! screen, demolishing with one click (`DW`), demolition against new work,
//! the reform sheets, and design options to compare and accept.

use eframe::egui::{self, RichText};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{primary_button, secondary_button};
use crate::domain::phasing::{OptionChoice, PhaseFilter};

/// What the dialog is typing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct PhasingDraft {
    pub set_name: String,
    pub options: String,
}

impl FloorPlanApp {
    fn phasing_edit(
        &mut self,
        done: &str,
        edit: impl FnOnce(&mut crate::domain::model::Project) -> Result<(), String>,
    ) {
        let previous = self.project.clone();
        match edit(&mut self.project) {
            Ok(()) => {
                if self.record_change(previous) {
                    self.message = done.to_owned();
                }
            }
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
        }
    }

    /// `DW`: demolishes the selection in the current phase.
    pub(in crate::app) fn demolish_selection(&mut self) {
        let selected = self.selected();
        if selected.is_empty() {
            self.message = "Selecione o que demolir (DW).".to_owned();
            return;
        }
        self.phasing_edit(
            "Seleção a demolir: amarelo tracejado; a casa final não conta com ela.",
            |project| project.demolish(&selected).map(|_| ()),
        );
    }

    pub(super) fn phasing_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Phasing {
            return;
        }
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("phasing_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(620.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::Layers,
                    "Fases e opções",
                    "Reforma: o que existe, o que demolir e o que construir; e alternativas de projeto para comparar.",
                );
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    self.phases_section(ui);
                    ui.add_space(6.0);
                    self.options_section(ui);
                });
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Fechar").clicked() {
                        close = true;
                    }
                });
            });
        if close || response.should_close() {
            self.active_doc_dialog = DocDialog::None;
        }
    }

    fn phases_section(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Fases da obra").font(strong(13.0)));
        let phases = self.project.phasing.phases.clone();
        let current = self.project.phasing.current;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Desenhar na fase").size(12.0).color(TEXT_2));
            for phase in &phases {
                if ui
                    .selectable_label(current == phase.id, &phase.name)
                    .on_hover_text("O que for desenhado agora nasce nesta fase")
                    .clicked()
                {
                    let id = phase.id;
                    self.phasing_edit("Fase atual mudada.", |project| {
                        project.phasing.set_current(id)
                    });
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Mostrar").size(12.0).color(TEXT_2));
            let filter = self.project.phasing.filter;
            for option in PhaseFilter::ALL {
                if ui
                    .selectable_label(filter == option, option.label())
                    .clicked()
                {
                    self.phasing_edit("Filtro de fase da tela mudado.", |project| {
                        project.phasing.filter = option;
                        Ok(())
                    });
                }
            }
        });
        ui.label(
            RichText::new("Existente em cinza · demolir em amarelo tracejado · construir em vermelho (NBR 6492).")
                .size(11.5)
                .color(MUTED),
        );
        ui.horizontal_wrapped(|ui| {
            let selected = self.selected();
            ui.label(RichText::new("Seleção").size(12.0).color(TEXT_2));
            if secondary_button(ui, "Existente (a conservar)").clicked() {
                self.phasing_edit("Seleção marcada como existente.", |project| {
                    project.mark_existing(&selected).map(|_| ())
                });
            }
            if secondary_button(ui, "Demolir (DW)").clicked() {
                self.demolish_selection();
            }
            if secondary_button(ui, "Construção nova").clicked() {
                let selected = self.selected();
                self.phasing_edit("Seleção de construção nova.", |project| {
                    let last = project.phasing.last();
                    for element in &selected {
                        project.set_element_phase(*element, last, None)?;
                    }
                    Ok(())
                });
            }
        });
        if self.project.phasing.is_active() {
            let q = self.project.phase_quantities();
            ui.label(
                RichText::new(format!(
                    "Demolir {:.2} m² de parede ({:.2} m³; entulho {:.2} m³) · construir {:.2} m² ({:.2} m³) · conservar {:.2} m²",
                    q.demolished_wall_area_m2,
                    q.demolished_wall_volume_m3,
                    q.rubble_m3,
                    q.new_wall_area_m2,
                    q.new_wall_volume_m3,
                    q.kept_wall_area_m2
                ))
                .size(12.0),
            );
            if secondary_button(ui, "Gerar pranchas da reforma").clicked() {
                self.phasing_edit(
                    "Pranchas Existente, Demolir e construir e Final adicionadas ao conjunto.",
                    |project| project.generate_reform_sheets().map(|_| ()),
                );
            }
        }
    }

    fn options_section(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Opções de projeto").font(strong(13.0)));
        let sets = self.project.phasing.option_sets.clone();
        let shown = self.project.phasing.shown_options.clone();
        for set in &sets {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&set.name).font(strong(12.0)));
                let chosen = self.project.phasing.chosen_option(set.id, &shown);
                for option in &set.options {
                    let label = if option.primary {
                        format!("{} ★", option.name)
                    } else {
                        option.name.clone()
                    };
                    if ui
                        .selectable_label(chosen == Some(option.id), label)
                        .on_hover_text("Mostrar esta opção na tela")
                        .clicked()
                    {
                        let (set_id, option_id) = (set.id, option.id);
                        self.phasing_edit("Opção à mostra.", |project| {
                            project.phasing.shown_options.retain(|c| c.set != set_id);
                            project.phasing.shown_options.push(OptionChoice {
                                set: set_id,
                                option: option_id,
                            });
                            Ok(())
                        });
                    }
                }
                if let Some(option) = chosen {
                    let set_id = set.id;
                    if secondary_button(ui, "Seleção nesta opção").clicked() {
                        let selected = self.selected();
                        self.phasing_edit("Seleção atribuída à opção.", |project| {
                            project.assign_to_option(&selected, set_id, option)
                        });
                    }
                    if secondary_button(ui, "Principal").clicked() {
                        self.phasing_edit("Opção principal escolhida.", |project| {
                            project.phasing.set_primary(set_id, option)
                        });
                    }
                    if secondary_button(ui, "Aceitar principal").clicked() {
                        self.phasing_edit(
                            "Opção principal aceita; as outras foram removidas.",
                            |project| project.accept_primary(set_id).map(|_| ()),
                        );
                    }
                }
            });
            if let Ok(summary) = self.project.compare_options(set.id) {
                for option in summary {
                    ui.label(
                        RichText::new(format!(
                            "   {}: {} elemento(s), cômodos {:.2} m², paredes {:.2} m², obra {}",
                            option.name,
                            option.elements,
                            option.room_area_m2,
                            option.wall_area_m2,
                            crate::domain::construction::cost::format_brl(option.cost_brl)
                        ))
                        .size(11.5)
                        .color(TEXT_2),
                    );
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.phasing_draft.set_name)
                    .desired_width(150.0)
                    .hint_text("Ex.: Layout cozinha"),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.phasing_draft.options)
                    .desired_width(220.0)
                    .hint_text("Ilha; Península"),
            );
            if secondary_button(ui, "Criar opções").clicked() {
                let name = self.phasing_draft.set_name.clone();
                let options: Vec<String> = self
                    .phasing_draft
                    .options
                    .split(';')
                    .map(|part| part.trim().to_owned())
                    .filter(|part| !part.is_empty())
                    .collect();
                self.phasing_edit("Conjunto de opções criado.", |project| {
                    let names: Vec<&str> = options.iter().map(String::as_str).collect();
                    project.phasing.add_option_set(&name, &names).map(|_| ())
                });
                self.phasing_draft = PhasingDraft::default();
            }
        });
    }
}
