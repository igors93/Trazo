//! Custom parameters in the properties panel and the *Parâmetros e
//! informações* dialog: definitions, `.trazoparams` dictionaries, Revit
//! shared parameters, values in CSV and the project information (T-17).

use std::collections::HashMap;

use eframe::egui::{self, RichText, Ui};

use super::super::{DocDialog, FloorPlanApp, Selection, theme::*};
use super::icons::Icon;
use super::widgets::{primary_button, property_label, secondary_button, section};
use crate::domain::{
    graphics::StyleCategory,
    parameters::{
        ParamKind, ParamScope, ParameterDef, ProjectInformation, parse_dictionary,
        parse_revit_shared_parameters,
    },
};

/// What the panel and the dialog are typing.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ParametersDraft {
    /// Values being typed, by (element id, parameter GUID).
    pub values: HashMap<(u64, String), String>,
    /// Values being typed in the Type Catalog, by (type_key, parameter GUID).
    pub type_values: HashMap<(String, String), String>,
    pub name: String,
    pub formula: String,
    pub kind: ParamKind,
    pub scope: ParamScope,
    pub category: Option<StyleCategory>,
    pub info: Option<ProjectInformation>,
}

impl Default for ParametersDraft {
    fn default() -> Self {
        Self {
            values: HashMap::new(),
            type_values: HashMap::new(),
            name: String::new(),
            formula: String::new(),
            kind: ParamKind::Text,
            scope: ParamScope::Instance,
            category: None,
            info: None,
        }
    }
}

impl FloorPlanApp {
    /// The custom parameters of the selected element, editable.
    pub(super) fn custom_parameters_section(&mut self, ui: &mut Ui, selected: Selection) {
        let parameters = self.project.custom_parameters_of(selected);
        if parameters.is_empty() {
            return;
        }
        let mut commit: Option<(String, String)> = None;
        section(ui, "custom_parameters", "Parâmetros", |ui| {
            for (def, value) in &parameters {
                ui.horizontal(|ui| {
                    property_label(ui, &def.name);
                    let shown = value.as_ref().map(|v| v.as_text()).unwrap_or_default();
                    if !def.formula.trim().is_empty() {
                        ui.label(
                            RichText::new(if shown.is_empty() { "—" } else { &shown })
                                .font(strong(12.0))
                                .color(ACCENT_TEXT),
                        )
                        .on_hover_text(format!("Calculado por fórmula: {}", def.formula));
                        ui.label(RichText::new("ƒ").size(10.5).color(MUTED));
                        return;
                    }
                    let key = (selected.id(), def.guid.clone());
                    let text = self
                        .parameters_draft
                        .values
                        .entry(key.clone())
                        .or_insert(shown.clone());
                    let response = ui.add(
                        egui::TextEdit::singleline(text)
                            .desired_width(110.0)
                            .hint_text(def.kind.label()),
                    );
                    if response.lost_focus() && *text != shown {
                        commit = Some((def.name.clone(), text.clone()));
                    }
                    if def.scope == ParamScope::Type {
                        ui.label(RichText::new("tipo").size(10.5).color(MUTED))
                            .on_hover_text("Vale para todos os elementos do mesmo tipo");
                    }
                });
            }
        });
        if let Some((name, value)) = commit {
            let previous = self.project.clone();
            match self.project.set_custom_parameter(selected, &name, &value) {
                Ok(()) => {
                    self.record_change(previous);
                    self.parameters_draft.values.clear();
                }
                Err(error) => {
                    self.project = previous;
                    self.message = error;
                    self.parameters_draft.values.clear();
                }
            }
        }
    }

    pub(super) fn parameters_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Parameters {
            return;
        }
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("parameters_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(620.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::Layers,
                    "Parâmetros e informações do projeto",
                    "Parâmetros próprios por GUID (ex.: Código SINAPI), dicionários compartilháveis e os dados da obra nos carimbos.",
                );
                egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
                    self.project_information_form(ui);
                    ui.add_space(8.0);
                    self.parameter_definitions(ui);
                    ui.add_space(10.0);
                    self.type_catalog_editor(ui);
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
            self.parameters_draft.info = None;
        }
    }

    fn project_information_form(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Informações do projeto").font(strong(13.0)));
        let current = self.project.info.clone();
        let info = self.parameters_draft.info.get_or_insert(current);
        egui::Grid::new("project_info_grid")
            .num_columns(2)
            .show(ui, |ui| {
                for (label, value) in [
                    ("Obra", &mut info.work),
                    ("Cliente", &mut info.client),
                    ("Endereço", &mut info.address),
                    ("Processo na prefeitura", &mut info.permit_number),
                    ("Autor", &mut info.author),
                    ("CREA/CAU", &mut info.registration),
                    ("Data", &mut info.date),
                    ("Revisão", &mut info.revision),
                ] {
                    ui.label(RichText::new(label).size(12.0).color(TEXT_2));
                    ui.add(egui::TextEdit::singleline(value).desired_width(360.0));
                    ui.end_row();
                }
            });
        let draft = info.clone();
        if secondary_button(ui, "Gravar nos carimbos").clicked() {
            let previous = self.project.clone();
            self.project.set_project_information(draft);
            if self.record_change(previous) {
                self.message = "Informações gravadas nos carimbos de todas as pranchas.".to_owned();
            }
        }
    }

    fn parameter_definitions(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Parâmetros customizados").font(strong(13.0)));
        let definitions = self.project.parameters.definitions.clone();
        for def in &definitions {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&def.name).font(strong(12.0)));
                let categories: Vec<&str> = def.categories.iter().map(|c| c.label()).collect();
                ui.label(
                    RichText::new(format!(
                        "{} · {} · {}",
                        def.kind.label(),
                        if def.scope == ParamScope::Type {
                            "por tipo"
                        } else {
                            "por elemento"
                        },
                        if categories.is_empty() {
                            "todas as categorias".to_owned()
                        } else {
                            categories.join(", ")
                        }
                    ))
                    .size(11.5)
                    .color(TEXT_2),
                );
                if secondary_button(ui, "Remover").clicked() {
                    let guid = def.guid.clone();
                    let previous = self.project.clone();
                    self.project.parameters.remove(&guid);
                    self.record_change(previous);
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.parameters_draft.name)
                    .desired_width(140.0)
                    .hint_text("Ex.: Código SINAPI"),
            );
            egui::ComboBox::from_id_salt("parameter_kind")
                .width(110.0)
                .selected_text(self.parameters_draft.kind.label())
                .show_ui(ui, |ui| {
                    for kind in ParamKind::ALL {
                        if ui
                            .selectable_label(self.parameters_draft.kind == kind, kind.label())
                            .clicked()
                        {
                            self.parameters_draft.kind = kind;
                        }
                    }
                });
            let scope_label = if self.parameters_draft.scope == ParamScope::Type {
                "Por tipo"
            } else {
                "Por elemento"
            };
            egui::ComboBox::from_id_salt("parameter_scope")
                .width(100.0)
                .selected_text(scope_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            self.parameters_draft.scope == ParamScope::Instance,
                            "Por elemento",
                        )
                        .clicked()
                    {
                        self.parameters_draft.scope = ParamScope::Instance;
                    }
                    if ui
                        .selectable_label(
                            self.parameters_draft.scope == ParamScope::Type,
                            "Por tipo",
                        )
                        .clicked()
                    {
                        self.parameters_draft.scope = ParamScope::Type;
                    }
                });
            let category_label = self
                .parameters_draft
                .category
                .map(|c| c.label())
                .unwrap_or("Todas");
            egui::ComboBox::from_id_salt("parameter_category")
                .width(110.0)
                .selected_text(category_label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.parameters_draft.category.is_none(), "Todas")
                        .clicked()
                    {
                        self.parameters_draft.category = None;
                    }
                    for category in StyleCategory::ALL {
                        if ui
                            .selectable_label(
                                self.parameters_draft.category == Some(category),
                                category.label(),
                            )
                            .clicked()
                        {
                            self.parameters_draft.category = Some(category);
                        }
                    }
                });
            if secondary_button(ui, "Criar").clicked() {
                let def = ParameterDef {
                    guid: String::new(),
                    name: self.parameters_draft.name.clone(),
                    kind: self.parameters_draft.kind,
                    scope: self.parameters_draft.scope,
                    categories: self.parameters_draft.category.into_iter().collect(),
                    group: String::new(),
                    description: String::new(),
                    formula: self.parameters_draft.formula.trim().to_owned(),
                };
                let previous = self.project.clone();
                match self.project.parameters.define(def) {
                    Ok(_) => {
                        self.record_change(previous);
                        self.parameters_draft.name.clear();
                        self.parameters_draft.formula.clear();
                    }
                    Err(error) => self.message = error,
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Fórmula (opcional):")
                    .size(11.5)
                    .color(TEXT_2),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.parameters_draft.formula)
                    .desired_width(280.0)
                    .hint_text("Ex.: Comprimento * Altura * Espessura · Largura * Altura"),
            );
        });
        ui.horizontal_wrapped(|ui| {
            if secondary_button(ui, "Exportar dicionário (.trazoparams)").clicked() {
                self.export_parameter_dictionary();
            }
            if secondary_button(ui, "Importar dicionário ou Revit (.txt)").clicked() {
                self.import_parameter_dictionary();
            }
            if secondary_button(ui, "Purgar sem uso").clicked() {
                let previous = self.project.clone();
                let count = self.project.parameters.purge_unused();
                self.record_change(previous);
                self.message = format!("{count} parâmetro(s) sem uso removidos.");
            }
        });
    }

    /// Centralized Type Catalog editor: edit type-scoped parameters once to
    /// propagate across every instance on every floor (Phase 5.1).
    fn type_catalog_editor(&mut self, ui: &mut Ui) {
        ui.separator();
        ui.label(
            RichText::new("Catálogo de Tipos (todos os pavimentos)")
                .font(strong(13.0))
                .color(TEXT),
        );
        let type_defs: Vec<ParameterDef> = self
            .project
            .parameters
            .definitions
            .iter()
            .filter(|d| d.scope == ParamScope::Type && d.formula.trim().is_empty())
            .cloned()
            .collect();
        let catalog = self.project.type_catalog();
        if catalog.is_empty() {
            ui.label(
                RichText::new(
                    "Desenhe paredes, esquadrias ou objetos para popular o Catálogo de Tipos.",
                )
                .size(11.5)
                .color(MUTED),
            );
            return;
        }
        let mut commit: Option<(String, String, String)> = None;
        for entry in &catalog {
            let applicable: Vec<&ParameterDef> = type_defs
                .iter()
                .filter(|d| d.applies_to(entry.category))
                .collect();
            egui::Frame::new()
                .fill(PANEL_ALT)
                .stroke(egui::Stroke::new(1.0, BORDER))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&entry.type_key)
                                .font(strong(12.0))
                                .color(TEXT),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} un. · {} pav.",
                                entry.instance_count, entry.floors_count
                            ))
                            .size(11.0)
                            .color(MUTED),
                        );
                    });
                    if applicable.is_empty() {
                        ui.label(
                            RichText::new(
                                "Crie um parâmetro com escopo \"Por tipo\" acima para editar aqui.",
                            )
                            .size(10.5)
                            .color(MUTED),
                        );
                    } else {
                        for def in applicable {
                            let shown = self
                                .project
                                .type_catalog_value(&entry.type_key, &def.guid)
                                .map(|v| v.as_text())
                                .unwrap_or_default();
                            let map_key = (entry.type_key.clone(), def.guid.clone());
                            let buf = self
                                .parameters_draft
                                .type_values
                                .entry(map_key)
                                .or_insert_with(|| shown.clone());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&def.name).size(11.5).color(TEXT_2));
                                let resp = ui.add(
                                    egui::TextEdit::singleline(buf)
                                        .desired_width(140.0)
                                        .hint_text(def.kind.label()),
                                );
                                if resp.lost_focus() && *buf != shown {
                                    commit = Some((
                                        entry.type_key.clone(),
                                        def.name.clone(),
                                        buf.clone(),
                                    ));
                                }
                            });
                        }
                    }
                });
            ui.add_space(3.0);
        }
        if let Some((type_key, param_name, val)) = commit {
            let prev = self.project.clone();
            match self
                .project
                .set_type_catalog_parameter(&type_key, &param_name, &val)
            {
                Ok(n) => {
                    self.record_change(prev);
                    self.parameters_draft.type_values.clear();
                    self.message = format!(
                        "Parâmetro de tipo \"{param_name}\" atualizado em {n} elemento(s) ({type_key})."
                    );
                }
                Err(err) => {
                    self.project = prev;
                    self.message = err;
                    self.parameters_draft.type_values.clear();
                }
            }
        }
    }

    fn export_parameter_dictionary(&mut self) {
        let json = match self.project.parameters.dictionary_json() {
            Ok(json) => json,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Dicionário de parâmetros", &["trazoparams"])
            .set_file_name("parametros.trazoparams")
            .save_file()
        {
            self.message = match std::fs::write(&path, json) {
                Ok(()) => format!("Dicionário salvo em {}", path.display()),
                Err(error) => format!("Não foi possível salvar: {error}"),
            };
        }
    }

    fn import_parameter_dictionary(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Parâmetros", &["trazoparams", "txt", "json"])
            .pick_file()
        else {
            return;
        };
        let content = match std::fs::metadata(&path) {
            Ok(meta) if meta.len() <= 8 * 1024 * 1024 => std::fs::read_to_string(&path),
            Ok(_) => {
                self.message = "Arquivo grande demais (mais de 8 MB).".to_owned();
                return;
            }
            Err(error) => Err(error),
        };
        let dictionary = match content {
            Ok(text) if text.trim_start().starts_with('{') => parse_dictionary(&text),
            Ok(text) => parse_revit_shared_parameters(&text),
            Err(error) => Err(error.to_string()),
        };
        match dictionary {
            Ok(dictionary) => {
                let previous = self.project.clone();
                match self.project.parameters.merge(&dictionary) {
                    Ok(summary) => {
                        self.record_change(previous);
                        self.message = format!(
                            "{} parâmetro(s) adicionados, {} atualizados, {} ignorados.",
                            summary.added, summary.updated, summary.skipped
                        );
                    }
                    Err(error) => {
                        self.project = previous;
                        self.message = error;
                    }
                }
            }
            Err(error) => self.message = error,
        }
    }
}
