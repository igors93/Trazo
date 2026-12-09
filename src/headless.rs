//! Headless CLI execution mode (`trazo --headless`, Phase 6.1).
//!
//! Runs Trazo's deterministic analysis, compliance, 3D clash detection, IDS
//! audit, budgeting, and OpenBIM/COBie/BCF export pipelines directly from the
//! command line without opening a GUI window.
//!
//! Example:
//! `trazo --headless sample:casa --check --clashes --ids --cost --export-ifc out.ifc --export-cobie cobie.xlsx`

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::domain::{
    clash3d::ClashRule,
    model::Project,
    samples::SampleProject,
    verdict::safety_summary,
};
use crate::io::{
    bcf::{BcfVersion, export_bcf_bytes},
    ifc::{IfcExportOptions, IfcSchema, export_ifc_file},
    office::cobie_xlsx,
    project_file,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeadlessRequest {
    pub input: String,
    pub run_check: bool,
    pub run_clashes: bool,
    pub run_ids: bool,
    pub run_cost: bool,
    pub export_ifc: Option<PathBuf>,
    pub export_cobie: Option<PathBuf>,
    pub export_bcf: Option<PathBuf>,
    pub export_json: Option<PathBuf>,
}

/// Parses arguments following `--headless`.
pub fn parse_headless_args(args: &[String]) -> Result<HeadlessRequest, String> {
    let mut req = HeadlessRequest::default();
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "--headless" => {
                i += 1;
            }
            "--check" => {
                req.run_check = true;
                i += 1;
            }
            "--clashes" => {
                req.run_clashes = true;
                i += 1;
            }
            "--ids" => {
                req.run_ids = true;
                i += 1;
            }
            "--cost" => {
                req.run_cost = true;
                i += 1;
            }
            "--export-ifc" => {
                let next = args
                    .get(i + 1)
                    .ok_or_else(|| "Informe o caminho de saída após --export-ifc.".to_owned())?;
                req.export_ifc = Some(PathBuf::from(next));
                i += 2;
            }
            "--export-cobie" => {
                let next = args
                    .get(i + 1)
                    .ok_or_else(|| "Informe o caminho de saída após --export-cobie.".to_owned())?;
                req.export_cobie = Some(PathBuf::from(next));
                i += 2;
            }
            "--export-bcf" => {
                let next = args
                    .get(i + 1)
                    .ok_or_else(|| "Informe o caminho de saída após --export-bcf.".to_owned())?;
                req.export_bcf = Some(PathBuf::from(next));
                i += 2;
            }
            "--export-json" => {
                let next = args
                    .get(i + 1)
                    .ok_or_else(|| "Informe o caminho de saída após --export-json.".to_owned())?;
                req.export_json = Some(PathBuf::from(next));
                i += 2;
            }
            other if !other.starts_with("--") && req.input.is_empty() => {
                req.input = other.to_owned();
                i += 1;
            }
            other => {
                return Err(format!("Argumento desconhecido em --headless: {other}"));
            }
        }
    }
    if req.input.is_empty() {
        return Err(
            "Uso: trazo --headless <arquivo.trazo|sample:casa|sample:sobrado|sample:gourmet> [--check] [--clashes] [--ids] [--cost] [--export-ifc OUT.ifc] [--export-cobie OUT.xlsx] [--export-bcf OUT.bcfzip] [--export-json OUT.json]".to_owned(),
        );
    }
    Ok(req)
}

fn load_input_project(spec: &str) -> Result<Project, String> {
    match spec.trim().to_ascii_lowercase().as_str() {
        "sample:casa" | "sample:casaterrea" => Ok(SampleProject::CasaTerrea.build()),
        "sample:sobrado" => Ok(SampleProject::Sobrado.build()),
        "sample:gourmet" | "sample:areagourmet" => Ok(SampleProject::AreaGourmet.build()),
        _ => {
            let path = Path::new(spec);
            project_file::load(path).map(|(p, _)| p)
        }
    }
}

/// Executes a headless request deterministically and returns the structured JSON report.
pub fn execute_headless(req: &HeadlessRequest) -> Result<Value, String> {
    let mut project = load_input_project(&req.input)?;
    project.ensure_all_guids();

    let areas = project.area_summary();
    let mut report = serde_json::Map::new();
    report.insert("projeto".to_owned(), json!(project.name));
    report.insert(
        "resumo".to_owned(),
        json!({
            "paredes": project.walls.len(),
            "comodos": project.rooms.len(),
            "aberturas": project.openings.len(),
            "objetos": project.fixtures.len(),
            "area_util_m2": (areas.usable * 100.0).round() / 100.0,
            "area_construida_m2": (areas.constructed * 100.0).round() / 100.0,
        }),
    );

    if req.run_check {
        let safety = safety_summary(&project);
        report.insert(
            "seguranca".to_owned(),
            json!({
                "verdes": safety.green,
                "amarelos": safety.yellow,
                "vermelhos": safety.red,
                "situacao": safety.worst().map(|w| w.meaning()).unwrap_or("sem verificações"),
            }),
        );
    }

    if req.run_clashes {
        let clash = crate::domain::clash3d::detect_clashes_3d(&project, &ClashRule::defaults());
        report.insert(
            "colisoes_3d".to_owned(),
            json!({
                "solidos_verificados": clash.solids_checked,
                "colisoes_rigidas": clash.hard_count,
                "folgas_insuficientes": clash.clearance_count,
                "resumo": clash.summary,
            }),
        );
    }

    if req.run_ids {
        let rules = project.effective_ids_rules();
        let ids = project.run_ids_audit(&rules);
        report.insert(
            "auditoria_ids".to_owned(),
            json!({
                "regras": ids.rules_checked,
                "aprovados": ids.passed_checks,
                "pendentes": ids.failed_checks,
                "resumo": ids.summary,
            }),
        );
    }

    if req.run_cost {
        let cost = project.cost_estimate();
        report.insert(
            "orcamento".to_owned(),
            json!({
                "moeda": project.construction.cost.currency.code(),
                "total_brl": (cost.grand_total_brl * 100.0).round() / 100.0,
                "custo_m2_brl": (cost.cost_per_m2_brl * 100.0).round() / 100.0,
                "formatado": project.construction.cost.format_money(cost.grand_total_brl),
            }),
        );
    }

    let mut exports = serde_json::Map::new();
    if let Some(ref ifc_path) = req.export_ifc {
        let opts = IfcExportOptions {
            schema: IfcSchema::Ifc4,
            ..IfcExportOptions::default()
        };
        let rep = export_ifc_file(&project, ifc_path, &opts)?;
        exports.insert(
            "ifc".to_owned(),
            json!({
                "arquivo": ifc_path.display().to_string(),
                "produtos": rep.product_count,
                "entidades": rep.total_entities,
            }),
        );
    }
    if let Some(ref cobie_path) = req.export_cobie {
        let bytes = cobie_xlsx(&project)?;
        std::fs::write(cobie_path, &bytes).map_err(|e| format!("Erro ao salvar COBie: {e}"))?;
        exports.insert(
            "cobie".to_owned(),
            json!({
                "arquivo": cobie_path.display().to_string(),
                "bytes": bytes.len(),
            }),
        );
    }
    if let Some(ref bcf_path) = req.export_bcf {
        let bytes = export_bcf_bytes(&project, BcfVersion::V2_1)?;
        std::fs::write(bcf_path, &bytes).map_err(|e| format!("Erro ao salvar BCF: {e}"))?;
        exports.insert(
            "bcf".to_owned(),
            json!({
                "arquivo": bcf_path.display().to_string(),
                "bytes": bytes.len(),
            }),
        );
    }
    if !exports.is_empty() {
        report.insert("exportacoes".to_owned(), Value::Object(exports));
    }

    let out = Value::Object(report);
    if let Some(ref json_path) = req.export_json {
        let pretty = serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?;
        std::fs::write(json_path, pretty).map_err(|e| format!("Erro ao salvar JSON: {e}"))?;
    }
    Ok(out)
}

/// CLI entrypoint called from `main()` when `--headless` is passed.
pub fn run_cli(args: &[String]) -> Result<(), String> {
    let req = parse_headless_args(args)?;
    let report = execute_headless(&req)?;
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    println!("{text}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_cli_runs_checks_clashes_ids_cost_and_exports_artifacts() {
        let dir = std::env::temp_dir().join(format!("trazo-headless-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let ifc_path = dir.join("casa.ifc");
        let cobie_path = dir.join("casa-cobie.xlsx");
        let json_path = dir.join("casa-report.json");

        let args: Vec<String> = vec![
            "--headless".to_owned(),
            "sample:casa".to_owned(),
            "--check".to_owned(),
            "--clashes".to_owned(),
            "--ids".to_owned(),
            "--cost".to_owned(),
            "--export-ifc".to_owned(),
            ifc_path.to_string_lossy().into_owned(),
            "--export-cobie".to_owned(),
            cobie_path.to_string_lossy().into_owned(),
            "--export-json".to_owned(),
            json_path.to_string_lossy().into_owned(),
        ];
        let req = parse_headless_args(&args).unwrap();
        let report = execute_headless(&req).unwrap();

        assert!(report["resumo"]["paredes"].as_u64().unwrap() > 0);
        assert!(report["seguranca"].is_object());
        assert!(report["colisoes_3d"].is_object());
        assert!(report["auditoria_ids"].is_object());
        assert!(report["orcamento"]["total_brl"].as_f64().unwrap() > 1000.0);
        assert!(ifc_path.exists());
        assert!(cobie_path.exists());
        assert!(json_path.exists());

        let _ = std::fs::remove_file(&ifc_path);
        let _ = std::fs::remove_file(&cobie_path);
        let _ = std::fs::remove_file(&json_path);
        let _ = std::fs::remove_dir(&dir);
    }
}
