//! The "Segurança" window (#101): every engineering check of the project as
//! a traffic light, worst first, with its margin, what to change in plain
//! words and, on request, the technical detail and the assumptions.

use eframe::egui::{self, Color32, RichText, Ui};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::widgets::secondary_button;
use crate::domain::verdict::{Light, SafetySummary, safety_summary};

pub(crate) fn light_color(light: Light) -> Color32 {
    match light {
        Light::Green => SUCCESS,
        Light::Yellow => WARNING,
        Light::Red => DANGER,
    }
}

/// A round light with its colour.
pub(crate) fn light_dot(ui: &mut Ui, light: Light) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), 5.5, light_color(light));
}

fn decimal(value: f64, places: usize) -> String {
    format!("{value:.places$}").replace('.', ",")
}

impl FloorPlanApp {
    pub(super) fn safety_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Safety {
            return;
        }
        let mut open = true;
        let detail_id = egui::Id::unique("trazo_safety_detail");
        let filter_id = egui::Id::unique("trazo_safety_filter");
        let clash_clear_id = egui::Id::unique("trazo_clash_clearance_cm");
        let mut detail: bool = ctx.data(|d| d.get_temp(detail_id)).unwrap_or(false);
        let mut filter: u8 = ctx.data(|d| d.get_temp(filter_id)).unwrap_or(0);
        let mut clash_clearance_cm: f64 = ctx.data(|d| d.get_temp(clash_clear_id)).unwrap_or(5.0);
        let summary: SafetySummary = safety_summary(&self.project);
        let mut clash_rules = crate::domain::clash3d::ClashRule::defaults();
        for rule in &mut clash_rules {
            rule.min_clearance_m = (clash_clearance_cm / 100.0).clamp(0.0, 1.0);
        }
        let clash_report = crate::domain::clash3d::detect_clashes_3d(&self.project, &clash_rules);
        let mut export = false;
        let mut export_guide = false;
        let mut export_booklet = false;
        let mut export_clash_csv = false;
        let mut export_clash_bcf = false;
        let mut focus_clash: Option<[f64; 3]> = None;
        let mut hypothesis_action = None;
        let mut help_contacts = None;
        let mut site_answer = None;
        let mut stage_action = None;
        let urgent = summary.red > 0;
        egui::Window::new("Segurança · semáforo dos resultados")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(760.0)
            .default_height(560.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Cada verificação de engenharia em verde (folga confortável), amarelo (passa com pouca folga) ou vermelho (não passa). Pré-dimensionamento: confirme sempre com um profissional habilitado.",
                    )
                    .size(12.0)
                    .color(TEXT_2),
                );
                if let Some(worst) = summary.worst() {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        light_dot(ui, worst);
                        ui.label(
                            RichText::new(format!("Situação geral: {}", worst.meaning()))
                                .font(strong(13.5))
                                .color(light_color(worst)),
                        );
                    });
                    // One sentence the family understands (#161).
                    ui.label(
                        RichText::new(crate::domain::protection::glossary::family_summary(&summary))
                            .size(12.5)
                            .color(TEXT),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (light, count) in [
                        (Light::Red, summary.red),
                        (Light::Yellow, summary.yellow),
                        (Light::Green, summary.green),
                    ] {
                        light_dot(ui, light);
                        ui.label(
                            RichText::new(format!("{count} {}", light.label().to_lowercase()))
                                .font(strong(13.0))
                                .color(light_color(light)),
                        );
                        ui.add_space(8.0);
                    }
                    ui.separator();
                    for (index, title) in ["Todos", "Só vermelhos e amarelos"].iter().enumerate() {
                        if ui.selectable_label(filter == index as u8, *title).clicked() {
                            filter = index as u8;
                        }
                    }
                    ui.separator();
                    ui.checkbox(&mut detail, "Detalhes técnicos");
                    ui.separator();
                    export = secondary_button(ui, "Exportar memorial (PDF)").clicked();
                    export_booklet = secondary_button(ui, "Caderno da família (PDF)")
                        .on_hover_text("Poucas páginas A4 em linguagem simples: como está a casa, lista de compras, guia de obra, quando parar e onde buscar ajuda, e a planta.")
                        .clicked();
                    export_guide = secondary_button(ui, "Guia de obra (texto)")
                        .on_hover_text("Instruções em ordem para construir, com materiais, conferências antes de concretar e onde um profissional deve olhar.")
                        .clicked();
                });
                if summary.verdicts.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(
                            "Nada para verificar ainda: gere a estrutura (aba Estrutura) ou distribua os circuitos (aba Elétrica).",
                        )
                        .color(MUTED),
                    );
                }
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // Who set each hypothesis, what Trazo contests and what the
                    // assistant proposed (#168, #169, #171).
                    site_answer = super::site_risks_panel::show(ui, &self.project);
                    stage_action = super::stages_panel::show(ui, &self.project);
                    hypothesis_action = super::hypotheses::show(ui, &self.project);
                    // Where to find help, open whenever something is red (#159).
                    help_contacts = super::help_panel::show(ui, &self.project, urgent);
                    ui.add_space(6.0);

                    // 3D Cross-Discipline Clash & Interference Navigator (Phase 5.8).
                    let clash_light = if clash_report.hard_count > 0 {
                        Light::Red
                    } else if clash_report.clearance_count > 0 {
                        Light::Yellow
                    } else {
                        Light::Green
                    };
                    egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "Detecção de Colisões 3D (Clash) · {}",
                            clash_report.summary
                        ))
                        .font(strong(12.5))
                        .color(light_color(clash_light)),
                    )
                    .id_salt("safety_clash_3d_panel")
                    .default_open(!clash_report.clashes.is_empty())
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Folga mínima:");
                            ui.add(
                                egui::DragValue::new(&mut clash_clearance_cm)
                                    .range(0.0..=50.0)
                                    .speed(0.5)
                                    .suffix(" cm"),
                            );
                            ui.separator();
                            if secondary_button(ui, "Exportar Clash (.csv)").clicked() {
                                export_clash_csv = true;
                            }
                            if secondary_button(ui, "Exportar Clash (.bcfzip)").clicked() {
                                export_clash_bcf = true;
                            }
                        });
                        if !clash_report.clashes.is_empty() {
                            ui.add_space(4.0);
                            egui::Grid::new("safety_clash_grid")
                                .striped(true)
                                .spacing([10.0, 4.0])
                                .show(ui, |ui| {
                                    for h in ["ID", "Tipo", "Interferência", "Cota Z", "Ação"] {
                                        ui.label(
                                            RichText::new(h).font(strong(11.0)).color(TEXT_2),
                                        );
                                    }
                                    ui.end_row();
                                    for c in clash_report.clashes.iter().take(60) {
                                        let col = match c.severity {
                                            crate::domain::clash3d::ClashSeverity::HardCollision => {
                                                DANGER
                                            }
                                            crate::domain::clash3d::ClashSeverity::ClearanceViolation => {
                                                WARNING
                                            }
                                        };
                                        ui.label(
                                            RichText::new(format!("C{:03}", c.id))
                                                .font(strong(11.0))
                                                .color(col),
                                        );
                                        ui.label(
                                            RichText::new(c.severity.label())
                                                .size(11.0)
                                                .color(col),
                                        );
                                        ui.label(RichText::new(&c.summary).size(11.0));
                                        ui.label(
                                            RichText::new(format!(
                                                "{:.2} m",
                                                c.center_3d[2]
                                            ))
                                            .size(11.0)
                                            .color(MUTED),
                                        );
                                        if ui.small_button("Focar").clicked() {
                                            focus_clash = Some(c.center_3d);
                                        }
                                        ui.end_row();
                                    }
                                });
                        }
                    });
                    ui.add_space(6.0);
                    for (index, verdict) in summary.verdicts.iter().enumerate() {
                        let light = verdict.light();
                        if filter == 1 && light == Light::Green {
                            continue;
                        }
                        let governing = verdict.governing();
                        let header = format!(
                            "{} · {}{}",
                            verdict.discipline.label(),
                            verdict.element,
                            governing.map_or(String::new(), |g| format!(
                                " · {} {}",
                                g.name.to_lowercase(),
                                if g.utilisation.is_finite() {
                                    format!("({} % de folga)", decimal(g.margin_percent(), 0))
                                } else {
                                    "(falha)".to_owned()
                                }
                            ))
                        );
                        egui::CollapsingHeader::new(
                            RichText::new(header).color(if light == Light::Green {
                                TEXT
                            } else {
                                light_color(light)
                            }),
                        )
                        .id_salt(("safety_verdict", index))
                        .default_open(light == Light::Red)
                        .show(ui, |ui| {
                            for check in &verdict.checks {
                                ui.horizontal_wrapped(|ui| {
                                    light_dot(ui, check.light);
                                    let terms = crate::domain::protection::glossary::explain(
                                        &format!("{} {}", check.name, check.simple),
                                    );
                                    let name = ui.label(RichText::new(&check.name).font(strong(12.5)));
                                    if !terms.is_empty() {
                                        // Technical words explained on hover (#161).
                                        name.on_hover_text(terms);
                                    }
                                    if check.utilisation.is_finite() {
                                        ui.label(
                                            RichText::new(format!(
                                                "uso {} % · folga {} %",
                                                decimal(check.utilisation * 100.0, 0),
                                                decimal(check.margin_percent(), 0)
                                            ))
                                            .color(MUTED),
                                        );
                                    }
                                    ui.label(&check.simple);
                                });
                                if detail {
                                    ui.label(
                                        RichText::new(&check.detail)
                                            .size(11.0)
                                            .color(Color32::from_rgb(80, 96, 112)),
                                    );
                                }
                            }
                        });
                    }
                    ui.add_space(10.0);
                    ui.label(RichText::new("Premissas").font(strong(13.0)));
                    for assumption in &summary.assumptions {
                        ui.label(RichText::new(format!("• {assumption}")).size(11.5).color(MUTED));
                    }
                });
            });
        ctx.data_mut(|d| {
            d.insert_temp(detail_id, detail);
            d.insert_temp(filter_id, filter);
            d.insert_temp(clash_clear_id, clash_clearance_cm);
        });
        if let Some(pt) = focus_clash {
            let p = crate::domain::geometry::Point::new(pt[0], pt[1]);
            self.zoom_target = Some((
                p.translated(crate::domain::geometry::Point::new(-1.5, -1.5)),
                p.translated(crate::domain::geometry::Point::new(1.5, 1.5)),
            ));
            self.message = format!(
                "Focado no conflito 3D em X={:.2} m, Y={:.2} m, Z={:.2} m.",
                pt[0], pt[1], pt[2]
            );
            open = false;
        }
        if export_clash_csv
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Relatório Clash CSV", &["csv"])
                .set_file_name("colisoes-3d.csv")
                .save_file()
        {
            self.message = match std::fs::write(&path, format!("\u{FEFF}{}", clash_report.to_csv()))
            {
                Ok(()) => format!("Relatório de colisões CSV salvo em {}", path.display()),
                Err(e) => format!("Erro ao exportar colisões CSV: {e}"),
            };
        }
        if export_clash_bcf
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Pacote BCF (.bcfzip)", &["bcfzip", "bcf"])
                .set_file_name("colisoes-3d.bcfzip")
                .save_file()
        {
            self.project.ensure_all_guids();
            let markups = clash_report.to_markups();
            self.message = match crate::io::bcf::export_markups_to_bcf(
                &self.project,
                &markups,
                crate::io::bcf::BcfVersion::V2_1,
            )
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()))
            {
                Ok(()) => format!("Relatório de colisões BCF salvo em {}", path.display()),
                Err(e) => format!("Erro ao exportar colisões BCF: {e}"),
            };
        }
        if export {
            self.export_presizing_report();
        }
        if export_guide {
            self.export_building_guide();
        }
        if export_booklet {
            self.export_family_booklet();
        }
        if let Some(action) = hypothesis_action {
            self.apply_hypothesis_action(action);
        }
        if let Some((risk, yes)) = site_answer {
            self.answer_site_risk(risk, yes);
        }
        if let Some(action) = stage_action {
            self.apply_stage_action(action);
        }
        if let Some(contacts) = help_contacts {
            self.save_help_contacts(contacts);
        }
        if !open {
            self.active_doc_dialog = DocDialog::None;
        }
    }

    /// Saves the family booklet (#163) as a PDF.
    pub(crate) fn export_family_booklet(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Documento PDF", &["pdf"])
            .set_file_name("caderno-da-familia.pdf")
            .save_file()
        else {
            return;
        };
        let date = crate::io::report::today();
        self.message = match crate::io::booklet::export_family_booklet(&self.project, &date, &path)
        {
            Ok(pages) => format!(
                "Caderno da família ({pages} páginas) salvo em {}",
                path.display()
            ),
            Err(error) => format!("Erro ao exportar o caderno: {error}"),
        };
    }

    /// Saves the building guide (#165) as plain text, to print or share.
    pub(crate) fn export_building_guide(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Texto", &["txt"])
            .set_file_name("guia-de-obra.txt")
            .save_file()
        else {
            return;
        };
        let guide = crate::domain::protection::guide::building_guide(&self.project);
        let text = crate::domain::protection::guide::guide_text(&guide);
        self.message = match std::fs::write(&path, text) {
            Ok(()) => format!("Guia de obra salvo em {}", path.display()),
            Err(error) => format!("Erro ao salvar o guia de obra: {error}"),
        };
    }

    /// Saves the pre-sizing report (#103) for a professional to review.
    pub(crate) fn export_presizing_report(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Documento PDF", &["pdf"])
            .set_file_name("memorial-pre-dimensionamento.pdf")
            .save_file()
        else {
            return;
        };
        let date = crate::io::report::today();
        self.message = match crate::io::report::export_presizing_report(&self.project, &date, &path)
        {
            Ok(pages) => format!(
                "Memorial de pré-dimensionamento ({pages} páginas) salvo em {}",
                path.display()
            ),
            Err(error) => format!("Erro ao exportar o memorial: {error}"),
        };
    }
}
