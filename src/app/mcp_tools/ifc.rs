//! MCP tool `ifc` — Full BIM IFC2x3 / IFC4 / IFC4.3 export, import & anonymous
//! `ifc_survey` diagnostics (T-44, #86).

use serde_json::{Value, json};

use crate::app::FloorPlanApp;
use crate::io::ifc::{
    IfcExportOptions, IfcImportOptions, IfcSchema, export_ifc_file, import_ifc_file,
    survey_ifc_file,
};
use crate::mcp::ToolOutput;

use super::{documents_dir, ensure_parent, file_stem, resolve_path, text, unique_path};

impl FloorPlanApp {
    pub(super) fn tool_ifc(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let action = text(args, "acao")
            .unwrap_or_else(|| "exportar".to_owned())
            .to_lowercase();
        match action.as_str() {
            "exportar" | "export" => self.tool_ifc_export(args),
            "importar" | "import" => self.tool_ifc_import(args),
            "survey" | "diagnostico" | "inspecionar" => self.tool_ifc_survey(args),
            other => Err(format!(
                "Ação IFC desconhecida: '{other}'. Use 'exportar', 'importar' ou 'survey'."
            )),
        }
    }

    fn tool_ifc_export(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let schema = match text(args, "esquema") {
            Some(raw) => IfcSchema::parse(&raw).ok_or_else(|| {
                format!("Esquema IFC desconhecido: '{raw}'. Use 'ifc4', 'ifc4x3' ou 'ifc2x3'.")
            })?,
            None => IfcSchema::Ifc4,
        };
        let path = match text(args, "caminho") {
            Some(raw) => resolve_path(&raw, "ifc"),
            None => unique_path(documents_dir().join(format!(
                "{}-{}.ifc",
                file_stem(&self.project.name),
                schema.key()
            ))),
        };
        ensure_parent(&path)?;

        let mut opts = IfcExportOptions {
            schema,
            ..IfcExportOptions::default()
        };
        if let Some(v) = args.get("incluir_espacos").and_then(Value::as_bool) {
            opts.include_spaces = v;
        }
        if let Some(v) = args.get("incluir_estrutura").and_then(Value::as_bool) {
            opts.include_structure = v;
        }
        if let Some(v) = args.get("incluir_armaduras").and_then(Value::as_bool) {
            opts.include_rebar = v;
        }
        if let Some(v) = args.get("incluir_mep").and_then(Value::as_bool) {
            opts.include_mep = v;
        }
        if let Some(v) = args.get("incluir_mobiliario").and_then(Value::as_bool) {
            opts.include_furniture = v;
        }

        let report = export_ifc_file(&self.project, &path, &opts)?;
        self.message = format!("{} Salvo em {}", report.summary, path.display());
        Ok(ToolOutput::ok(self.message.clone()).with_structured(json!({
            "caminho": path.display().to_string(),
            "esquema": report.schema.file_schema(),
            "entidades": report.total_entities,
            "produtos": report.product_count,
            "sistemas": report.systems_exported,
            "classificacoes": report.classifications_exported,
            "armaduras": report.rebars_exported,
            "georreferenciado": report.georeferenced,
            "tamanho_bytes": report.file_size_bytes,
            "por_classe": report.by_class,
            "omissoes": report.omissions,
        })))
    }

    fn tool_ifc_import(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let raw = text(args, "caminho").ok_or("Informe 'caminho' do arquivo .ifc a importar.")?;
        let path = resolve_path(&raw, "ifc");
        if !path.is_file() {
            return Err(format!("Arquivo IFC não encontrado: {}", path.display()));
        }
        let opts = IfcImportOptions {
            preserve_external_psets: args
                .get("preservar_psets")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            import_classifications: args
                .get("importar_classificacoes")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        };
        let previous = self.project.clone();
        match import_ifc_file(&path, &opts) {
            Ok((imported, report)) => {
                self.project = imported;
                self.active_tab_floor_id = self.project.floors.active_floor_id;
                self.record_change(previous);
                self.fit_view_requested();
                self.message = report.summary.clone();
                Ok(
                    ToolOutput::ok(report.summary.clone()).with_structured(json!({
                        "caminho": path.display().to_string(),
                        "esquema_detectado": report.detected_schema,
                        "unidade": report.length_unit_label,
                        "escala_para_m": report.length_scale_to_m,
                        "pavimentos": report.storeys_imported,
                        "paredes": report.walls_imported,
                        "aberturas": report.openings_imported,
                        "ambientes": report.spaces_imported,
                        "pilares": report.columns_imported,
                        "vigas": report.beams_imported,
                        "fundacoes": report.footings_imported,
                        "coberturas": report.roofs_imported,
                        "circulacoes": report.circulations_imported,
                        "trechos_mep": report.runs_imported,
                        "equipamentos": report.fixtures_imported,
                        "classificacoes": report.classifications_imported,
                        "psets_externos_preservados": report.external_psets_preserved,
                        "georreferenciamento": report.georeference_imported,
                        "ignorados": report.skipped,
                        "avisos": report.warnings,
                    })),
                )
            }
            Err(error) => {
                self.project = previous;
                Err(error)
            }
        }
    }

    fn tool_ifc_survey(&self, args: &Value) -> Result<ToolOutput, String> {
        let raw = text(args, "caminho").ok_or("Informe 'caminho' do arquivo .ifc para survey.")?;
        let path = resolve_path(&raw, "ifc");
        if !path.is_file() {
            return Err(format!("Arquivo IFC não encontrado: {}", path.display()));
        }
        let report = survey_ifc_file(&path)?;
        let msg = format!(
            "Survey anônimo IFC ({}, {}, unidade {}): {} entidade(s), {} pavimento(s), {} produto(s) compatível(is) ({:.1}%), {} Pset(s) customizado(s) (sem nomes ou coordenadas).",
            report.schema,
            report.authoring_family,
            report.length_unit,
            report.total_entities,
            report.storey_count,
            report.supported_product_count,
            report.compatibility_pct,
            report.custom_pset_count,
        );
        let structured = serde_json::to_value(&report)
            .map_err(|e| format!("Falha ao serializar survey IFC: {e}"))?;
        Ok(ToolOutput::ok(msg).with_structured(structured))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::samples::SampleProject;

    #[test]
    fn mcp_ifc_exports_imports_and_surveys_anonymously() {
        let ctx = eframe::egui::Context::default();
        let mut app = FloorPlanApp::new(&ctx);
        app.project = SampleProject::CasaTerrea.build();
        app.project.name = "Residencia Privada Familia Silva".to_owned();

        let dir = std::env::temp_dir().join(format!("trazo-mcp-ifc-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);

        for schema in ["ifc4", "ifc4x3", "ifc2x3"] {
            let file_path = dir.join(format!("sample-{schema}.ifc"));
            let out = app.run_mcp_tool(
                "ifc",
                &json!({
                    "acao": "exportar",
                    "esquema": schema,
                    "caminho": file_path.to_string_lossy(),
                }),
            );
            assert!(!out.is_error, "export {schema} failed: {}", out.text);
            let data = out.structured.expect("structured export");
            assert!(data["produtos"].as_u64().unwrap_or(0) > 0);

            // Anonymous survey must not leak the confidential project name!
            let surv = app.run_mcp_tool(
                "ifc",
                &json!({
                    "acao": "survey",
                    "caminho": file_path.to_string_lossy(),
                }),
            );
            assert!(!surv.is_error, "survey {schema} failed: {}", surv.text);
            let surv_json = serde_json::to_string(&surv.structured).unwrap();
            assert!(
                !surv_json.contains("Familia Silva"),
                "survey leaked project name: {surv_json}"
            );
        }

        // Round-trip import of IFC4 into a fresh app.
        let mut imported_app = FloorPlanApp::new(&ctx);
        let ifc4_path = dir.join("sample-ifc4.ifc");
        let imp = imported_app.run_mcp_tool(
            "ifc",
            &json!({
                "acao": "importar",
                "caminho": ifc4_path.to_string_lossy(),
            }),
        );
        assert!(!imp.is_error, "import failed: {}", imp.text);
        let imp_data = imp.structured.expect("structured import");
        assert!(imp_data["paredes"].as_u64().unwrap_or(0) > 0);
        assert!(imp_data["ambientes"].as_u64().unwrap_or(0) > 0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
