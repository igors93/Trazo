//! Dialog for inserting and managing texts, technical notes, leader callouts
//! and architectural symbols (north, level mark, slope arrow, entry arrow).

use eframe::egui::{self, Margin, RichText, Stroke, vec2};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{danger_button, primary_button, secondary_button};
use crate::domain::{
    geometry::Point,
    notes::{NoteKind, TechnicalSymbol},
};

impl FloorPlanApp {
    pub(super) fn notes_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Notes {
            return;
        }
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("notes_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(620.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::TextNote,
                    "Textos, notas, chamadas e símbolos",
                    "Adicione textos técnicos, notas em caixa, linhas de chamada e símbolos de planta baixa.",
                );

                let anchor = self
                    .cursor_world
                    .or_else(|| self.project.bounds().map(|(a, b)| a.midpoint(b)))
                    .unwrap_or(Point::new(2.0, 2.0));

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Texto:").size(12.0).color(TEXT_2));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_note_text)
                            .desired_width(240.0)
                            .hint_text("Ex.: Piso porcelanato, Ralo linear..."),
                    );
                    if primary_button(ui, "Texto").clicked() {
                        let prev = self.project.clone();
                        let text = self.new_note_text.clone();
                        if self.project.add_note(anchor, &text, NoteKind::Text).is_ok() {
                            self.record_change(prev);
                            self.new_note_text.clear();
                        }
                    }
                    if secondary_button(ui, "Nota").clicked() {
                        let prev = self.project.clone();
                        let text = self.new_note_text.clone();
                        if self.project.add_note(anchor, &text, NoteKind::Note).is_ok() {
                            self.record_change(prev);
                            self.new_note_text.clear();
                        }
                    }
                    if secondary_button(ui, "Chamada").clicked() {
                        let prev = self.project.clone();
                        let text = self.new_note_text.clone();
                        let target = anchor.translated(Point::new(-0.8, 0.5));
                        if self
                            .project
                            .add_note(anchor, &text, NoteKind::Callout { target })
                            .is_ok()
                        {
                            self.record_change(prev);
                            self.new_note_text.clear();
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Símbolos:").size(12.0).color(TEXT_2));
                    for (label, sym) in [
                        ("Nível ±0,00", TechnicalSymbol::LevelMark { elevation_m: 0.0 }),
                        ("Nível +0,15", TechnicalSymbol::LevelMark { elevation_m: 0.15 }),
                        ("Caimento 1%", TechnicalSymbol::SlopeArrow { percent: 1.0 }),
                        ("Norte", TechnicalSymbol::NorthArrow),
                        ("Acesso", TechnicalSymbol::EntryArrow),
                    ] {
                        if secondary_button(ui, label).clicked() {
                            let prev = self.project.clone();
                            if self
                                .project
                                .add_note(anchor, "", NoteKind::Symbol(sym))
                                .is_ok()
                            {
                                self.record_change(prev);
                                self.message = format!("Símbolo \"{label}\" adicionado.");
                            }
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if secondary_button(ui, "Nível do pavimento (associativo)")
                        .on_hover_text("Cria cota de nível vinculada automaticamente à elevação do pavimento atual")
                        .clicked()
                    {
                        let prev = self.project.clone();
                        if self.project.add_level_mark_for_floor(anchor, None).is_ok() {
                            self.record_change(prev);
                            self.message = "Cota de nível associativa adicionada.".to_owned();
                        }
                    }
                    if secondary_button(ui, "Tabela na planta")
                        .on_hover_text("Insere uma tabela técnica editável diretamente sobre a planta")
                        .clicked()
                    {
                        let prev = self.project.clone();
                        let rows = vec![
                            vec!["Item".to_owned(), "Descrição".to_owned(), "Unid.".to_owned()],
                            vec!["01".to_owned(), "Piso principal".to_owned(), "m²".to_owned()],
                        ];
                        if self
                            .project
                            .add_table_note(anchor, "TABELA TÉCNICA", rows)
                            .is_ok()
                        {
                            self.record_change(prev);
                            self.message = "Tabela inserida na planta.".to_owned();
                        }
                    }
                    if secondary_button(ui, "Legenda automática")
                        .on_hover_text("Insere bloco de legenda atualizado com paredes, esquadrias e hachuras do projeto")
                        .clicked()
                    {
                        let prev = self.project.clone();
                        if self
                            .project
                            .add_legend_note(anchor, "LEGENDA TÉCNICA")
                            .is_ok()
                        {
                            self.record_change(prev);
                            self.message = "Legenda técnica automática inserida.".to_owned();
                        }
                    }
                    if secondary_button(ui, "Anotar divisas do lote")
                        .on_hover_text("Gera anotações de comprimento e rumo (azimute) em cada divisa do terreno")
                        .clicked()
                    {
                        let prev = self.project.clone();
                        match self.project.annotate_lot_edges() {
                            Ok(ids) => {
                                if !ids.is_empty() {
                                    self.record_change(prev);
                                }
                                self.message = format!("{} divisa(s) do terreno anotada(s).", ids.len());
                            }
                            Err(err) => self.message = err,
                        }
                    }
                });

                ui.add_space(10.0);
                if self.project.notes.is_empty() {
                    ui.label(
                        RichText::new("Nenhuma anotação no projeto.")
                            .size(12.0)
                            .color(MUTED),
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| {
                            let ids: Vec<u64> = self.project.notes.iter().map(|n| n.id).collect();
                            for id in ids {
                                let Some(note) =
                                    self.project.notes.iter().find(|n| n.id == id).cloned()
                                else {
                                    continue;
                                };
                                egui::Frame::new()
                                    .fill(PANEL_ALT)
                                    .stroke(Stroke::new(1.0, BORDER))
                                    .corner_radius(6)
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.add_sized(
                                                vec2(110.0, 20.0),
                                                egui::Label::new(
                                                    RichText::new(note.kind.label())
                                                        .font(strong(12.0))
                                                        .color(TEXT),
                                                )
                                                .truncate(),
                                            );
                                            let mut text = note.text.clone();
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(&mut text)
                                                        .desired_width(200.0),
                                                )
                                                .changed()
                                            {
                                                let _ = self.project.update_note_text(id, &text);
                                                self.mark_edited_outside_history();
                                            }
                                            if secondary_button(ui, note.align.label())
                                                .on_hover_text("Alternar alinhamento do texto")
                                                .clicked()
                                            {
                                                let idx = crate::domain::notes::TextAlignment::ALL
                                                    .iter()
                                                    .position(|a| *a == note.align)
                                                    .unwrap_or(0);
                                                let next = crate::domain::notes::TextAlignment::ALL
                                                    [(idx + 1) % crate::domain::notes::TextAlignment::ALL.len()];
                                                let prev = self.project.clone();
                                                if self
                                                    .project
                                                    .update_note_style(
                                                        id,
                                                        next,
                                                        note.bordered,
                                                        None,
                                                    )
                                                    .is_ok()
                                                {
                                                    self.record_change(prev);
                                                }
                                            }
                                            if secondary_button(
                                                ui,
                                                if note.bordered { "Borda ✓" } else { "Borda" },
                                            )
                                            .on_hover_text("Alternar moldura / caixa ao redor da nota")
                                            .clicked()
                                            {
                                                let prev = self.project.clone();
                                                if self
                                                    .project
                                                    .update_note_style(
                                                        id,
                                                        note.align,
                                                        !note.bordered,
                                                        None,
                                                    )
                                                    .is_ok()
                                                {
                                                    self.record_change(prev);
                                                }
                                            }
                                            // The north arrow's bearing, unless the
                                            // georeference or the solar study sets it
                                            // (review 9.1).
                                            if matches!(note.kind, NoteKind::Symbol(TechnicalSymbol::NorthArrow)) {
                                                use crate::domain::comfort::solar::{
                                                    NorthSource, north_arrow_bearing,
                                                    resolve_north_plan_bearing,
                                                };
                                                let (_, source) = resolve_north_plan_bearing(&self.project);
                                                let governed = matches!(
                                                    source,
                                                    NorthSource::Override | NorthSource::Georeference
                                                );
                                                let mut bearing = north_arrow_bearing(&self.project, &note);
                                                let response = ui
                                                    .add_enabled(
                                                        !governed,
                                                        egui::DragValue::new(&mut bearing)
                                                            .range(0.0..=359.9)
                                                            .speed(1.0)
                                                            .suffix("°"),
                                                    )
                                                    .on_hover_text("Rumo do norte: graus no sentido horário a partir do topo da planta")
                                                    .on_disabled_hover_text("O norte vem da georreferência ou do ajuste do estudo solar");
                                                if response.changed()
                                                    && let Some(edited) =
                                                        self.project.notes.iter_mut().find(|n| n.id == id)
                                                {
                                                    edited.rotation_deg = bearing;
                                                    self.mark_edited_outside_history();
                                                }
                                            }
                                            if secondary_button(ui, "→").on_hover_text("Deslocar +0,50 m em X").clicked() {
                                                let prev = self.project.clone();
                                                if self.project.move_note(id, Point::new(0.5, 0.0)) {
                                                    self.record_change(prev);
                                                }
                                            }
                                            if danger_button(ui, "Excluir").clicked() {
                                                let prev = self.project.clone();
                                                if self.project.delete_note(id) {
                                                    self.record_change(prev);
                                                }
                                            }
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        });
                }

                ui.add_space(10.0);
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
}
