//! "Conforto e Desempenho (NBR 15575)" dialog (Section G / Milestone M8):
//! - Tab 0: Sun path and shadows on the lot (#130)

use eframe::egui::{self, Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, Ui, Vec2};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::widgets::{secondary_button, toggle_pill};
use crate::domain::comfort::solar::{
    SolarSettings, SolarStudyReport, SunPathCurve, cardinal_direction, days_in_month,
    format_date_short, format_hour, solar_study_report,
};

const TAB_NAMES: [&str; 1] = ["Sol e sombras"];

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
                    _ => self.comfort_solar_tab(ui),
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
                let active = settings.month == m
                    && settings.day == d
                    && (settings.hour - h).abs() < 0.05;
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
                    RichText::new(format!("Origem das coordenadas: {}", report.location_source.label()))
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

                if let (Some(sr), Some(ss)) = (report.day_curve.sunrise_h, report.day_curve.sunset_h) {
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
                        RichText::new("Defina o terreno/lote para calcular a porcentagem sombreada no lote.")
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
