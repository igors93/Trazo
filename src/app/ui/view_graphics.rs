//! The plan views, `VV`, filters and view templates sections of the
//! *Gráficos da vista* dialog (T-14).

use eframe::egui::{self, RichText};

use super::super::{FloorPlanApp, theme::*};
use super::widgets::secondary_button;
use crate::domain::graphics::{
    BackgroundGrid, DuplicateMode, FilterOp, FilterRule, GraphicOverride, GraphicsTarget,
    PlanViewKind, StyleCategory, TraceReference, ViewFilter, filters::BUILTIN_PARAMETERS,
};

/// Colours offered for highlighting.
const HIGHLIGHTS: [(&str, [u8; 3]); 5] = [
    ("Azul", [40, 120, 210]),
    ("Laranja", [230, 126, 34]),
    ("Vermelho", [198, 56, 48]),
    ("Verde", [38, 138, 86]),
    ("Cinza", [140, 150, 160]),
];

/// What the views sections are typing.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ViewsDraft {
    pub view_name: String,
    pub template_name: String,
    /// `None`: the active view; `Some(id)`: a template.
    pub template_target: Option<u64>,
    pub filter_name: String,
    pub filter_category: Option<StyleCategory>,
    pub filter_parameter: String,
    pub filter_op: FilterOp,
    pub filter_value: String,
}

impl Default for ViewsDraft {
    fn default() -> Self {
        Self {
            view_name: String::new(),
            template_name: String::new(),
            template_target: None,
            filter_name: String::new(),
            filter_category: Some(StyleCategory::Walls),
            filter_parameter: "Material".to_owned(),
            filter_op: FilterOp::Contains,
            filter_value: "estrutural".to_owned(),
        }
    }
}

impl FloorPlanApp {
    fn vv_target(&self) -> Option<GraphicsTarget> {
        match self.views_draft.template_target {
            Some(id) => Some(GraphicsTarget::Template(id)),
            None => self.project.graphics.active_view.map(GraphicsTarget::View),
        }
    }

    fn apply_graphics_edit(
        &mut self,
        edit: impl FnOnce(&mut crate::domain::model::Project) -> Result<(), String>,
    ) {
        let previous = self.project.clone();
        match edit(&mut self.project) {
            Ok(()) => {
                self.record_change(previous);
            }
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
        }
    }

    pub(super) fn plan_views_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Vistas de planta e modelos").font(strong(13.0)))
            .default_open(true)
            .show(ui, |ui| {
                let views = self.project.graphics.views.clone();
                let templates = self.project.graphics.templates.clone();
                let active = self.project.graphics.active_view;
                for view in &views {
                    ui.horizontal(|ui| {
                        let name = if active == Some(view.id) {
                            format!("● {}", view.name)
                        } else {
                            view.name.clone()
                        };
                        ui.add_sized(
                            egui::vec2(170.0, 18.0),
                            egui::Label::new(RichText::new(name).size(12.0)).truncate(),
                        );
                        let scale = self
                            .project
                            .graphics
                            .effective_view(view.id)
                            .map(|effective| effective.scale.label())
                            .unwrap_or_default();
                        ui.label(RichText::new(scale).size(11.5).color(TEXT_2));
                        let current = view
                            .template_id
                            .and_then(|id| templates.iter().find(|t| t.id == id))
                            .map(|t| t.name.clone())
                            .unwrap_or_else(|| "sem modelo".to_owned());
                        let mut link: Option<Option<u64>> = None;
                        egui::ComboBox::from_id_salt(("view_template", view.id))
                            .width(130.0)
                            .selected_text(RichText::new(current).size(11.5))
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(view.template_id.is_none(), "sem modelo")
                                    .clicked()
                                {
                                    link = Some(None);
                                }
                                for template in &templates {
                                    if ui
                                        .selectable_label(
                                            view.template_id == Some(template.id),
                                            &template.name,
                                        )
                                        .clicked()
                                    {
                                        link = Some(Some(template.id));
                                    }
                                }
                            });
                        if let Some(template) = link {
                            let id = view.id;
                            self.apply_graphics_edit(|project| {
                                project.graphics.set_view_template(id, template)
                            });
                        }
                        if secondary_button(ui, "Ativar").clicked() {
                            match self.activate_plan_view(Some(view.id)) {
                                Ok(message) | Err(message) => self.message = message,
                            }
                        }
                        // T-15: duplicate (DP), dependent views and the ceiling plan.
                        let id = view.id;
                        if secondary_button(ui, "Duplicar")
                            .on_hover_text("Cópia sem cotas e notas (DP)")
                            .clicked()
                        {
                            self.apply_graphics_edit(|project| {
                                project
                                    .graphics
                                    .duplicate_view(id, DuplicateMode::Plain, None)
                                    .map(|_| ())
                            });
                        }
                        if view.parent.is_none()
                            && secondary_button(ui, "Dependente")
                                .on_hover_text("Recorte que segue os gráficos desta vista")
                                .clicked()
                        {
                            self.apply_graphics_edit(|project| {
                                project
                                    .graphics
                                    .duplicate_view(id, DuplicateMode::Dependent, None)
                                    .map(|_| ())
                            });
                        }
                        let ceiling = view.kind == PlanViewKind::CeilingPlan;
                        if secondary_button(ui, if ceiling { "Forro" } else { "Planta" })
                            .on_hover_text("Alternar entre planta baixa e forro refletido")
                            .clicked()
                        {
                            let kind = if ceiling {
                                PlanViewKind::FloorPlan
                            } else {
                                PlanViewKind::CeilingPlan
                            };
                            self.apply_graphics_edit(|project| {
                                project.graphics.set_view_kind(id, kind)
                            });
                        }
                        if secondary_button(ui, "Remover").clicked() {
                            let id = view.id;
                            self.apply_graphics_edit(|project| {
                                project.graphics.remove_view(id);
                                Ok(())
                            });
                        }
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.views_draft.view_name)
                            .desired_width(160.0)
                            .hint_text("Nome da nova vista"),
                    );
                    if secondary_button(ui, "Criar vista do pavimento").clicked() {
                        let name = self.views_draft.view_name.clone();
                        let floor = self.project.floors.active_floor_id;
                        let scale = self.project.sheet.scale;
                        let previous = self.project.clone();
                        match self.project.graphics.add_view(&name, floor, scale) {
                            Ok(id) => {
                                self.record_change(previous);
                                self.views_draft.view_name.clear();
                                let _ = self.activate_plan_view(Some(id));
                            }
                            Err(error) => self.message = error,
                        }
                    }
                });
                if let Some(active) = active {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.views_draft.template_name)
                                .desired_width(160.0)
                                .hint_text("Nome do modelo"),
                        );
                        if secondary_button(ui, "Modelo a partir da vista ativa").clicked() {
                            let name = self.views_draft.template_name.clone();
                            self.apply_graphics_edit(|project| {
                                let id = project.graphics.template_from_view(active, &name)?;
                                project.graphics.set_view_template(active, Some(id))
                            });
                            self.views_draft.template_name.clear();
                        }
                    });
                }
            });
    }

    pub(super) fn visibility_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Visibilidade/gráficos (VV)").font(strong(13.0)))
            .default_open(false)
            .show(ui, |ui| {
                let templates = self.project.graphics.templates.clone();
                let target_label = match self.views_draft.template_target {
                    Some(id) => templates
                        .iter()
                        .find(|t| t.id == id)
                        .map(|t| format!("Modelo: {}", t.name))
                        .unwrap_or_else(|| "Vista ativa".to_owned()),
                    None => "Vista ativa".to_owned(),
                };
                egui::ComboBox::from_id_salt("vv_target")
                    .width(220.0)
                    .selected_text(target_label)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                self.views_draft.template_target.is_none(),
                                "Vista ativa",
                            )
                            .clicked()
                        {
                            self.views_draft.template_target = None;
                        }
                        for template in &templates {
                            if ui
                                .selectable_label(
                                    self.views_draft.template_target == Some(template.id),
                                    format!("Modelo: {}", template.name),
                                )
                                .clicked()
                            {
                                self.views_draft.template_target = Some(template.id);
                            }
                        }
                    });
                let Some(target) = self.vv_target() else {
                    ui.label(
                        RichText::new(
                            "Crie e ative uma vista de planta para ajustar a visibilidade.",
                        )
                        .size(11.5)
                        .color(MUTED),
                    );
                    return;
                };
                let visibility = match target {
                    GraphicsTarget::View(id) => self
                        .project
                        .graphics
                        .view(id)
                        .map(|view| view.visibility.clone()),
                    GraphicsTarget::Template(id) => self
                        .project
                        .graphics
                        .template(id)
                        .map(|template| template.visibility.clone()),
                }
                .unwrap_or_default();
                egui::Grid::new("vv_grid")
                    .striped(true)
                    .num_columns(4)
                    .show(ui, |ui| {
                        for header in ["Categoria", "Visível", "Meio-tom", "Cor"] {
                            ui.label(RichText::new(header).font(strong(11.5)).color(TEXT_2));
                        }
                        ui.end_row();
                        for category in StyleCategory::ALL {
                            let entry = visibility.category(category);
                            let mut shown = entry.is_none_or(|entry| entry.visible);
                            let graphics = entry
                                .map(|entry| entry.graphics.clone())
                                .unwrap_or_default();
                            let mut halftone = graphics.halftone;
                            ui.label(RichText::new(category.label()).size(12.0));
                            let mut next: Option<(bool, GraphicOverride)> = None;
                            if ui.checkbox(&mut shown, "").changed() {
                                next = Some((shown, graphics.clone()));
                            }
                            if ui.checkbox(&mut halftone, "").changed() {
                                next = Some((
                                    shown,
                                    GraphicOverride {
                                        halftone,
                                        ..graphics.clone()
                                    },
                                ));
                            }
                            let current = graphics
                                .color
                                .and_then(|color| HIGHLIGHTS.iter().find(|(_, c)| *c == color))
                                .map(|(name, _)| *name)
                                .unwrap_or("—");
                            egui::ComboBox::from_id_salt(("vv_color", category.key()))
                                .width(80.0)
                                .selected_text(current)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(graphics.color.is_none(), "—").clicked()
                                    {
                                        next = Some((
                                            shown,
                                            GraphicOverride {
                                                color: None,
                                                ..graphics.clone()
                                            },
                                        ));
                                    }
                                    for (name, color) in HIGHLIGHTS {
                                        if ui
                                            .selectable_label(graphics.color == Some(color), name)
                                            .clicked()
                                        {
                                            next = Some((
                                                shown,
                                                GraphicOverride {
                                                    color: Some(color),
                                                    ..graphics.clone()
                                                },
                                            ));
                                        }
                                    }
                                });
                            ui.end_row();
                            if let Some((visible, graphics)) = next {
                                self.apply_graphics_edit(|project| {
                                    project
                                        .graphics
                                        .set_category_graphics(target, category, visible, graphics)
                                });
                            }
                        }
                    });
                if matches!(target, GraphicsTarget::View(_)) {
                    ui.horizontal_wrapped(|ui| {
                        if secondary_button(ui, "Ocultar seleção nesta vista").clicked() {
                            self.hide_selection_in_view();
                        }
                        if secondary_button(ui, "Mostrar seleção nesta vista").clicked() {
                            self.unhide_selection();
                        }
                    });
                }
            });
    }

    pub(super) fn filters_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Filtros de vista").font(strong(13.0)))
            .default_open(false)
            .show(ui, |ui| {
                let target = self.vv_target();
                let filters = self.project.graphics.filters.clone();
                for filter in &filters {
                    ui.horizontal_wrapped(|ui| {
                        let rules: Vec<String> = filter
                            .rules
                            .iter()
                            .map(|rule| {
                                format!("{} {} {}", rule.parameter, rule.op.label(), rule.value)
                            })
                            .collect();
                        ui.label(RichText::new(&filter.name).font(strong(12.0)));
                        ui.label(RichText::new(rules.join(" e ")).size(11.5).color(TEXT_2));
                        let Some(target) = target else {
                            return;
                        };
                        let id = filter.id;
                        let mut usage: Option<Option<(bool, GraphicOverride)>> = None;
                        if secondary_button(ui, "Ocultar").clicked() {
                            usage = Some(Some((false, GraphicOverride::default())));
                        }
                        if secondary_button(ui, "Azul").clicked() {
                            usage = Some(Some((
                                true,
                                GraphicOverride {
                                    color: Some(HIGHLIGHTS[0].1),
                                    ..GraphicOverride::default()
                                },
                            )));
                        }
                        if secondary_button(ui, "Laranja").clicked() {
                            usage = Some(Some((
                                true,
                                GraphicOverride {
                                    color: Some(HIGHLIGHTS[1].1),
                                    ..GraphicOverride::default()
                                },
                            )));
                        }
                        if secondary_button(ui, "Meio-tom").clicked() {
                            usage = Some(Some((
                                true,
                                GraphicOverride {
                                    halftone: true,
                                    ..GraphicOverride::default()
                                },
                            )));
                        }
                        if secondary_button(ui, "Tirar").clicked() {
                            usage = Some(None);
                        }
                        if secondary_button(ui, "Excluir").clicked() {
                            self.apply_graphics_edit(|project| {
                                project.graphics.remove_filter(id);
                                Ok(())
                            });
                        }
                        if let Some(usage) = usage {
                            self.apply_graphics_edit(|project| {
                                project.graphics.set_filter_use(target, id, usage)
                            });
                        }
                    });
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.views_draft.filter_name)
                            .desired_width(130.0)
                            .hint_text("Nome do filtro"),
                    );
                    let category_label = self
                        .views_draft
                        .filter_category
                        .map(|c| c.label())
                        .unwrap_or("Todas");
                    egui::ComboBox::from_id_salt("filter_category")
                        .width(110.0)
                        .selected_text(category_label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    self.views_draft.filter_category.is_none(),
                                    "Todas",
                                )
                                .clicked()
                            {
                                self.views_draft.filter_category = None;
                            }
                            for category in StyleCategory::ALL {
                                if ui
                                    .selectable_label(
                                        self.views_draft.filter_category == Some(category),
                                        category.label(),
                                    )
                                    .clicked()
                                {
                                    self.views_draft.filter_category = Some(category);
                                }
                            }
                        });
                    egui::ComboBox::from_id_salt("filter_parameter")
                        .width(110.0)
                        .selected_text(self.views_draft.filter_parameter.clone())
                        .show_ui(ui, |ui| {
                            for name in BUILTIN_PARAMETERS {
                                if ui
                                    .selectable_label(
                                        self.views_draft.filter_parameter == name,
                                        name,
                                    )
                                    .clicked()
                                {
                                    self.views_draft.filter_parameter = name.to_owned();
                                }
                            }
                        });
                    egui::ComboBox::from_id_salt("filter_op")
                        .width(120.0)
                        .selected_text(self.views_draft.filter_op.label())
                        .show_ui(ui, |ui| {
                            for op in FilterOp::ALL {
                                if ui
                                    .selectable_label(self.views_draft.filter_op == op, op.label())
                                    .clicked()
                                {
                                    self.views_draft.filter_op = op;
                                }
                            }
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut self.views_draft.filter_value)
                            .desired_width(90.0)
                            .hint_text("valor"),
                    );
                    if secondary_button(ui, "Criar filtro").clicked() {
                        let draft = self.views_draft.clone();
                        self.apply_graphics_edit(|project| {
                            project
                                .graphics
                                .add_filter(ViewFilter {
                                    id: 0,
                                    name: draft.filter_name.clone(),
                                    categories: draft.filter_category.into_iter().collect(),
                                    rules: vec![FilterRule {
                                        parameter: draft.filter_parameter.clone(),
                                        op: draft.filter_op,
                                        value: draft.filter_value.clone(),
                                    }],
                                })
                                .map(|_| ())
                        });
                    }
                });
            });
    }

    /// The background grid and trace & reference (T-15).
    pub(super) fn grid_and_trace_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Grade e referência").font(strong(13.0)))
            .default_open(false)
            .show(ui, |ui| {
                let mut grid = self.project.graphics.grid;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Grade").size(12.0).color(TEXT_2));
                    ui.add(
                        egui::DragValue::new(&mut grid.spacing_m)
                            .speed(0.05)
                            .range(0.05..=100.0)
                            .suffix(" m"),
                    );
                    ui.add(
                        egui::DragValue::new(&mut grid.divisions)
                            .range(1..=20)
                            .suffix(" div."),
                    );
                    ui.add(
                        egui::DragValue::new(&mut grid.angle_deg)
                            .speed(1.0)
                            .range(-180.0..=180.0)
                            .suffix("°"),
                    );
                    if secondary_button(ui, "Padrão").clicked() {
                        grid = BackgroundGrid::default();
                    }
                });
                if grid != self.project.graphics.grid && grid.validate().is_ok() {
                    self.project.graphics.grid = grid;
                    self.mark_edited_outside_history();
                }
                let floors: Vec<(u64, String)> = self
                    .project
                    .floors
                    .levels
                    .iter()
                    .map(|level| (level.id, level.name.clone()))
                    .collect();
                if floors.is_empty() {
                    ui.label(
                        RichText::new("Referência de outro pavimento: crie pavimentos primeiro.")
                            .size(11.5)
                            .color(MUTED),
                    );
                    return;
                }
                let current = self.project.graphics.trace;
                let mut next = current;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Referência").size(12.0).color(TEXT_2));
                    let label = current
                        .and_then(|trace| floors.iter().find(|(id, _)| *id == trace.floor_id))
                        .map(|(_, name)| name.clone())
                        .unwrap_or_else(|| "nenhuma".to_owned());
                    egui::ComboBox::from_id_salt("trace_floor")
                        .width(130.0)
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(current.is_none(), "nenhuma").clicked() {
                                next = None;
                            }
                            for (id, name) in &floors {
                                if ui
                                    .selectable_label(
                                        current.is_some_and(|t| t.floor_id == *id),
                                        name,
                                    )
                                    .clicked()
                                {
                                    next = Some(TraceReference {
                                        floor_id: *id,
                                        color: current.map(|t| t.color).unwrap_or([214, 120, 40]),
                                        offset: current.map(|t| t.offset).unwrap_or_default(),
                                        rotation_deg: current
                                            .map(|t| t.rotation_deg)
                                            .unwrap_or(0.0),
                                    });
                                }
                            }
                        });
                    if let Some(trace) = &mut next {
                        ui.add(
                            egui::DragValue::new(&mut trace.offset.x)
                                .speed(0.05)
                                .prefix("dx "),
                        );
                        ui.add(
                            egui::DragValue::new(&mut trace.offset.y)
                                .speed(0.05)
                                .prefix("dy "),
                        );
                        ui.add(
                            egui::DragValue::new(&mut trace.rotation_deg)
                                .speed(1.0)
                                .suffix("°"),
                        );
                    }
                });
                if next != current && self.project.set_trace(next).is_ok() {
                    self.mark_edited_outside_history();
                }
            });
    }
}
