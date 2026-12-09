//! Data-driven architectural building-code checks (`T-10`):
//! - Ramps (NBR 9050 Tabela 4 `slope_by_rise`, width, run rise, landings)
//! - Doors (clear width after frame deduction, clear height, leaf max, exemptions)
//! - Rooms (minimum floor area, minimum inscribed side, minimum ceiling height,
//!   natural lighting ratio `ΣA_windows / A_floor`, and natural ventilation ratio
//!   `Σ(A_windows * vent_factor) / A_floor` over exterior room walls).
//!
//! Zero hardcoded normative numbers live in this module.

use crate::domain::decimal::DecimalCommas;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{CodeDiscipline, ResolvedSection, RuleKind, stairs::stair_findings};
use crate::domain::{
    circulation::{CirculationElement, CirculationKind},
    comfort::daylight::room_window_areas_for_code,
    geometry::Point,
    model::{Opening, OpeningKind, Project, Room},
};

const EPS: f64 = 1e-6;
const MM_PER_M: f64 = 1000.0;
const PERCENT_SCALE: f64 = 100.0;

/// Ramp rules loaded from `architectural / ramps`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RampRules {
    pub slope: f64,
    pub width: f64,
    pub slope_max: f64,
    /// Ascending tiers `[rise_max_mm, slope_max_percent]` (e.g. NBR 9050 Tabela 4).
    pub slope_by_rise: Vec<[f64; 2]>,
    pub run_rise_max: f64,
    pub width_min: f64,
    pub landing_length_min: f64,
}

/// Door rules loaded from `architectural / doors`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DoorRules {
    pub clear_width_min: f64,
    pub clear_height_min: f64,
    pub leaf_width_max: f64,
    /// Frame + leaf thickness deduction in millimetres to obtain clear opening (*vão livre*).
    pub frame_allowance: f64,
    /// Case-insensitive room/label substrings exempted from door checks.
    pub exempt: Vec<String>,
}

/// Per-room-type habitability requirements loaded from `architectural / rooms`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomRuleKind {
    pub kind: String,
    pub names: Vec<String>,
    /// Minimum floor area in m².
    pub area_min: f64,
    /// Minimum inscribed width / narrower side in mm.
    pub side_min: f64,
    /// Minimum ceiling height in mm.
    pub height_min: f64,
    /// Minimum natural lighting ratio `ΣA_windows / A_floor` (0..1, e.g. `0.125` = 1/8).
    pub light_min: f64,
    /// Minimum effective natural ventilation ratio `Σ(A_windows * factor) / A_floor` (0..1, e.g. `0.0625` = 1/16).
    pub vent_min: f64,
}

/// Room habitability rules loaded from `architectural / rooms`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomRules {
    pub kinds: Vec<RoomRuleKind>,
    /// Effective openable ventilation fraction per [`WindowType`] key (`sliding`, `casement`, `fixed`, ...).
    pub window_vent_factors: BTreeMap<String, f64>,
}

/// Unified finding emitted by real-time architectural code checks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CodeFinding {
    pub element_kind: String,
    pub element_id: u64,
    pub element_name: String,
    pub section: String,
    pub rule: String,
    pub value: f64,
    pub limit: f64,
    pub unit: String,
    pub kind: RuleKind,
    pub source: Option<String>,
    pub message: String,
    pub suggestion: String,
}

/// Complete real-time building-code compliance report for a project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CodeCheckReport {
    pub active_code: String,
    pub active_amendments: Vec<String>,
    pub findings: Vec<CodeFinding>,
}

impl CodeFinding {
    /// Resolve the 2D plan position of the element that triggered this finding,
    /// so inline canvas violation badges can be placed directly over it.
    pub fn world_position(&self, project: &Project) -> Option<Point> {
        match self.element_kind.as_str() {
            "escada" | "rampa" => project
                .circulations
                .iter()
                .find(|c| c.id == self.element_id)
                .map(|c| c.origin),
            "porta" => {
                let opening = project.openings.iter().find(|o| o.id == self.element_id)?;
                let wall = project.walls.iter().find(|w| w.id == opening.wall_id)?;
                Some(wall.point_at(opening.t))
            }
            "comodo" => {
                let room = project.rooms.iter().find(|r| r.id == self.element_id)?;
                let poly = project
                    .room_usable_polygon(room)
                    .or_else(|| project.room_polygon(room))?;
                if poly.is_empty() {
                    return None;
                }
                let n = poly.len() as f64;
                let (sx, sy) = poly
                    .iter()
                    .fold((0.0, 0.0), |(ax, ay), p| (ax + p.x, ay + p.y));
                Some(Point::new(sx / n, sy / n))
            }
            _ => None,
        }
    }
}

/// Compliance status of a single item in a permit-ready checklist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermitStatus {
    Pass,
    Advisory,
    Fail,
}

impl PermitStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "CONFORME",
            Self::Advisory => "RECOMENDAÇÃO",
            Self::Fail => "PENDÊNCIA OBRIGATÓRIA",
        }
    }
}

/// One row of a permit-ready compliance checklist ready for municipal review.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PermitChecklistRow {
    pub category: String,
    pub code_ref: String,
    pub inspected_count: usize,
    pub requirement_issues: usize,
    pub advisory_issues: usize,
    pub status: PermitStatus,
    pub summary: String,
}

/// Editable municipal rule-pack draft used by the visual custom rule-pack editor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MunicipalRulePackDraft {
    pub code: String,
    pub name: String,
    pub region: String,
    pub edition: String,
    pub amends: String,
    pub stair_riser_max_mm: f64,
    pub stair_going_min_mm: f64,
    pub stair_width_min_mm: f64,
    pub stair_headroom_mm: f64,
    pub ramp_slope_max_pct: f64,
    pub ramp_width_min_mm: f64,
    pub ramp_landing_min_mm: f64,
    pub door_clear_width_min_mm: f64,
    pub door_clear_height_min_mm: f64,
    pub door_frame_allowance_mm: f64,
    pub habitable_area_min_m2: f64,
    pub habitable_side_min_mm: f64,
    pub habitable_height_min_mm: f64,
    pub habitable_light_min_pct: f64,
    pub habitable_vent_min_pct: f64,
}

impl Default for MunicipalRulePackDraft {
    fn default() -> Self {
        Self {
            code: "codigo-municipal-local".to_owned(),
            name: "Código de Obras Municipal Personalizado".to_owned(),
            region: "Município".to_owned(),
            edition: "2026".to_owned(),
            amends: String::new(),
            stair_riser_max_mm: 0.0,
            stair_going_min_mm: 0.0,
            stair_width_min_mm: 0.0,
            stair_headroom_mm: 0.0,
            ramp_slope_max_pct: 0.0,
            ramp_width_min_mm: 0.0,
            ramp_landing_min_mm: 0.0,
            door_clear_width_min_mm: 0.0,
            door_clear_height_min_mm: 0.0,
            door_frame_allowance_mm: 0.0,
            habitable_area_min_m2: 0.0,
            habitable_side_min_mm: 0.0,
            habitable_height_min_mm: 0.0,
            habitable_light_min_pct: 0.0,
            habitable_vent_min_pct: 0.0,
        }
    }
}

impl MunicipalRulePackDraft {
    /// Seed a draft from the project's currently active resolved architectural rules
    /// so zero normative defaults are hardcoded in Rust.
    pub fn from_project(project: &Project) -> Self {
        let base_key = project.codes.active_base_key(CodeDiscipline::Architectural);
        let stair_res = project
            .codes
            .resolve_section(CodeDiscipline::Architectural, "stairs");
        let stairs = serde_json::from_value::<super::stairs::StairRules>(stair_res.value)
            .unwrap_or_default();
        let (ramps, _) = resolve_ramp_rules(project);
        let (doors, _) = resolve_door_rules(project);
        let (rooms, _) = resolve_room_rules(project);
        let first_room = rooms.kinds.first().cloned().unwrap_or_default();
        Self {
            code: "codigo-municipal-local".to_owned(),
            name: format!("Código Municipal ({})", project.name),
            region: project
                .codes
                .site
                .location_label()
                .unwrap_or_else(|| "Município".to_owned()),
            edition: "2026".to_owned(),
            amends: base_key,
            stair_riser_max_mm: stairs.riser_max,
            stair_going_min_mm: stairs.going_min,
            stair_width_min_mm: stairs.width_min,
            stair_headroom_mm: stairs.headroom,
            ramp_slope_max_pct: ramps.slope_max,
            ramp_width_min_mm: ramps.width_min,
            ramp_landing_min_mm: ramps.landing_length_min,
            door_clear_width_min_mm: doors.clear_width_min,
            door_clear_height_min_mm: doors.clear_height_min,
            door_frame_allowance_mm: doors.frame_allowance,
            habitable_area_min_m2: first_room.area_min,
            habitable_side_min_mm: first_room.side_min,
            habitable_height_min_mm: first_room.height_min,
            habitable_light_min_pct: first_room.light_min * PERCENT_SCALE,
            habitable_vent_min_pct: first_room.vent_min * PERCENT_SCALE,
        }
    }

    /// Build a valid [`super::BuildingCode`] pack ready for `project.codes.install_own_code`.
    pub fn to_building_code(&self) -> super::BuildingCode {
        let code_key = self
            .code
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect::<String>();
        let mut sections = BTreeMap::new();
        let mut stairs_map = serde_json::Map::new();
        if self.stair_riser_max_mm > EPS {
            stairs_map.insert(
                "riser_max".to_owned(),
                serde_json::json!(self.stair_riser_max_mm),
            );
        }
        if self.stair_going_min_mm > EPS {
            stairs_map.insert(
                "going_min".to_owned(),
                serde_json::json!(self.stair_going_min_mm),
            );
        }
        if self.stair_width_min_mm > EPS {
            stairs_map.insert(
                "width_min".to_owned(),
                serde_json::json!(self.stair_width_min_mm),
            );
        }
        if self.stair_headroom_mm > EPS {
            stairs_map.insert(
                "headroom".to_owned(),
                serde_json::json!(self.stair_headroom_mm),
            );
        }
        if !stairs_map.is_empty() {
            sections.insert("stairs".to_owned(), serde_json::Value::Object(stairs_map));
        }

        let mut ramps_map = serde_json::Map::new();
        if self.ramp_slope_max_pct > EPS {
            ramps_map.insert(
                "slope_max".to_owned(),
                serde_json::json!(self.ramp_slope_max_pct),
            );
        }
        if self.ramp_width_min_mm > EPS {
            ramps_map.insert(
                "width_min".to_owned(),
                serde_json::json!(self.ramp_width_min_mm),
            );
        }
        if self.ramp_landing_min_mm > EPS {
            ramps_map.insert(
                "landing_length_min".to_owned(),
                serde_json::json!(self.ramp_landing_min_mm),
            );
        }
        if !ramps_map.is_empty() {
            sections.insert("ramps".to_owned(), serde_json::Value::Object(ramps_map));
        }

        let mut doors_map = serde_json::Map::new();
        if self.door_clear_width_min_mm > EPS {
            doors_map.insert(
                "clear_width_min".to_owned(),
                serde_json::json!(self.door_clear_width_min_mm),
            );
        }
        if self.door_clear_height_min_mm > EPS {
            doors_map.insert(
                "clear_height_min".to_owned(),
                serde_json::json!(self.door_clear_height_min_mm),
            );
        }
        if self.door_frame_allowance_mm >= 0.0 {
            doors_map.insert(
                "frame_allowance".to_owned(),
                serde_json::json!(self.door_frame_allowance_mm),
            );
        }
        if !doors_map.is_empty() {
            sections.insert("doors".to_owned(), serde_json::Value::Object(doors_map));
        }

        if self.habitable_area_min_m2 > EPS
            || self.habitable_side_min_mm > EPS
            || self.habitable_height_min_mm > EPS
            || self.habitable_light_min_pct > EPS
            || self.habitable_vent_min_pct > EPS
        {
            let rooms_val = serde_json::json!({
                "kinds": [
                    {
                        "kind": "permanencia_prolongada",
                        "names": ["sala", "quarto", "dormitório", "dormitorio", "suíte", "suite", "escritório", "escritorio", "living", "bedroom"],
                        "area_min": self.habitable_area_min_m2,
                        "side_min": self.habitable_side_min_mm,
                        "height_min": self.habitable_height_min_mm,
                        "light_min": self.habitable_light_min_pct / PERCENT_SCALE,
                        "vent_min": self.habitable_vent_min_pct / PERCENT_SCALE
                    }
                ]
            });
            sections.insert("rooms".to_owned(), rooms_val);
        }

        let mut sources = BTreeMap::new();
        let src =
            super::RuleSource::Text(format!("{} ({})", self.name.trim(), self.edition.trim()));
        for sec in sections.keys() {
            sources.insert(sec.clone(), src.clone());
        }

        super::BuildingCode {
            code: if code_key.is_empty() {
                "codigo-municipal-local".to_owned()
            } else {
                code_key
            },
            discipline: CodeDiscipline::Architectural,
            name: if self.name.trim().is_empty() {
                "Código Municipal".to_owned()
            } else {
                self.name.trim().to_owned()
            },
            region: self.region.trim().to_owned(),
            edition: self.edition.trim().to_owned(),
            amends: self.amends.trim().to_owned(),
            note: "Pacote municipal editado visualmente no Trazo.".to_owned(),
            sections,
            sources,
            ..Default::default()
        }
    }
}

impl CodeCheckReport {
    pub fn requirement_count(&self) -> usize {
        self.findings
            .iter()
            .filter(|f| f.kind == RuleKind::Requirement)
            .count()
    }

    pub fn advisory_count(&self) -> usize {
        self.findings.len().saturating_sub(self.requirement_count())
    }

    /// Build a permit-ready compliance checklist summarizing pass/fail status by
    /// regulatory category with active code references.
    pub fn permit_checklist(&self, project: &Project) -> Vec<PermitChecklistRow> {
        let arch_ref = if self.active_amendments.is_empty() {
            self.active_code.clone()
        } else {
            format!(
                "{} + {}",
                self.active_code,
                self.active_amendments.join(" + ")
            )
        };

        let make_row = |category: &str, section: &str, inspected: usize| -> PermitChecklistRow {
            let matching: Vec<&CodeFinding> = self
                .findings
                .iter()
                .filter(|f| f.section == section)
                .collect();
            let reqs = matching
                .iter()
                .filter(|f| f.kind == RuleKind::Requirement)
                .count();
            let advs = matching.len().saturating_sub(reqs);
            let status = if reqs > 0 {
                PermitStatus::Fail
            } else if advs > 0 {
                PermitStatus::Advisory
            } else {
                PermitStatus::Pass
            };
            let summary = if matching.is_empty() {
                format!("{inspected} elemento(s) verificado(s) sem desvios.")
            } else {
                matching
                    .iter()
                    .take(3)
                    .map(|f| format!("{}: {} ({})", f.element_name, f.message, f.suggestion))
                    .collect::<Vec<_>>()
                    .join(" | ")
            };
            PermitChecklistRow {
                category: category.to_owned(),
                code_ref: arch_ref.clone(),
                inspected_count: inspected,
                requirement_issues: reqs,
                advisory_issues: advs,
                status,
                summary,
            }
        };

        let stairs_n = project
            .circulations
            .iter()
            .filter(|c| matches!(c.kind, CirculationKind::Stair { .. }))
            .count();
        let ramps_n = project
            .circulations
            .iter()
            .filter(|c| matches!(c.kind, CirculationKind::Ramp { .. }))
            .count();
        let doors_n = project
            .openings
            .iter()
            .filter(|o| matches!(o.kind, OpeningKind::Door | OpeningKind::SaloonDoor))
            .count();
        let rooms_n = project.rooms.len();

        let struct_code = project.codes.active_base_key(CodeDiscipline::Structural);
        let elec_code = project.codes.active_base_key(CodeDiscipline::Electrical);
        let plumb_code = project.codes.active_base_key(CodeDiscipline::Plumbing);
        let site_ok = project.codes.site.location_label().is_some();

        vec![
            make_row("Escadas e Circulação Vertical", "stairs", stairs_n),
            make_row("Rampas e Acessibilidade", "ramps", ramps_n),
            make_row("Portas e Vãos Livres", "doors", doors_n),
            make_row("Cômodos, Iluminação e Ventilação", "rooms", rooms_n),
            PermitChecklistRow {
                category: "Sítio, Clima e Parâmetros Locais".to_owned(),
                code_ref: project
                    .codes
                    .site
                    .location_label()
                    .unwrap_or_else(|| "Não definido".to_owned()),
                inspected_count: usize::from(site_ok),
                requirement_issues: 0,
                advisory_issues: usize::from(!site_ok),
                status: if site_ok {
                    PermitStatus::Pass
                } else {
                    PermitStatus::Advisory
                },
                summary: if site_ok {
                    format!(
                        "Sítio configurado ({}, ZB{}, V0={:.0} m/s).",
                        project.codes.site.location_label().unwrap_or_default(),
                        project.codes.site.bioclimatic_zone.unwrap_or(0),
                        project
                            .codes
                            .site
                            .wind_v0_ms
                            .unwrap_or(project.structure.wind.v0_ms)
                    )
                } else {
                    "Selecione um preset de cidade/sítio na aba Local e clima para vincular vento, chuva e zona bioclimática.".to_owned()
                },
            },
            PermitChecklistRow {
                category: "Enquadramento Normativo Multidisciplinar".to_owned(),
                code_ref: format!(
                    "Arq: {arch_ref} | Est: {struct_code} | Ele: {elec_code} | Hid: {plumb_code}"
                ),
                inspected_count: 4,
                requirement_issues: 0,
                advisory_issues: usize::from(self.active_code == "generic"),
                status: if self.active_code == "generic" {
                    PermitStatus::Advisory
                } else {
                    PermitStatus::Pass
                },
                summary: if self.active_code == "generic" {
                    "Norma arquitetural em modo genérico; ative o preset regional (Brasil, IBC ou Eurocode/ISO) para protocolo de prefeitura.".to_owned()
                } else {
                    "Normas base e emendas fixadas com edição pinada para aprovação.".to_owned()
                },
            },
        ]
    }

    /// Export a permit-ready compliance checklist as semicolon-delimited CSV (UTF-8).
    pub fn permit_checklist_csv(&self, project: &Project) -> String {
        let mut out = String::from(
            "Categoria;Norma Ativa;Itens Verificados;Pendencias Obrigatorias;Recomendacoes;Status;Resumo e Sugestoes\n",
        );
        for row in self.permit_checklist(project) {
            let esc = |s: &str| s.replace(';', ",").replace(['\n', '\r'], " ");
            out.push_str(&format!(
                "{};{};{};{};{};{};{}\n",
                esc(&row.category),
                esc(&row.code_ref),
                row.inspected_count,
                row.requirement_issues,
                row.advisory_issues,
                row.status.label(),
                esc(&row.summary)
            ));
        }
        out
    }

    /// Export a permit-ready compliance checklist as structured Markdown for municipal dossiers.
    pub fn permit_checklist_markdown(&self, project: &Project) -> String {
        let mut out = format!(
            "# Checklist de Conformidade Normativa (Prefeitura)\n\n- **Projeto:** {}\n- **Norma arquitetural:** {}{}\n- **Pendências obrigatórias:** {}\n- **Recomendações:** {}\n\n| Categoria | Norma | Itens | Status | Observações / Correções |\n|---|---|---:|---|---|\n",
            project.name,
            self.active_code,
            if self.active_amendments.is_empty() {
                String::new()
            } else {
                format!(" + {}", self.active_amendments.join(" + "))
            },
            self.requirement_count(),
            self.advisory_count(),
        );
        for row in self.permit_checklist(project) {
            let clean = row.summary.replace('|', "/");
            out.push_str(&format!(
                "| {} | {} | {} | **{}** | {} |\n",
                row.category,
                row.code_ref,
                row.inspected_count,
                row.status.label(),
                clean
            ));
        }
        if !self.findings.is_empty() {
            out.push_str("\n## Detalhamento de Desvios\n\n");
            for f in &self.findings {
                out.push_str(&format!(
                    "- **{}** (`{}.{}` — {}): {} *Sugestão:* {}\n",
                    f.element_name,
                    f.section,
                    f.rule,
                    f.kind.label(),
                    f.message,
                    f.suggestion
                ));
            }
        }
        out
    }
}

pub fn resolve_ramp_rules(project: &Project) -> (RampRules, ResolvedSection) {
    let resolved = project
        .codes
        .resolve_section(CodeDiscipline::Architectural, "ramps");
    let rules = serde_json::from_value::<RampRules>(resolved.value.clone()).unwrap_or_default();
    (rules, resolved)
}

pub fn resolve_door_rules(project: &Project) -> (DoorRules, ResolvedSection) {
    let resolved = project
        .codes
        .resolve_section(CodeDiscipline::Architectural, "doors");
    let rules = serde_json::from_value::<DoorRules>(resolved.value.clone()).unwrap_or_default();
    (rules, resolved)
}

pub fn resolve_room_rules(project: &Project) -> (RoomRules, ResolvedSection) {
    let resolved = project
        .codes
        .resolve_section(CodeDiscipline::Architectural, "rooms");
    let rules = serde_json::from_value::<RoomRules>(resolved.value.clone()).unwrap_or_default();
    (rules, resolved)
}

/// Check a single ramp against the active `architectural/ramps` rules.
pub fn ramp_findings(project: &Project, element: &CirculationElement) -> Vec<CodeFinding> {
    let CirculationKind::Ramp {
        width_m,
        length_m,
        total_rise_m,
        landing_depth_m,
    } = element.kind
    else {
        return Vec::new();
    };
    let (rules, resolved) = resolve_ramp_rules(project);
    let mut out = Vec::new();

    let width_mm = width_m * MM_PER_M;
    let rise_mm = total_rise_m * MM_PER_M;
    let landing_mm = landing_depth_m * MM_PER_M;
    let slope_pct = if length_m > EPS {
        (total_rise_m / length_m) * PERCENT_SCALE
    } else {
        PERCENT_SCALE
    };

    let meta = |key: &str| -> (RuleKind, Option<String>) {
        resolved
            .rules
            .get(key)
            .map(|r| (r.kind, r.source.clone()))
            .unwrap_or((resolved.section_kind, resolved.section_source.clone()))
    };

    if rules.width_min > EPS && width_mm + EPS < rules.width_min {
        let (kind, source) = meta("width_min");
        out.push(CodeFinding {
            element_kind: "rampa".to_owned(),
            element_id: element.id,
            element_name: element.name.clone(),
            section: "ramps".to_owned(),
            rule: "width_min".to_owned(),
            value: width_mm,
            limit: rules.width_min,
            unit: "mm".to_owned(),
            kind,
            source,
            message: format!(
                "Largura da rampa ({:.0} mm) abaixo do mínimo de {:.0} mm.",
                width_mm, rules.width_min
            ),
            suggestion: format!("Alargue a rampa para pelo menos {:.0} mm.", rules.width_min),
        });
    }

    // Tiered slope_by_rise (e.g. NBR 9050 Tabela 4) or global slope_max.
    // When rise exceeds all tiers (e.g. > 1500 mm), keep the strictest (last)
    // tier limit instead of relaxing back to the loosest `slope_max`.
    let mut tier_limit = None;
    for &[tier_rise, tier_slope] in &rules.slope_by_rise {
        if rise_mm <= tier_rise + EPS {
            tier_limit = Some((tier_rise, tier_slope));
            break;
        }
    }
    if tier_limit.is_none()
        && let Some(&[tier_rise, tier_slope]) = rules.slope_by_rise.last()
    {
        tier_limit = Some((tier_rise, tier_slope));
    }
    if let Some((tier_rise, max_slope)) = tier_limit {
        if slope_pct > max_slope + 0.01 {
            let (kind, source) = meta("slope_by_rise");
            let req_len = total_rise_m / (max_slope / PERCENT_SCALE);
            out.push(CodeFinding {
                element_kind: "rampa".to_owned(),
                element_id: element.id,
                element_name: element.name.clone(),
                section: "ramps".to_owned(),
                rule: "slope_by_rise".to_owned(),
                value: slope_pct,
                limit: max_slope,
                unit: "%".to_owned(),
                kind,
                source,
                message: format!(
                    "Inclinação {:.2}% excede o limite de {:.2}% para desnível até {:.0} mm.",
                    slope_pct, max_slope, tier_rise
                )
                .decimal_commas(),
                suggestion: format!(
                    "Aumente o comprimento da rampa para pelo menos {:.2} m ou divida em segmentos com patamar.",
                    req_len
                )
                .decimal_commas(),
            });
        }
    } else if rules.slope_max > EPS && slope_pct > rules.slope_max + 0.01 {
        let (kind, source) = meta("slope_max");
        let req_len = total_rise_m / (rules.slope_max / PERCENT_SCALE);
        out.push(CodeFinding {
            element_kind: "rampa".to_owned(),
            element_id: element.id,
            element_name: element.name.clone(),
            section: "ramps".to_owned(),
            rule: "slope_max".to_owned(),
            value: slope_pct,
            limit: rules.slope_max,
            unit: "%".to_owned(),
            kind,
            source,
            message: format!(
                "Inclinação {:.2}% excede o máximo permitido de {:.2}%.",
                slope_pct, rules.slope_max
            )
            .decimal_commas(),
            suggestion: format!("Aumente o comprimento para pelo menos {:.2} m.", req_len)
                .decimal_commas(),
        });
    }

    if rules.run_rise_max > EPS && rise_mm > rules.run_rise_max + EPS {
        let (kind, source) = meta("run_rise_max");
        out.push(CodeFinding {
            element_kind: "rampa".to_owned(),
            element_id: element.id,
            element_name: element.name.clone(),
            section: "ramps".to_owned(),
            rule: "run_rise_max".to_owned(),
            value: rise_mm,
            limit: rules.run_rise_max,
            unit: "mm".to_owned(),
            kind,
            source,
            message: format!(
                "Desnível por segmento ({:.0} mm) excede o máximo de {:.0} mm.",
                rise_mm, rules.run_rise_max
            ),
            suggestion: "Divida a rampa em múltiplos segmentos com patamares intermediários."
                .to_owned(),
        });
    }

    if rules.landing_length_min > EPS && landing_mm + EPS < rules.landing_length_min {
        let (kind, source) = meta("landing_length_min");
        out.push(CodeFinding {
            element_kind: "rampa".to_owned(),
            element_id: element.id,
            element_name: element.name.clone(),
            section: "ramps".to_owned(),
            rule: "landing_length_min".to_owned(),
            value: landing_mm,
            limit: rules.landing_length_min,
            unit: "mm".to_owned(),
            kind,
            source,
            message: format!(
                "Patamar de rampa ({:.0} mm) abaixo do mínimo de {:.0} mm.",
                landing_mm, rules.landing_length_min
            ),
            suggestion: format!(
                "Aumente o comprimento do patamar para pelo menos {:.0} mm.",
                rules.landing_length_min
            ),
        });
    }

    out
}

/// Check a single door opening against the active `architectural/doors` rules
/// (calculating clear opening width by subtracting `frame_allowance`).
pub fn door_findings(project: &Project, opening: &Opening) -> Vec<CodeFinding> {
    if !matches!(opening.kind, OpeningKind::Door | OpeningKind::SaloonDoor) {
        return Vec::new();
    }
    let (rules, resolved) = resolve_door_rules(project);
    let mut out = Vec::new();

    // Check exemptions against adjacent room names
    if !rules.exempt.is_empty() {
        let exempt_match = project
            .rooms
            .iter()
            .filter(|r| r.wall_ids.contains(&opening.wall_id))
            .any(|r| {
                let lower = r.display_name().to_lowercase();
                rules
                    .exempt
                    .iter()
                    .any(|ex| !ex.is_empty() && lower.contains(&ex.to_lowercase()))
            });
        if exempt_match {
            return out;
        }
    }

    let meta = |key: &str| -> (RuleKind, Option<String>) {
        resolved
            .rules
            .get(key)
            .map(|r| (r.kind, r.source.clone()))
            .unwrap_or((resolved.section_kind, resolved.section_source.clone()))
    };

    let nominal_w_mm = opening.width() * MM_PER_M;
    let clear_w_mm = (nominal_w_mm - rules.frame_allowance).max(0.0);
    let clear_h_mm = opening.height().unwrap_or(project.wall_height) * MM_PER_M;
    let label = format!("Porta #{}", opening.id);

    if rules.clear_width_min > EPS && clear_w_mm + EPS < rules.clear_width_min {
        let (kind, source) = meta("clear_width_min");
        let needed_nominal = rules.clear_width_min + rules.frame_allowance;
        out.push(CodeFinding {
            element_kind: "porta".to_owned(),
            element_id: opening.id,
            element_name: label.clone(),
            section: "doors".to_owned(),
            rule: "clear_width_min".to_owned(),
            value: clear_w_mm,
            limit: rules.clear_width_min,
            unit: "mm".to_owned(),
            kind,
            source,
            message: format!(
                "Vão livre de {:.0} mm (folha {:.0} mm − batente {:.0} mm) abaixo do mínimo {:.0} mm.",
                clear_w_mm, nominal_w_mm, rules.frame_allowance, rules.clear_width_min
            ),
            suggestion: format!(
                "Aumente a largura nominal da porta para pelo menos {:.0} mm.",
                needed_nominal
            ),
        });
    }

    if rules.clear_height_min > EPS && clear_h_mm + EPS < rules.clear_height_min {
        let (kind, source) = meta("clear_height_min");
        out.push(CodeFinding {
            element_kind: "porta".to_owned(),
            element_id: opening.id,
            element_name: label.clone(),
            section: "doors".to_owned(),
            rule: "clear_height_min".to_owned(),
            value: clear_h_mm,
            limit: rules.clear_height_min,
            unit: "mm".to_owned(),
            kind,
            source,
            message: format!(
                "Altura livre de {:.0} mm abaixo do mínimo de {:.0} mm.",
                clear_h_mm, rules.clear_height_min
            ),
            suggestion: format!(
                "Aumente a altura da porta para pelo menos {:.0} mm.",
                rules.clear_height_min
            ),
        });
    }

    if rules.leaf_width_max > EPS && nominal_w_mm > rules.leaf_width_max + EPS {
        let (kind, source) = meta("leaf_width_max");
        out.push(CodeFinding {
            element_kind: "porta".to_owned(),
            element_id: opening.id,
            element_name: label,
            section: "doors".to_owned(),
            rule: "leaf_width_max".to_owned(),
            value: nominal_w_mm,
            limit: rules.leaf_width_max,
            unit: "mm".to_owned(),
            kind,
            source,
            message: format!(
                "Largura de folha {:.0} mm acima do máximo de {:.0} mm.",
                nominal_w_mm, rules.leaf_width_max
            ),
            suggestion: format!(
                "Reduza a folha ou utilize porta de duas folhas (máx. {:.0} mm).",
                rules.leaf_width_max
            ),
        });
    }

    out
}

/// Check a single room against `architectural/rooms` rules: minimum area,
/// minimum inscribed side, minimum ceiling height, natural lighting ratio
/// (`ΣA_windows / A_floor`), and natural ventilation ratio (`Σ(A_windows * factor) / A_floor`).
pub fn room_findings(project: &Project, room: &Room) -> Vec<CodeFinding> {
    let (rules, resolved) = resolve_room_rules(project);
    if rules.kinds.is_empty() {
        return Vec::new();
    }

    let name_lower = room.display_name().to_lowercase();
    let Some(rule_kind) = rules.kinds.iter().find(|rk| {
        rk.names
            .iter()
            .any(|kw| !kw.is_empty() && name_lower.contains(&kw.to_lowercase()))
    }) else {
        return Vec::new();
    };

    let (kind, source) = resolved
        .rules
        .get("kinds")
        .map(|r| (r.kind, r.source.clone()))
        .unwrap_or((resolved.section_kind, resolved.section_source.clone()));

    let mut out = Vec::new();
    let label = room.display_name().to_owned();

    let area_m2 = project
        .room_usable_area(room)
        .or_else(|| project.room_area(room))
        .unwrap_or(0.0);
    let poly = project
        .room_usable_polygon(room)
        .or_else(|| project.room_polygon(room));

    // 1. Minimum floor area
    if rule_kind.area_min > EPS && area_m2 + 1e-4 < rule_kind.area_min {
        out.push(CodeFinding {
            element_kind: "comodo".to_owned(),
            element_id: room.id,
            element_name: label.clone(),
            section: "rooms".to_owned(),
            rule: "area_min".to_owned(),
            value: area_m2,
            limit: rule_kind.area_min,
            unit: "m²".to_owned(),
            kind,
            source: source.clone(),
            message: format!(
                "Área útil {:.2} m² abaixo do mínimo de {:.2} m² para '{}'.",
                area_m2, rule_kind.area_min, rule_kind.kind
            )
            .decimal_commas(),
            suggestion: format!(
                "Amplie o cômodo para atingir pelo menos {:.2} m².",
                rule_kind.area_min
            )
            .decimal_commas(),
        });
    }

    // 2. Minimum inscribed side (narrower span projected onto longest edge & perpendicular)
    if rule_kind.side_min > EPS
        && let Some(ring) = &poly
    {
        let narrow_mm = narrower_side(ring) * MM_PER_M;
        if narrow_mm + 1.0 < rule_kind.side_min {
            out.push(CodeFinding {
                element_kind: "comodo".to_owned(),
                element_id: room.id,
                element_name: label.clone(),
                section: "rooms".to_owned(),
                rule: "side_min".to_owned(),
                value: narrow_mm,
                limit: rule_kind.side_min,
                unit: "mm".to_owned(),
                kind,
                source: source.clone(),
                message: format!(
                    "Menor dimensão inscrita ({:.0} mm) abaixo do mínimo {:.0} mm para '{}'.",
                    narrow_mm, rule_kind.side_min, rule_kind.kind
                ),
                suggestion: format!(
                    "Aumente a menor largura do cômodo para pelo menos {:.2} m.",
                    rule_kind.side_min / MM_PER_M
                )
                .decimal_commas(),
            });
        }
    }

    // 3. Minimum ceiling height
    let ceiling_m = room_ceiling_height_m(project, room);
    let ceiling_mm = ceiling_m * MM_PER_M;
    if rule_kind.height_min > EPS && ceiling_mm + 1.0 < rule_kind.height_min {
        out.push(CodeFinding {
            element_kind: "comodo".to_owned(),
            element_id: room.id,
            element_name: label.clone(),
            section: "rooms".to_owned(),
            rule: "height_min".to_owned(),
            value: ceiling_mm,
            limit: rule_kind.height_min,
            unit: "mm".to_owned(),
            kind,
            source: source.clone(),
            message: format!(
                "Pé-direito {:.2} m abaixo do mínimo {:.2} m para '{}'.",
                ceiling_m,
                rule_kind.height_min / MM_PER_M,
                rule_kind.kind
            )
            .decimal_commas(),
            suggestion: format!(
                "Eleve o pé-direito do pavimento para pelo menos {:.2} m.",
                rule_kind.height_min / MM_PER_M
            )
            .decimal_commas(),
        });
    }

    // 4 & 5. Natural lighting and ventilation ratios over exterior room walls (#132 feeds #73).
    if (rule_kind.light_min > EPS || rule_kind.vent_min > EPS) && area_m2 > EPS {
        let (window_area_m2, vent_area_m2) = room_window_areas_for_code(project, room, &rules);
        let light_ratio = window_area_m2 / area_m2;
        let vent_ratio = vent_area_m2 / area_m2;

        if rule_kind.light_min > EPS && light_ratio + 1e-4 < rule_kind.light_min {
            let needed_m2 = rule_kind.light_min * area_m2;
            out.push(CodeFinding {
                element_kind: "comodo".to_owned(),
                element_id: room.id,
                element_name: label.clone(),
                section: "rooms".to_owned(),
                rule: "light_min".to_owned(),
                value: light_ratio * PERCENT_SCALE,
                limit: rule_kind.light_min * PERCENT_SCALE,
                unit: "%".to_owned(),
                kind,
                source: source.clone(),
                message: format!(
                    "Iluminação natural {:.1}% ({:.2} m² / {:.2} m²) abaixo do mínimo de {:.1}%.",
                    light_ratio * PERCENT_SCALE,
                    window_area_m2,
                    area_m2,
                    rule_kind.light_min * PERCENT_SCALE
                )
                .decimal_commas(),
                suggestion: format!(
                    "Adicione ou amplie janelas em parede externa até atingir {:.2} m² de vão.",
                    needed_m2
                )
                .decimal_commas(),
            });
        }

        if rule_kind.vent_min > EPS && vent_ratio + 1e-4 < rule_kind.vent_min {
            let needed_m2 = rule_kind.vent_min * area_m2;
            out.push(CodeFinding {
                element_kind: "comodo".to_owned(),
                element_id: room.id,
                element_name: label,
                section: "rooms".to_owned(),
                rule: "vent_min".to_owned(),
                value: vent_ratio * PERCENT_SCALE,
                limit: rule_kind.vent_min * PERCENT_SCALE,
                unit: "%".to_owned(),
                kind,
                source,
                message: format!(
                    "Ventilação natural efetiva {:.1}% ({:.2} m² úteis / {:.2} m²) abaixo do mínimo de {:.1}%.",
                    vent_ratio * PERCENT_SCALE,
                    vent_area_m2,
                    area_m2,
                    rule_kind.vent_min * PERCENT_SCALE
                )
                .decimal_commas(),
                suggestion: format!(
                    "Amplie a área de abertura útil das janelas (ou troque folha fixa/correr por maxim-ar/abrir) até {:.2} m².",
                    needed_m2
                )
                .decimal_commas(),
            });
        }
    }

    out
}

/// Run every real-time architectural building-code check on the project.
pub fn check_project_codes(project: &Project) -> CodeCheckReport {
    let active_code = project.codes.active_base_key(CodeDiscipline::Architectural);
    let active_amendments = project.codes.architectural.amendments.clone();
    let mut findings = Vec::new();

    for el in &project.circulations {
        match el.kind {
            CirculationKind::Stair { .. } => {
                for sf in stair_findings(project, el) {
                    findings.push(CodeFinding {
                        element_kind: "escada".to_owned(),
                        element_id: el.id,
                        element_name: el.name.clone(),
                        section: "stairs".to_owned(),
                        rule: sf.rule,
                        value: sf.value,
                        limit: sf.limit,
                        unit: sf.unit,
                        kind: sf.kind,
                        source: sf.source,
                        message: sf.message,
                        suggestion: sf.suggestion,
                    });
                }
            }
            CirculationKind::Ramp { .. } => {
                findings.extend(ramp_findings(project, el));
            }
            _ => {}
        }
    }

    for opening in &project.openings {
        findings.extend(door_findings(project, opening));
    }

    for room in &project.rooms {
        findings.extend(room_findings(project, room));
    }

    CodeCheckReport {
        active_code,
        active_amendments,
        findings,
    }
}

fn room_ceiling_height_m(project: &Project, room: &Room) -> f64 {
    let default_h = project
        .active_floor()
        .map(|f| f.ceiling_height_m)
        .unwrap_or(project.wall_height);
    let mut sum = 0.0;
    let mut count = 0usize;
    for &wid in &room.wall_ids {
        if let Some(wall) = project.walls.iter().find(|w| w.id == wid) {
            sum += wall.mean_height(default_h);
            count += 1;
        }
    }
    if count > 0 {
        sum / count as f64
    } else {
        default_h
    }
}

/// Narrower span of a polygon projected onto its longest edge and perpendicular.
fn narrower_side(ring: &[Point]) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }
    let mut best_dx = 1.0;
    let mut best_dy = 0.0;
    let mut best_len_sq = 0.0;
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len_sq = dx * dx + dy * dy;
        if len_sq > best_len_sq {
            best_len_sq = len_sq;
            best_dx = dx;
            best_dy = dy;
        }
    }
    let len = best_len_sq.sqrt();
    if len <= EPS {
        return 0.0;
    }
    let ux = best_dx / len;
    let uy = best_dy / len;
    let vx = -uy;
    let vy = ux;

    let mut min_u = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for &p in ring {
        let u = p.x * ux + p.y * uy;
        let v = p.x * vx + p.y * vy;
        min_u = min_u.min(u);
        max_u = max_u.max(u);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    (max_u - min_u).min(max_v - min_v).max(0.0)
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    use crate::domain::codes::SiteClimate;

    #[test]
    fn uppercase_accented_portuguese_names_and_tall_ramps_are_checked_accurately() {
        // Uppercase accented city preset must match.
        assert!(SiteClimate::find_preset("SÃO PAULO").is_some());

        let mut project = Project::default();
        project.codes.apply_preset("brasil").unwrap();
        // Tiny windowless "SUÍTE" must still match bedroom rules (not skipped by to_ascii_lowercase).
        project
            .add_room(Point::new(0.0, 0.0), Point::new(2.0, 1.5), "SUÍTE")
            .unwrap();
        let suite_findings = room_findings(&project, &project.rooms[0]);
        assert!(
            !suite_findings.is_empty(),
            "uppercase accented 'SUÍTE' must trigger building code checks"
        );

        // Ramp with rise 1.60 m (> 1500 mm) at 7.0% slope must fail the strictest tier (5.0%),
        // not relax back to 8.333%.
        let ramp_id = project
            .add_ramp(Point::new(0.0, 4.0), 1.20, 22.86, 1.60)
            .unwrap();
        let ramp = project
            .circulations
            .iter()
            .find(|c| c.id == ramp_id)
            .unwrap();
        let rf = ramp_findings(&project, ramp);
        assert!(
            rf.iter()
                .any(|f| f.rule == "slope_by_rise" && (f.limit - 5.0).abs() < 0.01),
            "expected slope_by_rise finding with 5.0% limit, got {rf:?}"
        );
    }

    #[test]
    fn international_presets_municipal_editor_world_positions_and_permit_checklist_work() {
        // 1. Apply IBC 2024 preset and check room + door findings + world positions.
        let mut project = Project::default();
        project.codes.apply_preset("us-ibc").unwrap();
        assert_eq!(
            project.codes.active_base_key(CodeDiscipline::Architectural),
            "ibc-2024"
        );
        project
            .add_room(Point::new(0.0, 0.0), Point::new(2.0, 2.0), "Bedroom")
            .unwrap();
        let wall_id = project.walls[0].id;
        let door_id = project
            .add_opening(wall_id, OpeningKind::Door, 0.5)
            .unwrap();
        if let Some(door) = project.openings.iter_mut().find(|o| o.id == door_id) {
            door.width = Some(0.70);
        }

        let report = check_project_codes(&project);
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.section == "doors" && f.rule == "clear_width_min"),
            "IBC 2024 must flag 700mm door below 813mm clear width"
        );
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.section == "rooms" && f.rule == "area_min"),
            "IBC 2024 must flag 4 m² bedroom below 6.5 m²"
        );
        for f in &report.findings {
            assert!(
                f.world_position(&project).is_some(),
                "finding {} must resolve a 2D world position",
                f.rule
            );
        }

        // 2. Permit checklist CSV and Markdown export.
        let csv = report.permit_checklist_csv(&project);
        assert!(csv.contains("PENDÊNCIA OBRIGATÓRIA"));
        assert!(csv.contains("ibc-2024"));
        let md = report.permit_checklist_markdown(&project);
        assert!(md.contains("# Checklist de Conformidade Normativa"));
        assert!(md.contains("Detalhamento de Desvios"));

        // 3. EU Eurocode 2 + ISO 21542 preset.
        project.codes.apply_preset("eu-eurocode-iso").unwrap();
        assert_eq!(
            project.codes.active_base_key(CodeDiscipline::Architectural),
            "iso-21542"
        );
        assert_eq!(
            project.codes.active_base_key(CodeDiscipline::Structural),
            "eurocode-2"
        );

        // 4. Visual custom municipal rule-pack editor roundtrip.
        let mut draft = MunicipalRulePackDraft::from_project(&project);
        draft.code = "prefeitura-teste".to_owned();
        draft.name = "Código Municipal Teste".to_owned();
        draft.door_clear_width_min_mm = 900.0;
        let pack = draft.to_building_code();
        let pack_key = pack.code.clone();
        project.codes.install_own_code(pack).unwrap();
        project
            .codes
            .add_amendment(CodeDiscipline::Architectural, &pack_key)
            .unwrap();
        let (doors, _) = resolve_door_rules(&project);
        assert!((doors.clear_width_min - 900.0).abs() < 1e-6);
    }
}
