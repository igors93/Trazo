//! "Publicar" (T-20): print sets and the one-click publisher, run on a
//! worker thread over a snapshot of the model so the person keeps drawing;
//! it can be cancelled and reports each file as it is written.

use std::sync::mpsc;

use eframe::egui::{self, RichText};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{primary_button, secondary_button};
use crate::domain::{
    background::CancelToken,
    publishing::{ColorMode, DEFAULT_NAMING, PrintSet, PublishFormat},
};

/// What the worker tells the window.
pub(in crate::app) enum PublishEvent {
    Progress(usize, usize, String),
    Done(Result<Vec<std::path::PathBuf>, String>),
}

/// A publication running in the background.
pub(in crate::app) struct PublishTask {
    pub receiver: mpsc::Receiver<PublishEvent>,
    pub cancel: CancelToken,
    pub status: String,
}

/// What the dialog is typing.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct PublishDraft {
    pub name: String,
    pub formats: Vec<PublishFormat>,
    pub naming: String,
    pub color: ColorMode,
}

impl Default for PublishDraft {
    fn default() -> Self {
        Self {
            name: "Pacote da obra".to_owned(),
            formats: vec![
                PublishFormat::PdfA,
                PublishFormat::Dxf,
                PublishFormat::QuantitiesXlsx,
                PublishFormat::Memorial,
            ],
            naming: DEFAULT_NAMING.to_owned(),
            color: ColorMode::Color,
        }
    }
}

impl FloorPlanApp {
    /// Reads what the worker said; the task ends with its result.
    pub(in crate::app) fn poll_publish(&mut self) {
        let Some(task) = &mut self.publish_task else {
            return;
        };
        let mut finished = None;
        while let Ok(event) = task.receiver.try_recv() {
            match event {
                PublishEvent::Progress(done, total, file) => {
                    task.status = format!("{done}/{total}: {file}");
                }
                PublishEvent::Done(result) => finished = Some(result),
            }
        }
        if let Some(result) = finished {
            self.message = match result {
                Ok(files) => format!("Publicação concluída: {} arquivo(s).", files.len()),
                Err(error) => error,
            };
            self.publish_task = None;
        }
    }

    fn start_publish(&mut self, ctx: &egui::Context, set: PrintSet) {
        if self.publish_task.is_some() {
            self.message = "Já há uma publicação em andamento.".to_owned();
            return;
        }
        let Some(folder) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let snapshot = self.project.clone();
        let cancel = CancelToken::new();
        let worker_cancel = cancel.clone();
        let (sender, receiver) = mpsc::channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let date = crate::io::publish::file_date();
            let result = crate::io::publish::publish(
                &snapshot,
                &set,
                &folder,
                &date,
                &worker_cancel,
                &mut |done, total, file| {
                    let _ = sender.send(PublishEvent::Progress(done, total, file.to_owned()));
                    repaint.request_repaint();
                },
            );
            let _ = sender.send(PublishEvent::Done(result));
            repaint.request_repaint();
        });
        self.publish_task = Some(PublishTask {
            receiver,
            cancel,
            status: "Preparando as pranchas...".to_owned(),
        });
    }

    pub(super) fn publish_dialog(&mut self, ctx: &egui::Context) {
        self.poll_publish();
        if self.active_doc_dialog != DocDialog::Publish {
            return;
        }
        let mut close = false;
        let mut publish: Option<PrintSet> = None;
        let response = egui::Modal::new(egui::Id::unique("publish_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(600.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::ExportPdf,
                    "Publicar",
                    "Conjuntos de impressão: pranchas, formatos (PDF/A, DXF, XLSX, memorial) e nomes padronizados, num clique, sem travar o desenho.",
                );
                if let Some(task) = &self.publish_task {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(&task.status).size(12.0));
                    });
                    if secondary_button(ui, "Cancelar publicação").clicked() {
                        task.cancel.cancel();
                    }
                    ui.separator();
                }
                let sets = self.project.publishing.sets.clone();
                for set in &sets {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&set.name).font(strong(12.0)));
                        let formats: Vec<&str> = set.formats.iter().map(|f| f.label()).collect();
                        ui.label(RichText::new(formats.join(" · ")).size(11.5).color(TEXT_2));
                        if primary_button(ui, "Publicar").clicked() {
                            publish = Some(set.clone());
                        }
                        if secondary_button(ui, "Remover").clicked() {
                            let previous = self.project.clone();
                            self.project.publishing.remove_set(set.id);
                            self.record_change(previous);
                        }
                    });
                }
                ui.separator();
                ui.label(RichText::new("Novo conjunto (todas as pranchas)").font(strong(12.5)));
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.publish_draft.name).desired_width(160.0));
                    for format in PublishFormat::ALL {
                        let mut on = self.publish_draft.formats.contains(&format);
                        if ui.checkbox(&mut on, format.label()).changed() {
                            self.publish_draft.formats.retain(|f| *f != format);
                            if on {
                                self.publish_draft.formats.push(format);
                            }
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Nome dos arquivos").size(12.0).color(TEXT_2));
                    ui.add(egui::TextEdit::singleline(&mut self.publish_draft.naming).desired_width(300.0));
                    for (mode, label) in [
                        (ColorMode::Color, "Cor"),
                        (ColorMode::Grayscale, "Cinza"),
                        (ColorMode::BlackWhite, "P&B"),
                    ] {
                        if ui.selectable_label(self.publish_draft.color == mode, label).clicked() {
                            self.publish_draft.color = mode;
                        }
                    }
                    if secondary_button(ui, "Criar conjunto").clicked() {
                        let draft = self.publish_draft.clone();
                        let previous = self.project.clone();
                        match self.project.publishing.add_set(PrintSet {
                            id: 0,
                            name: draft.name,
                            sheets: Vec::new(),
                            formats: draft.formats,
                            naming: draft.naming,
                            color: draft.color,
                        }) {
                            Ok(_) => {
                                self.record_change(previous);
                            }
                            Err(error) => self.message = error,
                        }
                    }
                });
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Fechar").clicked() {
                        close = true;
                    }
                });
            });
        if let Some(set) = publish {
            self.start_publish(ctx, set);
        }
        if close || response.should_close() {
            self.active_doc_dialog = DocDialog::None;
        }
    }
}
