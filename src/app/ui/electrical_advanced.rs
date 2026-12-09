//! The "Quadros, eletrocalhas e conexões" tab of the electrical window
//! (T-40): the edited panel schedule of each board, its spare positions,
//! DIN modules, surge protector and residual-current devices, the power
//! trays with their fill and grouping factor, the connections between
//! equipment and the 3D length of every circuit.

use eframe::egui::{self, RichText, Ui};

use super::super::{FloorPlanApp, theme::*};
use super::widgets::{FixedWidth, field_width_for, primary_button, secondary_button};
use crate::domain::distribution::selectivity::BreakerCurve;
use crate::domain::distribution::{PHASE_NAMES, section_label};
use crate::domain::electrical::BREAKERS;
use crate::domain::electrical::boards::{
    BoardConfig, CircuitEdit, ElectricalLink, LinkKind, RcdGroup, board_schedules, link_issues,
};
use crate::domain::electrical::trays::{TrayArrangement, power_tray_checks};

fn decimal(value: f64, places: usize) -> String {
    format!("{value:.places$}").replace('.', ",")
}

fn issue_color(error: bool) -> egui::Color32 {
    if error {
        egui::Color32::from_rgb(198, 40, 40)
    } else {
        WARNING
    }
}

/// "1, 2, 5" ↔ [1, 2, 5].
fn parse_circuits(text: &str) -> Vec<u32> {
    let mut out: Vec<u32> = text
        .split([',', ';', ' '])
        .filter_map(|t| t.trim().parse::<u32>().ok())
        .filter(|n| (1..=10_000).contains(n))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn circuits_text(list: &[u32]) -> String {
    list.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl FloorPlanApp {
    pub(super) fn electrical_advanced_tab(&mut self, ui: &mut Ui) {
        let schedule = self.project.load_schedule();
        let boards = board_schedules(&self.project, &schedule);
        let trays = power_tray_checks(&self.project, &schedule);
        let links = link_issues(&self.project, &schedule);
        let mut design = self.project.electrical_design.clone();
        // What Trazo assumes for a board nobody configured.
        let implicit: Vec<(u64, bool, bool)> = boards
            .iter()
            .map(|b| (b.panel_id, b.dps, design.board(b.panel_id).is_some()))
            .collect();
        let mut tray_params: Vec<(u64, serde_json::Value, serde_json::Value)> = Vec::new();
        let mut new_link: Option<ElectricalLink> = None;
        let mut remove_link: Option<u64> = None;
        let form_id = egui::Id::unique("trazo_t40_link_form");
        let mut form: (usize, u64, u64, u32, f64) = ui
            .ctx()
            .data(|d| d.get_temp(form_id))
            .unwrap_or((1, 0, 0, 1, 0.0));

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label(
                RichText::new(
                    "Quadros editáveis, eletrocalhas de força com fator de agrupamento, circuitos em 3D e conexões entre equipamentos (NBR 5410).",
                )
                .size(12.0)
                .color(TEXT_2),
            );
            if boards.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Coloque um quadro de distribuição na planta para editar o quadro de cargas.")
                        .color(MUTED),
                );
            }
            for board in &boards {
                ui.add_space(8.0);
                ui.label(RichText::new(format!("Quadro {}", board.label)).font(strong(13.0)));
                let index = match design.boards.iter().position(|b| b.panel_id == board.panel_id) {
                    Some(i) => i,
                    None => {
                        design.boards.push(BoardConfig {
                            panel_id: board.panel_id,
                            dps: board.dps,
                            ..BoardConfig::default()
                        });
                        design.boards.len() - 1
                    }
                };
                let config = &mut design.boards[index];
                ui.horizontal_wrapped(|ui| {
                    ui.label("Nome:");
                    ui.add(egui::TextEdit::singleline(&mut config.name).desired_width(120.0).hint_text(board.label.as_str()));
                    ui.separator();
                    let mut auto_modules = config.modules.is_none();
                    if ui.checkbox(&mut auto_modules, "Módulos automáticos").changed() {
                        config.modules = if auto_modules {
                            None
                        } else {
                            board.recommended_modules.or(Some(board.modules_used))
                        };
                    }
                    if let Some(m) = config.modules.as_mut() {
                        ui.add(egui::DragValue::new(m).range(2..=200).suffix(" módulos"));
                    }
                    ui.separator();
                    let mut auto_reserves = config.reserves.is_none();
                    if ui.checkbox(&mut auto_reserves, "Reservas da Tabela 59").changed() {
                        config.reserves = if auto_reserves {
                            None
                        } else {
                            Some(board.reserves_required)
                        };
                    }
                    if let Some(r) = config.reserves.as_mut() {
                        ui.add(egui::DragValue::new(r).range(0..=100).suffix(" reservas"));
                    }
                    ui.separator();
                    ui.checkbox(&mut config.dps, "DPS");
                });
                ui.label(
                    RichText::new(format!(
                        "{} módulos DIN usados{} · {} reserva(s) (mínimo {}) · recomendado: quadro de {} módulos",
                        board.modules_used,
                        board.modules.map_or_else(String::new, |m| format!(" de {m}")),
                        board.reserves,
                        board.reserves_required,
                        board
                            .recommended_modules
                            .map_or("mais de 96".to_owned(), |m| m.to_string())
                    ))
                    .size(11.5)
                    .color(MUTED),
                );
                // DR groups.
                ui.horizontal_wrapped(|ui| {
                    ui.label("DRs:");
                    let mut remove_group = None;
                    // Wide enough for "DR10"; 40 px already clipped "DR1".
                    let name_width = field_width_for(ui, "DR10");
                    for (gi, g) in config.rcd_groups.iter_mut().enumerate() {
                        ui.add(egui::TextEdit::singleline(&mut g.name).desired_width(name_width));
                        ui.add(egui::DragValue::new(&mut g.rating_a).range(10.0..=125.0).suffix(" A"));
                        ui.add(egui::DragValue::new(&mut g.sensitivity_ma).range(10.0..=1000.0).suffix(" mA"));
                        let mut text = circuits_text(&g.circuits);
                        if ui
                            .add(egui::TextEdit::singleline(&mut text).desired_width(80.0).hint_text("circuitos"))
                            .changed()
                        {
                            g.circuits = parse_circuits(&text);
                        }
                        if ui.small_button("×").clicked() {
                            remove_group = Some(gi);
                        }
                        ui.separator();
                    }
                    if let Some(gi) = remove_group {
                        config.rcd_groups.remove(gi);
                    }
                    if ui.small_button("+ DR").clicked() {
                        let n = config.rcd_groups.len() + 1;
                        config.rcd_groups.push(RcdGroup {
                            name: format!("DR{n}"),
                            rating_a: 40.0,
                            sensitivity_ma: 30.0,
                            poles: 2,
                            circuits: Vec::new(),
                        });
                    }
                });
                egui::Grid::new(("t40_board", board.panel_id))
                    .striped(true)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        for head in ["Circ.", "Descrição", "VA", "A", "Fases", "Disjuntor", "Curva", "Fio", "Iz corr.", "DR"] {
                            ui.label(RichText::new(head).font(strong(12.0)));
                        }
                        ui.end_row();
                        for row in &board.rows {
                            let edit_index = design_circuit_index(&mut design.circuits, row.circuit);
                            let edit = &mut design.circuits[edit_index];
                            ui.label(format!("C{}", row.circuit));
                            // Fixed: the grid kept it as narrow as the "Descrição" heading.
                            ui.add(
                                egui::TextEdit::singleline(&mut edit.description)
                                    .fixed_width(150.0)
                                    .hint_text(row.description.as_str()),
                            );
                            ui.label(decimal(row.power_va, 0));
                            ui.label(decimal(row.current_a, 1));
                            let phase_text = edit.phases.as_ref().map_or_else(
                                || format!("Auto ({})", row.phases),
                                |p| p.iter().map(|i| PHASE_NAMES[usize::from(*i).min(2)]).collect::<Vec<_>>().join("+"),
                            );
                            egui::ComboBox::from_id_salt(("t40_phase", row.circuit))
                                .selected_text(phase_text)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(edit.phases.is_none(), "Automático").clicked() {
                                        edit.phases = None;
                                    }
                                    let options: &[&[u8]] = if row.poles >= 2 {
                                        &[&[0, 1], &[1, 2], &[0, 2]]
                                    } else {
                                        &[&[0], &[1], &[2]]
                                    };
                                    for option in options {
                                        let name = option.iter().map(|i| PHASE_NAMES[usize::from(*i)]).collect::<Vec<_>>().join("+");
                                        if ui
                                            .selectable_label(edit.phases.as_deref() == Some(*option), name)
                                            .clicked()
                                        {
                                            edit.phases = Some(option.to_vec());
                                        }
                                    }
                                });
                            let breaker_text = match (edit.breaker_a, row.breaker_a) {
                                (Some(b), _) => format!("{b:.0} A"),
                                (None, Some(b)) => format!("Auto ({b:.0} A)"),
                                (None, None) => "—".to_owned(),
                            };
                            egui::ComboBox::from_id_salt(("t40_breaker", row.circuit))
                                .selected_text(breaker_text)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(edit.breaker_a.is_none(), "Automático").clicked() {
                                        edit.breaker_a = None;
                                    }
                                    for b in BREAKERS {
                                        if ui.selectable_label(edit.breaker_a == Some(b), format!("{b:.0} A")).clicked() {
                                            edit.breaker_a = Some(b);
                                        }
                                    }
                                });
                            egui::ComboBox::from_id_salt(("t40_curve", row.circuit))
                                .selected_text(row.curve.label())
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(edit.curve.is_none(), "Automática").clicked() {
                                        edit.curve = None;
                                    }
                                    for curve in [BreakerCurve::B, BreakerCurve::C, BreakerCurve::D] {
                                        if ui.selectable_label(edit.curve == Some(curve), curve.label()).clicked() {
                                            edit.curve = Some(curve);
                                        }
                                    }
                                });
                            ui.label(row.wire_mm2.map_or("—".to_owned(), |w| format!("{} mm²", section_label(w))));
                            ui.label(row.capacity_a.map_or("—".to_owned(), |c| {
                                match row.grouping_factor {
                                    Some(f) => format!("{} A (f {})", decimal(c, 1), decimal(f, 2)),
                                    None => format!("{} A", decimal(c, 1)),
                                }
                            }));
                            ui.label(match (&row.rcd, row.needs_rcd) {
                                (Some(name), _) => name.clone(),
                                (None, true) => "exige DR".to_owned(),
                                (None, false) => "—".to_owned(),
                            });
                            ui.end_row();
                        }
                    });
                for issue in &board.issues {
                    ui.label(RichText::new(format!("• {}", issue.message)).color(issue_color(issue.error)));
                }
            }

            ui.add_space(10.0);
            ui.label(RichText::new("Eletrocalhas de força").font(strong(13.0)));
            if trays.is_empty() {
                ui.label(
                    RichText::new(
                        "Nenhuma eletrocalha de força. Desenhe uma eletrocalha com o sistema \"Elétrica\" (ou use eletrica_avancada › criar_eletrocalha); o Trazo acha os circuitos cujas rotas 3D passam por ela.",
                    )
                    .color(MUTED),
                );
            }
            for tray in &trays {
                let ink = if tray.fill_percent > tray.fill_limit_percent || !tray.unprotected.is_empty() {
                    issue_color(true)
                } else {
                    TEXT_2
                };
                ui.label(
                    RichText::new(format!(
                        "#{} {} · {} m · circuitos {} ({}) · fator {} · {} condutores · ocupação {} % (limite {} %)",
                        tray.run_id,
                        tray.type_name,
                        decimal(tray.length_m, 2),
                        circuits_text(&tray.circuits),
                        if tray.assigned { "atribuídos" } else { "pelas rotas 3D" },
                        decimal(tray.factor, 2),
                        tray.conductors,
                        decimal(tray.fill_percent, 1),
                        decimal(tray.fill_limit_percent, 0)
                    ))
                    .color(ink),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("Arranjo:");
                    for a in TrayArrangement::ALL {
                        if ui.selectable_label(tray.arrangement == a, a.label()).clicked() && tray.arrangement != a {
                            tray_params.push((tray.run_id, serde_json::json!("arranjo"), serde_json::json!(a.key())));
                        }
                    }
                    if tray.assigned && secondary_button(ui, "Detectar pelas rotas 3D").clicked() {
                        tray_params.push((tray.run_id, serde_json::json!("circuitos"), serde_json::Value::Null));
                    }
                });
            }

            ui.add_space(10.0);
            ui.label(RichText::new("Conexões entre equipamentos").font(strong(13.0)));
            egui::Grid::new("t40_links").striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
                for head in ["Id", "Tipo", "De", "Para", "Circuito", "VA", ""] {
                    ui.label(RichText::new(head).font(strong(12.0)));
                }
                ui.end_row();
                for link in &design.links {
                    ui.label(link.id.to_string());
                    ui.label(link.kind.label());
                    ui.label(link.from.to_string());
                    ui.label(link.to.to_string());
                    ui.label(link.circuit.map_or("—".to_owned(), |c| format!("C{c}")));
                    ui.label(link.power_va.map_or("motor".to_owned(), |p| decimal(p, 0)));
                    if secondary_button(ui, "Remover").clicked() {
                        remove_link = Some(link.id);
                    }
                    ui.end_row();
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Nova:");
                egui::ComboBox::from_id_salt("t40_link_kind")
                    .selected_text(LinkKind::ALL[form.0.min(2)].label())
                    .show_ui(ui, |ui| {
                        for (i, k) in LinkKind::ALL.iter().enumerate() {
                            ui.selectable_value(&mut form.0, i, k.label());
                        }
                    });
                ui.label("de (id):");
                ui.add(egui::DragValue::new(&mut form.1));
                ui.label("para (id):");
                ui.add(egui::DragValue::new(&mut form.2));
                ui.label("circuito:");
                ui.add(egui::DragValue::new(&mut form.3).range(1..=10_000));
                ui.label("VA (0 = motor):");
                ui.add(egui::DragValue::new(&mut form.4).range(0.0..=200_000.0));
                if primary_button(ui, "Conectar").clicked() {
                    let kind = LinkKind::ALL[form.0.min(2)];
                    new_link = Some(ElectricalLink {
                        id: 0,
                        kind,
                        from: form.1,
                        to: form.2,
                        circuit: (kind == LinkKind::Supply).then_some(form.3),
                        power_va: (form.4 >= 1.0).then_some(form.4),
                        label: String::new(),
                    });
                }
            });
            for issue in &links {
                ui.label(RichText::new(format!("• {}", issue.message)).color(issue_color(issue.error)));
            }

            ui.add_space(10.0);
            ui.label(RichText::new("Circuitos em 3D").font(strong(13.0)));
            for path in self.project.circuit_paths_3d() {
                ui.label(
                    RichText::new(format!(
                        "C{}: {} ponto(s), maior rota {} m (do quadro ao ponto, com subidas e descidas)",
                        path.circuit,
                        path.routes.len(),
                        decimal(path.longest_m, 2)
                    ))
                    .size(11.5)
                    .color(MUTED),
                );
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(form_id, form));

        // Circuit edits left empty are dropped; boards keep only what was set.
        design.circuits.retain(|c| {
            !(c.description.trim().is_empty()
                && c.breaker_a.is_none()
                && c.curve.is_none()
                && c.phases.is_none())
        });
        design.boards.retain(|b| {
            let Some(&(_, dps, existed)) = implicit.iter().find(|(id, _, _)| *id == b.panel_id)
            else {
                return true;
            };
            existed
                || *b
                    != BoardConfig {
                        panel_id: b.panel_id,
                        dps,
                        ..BoardConfig::default()
                    }
        });
        let valid = design.boards.iter().all(|b| {
            b.name.chars().count() <= 30
                && b.rcd_groups
                    .iter()
                    .all(|g| !g.name.trim().is_empty() && g.name.chars().count() <= 12)
        }) && design
            .circuits
            .iter()
            .all(|c| c.description.chars().count() <= 60);
        if valid && design != self.project.electrical_design {
            let prev = self.project.clone();
            self.project.electrical_design = design;
            self.record_change(prev);
        }
        if !tray_params.is_empty() {
            let prev = self.project.clone();
            for (id, key, value) in tray_params {
                if let (Some(run), Some(key)) = (
                    self.project.runs.iter_mut().find(|r| r.id == id),
                    key.as_str(),
                ) {
                    if value.is_null() {
                        run.params.remove(key);
                    } else {
                        run.params.insert(key.to_owned(), value);
                    }
                }
            }
            self.record_change(prev);
        }
        if let Some(id) = remove_link {
            let prev = self.project.clone();
            if self.project.remove_electrical_link(id) {
                self.record_change(prev);
            }
        }
        if let Some(link) = new_link {
            let prev = self.project.clone();
            match self.project.add_electrical_link(link) {
                Ok(id) => {
                    self.record_change(prev);
                    self.message = format!("Conexão {id} criada.");
                }
                Err(error) => self.message = error,
            }
        }
    }
}

/// The index of a circuit's edit, created empty when there is none.
fn design_circuit_index(circuits: &mut Vec<CircuitEdit>, number: u32) -> usize {
    match circuits.iter().position(|c| c.number == number) {
        Some(i) => i,
        None => {
            circuits.push(CircuitEdit {
                number,
                ..CircuitEdit::default()
            });
            circuits.len() - 1
        }
    }
}
