//! Comprehensive Plumbing & Fire Protection dialog (`DocDialog::Plumbing`), T-39:
//! - Tab 0: Água Fria & Quente (NBR 5626, Colebrook-White, Reservatórios Sup./Inf., Pressões);
//! - Tab 1: Esgoto & Fossa (NBR 8160 Tabelas 1, 2, 6, 7 + Fossa NBR 7229/13969);
//! - Tab 2: Águas Pluviais & Cisterna (NBR 10844, SkeletonRoof, condutor horizontal <= 2/3 cheio);
//! - Tab 3: Incêndio / Hidrantes (CBPMESP IT-22/2025, RTI, Hazen-Williams);
//! - Tab 4: Rede 3D Conectada & Topologia (`RunKind::Pipe`).

use eframe::egui::{self, RichText, Ui};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::widgets::{primary_button, secondary_button};
use crate::domain::plumbing::Heater;
use crate::domain::plumbing::cold_water::cold_water;
use crate::domain::plumbing::hot_water::hot_water;
use crate::domain::plumbing::hydrant::hydrant_design;
use crate::domain::plumbing::network::Pressure;
use crate::domain::plumbing::rainwater::rainwater;
use crate::domain::plumbing::septic::septic_design;
use crate::domain::plumbing::sewage::{Outfall, sewage};
use crate::domain::plumbing::topology::{sync_plumbing_runs, validate_plumbing_runs};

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
        let topo = validate_plumbing_runs(&self.project);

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
                    _ => draw_topology_tab(ui, &topo),
                });
            });

        ctx.data_mut(|d| d.insert_temp(tab_id, tab));
        if settings != self.project.plumbing {
            let prev = self.project.clone();
            self.project.plumbing = settings;
            self.record_change(prev);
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
            "Tipo {} (Tabela 2) · Área {:.0} m² · RTI = {:.0} m³ · 2 jatos = {:.0} L/min",
            fire.system_type, fire.built_area_m2, fire.reserve_m3, fire.design_flow_l_min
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

fn draw_topology_tab(
    ui: &mut Ui,
    topo: &crate::domain::plumbing::topology::PlumbingTopologyReport,
) {
    ui.label(
        RichText::new(format!(
            "Segmentos 3D: {} ({} m totais; {} conexões 2 vias, {} tês >=3 vias, {} contra-declives, {} isolados)",
            topo.run_count,
            dec(topo.total_length_m, 2),
            topo.junction_fittings,
            topo.tee_fittings,
            topo.slope_violations,
            topo.disconnected_endpoints / 2
        ))
        .font(strong(12.5)),
    );
    ui.add_space(6.0);
    egui::Grid::new("plumbing_topology_systems")
        .striped(true)
        .spacing([14.0, 5.0])
        .show(ui, |ui| {
            ui.label(RichText::new("Sistema").font(strong(12.0)));
            ui.label(RichText::new("Comprimento 3D (m)").font(strong(12.0)));
            ui.end_row();
            for (sys, len) in &topo.by_system_m {
                ui.label(sys);
                ui.label(dec(*len, 2));
                ui.end_row();
            }
        });
    if topo.issues.is_empty() {
        ui.add_space(4.0);
        ui.label(
            RichText::new("Rede topologicamente contínua e com caimentos corretos.")
                .color(ACCENT_TEXT),
        );
    } else {
        for iss in &topo.issues {
            ui.label(RichText::new(format!("• [{}] {}", iss.system, iss.message)).color(WARNING));
        }
    }
}
