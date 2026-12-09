//! BIM Classification Manager dialog & Inspector classification section (T-43).

use eframe::egui::{self, RichText, Ui};

use super::super::{DocDialog, FloorPlanApp, Selection, theme::*};
use super::widgets::{primary_button, property_label, secondary_button, section};
use crate::domain::classification::{
    AssignmentOrigin, ClassificationSystem, ClassificationTarget, IdsApplicability, IdsRequirement,
    IdsRule, NBR_15965_TABLES, PerformanceSpec, parse_classification_csv,
    parse_classification_xlsx,
};
use crate::domain::graphics::StyleCategory;
use crate::domain::guid::Guid;
use crate::domain::schedules::custom::{Cell, ScheduleResult};
use crate::domain::verdict::Light;

fn decimal(value: f64, places: usize) -> String {
    format!("{value:.places$}").replace('.', ",")
}

impl FloorPlanApp {
    /// Inspector section showing the selected element's BIM classification codes
    /// (inherited from its type or overridden on this element GUID).
    pub(super) fn classification_inspector_section(&mut self, ui: &mut Ui, selected: Selection) {
        let active = self.project.classification.active_system;
        let all = self.project.all_element_classifications(selected);
        let type_key = self.project.element_type_key(selected);
        let mut open_dialog = false;
        let mut assign_code: Option<(ClassificationSystem, String)> = None;
        let existing_perf = self
            .project
            .element_performance(selected)
            .cloned()
            .unwrap_or_default();
        let mut edited_perf: Option<PerformanceSpec> = None;

        section(
            ui,
            "bim_classification",
            "Classificação & Desempenho BIM",
            |ui| {
                if all.is_empty() {
                    ui.label(
                        RichText::new(format!("Sem código em {}", active.label()))
                            .size(11.5)
                            .color(MUTED),
                    );
                } else {
                    egui::Grid::new("inspector_cls_grid")
                        .num_columns(2)
                        .spacing([8.0, 4.0])
                        .show(ui, |ui| {
                            for a in &all {
                                property_label(ui, a.system.label());
                                let scope_badge = match &a.target {
                                    ClassificationTarget::Type { .. } => "tipo",
                                    ClassificationTarget::Element { .. } => "inst.",
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {} ({scope_badge})",
                                        a.code, a.title
                                    ))
                                    .size(11.5),
                                );
                                ui.end_row();
                            }
                        });
                }

                let catalog = self.project.classification.catalog_entries(active);
                if !catalog.is_empty() {
                    let current_code = self
                        .project
                        .element_classification(selected, active)
                        .map(|a| format!("{} — {}", a.code, a.title))
                        .unwrap_or_else(|| format!("Escolher código ({})", active.label()));
                    ui.add_space(4.0);
                    egui::ComboBox::from_id_salt(("insp_cls_pick", selected.id(), active.key()))
                        .width(210.0)
                        .selected_text(current_code)
                        .show_ui(ui, |ui| {
                            for entry in catalog.iter().take(60) {
                                let label = format!("{} — {}", entry.code, entry.title);
                                if ui.selectable_label(false, label).clicked() {
                                    assign_code = Some((active, entry.code.clone()));
                                }
                            }
                        });
                }

                // Constructive performance tags (Fire / Thermal U / Acoustic dB — Phase 5.3)
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Desempenho construtivo (NBR 15575)")
                        .font(strong(11.0))
                        .color(TEXT_2),
                );
                let mut draft = existing_perf.clone();
                let mut perf_changed = false;
                egui::Grid::new(("insp_perf_grid", selected.id()))
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        property_label(ui, "Fogo (TRRF)");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut draft.fire_rating)
                                    .hint_text("ex: TRRF 60 min")
                                    .desired_width(120.0),
                            )
                            .changed()
                        {
                            perf_changed = true;
                        }
                        ui.end_row();

                        property_label(ui, "Térmico U");
                        let mut u_val = draft.thermal_u_w_m2k.unwrap_or(0.0);
                        if ui
                            .add(
                                egui::DragValue::new(&mut u_val)
                                    .speed(0.05)
                                    .range(0.0..=15.0)
                                    .suffix(" W/m²K"),
                            )
                            .changed()
                        {
                            draft.thermal_u_w_m2k = (u_val > 0.0).then_some(u_val);
                            perf_changed = true;
                        }
                        ui.end_row();

                        property_label(ui, "Acústico");
                        let mut db_val = draft.acoustic_db.unwrap_or(0.0);
                        if ui
                            .add(
                                egui::DragValue::new(&mut db_val)
                                    .speed(1.0)
                                    .range(0.0..=90.0)
                                    .suffix(" dB"),
                            )
                            .changed()
                        {
                            draft.acoustic_db = (db_val > 0.0).then_some(db_val);
                            perf_changed = true;
                        }
                        ui.end_row();
                    });
                if perf_changed {
                    edited_perf = Some(draft);
                }

                ui.add_space(4.0);
                if secondary_button(ui, "Gerenciar classificações e IDS...").clicked() {
                    open_dialog = true;
                }
            },
        );

        if let Some(spec) = edited_perf {
            let previous = self.project.clone();
            let target = match type_key.clone() {
                Some(tk) => ClassificationTarget::Type { type_key: tk },
                None => {
                    self.project.ensure_all_guids();
                    let guid = self
                        .project
                        .guids
                        .element_guid(selected.id())
                        .map(Guid::to_uuid_string)
                        .unwrap_or_default();
                    ClassificationTarget::Element {
                        element: selected,
                        element_guid: guid,
                    }
                }
            };
            self.project.classification.set_performance(target, spec);
            self.record_change(previous);
        }

        if let Some((sys, code)) = assign_code {
            let previous = self.project.clone();
            let target = match type_key {
                Some(tk) => ClassificationTarget::Type { type_key: tk },
                None => {
                    self.project.ensure_all_guids();
                    let guid = self
                        .project
                        .guids
                        .element_guid(selected.id())
                        .map(Guid::to_uuid_string)
                        .unwrap_or_default();
                    ClassificationTarget::Element {
                        element: selected,
                        element_guid: guid,
                    }
                }
            };
            match self.project.classification.assign(
                target,
                sys,
                &code,
                None,
                AssignmentOrigin::Manual,
                None,
            ) {
                Ok(_) => {
                    self.record_change(previous);
                }
                Err(error) => {
                    self.project = previous;
                    self.message = error;
                }
            }
        }
        if open_dialog {
            self.active_doc_dialog = DocDialog::Classification;
        }
    }

    /// Full BIM Classification Manager window (ABNT NBR 15965, Uniclass, OmniClass,
    /// UniFormat, MasterFormat, COBie 2.4, imported SINAPI/TCPO, completeness check,
    /// human-reviewed AI/heuristic proposals and budget cross-reference).
    pub(super) fn classification_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Classification {
            return;
        }
        let mut open = true;
        let tab_id = egui::Id::unique("trazo_cls_tab");
        let search_id = egui::Id::unique("trazo_cls_search");
        let table_id = egui::Id::unique("trazo_cls_nbr_table");
        let mut tab: u8 = ctx.data(|d| d.get_temp(tab_id)).unwrap_or(0);
        let mut search: String = ctx.data(|d| d.get_temp(search_id)).unwrap_or_default();
        let mut nbr_table: String = ctx.data(|d| d.get_temp(table_id)).unwrap_or_default();

        let active = self.project.classification.active_system;
        let check = self.project.classification_check(active);
        let bridge = self.project.classification_takeoff_bridge(active);
        let ids_rules = self.project.effective_ids_rules();
        let ids_report = self.project.run_ids_audit(&ids_rules);

        let mut new_system: Option<ClassificationSystem> = None;
        let mut do_suggest = false;
        let mut do_import_table = false;
        let mut do_export_kind: Option<&'static str> = None;
        let mut review_action: Option<(u64, bool)> = None;
        let mut approve_all_pending = false;
        let mut manual_assign: Option<(String, String)> = None;
        let mut remove_guid: Option<String> = None;
        let mut updated_ids_rules: Option<Vec<IdsRule>> = None;

        let ids_new_name_id = egui::Id::unique("trazo_ids_new_name");
        let ids_new_param_id = egui::Id::unique("trazo_ids_new_param");
        let ids_only_failed_id = egui::Id::unique("trazo_ids_only_failed");
        let mut ids_new_name: String = ctx
            .data(|d| d.get_temp(ids_new_name_id))
            .unwrap_or_default();
        let mut ids_new_param: String = ctx
            .data(|d| d.get_temp(ids_new_param_id))
            .unwrap_or_default();
        let mut ids_only_failed: bool =
            ctx.data(|d| d.get_temp(ids_only_failed_id)).unwrap_or(true);

        egui::Window::new("Classificação BIM · NBR 15965, Uniclass, OmniClass, COBie e SINAPI")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(820.0)
            .default_height(590.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Classifique os tipos e elementos do modelo com códigos padronizados (GUID), confira a completude, revise propostas sugeridas e cruze direto com quantitativos/SINAPI e exportação IFC.",
                    )
                    .size(12.0)
                    .color(TEXT_2),
                );
                ui.add_space(6.0);

                ui.horizontal_wrapped(|ui| {
                    ui.label("Sistema ativo:");
                    egui::ComboBox::from_id_salt("cls_active_system")
                        .selected_text(active.label())
                        .show_ui(ui, |ui| {
                            for sys in ClassificationSystem::ALL {
                                if ui.selectable_label(active == sys, sys.label()).clicked() {
                                    new_system = Some(sys);
                                }
                            }
                        });
                    ui.separator();
                    do_suggest = primary_button(ui, "Sugerir classificações").clicked();
                    do_import_table = secondary_button(ui, "Importar tabela CSV/XLSX...").clicked();
                    if secondary_button(ui, "Exportar CSV").clicked() {
                        do_export_kind = Some("csv");
                    }
                    if secondary_button(ui, "Exportar XLSX").clicked() {
                        do_export_kind = Some("xlsx");
                    }
                    if secondary_button(ui, "COBie 2.4 (.xlsx)").clicked() {
                        do_export_kind = Some("cobie_xlsx");
                    }
                    if secondary_button(ui, "COBie (.csv)").clicked() {
                        do_export_kind = Some("cobie");
                    }
                });

                ui.add_space(6.0);
                let light_color = match check.light {
                    Light::Green => SUCCESS,
                    Light::Yellow => WARNING,
                    Light::Red => DANGER,
                };
                ui.label(
                    RichText::new(&check.summary)
                        .font(strong(12.5))
                        .color(light_color),
                );
                ui.add_space(4.0);

                let pending_count = self.project.classification.pending_proposals().len();
                let tabs = [
                    format!("Completude ({:.0} %)", check.element_coverage_pct),
                    format!("Revisão de propostas ({pending_count})"),
                    "Tipos e atribuições".to_owned(),
                    "Catálogo e NBR 15965".to_owned(),
                    "Quantitativos × SINAPI".to_owned(),
                    format!("Auditoria IDS ({} pend.)", ids_report.failed_checks),
                ];
                ui.horizontal_wrapped(|ui| {
                    for (idx, title) in tabs.iter().enumerate() {
                        if ui
                            .selectable_label(tab == idx as u8, RichText::new(title).font(strong(12.0)))
                            .clicked()
                        {
                            tab = idx as u8;
                        }
                    }
                });
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| match tab {
                    0 => {
                        ui.label(
                            RichText::new("Cobertura por categoria do modelo").font(strong(13.0)),
                        );
                        egui::Grid::new("cls_coverage_grid")
                            .striped(true)
                            .spacing([16.0, 5.0])
                            .show(ui, |ui| {
                                for h in ["Categoria", "Classificados", "Total", "Cobertura"] {
                                    ui.label(RichText::new(h).font(strong(12.0)).color(TEXT_2));
                                }
                                ui.end_row();
                                for row in &check.by_category {
                                    let c = if row.classified == row.total {
                                        SUCCESS
                                    } else if row.pct >= 50.0 {
                                        WARNING
                                    } else {
                                        DANGER
                                    };
                                    ui.label(row.category.label());
                                    ui.label(format!("{}", row.classified));
                                    ui.label(format!("{}", row.total));
                                    ui.label(
                                        RichText::new(format!("{:.0} %", row.pct))
                                            .font(strong(12.0))
                                            .color(c),
                                    );
                                    ui.end_row();
                                }
                            });

                        if !check.unclassified.is_empty() {
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(format!(
                                    "Tipos ainda sem classificação em {} ({})",
                                    active.label(),
                                    check.unclassified.len()
                                ))
                                .font(strong(13.0)),
                            );
                            let catalog = self.project.classification.catalog_entries(active);
                            for item in &check.unclassified {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&item.type_key).font(strong(12.0)));
                                    ui.label(
                                        RichText::new(format!("({} un.)", item.element_count))
                                            .color(MUTED),
                                    );
                                    if !catalog.is_empty() {
                                        egui::ComboBox::from_id_salt(("quick_cls", &item.type_key))
                                            .width(240.0)
                                            .selected_text("Atribuir código...")
                                            .show_ui(ui, |ui| {
                                                for entry in catalog.iter().take(50) {
                                                    if ui
                                                        .selectable_label(
                                                            false,
                                                            format!("{} — {}", entry.code, entry.title),
                                                        )
                                                        .clicked()
                                                    {
                                                        manual_assign = Some((
                                                            item.type_key.clone(),
                                                            entry.code.clone(),
                                                        ));
                                                    }
                                                }
                                            });
                                    }
                                });
                            }
                        }
                    }
                    1 => {
                        let pending = self.project.classification.pending_proposals();
                        if pending.is_empty() {
                            ui.label(
                                RichText::new(
                                    "Nenhuma proposta aguardando revisão. Clique em \"Sugerir classificações\" ou peça ao assistente IA via MCP (classificacao_bim).",
                                )
                                .color(MUTED),
                            );
                        } else {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(
                                        "Revise cada sugestão antes de aprová-la como classificação ativa do projeto:",
                                    )
                                    .size(12.0)
                                    .color(TEXT_2),
                                );
                                if primary_button(ui, "Aprovar todas revisadas").clicked() {
                                    approve_all_pending = true;
                                }
                            });
                            ui.add_space(6.0);
                            egui::Grid::new("cls_proposals_grid")
                                .striped(true)
                                .spacing([12.0, 6.0])
                                .show(ui, |ui| {
                                    for h in [
                                        "Alvo",
                                        "Sistema",
                                        "Código proposto",
                                        "Conf.",
                                        "Origem / Justificativa",
                                        "Decisão",
                                    ] {
                                        ui.label(RichText::new(h).font(strong(12.0)).color(TEXT_2));
                                    }
                                    ui.end_row();
                                    for prop in pending {
                                        ui.label(RichText::new(prop.target.label()).font(strong(11.5)));
                                        ui.label(prop.system.label());
                                        ui.label(
                                            RichText::new(format!("{} — {}", prop.code, prop.title))
                                                .font(strong(11.5)),
                                        );
                                        ui.label(format!("{:.0} %", prop.confidence * 100.0));
                                        ui.label(
                                            RichText::new(format!(
                                                "{}: {}",
                                                prop.source.label(),
                                                prop.rationale
                                            ))
                                            .size(11.0)
                                            .color(TEXT_2),
                                        );
                                        ui.horizontal(|ui| {
                                            if ui.small_button("Aprovar").clicked() {
                                                review_action = Some((prop.id, true));
                                            }
                                            if ui.small_button("Rejeitar").clicked() {
                                                review_action = Some((prop.id, false));
                                            }
                                        });
                                        ui.end_row();
                                    }
                                });
                        }
                    }
                    2 => {
                        ui.label(
                            RichText::new(format!(
                                "Classificações ativas ({})",
                                self.project.classification.assignments.len()
                            ))
                            .font(strong(13.0)),
                        );
                        if self.project.classification.assignments.is_empty() {
                            ui.label(RichText::new("Nenhuma classificação ativa ainda.").color(MUTED));
                        } else {
                            egui::Grid::new("cls_assignments_grid")
                                .striped(true)
                                .spacing([12.0, 5.0])
                                .show(ui, |ui| {
                                    for h in ["Alvo", "Sistema", "Código", "Título", "Origem", "Ação"] {
                                        ui.label(RichText::new(h).font(strong(12.0)).color(TEXT_2));
                                    }
                                    ui.end_row();
                                    for a in &self.project.classification.assignments {
                                        ui.label(a.target.label());
                                        ui.label(a.system.label());
                                        ui.label(RichText::new(&a.code).font(strong(12.0)));
                                        ui.label(&a.title);
                                        ui.label(a.origin.label());
                                        if ui.small_button("Remover").clicked() {
                                            remove_guid = Some(a.guid.clone());
                                        }
                                        ui.end_row();
                                    }
                                });
                        }
                    }
                    3 => {
                        if active == ClassificationSystem::Nbr15965 {
                            ui.label(
                                RichText::new("ABNT NBR 15965 — As 13 tabelas oficiais (0M..5I)")
                                    .font(strong(13.0)),
                            );
                            ui.horizontal_wrapped(|ui| {
                                if ui.selectable_label(nbr_table.is_empty(), "Todas").clicked() {
                                    nbr_table.clear();
                                }
                                for t in &NBR_15965_TABLES {
                                    let sel = nbr_table == t.code;
                                    if ui
                                        .selectable_label(sel, format!("{} {}", t.code, t.name))
                                        .on_hover_text(format!("{} · {}", t.part, t.scope))
                                        .clicked()
                                    {
                                        nbr_table = t.code.to_owned();
                                    }
                                }
                            });
                            ui.add_space(6.0);
                        }
                        ui.horizontal(|ui| {
                            ui.label("Filtrar códigos:");
                            ui.add(
                                egui::TextEdit::singleline(&mut search)
                                    .desired_width(280.0)
                                    .hint_text("ex.: parede, 3R.30, porta, 87495..."),
                            );
                        });
                        ui.add_space(6.0);
                        let filter_tab = if active == ClassificationSystem::Nbr15965
                            && !nbr_table.is_empty()
                        {
                            Some(nbr_table.as_str())
                        } else {
                            None
                        };
                        let hits = self
                            .project
                            .classification
                            .search_codes(active, filter_tab, &search, 120);
                        if hits.is_empty() {
                            ui.label(
                                RichText::new(
                                    "Nenhum código no catálogo para este filtro. Para SINAPI/TCPO ou tabelas personalizadas, importe seu arquivo CSV/XLSX acima.",
                                )
                                .color(MUTED),
                            );
                        } else {
                            egui::Grid::new("cls_catalog_grid")
                                .striped(true)
                                .spacing([12.0, 4.0])
                                .show(ui, |ui| {
                                    for h in ["Código", "Tabela", "Descrição", "Un.", "Preço unit."] {
                                        ui.label(RichText::new(h).font(strong(12.0)).color(TEXT_2));
                                    }
                                    ui.end_row();
                                    for c in hits {
                                        ui.label(RichText::new(&c.code).font(strong(12.0)));
                                        ui.label(c.table.as_deref().unwrap_or("—"));
                                        ui.label(&c.title);
                                        ui.label(c.unit.as_deref().unwrap_or("—"));
                                        ui.label(
                                            c.unit_price_brl
                                                .map(|p| format!("R$ {}", decimal(p, 2)))
                                                .unwrap_or_else(|| "—".to_owned()),
                                        );
                                        ui.end_row();
                                    }
                                });
                        }
                    }
                    4 => {
                        ui.label(
                            RichText::new(format!(
                                "Cruzamento {} × quantitativos do modelo",
                                active.label()
                            ))
                            .font(strong(13.0)),
                        );
                        if bridge.is_empty() {
                            ui.label(
                                RichText::new(
                                    "Classifique os tipos do projeto (manual ou via propostas revisadas) para cruzar códigos com quantitativos e preços SINAPI/TCPO.",
                                )
                                .color(MUTED),
                            );
                        } else {
                            let total_brl: f64 =
                                bridge.iter().filter_map(|r| r.subtotal_brl).sum();
                            egui::Grid::new("cls_budget_grid")
                                .striped(true)
                                .spacing([12.0, 5.0])
                                .show(ui, |ui| {
                                    for h in [
                                        "Código",
                                        "Descrição",
                                        "Tipo",
                                        "Qtd.",
                                        "Unitário",
                                        "Subtotal",
                                    ] {
                                        ui.label(RichText::new(h).font(strong(12.0)).color(TEXT_2));
                                    }
                                    ui.end_row();
                                    for r in &bridge {
                                        ui.label(RichText::new(&r.code).font(strong(12.0)));
                                        ui.label(&r.title);
                                        ui.label(&r.type_key);
                                        ui.label(format!(
                                            "{} {}",
                                            decimal(r.quantity, 2),
                                            r.unit
                                        ));
                                        ui.label(
                                            r.unit_price_brl
                                                .map(|p| format!("R$ {}", decimal(p, 2)))
                                                .unwrap_or_else(|| "—".to_owned()),
                                        );
                                        ui.label(
                                            r.subtotal_brl
                                                .map(|s| format!("R$ {}", decimal(s, 2)))
                                                .unwrap_or_else(|| "—".to_owned()),
                                        );
                                        ui.end_row();
                                    }
                                });
                            if total_brl > 0.0 {
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(format!(
                                        "Subtotal classificado e precificado: R$ {}",
                                        decimal(total_brl, 2)
                                    ))
                                    .font(strong(13.0))
                                    .color(ACCENT_TEXT),
                                );
                            }
                        }
                    }
                    _ => {
                        let ids_color = match ids_report.light {
                            Light::Green => SUCCESS,
                            Light::Yellow => WARNING,
                            Light::Red => DANGER,
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} ({} regras · {} elementos · {} OK)",
                                    ids_report.summary,
                                    ids_report.rules_checked,
                                    ids_report.elements_checked,
                                    ids_report.passed_checks,
                                ))
                                .font(strong(12.5))
                                .color(ids_color),
                            );
                            if secondary_button(ui, "Exportar relatório IDS (.csv)").clicked() {
                                do_export_kind = Some("ids_csv");
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Regras IDS (Information Delivery Specification)")
                                .font(strong(12.5)),
                        );
                        let mut draft_rules = ids_rules.clone();
                        let mut rules_dirty = false;
                        for (idx, rule) in draft_rules.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut rule.enabled, "").changed() {
                                    rules_dirty = true;
                                }
                                ui.label(
                                    RichText::new(format!("{} · {}", rule.id, rule.name))
                                        .font(strong(11.5)),
                                );
                                let reqs_hint: String = rule
                                    .requirements
                                    .iter()
                                    .map(IdsRequirement::label)
                                    .collect::<Vec<_>>()
                                    .join("; ");
                                ui.label(
                                    RichText::new(format!("({})", rule.applicability.label()))
                                        .size(11.0)
                                        .color(MUTED),
                                )
                                .on_hover_text(reqs_hint);
                                if idx >= 3 && ui.small_button("×").clicked() {
                                    rule.id.clear();
                                    rules_dirty = true;
                                }
                            });
                        }
                        if rules_dirty {
                            draft_rules.retain(|r| !r.id.is_empty());
                            updated_ids_rules = Some(draft_rules);
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut ids_new_name)
                                    .hint_text("Nova regra IDS (título)")
                                    .desired_width(190.0),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut ids_new_param)
                                    .hint_text("Parâmetro exigido (ou vazio = TRRF)")
                                    .desired_width(210.0),
                            );
                            if secondary_button(ui, "+ Regra IDS").clicked()
                                && !ids_new_name.trim().is_empty()
                            {
                                let mut next = ids_rules.clone();
                                let req = if ids_new_param.trim().is_empty() {
                                    IdsRequirement::HasFireRating
                                } else {
                                    IdsRequirement::HasCustomParameter {
                                        parameter_name: ids_new_param.trim().to_owned(),
                                    }
                                };
                                next.push(IdsRule {
                                    id: format!("IDS-{:02}", next.len() + 1),
                                    name: ids_new_name.trim().to_owned(),
                                    description: "Regra personalizada do projeto.".to_owned(),
                                    applicability: IdsApplicability::Category {
                                        category: StyleCategory::Walls,
                                    },
                                    requirements: vec![req],
                                    enabled: true,
                                });
                                ids_new_name.clear();
                                ids_new_param.clear();
                                updated_ids_rules = Some(next);
                            }
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Resultados ({} verificações)",
                                    ids_report.findings.len()
                                ))
                                .font(strong(12.5)),
                            );
                            ui.checkbox(&mut ids_only_failed, "Mostrar apenas pendências");
                        });
                        egui::Grid::new("ids_findings_grid")
                            .striped(true)
                            .spacing([12.0, 4.0])
                            .show(ui, |ui| {
                                for h in ["Regra", "Elemento", "Status", "Detalhe"] {
                                    ui.label(RichText::new(h).font(strong(11.5)).color(TEXT_2));
                                }
                                ui.end_row();
                                for f in ids_report
                                    .findings
                                    .iter()
                                    .filter(|f| !ids_only_failed || !f.passed)
                                    .take(150)
                                {
                                    ui.label(&f.rule_id);
                                    ui.label(&f.element_label);
                                    let (st, col) = if f.passed {
                                        ("OK", SUCCESS)
                                    } else {
                                        ("PENDENTE", DANGER)
                                    };
                                    ui.label(RichText::new(st).font(strong(11.0)).color(col));
                                    ui.label(RichText::new(&f.message).size(11.0));
                                    ui.end_row();
                                }
                            });
                    }
                });
            });

        ctx.data_mut(|d| {
            d.insert_temp(tab_id, tab);
            d.insert_temp(search_id, search);
            d.insert_temp(table_id, nbr_table);
            d.insert_temp(ids_new_name_id, ids_new_name);
            d.insert_temp(ids_new_param_id, ids_new_param);
            d.insert_temp(ids_only_failed_id, ids_only_failed);
        });

        if let Some(rules) = updated_ids_rules {
            let previous = self.project.clone();
            self.project.classification.ids_rules = rules;
            self.record_change(previous);
        }

        if !open {
            self.active_doc_dialog = DocDialog::None;
        }
        if let Some(sys) = new_system {
            let previous = self.project.clone();
            self.project.classification.active_system = sys;
            self.record_change(previous);
        }
        if do_suggest {
            let previous = self.project.clone();
            let created = self.project.suggest_classifications(active);
            if created.is_empty() {
                self.message = format!("Nenhuma nova sugestão disponível em {}.", active.label());
            } else if self.record_change(previous) {
                self.message = format!(
                    "{} proposta(s) gerada(s) em {}: revise e aprove na aba Revisão de propostas.",
                    created.len(),
                    active.label()
                );
                ctx.data_mut(|d| d.insert_temp(tab_id, 1_u8));
            }
        }
        if let Some((pid, approve)) = review_action {
            let previous = self.project.clone();
            match self.project.classification.review_proposal(
                pid,
                approve,
                Some("Usuário".to_owned()),
            ) {
                Ok(_) => {
                    self.record_change(previous);
                }
                Err(error) => {
                    self.project = previous;
                    self.message = error;
                }
            }
        }
        if approve_all_pending {
            let previous = self.project.clone();
            let ids: Vec<u64> = self
                .project
                .classification
                .pending_proposals()
                .iter()
                .map(|p| p.id)
                .collect();
            for pid in ids {
                let _ = self.project.classification.review_proposal(
                    pid,
                    true,
                    Some("Usuário".to_owned()),
                );
            }
            self.record_change(previous);
        }
        if let Some((type_key, code)) = manual_assign {
            let previous = self.project.clone();
            if self
                .project
                .classification
                .assign(
                    ClassificationTarget::Type { type_key },
                    active,
                    &code,
                    None,
                    AssignmentOrigin::Manual,
                    None,
                )
                .is_ok()
            {
                self.record_change(previous);
            } else {
                self.project = previous;
            }
        }
        if let Some(guid) = remove_guid {
            let previous = self.project.clone();
            if self.project.classification.remove_by_guid(&guid) {
                self.record_change(previous);
            }
        }
        if do_import_table {
            self.import_classification_table_dialog(active);
        }
        if let Some(kind) = do_export_kind {
            self.export_classification_file(active, kind);
        }
    }

    fn import_classification_table_dialog(&mut self, system: ClassificationSystem) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Tabelas CSV / TSV / Excel", &["csv", "tsv", "txt", "xlsx"])
            .pick_file()
        else {
            return;
        };
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(system.label())
            .to_owned();
        let is_xlsx = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
        let parsed = if is_xlsx {
            std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|bytes| parse_classification_xlsx(&bytes, system, &name))
        } else {
            std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|txt| parse_classification_csv(&txt, system, &name))
        };
        match parsed {
            Ok((catalog, summary)) => {
                let previous = self.project.clone();
                self.project.classification.upsert_catalog(catalog);
                self.record_change(previous);
                self.message = format!(
                    "Tabela \"{}\" importada em {}: {} código(s) ({} com preço).",
                    summary.catalog_name,
                    summary.system.label(),
                    summary.imported_rows,
                    summary.priced_rows
                );
            }
            Err(error) => {
                self.message = format!("Erro ao importar tabela de classificação: {error}");
            }
        }
    }

    fn export_classification_file(&mut self, system: ClassificationSystem, kind: &str) {
        let (label, ext, default_file) = match kind {
            "xlsx" => ("Planilha Excel (.xlsx)", "xlsx", "classificacao-bim.xlsx"),
            "cobie_xlsx" => ("Planilha COBie 2.4 (.xlsx)", "xlsx", "cobie-2-4.xlsx"),
            "cobie" => ("Planilha COBie 2.4 CSV", "csv", "cobie-2-4.csv"),
            "ids_csv" => ("Relatório Auditoria IDS (.csv)", "csv", "auditoria-ids.csv"),
            _ => ("Planilha CSV", "csv", "classificacao-bim.csv"),
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(label, &[ext])
            .set_file_name(default_file)
            .save_file()
        else {
            return;
        };
        let result = match kind {
            "xlsx" => {
                let bridge = self.project.classification_takeoff_bridge(system);
                let schedule = ScheduleResult {
                    title: format!("Classificação {}", system.label()),
                    headers: vec![
                        "Código".to_owned(),
                        "Descrição".to_owned(),
                        "Tipo".to_owned(),
                        "Quantidade".to_owned(),
                        "Unidade".to_owned(),
                        "Preço Unit. (R$)".to_owned(),
                        "Subtotal (R$)".to_owned(),
                    ],
                    numeric: vec![false, false, false, true, false, true, true],
                    rows: bridge
                        .iter()
                        .map(|r| {
                            vec![
                                Cell::Text(r.code.clone()),
                                Cell::Text(r.title.clone()),
                                Cell::Text(r.type_key.clone()),
                                Cell::Number(r.quantity),
                                Cell::Text(r.unit.to_owned()),
                                r.unit_price_brl.map(Cell::Number).unwrap_or(Cell::Empty),
                                r.subtotal_brl.map(Cell::Number).unwrap_or(Cell::Empty),
                            ]
                        })
                        .collect(),
                    elements: Vec::new(),
                    groups: Vec::new(),
                    totals: None,
                };
                crate::io::office::schedule_xlsx(&schedule)
                    .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()))
            }
            "cobie_xlsx" => {
                self.project.ensure_all_guids();
                crate::io::office::cobie_xlsx(&self.project)
                    .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()))
            }
            "cobie" => {
                std::fs::write(&path, self.project.cobie_export_csv()).map_err(|e| e.to_string())
            }
            "ids_csv" => {
                let rules = self.project.effective_ids_rules();
                let report = self.project.run_ids_audit(&rules);
                std::fs::write(&path, report.to_csv()).map_err(|e| e.to_string())
            }
            _ => std::fs::write(&path, self.project.classification_csv(system))
                .map_err(|e| e.to_string()),
        };
        self.message = match result {
            Ok(()) => format!("Classificação BIM exportada em {}", path.display()),
            Err(error) => format!("Erro ao exportar classificação BIM: {error}"),
        };
    }
}
