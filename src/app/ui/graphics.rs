//! "Gráficos da vista" (T-13): the view range of the active floor, object
//! styles, pens by scale, line patterns and linework on the selection.

use eframe::egui::{self, RichText};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{primary_button, secondary_button};
use crate::domain::graphics::{
    LinePattern, Linework, ObjectStyle, PEN_COUNT, PenUse, SCALE_COLUMNS, StyleCategory, ViewRange,
    column_label,
};

/// What the dialog is typing before it is applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct GraphicsDraft {
    pub range: Option<ViewRange>,
    pub pattern_name: String,
    pub pattern_spec: String,
    pub linework_pattern: Option<String>,
    pub linework_pen: Option<u8>,
}

fn pen_combo(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: u8,
) -> Option<u8> {
    let mut chosen = None;
    egui::ComboBox::from_id_salt(id)
        .width(52.0)
        .selected_text(value.to_string())
        .show_ui(ui, |ui| {
            for pen in 0..=PEN_COUNT as u8 {
                if ui.selectable_label(pen == value, pen.to_string()).clicked() {
                    chosen = Some(pen);
                }
            }
        });
    chosen.filter(|pen| *pen != value)
}

impl FloorPlanApp {
    pub(super) fn graphics_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Graphics {
            return;
        }
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("graphics_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(660.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::Layers,
                    "Gráficos da vista",
                    "Vistas de planta com visibilidade/gráficos (VV), filtros e modelos; intervalo de vista, estilos de objeto, penas, padrões e linework das pranchas.",
                );
                egui::ScrollArea::vertical()
                    .max_height(420.0)
                    .show(ui, |ui| {
                        self.plan_views_section(ui);
                        self.visibility_section(ui);
                        self.filters_section(ui);
                        self.grid_and_trace_section(ui);
                        self.view_range_section(ui);
                        self.object_styles_section(ui);
                        self.pens_section(ui);
                        self.patterns_section(ui);
                        self.linework_section(ui);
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
            self.graphics_draft = GraphicsDraft::default();
        }
    }

    fn view_range_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Intervalo de vista").font(strong(13.0)))
            .default_open(true)
            .show(ui, |ui| {
                let floor = self.project.floors.active_floor_id;
                let current = self.project.graphics.view_range_for(floor);
                let range = self.graphics_draft.range.get_or_insert(current);
                ui.label(
                    RichText::new(
                        "Medidas em metros a partir do piso. Acima do corte sai tracejado (janelas altas, caixa d'água); abaixo do piso, esmaecido.",
                    )
                    .size(11.5)
                    .color(MUTED),
                );
                ui.horizontal_wrapped(|ui| {
                    for (label, value) in [
                        ("Superior", &mut range.top_m),
                        ("Corte", &mut range.cut_m),
                        ("Inferior", &mut range.bottom_m),
                        ("Profundidade", &mut range.depth_m),
                    ] {
                        ui.label(RichText::new(label).size(12.0).color(TEXT_2));
                        ui.add(
                            egui::DragValue::new(value)
                                .speed(0.05)
                                .range(-50.0..=50.0)
                                .fixed_decimals(2),
                        );
                    }
                });
                let draft = *range;
                ui.horizontal(|ui| {
                    if secondary_button(ui, "Aplicar ao pavimento").clicked() {
                        let previous = self.project.clone();
                        match self.project.graphics.set_view_range(floor, draft) {
                            Ok(()) => {
                                self.record_change(previous);
                                self.message = "Intervalo de vista aplicado.".to_owned();
                            }
                            Err(error) => self.message = error,
                        }
                    }
                    if secondary_button(ui, "Padrão (corte 1,20 m)").clicked() {
                        self.graphics_draft.range = Some(ViewRange::default());
                    }
                });
            });
    }

    fn object_styles_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Estilos de objeto").font(strong(13.0)))
            .default_open(false)
            .show(ui, |ui| {
                let patterns: Vec<String> = self
                    .project
                    .graphics
                    .all_patterns()
                    .into_iter()
                    .map(|pattern| pattern.name)
                    .collect();
                egui::Grid::new("object_styles_grid")
                    .striped(true)
                    .num_columns(4)
                    .show(ui, |ui| {
                        for header in ["Categoria", "Corte", "Projeção", "Padrão"] {
                            ui.label(RichText::new(header).font(strong(11.5)).color(TEXT_2));
                        }
                        ui.end_row();
                        for category in StyleCategory::ALL {
                            ui.label(RichText::new(category.label()).size(12.0));
                            let graphics = &self.project.graphics;
                            let cut = graphics.pen_of(category, PenUse::Cut);
                            let projection = graphics.pen_of(category, PenUse::Projection);
                            let style =
                                graphics
                                    .style(category, None)
                                    .cloned()
                                    .unwrap_or(ObjectStyle {
                                        category,
                                        subcategory: None,
                                        cut_pen: None,
                                        projection_pen: None,
                                        pattern: None,
                                        color: None,
                                    });
                            let mut next = None;
                            if let Some(pen) = pen_combo(ui, ("cut", category.key()), cut) {
                                next = Some(ObjectStyle {
                                    cut_pen: Some(pen),
                                    ..style.clone()
                                });
                            }
                            if let Some(pen) =
                                pen_combo(ui, ("projection", category.key()), projection)
                            {
                                next = Some(ObjectStyle {
                                    projection_pen: Some(pen),
                                    ..style.clone()
                                });
                            }
                            let shown = style.pattern.clone().unwrap_or_else(|| "—".to_owned());
                            egui::ComboBox::from_id_salt(("pattern", category.key()))
                                .width(120.0)
                                .selected_text(shown)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(style.pattern.is_none(), "—").clicked()
                                    {
                                        next = Some(ObjectStyle {
                                            pattern: None,
                                            ..style.clone()
                                        });
                                    }
                                    for name in &patterns {
                                        if ui
                                            .selectable_label(
                                                style.pattern.as_deref() == Some(name),
                                                name,
                                            )
                                            .clicked()
                                        {
                                            next = Some(ObjectStyle {
                                                pattern: Some(name.clone()),
                                                ..style.clone()
                                            });
                                        }
                                    }
                                });
                            ui.end_row();
                            if let Some(style) = next {
                                let previous = self.project.clone();
                                match self.project.graphics.set_style(style) {
                                    Ok(()) => {
                                        self.record_change(previous);
                                    }
                                    Err(error) => self.message = error,
                                }
                            }
                        }
                    });
            });
    }

    fn pens_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Penas por escala (mm)").font(strong(13.0)))
            .default_open(false)
            .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "A mesma pena sai mais fina nas escalas menores; a 0 é a linha fina.",
                    )
                    .size(11.5)
                    .color(MUTED),
                );
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    egui::Grid::new("pens_grid")
                        .striped(true)
                        .num_columns(SCALE_COLUMNS.len() + 1)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Pena").font(strong(11.5)));
                            for column in 0..SCALE_COLUMNS.len() {
                                ui.label(RichText::new(column_label(column)).font(strong(11.5)));
                            }
                            ui.end_row();
                            for pen in 1..=PEN_COUNT as u8 {
                                ui.label(pen.to_string());
                                for (column, scale) in SCALE_COLUMNS.iter().enumerate() {
                                    let mut value = self.project.graphics.pens.width(pen, *scale);
                                    let response = ui.add(
                                        egui::DragValue::new(&mut value)
                                            .speed(0.01)
                                            .range(0.05..=10.0)
                                            .fixed_decimals(2),
                                    );
                                    if response.changed()
                                        && self
                                            .project
                                            .graphics
                                            .pens
                                            .set(pen, column, value)
                                            .is_ok()
                                    {
                                        self.mark_edited_outside_history();
                                    }
                                }
                                ui.end_row();
                            }
                        });
                });
            });
    }

    fn patterns_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Padrões de linha").font(strong(13.0)))
            .default_open(false)
            .show(ui, |ui| {
                for pattern in self.project.graphics.all_patterns() {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            egui::vec2(130.0, 18.0),
                            egui::Label::new(RichText::new(&pattern.name).size(12.0)),
                        );
                        ui.label(RichText::new(pattern.spec()).size(11.5).color(TEXT_2));
                    });
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.graphics_draft.pattern_name)
                            .desired_width(110.0)
                            .hint_text("Nome"),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.graphics_draft.pattern_spec)
                            .desired_width(300.0)
                            .hint_text("traço 6; espaço 1; texto AF; espaço 1"),
                    );
                    if secondary_button(ui, "Salvar padrão").clicked() {
                        match LinePattern::parse_spec(
                            &self.graphics_draft.pattern_name,
                            &self.graphics_draft.pattern_spec,
                        ) {
                            Ok(pattern) => {
                                let previous = self.project.clone();
                                match self.project.graphics.save_pattern(pattern) {
                                    Ok(()) => {
                                        self.record_change(previous);
                                        self.message = "Padrão de linha salvo.".to_owned();
                                    }
                                    Err(error) => self.message = error,
                                }
                            }
                            Err(error) => self.message = error,
                        }
                    }
                });
            });
    }

    fn linework_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Linework na seleção").font(strong(13.0)))
            .default_open(false)
            .show(ui, |ui| {
                let selected = self.selected();
                if selected.is_empty() {
                    ui.label(
                        RichText::new("Selecione aberturas, objetos ou desenhos na planta.")
                            .size(11.5)
                            .color(MUTED),
                    );
                    return;
                }
                let patterns: Vec<String> = self
                    .project
                    .graphics
                    .all_patterns()
                    .into_iter()
                    .map(|pattern| pattern.name)
                    .collect();
                let mut apply: Option<Option<bool>> = None;
                ui.horizontal_wrapped(|ui| {
                    let shown = self
                        .graphics_draft
                        .linework_pattern
                        .clone()
                        .unwrap_or_else(|| "padrão da camada".to_owned());
                    egui::ComboBox::from_id_salt("linework_pattern")
                        .width(140.0)
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    self.graphics_draft.linework_pattern.is_none(),
                                    "padrão da camada",
                                )
                                .clicked()
                            {
                                self.graphics_draft.linework_pattern = None;
                            }
                            for name in &patterns {
                                if ui
                                    .selectable_label(
                                        self.graphics_draft.linework_pattern.as_deref()
                                            == Some(name),
                                        name,
                                    )
                                    .clicked()
                                {
                                    self.graphics_draft.linework_pattern = Some(name.clone());
                                }
                            }
                        });
                    let pen = self.graphics_draft.linework_pen.unwrap_or(0);
                    ui.label(RichText::new("Pena").size(12.0));
                    if let Some(chosen) = pen_combo(ui, "linework_pen", pen) {
                        self.graphics_draft.linework_pen = (chosen > 0).then_some(chosen);
                    }
                    if secondary_button(ui, "Aplicar").clicked() {
                        apply = Some(Some(false));
                    }
                    if secondary_button(ui, "Linha invisível").clicked() {
                        apply = Some(Some(true));
                    }
                    if secondary_button(ui, "Limpar").clicked() {
                        apply = Some(None);
                    }
                });
                if let Some(mode) = apply {
                    let previous = self.project.clone();
                    let mut error = None;
                    for element in selected {
                        let result = match mode {
                            None => {
                                self.project.graphics.clear_linework(element);
                                Ok(())
                            }
                            Some(invisible) => self.project.graphics.set_linework(Linework {
                                element,
                                pen: if invisible {
                                    None
                                } else {
                                    self.graphics_draft.linework_pen
                                },
                                pattern: if invisible {
                                    None
                                } else {
                                    self.graphics_draft.linework_pattern.clone()
                                },
                                invisible,
                            }),
                        };
                        if let Err(message) = result {
                            error = Some(message);
                        }
                    }
                    match error {
                        Some(message) => {
                            self.project = previous;
                            self.message = message;
                        }
                        None => {
                            self.record_change(previous);
                            self.message = "Linework aplicado à seleção nas pranchas.".to_owned();
                        }
                    }
                }
            });
    }
}
