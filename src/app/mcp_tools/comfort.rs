//! Comfort and building performance MCP tools (Section G / Milestone M8):
//! - `estudo_solar` (#130): sun path and lot shadows for any date and hour.
//! - `desempenho_termico` (#131): NBR 15575 simplified thermal performance by bioclimatic zone.
//! - `iluminacao_ventilacao` (#132): per-room natural lighting and ventilation ratios.
//! - `desempenho_acustico` (#133): NBR 15575-3 / 15575-4 acoustic estimate of walls and floors.
//! - `estimativa_energia` (#134): residential energy use estimate and PV offset.

use serde_json::{Value, json};

use super::{Change, flag, number, round, text, xy};
use crate::{
    app::FloorPlanApp,
    domain::comfort::{
        acoustic::{
            AcousticReport, AcousticSettings, FloorAcousticTreatment, FloorCeilingAcoustic,
            GlazingAcousticClass, NoiseClass, acoustic_csv, acoustic_report,
        },
        daylight::{
            DaylightVentilationReport, RoomDaylightVentilation, daylight_csv,
            daylight_ventilation_report,
        },
        energy::{EnergyReport, EnergySettings, UsageProfile, energy_csv, energy_report},
        solar::{
            SolarSettings, SolarStudyReport, cardinal_direction, format_date_short, format_hour,
            solar_study_at, solar_study_report,
        },
        thermal::{
            RoofCeilingKind, RoofInsulationKind, ThermalReport, ThermalSettings, thermal_csv,
            thermal_report,
        },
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

    pub(in crate::app::mcp_tools) fn tool_thermal_performance(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "consultar".to_owned())
            .to_lowercase();

        match action.as_str() {
            "consultar" | "info" => {
                let report = thermal_report(&self.project);
                let data = thermal_report_json(&report, self.project.comfort.thermal);
                let status = if report.overall_pass {
                    "aprovado"
                } else {
                    "reprovado"
                };
                let summary = format!(
                    "Desempenho térmico NBR 15575 (ZB {}, {}): {status} — {} composição(ões) de parede, {} cobertura(s).",
                    report.bioclimatic_zone,
                    report.location_label,
                    report.walls.len(),
                    report.roofs.len(),
                );
                Ok(ToolOutput::ok(summary).with_structured(data))
            }
            "csv" => {
                let report = thermal_report(&self.project);
                let csv = thermal_csv(&report);
                Ok(
                    ToolOutput::ok("CSV de desempenho térmico NBR 15575 gerado.").with_structured(
                        json!({
                            "zona_bioclimatica": report.bioclimatic_zone,
                            "csv": csv,
                        }),
                    ),
                )
            }
            "configurar" | "definir" => {
                let next = apply_thermal_args(self.project.comfort.thermal, args)?;
                self.apply_change(None, |project| {
                    project.comfort.thermal = next;
                    let report = thermal_report(project);
                    let data = thermal_report_json(&report, next);
                    let status = if report.overall_pass {
                        "aprovado"
                    } else {
                        "reprovado"
                    };
                    Ok(Change::new(format!(
                        "Parâmetros térmicos atualizados (ZB {}): resultado {status} pela NBR 15575.",
                        report.bioclimatic_zone
                    ))
                    .data(data))
                })
            }
            other => Err(format!(
                "Ação térmica desconhecida '{other}'. Use 'consultar', 'configurar' ou 'csv'."
            )),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_daylight_ventilation(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "consultar".to_owned())
            .to_lowercase();

        match action.as_str() {
            "consultar" | "info" => {
                let report = daylight_ventilation_report(&self.project);
                let data = daylight_report_json(
                    &report,
                    self.project.comfort.daylight.show_ratios_on_plan,
                );
                let summary = format!(
                    "Iluminação e ventilação natural: {} cômodo(s) ({} aprovado(s), {} atenção, {} reprovado(s), {} com ventilação cruzada).",
                    report.rooms.len(),
                    report.passing_count,
                    report.warning_count,
                    report.failing_count,
                    report.cross_ventilated_count,
                );
                Ok(ToolOutput::ok(summary).with_structured(data))
            }
            "csv" => {
                let report = daylight_ventilation_report(&self.project);
                Ok(
                    ToolOutput::ok("CSV de iluminação e ventilação natural gerado.")
                        .with_structured(json!({ "csv": daylight_csv(&report) })),
                )
            }
            "configurar" | "definir" => {
                let show = args
                    .get("mostrar_na_planta")
                    .and_then(Value::as_bool)
                    .unwrap_or(self.project.comfort.daylight.show_ratios_on_plan);
                self.apply_change(None, |project| {
                    project.comfort.daylight.show_ratios_on_plan = show;
                    let report = daylight_ventilation_report(project);
                    let data = daylight_report_json(&report, show);
                    Ok(Change::new(format!(
                        "Taxas de iluminação e ventilação na planta: {}.",
                        if show { "ligadas" } else { "desligadas" }
                    ))
                    .data(data))
                })
            }
            other => Err(format!(
                "Ação desconhecida '{other}'. Use 'consultar', 'configurar' ou 'csv'."
            )),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_acoustic_estimate(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "consultar".to_owned())
            .to_lowercase();

        match action.as_str() {
            "consultar" | "info" => {
                let report = acoustic_report(&self.project);
                let data = acoustic_report_json(&report);
                let status = if report.overall_pass {
                    "aprovado"
                } else {
                    "reprovado"
                };
                let summary = format!(
                    "Estimativa acústica NBR 15575 ({}): {status} — {} parede(s), {} piso(s)/laje(s).",
                    report.noise_class.label(),
                    report.walls.len(),
                    report.floors.len(),
                );
                Ok(ToolOutput::ok(summary).with_structured(data))
            }
            "csv" => {
                let report = acoustic_report(&self.project);
                Ok(
                    ToolOutput::ok("CSV de estimativa acústica NBR 15575 gerado.")
                        .with_structured(json!({ "csv": acoustic_csv(&report) })),
                )
            }
            "configurar" | "definir" => {
                let next = apply_acoustic_args(self.project.comfort.acoustic, args)?;
                self.apply_change(None, |project| {
                    project.comfort.acoustic = next;
                    let report = acoustic_report(project);
                    let data = acoustic_report_json(&report);
                    let status = if report.overall_pass {
                        "aprovado"
                    } else {
                        "reprovado"
                    };
                    Ok(Change::new(format!(
                        "Parâmetros acústicos atualizados ({}): estimativa {status}.",
                        report.noise_class.label()
                    ))
                    .data(data))
                })
            }
            other => Err(format!(
                "Ação acústica desconhecida '{other}'. Use 'consultar', 'configurar' ou 'csv'."
            )),
        }
    }

    pub(in crate::app::mcp_tools) fn tool_energy_estimate(
        &mut self,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "consultar".to_owned())
            .to_lowercase();

        match action.as_str() {
            "consultar" | "info" => {
                let report = energy_report(&self.project);
                let data = energy_report_json(&report);
                let summary = format!(
                    "Estimativa energética ({}, ZB {}, {} moradores): {:.0} kWh/mês ({:.0} kWh/ano, EUI {:.1} kWh/m²·ano · faixa {}). Compensação FV: {:.0}% (economia R$ {:.0}/ano).",
                    report.city_label,
                    report.bioclimatic_zone,
                    report.residents,
                    report.mean_monthly_consumption_kwh,
                    report.annual_consumption_kwh,
                    report.eui_kwh_m2_year,
                    report.efficiency_band,
                    report.pv_offset_pct,
                    report.annual_savings_brl,
                );
                Ok(ToolOutput::ok(summary).with_structured(data))
            }
            "csv" => {
                let report = energy_report(&self.project);
                Ok(ToolOutput::ok("CSV do balanço energético anual gerado.")
                    .with_structured(json!({ "csv": energy_csv(&report) })))
            }
            "configurar" | "definir" => {
                let next = apply_energy_args(self.project.comfort.energy, args)?;
                self.apply_change(None, |project| {
                    project.comfort.energy = next;
                    let report = energy_report(project);
                    let data = energy_report_json(&report);
                    Ok(Change::new(format!(
                        "Parâmetros de consumo energético atualizados: {:.0} kWh/mês, compensação FV {:.0}%, economia R$ {:.0}/ano.",
                        report.mean_monthly_consumption_kwh,
                        report.pv_offset_pct,
                        report.annual_savings_brl,
                    ))
                    .data(data))
                })
            }
            other => Err(format!(
                "Ação energética desconhecida '{other}'. Use 'consultar', 'configurar' ou 'csv'."
            )),
        }
    }
}

fn apply_energy_args(base: EnergySettings, args: &Value) -> Result<EnergySettings, String> {
    let mut next = base;
    if let Some(raw) = text(args, "perfil") {
        next.profile = UsageProfile::parse(&raw).ok_or_else(|| {
            format!("Perfil desconhecido '{raw}'. Use economico, padrao ou intenso.")
        })?;
    }
    if let Some(r) = number(args, "moradores")? {
        next.residents_override = Some(r.round().clamp(1.0, 20.0) as u32);
    } else if flag(args, "moradores_automatico") {
        next.residents_override = None;
    }
    if let Some(min) = number(args, "minutos_banho")? {
        next.shower_minutes_per_person_day = min;
    }
    if let Some(ac) = number(args, "ar_condicionado_unidades")? {
        next.ac_units = ac.round().clamp(0.0, 12.0) as u32;
    }
    if let Some(h) = number(args, "ar_condicionado_horas")? {
        next.ac_hours_per_day = h;
    }
    if let Some(t) = number(args, "tarifa_brl_kwh")? {
        next.tariff_brl_kwh = t;
    }
    if let Some(g) = number(args, "preco_gas_p13_brl")? {
        next.lpg_price_brl_per_13kg = g;
    }
    if let Some(pv) = args.get("incluir_fotovoltaico").and_then(Value::as_bool) {
        next.include_pv_offset = pv;
    }
    Ok(next.sanitized())
}

fn energy_report_json(report: &EnergyReport) -> Value {
    json!({
        "cidade": report.city_label,
        "zona_bioclimatica": report.bioclimatic_zone,
        "moradores": report.residents,
        "area_piso_m2": round(report.floor_area_m2),
        "aquecedor_agua": report.heater.key(),
        "perfil": report.profile.key(),
        "tarifa_brl_kwh": round(report.tariff_brl_kwh),
        "custo_disponibilidade_kwh_mes": round(report.availability_cost_kwh_month),
        "consumo_anual_kwh": {
            "eletrodomesticos": round(report.annual_appliances_kwh),
            "iluminacao": round(report.annual_lighting_kwh),
            "aquecimento_agua": round(report.annual_water_heating_kwh),
            "climatizacao": round(report.annual_hvac_kwh),
            "total": round(report.annual_consumption_kwh),
            "media_mensal": round(report.mean_monthly_consumption_kwh),
        },
        "glp": {
            "kg_mes": round(report.monthly_lpg_kg),
            "botijoes_p13_mes": round(report.monthly_lpg_cylinders_p13),
            "custo_anual_brl": round(report.annual_lpg_cost_brl),
        },
        "fotovoltaico": {
            "incluido": report.include_pv_offset,
            "ativo_na_eletrica": report.pv_enabled_in_electrical,
            "kwp": round(report.pv_installed_kwp),
            "modulos": report.pv_modules,
            "limitado_pelo_telhado": report.pv_roof_limited,
            "geracao_anual_kwh": round(report.annual_pv_generation_kwh),
            "compensacao_anual_kwh": round(report.annual_pv_offset_kwh),
            "compensacao_pct": round(report.pv_offset_pct),
            "faturado_anual_com_fv_kwh": round(report.annual_billed_kwh_with_pv),
        },
        "financeiro_e_ambiental": {
            "conta_anual_sem_fv_brl": round(report.annual_bill_without_pv_brl),
            "conta_anual_com_fv_brl": round(report.annual_bill_with_pv_brl),
            "economia_anual_brl": round(report.annual_savings_brl),
            "co2_evitado_kg_ano": round(report.avoided_co2_kg_year),
            "eui_kwh_m2_ano": round(report.eui_kwh_m2_year),
            "eui_liquido_kwh_m2_ano": round(report.net_eui_kwh_m2_year),
            "faixa_eficiencia": report.efficiency_band,
        },
        "itens": report.items.iter().map(|i| json!({
            "categoria": i.category,
            "nome": i.name,
            "quantidade": i.quantity,
            "kwh_mes": round(i.monthly_kwh),
            "kwh_ano": round(i.annual_kwh),
            "origem": i.source,
        })).collect::<Vec<_>>(),
        "meses": report.months.iter().map(|m| json!({
            "mes": m.month,
            "consumo_kwh": round(m.total_consumption_kwh),
            "eletrodomesticos_kwh": round(m.appliances_kwh),
            "iluminacao_kwh": round(m.lighting_kwh),
            "agua_quente_kwh": round(m.water_heating_kwh),
            "climatizacao_kwh": round(m.hvac_kwh),
            "geracao_fv_kwh": round(m.pv_generation_kwh),
            "creditos_usados_kwh": round(m.credits_used_kwh),
            "faturado_kwh": round(m.net_billed_kwh),
            "conta_sem_fv_brl": round(m.bill_without_pv_brl),
            "conta_com_fv_brl": round(m.bill_with_pv_brl),
        })).collect::<Vec<_>>(),
        "notas": report.notes,
    })
}

fn apply_acoustic_args(base: AcousticSettings, args: &Value) -> Result<AcousticSettings, String> {
    let mut next = base;
    if let Some(raw) = text(args, "classe_ruido") {
        next.noise_class = NoiseClass::parse(&raw).ok_or_else(|| {
            format!("Classe de ruído desconhecida '{raw}'. Use classe_1, classe_2 ou classe_3.")
        })?;
    }
    if let Some(raw) = text(args, "vidro_fachada") {
        next.glazing = GlazingAcousticClass::parse(&raw).ok_or_else(|| {
            format!("Vidro desconhecido '{raw}'. Use comum_4mm, laminado_8mm ou duplo_acustico.")
        })?;
    }
    if let Some(raw) = text(args, "tratamento_piso") {
        next.floor_treatment = FloorAcousticTreatment::parse(&raw).ok_or_else(|| {
            format!("Tratamento de piso desconhecido '{raw}'. Use aderido, vinilico, laminado, flutuante_5mm ou flutuante_10mm.")
        })?;
    }
    if let Some(raw) = text(args, "forro_piso") {
        next.floor_ceiling = FloorCeilingAcoustic::parse(&raw).ok_or_else(|| {
            format!("Forro acústico desconhecido '{raw}'. Use nenhum, gesso ou gesso_la.")
        })?;
    }
    if let Some(cm) = number(args, "contrapiso_cm")? {
        next.screed_cm = cm;
    }
    if let Some(party) = args.get("avaliar_geminacao").and_then(Value::as_bool) {
        next.evaluate_party_wall = party;
    }
    Ok(next.sanitized())
}

fn acoustic_report_json(report: &AcousticReport) -> Value {
    json!({
        "classe_ruido": report.noise_class.key(),
        "vidro_fachada": report.glazing.key(),
        "tratamento_piso": report.floor_treatment.key(),
        "forro_piso": report.floor_ceiling.key(),
        "contrapiso_cm": round(report.screed_cm),
        "multipavimentos": report.multi_storey,
        "paredes_aprovadas": report.walls_pass,
        "pisos_aprovados": report.floors_pass,
        "aprovado_geral": report.overall_pass,
        "semaforo": report.overall_light.key(),
        "paredes": report.walls.iter().map(|w| json!({
            "parede_id": w.wall_id,
            "composicao": w.assembly_name,
            "papel": w.role.label(),
            "comodos_adjacentes": w.adjacent_rooms,
            "massa_kg_m2": round(w.surface_mass_kg_m2),
            "area_parede_m2": round(w.wall_area_m2),
            "area_aberturas_m2": round(w.openings_area_m2),
            "aberturas_pct": round(w.opening_ratio_pct),
            "rw_parede_db": round(w.rw_wall_db),
            "rw_composto_db": round(w.rw_composite_db),
            "dntw_estimado_db": round(w.dntw_estimated_db),
            "limite_min_db": round(w.limit_min_db),
            "limite_inter_db": round(w.limit_inter_db),
            "limite_sup_db": round(w.limit_sup_db),
            "nivel": w.level.code(),
            "aprovado": w.passes,
            "semaforo": w.light.key(),
            "recomendacao": w.recommendation,
        })).collect::<Vec<_>>(),
        "pisos": report.floors.iter().map(|f| json!({
            "rotulo": f.label,
            "laje_id": f.slab_id,
            "laje_referencia": f.assumed_slab,
            "tipo": f.slab_kind_label,
            "espessura_cm": round(f.slab_thickness_cm),
            "contrapiso_cm": round(f.screed_cm),
            "massa_kg_m2": round(f.surface_mass_kg_m2),
            "dntw_db": round(f.dntw_db),
            "aereo_min_db": round(f.airborne_min_db),
            "aereo_nivel": f.airborne_level.code(),
            "lntw_db": round(f.lntw_db),
            "impacto_max_db": round(f.impact_min_db),
            "impacto_nivel": f.impact_level.code(),
            "nivel": f.level.code(),
            "aprovado": f.passes,
            "semaforo": f.light.key(),
            "recomendacao": f.recommendation,
        })).collect::<Vec<_>>(),
    })
}

fn daylight_report_json(report: &DaylightVentilationReport, show_on_plan: bool) -> Value {
    json!({
        "codigo_ativo": report.active_code,
        "usa_referencia_padrao": report.uses_reference_fallback,
        "mostrar_na_planta": show_on_plan,
        "total_comodos": report.rooms.len(),
        "aprovados": report.passing_count,
        "atencao": report.warning_count,
        "reprovados": report.failing_count,
        "ventilacao_cruzada": report.cross_ventilated_count,
        "semaforo": report.overall_light.key(),
        "comodos": report.rooms.iter().map(|r| json!({
            "id": r.room_id,
            "nome": r.room_name,
            "categoria": r.category_label,
            "fonte_regra": r.rule_source,
            "area_piso_m2": round(r.floor_area_m2),
            "area_janelas_m2": round(r.window_area_m2),
            "area_ventilacao_util_m2": round(r.effective_vent_area_m2),
            "taxa_iluminacao_pct": round(r.light_ratio * 100.0),
            "fracao_iluminacao": RoomDaylightVentilation::format_fraction(r.light_ratio),
            "minimo_iluminacao_pct": round(r.light_min * 100.0),
            "iluminacao_aprovada": r.light_passes,
            "deficit_iluminacao_m2": round(r.light_deficit_m2),
            "taxa_ventilacao_pct": round(r.vent_ratio * 100.0),
            "fracao_ventilacao": RoomDaylightVentilation::format_fraction(r.vent_ratio),
            "minimo_ventilacao_pct": round(r.vent_min * 100.0),
            "ventilacao_aprovada": r.vent_passes,
            "deficit_ventilacao_m2": round(r.vent_deficit_m2),
            "ventilacao_cruzada": r.cross_ventilation,
            "semaforo": r.overall.key(),
            "sugestao": r.suggestion,
            "aberturas": r.openings.iter().map(|o| json!({
                "id": o.opening_id,
                "parede_id": o.wall_id,
                "tipo": if o.open_span { "Vão livre" } else { o.window_type.short_label() },
                "largura_m": round(o.width_m),
                "altura_m": round(o.height_m),
                "area_m2": round(o.area_m2),
                "fator_ventilacao": round(o.vent_factor),
                "ventilacao_util_m2": round(o.effective_vent_m2),
                "orientacao_cardeal": o.cardinal,
                "via_varanda": o.via_balcony,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

fn apply_thermal_args(base: ThermalSettings, args: &Value) -> Result<ThermalSettings, String> {
    let mut next = base;
    if let Some(a) = number(args, "absortancia_parede")? {
        next.wall_absorptance = a;
    }
    if let Some(a) = number(args, "absortancia_cobertura")? {
        next.roof_absorptance_override = Some(a);
    } else if flag(args, "limpar_absortancia_cobertura") {
        next.roof_absorptance_override = None;
    }
    if let Some(raw) = text(args, "forro_cobertura") {
        next.roof_ceiling = RoofCeilingKind::parse(&raw).ok_or_else(|| {
            format!("Tipo de forro desconhecido '{raw}'. Use auto, nenhum, laje_10, laje_12, gesso, pvc ou madeira.")
        })?;
    }
    if let Some(foil) = args.get("manta_refletiva").and_then(Value::as_bool) {
        next.roof_reflective_foil = foil;
    }
    if let Some(vent) = args.get("atico_ventilado").and_then(Value::as_bool) {
        next.roof_ventilated_attic = vent;
    }
    if let Some(raw) = text(args, "isolante_cobertura") {
        next.roof_insulation = RoofInsulationKind::parse(&raw).ok_or_else(|| {
            format!("Isolante desconhecido '{raw}'. Use nenhum, la_rocha, la_vidro, eps ou pu_pir.")
        })?;
    }
    if let Some(cm) = number(args, "espessura_isolante_cm")? {
        next.roof_insulation_cm = cm;
    }
    Ok(next.sanitized())
}

fn thermal_report_json(report: &ThermalReport, settings: ThermalSettings) -> Value {
    json!({
        "zona_bioclimatica": report.bioclimatic_zone,
        "zona_padrao": report.zone_is_fallback,
        "local": report.location_label,
        "resumo_zona": report.zone_summary,
        "estrategias_nbr15220": report.zone_strategies,
        "aprovado_geral": report.overall_pass,
        "paredes_aprovadas": report.walls_pass,
        "coberturas_aprovadas": report.roofs_pass,
        "semaforo": report.overall_light.key(),
        "configuracao": {
            "absortancia_parede": round(settings.wall_absorptance),
            "absortancia_cobertura": settings.roof_absorptance_override.map(round),
            "forro_cobertura": settings.roof_ceiling.key(),
            "manta_refletiva": settings.roof_reflective_foil,
            "atico_ventilado": settings.roof_ventilated_attic,
            "isolante_cobertura": settings.roof_insulation.key(),
            "espessura_isolante_cm": round(settings.roof_insulation_cm),
        },
        "paredes": report.walls.iter().map(|w| json!({
            "composicao": w.assembly_name,
            "paredes_ids": w.wall_ids,
            "espessura_cm": round(w.total_thickness_m * 100.0),
            "absortancia": round(w.absorptance),
            "r_total_m2k_w": round(w.r_total_m2k_w),
            "u_w_m2k": round(w.u_value_w_m2k),
            "u_limite_w_m2k": round(w.u_limit_w_m2k),
            "u_aprovado": w.u_passes,
            "ct_kj_m2k": round(w.thermal_capacity_kj_m2k),
            "ct_limite_kj_m2k": w.ct_limit_kj_m2k.map(round),
            "ct_aprovado": w.ct_passes,
            "atraso_termico_h": round(w.thermal_delay_h),
            "fator_solar_pct": round(w.solar_factor_pct),
            "nivel": w.level.code(),
            "aprovado": w.passes,
            "semaforo": w.light.key(),
            "recomendacao": w.recommendation,
            "camadas": w.layers.iter().map(|l| json!({
                "nome": l.name,
                "espessura_cm": round(l.thickness_m * 100.0),
                "condutividade_w_mk": l.conductivity_w_mk.map(round),
                "densidade_kg_m3": round(l.density_kg_m3),
                "r_m2k_w": round(l.resistance_m2k_w),
                "ct_kj_m2k": round(l.capacity_kj_m2k),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "coberturas": report.roofs.iter().map(|r| json!({
            "rotulo": r.label,
            "telhado_id": r.roof_id,
            "cobertura_referencia": r.assumed_roof,
            "telha": r.tile_label,
            "forro": r.ceiling_label,
            "absortancia": round(r.absorptance),
            "manta_refletiva": r.reflective_foil,
            "atico_ventilado": r.ventilated_attic,
            "r_total_m2k_w": round(r.r_total_m2k_w),
            "u_w_m2k": round(r.u_value_w_m2k),
            "u_inverno_w_m2k": round(r.u_ascending_w_m2k),
            "u_limite_min": round(r.u_limit_min),
            "u_limite_inter": round(r.u_limit_inter),
            "u_limite_sup": round(r.u_limit_sup),
            "ct_kj_m2k": round(r.thermal_capacity_kj_m2k),
            "atraso_termico_h": round(r.thermal_delay_h),
            "fator_solar_pct": round(r.solar_factor_pct),
            "nivel": r.level.code(),
            "aprovado": r.passes,
            "semaforo": r.light.key(),
            "recomendacao": r.recommendation,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use eframe::egui;
    use serde_json::json;

    use crate::{
        app::FloorPlanApp,
        domain::{
            geometry::Point,
            roof::{Roof, RoofSide},
        },
    };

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

    #[test]
    fn mcp_desempenho_termico_evaluates_and_configures_walls_and_roof_by_zone() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.run_mcp_tool(
            "local_clima",
            &json!({ "acao": "aplicar_cidade", "cidade": "curitiba_pr" }),
        );
        app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Sala", "x": 0.0, "y": 0.0, "largura": 5.0, "comprimento": 4.0 }),
        );
        let res = app.run_mcp_tool(
            "desempenho_termico",
            &json!({
                "acao": "configurar",
                "absortancia_parede": 0.40,
                "forro_cobertura": "gesso",
                "manta_refletiva": true
            }),
        );
        assert!(!res.is_error, "{}", res.text);
        let data = res.structured.unwrap();
        assert_eq!(data["zona_bioclimatica"], 1);
        assert_eq!(data["aprovado_geral"], true);
        assert!(!data["paredes"].as_array().unwrap().is_empty());
        assert!(!data["coberturas"].as_array().unwrap().is_empty());
    }

    #[test]
    fn mcp_iluminacao_ventilacao_reports_every_room_and_toggles_plan_badges() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Quarto", "x": 0.0, "y": 0.0, "largura": 3.5, "comprimento": 3.0 }),
        );
        let wall_id = app.project.walls[0].id;
        app.run_mcp_tool(
            "inserir_abertura",
            &json!({ "parede_id": wall_id, "tipo": "janela", "posicao": 0.5, "largura": 1.6 }),
        );
        let res = app.run_mcp_tool(
            "iluminacao_ventilacao",
            &json!({ "acao": "configurar", "mostrar_na_planta": true }),
        );
        assert!(!res.is_error, "{}", res.text);
        assert!(app.project.comfort.daylight.show_ratios_on_plan);
        let data = res.structured.unwrap();
        assert_eq!(data["total_comodos"], 1);
        assert!(data["comodos"][0]["taxa_iluminacao_pct"].as_f64().unwrap() > 14.0);
        assert!(data["comodos"][0]["taxa_ventilacao_pct"].as_f64().unwrap() > 7.0);
    }

    #[test]
    fn mcp_desempenho_acustico_evaluates_walls_and_floors() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Quarto", "x": 0.0, "y": 0.0, "largura": 4.0, "comprimento": 3.5 }),
        );
        let res = app.run_mcp_tool(
            "desempenho_acustico",
            &json!({
                "acao": "configurar",
                "classe_ruido": "classe_2",
                "vidro_fachada": "laminado_8mm",
                "tratamento_piso": "flutuante_5mm",
                "forro_piso": "gesso_la"
            }),
        );
        assert!(!res.is_error, "{}", res.text);
        let data = res.structured.unwrap();
        assert_eq!(data["classe_ruido"], "classe_2");
        assert_eq!(data["aprovado_geral"], true);
        assert!(!data["paredes"].as_array().unwrap().is_empty());
        assert!(data["pisos"][0]["lntw_db"].as_f64().unwrap() <= 60.0);
    }

    #[test]
    fn mcp_estimativa_energia_returns_12_month_balance_and_pv_offset() {
        let mut app = FloorPlanApp::new(&egui::Context::default());
        app.run_mcp_tool(
            "local_clima",
            &json!({ "acao": "aplicar_cidade", "cidade": "sao_paulo_sp" }),
        );
        app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Sala", "x": 0.0, "y": 0.0, "largura": 5.0, "comprimento": 4.0 }),
        );
        app.run_mcp_tool(
            "criar_comodo",
            &json!({ "nome": "Quarto", "x": 5.0, "y": 0.0, "largura": 3.5, "comprimento": 4.0 }),
        );
        app.project.structure.roofs.push(Roof::new(
            Point::new(0.0, 0.0),
            Point::new(8.5, 4.0),
            RoofSide::South,
            4.2,
            2.8,
        ));
        app.project.electrical.pv.enabled = true;
        app.project.electrical.pv.monthly_consumption_kwh = Some(500.0);
        let res = app.run_mcp_tool(
            "estimativa_energia",
            &json!({
                "acao": "configurar",
                "perfil": "padrao",
                "moradores": 4,
                "ar_condicionado_unidades": 1,
                "tarifa_brl_kwh": 0.90,
                "incluir_fotovoltaico": true
            }),
        );
        assert!(!res.is_error, "{}", res.text);
        let data = res.structured.unwrap();
        assert_eq!(data["moradores"], 4);
        assert_eq!(data["meses"].as_array().unwrap().len(), 12);
        assert!(data["consumo_anual_kwh"]["total"].as_f64().unwrap() > 2000.0);
        assert!(data["fotovoltaico"]["compensacao_pct"].as_f64().unwrap() > 40.0);
        assert!(
            data["financeiro_e_ambiental"]["economia_anual_brl"]
                .as_f64()
                .unwrap()
                > 500.0
        );
    }
}
