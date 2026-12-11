//! "Conforto e Desempenho (NBR 15575)" dialog (Section G / Milestone M8):
//! - Tab 0: Sun path and shadows on the lot (#130)
//! - Tab 1: Thermal performance — NBR 15575 simplified method & NBR 15220 (#131)
//! - Tab 2: Natural lighting and ventilation ratios per room (#132)
//! - Tab 3: Acoustic estimate of walls and floors — NBR 15575-3 / 15575-4 (#133)
//! - Tab 4: Residential energy use estimate & photovoltaic offset (#134)

use crate::domain::decimal::DecimalCommas;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::widgets::{secondary_button, toggle_pill};
use crate::domain::{
    comfort::{
        acoustic::{
            AcousticSettings, FloorAcousticTreatment, FloorCeilingAcoustic, GlazingAcousticClass,
            NoiseClass, acoustic_report,
        },
        daylight::{RoomDaylightVentilation, daylight_ventilation_report},
        energy::{EnergyReport, EnergySettings, UsageProfile, energy_report},
        solar::{
            SolarSettings, SolarStudyReport, SunPathCurve, cardinal_direction, days_in_month,
            format_date_short, format_hour, solar_study_report,
        },
        thermal::{RoofCeilingKind, RoofInsulationKind, ThermalSettings, thermal_report},
    },
    plumbing::Heater,
    verdict::Light,
};

const TAB_NAMES: [&str; 6] = [
    "Sol e sombras",
    "Térmico (NBR 15575)",
    "Iluminação e ventilação",
    "Acústico (NBR 15575)",
    "Energia e solar FV",
    "SPDA · Insolação · 3D",
];

const MONTH_NAMES: [&str; 12] = [
    "Janeiro",
    "Fevereiro",
    "Março",
    "Abril",
    "Maio",
    "Junho",
    "Julho",
    "Agosto",
    "Setembro",
    "Outubro",
    "Novembro",
    "Dezembro",
];

impl FloorPlanApp {
    pub(super) fn comfort_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Comfort {
            return;
        }
        let mut open = true;
        let tab_id = egui::Id::unique("trazo_comfort_dialog_tab");
        let mut active_tab: usize = ctx.data(|d| d.get_temp(tab_id)).unwrap_or(0);
        if active_tab >= TAB_NAMES.len() {
            active_tab = 0;
        }
        let mut open_dialog: Option<DocDialog> = None;

        egui::Window::new("Conforto e Desempenho (NBR 15575)")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(860.0)
            .default_height(620.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (idx, name) in TAB_NAMES.iter().enumerate() {
                        if toggle_pill(ui, name, active_tab == idx, name).clicked() {
                            active_tab = idx;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if secondary_button(ui, "Local da obra (mapa)").clicked() {
                            open_dialog = Some(DocDialog::LocationMap);
                        }
                        if secondary_button(ui, "Local e clima").clicked() {
                            open_dialog = Some(DocDialog::Codes);
                        }
                    });
                });
                ui.separator();

                match active_tab {
                    0 => self.comfort_solar_tab(ui),
                    1 => self.comfort_thermal_tab(ui),
                    2 => self.comfort_daylight_tab(ui, &mut open_dialog),
                    3 => self.comfort_acoustic_tab(ui),
                    4 => self.comfort_energy_tab(ui, &mut open_dialog),
                    _ => self.comfort_advanced_simulations_tab(ui),
                }
            });

        ctx.data_mut(|d| {
            d.insert_temp(tab_id, active_tab);
        });
        if let Some(target) = open_dialog {
            self.active_doc_dialog = target;
        } else if !open {
            self.active_doc_dialog = DocDialog::None;
        }
    }

    fn comfort_solar_tab(&mut self, ui: &mut Ui) {
        let before = self.project.comfort.solar;
        let mut settings: SolarSettings = before;

        // Top toggle & solstice presets.
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(
                &mut settings.show_shadows_on_plan,
                "Mostrar sombras na planta e prancha",
            );
            ui.checkbox(&mut settings.show_sun_badge, "Selo solar no canvas");
            ui.separator();
            ui.label(RichText::new("Momentos de referência:").font(strong(12.0)));
            for (label, m, d, h) in [
                ("21 Jun 09h", 6u8, 21u8, 9.0),
                ("21 Jun 15h", 6, 21, 15.0),
                ("21 Dez 09h", 12, 21, 9.0),
                ("21 Dez 15h", 12, 21, 15.0),
                ("Equinócio 12h", 3, 21, 12.0),
            ] {
                let active =
                    settings.month == m && settings.day == d && (settings.hour - h).abs() < 0.05;
                if toggle_pill(ui, label, active, label).clicked() {
                    settings.month = m;
                    settings.day = d;
                    settings.hour = h;
                    settings.show_shadows_on_plan = true;
                }
            }
        });

        ui.add_space(6.0);

        // Date, hour, solar time & north override controls.
        ui.horizontal_wrapped(|ui| {
            ui.label("Mês:");
            let month_idx = settings.month.clamp(1, 12) as usize - 1;
            egui::ComboBox::from_id_salt("solar_month")
                .selected_text(MONTH_NAMES[month_idx])
                .show_ui(ui, |ui| {
                    for (i, name) in MONTH_NAMES.iter().enumerate() {
                        if ui
                            .selectable_label(month_idx == i, *name)
                            .clicked()
                        {
                            settings.month = (i + 1) as u8;
                            settings.day = settings.day.min(days_in_month(settings.month));
                        }
                    }
                });

            ui.label("Dia:");
            let max_day = days_in_month(settings.month);
            let mut day_i32 = i32::from(settings.day.clamp(1, max_day));
            if ui
                .add(egui::DragValue::new(&mut day_i32).range(1..=i32::from(max_day)))
                .changed()
            {
                settings.day = day_i32 as u8;
            }

            ui.label("Hora:");
            ui.add(
                egui::Slider::new(&mut settings.hour, 5.0..=19.5)
                    .step_by(0.25)
                    .custom_formatter(|v, _| format_hour(v)),
            );

            ui.checkbox(&mut settings.use_solar_time, "Hora solar aparente")
                .on_hover_text(
                    "Desmarcado usa a hora legal local (com Equação do Tempo e longitude). Marcado fixa o meio-dia solar em 12:00.",
                );
        });

        ui.horizontal_wrapped(|ui| {
            let mut has_override = settings.north_override_deg.is_some();
            if ui
                .checkbox(&mut has_override, "Sobrescrever ângulo do Norte:")
                .changed()
            {
                settings.north_override_deg = if has_override { Some(0.0) } else { None };
            }
            if let Some(ref mut deg) = settings.north_override_deg {
                ui.add(
                    egui::DragValue::new(deg)
                        .speed(1.0)
                        .range(0.0..=359.5)
                        .suffix("°"),
                );
            }
        });

        let sanitized = settings.sanitized();
        if sanitized != before {
            let previous = self.project.clone();
            self.project.comfort.solar = sanitized;
            self.record_change(previous);
        }

        let report = solar_study_report(&self.project);
        ui.add_space(6.0);
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.columns(2, |cols| {
                // Left column: interactive stereographic Sun Path Chart (Carta Solar).
                cols[0].label(
                    RichText::new("Carta Solar Estereográfica (21/06 · Equinócio · 21/12)")
                        .font(strong(12.5)),
                );
                cols[0].add_space(4.0);
                paint_sun_path_chart(&mut cols[0], &report);

                // Right column: site, north & instantaneous solar data.
                let right = &mut cols[1];
                right.label(RichText::new("Posição do Sol e Sombreamento").font(strong(12.5)));
                right.add_space(4.0);
                right.label(
                    RichText::new(format!(
                        "Local: {} (lat {:.2}°{})",
                        report.location_label,
                        report.latitude_deg,
                        report
                            .longitude_deg
                            .map(|l| format!(", lon {:.2}°", l))
                            .unwrap_or_default()
                    ))
                    .size(12.0),
                );
                right.label(
                    RichText::new(format!(
                        "Origem das coordenadas: {}",
                        report.location_source.label()
                    ))
                    .size(11.0)
                    .color(TEXT_2),
                );
                right.label(
                    RichText::new(format!(
                        "Norte na planta: {:.1}° horário do topo ({})",
                        report.north_plan_bearing_deg,
                        report.north_source.label()
                    ))
                    .size(11.5),
                );
                right.add_space(6.0);

                let pos = report.position;
                if pos.above_horizon {
                    right.label(
                        RichText::new(format!(
                            "Data/Hora: {} às {} (solar {})",
                            format_date_short(pos.day, pos.month),
                            format_hour(pos.hour_local),
                            format_hour(pos.solar_time_h)
                        ))
                        .font(strong(12.0)),
                    );
                    right.label(format!(
                        "Altura solar: {:.1}° · Azimute: {:.1}° ({})",
                        pos.altitude_deg,
                        pos.azimuth_deg,
                        cardinal_direction(pos.azimuth_deg)
                    ));
                    right.label(format!(
                        "Projeção da sombra: {:.2} m por metro de altura (declinação {:.1}°)",
                        report.shadow_throw_per_m, pos.declination_deg
                    ));
                } else {
                    right.label(
                        RichText::new(format!(
                            "Sol abaixo do horizonte ({:.1}°) às {} em {}.",
                            pos.altitude_deg,
                            format_hour(pos.hour_local),
                            format_date_short(pos.day, pos.month)
                        ))
                        .color(WARNING),
                    );
                }

                if let (Some(sr), Some(ss)) =
                    (report.day_curve.sunrise_h, report.day_curve.sunset_h)
                {
                    right.label(format!(
                        "Nascer: {} · Meio-dia solar: {} (alt. {:.1}°) · Pôr: {} ({:.1} h de dia)",
                        format_hour(sr),
                        format_hour(report.day_curve.solar_noon_h),
                        report.day_curve.noon_altitude_deg,
                        format_hour(ss),
                        report.day_curve.day_length_h
                    ));
                }

                right.add_space(6.0);
                right.label(
                    RichText::new(format!(
                        "Área sombreada total: {:.1} m² ({} polígonos)",
                        report.total_shadow_area_m2,
                        report.shadows.len()
                    ))
                    .size(12.0),
                );
                if let (Some(lot_a), Some(lot_sh), Some(lot_pct)) = (
                    report.lot_area_m2,
                    report.lot_shaded_area_m2,
                    report.lot_shaded_pct,
                ) {
                    right.label(
                        RichText::new(format!(
                            "Sombreamento no lote: {:.1} m² de {:.1} m² ({:.1}%)",
                            lot_sh, lot_a, lot_pct
                        ))
                        .font(strong(12.0)),
                    );
                } else {
                    right.label(
                        RichText::new(
                            "Defina o terreno/lote para calcular a porcentagem sombreada no lote.",
                        )
                        .size(11.0)
                        .color(TEXT_2),
                    );
                }
            });

            ui.add_space(10.0);
            ui.label(
                RichText::new("Resumo dos solstícios (21 Jun e 21 Dez às 09h e 15h)")
                    .font(strong(12.5)),
            );
            ui.add_space(4.0);
            egui::Grid::new("solar_key_moments_grid")
                .striped(true)
                .min_col_width(82.0)
                .show(ui, |ui| {
                    for h in [
                        "Momento",
                        "Altura",
                        "Azimute",
                        "Projeção",
                        "Sombra total",
                        "Lote sombreado",
                    ] {
                        ui.label(RichText::new(h).font(strong(11.5)));
                    }
                    ui.end_row();
                    for km in &report.key_moments {
                        ui.label(&km.label);
                        ui.label(format!("{:.1}°", km.altitude_deg));
                        ui.label(format!("{:.0}° ({})", km.azimuth_deg, km.cardinal));
                        ui.label(format!("{:.2} m/m", km.shadow_throw_per_m));
                        ui.label(format!("{:.1} m²", km.total_shadow_area_m2));
                        match (km.lot_shaded_m2, km.lot_shaded_pct) {
                            (Some(a), Some(p)) => ui.label(format!("{:.1} m² ({:.0}%)", a, p)),
                            _ => ui.label("—"),
                        };
                        ui.end_row();
                    }
                });

            if !report.facades.is_empty() {
                ui.add_space(10.0);
                ui.label(
                    RichText::new("Insolação direta nas fachadas externas").font(strong(12.5)),
                );
                ui.add_space(4.0);
                egui::Grid::new("solar_facades_grid")
                    .striped(true)
                    .min_col_width(78.0)
                    .show(ui, |ui| {
                        for h in [
                            "Parede",
                            "Orientação",
                            "Comp.",
                            "Sol agora",
                            "Horas 21/06",
                            "Horas 21/12",
                        ] {
                            ui.label(RichText::new(h).font(strong(11.5)));
                        }
                        ui.end_row();
                        for f in &report.facades {
                            ui.label(format!("#{}", f.wall_id));
                            ui.label(format!("{:.0}° ({})", f.orientation_deg, f.cardinal));
                            ui.label(format!("{:.2} m", f.length_m));
                            if let Some(inc) = f.incidence_angle_deg {
                                ui.label(
                                    RichText::new(format!("Sim (inc. {:.0}°)", inc))
                                        .color(Color32::from_rgb(196, 108, 0)),
                                );
                            } else {
                                ui.label(RichText::new("Sombra").color(TEXT_2));
                            }
                            ui.label(format!("{:.1} h", f.sun_hours_jun21));
                            ui.label(format!("{:.1} h", f.sun_hours_dec21));
                            ui.end_row();
                        }
                    });
            }
        });
    }

    fn comfort_thermal_tab(&mut self, ui: &mut Ui) {
        let before = self.project.comfort.thermal;
        let mut settings: ThermalSettings = before;

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Absortância fachada (α):").font(strong(12.0)));
            for (lbl, alpha) in [
                ("Branca (0,25)", 0.25),
                ("Clara (0,40)", 0.40),
                ("Média (0,55)", 0.55),
                ("Escura (0,75)", 0.75),
                ("Preta (0,90)", 0.90),
            ] {
                let active = (settings.wall_absorptance - alpha).abs() < 0.03;
                if toggle_pill(ui, lbl, active, lbl).clicked() {
                    settings.wall_absorptance = alpha;
                }
            }
            ui.add(
                egui::DragValue::new(&mut settings.wall_absorptance)
                    .speed(0.01)
                    .range(0.10..=0.98)
                    .prefix("α="),
            );
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Forro/laje cobertura:").font(strong(12.0)));
            egui::ComboBox::from_id_salt("thermal_roof_ceiling")
                .selected_text(settings.roof_ceiling.label())
                .show_ui(ui, |ui| {
                    for kind in RoofCeilingKind::ALL {
                        ui.selectable_value(&mut settings.roof_ceiling, kind, kind.label());
                    }
                });
            ui.checkbox(&mut settings.roof_reflective_foil, "Manta refletiva");
            ui.checkbox(
                &mut settings.roof_ventilated_attic,
                "Ático ventilado (ZB 8)",
            );
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Isolante cobertura:").font(strong(12.0)));
            egui::ComboBox::from_id_salt("thermal_roof_insul")
                .selected_text(settings.roof_insulation.label())
                .show_ui(ui, |ui| {
                    for kind in RoofInsulationKind::ALL {
                        if ui
                            .selectable_value(&mut settings.roof_insulation, kind, kind.label())
                            .clicked()
                            && kind != RoofInsulationKind::None
                            && settings.roof_insulation_cm < 1.0
                        {
                            settings.roof_insulation_cm = 5.0;
                        }
                    }
                });
            if settings.roof_insulation != RoofInsulationKind::None {
                ui.add(
                    egui::DragValue::new(&mut settings.roof_insulation_cm)
                        .speed(0.5)
                        .range(0.5..=20.0)
                        .suffix(" cm"),
                );
            }
            ui.separator();
            let mut override_roof_alpha = settings.roof_absorptance_override.is_some();
            if ui
                .checkbox(&mut override_roof_alpha, "Sobrescrever α cobertura:")
                .changed()
            {
                settings.roof_absorptance_override = if override_roof_alpha {
                    Some(0.40)
                } else {
                    None
                };
            }
            if let Some(ref mut a) = settings.roof_absorptance_override {
                ui.add(egui::DragValue::new(a).speed(0.01).range(0.10..=0.98));
            }
        });

        let sanitized = settings.sanitized();
        if sanitized != before {
            let previous = self.project.clone();
            self.project.comfort.thermal = sanitized;
            self.record_change(previous);
        }

        let report = thermal_report(&self.project);
        ui.add_space(6.0);
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            // Bioclimatic zone banner.
            ui.horizontal_wrapped(|ui| {
                let status_txt = if report.overall_pass {
                    "APROVADO (NBR 15575)"
                } else {
                    "REPROVADO (NBR 15575)"
                };
                ui.label(
                    RichText::new(status_txt)
                        .font(strong(13.0))
                        .color(light_color(report.overall_light)),
                );
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} · {}",
                        report.location_label, report.zone_summary
                    ))
                    .font(strong(12.0)),
                );
            });
            if report.zone_is_fallback {
                ui.label(
                    RichText::new(
                        "Aviso: cidade/zona bioclimática não definida em Local e clima — usando ZB 3 como referência.",
                    )
                    .size(11.5)
                    .color(WARNING),
                );
            }
            for tip in &report.zone_strategies {
                ui.label(RichText::new(format!("• {tip}")).size(11.5).color(TEXT_2));
            }

            ui.add_space(8.0);
            ui.label(
                RichText::new("Paredes externas — NBR 15575-4 (Tabelas 11 e 12)")
                    .font(strong(12.5)),
            );
            ui.add_space(4.0);
            for (idx, w) in report.walls.iter().enumerate() {
                egui::Frame::new()
                    .fill(PANEL_ALT)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(4.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} ({:.1} cm)",
                                    w.assembly_name,
                                    w.total_thickness_m * 100.0
                                ))
                                .font(strong(12.0)),
                            );
                            ui.label(
                                RichText::new(w.level.label())
                                    .font(strong(11.5))
                                    .color(light_color(w.light)),
                            );
                        });
                        ui.label(
                            RichText::new(format!(
                                "U = {:.2} W/(m²·K) [máx. {:.1}] · C_T = {:.0} kJ/(m²·K) [{}] · Atraso φ = {:.1} h · FS_o = {:.1}% · R_T = {:.2} m²·K/W",
                                w.u_value_w_m2k,
                                w.u_limit_w_m2k,
                                w.thermal_capacity_kj_m2k,
                                w.ct_limit_kj_m2k
                                    .map(|m| format!("mín. {:.0}", m))
                                    .unwrap_or_else(|| "sem mín. ZB 8".to_owned()),
                                w.thermal_delay_h,
                                w.solar_factor_pct,
                                w.r_total_m2k_w,
                            ))
                            .size(11.5),
                        );
                        ui.label(RichText::new(&w.recommendation).size(11.5).color(TEXT_2));
                        egui::CollapsingHeader::new(format!(
                            "Camadas da parede ({}) — R_si = 0,13 · R_se = 0,04",
                            w.layers.len()
                        ))
                        .id_salt(("thermal_wall_layers", idx))
                        .show(ui, |ui| {
                            egui::Grid::new(("thermal_wall_grid", idx))
                                .striped(true)
                                .min_col_width(64.0)
                                .show(ui, |ui| {
                                    for h in ["Camada", "e (cm)", "λ", "ρ", "R", "C_T"] {
                                        ui.label(RichText::new(h).font(strong(11.0)));
                                    }
                                    ui.end_row();
                                    for l in &w.layers {
                                        ui.label(&l.name);
                                        ui.label(format!("{:.1}", l.thickness_m * 100.0));
                                        ui.label(
                                            l.conductivity_w_mk
                                                .map(|v| format!("{v:.3}"))
                                                .unwrap_or_else(|| "eq.".to_owned()),
                                        );
                                        ui.label(format!("{:.0}", l.density_kg_m3));
                                        ui.label(format!("{:.3}", l.resistance_m2k_w));
                                        ui.label(format!("{:.1}", l.capacity_kj_m2k));
                                        ui.end_row();
                                    }
                                });
                        });
                    });
                ui.add_space(4.0);
            }

            ui.add_space(8.0);
            ui.label(
                RichText::new("Coberturas — NBR 15575-5 (Tabela 14 · fluxo descendente)")
                    .font(strong(12.5)),
            );
            ui.add_space(4.0);
            for (idx, r) in report.roofs.iter().enumerate() {
                egui::Frame::new()
                    .fill(PANEL_ALT)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(4.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} · {} + {}",
                                    r.label, r.tile_label, r.ceiling_label
                                ))
                                .font(strong(12.0)),
                            );
                            ui.label(
                                RichText::new(r.level.label())
                                    .font(strong(11.5))
                                    .color(light_color(r.light)),
                            );
                        });
                        ui.label(
                            RichText::new(format!(
                                "U = {:.2} W/(m²·K) [M ≤ {:.2} · I ≤ {:.2} · S ≤ {:.2}] · U_inv = {:.2} · α = {:.2} · φ = {:.1} h · FS_o = {:.1}%",
                                r.u_value_w_m2k,
                                r.u_limit_min,
                                r.u_limit_inter,
                                r.u_limit_sup,
                                r.u_ascending_w_m2k,
                                r.absorptance,
                                r.thermal_delay_h,
                                r.solar_factor_pct,
                            ))
                            .size(11.5),
                        );
                        ui.label(RichText::new(&r.recommendation).size(11.5).color(TEXT_2));
                        egui::CollapsingHeader::new(format!(
                            "Camadas da cobertura ({}) — R_si = 0,17 · R_se = 0,04",
                            r.layers.len()
                        ))
                        .id_salt(("thermal_roof_layers", idx))
                        .show(ui, |ui| {
                            egui::Grid::new(("thermal_roof_grid", idx))
                                .striped(true)
                                .min_col_width(64.0)
                                .show(ui, |ui| {
                                    for h in ["Camada", "e (cm)", "λ", "R", "C_T"] {
                                        ui.label(RichText::new(h).font(strong(11.0)));
                                    }
                                    ui.end_row();
                                    for l in &r.layers {
                                        ui.label(&l.name);
                                        ui.label(format!("{:.1}", l.thickness_m * 100.0));
                                        ui.label(
                                            l.conductivity_w_mk
                                                .map(|v| format!("{v:.3}"))
                                                .unwrap_or_else(|| "eq.".to_owned()),
                                        );
                                        ui.label(format!("{:.3}", l.resistance_m2k_w));
                                        ui.label(format!("{:.1}", l.capacity_kj_m2k));
                                        ui.end_row();
                                    }
                                });
                        });
                    });
                ui.add_space(4.0);
            }
        });
    }

    fn comfort_daylight_tab(&mut self, ui: &mut Ui, open_dialog: &mut Option<DocDialog>) {
        let mut show = self.project.comfort.daylight.show_ratios_on_plan;
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(
                    &mut show,
                    "Mostrar taxas de iluminação e ventilação em cada cômodo na planta e prancha",
                )
                .changed()
            {
                let previous = self.project.clone();
                self.project.comfort.daylight.show_ratios_on_plan = show;
                self.record_change(previous);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_button(ui, "Códigos de obra (#73)").clicked() {
                    *open_dialog = Some(DocDialog::Codes);
                }
            });
        });

        let report = daylight_ventilation_report(&self.project);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "Cômodos: {} · Aprovados: {} · Atenção: {} · Reprovados: {} · Ventilação cruzada: {}",
                    report.rooms.len(),
                    report.passing_count,
                    report.warning_count,
                    report.failing_count,
                    report.cross_ventilated_count,
                ))
                .font(strong(12.0))
                .color(light_color(report.overall_light)),
            );
        });
        if report.uses_reference_fallback {
            ui.label(
                RichText::new(
                    "Código ativo sem tabela de compartimentos ('generic') — exibindo limites de referência COE-BR / NBR 15575 (1/8 iluminação, 1/16 ventilação para permanência prolongada). Ative o preset Brasil em Normas para alimentar diretamente o Semáforo.",
                )
                .size(11.0)
                .color(TEXT_2),
            );
        }
        ui.add_space(6.0);
        ui.separator();

        if report.rooms.is_empty() {
            ui.label(
                RichText::new(
                    "Desenhe cômodos e insira janelas nas paredes externas para ver as taxas.",
                )
                .color(TEXT_2),
            );
            return;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("comfort_daylight_grid")
                .striped(true)
                .min_col_width(68.0)
                .show(ui, |ui| {
                    for h in [
                        "Cômodo",
                        "Área",
                        "Janelas ext.",
                        "Iluminação",
                        "Ventilação útil",
                        "Cruzada",
                        "Status",
                    ] {
                        ui.label(RichText::new(h).font(strong(11.5)));
                    }
                    ui.end_row();
                    for r in &report.rooms {
                        ui.label(RichText::new(&r.room_name).font(strong(11.5)))
                            .on_hover_text(format!("{} — {}", r.category_label, r.rule_source));
                        ui.label(format!("{:.1} m²", r.floor_area_m2));
                        let orient_summary: String = r
                            .openings
                            .iter()
                            .map(|o| {
                                format!(
                                    "{} ({:.2}m² {})",
                                    if o.open_span {
                                        "Vão livre"
                                    } else {
                                        o.window_type.short_label()
                                    },
                                    o.area_m2,
                                    o.cardinal
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        ui.label(format!("{} ({:.2} m²)", r.openings.len(), r.window_area_m2))
                            .on_hover_text(if orient_summary.is_empty() {
                                "Sem janela externa".to_owned()
                            } else {
                                orient_summary
                            });

                        let light_txt = format!(
                            "{:.1}% ({}) [mín. {:.1}%]",
                            r.light_ratio * 100.0,
                            RoomDaylightVentilation::format_fraction(r.light_ratio),
                            r.light_min * 100.0,
                        )
                        .decimal_commas();
                        ui.label(RichText::new(light_txt).color(light_color(r.light_status)));

                        let vent_txt = format!(
                            "{:.1}% ({}) [mín. {:.1}%]",
                            r.vent_ratio * 100.0,
                            RoomDaylightVentilation::format_fraction(r.vent_ratio),
                            r.vent_min * 100.0,
                        )
                        .decimal_commas();
                        ui.label(RichText::new(vent_txt).color(light_color(r.vent_status)));

                        ui.label(if r.cross_ventilation { "Sim" } else { "Não" });
                        ui.label(
                            RichText::new(r.overall.label())
                                .font(strong(11.5))
                                .color(light_color(r.overall)),
                        )
                        .on_hover_text(&r.suggestion);
                        ui.end_row();
                    }
                });

            let issues: Vec<_> = report
                .rooms
                .iter()
                .filter(|r| !r.light_passes || !r.vent_passes)
                .collect();
            if !issues.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("Recomendações").font(strong(12.0)));
                for r in issues {
                    ui.label(
                        RichText::new(format!("• {}: {}", r.room_name, r.suggestion))
                            .size(11.5)
                            .color(DANGER),
                    );
                }
            }
        });
    }

    fn comfort_acoustic_tab(&mut self, ui: &mut Ui) {
        let before = self.project.comfort.acoustic;
        let mut settings: AcousticSettings = before;

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Classe de ruído externo:").font(strong(12.0)));
            egui::ComboBox::from_id_salt("acoustic_noise_class")
                .selected_text(settings.noise_class.label())
                .show_ui(ui, |ui| {
                    for nc in NoiseClass::ALL {
                        ui.selectable_value(&mut settings.noise_class, nc, nc.label());
                    }
                });
            ui.label(RichText::new("Vidro da fachada:").font(strong(12.0)));
            egui::ComboBox::from_id_salt("acoustic_glazing")
                .selected_text(settings.glazing.label())
                .show_ui(ui, |ui| {
                    for gl in GlazingAcousticClass::ALL {
                        ui.selectable_value(&mut settings.glazing, gl, gl.label());
                    }
                });
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Tratamento de piso:").font(strong(12.0)));
            egui::ComboBox::from_id_salt("acoustic_floor_treatment")
                .selected_text(settings.floor_treatment.label())
                .show_ui(ui, |ui| {
                    for tr in FloorAcousticTreatment::ALL {
                        ui.selectable_value(&mut settings.floor_treatment, tr, tr.label());
                    }
                });
            ui.label("Contrapiso:");
            ui.add(
                egui::DragValue::new(&mut settings.screed_cm)
                    .speed(0.5)
                    .range(0.0..=15.0)
                    .suffix(" cm"),
            );
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Forro sob laje:").font(strong(12.0)));
            egui::ComboBox::from_id_salt("acoustic_floor_ceiling")
                .selected_text(settings.floor_ceiling.label())
                .show_ui(ui, |ui| {
                    for fc in FloorCeilingAcoustic::ALL {
                        ui.selectable_value(&mut settings.floor_ceiling, fc, fc.label());
                    }
                });
            ui.checkbox(
                &mut settings.evaluate_party_wall,
                "Avaliar paredes cegas externas como geminação (≥ 45 dB)",
            );
        });

        let sanitized = settings.sanitized();
        if sanitized != before {
            let previous = self.project.clone();
            self.project.comfort.acoustic = sanitized;
            self.record_change(previous);
        }

        let report = acoustic_report(&self.project);
        ui.add_space(6.0);
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let status = if report.overall_pass {
                    "ESTIMATIVA APROVADA (NBR 15575)"
                } else {
                    "ATENÇÃO / REPROVADO NA ESTIMATIVA (NBR 15575)"
                };
                ui.label(
                    RichText::new(status)
                        .font(strong(12.5))
                        .color(light_color(report.overall_light)),
                );
                ui.separator();
                ui.label(
                    RichText::new("Estimativa preliminar por lei da massa e composição de aberturas (não substitui ensaio ISO 16283).")
                        .size(11.0)
                        .color(TEXT_2),
                );
            });

            ui.add_space(8.0);
            ui.label(
                RichText::new("Paredes e Fachadas — ABNT NBR 15575-4 (D_2m,nT,w / D_nT,w)")
                    .font(strong(12.5)),
            );
            ui.add_space(4.0);
            egui::Grid::new("comfort_acoustic_walls_grid")
                .striped(true)
                .min_col_width(64.0)
                .show(ui, |ui| {
                    for h in [
                        "Parede",
                        "Papel",
                        "Massa",
                        "Aberturas",
                        "R_w pare.",
                        "R_w conj.",
                        "D_nT,w est.",
                        "Mín.",
                        "Nível",
                    ] {
                        ui.label(RichText::new(h).font(strong(11.0)));
                    }
                    ui.end_row();
                    for w in &report.walls {
                        let id_lbl = if w.wall_id == 0 {
                            w.assembly_name.clone()
                        } else {
                            format!("#{} {}", w.wall_id, w.assembly_name)
                        };
                        ui.label(id_lbl).on_hover_text(&w.recommendation);
                        ui.label(w.role.label());
                        ui.label(format!("{:.0} kg/m²", w.surface_mass_kg_m2));
                        ui.label(format!("{:.0}%", w.opening_ratio_pct));
                        ui.label(format!("{:.0} dB", w.rw_wall_db));
                        ui.label(format!("{:.0} dB", w.rw_composite_db));
                        ui.label(
                            RichText::new(format!("{:.1} dB", w.dntw_estimated_db))
                                .color(light_color(w.light)),
                        );
                        ui.label(format!("≥ {:.0} dB", w.limit_min_db));
                        ui.label(
                            RichText::new(w.level.code())
                                .font(strong(11.0))
                                .color(light_color(w.light)),
                        );
                        ui.end_row();
                    }
                });

            ui.add_space(10.0);
            ui.label(
                RichText::new("Pisos e Lajes — ABNT NBR 15575-3 (Aéreo D_nT,w e Impacto L'_nT,w)")
                    .font(strong(12.5)),
            );
            if !report.multi_storey {
                ui.label(
                    RichText::new(
                        "Projeto térreo: isolamento entre pavimentos não é obrigatório sobre solo, mas exibido como referência para eventual pavimento superior.",
                    )
                    .size(11.0)
                    .color(TEXT_2),
                );
            }
            ui.add_space(4.0);
            egui::Grid::new("comfort_acoustic_floors_grid")
                .striped(true)
                .min_col_width(70.0)
                .show(ui, |ui| {
                    for h in [
                        "Laje / Piso",
                        "Tipo",
                        "Massa",
                        "Aéreo D_nT,w (≥45)",
                        "Impacto L'_nT,w (≤80)",
                        "Nível",
                    ] {
                        ui.label(RichText::new(h).font(strong(11.0)));
                    }
                    ui.end_row();
                    for f in &report.floors {
                        ui.label(&f.label).on_hover_text(&f.recommendation);
                        ui.label(format!("{} {:.0} cm", f.slab_kind_label, f.slab_thickness_cm));
                        ui.label(format!("{:.0} kg/m²", f.surface_mass_kg_m2));
                        ui.label(format!("{:.1} dB ({})", f.dntw_db, f.airborne_level.code()));
                        ui.label(format!("{:.1} dB ({})", f.lntw_db, f.impact_level.code()));
                        ui.label(
                            RichText::new(f.level.label())
                                .font(strong(11.0))
                                .color(light_color(f.light)),
                        );
                        ui.end_row();
                    }
                });

            let rec_walls: Vec<_> = report.walls.iter().filter(|w| !w.passes).take(4).collect();
            let rec_floors: Vec<_> = report.floors.iter().filter(|f| !f.passes).take(3).collect();
            if !rec_walls.is_empty() || !rec_floors.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("Recomendações acústicas").font(strong(12.0)));
                for w in rec_walls {
                    ui.label(
                        RichText::new(format!("• Parede #{}: {}", w.wall_id, w.recommendation))
                            .size(11.5)
                            .color(DANGER),
                    );
                }
                for f in rec_floors {
                    ui.label(
                        RichText::new(format!("• {}: {}", f.label, f.recommendation))
                            .size(11.5)
                            .color(if report.multi_storey { DANGER } else { WARNING }),
                    );
                }
            }
        });
    }

    fn comfort_energy_tab(&mut self, ui: &mut Ui, open_dialog: &mut Option<DocDialog>) {
        let before = self.project.comfort.energy;
        let mut settings: EnergySettings = before;

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Perfil de uso:").font(strong(12.0)));
            egui::ComboBox::from_id_salt("energy_profile")
                .selected_text(settings.profile.label())
                .show_ui(ui, |ui| {
                    for p in UsageProfile::ALL {
                        ui.selectable_value(&mut settings.profile, p, p.label());
                    }
                });

            let mut manual_res = settings.residents_override.is_some();
            if ui.checkbox(&mut manual_res, "Moradores:").changed() {
                settings.residents_override = if manual_res { Some(4) } else { None };
            }
            if let Some(ref mut r) = settings.residents_override {
                ui.add(egui::DragValue::new(r).range(1..=20));
            }

            ui.label("Banho/pessoa:");
            ui.add(
                egui::DragValue::new(&mut settings.shower_minutes_per_person_day)
                    .speed(1.0)
                    .range(2.0..=30.0)
                    .suffix(" min/dia"),
            );
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Ar-condicionado (un.):");
            ui.add(egui::DragValue::new(&mut settings.ac_units).range(0..=12));
            if settings.ac_units > 0 {
                ui.label("Uso:");
                ui.add(
                    egui::DragValue::new(&mut settings.ac_hours_per_day)
                        .speed(0.5)
                        .range(0.5..=24.0)
                        .suffix(" h/dia"),
                );
            }
            ui.label("Tarifa:");
            ui.add(
                egui::DragValue::new(&mut settings.tariff_brl_kwh)
                    .speed(0.01)
                    .range(0.20..=4.00)
                    .prefix("R$ ")
                    .suffix("/kWh"),
            );
            ui.checkbox(&mut settings.include_pv_offset, "Compensação fotovoltaica");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_button(ui, "Solar FV (#126)").clicked() {
                    *open_dialog = Some(DocDialog::Electrical);
                }
            });
        });

        let sanitized = settings.sanitized();
        if sanitized != before {
            let previous = self.project.clone();
            self.project.comfort.energy = sanitized;
            self.record_change(previous);
        }

        let report = energy_report(&self.project);
        ui.add_space(6.0);
        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            // Headline KPIs.
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Consumo estimado: {:.0} kWh/mês ({:.0} kWh/ano) · {} moradores · {:.1} m² · EUI {:.1} kWh/m²·ano [Faixa {}]",
                        report.mean_monthly_consumption_kwh,
                        report.annual_consumption_kwh,
                        report.residents,
                        report.floor_area_m2,
                        report.eui_kwh_m2_year,
                        report.efficiency_band,
                    ))
                    .font(strong(12.0)),
                );
            });
            ui.horizontal_wrapped(|ui| {
                if report.include_pv_offset {
                    ui.label(
                        RichText::new(format!(
                            "Fotovoltaico ({:.2} kWp, {} módulos): gera {:.0} kWh/ano · compensa {:.0}% · conta R$ {:.0}/mês → R$ {:.0}/mês (economia R$ {:.0}/ano · {:.0} kg CO₂/ano evitados)",
                            report.pv_installed_kwp,
                            report.pv_modules,
                            report.annual_pv_generation_kwh,
                            report.pv_offset_pct,
                            report.annual_bill_without_pv_brl / 12.0,
                            report.annual_bill_with_pv_brl / 12.0,
                            report.annual_savings_brl,
                            report.avoided_co2_kg_year,
                        ))
                        .size(11.5)
                        .color(Color32::from_rgb(27, 94, 32)),
                    );
                } else {
                    ui.label(
                        RichText::new(format!(
                            "Conta estimada sem fotovoltaico: R$ {:.0}/mês (R$ {:.0}/ano).",
                            report.annual_bill_without_pv_brl / 12.0,
                            report.annual_bill_without_pv_brl,
                        ))
                        .size(11.5),
                    );
                }
            });
            if report.heater == Heater::Gas {
                ui.label(
                    RichText::new(format!(
                        "Gás GLP (aquecimento de água): {:.1} kg/mês ≈ {:.2} botijão P13/mês (R$ {:.0}/ano).",
                        report.monthly_lpg_kg,
                        report.monthly_lpg_cylinders_p13,
                        report.annual_lpg_cost_brl,
                    ))
                    .size(11.5)
                    .color(WARNING),
                );
            }

            ui.add_space(6.0);
            paint_energy_breakdown_bar(ui, &report);
            ui.add_space(8.0);
            ui.label(
                RichText::new("Balanço mensal (12 meses): Consumo vs Geração Fotovoltaica (kWh)")
                    .font(strong(12.0)),
            );
            paint_monthly_energy_chart(ui, &report);

            ui.add_space(8.0);
            ui.label(RichText::new("Detalhamento por uso final").font(strong(12.0)));
            egui::Grid::new("comfort_energy_items_grid")
                .striped(true)
                .min_col_width(72.0)
                .show(ui, |ui| {
                    for h in ["Categoria", "Item", "Qtd.", "kWh/mês", "kWh/ano", "Origem"] {
                        ui.label(RichText::new(h).font(strong(11.0)));
                    }
                    ui.end_row();
                    for item in &report.items {
                        ui.label(&item.category);
                        ui.label(&item.name);
                        ui.label(format!("{}", item.quantity));
                        ui.label(format!("{:.1}", item.monthly_kwh));
                        ui.label(format!("{:.0}", item.annual_kwh));
                        ui.label(RichText::new(&item.source).size(10.5).color(TEXT_2));
                        ui.end_row();
                    }
                });

            if !report.notes.is_empty() {
                ui.add_space(6.0);
                for n in &report.notes {
                    ui.label(RichText::new(format!("• {n}")).size(11.0).color(TEXT_2));
                }
            }
        });
    }
}

/// Paints a horizontal stacked bar of the 4 energy end-use shares.
fn paint_energy_breakdown_bar(ui: &mut Ui, report: &EnergyReport) {
    let total = report.annual_consumption_kwh.max(1.0);
    let slices = [
        (
            "Eletrodomésticos",
            report.annual_appliances_kwh,
            Color32::from_rgb(37, 99, 235),
        ),
        (
            "Iluminação",
            report.annual_lighting_kwh,
            Color32::from_rgb(245, 158, 11),
        ),
        (
            "Água quente",
            report.annual_water_heating_kwh,
            Color32::from_rgb(220, 38, 38),
        ),
        (
            "Climatização",
            report.annual_hvac_kwh,
            Color32::from_rgb(13, 148, 136),
        ),
    ];

    let bar_w = (ui.available_width() - 8.0).clamp(240.0, 780.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 22.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let mut x = rect.left();
    for (_, val, color) in &slices {
        if *val <= 0.5 {
            continue;
        }
        let w = (val / total) as f32 * rect.width();
        let seg = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w, rect.height()));
        painter.rect_filled(seg, 0.0, *color);
        if w >= 42.0 {
            painter.text(
                seg.center(),
                Align2::CENTER_CENTER,
                format!("{:.0}%", val / total * 100.0),
                FontId::proportional(10.0),
                Color32::WHITE,
            );
        }
        x += w;
    }
    painter.rect_stroke(
        rect,
        2.0,
        Stroke::new(0.8, BORDER),
        egui::StrokeKind::Inside,
    );

    ui.horizontal_wrapped(|ui| {
        for (lbl, val, color) in &slices {
            if *val <= 0.5 {
                continue;
            }
            ui.label(
                RichText::new(format!(
                    "■ {lbl}: {:.0} kWh/mês ({:.0}%)",
                    val / 12.0,
                    val / total * 100.0
                ))
                .size(11.0)
                .color(*color),
            );
        }
    });
}

/// Paints a 12-month dual-bar chart of consumption vs PV generation (kWh).
fn paint_monthly_energy_chart(ui: &mut Ui, report: &EnergyReport) {
    let w = (ui.available_width() - 8.0).clamp(320.0, 780.0);
    let h = 148.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(248, 250, 252));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, BORDER),
        egui::StrokeKind::Inside,
    );

    let max_val = report
        .months
        .iter()
        .map(|m| m.total_consumption_kwh.max(m.pv_generation_kwh))
        .fold(50.0_f64, f64::max)
        * 1.12;

    let pad_l = 40.0;
    let pad_r = 10.0;
    let pad_t = 14.0;
    let pad_b = 22.0;
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + pad_l, rect.top() + pad_t),
        Pos2::new(rect.right() - pad_r, rect.bottom() - pad_b),
    );

    // Baseline and midpoint horizontal guides.
    for frac in [0.0_f32, 0.5, 1.0] {
        let y = plot.bottom() - frac * plot.height();
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(0.6, Color32::from_rgb(203, 213, 225)),
        );
        painter.text(
            Pos2::new(plot.left() - 4.0, y),
            Align2::RIGHT_CENTER,
            format!("{:.0}", max_val * f64::from(frac)),
            FontId::proportional(9.0),
            FAINT,
        );
    }

    let n = report.months.len().max(1) as f32;
    let slot_w = plot.width() / n;
    let bar_w = (slot_w * 0.34).clamp(4.0, 18.0);
    for (i, m) in report.months.iter().enumerate() {
        let cx = plot.left() + (i as f32 + 0.5) * slot_w;
        let cons_h = (m.total_consumption_kwh / max_val) as f32 * plot.height();
        let pv_h = (m.pv_generation_kwh / max_val) as f32 * plot.height();

        let cons_rect = Rect::from_min_max(
            Pos2::new(cx - bar_w - 1.0, plot.bottom() - cons_h),
            Pos2::new(cx - 1.0, plot.bottom()),
        );
        painter.rect_filled(cons_rect, 1.5, Color32::from_rgb(59, 130, 246));

        if report.include_pv_offset && pv_h > 0.5 {
            let pv_rect = Rect::from_min_max(
                Pos2::new(cx + 1.0, plot.bottom() - pv_h),
                Pos2::new(cx + bar_w + 1.0, plot.bottom()),
            );
            painter.rect_filled(pv_rect, 1.5, Color32::from_rgb(34, 197, 94));
        }

        painter.text(
            Pos2::new(cx, plot.bottom() + 10.0),
            Align2::CENTER_CENTER,
            &m.month,
            FontId::proportional(9.5),
            TEXT_2,
        );
    }

    // Legend top-right inside plot.
    painter.text(
        Pos2::new(plot.right() - 4.0, rect.top() + 7.0),
        Align2::RIGHT_CENTER,
        "■ Consumo (azul)   ■ Geração FV (verde)",
        FontId::proportional(9.5),
        TEXT_2,
    );
}

fn light_color(light: Light) -> Color32 {
    match light {
        Light::Green => Color32::from_rgb(27, 94, 32),
        Light::Yellow => Color32::from_rgb(191, 90, 0),
        Light::Red => DANGER,
    }
}

/// Draws an interactive stereographic polar sun-path chart (Carta Solar).
fn paint_sun_path_chart(ui: &mut Ui, report: &SolarStudyReport) {
    let size = Vec2::new(340.0, 300.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, Color32::from_rgb(248, 250, 252));
    painter.rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0, BORDER),
        egui::StrokeKind::Inside,
    );

    let center = Pos2::new(rect.center().x, rect.center().y + 4.0);
    let radius = (rect.width().min(rect.height()) * 0.41).max(40.0);

    // Equidistant polar projection: r = R * (90° - altitude) / 90°, North at top.
    let project = |alt_deg: f64, az_deg: f64| -> Pos2 {
        let r = radius * ((90.0 - alt_deg.clamp(0.0, 90.0)) / 90.0) as f32;
        let a = az_deg.to_radians() as f32;
        Pos2::new(center.x + r * a.sin(), center.y - r * a.cos())
    };

    // Altitude rings (0°, 30°, 60°).
    for (alt, stroke_c) in [
        (0.0, Color32::from_rgb(148, 163, 184)),
        (30.0, Color32::from_rgb(203, 213, 225)),
        (60.0, Color32::from_rgb(203, 213, 225)),
    ] {
        let r = radius * ((90.0 - alt) / 90.0) as f32;
        painter.circle_stroke(center, r, Stroke::new(1.0, stroke_c));
        if alt > 0.0 {
            painter.text(
                Pos2::new(center.x + 3.0, center.y - r + 2.0),
                Align2::LEFT_TOP,
                format!("{alt:.0}°"),
                FontId::proportional(9.0),
                FAINT,
            );
        }
    }

    // Cardinal axes & labels.
    painter.line_segment(
        [
            Pos2::new(center.x - radius, center.y),
            Pos2::new(center.x + radius, center.y),
        ],
        Stroke::new(0.7, Color32::from_rgb(203, 213, 225)),
    );
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - radius),
            Pos2::new(center.x, center.y + radius),
        ],
        Stroke::new(0.7, Color32::from_rgb(203, 213, 225)),
    );
    for (lbl, pos) in [
        ("N", Pos2::new(center.x, center.y - radius - 10.0)),
        ("S", Pos2::new(center.x, center.y + radius + 10.0)),
        ("L", Pos2::new(center.x + radius + 10.0, center.y)),
        ("O", Pos2::new(center.x - radius - 10.0, center.y)),
    ] {
        painter.text(pos, Align2::CENTER_CENTER, lbl, strong(10.5), TEXT_2);
    }

    let draw_curve = |curve: &SunPathCurve, color: Color32, width: f32| {
        let pts: Vec<Pos2> = curve
            .points
            .iter()
            .map(|p| project(p.altitude_deg, p.azimuth_deg))
            .collect();
        if pts.len() >= 2 {
            painter.add(egui::Shape::line(pts, Stroke::new(width, color)));
        }
    };

    // Winter solstice (blue), Equinox (teal), Summer solstice (orange), Selected date (amber).
    draw_curve(&report.jun21_curve, Color32::from_rgb(37, 99, 235), 1.7);
    draw_curve(&report.equinox_curve, Color32::from_rgb(13, 148, 136), 1.4);
    draw_curve(&report.dec21_curve, Color32::from_rgb(234, 88, 12), 1.7);
    draw_curve(&report.day_curve, Color32::from_rgb(217, 119, 6), 2.3);

    // Hour dots on selected date curve (every whole hour).
    for pt in &report.day_curve.points {
        if (pt.hour_local - pt.hour_local.round()).abs() < 1e-3 {
            let p = project(pt.altitude_deg, pt.azimuth_deg);
            painter.circle_filled(p, 2.2, Color32::from_rgb(180, 83, 9));
            if (pt.hour_local as u32).is_multiple_of(3) {
                painter.text(
                    p + Vec2::new(0.0, -7.0),
                    Align2::CENTER_BOTTOM,
                    format!("{:.0}h", pt.hour_local),
                    FontId::proportional(8.5),
                    Color32::from_rgb(120, 53, 15),
                );
            }
        }
    }

    // Current sun marker.
    if report.position.above_horizon {
        let sun_p = project(report.position.altitude_deg, report.position.azimuth_deg);
        painter.line_segment(
            [center, sun_p],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(245, 158, 11, 140)),
        );
        painter.circle_filled(sun_p, 6.0, Color32::from_rgb(245, 158, 11));
        painter.circle_stroke(sun_p, 6.0, Stroke::new(1.5, Color32::from_rgb(146, 64, 14)));
    }

    // Compact bottom legend.
    let ly = rect.bottom() - 10.0;
    let mut lx = rect.left() + 10.0;
    for (lbl, c) in [
        ("21/06", Color32::from_rgb(37, 99, 235)),
        ("Equin.", Color32::from_rgb(13, 148, 136)),
        ("21/12", Color32::from_rgb(234, 88, 12)),
        ("Atual", Color32::from_rgb(217, 119, 6)),
    ] {
        painter.line_segment(
            [Pos2::new(lx, ly), Pos2::new(lx + 10.0, ly)],
            Stroke::new(2.2, c),
        );
        painter.text(
            Pos2::new(lx + 13.0, ly),
            Align2::LEFT_CENTER,
            lbl,
            FontId::proportional(9.5),
            TEXT_2,
        );
        lx += 74.0;
    }
}

impl FloorPlanApp {
    /// Tab 5: Specialized engineering & comfort simulations (Phase 6.6):
    /// SPDA (NBR 5419), 3D facade/roof insolation heatmap, cross-ventilation
    /// airflow indicators, and 3D space-frame structural analysis.
    fn comfort_advanced_simulations_tab(&mut self, ui: &mut Ui) {
        let spda = crate::domain::lightning::analyze_spda(&self.project);
        let heatmap = crate::domain::comfort::solar::build_insolation_heatmap(&self.project);
        let airflow = crate::domain::comfort::solar::build_cross_ventilation_airflow(&self.project);
        // The space frame is solved off the interface thread and kept for
        // the current structure (review 7.6): never once per repaint.
        let (frame3d, frame3d_stale) = self.background.frame_3d_or_schedule(&self.project);

        egui::ScrollArea::vertical()
            .id_salt("comfort_advanced_sims_scroll")
            .show(ui, |ui| {
                // 1. SPDA — ABNT NBR 5419
                egui::Frame::group(ui.style())
                    .fill(PANEL_ALT)
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        let spda_col = match spda.light {
                            Light::Green => SUCCESS,
                            Light::Yellow => WARNING,
                            Light::Red => DANGER,
                        };
                        ui.label(
                            RichText::new(format!(
                                "1. Proteção contra Descargas Atmosféricas (SPDA — NBR 5419) · {}",
                                spda.recommended_class.label()
                            ))
                            .font(strong(12.5))
                            .color(spda_col),
                        );
                        ui.label(RichText::new(&spda.summary).size(11.5).color(TEXT_2));
                        ui.horizontal_wrapped(|ui| {
                            if let Some(r) = spda.rolling_sphere_radius_m {
                                ui.label(format!("Esfera rolante R = {r:.0} m"));
                                ui.separator();
                            }
                            if let Some(m) = spda.faraday_mesh_m {
                                ui.label(format!("Malha Faraday {m:.0}×{m:.0} m"));
                                ui.separator();
                            }
                            ui.label(format!("Descidas mín.: {}", spda.down_conductors_min));
                            ui.separator();
                            ui.label(format!(
                                "Anel aterramento: {:.1} m",
                                spda.grounding_ring_length_m
                            ));
                            if spda.mast_protection_radius_m > 0.1 {
                                ui.separator();
                                ui.label(format!(
                                    "Raio mastro Franklin (+3 m): {:.1} m",
                                    spda.mast_protection_radius_m
                                ));
                            }
                        });
                        ui.label(
                            RichText::new(&spda.dps_recommendation)
                                .size(11.0)
                                .color(ACCENT_TEXT),
                        );
                    });

                ui.add_space(8.0);
                // 2. 3D Facade & Roof Solar Insolation Heatmap
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("2. Mapa de Insolação 3D (Fachadas e Coberturas)")
                                .font(strong(12.5)),
                        );
                        ui.label(RichText::new(&heatmap.summary).size(11.5).color(TEXT_2));
                        ui.add_space(4.0);
                        egui::Grid::new("insolation_3d_grid")
                            .striped(true)
                            .spacing([12.0, 4.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Superfície").font(strong(11.0)));
                                ui.label(RichText::new("Área").font(strong(11.0)));
                                ui.label(RichText::new("kWh/m²·dia").font(strong(11.0)));
                                ui.label(RichText::new("Intensidade térmica").font(strong(11.0)));
                                ui.end_row();
                                for cell in heatmap.cells.iter().take(12) {
                                    ui.label(RichText::new(&cell.label).size(11.0));
                                    ui.label(format!("{:.1} m²", cell.area_m2));
                                    ui.label(format!("{:.2}", cell.daily_kwh_m2));
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::new(120.0, 10.0),
                                        Sense::hover(),
                                    );
                                    let t = cell.heat_norm;
                                    let bar_col = Color32::from_rgb(
                                        (50.0 + 200.0 * t) as u8,
                                        (160.0 - 110.0 * t) as u8,
                                        (210.0 - 180.0 * t) as u8,
                                    );
                                    ui.painter().rect_filled(
                                        rect,
                                        2.0,
                                        Color32::from_rgb(235, 240, 245),
                                    );
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(
                                            rect.min,
                                            Vec2::new((rect.width() * t).max(4.0), rect.height()),
                                        ),
                                        2.0,
                                        bar_col,
                                    );
                                    ui.end_row();
                                }
                            });
                    });

                ui.add_space(8.0);
                // 3. Natural Cross-Ventilation Airflow Indicators
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("3. Fluxo de Ventilação Cruzada Natural")
                                .font(strong(12.5)),
                        );
                        if airflow.is_empty() {
                            ui.label(
                                RichText::new("Adicione janelas/portas em cômodos para simular o fluxo de ar.")
                                    .size(11.5)
                                    .color(MUTED),
                            );
                        } else {
                            for flow in &airflow {
                                let col = if flow.is_cross_ventilation {
                                    SUCCESS
                                } else {
                                    WARNING
                                };
                                ui.label(
                                    RichText::new(format!("• {} — {}", flow.room_name, flow.summary))
                                        .size(11.5)
                                        .color(col),
                                );
                            }
                        }
                    });

                ui.add_space(8.0);
                // 4. Full 3D Structural Space-Frame Analysis (6 DOF/node)
                egui::Frame::group(ui.style())
                    .fill(PANEL_ALT)
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("4. Análise de Pórtico Espacial 3D (6 GDL/nó · Rigidez Direta)")
                                .font(strong(12.5)),
                        );
                        if frame3d_stale {
                            ui.label(
                                RichText::new("Calculando o pórtico 3D da estrutura atual…")
                                    .size(11.0)
                                    .color(MUTED),
                            );
                        }
                        match frame3d.as_deref() {
                            None => {}
                            Some(Ok(res)) => {
                                ui.label(RichText::new(&res.summary).size(11.5).color(TEXT_2));
                                for note in &res.notes {
                                    ui.label(RichText::new(note).size(11.0).color(WARNING));
                                }
                                ui.label(
                                    RichText::new(format!(
                                        "Resíduo de equilíbrio global: {:.2e} kN · {} barras analisadas em 3D (axial, cortante biaxial, torção e flexão oblíqua).",
                                        res.equilibrium_residual_kn, res.member_count
                                    ))
                                    .size(11.0)
                                    .color(SUCCESS),
                                );
                            }
                            Some(Err(err)) => {
                                ui.label(RichText::new(err).size(11.5).color(MUTED));
                            }
                        }
                    });
            });
    }
}
