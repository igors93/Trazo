//! Assistant MCP tool for structured cabling, voice, Wi-Fi and telecom
//! infrastructure (ABNT NBR 14565, T-42).

use serde_json::{Value, json};

use super::{
    Change, ToolOutput, element_id, ensure_parent, number, resolve_path, round, text, unique_path,
};
use crate::app::FloorPlanApp;
use crate::domain::telecom::{CableCategory, TelecomReport, telecom_diagram_svg};

fn telecom_report_json(report: &TelecomReport) -> Value {
    json!({
        "norma": "ABNT NBR 14565 / NBR 16264",
        "semaforo": report.overall_light.key(),
        "resumo": report.summary,
        "categoria_padrao": report.settings.default_category.key(),
        "total_pontos": report.links.len(),
        "total_portas": report.total_ports,
        "total_racks": report.racks.iter().filter(|r| r.present_on_plan).count(),
        "trechos_cabo_3d": report.cable_runs_count,
        "trechos_eletrocalha_3d": report.tray_runs_count,
        "eletrocalha_m": round(report.total_tray_length_m),
        "cabo_liquido_m": round(report.total_cable_net_m),
        "cabo_com_sobra_m": round(report.total_cable_with_waste_m),
        "maior_enlace_m": round(report.worst_permanent_link_m),
        "maior_canal_m": round(report.worst_channel_m),
        "enlaces_reprovados": report.failing_links,
        "enlaces_atencao": report.warning_links,
        "falta_rack": report.missing_rack,
        "cordoes_excedem_10m": report.cords_exceed_limit,
        "alertas": report.warnings,
        "racks": report.racks.iter().map(|r| json!({
            "id": r.rack_id,
            "tag": r.tag,
            "comodo": r.room,
            "inserido": r.present_on_plan,
            "pontos": r.outlet_count,
            "portas_dados": r.data_ports,
            "portas_voz": r.voice_ports,
            "portas_wifi_poe": r.wifi_poe_ports,
            "portas_fibra": r.fiber_ports,
            "portas_ativas": r.total_active_ports,
            "portas_com_reserva": r.design_ports_with_spare,
            "patch_panels": r.patch_panel_count,
            "portas_por_patch_panel": r.patch_panel_size,
            "portas_instaladas": r.installed_patch_ports,
            "ocupacao_portas_pct": round(r.port_utilisation_pct),
            "switches": r.switch_count,
            "dios_opticos": r.dio_count,
            "guias_cabos": r.organizer_count,
            "u_necessarios": r.required_u,
            "rack_comercial_u": r.recommended_rack_u,
            "cabo_total_m": round(r.total_cable_m),
            "maior_enlace_m": round(r.worst_link_m),
        })).collect::<Vec<_>>(),
        "enlaces": report.links.iter().map(|l| json!({
            "id": l.outlet_id,
            "tag": l.tag,
            "tipo": l.kind.key(),
            "comodo": l.room,
            "rack_id": l.rack_id,
            "rack": l.rack_tag,
            "portas": l.ports,
            "poe": l.is_poe,
            "categoria": l.category.key(),
            "roteado_3d": l.routed_via_runs,
            "percurso_m": round(l.path_length_m),
            "enlace_permanente_m": round(l.permanent_link_m),
            "limite_enlace_m": round(l.permanent_link_limit_m),
            "canal_m": round(l.channel_m),
            "limite_canal_m": round(l.channel_limit_m),
            "cabo_total_m": round(l.total_cable_m),
            "semaforo": l.light.key(),
        })).collect::<Vec<_>>(),
        "ocupacao_infraestrutura": report.pathway_checks.iter().map(|p| json!({
            "run_id": p.run_id,
            "tipo": p.kind.key(),
            "nome_tipo": p.type_name,
            "sistema": p.system,
            "comprimento_m": round(p.length_m),
            "cabos": p.cable_count,
            "ocupacao_pct": round(p.fill_pct),
            "limite_pct": round(p.limit_pct),
            "semaforo": p.light.key(),
        })).collect::<Vec<_>>(),
        "alertas_emi": report.emi_warnings.iter().map(|e| json!({
            "trecho_dados_id": e.data_run_id,
            "trecho_energia": e.power_label,
            "distancia_m": round(e.distance_m),
            "minimo_m": round(e.required_m),
        })).collect::<Vec<_>>(),
        "lista_compras": report.shopping_list.iter().map(|i| json!({
            "categoria": i.category,
            "item": i.description,
            "especificacao": i.specification,
            "quantidade": round(i.quantity),
            "unidade": i.unit,
            "embalagem": i.packaging,
        })).collect::<Vec<_>>(),
    })
}

impl FloorPlanApp {
    pub(super) fn tool_telecom(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "resumo".to_owned())
            .to_lowercase();
        match action.as_str() {
            "resumo" => {
                let report = self.project.telecom_report();
                let data = telecom_report_json(&report);
                Ok(ToolOutput::ok(report.summary).with_structured(data))
            }
            "gerar_pontos" => self.apply_change(
                Some("Todos os cômodos já possuem os pontos de telecom recomendados."),
                |project| {
                    let placed = project.generate_telecom_points();
                    if placed.total() == 0 {
                        return Ok(Change::new(
                            "Todos os cômodos já possuem rack e pontos de dados/Wi-Fi.",
                        ));
                    }
                    let report = project.telecom_report();
                    Ok(Change::new(format!(
                        "Pontos telecom gerados: {} rack(s) 19\", {} ponto(s) de dados, {} voz, {} Wi-Fi AP.",
                        placed.racks, placed.data_points, placed.voice_points, placed.wifi_aps
                    ))
                    .data(telecom_report_json(&report)))
                },
            ),
            "gerar_rede_3d" => self.apply_change(None, |project| {
                let added = project.generate_telecom_runs()?;
                let report = project.telecom_report();
                Ok(Change::new(format!(
                    "Rede 3D de cabeamento estruturado lançada ({added} trechos de eletrocalha e cabos). {}",
                    report.summary
                ))
                .data(telecom_report_json(&report)))
            }),
            "configurar" => {
                let category = match text(args, "categoria_cabo") {
                    Some(raw) => Some(CableCategory::parse(&raw).ok_or(
                        "'categoria_cabo' deve ser cat5e, cat6, cat6a, fibra_om3, fibra_om4 ou fibra_os2.",
                    )?),
                    None => None,
                };
                let ports_data = number(args, "portas_por_ponto")?;
                let ports_voice = number(args, "portas_voz")?;
                let pp_ports = number(args, "portas_patch_panel")?;
                let spare_pct = number(args, "reserva_pct")?;
                let patch_cord = number(args, "patch_cord_m")?;
                let work_cord = number(args, "cabo_estacao_m")?;
                let slack = number(args, "folga_m")?;
                let tray_z = number(args, "altura_eletrocalha_m")?;
                let tray_w = number(args, "largura_eletrocalha_mm")?;
                let tray_h = number(args, "altura_calha_mm")?;
                let show_plan = args.get("exibir_na_planta").and_then(Value::as_bool);

                self.apply_change(Some("Nenhuma configuração de telecom alterada."), |project| {
                    if let Some(cat) = category {
                        project.telecom.default_category = cat;
                    }
                    if let Some(v) = ports_data {
                        project.telecom.ports_per_data_outlet = (v.round() as u32).clamp(1, 8);
                    }
                    if let Some(v) = ports_voice {
                        project.telecom.ports_per_voice_outlet = (v.round() as u32).clamp(1, 4);
                    }
                    if let Some(v) = pp_ports {
                        let p = v.round() as u32;
                        project.telecom.patch_panel_ports = match p {
                            0..=16 => 12,
                            17..=36 => 24,
                            _ => 48,
                        };
                    }
                    if let Some(v) = spare_pct {
                        project.telecom.spare_port_pct = v.clamp(0.0, 100.0);
                    }
                    if let Some(v) = patch_cord {
                        project.telecom.patch_cord_m = v.clamp(0.5, 10.0);
                    }
                    if let Some(v) = work_cord {
                        project.telecom.work_area_cord_m = v.clamp(0.5, 15.0);
                    }
                    if let Some(v) = slack {
                        project.telecom.slack_m = v.clamp(0.0, 15.0);
                    }
                    if let Some(v) = tray_z {
                        project.telecom.tray_elevation_m = v.clamp(2.0, 6.0);
                    }
                    if let Some(v) = tray_w {
                        project.telecom.tray_width_mm = v.clamp(50.0, 600.0);
                    }
                    if let Some(v) = tray_h {
                        project.telecom.tray_height_mm = v.clamp(30.0, 200.0);
                    }
                    if let Some(show) = show_plan {
                        project.telecom.show_on_plan = show;
                    }
                    let report = project.telecom_report();
                    Ok(Change::new(format!(
                        "Configurações de cabeamento estruturado atualizadas ({}). {}",
                        project.telecom.default_category.short_label(),
                        report.summary
                    ))
                    .data(telecom_report_json(&report)))
                })
            }
            "configurar_ponto" => {
                let id = element_id(args, "id")?;
                let ports = number(args, "portas")?.map(|v| (v.round() as u32).clamp(1, 12));
                let category = match text(args, "categoria_cabo") {
                    Some(raw) if raw.trim().is_empty() => Some(None),
                    Some(raw) => Some(Some(CableCategory::parse(&raw).ok_or(
                        "'categoria_cabo' deve ser cat5e, cat6, cat6a, fibra_om3, fibra_om4 ou fibra_os2.",
                    )?)),
                    None => None,
                };
                let rack_id = match args.get("rack_id") {
                    Some(Value::Null) => Some(None),
                    Some(_) => Some(Some(element_id(args, "rack_id")?)),
                    None => None,
                };
                let label = text(args, "rotulo");

                self.apply_change(Some("Nada mudou no ponto de telecom."), |project| {
                    let exists = project
                        .fixtures
                        .iter()
                        .any(|f| f.id == id && f.kind.is_telecom());
                    if !exists {
                        return Err(format!(
                            "Ponto/rack de telecom id {id} não encontrado na planta."
                        ));
                    }
                    let entry = project
                        .telecom
                        .outlet_overrides
                        .entry(id)
                        .or_default();
                    if let Some(p) = ports {
                        entry.ports = Some(p);
                    }
                    if let Some(cat) = category {
                        entry.category = cat;
                    }
                    if let Some(rid) = rack_id {
                        entry.rack_id = rid;
                    }
                    if let Some(lbl) = label {
                        entry.label = (!lbl.trim().is_empty()).then_some(lbl.trim().to_owned());
                    }
                    if entry.is_empty() {
                        project.telecom.outlet_overrides.remove(&id);
                    }
                    let report = project.telecom_report();
                    Ok(Change::new(format!("Ponto de telecom id {id} atualizado."))
                        .data(telecom_report_json(&report)))
                })
            }
            "exportar_csv" => {
                let path = match text(args, "caminho") {
                    Some(raw) => resolve_path(&raw, "csv"),
                    None => unique_path(resolve_path("cabeamento-estruturado", "csv")),
                };
                ensure_parent(&path)?;
                let csv = self.project.telecom_report_csv();
                std::fs::write(&path, csv).map_err(|e| format!("Não foi possível salvar CSV: {e}"))?;
                Ok(ToolOutput::ok(format!(
                    "Relatório de cabeamento estruturado (CSV) salvo em {}.",
                    path.display()
                ))
                .with_structured(json!({ "caminho": path.display().to_string() })))
            }
            "exportar_diagrama" => {
                let format = text(args, "formato")
                    .unwrap_or_else(|| "pdf".to_owned())
                    .to_lowercase();
                let is_svg = format == "svg";
                let ext = if is_svg { "svg" } else { "pdf" };
                let path = match text(args, "caminho") {
                    Some(raw) => resolve_path(&raw, ext),
                    None => unique_path(resolve_path("cabeamento-estruturado", ext)),
                };
                ensure_parent(&path)?;
                let svg = telecom_diagram_svg(&self.project);
                if is_svg {
                    crate::domain::views::export_view_svg(&svg, &path)?;
                } else {
                    crate::domain::views::export_view_pdf(&svg, &path)?;
                }
                Ok(ToolOutput::ok(format!(
                    "Diagrama de rack 19\" e enlaces (NBR 14565) exportado em {}.",
                    path.display()
                ))
                .with_structured(json!({
                    "caminho": path.display().to_string(),
                    "formato": ext
                })))
            }
            _ => Err(
                "'acao' deve ser resumo, gerar_pontos, gerar_rede_3d, configurar, configurar_ponto, exportar_csv ou exportar_diagrama."
                    .to_owned(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::app::FloorPlanApp;

    #[test]
    fn mcp_telecom_generates_points_routes_3d_configures_and_validates_90m_limit() {
        let mut app = FloorPlanApp::new(&eframe::egui::Context::default());
        app.run_mcp_tool(
            "definir_terreno",
            &json!({ "largura": 120.0, "comprimento": 60.0 }),
        );
        app.run_mcp_tool(
            "criar_comodo",
            &json!({ "x": 1.0, "y": 1.0, "largura": 100.0, "comprimento": 30.0, "nome": "Escritório" }),
        );

        let generated =
            app.run_mcp_tool("cabeamento_estruturado", &json!({ "acao": "gerar_pontos" }));
        assert!(!generated.is_error, "{}", generated.text);
        let data = generated.structured.unwrap();
        assert!(data["total_racks"].as_u64().unwrap() >= 1);
        assert!(data["total_pontos"].as_u64().unwrap() >= 1);

        let routed = app.run_mcp_tool(
            "cabeamento_estruturado",
            &json!({ "acao": "gerar_rede_3d" }),
        );
        assert!(!routed.is_error, "{}", routed.text);
        let rdata = routed.structured.unwrap();
        assert!(rdata["trechos_cabo_3d"].as_u64().unwrap() > 0);
        assert!(rdata["trechos_eletrocalha_3d"].as_u64().unwrap() > 0);

        // Insert a far data point (> 90 m from the rack) and verify the Red NBR 14565 violation.
        let far = app.run_mcp_tool(
            "inserir_ponto_eletrico",
            &json!({ "tipo": "ponto_dados", "x": 98.0, "y": 28.0 }),
        );
        assert!(!far.is_error, "{}", far.text);
        let far_id = far.structured.unwrap()["id"].as_u64().unwrap();

        let check = app.run_mcp_tool("cabeamento_estruturado", &json!({ "acao": "resumo" }));
        assert!(!check.is_error);
        let cdata = check.structured.unwrap();
        assert_eq!(cdata["semaforo"], "vermelho");
        assert!(cdata["enlaces_reprovados"].as_u64().unwrap() >= 1);

        // Upgrade that far link to optical fiber OM3 -> turns Green!
        let fix = app.run_mcp_tool(
            "cabeamento_estruturado",
            &json!({ "acao": "configurar_ponto", "id": far_id, "categoria_cabo": "fibra_om3", "portas": 2 }),
        );
        assert!(!fix.is_error, "{}", fix.text);
        let fdata = fix.structured.unwrap();
        assert_eq!(fdata["enlaces_reprovados"].as_u64().unwrap(), 0);
    }
}
