use eframe::egui::{self, RichText};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::widgets::FixedWidth;
use crate::domain::schedules::{active_schedules, schedules_csv};

impl FloorPlanApp {
    pub(super) fn schedules_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Schedules {
            return;
        }
        let mut open = true;
        let mut changed = false;

        egui::Window::new("Quadros de Áreas, Esquadrias, Ambientes e Materiais")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(640.0)
            .default_height(520.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Configure quais quadros técnicos serão exibidos e incluídos na prancha exportada.",
                    )
                    .font(regular(12.0))
                    .color(TEXT_2),
                );
                ui.add_space(6.0);

                ui.horizontal_wrapped(|ui| {
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.show_area_schedule,
                            "Quadro de áreas",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.show_rooms_schedule,
                            "Quadro de ambientes",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.show_openings_schedule,
                            "Quadro de esquadrias",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.show_materials_schedule,
                            "Quadro de materiais",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.show_quantities_schedule,
                            "Quadro de quantitativos",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.show_layer_takeoff_schedule,
                            "Materiais por camada (m²/m³)",
                        )
                        .changed();
                });

                ui.horizontal_wrapped(|ui| {
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.show_perimeter,
                            "Coluna perímetro",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.project.schedules.show_sill, "Coluna peitoril")
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.show_occupancy,
                            "Taxa de ocupação",
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.project.schedules.include_on_sheet,
                            "Incluir na prancha (SVG/PDF)",
                        )
                        .changed();
                });

                ui.horizontal(|ui| {
                    ui.label("Perda estimada de blocos (%):");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.project.schedules.waste_percent)
                                .range(0.0..=50.0)
                                .speed(0.5)
                                .suffix("%"),
                        )
                        .changed();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Exportar quadros (CSV)...").clicked() {
                            self.export_configured_schedules_csv();
                        }
                    });
                });

                ui.separator();
                self.custom_schedules_section(ui);
                ui.separator();

                let tables = active_schedules(&self.project, &self.project.schedules);
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        if tables.is_empty() {
                            ui.label(
                                RichText::new("Nenhum quadro ativo para o projeto atual.")
                                    .color(MUTED),
                            );
                        }
                        for (idx, table) in tables.iter().enumerate() {
                            ui.label(RichText::new(&table.title).font(strong(13.0)).color(TEXT));
                            egui::Grid::new(format!("schedule_table_{idx}"))
                                .striped(true)
                                .min_col_width(90.0)
                                .spacing([12.0, 4.0])
                                .show(ui, |ui| {
                                    for h in &table.headers {
                                        ui.label(RichText::new(h).font(strong(11.5)).color(TEXT_2));
                                    }
                                    ui.end_row();
                                    for row in &table.rows {
                                        for cell in row {
                                            ui.label(RichText::new(cell).font(regular(11.5)));
                                        }
                                        ui.end_row();
                                    }
                                    if let Some(footer) = &table.footer {
                                        for cell in footer {
                                            ui.label(RichText::new(cell).font(strong(11.5)));
                                        }
                                        ui.end_row();
                                    }
                                });
                            ui.add_space(10.0);
                        }
                    });
            });

        if changed {
            self.mark_edited_outside_history();
        }
        if !open {
            self.active_doc_dialog = DocDialog::None;
        }
    }

    fn export_configured_schedules_csv(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Planilha CSV", &["csv"])
            .set_file_name("quadros.csv")
            .save_file()
        else {
            return;
        };
        let csv = schedules_csv(&self.project, &self.project.schedules);
        match std::fs::write(&path, format!("\u{FEFF}{csv}")) {
            Ok(()) => self.message = format!("Quadros exportados em {}", path.display()),
            Err(error) => self.message = format!("Erro ao exportar quadros: {error}"),
        }
    }

    /// The configurable schedules (T-18): create from a short line, put on
    /// the sheet, export to .xlsx, .ods or .odt, fill an .odt template.
    fn custom_schedules_section(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("Tabelas configuráveis")
                .font(strong(13.0))
                .color(TEXT),
        );
        let edit_sched_id = egui::Id::unique("trazo_bidi_schedule_id");
        let edit_cell_id = egui::Id::unique("trazo_bidi_cell_draft");
        let mut active_edit_id: Option<u64> = ui.ctx().data(|d| d.get_temp(edit_sched_id));
        let mut cell_draft: Option<(u64, usize, usize, String)> =
            ui.ctx().data(|d| d.get_temp(edit_cell_id));
        let mut commit_edit: Option<(crate::domain::element::Element, String, String)> = None;

        let schedules = self.project.schedules.custom.clone();
        for schedule in &schedules {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&schedule.name).font(strong(12.0)));
                let headings: Vec<&str> = schedule.fields.iter().map(|f| f.heading()).collect();
                ui.label(
                    RichText::new(headings.join(" · "))
                        .font(regular(11.5))
                        .color(TEXT_2),
                );
                let mut on_sheet = schedule.on_sheet;
                if ui.checkbox(&mut on_sheet, "Na prancha").changed()
                    && let Some(entry) = self
                        .project
                        .schedules
                        .custom
                        .iter_mut()
                        .find(|s| s.id == schedule.id)
                {
                    entry.on_sheet = on_sheet;
                    self.mark_edited_outside_history();
                }
                let is_editing = active_edit_id == Some(schedule.id);
                if ui
                    .small_button(if is_editing {
                        "Fechar edição"
                    } else {
                        "Editar células"
                    })
                    .clicked()
                {
                    active_edit_id = if is_editing { None } else { Some(schedule.id) };
                    cell_draft = None;
                }
                for format in ["xlsx", "ods", "odt"] {
                    if ui.small_button(format.to_uppercase()).clicked() {
                        self.export_custom_schedule(schedule.id, format);
                    }
                }
                if ui.small_button("Remover").clicked() {
                    let previous = self.project.clone();
                    self.project.remove_schedule(schedule.id);
                    self.record_change(previous);
                    if active_edit_id == Some(schedule.id) {
                        active_edit_id = None;
                    }
                }
            });

            if active_edit_id == Some(schedule.id) {
                let res = self.project.compute_schedule(schedule);
                ui.label(
                    RichText::new(
                        "Edição bidirecional: altere uma célula editável e pressione Enter para atualizar o elemento no modelo.",
                    )
                    .size(11.0)
                    .color(MUTED),
                );
                egui::Grid::new(("bidi_sched_grid", schedule.id))
                    .striped(true)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        for h in &res.headers {
                            ui.label(RichText::new(h).font(strong(11.5)).color(TEXT_2));
                        }
                        ui.end_row();
                        for (row_idx, row) in res.rows.iter().enumerate() {
                            let Some(&el) = res.elements.get(row_idx) else {
                                continue;
                            };
                            for (col_idx, cell) in row.iter().enumerate() {
                                let field = schedule.fields.get(col_idx);
                                let editable = field.is_some_and(|f| {
                                    self.project.is_schedule_field_editable(el, f)
                                });
                                if editable
                                    && let Some(crate::domain::schedules::custom::ScheduleField::Parameter {
                                        name: param_name,
                                        ..
                                    }) = field
                                {
                                    let mut text = match &cell_draft {
                                        Some((sid, r, c, val))
                                            if *sid == schedule.id
                                                && *r == row_idx
                                                && *c == col_idx =>
                                        {
                                            val.clone()
                                        }
                                        _ => match cell {
                                            crate::domain::schedules::custom::Cell::Empty => {
                                                String::new()
                                            }
                                            other => other.display(),
                                        },
                                    };
                                    // Fixed: the grid kept it as narrow as the column heading.
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut text).fixed_width(110.0),
                                    );
                                    if resp.changed() {
                                        cell_draft =
                                            Some((schedule.id, row_idx, col_idx, text.clone()));
                                    }
                                    let submitted = resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if submitted {
                                        commit_edit = Some((el, param_name.clone(), text));
                                        cell_draft = None;
                                    }
                                } else {
                                    ui.label(RichText::new(cell.display()).size(11.5).color(TEXT_2));
                                }
                            }
                            ui.end_row();
                        }
                    });
                ui.add_space(6.0);
            }
        }

        ui.ctx().data_mut(|d| {
            d.insert_temp(edit_sched_id, active_edit_id);
            d.insert_temp(edit_cell_id, cell_draft);
        });
        if let Some((el, param_name, new_val)) = commit_edit {
            let previous = self.project.clone();
            match self.project.edit_schedule_cell(el, &param_name, &new_val) {
                Ok(()) => {
                    self.record_change(previous);
                    self.message =
                        format!("Célula '{param_name}' atualizada no modelo para '{new_val}'.");
                }
                Err(error) => {
                    self.project = previous;
                    self.message = error;
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.schedules_draft.name)
                    .desired_width(110.0)
                    .hint_text("Nome"),
            );
            let label = self
                .schedules_draft
                .category
                .map(|c| c.label())
                .unwrap_or("Todas");
            egui::ComboBox::from_id_salt("custom_schedule_category")
                .width(110.0)
                .selected_text(label)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.schedules_draft.category.is_none(), "Todas")
                        .clicked()
                    {
                        self.schedules_draft.category = None;
                    }
                    for category in crate::domain::graphics::StyleCategory::ALL {
                        if ui
                            .selectable_label(
                                self.schedules_draft.category == Some(category),
                                category.label(),
                            )
                            .clicked()
                        {
                            self.schedules_draft.category = Some(category);
                        }
                    }
                });
            ui.add(
                egui::TextEdit::singleline(&mut self.schedules_draft.fields)
                    .desired_width(300.0)
                    .hint_text("Nome; Área; Pintura = Perímetro * PéDireito"),
            );
            if ui.button("Criar tabela").clicked() {
                self.create_custom_schedule();
            }
            if ui.button("Preencher modelo .odt").clicked() {
                self.fill_odt_template_dialog();
            }
        });
    }

    fn create_custom_schedule(&mut self) {
        use crate::domain::schedules::custom::{CustomSchedule, ScheduleField};
        let fields: Vec<ScheduleField> = self
            .schedules_draft
            .fields
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| match part.split_once('=') {
                Some((heading, expression)) => ScheduleField::Formula {
                    heading: heading.trim().to_owned(),
                    expression: expression.trim().to_owned(),
                },
                None => ScheduleField::Parameter {
                    name: part.to_owned(),
                    heading: None,
                },
            })
            .collect();
        let schedule = CustomSchedule {
            id: 0,
            name: self.schedules_draft.name.clone(),
            categories: self.schedules_draft.category.into_iter().collect(),
            fields,
            filters: Vec::new(),
            sort: Vec::new(),
            group_by: None,
            totals: true,
            on_sheet: false,
        };
        let previous = self.project.clone();
        match self.project.add_schedule(schedule) {
            Ok(_) => {
                self.record_change(previous);
                self.schedules_draft = SchedulesDraft::default();
            }
            Err(error) => self.message = error,
        }
    }

    fn export_custom_schedule(&mut self, id: u64, format: &str) {
        let Some(schedule) = self
            .project
            .schedules
            .custom
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            return;
        };
        let result = self.project.compute_schedule(&schedule);
        let bytes = match format {
            "xlsx" => crate::io::office::schedule_xlsx(&result),
            "ods" => crate::io::office::schedule_ods(&result),
            _ => crate::io::office::odt_document(&self.project.name, &[], &[result]),
        };
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(format, &[format])
            .set_file_name(format!("{}.{format}", schedule.name))
            .save_file()
        {
            self.message = match std::fs::write(&path, bytes) {
                Ok(()) => format!("Tabela exportada em {}", path.display()),
                Err(error) => format!("Erro ao exportar: {error}"),
            };
        }
    }

    fn fill_odt_template_dialog(&mut self) {
        let Some(template) = rfd::FileDialog::new()
            .add_filter("Modelo LibreOffice", &["odt"])
            .pick_file()
        else {
            return;
        };
        let bytes = match std::fs::metadata(&template) {
            Ok(meta) if meta.len() <= 32 * 1024 * 1024 => {
                std::fs::read(&template).map_err(|e| e.to_string())
            }
            Ok(_) => Err("Modelo grande demais (mais de 32 MB).".to_owned()),
            Err(error) => Err(error.to_string()),
        };
        let filled = bytes.and_then(|bytes| {
            crate::io::office::fill_odt_template(
                &bytes,
                &crate::app::mcp_tools::template_values(&self.project),
            )
        });
        match filled {
            Ok((document, missing)) => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Documento", &["odt"])
                    .set_file_name("documento.odt")
                    .save_file()
                {
                    self.message = match std::fs::write(&path, document) {
                        Ok(()) if missing.is_empty() => {
                            format!("Documento gerado em {}", path.display())
                        }
                        Ok(()) => format!(
                            "Documento gerado em {}; sem valor: {}",
                            path.display(),
                            missing.join(", ")
                        ),
                        Err(error) => format!("Erro ao gravar: {error}"),
                    };
                }
            }
            Err(error) => self.message = error,
        }
    }
}

/// What the configurable schedules section is typing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct SchedulesDraft {
    pub name: String,
    pub category: Option<crate::domain::graphics::StyleCategory>,
    pub fields: String,
}
