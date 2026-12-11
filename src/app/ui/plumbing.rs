//! Comprehensive Plumbing & Fire Protection dialog (`DocDialog::Plumbing`), T-39:
//! - Tab 0: Água Fria & Quente (NBR 5626, Colebrook-White, Reservatórios Sup./Inf., Pressões);
//! - Tab 1: Esgoto & Fossa (NBR 8160 Tabelas 1, 2, 6, 7 + Fossa NBR 7229/13969);
//! - Tab 2: Águas Pluviais & Cisterna (NBR 10844, SkeletonRoof, condutor horizontal <= 2/3 cheio);
//! - Tab 3: Incêndio / Hidrantes (CBPMESP IT-22/2025, RTI, Hazen-Williams);
//! - Tab 4: Rede 3D Conectada & Topologia (`RunKind::Pipe`): redes, conexões
//!   derivadas, problemas de ligação, caimento e diâmetro;
//! - Tab 5: Equipamentos (registros, bombas, reservatórios, caixas) com o
//!   dimensionamento das bombas e a conferência da reserva.

use eframe::egui::{self, RichText, Ui};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::widgets::{primary_button, secondary_button};
use crate::domain::plumbing::Heater;
use crate::domain::plumbing::cold_water::cold_water;
use crate::domain::plumbing::connectivity::{NetworkAnalysis, network_analysis};
use crate::domain::plumbing::equipment::{EquipmentKind, PlumbingEquipment};
use crate::domain::plumbing::hot_water::hot_water;
use crate::domain::plumbing::hydrant::hydrant_design;
use crate::domain::plumbing::network::Pressure;
use crate::domain::plumbing::rainwater::rainwater;
use crate::domain::plumbing::septic::septic_design;
use crate::domain::plumbing::sewage::{Outfall, sewage};
use crate::domain::plumbing::topology::{TopologySeverity, sync_plumbing_runs};

fn dec(v: f64, p: usize) -> String {
    format!("{v:.p$}").replace('.', ",")
}

impl FloorPlanApp {
    pub(super) fn plumbing_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Plumbing {
            return;
        }
        let mut open = true;
        let tab_id = egui::Id::unique("trazo_plumbing_tab");
        let mut tab: u8 = ctx.data(|d| d.get_temp(tab_id)).unwrap_or(0);
        let mut generate_runs = false;
        let mut export_pdf = false;

        let mut settings = self.project.plumbing.clone();
        let cold = cold_water(&self.project);
        let hot = hot_water(&self.project);
        let sew = sewage(&self.project);
        let rain = rainwater(&self.project);
        let sep = septic_design(&self.project);
        let fire = hydrant_design(&self.project);
        let analysis = network_analysis(&self.project);
        let form_id = egui::Id::unique("trazo_plumbing_equipment_form");
        let mut form: (usize, f64, f64) = ctx.data(|d| d.get_temp(form_id)).unwrap_or_else(|| {
            let at = cold
                .as_ref()
                .map_or(crate::domain::geometry::Point::ORIGIN, |c| c.tank_at);
            (0, at.x, at.y)
        });
        let mut add_request: Option<EquipmentKind> = None;

        egui::Window::new("Instalações Hidrossanitárias e Incêndio (NBR 5626 / IT-22)")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(780.0)
            .default_height(560.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    generate_runs = primary_button(ui, "Gerar tubos 3D").clicked();
                    export_pdf = secondary_button(ui, "Exportar PDF A3...").clicked();
                    ui.separator();
                    ui.label("Aquecimento:");
                    for h in Heater::ALL {
                        if ui
                            .selectable_label(settings.heater == h, h.label())
                            .clicked()
                        {
                            settings.heater = h;
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (idx, name) in [
                        "Água Fria & Quente",
                        "Esgoto & Fossa",
                        "Pluvial & Cisterna",
                        "Incêndio (IT-22)",
                        "Rede 3D & Topologia",
                        "Equipamentos",
                    ]
                    .iter()
                    .enumerate()
                    {
                        if ui
                            .selectable_label(
                                tab == idx as u8,
                                RichText::new(*name).font(strong(12.5)),
                            )
                            .clicked()
                        {
                            tab = idx as u8;
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| match tab {
                    0 => draw_water_tab(ui, &mut settings, cold.as_ref(), hot.as_ref()),
                    1 => draw_sewage_tab(ui, sew.as_ref(), sep.as_ref()),
                    2 => draw_rain_tab(ui, rain.as_ref()),
                    3 => draw_fire_tab(ui, &mut settings, fire.as_ref()),
                    4 => draw_topology_tab(ui, &analysis),
                    _ => draw_equipment_tab(
                        ui,
                        &mut settings,
                        &analysis,
                        &mut form,
                        &mut add_request,
                    ),
                });
            });

        ctx.data_mut(|d| {
            d.insert_temp(tab_id, tab);
            d.insert_temp(form_id, form);
        });
        // Equipment edited in the table is kept only while every piece stays valid.
        if settings != self.project.plumbing
            && settings.equipment.iter().all(|e| e.validate().is_ok())
        {
            let prev = self.project.clone();
            self.project.plumbing = settings;
            self.record_change(prev);
        }
        if let Some(kind) = add_request {
            let prev = self.project.clone();
            let equipment = PlumbingEquipment {
                id: 0,
                kind,
                at: crate::domain::geometry::Point::new(form.1, form.2),
                z_m: kind.default_z_m(self.project.wall_height),
                system: kind.default_system(),
                dn_mm: None,
                volume_l: kind.is_tank().then_some(1000.0),
                height_m: None,
                flow_l_s: None,
                head_m: None,
                label: String::new(),
            };
            match self.project.add_plumbing_equipment(equipment) {
                Ok(id) => {
                    self.record_change(prev);
                    self.message = format!("{} inserido (id {id}).", kind.label());
                }
                Err(error) => self.message = error,
            }
        }
        if generate_runs {
            let prev = self.project.clone();
            let count = sync_plumbing_runs(&mut self.project);
            self.record_change(prev);
            self.message =
                format!("{count} trecho(s) hidráulicos 3D gerados/atualizados no modelo.");
        }
        if export_pdf {
            self.export_plumbing();
        }
        if !open {
            self.active_doc_dialog = DocDialog::None;
        }
    }
}

fn draw_water_tab(
    ui: &mut Ui,
    settings: &mut crate::domain::plumbing::PlumbingSettings,
    cold: Option<&crate::domain::plumbing::cold_water::ColdWater>,
    hot: Option<&crate::domain::plumbing::hot_water::HotWater>,
) {
    ui.horizontal_wrapped(|ui| {
        let mut days = settings.reserve_days.unwrap_or(1.0);
        ui.label("Reserva (dias):");
        if ui
            .add(egui::DragValue::new(&mut days).range(1.0..=3.0).speed(0.1))
            .changed()
        {
            settings.reserve_days = Some(days);
        }
        let mut cons = settings.consumption_l_day.unwrap_or(150.0);
        ui.label("Consumo (L/pes·dia):");
        if ui
            .add(
                egui::DragValue::new(&mut cons)
                    .range(80.0..=350.0)
                    .speed(1.0),
            )
            .changed()
        {
            settings.consumption_l_day = Some(cons);
        }
        let mut base = settings.tank_base_m.unwrap_or(2.8);
        ui.label("Base da caixa (m):");
        if ui
            .add(
                egui::DragValue::new(&mut base)
                    .range(1.0..=15.0)
                    .speed(0.05),
            )
            .changed()
        {
            settings.tank_base_m = Some(base);
        }
    });
    ui.add_space(6.0);
    let Some(cold) = cold else {
        ui.label(
            RichText::new("Adicione aparelhos sanitários na planta para dimensionar água fria.")
                .color(MUTED),
        );
        return;
    };
    ui.label(
        RichText::new(format!(
            "Reservatório: {} L comerciais ({} compartimento(s){}) · {} L/dia para {} morador(es).",
            dec(cold.tank_l, 0),
            cold.compartments,
            if cold.lower_l > 0.0 {
                format!(
                    ": inf. {} L / sup. {} L, {} bombas, recalque {} L/min",
                    dec(cold.lower_l, 0),
                    dec(cold.upper_l, 0),
                    cold.pumps,
                    dec(cold.refill_flow_l_min, 1)
                )
            } else {
                String::new()
            },
            dec(cold.daily_l, 0),
            cold.residents
        ))
        .font(strong(12.5)),
    );
    ui.add_space(6.0);
    egui::Grid::new("plumbing_cold_outlets")
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for h in [
                "Ponto",
                "Cômodo",
                "Estática (m)",
                "Perda Colebrook (m)",
                "Dinâmica (mca)",
                "Situação",
            ] {
                ui.label(RichText::new(h).font(strong(12.0)));
            }
            ui.end_row();
            for o in &cold.network.outlets {
                ui.label(o.fixture.label());
                ui.label(o.room.as_deref().unwrap_or("—"));
                ui.label(dec(o.static_m, 2));
                ui.label(dec(o.loss_m, 2));
                ui.label(dec(o.pressure_m, 2));
                let col = match o.state {
                    Pressure::Good => ACCENT_TEXT,
                    Pressure::Weak => WARNING,
                    Pressure::Low => DANGER,
                };
                ui.label(RichText::new(o.state.label()).color(col));
                ui.end_row();
            }
        });
    if let Some(hot) = hot {
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "Água Quente · {} ({} L/dia)",
                hot.heater.label(),
                dec(hot.daily_l, 0)
            ))
            .font(strong(12.5)),
        );
        for line in hot.notes.iter().chain(&hot.warnings) {
            ui.label(RichText::new(format!("• {line}")).size(11.5).color(MUTED));
        }
    }
}

fn draw_sewage_tab(
    ui: &mut Ui,
    sew: Option<&crate::domain::plumbing::sewage::Sewage>,
    sep: Option<&crate::domain::plumbing::septic::SepticDesign>,
) {
    let Some(sew) = sew else {
        ui.label(RichText::new("Nenhum aparelho com ponto de esgoto ainda.").color(MUTED));
        return;
    };
    ui.label(
        RichText::new(format!(
            "Total {} UHC · Coletor predial DN {} ({} UHC cap.) · Tubo queda DN {} · Vent. DN {} · Destino: {}",
            dec(sew.total_uhc, 0),
            dec(sew.main_dn, 0),
            dec(sew.main_capacity_uhc, 0),
            dec(sew.stack_dn, 0),
            dec(sew.vent_stack_dn, 0),
            match sew.outfall {
                Outfall::PublicSewer => "Rede pública",
                Outfall::Septic => "Fossa séptica",
            }
        ))
        .font(strong(12.5)),
    );
    ui.add_space(6.0);
    egui::Grid::new("plumbing_sewage_devices")
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for h in [
                "Dispositivo",
                "Tipo",
                "Cômodo",
                "DN (mm)",
                "Profundidade (m)",
            ] {
                ui.label(RichText::new(h).font(strong(12.0)));
            }
            ui.end_row();
            for d in &sew.devices {
                ui.label(&d.label);
                ui.label(d.kind.label());
                ui.label(d.room.as_deref().unwrap_or("—"));
                ui.label(dec(d.dn, 0));
                ui.label(d.depth_m.map_or_else(|| "—".to_owned(), |z| dec(z, 2)));
                ui.end_row();
            }
        });
    if let Some(s) = sep {
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "Fossa Séptica (NBR 7229 / 13969): tanque {} L ({} × {} × {} m) · {} sumidouro(s) Ø{} × {} m.",
                dec(s.volume_l, 0),
                dec(s.length_m, 2),
                dec(s.width_m, 2),
                dec(s.depth_m, 2),
                s.soakaway_count,
                dec(s.soakaway_diameter_m, 2),
                dec(s.soakaway_height_m, 2)
            ))
            .size(12.0),
        );
    }
    for w in &sew.warnings {
        ui.label(RichText::new(format!("• {w}")).size(11.5).color(WARNING));
    }
}

fn draw_rain_tab(ui: &mut Ui, rain: Option<&crate::domain::plumbing::rainwater::Rainwater>) {
    let Some(rain) = rain else {
        ui.label(
            RichText::new("Desenhe cobertura ou paredes para dimensionar águas pluviais.")
                .color(MUTED),
        );
        return;
    };
    ui.label(
        RichText::new(format!(
            "Chuva {} mm/h · Área {} m² · Vazão {} L/min · Cisterna {} L",
            dec(rain.intensity_mm_h, 0),
            dec(rain.roof_area_m2, 1),
            dec(rain.total_flow_l_min, 0),
            dec(rain.cistern_l, 0),
        ))
        .font(strong(12.5)),
    );
    ui.label(
        RichText::new(format!(
            "Condutor horizontal pluvial (NBR 10844, lâmina <= 2/3): DN {} a {}% (lâmina {}%, v = {} m/s)",
            dec(rain.horizontal_drain_mm, 0),
            dec(rain.horizontal_slope * 100.0, 1),
            dec(rain.horizontal_fill_ratio * 100.0, 0),
            dec(rain.horizontal_velocity_m_s, 2),
        ))
        .color(ACCENT_TEXT),
    );
    ui.add_space(6.0);
    egui::Grid::new("plumbing_rain_gutters")
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for h in [
                "Cobertura",
                "Área (m²)",
                "Vazão (L/min)",
                "Calha Ø",
                "Descidas",
                "Condutor Ø",
            ] {
                ui.label(RichText::new(h).font(strong(12.0)));
            }
            ui.end_row();
            for g in &rain.gutters {
                ui.label(&g.roof);
                ui.label(dec(g.area_m2, 1));
                ui.label(dec(g.flow_l_min, 0));
                ui.label(format!("{} mm", dec(g.gutter_mm, 0)));
                ui.label(format!("{}/{}", g.downpipes.len(), g.downpipes_needed));
                ui.label(format!("{} mm", dec(g.downpipe_mm, 0)));
                ui.end_row();
            }
        });
    for w in &rain.warnings {
        ui.label(RichText::new(format!("• {w}")).size(11.5).color(WARNING));
    }
}

fn draw_fire_tab(
    ui: &mut Ui,
    settings: &mut crate::domain::plumbing::PlumbingSettings,
    fire: Option<&crate::domain::plumbing::hydrant::HydrantDesign>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut settings.fire_enabled, "Ativar hidrantes CBPMESP IT-22");
        let mut col = settings.fire_occupation_col.unwrap_or(1);
        ui.label("Coluna ocupação (1..5):");
        if ui
            .add(egui::DragValue::new(&mut col).range(1..=5))
            .changed()
        {
            settings.fire_occupation_col = Some(col);
        }
        let mat_cur = settings
            .fire_pipe_material
            .clone()
            .unwrap_or_else(|| "steel-wet".to_owned());
        egui::ComboBox::from_id_salt("it22_pipe_mat")
            .selected_text(&mat_cur)
            .width(110.0)
            .show_ui(ui, |ui| {
                for m in ["steel-wet", "steel", "copper", "pvc", "pex"] {
                    if ui.selectable_label(mat_cur == m, m).clicked() {
                        settings.fire_pipe_material = Some(m.to_owned());
                    }
                }
            });
    });
    ui.add_space(6.0);
    let Some(fire) = fire else {
        ui.label(
            RichText::new(
                "Hidrantes IT-22 desativados para edificações pequenas (< 750 m² e < 4 pavimentos). Marque a opção acima para simular/dimensionar.",
            )
            .color(MUTED),
        );
        return;
    };
    ui.label(
        RichText::new(format!(
            "Tipo {} (Tabela 2) · Área {:.0} m² · RTI = {:.0} m³ · {} = {:.0} L/min",
            fire.system_type,
            fire.built_area_m2,
            fire.reserve_m3,
            crate::domain::plumbing::hydrant::jets_text(fire.jets),
            fire.design_flow_l_min
        ))
        .font(strong(12.5)),
    );
    ui.label(format!(
        "Tubo DN {:.0} ({}, Hazen-Williams C = {:.0}) · v = {} m/s · Esguicho {:.0} mca · Alt. manométrica {:.1} mca",
        fire.main_dn_mm,
        fire.pipe_material,
        fire.hazen_c,
        dec(fire.velocity_m_s, 2),
        fire.nozzle_head_mca,
        fire.required_head_mca
    ));
    for w in &fire.warnings {
        ui.label(RichText::new(format!("• {w}")).size(11.5).color(WARNING));
    }
    for n in &fire.notes {
        ui.label(RichText::new(format!("• {n}")).size(11.5).color(MUTED));
    }
}

fn severity_color(severity: TopologySeverity) -> egui::Color32 {
    match severity {
        TopologySeverity::Error => egui::Color32::from_rgb(198, 40, 40),
        TopologySeverity::Warning => WARNING,
    }
}

fn draw_topology_tab(ui: &mut Ui, analysis: &NetworkAnalysis) {
    ui.label(
        RichText::new(format!(
            "{} trecho(s) em {} rede(s) · {} m · {} conexão(ões) · {} erro(s) · {} alerta(s){}",
            analysis.pipes.len(),
            analysis.components.len(),
            dec(analysis.total_length_m, 2),
            analysis.fittings.len(),
            analysis.errors(),
            analysis.warnings(),
            if analysis.preview {
                " · rede sintetizada dos projetos (use Gerar tubos 3D para trazê-la ao modelo)"
            } else {
                ""
            }
        ))
        .font(strong(12.5)),
    );
    ui.add_space(6.0);
    egui::Grid::new("plumbing_networks")
        .striped(true)
        .spacing([14.0, 5.0])
        .show(ui, |ui| {
            for head in [
                "Rede",
                "Trechos",
                "Comprimento (m)",
                "Alimentação/destino",
                "Pontas abertas",
            ] {
                ui.label(RichText::new(head).font(strong(12.0)));
            }
            ui.end_row();
            for c in &analysis.components {
                ui.label(format!("{} #{}", c.system.label(), c.index + 1));
                ui.label(c.runs.len().to_string());
                ui.label(dec(c.length_m, 2));
                ui.label(if c.system.is_gravity() {
                    if c.has_outfall {
                        "com destino"
                    } else {
                        "sem destino"
                    }
                } else if c.has_source {
                    "alimentada"
                } else {
                    "sem alimentação"
                });
                ui.label(c.open_ends.to_string());
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    ui.label(RichText::new("Conexões derivadas da geometria").font(strong(12.5)));
    egui::Grid::new("plumbing_fittings")
        .striped(true)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for head in ["Sistema", "Conexão", "Bitola", "Qtd."] {
                ui.label(RichText::new(head).font(strong(12.0)));
            }
            ui.end_row();
            for (system, kind, size, n) in analysis.fitting_summary() {
                ui.label(system.label());
                ui.label(kind.label());
                ui.label(size);
                ui.label(n.to_string());
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    if analysis.issues.is_empty() {
        ui.label(
            RichText::new(
                "Rede contínua, alimentada, sem ligações cruzadas e com caimentos corretos.",
            )
            .color(ACCENT_TEXT),
        );
    } else {
        for issue in &analysis.issues {
            ui.label(
                RichText::new(format!("• [{}] {}", issue.system.label(), issue.message))
                    .color(severity_color(issue.severity)),
            );
        }
    }
}

fn draw_equipment_tab(
    ui: &mut Ui,
    settings: &mut crate::domain::plumbing::PlumbingSettings,
    analysis: &NetworkAnalysis,
    form: &mut (usize, f64, f64),
    add_request: &mut Option<EquipmentKind>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Inserir:");
        let kinds = EquipmentKind::ALL;
        form.0 = form.0.min(kinds.len() - 1);
        egui::ComboBox::from_id_salt("plumbing_equipment_kind")
            .selected_text(kinds[form.0].label())
            .show_ui(ui, |ui| {
                for (i, kind) in kinds.iter().enumerate() {
                    ui.selectable_value(&mut form.0, i, kind.label());
                }
            });
        ui.label("x (m):");
        ui.add(
            egui::DragValue::new(&mut form.1)
                .speed(0.05)
                .range(-10_000.0..=10_000.0),
        );
        ui.label("y (m):");
        ui.add(
            egui::DragValue::new(&mut form.2)
                .speed(0.05)
                .range(-10_000.0..=10_000.0),
        );
        if primary_button(ui, "Inserir equipamento").clicked() {
            *add_request = Some(kinds[form.0]);
        }
    });
    ui.add_space(6.0);
    if settings.equipment.is_empty() {
        ui.label(
            RichText::new(
                "Nenhum equipamento no modelo. Coloque reservatórios, bombas, registros e caixas sobre a tubulação para a rede saber de onde vem a água e para onde vai o esgoto.",
            )
            .color(MUTED),
        );
    }
    let mut remove: Option<u64> = None;
    egui::Grid::new("plumbing_equipment")
        .striped(true)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            for head in [
                "Equipamento",
                "x (m)",
                "y (m)",
                "Elevação (m)",
                "DN (mm)",
                "Volume / vazão · altura",
                "",
            ] {
                ui.label(RichText::new(head).font(strong(12.0)));
            }
            ui.end_row();
            for e in settings.equipment.iter_mut() {
                ui.label(format!("{} · {}", e.tag(), e.kind.label()));
                ui.add(
                    egui::DragValue::new(&mut e.at.x)
                        .speed(0.05)
                        .range(-10_000.0..=10_000.0),
                );
                ui.add(
                    egui::DragValue::new(&mut e.at.y)
                        .speed(0.05)
                        .range(-10_000.0..=10_000.0),
                );
                ui.add(
                    egui::DragValue::new(&mut e.z_m)
                        .speed(0.05)
                        .range(-10.0..=60.0),
                );
                let mut dn = e.dn_mm.unwrap_or(0.0);
                if ui
                    .add(egui::DragValue::new(&mut dn).speed(1.0).range(0.0..=400.0))
                    .changed()
                {
                    e.dn_mm = (dn >= 15.0).then_some(dn);
                }
                ui.horizontal(|ui| {
                    if e.kind.is_tank() {
                        let mut v = e.volume_l.unwrap_or(1000.0);
                        if ui
                            .add(
                                egui::DragValue::new(&mut v)
                                    .speed(50.0)
                                    .range(50.0..=1_000_000.0)
                                    .suffix(" L"),
                            )
                            .changed()
                        {
                            e.volume_l = Some(v);
                        }
                    } else if e.kind.is_pump() {
                        let mut q = e.flow_l_s.unwrap_or(0.0);
                        if ui
                            .add(
                                egui::DragValue::new(&mut q)
                                    .speed(0.05)
                                    .range(0.0..=200.0)
                                    .suffix(" L/s"),
                            )
                            .changed()
                        {
                            e.flow_l_s = (q >= 0.01).then_some(q);
                        }
                        let mut h = e.head_m.unwrap_or(0.0);
                        if ui
                            .add(
                                egui::DragValue::new(&mut h)
                                    .speed(0.5)
                                    .range(0.0..=300.0)
                                    .suffix(" m"),
                            )
                            .changed()
                        {
                            e.head_m = (h >= 0.5).then_some(h);
                        }
                    } else {
                        ui.label("—");
                    }
                });
                if secondary_button(ui, "Remover").clicked() {
                    remove = Some(e.id);
                }
                ui.end_row();
            }
        });
    if let Some(id) = remove {
        settings.equipment.retain(|e| e.id != id);
    }
    if !analysis.pumps.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new("Bombas").font(strong(12.5)));
        for p in &analysis.pumps {
            ui.label(format!(
                "{}: {} L/s ({}), desnível {} m + perdas {} m = {} m → {} kW{}",
                p.label,
                dec(p.flow_l_s, 2),
                p.flow_basis,
                dec(p.static_head_m, 2),
                dec(p.friction_m, 2),
                dec(p.total_head_m, 2),
                dec(p.power_kw, 2),
                p.motor_cv
                    .map_or_else(String::new, |cv| format!(", motor de {} cv", dec(cv, 2)))
            ));
            if let Some(rec) = p.recommended_dn_mm {
                ui.label(
                    RichText::new(format!("   Recalque por Forchheimer: DN {rec:.0}."))
                        .color(MUTED),
                );
            }
        }
    }
    if let Some(r) = &analysis.reservoir {
        ui.add_space(8.0);
        ui.label(RichText::new("Reservatórios").font(strong(12.5)));
        let ink = if r.utilisation > 1.0 + 1e-9 {
            egui::Color32::from_rgb(198, 40, 40)
        } else {
            ACCENT_TEXT
        };
        ui.label(
            RichText::new(format!(
                "{} L existentes ({} L superior, {} L inferior) para {} L necessários ({} L de consumo + {} L de incêndio).",
                dec(r.provided_l, 0),
                dec(r.upper_l, 0),
                dec(r.lower_l, 0),
                dec(r.required_l, 0),
                dec(r.drinking_required_l, 0),
                dec(r.fire_required_l, 0)
            ))
            .color(ink),
        );
    }
    let equipment_issues: Vec<_> = analysis
        .issues
        .iter()
        .filter(|i| i.equipment_id.is_some())
        .collect();
    if !equipment_issues.is_empty() {
        ui.add_space(6.0);
        for issue in equipment_issues {
            ui.label(
                RichText::new(format!("• {}", issue.message)).color(severity_color(issue.severity)),
            );
        }
    }
}
