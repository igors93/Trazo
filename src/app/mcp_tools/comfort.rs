//! Comfort and building performance MCP tools (Section G / Milestone M8):
//! - `estudo_solar` (#130): sun path and lot shadows for any date and hour.

use serde_json::{Value, json};

use super::{Change, flag, number, round, text, xy};
use crate::{
    app::FloorPlanApp,
    domain::comfort::solar::{
        SolarSettings, SolarStudyReport, cardinal_direction, format_date_short, format_hour,
        solar_study_at, solar_study_report,
    },
    mcp::ToolOutput,
};

fn solar_report_json(report: &SolarStudyReport, settings: SolarSettings) -> Value {
    let pos = report.position;
    json!({
        "local": report.location_label,
        "origem_local": report.location_source,
        "latitude_graus": round(report.latitude_deg),
        "longitude_graus": report.longitude_deg.map(round),
        "fuso_utc_h": round(report.utc_offset_h),
        "hora_solar_aparente": report.use_solar_time,
        "norte_planta_graus": round(report.north_plan_bearing_deg),
        "origem_norte": report.north_source,
        "mostrar_sombras_planta": settings.show_shadows_on_plan,
        "posicao_solar": {
            "data": format_date_short(pos.day, pos.month),
            "mes": pos.month,
            "dia": pos.day,
            "hora_local": format_hour(pos.hour_local),
            "hora_decimal": round(pos.hour_local),
            "hora_solar": format_hour(pos.solar_time_h),
            "declinacao_graus": round(pos.declination_deg),
            "equacao_tempo_min": round(pos.equation_of_time_min),
            "altura_graus": round(pos.altitude_deg),
            "azimute_graus": round(pos.azimuth_deg),
            "cardeal": cardinal_direction(pos.azimuth_deg),
            "acima_horizonte": pos.above_horizon,
            "projecao_sombra_m_por_m": round(report.shadow_throw_per_m),
        },
        "dia": {
            "nascer": report.day_curve.sunrise_h.map(format_hour),
            "meio_dia_solar": format_hour(report.day_curve.solar_noon_h),
            "altura_meio_dia_graus": round(report.day_curve.noon_altitude_deg),
            "por": report.day_curve.sunset_h.map(format_hour),
            "duracao_h": round(report.day_curve.day_length_h),
        },
        "sombras": {
            "quantidade_poligonos": report.shadows.len(),
            "area_sombreada_total_m2": round(report.total_shadow_area_m2),
            "area_lote_m2": report.lot_area_m2.map(round),
            "area_lote_sombreada_m2": report.lot_shaded_area_m2.map(round),
            "lote_sombreado_pct": report.lot_shaded_pct.map(round),
            "poligonos": report.shadows.iter().map(|s| json!({
                "origem": s.source_kind,
                "id": s.source_id,
                "rotulo": s.source_label,
                "altura_m": round(s.height_m),
                "pontos": s.polygon.iter().map(|&p| xy(p)).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        },
        "momentos_referencia": report.key_moments.iter().map(|km| json!({
            "rotulo": km.label,
            "mes": km.month,
            "dia": km.day,
            "hora": km.hour,
            "altura_graus": round(km.altitude_deg),
            "azimute_graus": round(km.azimuth_deg),
            "cardeal": km.cardinal,
            "projecao_m_por_m": round(km.shadow_throw_per_m),
            "area_sombreada_total_m2": round(km.total_shadow_area_m2),
            "lote_sombreado_m2": km.lot_shaded_m2.map(round),
            "lote_sombreado_pct": km.lot_shaded_pct.map(round),
        })).collect::<Vec<_>>(),
        "fachadas": report.facades.iter().map(|f| json!({
            "parede_id": f.wall_id,
            "orientacao_graus": round(f.orientation_deg),
            "cardeal": f.cardinal,
            "comprimento_m": round(f.length_m),
            "sol_direto_agora": f.direct_sun_now,
            "angulo_incidencia_graus": f.incidence_angle_deg.map(round),
            "horas_sol_21jun": round(f.sun_hours_jun21),
            "horas_sol_21dez": round(f.sun_hours_dec21),
        })).collect::<Vec<_>>(),
    })
}

fn apply_solar_args(base: SolarSettings, args: &Value) -> Result<SolarSettings, String> {
    let mut next = base;
    if let Some(preset) = text(args, "preset") {
        match preset.to_lowercase().as_str() {
            "junho_9h" | "21jun_9h" | "inverno_9h" => {
                next.month = 6;
                next.day = 21;
                next.hour = 9.0;
            }
            "junho_15h" | "21jun_15h" | "inverno_15h" => {
                next.month = 6;
                next.day = 21;
                next.hour = 15.0;
            }
            "dezembro_9h" | "21dez_9h" | "verao_9h" => {
                next.month = 12;
                next.day = 21;
                next.hour = 9.0;
            }
            "dezembro_15h" | "21dez_15h" | "verao_15h" => {
                next.month = 12;
                next.day = 21;
                next.hour = 15.0;
            }
            "equinocio_12h" | "equinocio" => {
                next.month = 3;
                next.day = 21;
                next.hour = 12.0;
            }
            other => {
                return Err(format!(
                    "Preset solar desconhecido '{other}'. Use junho_9h, junho_15h, dezembro_9h, dezembro_15h ou equinocio_12h."
                ));
            }
        }
    }
    if let Some(m) = number(args, "mes")? {
        next.month = m.round().clamp(1.0, 12.0) as u8;
    }
    if let Some(d) = number(args, "dia")? {
        next.day = d.round().clamp(1.0, 31.0) as u8;
    }
    if let Some(h) = number(args, "hora")? {
        next.hour = h.clamp(0.0, 24.0);
    }
    if let Some(show) = args.get("mostrar_sombras").and_then(Value::as_bool) {
        next.show_shadows_on_plan = show;
    }
    if let Some(solar_time) = args.get("hora_solar").and_then(Value::as_bool) {
        next.use_solar_time = solar_time;
    }
    if let Some(north) = number(args, "norte_graus")? {
        next.north_override_deg = Some(north);
    } else if flag(args, "limpar_norte") {
        next.north_override_deg = None;
    }
    Ok(next.sanitized())
}

impl FloorPlanApp {
    pub(in crate::app::mcp_tools) fn tool_solar_study(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "consultar".to_owned())
            .to_lowercase();

        match action.as_str() {
            "consultar" | "info" | "simular" => {
                let settings = apply_solar_args(self.project.comfort.solar, args)?;
                let report = solar_study_at(&self.project, settings);
                let data = solar_report_json(&report, settings);
                let pos = report.position;
                let summary = if pos.above_horizon {
                    let lot_part = report
                        .lot_shaded_pct
                        .map(|p| format!(" · lote {:.1}% sombreado", p))
                        .unwrap_or_default();
                    format!(
                        "Estudo solar ({}, {} às {}): altura {:.1}°, azimute {:.1}° ({}), sombra total {:.1} m²{lot_part}.",
                        report.location_label,
                        format_date_short(pos.day, pos.month),
                        format_hour(pos.hour_local),
                        pos.altitude_deg,
                        pos.azimuth_deg,
                        cardinal_direction(pos.azimuth_deg),
                        report.total_shadow_area_m2,
                    )
                } else {
                    format!(
                        "Estudo solar ({}, {} às {}): sol abaixo do horizonte ({:.1}°).",
                        report.location_label,
                        format_date_short(pos.day, pos.month),
                        format_hour(pos.hour_local),
                        pos.altitude_deg,
                    )
                };
                Ok(ToolOutput::ok(summary).with_structured(data))
            }
            "configurar" | "definir" => {
                let next = apply_solar_args(self.project.comfort.solar, args)?;
                self.apply_change(None, |project| {
                    project.comfort.solar = next;
                    let report = solar_study_report(project);
                    let data = solar_report_json(&report, next);
                    let pos = report.position;
                    let msg = format!(
                        "Estudo solar configurado para {} às {} (sombras na planta: {}): altura {:.1}°, azimute {:.1}° ({}).",
                        format_date_short(pos.day, pos.month),
                        format_hour(pos.hour_local),
                        if next.show_shadows_on_plan { "ligadas" } else { "desligadas" },
                        pos.altitude_deg,
                        pos.azimuth_deg,
                        cardinal_direction(pos.azimuth_deg),
                    );
                    Ok(Change::new(msg).data(data))
                })
            }
            other => Err(format!(
                "Ação solar desconhecida '{other}'. Use 'consultar' ou 'configurar'."
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;
    use serde_json::json;

    use crate::app::FloorPlanApp;

    #[test]
    fn mcp_estudo_solar_configures_shadows_and_returns_solstice_moments() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.run_mcp_tool(
            "definir_terreno",
            &json!({ "largura": 12.0, "comprimento": 20.0 }),
        );
        app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Sala", "x": 3.0, "y": 5.0, "largura": 5.0, "comprimento": 4.0 }),
        );
        let res = app.run_mcp_tool(
            "estudo_solar",
            &json!({ "acao": "configurar", "preset": "junho_9h", "mostrar_sombras": true }),
        );
        assert!(!res.is_error, "{}", res.text);
        assert!(app.project.comfort.solar.show_shadows_on_plan);
        assert_eq!(app.project.comfort.solar.month, 6);
        assert_eq!(app.project.comfort.solar.day, 21);
        let data = res.structured.unwrap();
        assert_eq!(data["momentos_referencia"].as_array().unwrap().len(), 4);
        assert!(data["sombras"]["area_sombreada_total_m2"].as_f64().unwrap() > 20.0);
        assert!(data["sombras"]["lote_sombreado_pct"].as_f64().unwrap() > 0.0);
    }
}
