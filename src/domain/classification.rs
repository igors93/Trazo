//! BIM Classification Manager, Completeness Checks & Reviewed AI Proposals (T-43).
//!
//! Supports:
//! - **ABNT NBR 15965** (all 13 official tables `0M..5I`, Parts 1–7)
//! - **Uniclass 2015** (NBS)
//! - **OmniClass** (CSI / OCCS)
//! - **UniFormat** (ASTM E1557 / CSI)
//! - **MasterFormat** (CSI)
//! - **COBie 2.4** (buildingSMART Construction Operations Building Information Exchange)
//! - **SINAPI** & **TCPO** tables imported by the user via `.csv`, `.tsv` or `.xlsx`
//!   (no proprietary third-party tables are embedded)
//! - **Custom** office / BIM Execution Plan (BEP) tables
//!
//! Assignments are GUID-backed (either at the element-type level or as per-element
//! GUID overrides), integrate with view filters/schedules/tags, bridge directly to
//! construction quantities and unit prices, enforce mandatory human review for AI
//! and heuristic proposals, and feed `IfcClassification` / `IfcClassificationReference`
//! in IFC export (T-44).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Read as _;

use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};

use crate::domain::element::Element;
use crate::domain::fixtures::FixtureKind;
use crate::domain::graphics::StyleCategory;
use crate::domain::guid::Guid;
use crate::domain::model::{OpeningKind, Project};
use crate::domain::runs::RunKind;
use crate::domain::verdict::Light;

/// Maximum decompressed XML size when reading a single `.xlsx` entry (32 MiB).
const MAX_XLSX_XML_BYTES: usize = 32 << 20;
/// Maximum number of catalog rows imported from a single user table (protects RAM).
pub const MAX_IMPORTED_ROWS: usize = 50_000;

/// Supported BIM & construction classification standards.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ClassificationSystem {
    #[default]
    Nbr15965,
    Uniclass2015,
    OmniClass,
    UniFormat,
    MasterFormat,
    Cobie24,
    Sinapi,
    Tcpo,
    Custom,
}

impl ClassificationSystem {
    pub const ALL: [Self; 9] = [
        Self::Nbr15965,
        Self::Uniclass2015,
        Self::OmniClass,
        Self::UniFormat,
        Self::MasterFormat,
        Self::Cobie24,
        Self::Sinapi,
        Self::Tcpo,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Nbr15965 => "ABNT NBR 15965",
            Self::Uniclass2015 => "Uniclass 2015",
            Self::OmniClass => "OmniClass",
            Self::UniFormat => "UniFormat",
            Self::MasterFormat => "MasterFormat",
            Self::Cobie24 => "COBie 2.4",
            Self::Sinapi => "SINAPI (importada)",
            Self::Tcpo => "TCPO (importada)",
            Self::Custom => "Personalizada",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Nbr15965 => "nbr_15965",
            Self::Uniclass2015 => "uniclass_2015",
            Self::OmniClass => "omniclass",
            Self::UniFormat => "uniformat",
            Self::MasterFormat => "masterformat",
            Self::Cobie24 => "cobie_2_4",
            Self::Sinapi => "sinapi",
            Self::Tcpo => "tcpo",
            Self::Custom => "personalizada",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_lowercase().replace(['-', ' ', '.'], "_");
        match norm.as_str() {
            "nbr_15965" | "nbr15965" | "abnt_nbr_15965" | "15965" => Some(Self::Nbr15965),
            "uniclass_2015" | "uniclass2015" | "uniclass" => Some(Self::Uniclass2015),
            "omniclass" | "omni_class" => Some(Self::OmniClass),
            "uniformat" | "uni_format" => Some(Self::UniFormat),
            "masterformat" | "master_format" => Some(Self::MasterFormat),
            "cobie_2_4" | "cobie24" | "cobie" => Some(Self::Cobie24),
            "sinapi" => Some(Self::Sinapi),
            "tcpo" => Some(Self::Tcpo),
            "personalizada" | "custom" | "propria" | "própria" => Some(Self::Custom),
            _ => None,
        }
    }

    /// Standard publisher / authority metadata for `IfcClassification.Source`.
    pub fn source_authority(self) -> &'static str {
        match self {
            Self::Nbr15965 => "ABNT",
            Self::Uniclass2015 => "NBS",
            Self::OmniClass => "OCCS / CSI",
            Self::UniFormat => "CSI / ASTM E1557",
            Self::MasterFormat => "CSI / CSC",
            Self::Cobie24 => "buildingSMART",
            Self::Sinapi => "Caixa Econômica Federal / IBGE (tabela do usuário)",
            Self::Tcpo => "TCPO (tabela do usuário)",
            Self::Custom => "Escritório / BEP",
        }
    }

    /// Default edition string for `IfcClassification.Edition`.
    pub fn default_edition(self) -> &'static str {
        match self {
            Self::Nbr15965 => "NBR 15965-1..7",
            Self::Uniclass2015 => "2015",
            Self::OmniClass => "2012",
            Self::UniFormat => "2010",
            Self::MasterFormat => "2020",
            Self::Cobie24 => "2.4",
            Self::Sinapi => "Importada pelo usuário",
            Self::Tcpo => "Importada pelo usuário",
            Self::Custom => "1.0",
        }
    }

    /// Reference URI for `IfcClassification.Location`.
    #[allow(dead_code)]
    pub fn reference_uri(self) -> &'static str {
        match self {
            Self::Nbr15965 => "https://www.abntcatalogo.com.br/",
            Self::Uniclass2015 => "https://uniclass.thenbs.com/",
            Self::OmniClass => "https://www.csiresources.org/standards/omniclass",
            Self::UniFormat => "https://www.csiresources.org/standards/uniformat",
            Self::MasterFormat => "https://www.csiresources.org/standards/masterformat",
            Self::Cobie24 => "https://www.buildingsmart.org/",
            Self::Sinapi => "https://www.caixa.gov.br/poder-publico/modernizacao-gestao/sinapi",
            Self::Tcpo => "",
            Self::Custom => "",
        }
    }
}

/// Official metadata for one of the 13 ABNT NBR 15965 tables (`0M..5I`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nbr15965TableInfo {
    pub code: &'static str,
    pub part: &'static str,
    pub name: &'static str,
    pub scope: &'static str,
}

/// All 13 tables defined by ABNT NBR 15965 (Parts 2–7).
pub const NBR_15965_TABLES: [Nbr15965TableInfo; 13] = [
    Nbr15965TableInfo {
        code: "0M",
        part: "Parte 2",
        name: "Materiais",
        scope: "Substâncias e materiais básicos da construção (concreto, aço, cerâmica, madeira)",
    },
    Nbr15965TableInfo {
        code: "0P",
        part: "Parte 2",
        name: "Propriedades",
        scope: "Características físicas, desempenho térmico/acústico, resistência e atributos",
    },
    Nbr15965TableInfo {
        code: "1F",
        part: "Parte 3",
        name: "Fases",
        scope: "Etapas do ciclo de vida do empreendimento (estudo, projeto, obra, operação)",
    },
    Nbr15965TableInfo {
        code: "1S",
        part: "Parte 3",
        name: "Serviços",
        scope: "Serviços de projeto, gerenciamento, construção e manutenção",
    },
    Nbr15965TableInfo {
        code: "2D",
        part: "Parte 3",
        name: "Disciplinas",
        scope: "Áreas técnicas de atuação (arquitetura, estruturas, elétrica, hidráulica, telecom)",
    },
    Nbr15965TableInfo {
        code: "2F",
        part: "Parte 4",
        name: "Funções",
        scope: "Funções desempenhadas pelos subsistemas da edificação (vedação, suporte, condução)",
    },
    Nbr15965TableInfo {
        code: "2N",
        part: "Parte 4",
        name: "Níveis",
        scope: "Níveis de desenvolvimento e detalhamento da informação",
    },
    Nbr15965TableInfo {
        code: "2P",
        part: "Parte 3",
        name: "Processos",
        scope: "Processos produtivos, executivos e de gestão",
    },
    Nbr15965TableInfo {
        code: "3E",
        part: "Parte 5",
        name: "Entidades / Espaços",
        scope: "Edificações, unidades espaciais e ambientes construídos por uso",
    },
    Nbr15965TableInfo {
        code: "3R",
        part: "Parte 7",
        name: "Resultados da Construção",
        scope: "Elementos e sistemas construídos (fundações, estrutura, paredes, cobertura, MEP)",
    },
    Nbr15965TableInfo {
        code: "4A",
        part: "Parte 6",
        name: "Atividades",
        scope: "Atividades humanas realizadas nos espaços e usos da edificação",
    },
    Nbr15965TableInfo {
        code: "4U",
        part: "Parte 6",
        name: "Unidades e Recursos",
        scope: "Equipamentos, componentes, produtos e recursos construtivos",
    },
    Nbr15965TableInfo {
        code: "5I",
        part: "Parte 7",
        name: "Informações",
        scope: "Documentos técnicos, memoriais, pranchas, planilhas e registros BIM",
    },
];

/// One code entry inside a classification catalog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassificationCode {
    pub code: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_price_brl: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<StyleCategory>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
}

/// A user-imported or custom classification catalog saved with the project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassificationCatalog {
    pub system: ClassificationSystem,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub edition: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<ClassificationCode>,
}

impl ClassificationCatalog {
    pub fn effective_name(&self) -> &str {
        if self.name.trim().is_empty() {
            self.system.label()
        } else {
            self.name.trim()
        }
    }
}

/// What a classification assignment or proposal applies to.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum ClassificationTarget {
    /// Shared by every element of the same type (`Project::element_type_key`).
    Type { type_key: String },
    /// Per-instance override tied to an element's stable GUID.
    Element {
        element: Element,
        element_guid: String,
    },
}

impl ClassificationTarget {
    pub fn label(&self) -> String {
        match self {
            Self::Type { type_key } => format!("Tipo · {type_key}"),
            Self::Element {
                element,
                element_guid,
            } => {
                let short: String = element_guid.chars().take(8).collect();
                format!("Elemento #{} ({short})", element.id())
            }
        }
    }
}

/// How an active classification assignment entered the project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentOrigin {
    #[default]
    Manual,
    ApprovedHeuristic,
    ApprovedAiProposal,
    Imported,
}

impl AssignmentOrigin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::ApprovedHeuristic => "Sugestão revisada",
            Self::ApprovedAiProposal => "IA (revisada)",
            Self::Imported => "Importada",
        }
    }
}

/// One approved, GUID-backed classification assignment stored on the project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassificationAssignment {
    /// Deterministic/stable UUID of this assignment (maps to `IfcRelAssociatesClassification`).
    pub guid: String,
    pub target: ClassificationTarget,
    pub system: ClassificationSystem,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub catalog_name: String,
    pub code: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(default)]
    pub origin: AssignmentOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_by: Option<String>,
}

/// Origin of a pending classification proposal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalSource {
    #[default]
    Heuristic,
    AiAssistant,
}

impl ProposalSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Heuristic => "Motor de regras",
            Self::AiAssistant => "Assistente IA",
        }
    }
}

/// Review state of a proposed classification (human approval required before becoming active).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    #[default]
    Pending,
    Approved,
    Rejected,
}

impl ProposalStatus {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pendente de revisão",
            Self::Approved => "Aprovada",
            Self::Rejected => "Rejeitada",
        }
    }
}

/// One proposed classification waiting for explicit human review.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassificationProposal {
    pub id: u64,
    pub target: ClassificationTarget,
    pub system: ClassificationSystem,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub catalog_name: String,
    pub code: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    /// Match confidence in `0.0..=1.0`.
    pub confidence: f64,
    /// Plain-language rationale explaining why this code was proposed.
    pub rationale: String,
    #[serde(default)]
    pub source: ProposalSource,
    #[serde(default)]
    pub status: ProposalStatus,
}

/// Constructive performance tags bound to an element type or individual GUID
/// (ABNT NBR 15575 fire resistance, thermal transmittance, acoustic insulation).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceSpec {
    /// Fire resistance rating (e.g. "TRRF 60 min", "EI 90", "P-30").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fire_rating: String,
    /// Thermal transmittance U-value in W/(m²·K).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thermal_u_w_m2k: Option<f64>,
    /// Airborne sound insulation rating DnT,w / Rw in dB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acoustic_db: Option<f64>,
    /// Optional constructive performance notes or standard class.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl PerformanceSpec {
    pub fn is_empty(&self) -> bool {
        self.fire_rating.trim().is_empty()
            && self.thermal_u_w_m2k.is_none()
            && self.acoustic_db.is_none()
            && self.notes.trim().is_empty()
    }
}

/// Assignment of constructive performance tags to an element type or GUID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerformanceAssignment {
    pub target: ClassificationTarget,
    pub spec: PerformanceSpec,
}

/// Which elements an IDS (Information Delivery Specification) rule applies to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum IdsApplicability {
    #[default]
    AllElements,
    Category {
        category: StyleCategory,
    },
}

impl IdsApplicability {
    pub fn label(&self) -> String {
        match self {
            Self::AllElements => "Todos os elementos".to_owned(),
            Self::Category { category } => category.label().to_owned(),
        }
    }

    pub fn matches(&self, category: StyleCategory) -> bool {
        match self {
            Self::AllElements => true,
            Self::Category { category: target } => *target == category,
        }
    }
}

/// A single verifiable requirement in an IDS specification.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IdsRequirement {
    /// Element must carry a classification in the given standard.
    HasClassification { system: ClassificationSystem },
    /// Element must specify a non-empty fire-resistance rating (TRRF / EI).
    HasFireRating,
    /// Element must specify a thermal transmittance U <= `max_u_w_m2k`.
    MaxThermalU { max_u_w_m2k: f64 },
    /// Element must specify an acoustic rating >= `min_db` dB.
    MinAcousticDb { min_db: f64 },
    /// Element must carry a non-empty custom parameter with the given name.
    HasCustomParameter { parameter_name: String },
    /// Element must carry a non-empty identification / name.
    HasNonEmptyName,
}

impl IdsRequirement {
    pub fn label(&self) -> String {
        match self {
            Self::HasClassification { system } => {
                format!("Classificação obrigatória ({})", system.label())
            }
            Self::HasFireRating => "Resistência ao fogo (TRRF / EI) informada".to_owned(),
            Self::MaxThermalU { max_u_w_m2k } => {
                format!("Transmitância térmica U ≤ {max_u_w_m2k:.2} W/m²K")
            }
            Self::MinAcousticDb { min_db } => {
                format!("Isolamento acústico ≥ {min_db:.0} dB")
            }
            Self::HasCustomParameter { parameter_name } => {
                format!("Parâmetro personalizado \"{parameter_name}\" preenchido")
            }
            Self::HasNonEmptyName => "Identificação / nome não vazio".to_owned(),
        }
    }
}

/// A customizable IDS (buildingSMART Information Delivery Specification) rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IdsRule {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub applicability: IdsApplicability,
    #[serde(default)]
    pub requirements: Vec<IdsRequirement>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

impl IdsRule {
    /// Default pre-issue IDS checklist aligned with ABNT NBR 15965 + NBR 15575.
    pub fn preset_nbr_delivery() -> Vec<Self> {
        vec![
            Self {
                id: "IDS-01".to_owned(),
                name: "Classificação NBR 15965 em todos os elementos".to_owned(),
                description: "Todos os elementos construtivos devem possuir código ABNT NBR 15965 antes da emissão.".to_owned(),
                applicability: IdsApplicability::AllElements,
                requirements: vec![IdsRequirement::HasClassification {
                    system: ClassificationSystem::Nbr15965,
                }],
                enabled: true,
            },
            Self {
                id: "IDS-02".to_owned(),
                name: "Desempenho de paredes (TRRF, Térmico U e Acústico)".to_owned(),
                description: "Paredes devem declarar resistência ao fogo (TRRF), U ≤ 2,50 W/m²K e isolamento ≥ 40 dB (NBR 15575).".to_owned(),
                applicability: IdsApplicability::Category {
                    category: StyleCategory::Walls,
                },
                requirements: vec![
                    IdsRequirement::HasFireRating,
                    IdsRequirement::MaxThermalU { max_u_w_m2k: 2.5 },
                    IdsRequirement::MinAcousticDb { min_db: 40.0 },
                ],
                enabled: true,
            },
            Self {
                id: "IDS-03".to_owned(),
                name: "Identificação nominal de ambientes (Spaces)".to_owned(),
                description: "Todos os ambientes devem possuir nome definido para entrega COBie/Prefeitura.".to_owned(),
                applicability: IdsApplicability::Category {
                    category: StyleCategory::Rooms,
                },
                requirements: vec![IdsRequirement::HasNonEmptyName],
                enabled: true,
            },
        ]
    }
}

/// One pass/fail check produced by an IDS audit run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdsFinding {
    pub rule_id: String,
    pub rule_name: String,
    pub element: Element,
    pub element_label: String,
    pub passed: bool,
    pub message: String,
}

/// Summary report of an IDS (Information Delivery Specification) pre-issue audit.
#[derive(Clone, Debug)]
pub struct IdsAuditReport {
    pub rules_checked: usize,
    pub elements_checked: usize,
    pub passed_checks: usize,
    pub failed_checks: usize,
    pub light: Light,
    pub summary: String,
    pub findings: Vec<IdsFinding>,
}

impl IdsAuditReport {
    pub fn to_csv(&self) -> String {
        let mut out = String::from("RegraID;Regra;Elemento;Status;Detalhe\n");
        for f in &self.findings {
            let status = if f.passed { "APROVADO" } else { "PENDENTE" };
            let _ = writeln!(
                out,
                "{};{};{};{};{}",
                f.rule_id.replace(';', ","),
                f.rule_name.replace(';', ","),
                f.element_label.replace(';', ","),
                status,
                f.message.replace(';', ","),
            );
        }
        out
    }
}

/// Project-wide BIM classification store persisted in `.trazo`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectClassification {
    #[serde(default)]
    pub active_system: ClassificationSystem,
    /// Systems validated by completeness checks (when empty, checks `active_system`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_systems: Vec<ClassificationSystem>,
    /// User-imported tables (full NBR 15965, SINAPI, TCPO, Uniclass, OmniClass, Custom).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_catalogs: Vec<ClassificationCatalog>,
    /// Active, approved classifications (type-level and per-element GUID overrides).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignments: Vec<ClassificationAssignment>,
    /// AI & rule-based classification proposals awaiting human review.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<ClassificationProposal>,
    #[serde(default = "default_next_proposal_id")]
    pub next_proposal_id: u64,
    /// Constructive performance specs (fire rating, thermal U, acoustic dB) per type or element GUID.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub performance_tags: Vec<PerformanceAssignment>,
    /// Custom IDS (Information Delivery Specification) rules configured for this project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids_rules: Vec<IdsRule>,
}

fn default_next_proposal_id() -> u64 {
    1
}

impl ProjectClassification {
    pub fn is_empty(&self) -> bool {
        self.active_system == ClassificationSystem::Nbr15965
            && self.required_systems.is_empty()
            && self.custom_catalogs.is_empty()
            && self.assignments.is_empty()
            && self.proposals.is_empty()
            && self.performance_tags.is_empty()
            && self.ids_rules.is_empty()
    }

    /// Sets or updates constructive performance tags for `target`. Removing all fields clears the tag.
    pub fn set_performance(&mut self, target: ClassificationTarget, spec: PerformanceSpec) {
        self.performance_tags.retain(|p| p.target != target);
        if !spec.is_empty() {
            self.performance_tags
                .push(PerformanceAssignment { target, spec });
        }
    }

    #[allow(dead_code)]
    pub fn checked_systems(&self) -> Vec<ClassificationSystem> {
        if self.required_systems.is_empty() {
            vec![self.active_system]
        } else {
            self.required_systems.clone()
        }
    }

    /// Returns built-in reference entries merged with any user-imported entries for `system`.
    pub fn catalog_entries(&self, system: ClassificationSystem) -> Vec<ClassificationCode> {
        let mut by_code: BTreeMap<String, ClassificationCode> = BTreeMap::new();
        for entry in builtin_catalog(system) {
            by_code.insert(entry.code.clone(), entry);
        }
        for cat in &self.custom_catalogs {
            if cat.system == system {
                for entry in &cat.entries {
                    by_code.insert(entry.code.clone(), entry.clone());
                }
            }
        }
        by_code.into_values().collect()
    }

    /// Finds a specific code in `system` (user-imported overrides take priority).
    pub fn find_code(
        &self,
        system: ClassificationSystem,
        code: &str,
    ) -> Option<ClassificationCode> {
        let needle = code.trim();
        for cat in self.custom_catalogs.iter().rev() {
            if cat.system == system
                && let Some(found) = cat
                    .entries
                    .iter()
                    .find(|e| e.code.eq_ignore_ascii_case(needle))
            {
                return Some(found.clone());
            }
        }
        builtin_catalog(system)
            .into_iter()
            .find(|e| e.code.eq_ignore_ascii_case(needle))
    }

    /// Searches codes across `system` (optional NBR 15965 / prefix `table` filter and free-text `query`).
    pub fn search_codes(
        &self,
        system: ClassificationSystem,
        table_filter: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Vec<ClassificationCode> {
        let q = fold_text(query);
        let t_filter = table_filter
            .map(|t| t.trim().to_uppercase())
            .filter(|t| !t.is_empty());
        self.catalog_entries(system)
            .into_iter()
            .filter(|entry| {
                if let Some(ref tf) = t_filter {
                    let matches_table = entry
                        .table
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case(tf))
                        || entry.code.to_uppercase().starts_with(tf);
                    if !matches_table {
                        return false;
                    }
                }
                if q.is_empty() {
                    return true;
                }
                fold_text(&entry.code).contains(&q)
                    || fold_text(&entry.title).contains(&q)
                    || entry.keywords.iter().any(|k| fold_text(k).contains(&q))
            })
            .take(limit.max(1))
            .collect()
    }

    /// Imports or merges a custom catalog (e.g. SINAPI, TCPO or full NBR 15965 table).
    pub fn upsert_catalog(&mut self, catalog: ClassificationCatalog) -> usize {
        let count = catalog.entries.len();
        if let Some(existing) = self.custom_catalogs.iter_mut().find(|c| {
            c.system == catalog.system
                && c.effective_name()
                    .eq_ignore_ascii_case(catalog.effective_name())
        }) {
            let mut merged: BTreeMap<String, ClassificationCode> = existing
                .entries
                .drain(..)
                .map(|e| (e.code.clone(), e))
                .collect();
            for entry in catalog.entries {
                merged.insert(entry.code.clone(), entry);
            }
            existing.entries = merged.into_values().collect();
            if !catalog.edition.is_empty() {
                existing.edition = catalog.edition;
            }
            if !catalog.source.is_empty() {
                existing.source = catalog.source;
            }
        } else {
            self.custom_catalogs.push(catalog);
        }
        count
    }

    /// Assigns (or replaces) a classification for `(target, system)` with a stable deterministic GUID.
    pub fn assign(
        &mut self,
        target: ClassificationTarget,
        system: ClassificationSystem,
        code: &str,
        title_override: Option<&str>,
        origin: AssignmentOrigin,
        reviewed_by: Option<String>,
    ) -> Result<ClassificationAssignment, String> {
        let code = code.trim();
        if code.is_empty() {
            return Err("Informe um código de classificação não vazio.".to_owned());
        }
        let catalog_hit = self.find_code(system, code);
        let title = title_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| catalog_hit.as_ref().map(|c| c.title.clone()))
            .unwrap_or_else(|| code.to_owned());
        let table = catalog_hit
            .as_ref()
            .and_then(|c| c.table.clone())
            .or_else(|| infer_table_code(system, code));
        let catalog_name = self
            .custom_catalogs
            .iter()
            .rev()
            .find(|c| c.system == system)
            .map(|c| c.effective_name().to_owned())
            .unwrap_or_else(|| system.label().to_owned());

        let existing_guid = self
            .assignments
            .iter()
            .find(|a| a.target == target && a.system == system)
            .map(|a| a.guid.clone());
        let guid = existing_guid.unwrap_or_else(|| {
            let seed_key = format!("{}|{}|{}", target.label(), system.key(), code);
            let h = crate::domain::guid::fnv1a_seed(&[b"cls", seed_key.as_bytes()]);
            Guid::seeded(0x434C_4153_5349_4659, h).to_uuid_string()
        });

        self.assignments
            .retain(|a| !(a.target == target && a.system == system));
        let entry = ClassificationAssignment {
            guid,
            target,
            system,
            catalog_name,
            code: code.to_owned(),
            title,
            table,
            origin,
            reviewed_by,
        };
        self.assignments.push(entry.clone());
        Ok(entry)
    }

    /// Removes an assignment by GUID, returning `true` if removed.
    pub fn remove_by_guid(&mut self, guid: &str) -> bool {
        let before = self.assignments.len();
        self.assignments
            .retain(|a| !a.guid.eq_ignore_ascii_case(guid.trim()));
        self.assignments.len() < before
    }

    /// Removes an assignment matching `(target, system)`.
    pub fn remove_target(
        &mut self,
        target: &ClassificationTarget,
        system: ClassificationSystem,
    ) -> bool {
        let before = self.assignments.len();
        self.assignments
            .retain(|a| !(&a.target == target && a.system == system));
        self.assignments.len() < before
    }

    /// Queues a classification proposal for mandatory human review (never modifies `assignments` directly).
    #[allow(clippy::too_many_arguments)]
    pub fn add_proposal(
        &mut self,
        target: ClassificationTarget,
        system: ClassificationSystem,
        code: &str,
        title_override: Option<&str>,
        confidence: f64,
        rationale: String,
        source: ProposalSource,
    ) -> Result<ClassificationProposal, String> {
        let code = code.trim();
        if code.is_empty() {
            return Err("Código proposto não pode estar vazio.".to_owned());
        }
        let catalog_hit = self.find_code(system, code);
        let title = title_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| catalog_hit.as_ref().map(|c| c.title.clone()))
            .unwrap_or_else(|| code.to_owned());
        let table = catalog_hit
            .as_ref()
            .and_then(|c| c.table.clone())
            .or_else(|| infer_table_code(system, code));
        let catalog_name = self
            .custom_catalogs
            .iter()
            .rev()
            .find(|c| c.system == system)
            .map(|c| c.effective_name().to_owned())
            .unwrap_or_else(|| system.label().to_owned());

        // Deduplicate pending proposals for the same (target, system).
        self.proposals.retain(|p| {
            !(p.status == ProposalStatus::Pending && p.target == target && p.system == system)
        });
        let id = self.next_proposal_id.max(1);
        self.next_proposal_id = id + 1;
        let prop = ClassificationProposal {
            id,
            target,
            system,
            catalog_name,
            code: code.to_owned(),
            title,
            table,
            confidence: confidence.clamp(0.0, 1.0),
            rationale,
            source,
            status: ProposalStatus::Pending,
        };
        self.proposals.push(prop.clone());
        Ok(prop)
    }

    /// Approves or rejects one pending proposal after human review.
    pub fn review_proposal(
        &mut self,
        proposal_id: u64,
        approve: bool,
        reviewer: Option<String>,
    ) -> Result<Option<ClassificationAssignment>, String> {
        let prop = self
            .proposals
            .iter_mut()
            .find(|p| p.id == proposal_id)
            .ok_or_else(|| format!("Proposta de classificação #{proposal_id} não encontrada."))?;
        if !approve {
            prop.status = ProposalStatus::Rejected;
            return Ok(None);
        }
        prop.status = ProposalStatus::Approved;
        let target = prop.target.clone();
        let system = prop.system;
        let code = prop.code.clone();
        let title = prop.title.clone();
        let origin = match prop.source {
            ProposalSource::Heuristic => AssignmentOrigin::ApprovedHeuristic,
            ProposalSource::AiAssistant => AssignmentOrigin::ApprovedAiProposal,
        };
        let assignment = self.assign(target, system, &code, Some(&title), origin, reviewer)?;
        Ok(Some(assignment))
    }

    pub fn pending_proposals(&self) -> Vec<&ClassificationProposal> {
        self.proposals
            .iter()
            .filter(|p| p.status == ProposalStatus::Pending)
            .collect()
    }
}

/// Coverage breakdown for one `StyleCategory`.
#[derive(Clone, Debug, PartialEq)]
pub struct CategoryCoverage {
    pub category: StyleCategory,
    pub total: usize,
    pub classified: usize,
    pub pct: f64,
}

/// One unclassified element type reported by `classification_check`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnclassifiedType {
    pub type_key: String,
    pub category: StyleCategory,
    pub element_count: usize,
    pub system: ClassificationSystem,
}

/// Result of `Project::classification_check` (completeness & validity check).
#[derive(Clone, Debug, PartialEq)]
pub struct ClassificationCheckReport {
    pub system: ClassificationSystem,
    pub total_elements: usize,
    pub classified_elements: usize,
    pub unclassified_elements: usize,
    pub element_coverage_pct: f64,
    pub total_types: usize,
    pub classified_types: usize,
    pub unclassified_types_count: usize,
    pub type_coverage_pct: f64,
    pub pending_proposals: usize,
    pub invalid_code_count: usize,
    pub invalid_codes: Vec<String>,
    pub by_category: Vec<CategoryCoverage>,
    pub unclassified: Vec<UnclassifiedType>,
    pub light: Light,
    pub summary: String,
}

/// One row bridging BIM classifications with model quantities and optional unit prices.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassificationTakeoffRow {
    pub system: ClassificationSystem,
    pub code: String,
    pub title: String,
    pub table: Option<String>,
    pub type_key: String,
    pub category: StyleCategory,
    pub element_count: usize,
    pub quantity: f64,
    pub unit: &'static str,
    pub unit_price_brl: Option<f64>,
    pub subtotal_brl: Option<f64>,
}

/// Reference structure exported directly as `IfcClassification` + `IfcClassificationReference` (T-44).
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfcClassificationRef {
    pub rel_guid: String,
    pub system: ClassificationSystem,
    pub system_name: String,
    pub source: String,
    pub edition: String,
    pub location: String,
    pub item_reference: String,
    pub name: String,
}

/// Summary of importing a CSV/TSV/XLSX classification table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportTableSummary {
    pub system: ClassificationSystem,
    pub catalog_name: String,
    pub imported_rows: usize,
    pub priced_rows: usize,
    pub skipped_rows: usize,
}

fn fold_text(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .replace(['á', 'à', 'â', 'ã'], "a")
        .replace(['é', 'ê'], "e")
        .replace('í', "i")
        .replace(['ó', 'ô', 'õ'], "o")
        .replace('ú', "u")
        .replace('ç', "c")
}

fn infer_table_code(system: ClassificationSystem, code: &str) -> Option<String> {
    let trimmed = code.trim();
    match system {
        ClassificationSystem::Nbr15965 => {
            let prefix = trimmed.split(['.', '-', ' ']).next()?;
            NBR_15965_TABLES
                .iter()
                .find(|t| t.code.eq_ignore_ascii_case(prefix))
                .map(|t| t.code.to_owned())
        }
        ClassificationSystem::Uniclass2015 => {
            let prefix = trimmed.split('_').next()?;
            (!prefix.is_empty()).then(|| prefix.to_owned())
        }
        ClassificationSystem::OmniClass => {
            let prefix = trimmed.split('-').next()?;
            (!prefix.is_empty()).then(|| format!("Table {prefix}"))
        }
        ClassificationSystem::UniFormat => {
            let prefix: String = trimmed.chars().take(3).collect();
            (!prefix.is_empty()).then_some(prefix)
        }
        ClassificationSystem::MasterFormat => {
            let prefix = trimmed.split([' ', '.']).next()?;
            (!prefix.is_empty()).then(|| format!("Div {prefix}"))
        }
        ClassificationSystem::Cobie24 => Some("COBie".to_owned()),
        ClassificationSystem::Sinapi => Some("SINAPI".to_owned()),
        ClassificationSystem::Tcpo => Some("TCPO".to_owned()),
        ClassificationSystem::Custom => None,
    }
}

fn make_code(
    code: &str,
    title: &str,
    table: &str,
    unit: Option<&str>,
    categories: &[StyleCategory],
    keywords: &[&str],
) -> ClassificationCode {
    ClassificationCode {
        code: code.to_owned(),
        title: title.to_owned(),
        table: Some(table.to_owned()),
        parent_code: None,
        unit: unit.map(str::to_owned),
        unit_price_brl: None,
        categories: categories.to_vec(),
        keywords: keywords.iter().map(|s| (*s).to_owned()).collect(),
    }
}

/// Built-in open reference catalog for each standard (SINAPI & TCPO stay empty
/// until the user imports their own table so no proprietary data is bundled).
pub fn builtin_catalog(system: ClassificationSystem) -> Vec<ClassificationCode> {
    use StyleCategory::*;
    match system {
        ClassificationSystem::Nbr15965 => vec![
            // 0M — Materiais
            make_code(
                "0M.10.10",
                "Concreto estrutural armado",
                "0M",
                Some("m³"),
                &[Structure],
                &["concreto", "pilar", "viga", "laje", "sapata"],
            ),
            make_code(
                "0M.20.10",
                "Bloco cerâmico de vedação",
                "0M",
                Some("m²"),
                &[Walls],
                &["ceramico", "tijolo", "bloco", "alvenaria"],
            ),
            make_code(
                "0M.20.20",
                "Bloco de concreto",
                "0M",
                Some("m²"),
                &[Walls],
                &["bloco concreto", "estrutural"],
            ),
            make_code(
                "0M.30.10",
                "Aço estrutural e armaduras",
                "0M",
                Some("kg"),
                &[Structure],
                &["aco", "perfil", "vergalhao"],
            ),
            make_code(
                "0M.40.10",
                "Madeira estrutural e esquadrias",
                "0M",
                Some("m"),
                &[Structure, Openings],
                &["madeira", "mourao", "telhado", "porta"],
            ),
            // 0P — Propriedades
            make_code(
                "0P.10.10",
                "Desempenho estrutural e portante",
                "0P",
                None,
                &[Structure, Walls],
                &["estrutural", "portante", "carga"],
            ),
            make_code(
                "0P.20.10",
                "Desempenho térmico e acústico",
                "0P",
                None,
                &[Walls, Openings],
                &["termico", "acustico", "fachada"],
            ),
            // 1F — Fases
            make_code(
                "1F.10",
                "Estudo preliminar e anteprojeto",
                "1F",
                None,
                &[],
                &["estudo", "preliminar"],
            ),
            make_code(
                "1F.20",
                "Projeto executivo e detalhamento",
                "1F",
                None,
                &[],
                &["executivo", "detalhamento"],
            ),
            make_code(
                "1F.30",
                "Execução de obra",
                "1F",
                None,
                &[],
                &["obra", "construcao"],
            ),
            // 1S — Serviços
            make_code(
                "1S.10",
                "Serviços de arquitetura e engenharia",
                "1S",
                None,
                &[],
                &["projeto", "engenharia"],
            ),
            // 2D — Disciplinas
            make_code(
                "2D.10",
                "Arquitetura",
                "2D",
                None,
                &[Walls, Rooms, Openings, Fixtures],
                &["arquitetura"],
            ),
            make_code(
                "2D.20",
                "Estruturas",
                "2D",
                None,
                &[Structure],
                &["estrutura"],
            ),
            make_code(
                "2D.30",
                "Instalações elétricas",
                "2D",
                None,
                &[Electrical],
                &["eletrica"],
            ),
            make_code(
                "2D.40",
                "Instalações hidrossanitárias",
                "2D",
                None,
                &[Plumbing],
                &["hidraulica", "esgoto"],
            ),
            make_code(
                "2D.50",
                "Telecomunicações e cabeamento estruturado",
                "2D",
                None,
                &[Electrical],
                &["telecom", "dados", "rack", "wifi"],
            ),
            // 2F — Funções
            make_code(
                "2F.10",
                "Suporte estrutural",
                "2F",
                None,
                &[Structure],
                &["suporte", "pilar", "viga", "sapata"],
            ),
            make_code(
                "2F.20",
                "Vedação vertical e compartimentação",
                "2F",
                None,
                &[Walls, Openings],
                &["vedacao", "parede"],
            ),
            make_code(
                "2F.30",
                "Condução de fluidos",
                "2F",
                None,
                &[Plumbing],
                &["tubulacao", "agua", "esgoto"],
            ),
            make_code(
                "2F.40",
                "Distribuição de energia e sinais",
                "2F",
                None,
                &[Electrical],
                &["eletroduto", "eletrocalha", "cabo"],
            ),
            // 2N / 2P / 4A / 5I representative anchors across all 13 tables
            make_code(
                "2N.30",
                "Nível de informação executiva (LOD 300)",
                "2N",
                None,
                &[],
                &["lod", "nivel"],
            ),
            make_code(
                "2P.10",
                "Processo construtivo convencional",
                "2P",
                None,
                &[],
                &["processo", "execucao"],
            ),
            make_code(
                "4A.10",
                "Atividade residencial / permanência prolongada",
                "4A",
                None,
                &[Rooms],
                &["moradia", "quarto", "sala"],
            ),
            make_code(
                "5I.10",
                "Prancha técnica e memorial descritivo",
                "5I",
                None,
                &[Drawings],
                &["prancha", "desenho", "memorial"],
            ),
            // 3E — Entidades / Espaços
            make_code(
                "3E.10.10",
                "Espaço de convivência e estar (sala)",
                "3E",
                Some("m²"),
                &[Rooms],
                &["sala", "estar", "jantar", "living"],
            ),
            make_code(
                "3E.10.20",
                "Espaço de repouso (dormitório / suíte)",
                "3E",
                Some("m²"),
                &[Rooms],
                &["quarto", "suite", "dormitorio"],
            ),
            make_code(
                "3E.10.30",
                "Espaço de preparo de alimentos (cozinha / gourmet)",
                "3E",
                Some("m²"),
                &[Rooms],
                &["cozinha", "gourmet", "copa"],
            ),
            make_code(
                "3E.10.40",
                "Espaço sanitário e higiene (banheiro / lavabo)",
                "3E",
                Some("m²"),
                &[Rooms],
                &["banheiro", "lavabo", "wc", "sanitario"],
            ),
            make_code(
                "3E.10.50",
                "Espaço de serviço e lavanderia",
                "3E",
                Some("m²"),
                &[Rooms],
                &["servico", "lavanderia", "deposito"],
            ),
            make_code(
                "3E.10.60",
                "Espaço de circulação, hall e varanda",
                "3E",
                Some("m²"),
                &[Rooms],
                &[
                    "circulacao",
                    "corredor",
                    "hall",
                    "varanda",
                    "sacada",
                    "garagem",
                ],
            ),
            make_code(
                "3E.20.10",
                "Espaço de trabalho e escritório",
                "3E",
                Some("m²"),
                &[Rooms],
                &["escritorio", "office", "reuniao", "ti", "tecnica"],
            ),
            // 3R — Resultados da Construção (core element classes)
            make_code(
                "3R.10.10",
                "Fundações superficiais (sapatas e baldrames)",
                "3R",
                Some("un"),
                &[Structure],
                &["sapata", "baldrame", "sapata corrida", "fundacao"],
            ),
            make_code(
                "3R.10.20",
                "Fundações profundas (blocos sobre estacas/brocas)",
                "3R",
                Some("un"),
                &[Structure],
                &["bloco", "broca", "estaca"],
            ),
            make_code(
                "3R.20.10",
                "Pilares de concreto armado / metálicos / madeira",
                "3R",
                Some("un"),
                &[Structure],
                &["pilar", "mourao", "coluna"],
            ),
            make_code(
                "3R.20.20",
                "Vigas estruturais",
                "3R",
                Some("m"),
                &[Structure],
                &["viga", "beam"],
            ),
            make_code(
                "3R.20.30",
                "Lajes e pisos estruturais",
                "3R",
                Some("m²"),
                &[Structure, Rooms],
                &["laje", "piso"],
            ),
            make_code(
                "3R.30.10",
                "Paredes de alvenaria de vedação",
                "3R",
                Some("m²"),
                &[Walls],
                &["parede", "alvenaria", "bloco", "tijolo"],
            ),
            make_code(
                "3R.30.20",
                "Paredes de alvenaria estrutural",
                "3R",
                Some("m²"),
                &[Walls],
                &["estrutural"],
            ),
            make_code(
                "3R.30.30",
                "Fachada cortina e painéis envidraçados",
                "3R",
                Some("m²"),
                &[Walls],
                &["cortina", "vidro", "fachada"],
            ),
            make_code(
                "3R.40.10",
                "Portas e portões (esquadrias)",
                "3R",
                Some("un"),
                &[Openings],
                &["porta", "portao", "vai-e-vem"],
            ),
            make_code(
                "3R.40.20",
                "Janelas e venezianas (esquadrias)",
                "3R",
                Some("un"),
                &[Openings],
                &["janela"],
            ),
            make_code(
                "3R.40.30",
                "Vãos livres e passagens",
                "3R",
                Some("un"),
                &[Openings],
                &["vao"],
            ),
            make_code(
                "3R.50.10",
                "Terreno, implantação e terraplenagem",
                "3R",
                Some("m²"),
                &[Terrain],
                &["terreno", "lote"],
            ),
            make_code(
                "3R.60.10",
                "Coberturas e telhados",
                "3R",
                Some("m²"),
                &[Structure],
                &["telhado", "cobertura"],
            ),
            make_code(
                "3R.70.10",
                "Instalações elétricas de baixa tensão (NBR 5410)",
                "3R",
                Some("un"),
                &[Electrical],
                &[
                    "tomada",
                    "interruptor",
                    "luz",
                    "arandela",
                    "quadro",
                    "eletroduto",
                    "condutor",
                ],
            ),
            make_code(
                "3R.70.20",
                "SPDA e aterramento (NBR 5419)",
                "3R",
                Some("m"),
                &[Electrical],
                &["spda", "aterramento", "descida"],
            ),
            make_code(
                "3R.70.30",
                "Cabeamento estruturado e telecom (NBR 14565)",
                "3R",
                Some("m"),
                &[Electrical],
                &[
                    "dados",
                    "voz",
                    "telefonia",
                    "wifi",
                    "rack",
                    "cabo",
                    "eletrocalha",
                ],
            ),
            make_code(
                "3R.70.40",
                "Instalações hidrossanitárias e incêndio",
                "3R",
                Some("m"),
                &[Plumbing],
                &[
                    "tubo",
                    "tubulacao",
                    "pia",
                    "lavatorio",
                    "vaso",
                    "chuveiro",
                    "banheira",
                    "lavadora",
                    "caixa-d'agua",
                    "hidrante",
                ],
            ),
            // 4U — Unidades e Recursos (Mobiliário e equipamentos)
            make_code(
                "4U.10.10",
                "Mobiliário residencial e bancadas",
                "4U",
                Some("un"),
                &[Fixtures],
                &[
                    "bancada",
                    "mesa",
                    "sofa",
                    "cama",
                    "poltrona",
                    "guarda-roupa",
                    "escrivaninha",
                    "prateleira",
                    "rack",
                ],
            ),
            make_code(
                "4U.20.10",
                "Eletrodomésticos e equipamentos de cozinha",
                "4U",
                Some("un"),
                &[Fixtures],
                &["fogao", "geladeira", "churrasqueira"],
            ),
            make_code(
                "4U.30.10",
                "Louças e metais sanitários",
                "4U",
                Some("un"),
                &[Plumbing, Fixtures],
                &["pia", "lavatorio", "vaso", "chuveiro", "banheira"],
            ),
            make_code(
                "4U.40.10",
                "Equipamentos de TI e telecomunicações (Rack 19\" / AP)",
                "4U",
                Some("un"),
                &[Electrical],
                &["rack 19", "wi-fi", "ponto de dados", "telefonia"],
            ),
        ],
        ClassificationSystem::Uniclass2015 => vec![
            make_code(
                "EF_20_05",
                "Substructure and foundations",
                "EF",
                Some("un"),
                &[Structure],
                &["sapata", "bloco", "broca", "baldrame"],
            ),
            make_code(
                "EF_20_10",
                "Superstructure frame (columns and beams)",
                "EF",
                Some("un"),
                &[Structure],
                &["pilar", "viga", "mourao"],
            ),
            make_code(
                "EF_25_10",
                "Walls",
                "EF",
                Some("m²"),
                &[Walls],
                &["parede", "alvenaria", "bloco", "cortina"],
            ),
            make_code(
                "EF_25_30",
                "Doors, shutters and hatches",
                "EF",
                Some("un"),
                &[Openings],
                &["porta", "portao", "vao"],
            ),
            make_code(
                "EF_25_30_95",
                "Windows",
                "EF",
                Some("un"),
                &[Openings],
                &["janela"],
            ),
            make_code(
                "EF_30_10",
                "Roofs",
                "EF",
                Some("m²"),
                &[Structure],
                &["telhado", "cobertura"],
            ),
            make_code(
                "EF_35_10",
                "Stairs and ramps",
                "EF",
                Some("un"),
                &[Structure],
                &["escada", "rampa"],
            ),
            make_code(
                "SL_45_10",
                "Residential spaces",
                "SL",
                Some("m²"),
                &[Rooms],
                &["sala", "quarto", "suite", "cozinha", "banheiro", "comodo"],
            ),
            make_code(
                "SL_20_15",
                "Office and technical spaces",
                "SL",
                Some("m²"),
                &[Rooms],
                &["escritorio", "ti", "tecnica"],
            ),
            make_code(
                "Ss_55",
                "Piped supply and disposal systems",
                "Ss",
                Some("m"),
                &[Plumbing],
                &[
                    "tubo",
                    "tubulacao",
                    "pia",
                    "vaso",
                    "chuveiro",
                    "lavatorio",
                    "caixa-d'agua",
                ],
            ),
            make_code(
                "Ss_70",
                "Electrical power and lighting systems",
                "Ss",
                Some("un"),
                &[Electrical],
                &[
                    "tomada",
                    "interruptor",
                    "luz",
                    "arandela",
                    "quadro",
                    "eletroduto",
                    "condutor",
                    "spda",
                ],
            ),
            make_code(
                "Ss_75",
                "Communications, data and telecom systems",
                "Ss",
                Some("m"),
                &[Electrical],
                &["dados", "voz", "wifi", "rack", "cabo", "eletrocalha"],
            ),
            make_code(
                "Pr_40_50",
                "Furniture and interior fittings",
                "Pr",
                Some("un"),
                &[Fixtures],
                &[
                    "mesa",
                    "sofa",
                    "cama",
                    "bancada",
                    "fogao",
                    "geladeira",
                    "guarda-roupa",
                ],
            ),
            make_code(
                "En_90_10",
                "Site and land parcel",
                "En",
                Some("m²"),
                &[Terrain],
                &["terreno"],
            ),
        ],
        ClassificationSystem::OmniClass => vec![
            make_code(
                "21-01 10 10",
                "Standard Foundations",
                "Table 21",
                Some("un"),
                &[Structure],
                &["sapata", "bloco", "broca", "baldrame"],
            ),
            make_code(
                "21-02 10 10",
                "Floor & Frame Construction (Columns / Beams)",
                "Table 21",
                Some("un"),
                &[Structure],
                &["pilar", "viga", "mourao"],
            ),
            make_code(
                "21-02 20 10",
                "Exterior & Interior Walls",
                "Table 21",
                Some("m²"),
                &[Walls],
                &["parede", "alvenaria", "bloco"],
            ),
            make_code(
                "21-02 20 20",
                "Exterior Windows",
                "Table 21",
                Some("un"),
                &[Openings],
                &["janela"],
            ),
            make_code(
                "21-02 20 30",
                "Doors and Entrances",
                "Table 21",
                Some("un"),
                &[Openings],
                &["porta", "portao", "vao"],
            ),
            make_code(
                "21-04 20 10",
                "Plumbing Fixtures and Piping",
                "Table 21",
                Some("m"),
                &[Plumbing],
                &[
                    "tubo",
                    "pia",
                    "lavatorio",
                    "vaso",
                    "chuveiro",
                    "banheira",
                    "caixa-d'agua",
                ],
            ),
            make_code(
                "21-04 50 10",
                "Electrical Service, Distribution & Lighting",
                "Table 21",
                Some("un"),
                &[Electrical],
                &[
                    "tomada",
                    "interruptor",
                    "luz",
                    "arandela",
                    "quadro",
                    "eletroduto",
                    "condutor",
                    "spda",
                ],
            ),
            make_code(
                "21-04 60 10",
                "Communications & Structured Cabling",
                "Table 21",
                Some("m"),
                &[Electrical],
                &["dados", "voz", "wifi", "rack", "cabo", "eletrocalha"],
            ),
            make_code(
                "13-21 11 00",
                "Residential Living Spaces",
                "Table 13",
                Some("m²"),
                &[Rooms],
                &["sala", "quarto", "suite", "cozinha", "banheiro", "comodo"],
            ),
            make_code(
                "23-21 11 00",
                "Furniture and Casework",
                "Table 23",
                Some("un"),
                &[Fixtures],
                &["mesa", "sofa", "cama", "bancada", "fogao", "geladeira"],
            ),
            make_code(
                "21-07 10 10",
                "Site Preparation and Lot",
                "Table 21",
                Some("m²"),
                &[Terrain],
                &["terreno"],
            ),
        ],
        ClassificationSystem::UniFormat => vec![
            make_code(
                "A10",
                "Foundations",
                "A10",
                Some("un"),
                &[Structure],
                &["sapata", "bloco", "broca", "baldrame"],
            ),
            make_code(
                "B10",
                "Superstructure",
                "B10",
                Some("un"),
                &[Structure],
                &["pilar", "viga", "laje", "mourao"],
            ),
            make_code(
                "B2010",
                "Exterior Walls",
                "B20",
                Some("m²"),
                &[Walls],
                &["parede", "alvenaria", "bloco", "cortina"],
            ),
            make_code(
                "B2020",
                "Exterior Windows",
                "B20",
                Some("un"),
                &[Openings],
                &["janela"],
            ),
            make_code(
                "B2030",
                "Exterior Doors",
                "B20",
                Some("un"),
                &[Openings],
                &["porta", "portao", "vao"],
            ),
            make_code(
                "B30",
                "Roofing",
                "B30",
                Some("m²"),
                &[Structure],
                &["telhado", "cobertura"],
            ),
            make_code(
                "C10",
                "Interior Construction",
                "C10",
                Some("m²"),
                &[Rooms, Walls],
                &["comodo", "sala", "quarto"],
            ),
            make_code(
                "D20",
                "Plumbing",
                "D20",
                Some("m"),
                &[Plumbing],
                &[
                    "tubo",
                    "pia",
                    "vaso",
                    "chuveiro",
                    "lavatorio",
                    "caixa-d'agua",
                ],
            ),
            make_code(
                "D50",
                "Electrical",
                "D50",
                Some("un"),
                &[Electrical],
                &[
                    "tomada",
                    "interruptor",
                    "luz",
                    "arandela",
                    "quadro",
                    "eletroduto",
                    "condutor",
                    "spda",
                ],
            ),
            make_code(
                "D5030",
                "Communications and Security",
                "D50",
                Some("m"),
                &[Electrical],
                &["dados", "voz", "wifi", "rack", "cabo", "eletrocalha"],
            ),
            make_code(
                "E20",
                "Furnishings",
                "E20",
                Some("un"),
                &[Fixtures],
                &["mesa", "sofa", "cama", "bancada", "fogao", "geladeira"],
            ),
            make_code(
                "G10",
                "Site Preparation",
                "G10",
                Some("m²"),
                &[Terrain],
                &["terreno"],
            ),
        ],
        ClassificationSystem::MasterFormat => vec![
            make_code(
                "03 30 00",
                "Cast-in-Place Concrete",
                "Div 03",
                Some("m³"),
                &[Structure],
                &["pilar", "viga", "sapata", "bloco", "laje"],
            ),
            make_code(
                "04 20 00",
                "Unit Masonry",
                "Div 04",
                Some("m²"),
                &[Walls],
                &["parede", "alvenaria", "bloco", "tijolo"],
            ),
            make_code(
                "06 10 00",
                "Rough Carpentry & Timber",
                "Div 06",
                Some("m"),
                &[Structure],
                &["mourao", "madeira"],
            ),
            make_code(
                "08 10 00",
                "Doors and Frames",
                "Div 08",
                Some("un"),
                &[Openings],
                &["porta", "portao", "vao"],
            ),
            make_code(
                "08 50 00",
                "Windows",
                "Div 08",
                Some("un"),
                &[Openings],
                &["janela"],
            ),
            make_code(
                "09 00 00",
                "Finishes & Room Surfaces",
                "Div 09",
                Some("m²"),
                &[Rooms],
                &["sala", "quarto", "cozinha", "banheiro", "comodo"],
            ),
            make_code(
                "12 50 00",
                "Furniture & Equipment",
                "Div 12",
                Some("un"),
                &[Fixtures],
                &["mesa", "sofa", "cama", "bancada", "fogao", "geladeira"],
            ),
            make_code(
                "22 00 00",
                "Plumbing",
                "Div 22",
                Some("m"),
                &[Plumbing],
                &[
                    "tubo",
                    "pia",
                    "vaso",
                    "chuveiro",
                    "lavatorio",
                    "caixa-d'agua",
                ],
            ),
            make_code(
                "26 00 00",
                "Electrical",
                "Div 26",
                Some("un"),
                &[Electrical],
                &[
                    "tomada",
                    "interruptor",
                    "luz",
                    "arandela",
                    "quadro",
                    "eletroduto",
                    "condutor",
                    "spda",
                ],
            ),
            make_code(
                "27 10 00",
                "Structured Cabling & Communications",
                "Div 27",
                Some("m"),
                &[Electrical],
                &["dados", "voz", "wifi", "rack", "cabo", "eletrocalha"],
            ),
            make_code(
                "31 00 00",
                "Earthwork and Site",
                "Div 31",
                Some("m²"),
                &[Terrain],
                &["terreno"],
            ),
        ],
        ClassificationSystem::Cobie24 => vec![
            make_code(
                "COBie.Space",
                "COBie Space (Functional Room)",
                "COBie",
                Some("m²"),
                &[Rooms],
                &[
                    "sala",
                    "quarto",
                    "cozinha",
                    "banheiro",
                    "escritorio",
                    "comodo",
                ],
            ),
            make_code(
                "COBie.Type.Wall",
                "COBie Architectural Enclosure — Wall",
                "COBie",
                Some("m²"),
                &[Walls],
                &["parede", "alvenaria"],
            ),
            make_code(
                "COBie.Type.Opening",
                "COBie Architectural Opening (Door / Window)",
                "COBie",
                Some("un"),
                &[Openings],
                &["porta", "janela", "portao"],
            ),
            make_code(
                "COBie.Component.Structural",
                "COBie Structural Asset (Fixed)",
                "COBie",
                Some("un"),
                &[Structure],
                &["pilar", "viga", "sapata", "bloco", "mourao"],
            ),
            make_code(
                "COBie.Component.Plumbing",
                "COBie Plumbing Asset (Fixed)",
                "COBie",
                Some("un"),
                &[Plumbing],
                &[
                    "tubo",
                    "pia",
                    "vaso",
                    "chuveiro",
                    "lavatorio",
                    "caixa-d'agua",
                ],
            ),
            make_code(
                "COBie.Component.Electrical",
                "COBie Electrical Power & Lighting Asset (Fixed)",
                "COBie",
                Some("un"),
                &[Electrical],
                &[
                    "quadro",
                    "tomada",
                    "interruptor",
                    "luz",
                    "eletroduto",
                    "condutor",
                ],
            ),
            make_code(
                "COBie.Component.Telecom",
                "COBie Telecom / IT Network Asset (Fixed)",
                "COBie",
                Some("un"),
                &[Electrical],
                &["rack", "dados", "voz", "wifi", "cabo", "eletrocalha"],
            ),
            make_code(
                "COBie.Component.Furniture",
                "COBie Furniture & Equipment (Moveable)",
                "COBie",
                Some("un"),
                &[Fixtures],
                &["mesa", "sofa", "cama", "bancada", "fogao", "geladeira"],
            ),
            make_code(
                "COBie.Facility.Site",
                "COBie Facility Site",
                "COBie",
                Some("m²"),
                &[Terrain],
                &["terreno"],
            ),
        ],
        // Proprietary/external tables are never bundled: users import their own CSV/TSV/XLSX.
        ClassificationSystem::Sinapi
        | ClassificationSystem::Tcpo
        | ClassificationSystem::Custom => Vec::new(),
    }
}

/// Parses a semicolon-, comma- or tab-separated classification table (e.g. ABNT NBR 15965,
/// SINAPI, TCPO, Uniclass, OmniClass or custom CSV/TSV).
pub fn parse_classification_csv(
    text: &str,
    system: ClassificationSystem,
    catalog_name: &str,
) -> Result<(ClassificationCatalog, ImportTableSummary), String> {
    let cleaned = text.trim_start_matches('\u{feff}');
    let first_non_empty = cleaned
        .lines()
        .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .ok_or_else(|| "Arquivo CSV/TSV vazio.".to_owned())?;

    let delimiter = if first_non_empty.matches(';').count() >= first_non_empty.matches(',').count()
        && first_non_empty.matches(';').count() >= first_non_empty.matches('\t').count()
        && first_non_empty.contains(';')
    {
        ';'
    } else if first_non_empty.matches('\t').count() > first_non_empty.matches(',').count() {
        '\t'
    } else {
        ','
    };

    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        rows.push(split_delimited_row(trimmed, delimiter));
        if rows.len() > MAX_IMPORTED_ROWS + 1 {
            return Err(format!(
                "Tabela excede o limite de segurança de {MAX_IMPORTED_ROWS} linhas."
            ));
        }
    }
    build_catalog_from_rows(&rows, system, catalog_name)
}

/// Parses an `.xlsx` spreadsheet natively in pure Rust (ZIP + XML, zero extra crates).
pub fn parse_classification_xlsx(
    bytes: &[u8],
    system: ClassificationSystem,
    catalog_name: &str,
) -> Result<(ClassificationCatalog, ImportTableSummary), String> {
    let entries = read_zip_entries(bytes)?;
    let shared_strings = entries
        .get("xl/sharedStrings.xml")
        .map(|raw| parse_xlsx_shared_strings(raw))
        .unwrap_or_default();
    let sheet_xml = entries
        .get("xl/worksheets/sheet1.xml")
        .or_else(|| {
            entries
                .iter()
                .find(|(name, _)| name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml"))
                .map(|(_, data)| data)
        })
        .ok_or_else(|| "Planilha .xlsx sem aba xl/worksheets/sheet1.xml.".to_owned())?;
    let rows = parse_xlsx_sheet_rows(sheet_xml, &shared_strings)?;
    build_catalog_from_rows(&rows, system, catalog_name)
}

fn split_delimited_row(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                current.push('"');
                let _ = chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delimiter && !in_quotes {
            fields.push(current.trim().to_owned());
            current.clear();
        } else {
            current.push(c);
        }
    }
    fields.push(current.trim().to_owned());
    fields
}

fn parse_brl_number(raw: &str) -> Option<f64> {
    let cleaned = raw
        .trim()
        .trim_start_matches("R$")
        .trim_start_matches('$')
        .trim()
        .replace(' ', "");
    if cleaned.is_empty() {
        return None;
    }
    // Brazilian format `1.234,56` vs US `1,234.56` vs plain `45,90`.
    let normalized = if cleaned.contains(',') && cleaned.contains('.') {
        if cleaned.rfind(',') > cleaned.rfind('.') {
            cleaned.replace('.', "").replace(',', ".")
        } else {
            cleaned.replace(',', "")
        }
    } else if cleaned.contains(',') {
        cleaned.replace(',', ".")
    } else {
        cleaned
    };
    normalized
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn build_catalog_from_rows(
    rows: &[Vec<String>],
    system: ClassificationSystem,
    catalog_name: &str,
) -> Result<(ClassificationCatalog, ImportTableSummary), String> {
    if rows.is_empty() {
        return Err("Nenhuma linha encontrada na tabela de classificação.".to_owned());
    }

    // Detect header column mapping when the first row looks like headers.
    let first_folded: Vec<String> = rows[0].iter().map(|s| fold_text(s)).collect();
    let mut col_code: Option<usize> = None;
    let mut col_title: Option<usize> = None;
    let mut col_table: Option<usize> = None;
    let mut col_parent: Option<usize> = None;
    let mut col_unit: Option<usize> = None;
    let mut col_price: Option<usize> = None;

    for (idx, h) in first_folded.iter().enumerate() {
        if col_code.is_none()
            && matches!(
                h.as_str(),
                "codigo"
                    | "code"
                    | "cod"
                    | "sinapi"
                    | "tcpo"
                    | "codigo sinapi"
                    | "codigo_sinapi"
                    | "item"
                    | "id"
            )
        {
            col_code = Some(idx);
        } else if col_title.is_none()
            && matches!(
                h.as_str(),
                "descricao"
                    | "titulo"
                    | "title"
                    | "nome"
                    | "name"
                    | "description"
                    | "insumo"
                    | "composicao"
            )
        {
            col_title = Some(idx);
        } else if col_table.is_none()
            && matches!(h.as_str(), "tabela" | "table" | "grupo" | "group")
        {
            col_table = Some(idx);
        } else if col_parent.is_none() && matches!(h.as_str(), "pai" | "parent" | "parent_code") {
            col_parent = Some(idx);
        } else if col_unit.is_none() && matches!(h.as_str(), "unidade" | "un" | "und" | "unit") {
            col_unit = Some(idx);
        } else if col_price.is_none()
            && (h.contains("preco")
                || h.contains("price")
                || h.contains("custo")
                || h.contains("valor"))
        {
            col_price = Some(idx);
        }
    }

    let has_header = col_code.is_some() || col_title.is_some();
    let code_idx = col_code.unwrap_or(0);
    let title_idx = col_title.unwrap_or(1);
    let data_rows = if has_header { &rows[1..] } else { rows };

    let mut entries: Vec<ClassificationCode> = Vec::new();
    let mut priced_rows = 0usize;
    let mut skipped_rows = 0usize;

    for row in data_rows {
        let code = row.get(code_idx).map(|s| s.trim()).unwrap_or_default();
        let title = row.get(title_idx).map(|s| s.trim()).unwrap_or_default();
        if code.is_empty() || title.is_empty() {
            skipped_rows += 1;
            continue;
        }
        let table = col_table
            .and_then(|i| row.get(i))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| infer_table_code(system, code));
        let parent_code = col_parent
            .and_then(|i| row.get(i))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let unit = col_unit
            .and_then(|i| row.get(i))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let unit_price_brl = col_price
            .and_then(|i| row.get(i))
            .and_then(|s| parse_brl_number(s));
        if unit_price_brl.is_some() {
            priced_rows += 1;
        }
        let keywords: Vec<String> = fold_text(title)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 3)
            .map(str::to_owned)
            .collect();
        entries.push(ClassificationCode {
            code: code.to_owned(),
            title: title.to_owned(),
            table,
            parent_code,
            unit,
            unit_price_brl,
            categories: Vec::new(),
            keywords,
        });
    }

    if entries.is_empty() {
        return Err(
            "Nenhum código válido encontrado (use colunas como codigo;descricao[;tabela;unidade;preco])."
                .to_owned(),
        );
    }

    let eff_name = if catalog_name.trim().is_empty() {
        system.label().to_owned()
    } else {
        catalog_name.trim().to_owned()
    };
    let summary = ImportTableSummary {
        system,
        catalog_name: eff_name.clone(),
        imported_rows: entries.len(),
        priced_rows,
        skipped_rows,
    };
    let catalog = ClassificationCatalog {
        system,
        name: eff_name,
        edition: system.default_edition().to_owned(),
        source: system.source_authority().to_owned(),
        entries,
    };
    Ok((catalog, summary))
}

/// Minimal safe ZIP reader for `.xlsx` files (supports stored method 0 and deflate method 8).
fn read_zip_entries(bytes: &[u8]) -> Result<BTreeMap<String, String>, String> {
    if bytes.len() < 22 {
        return Err("Arquivo .xlsx inválido ou truncado.".to_owned());
    }
    // Locate End of Central Directory signature `PK\x05\x06`.
    let search_start = bytes.len().saturating_sub(65_557);
    let eocd_pos = (search_start..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&i| bytes[i..i + 4] == *b"PK\x05\x06")
        .ok_or_else(|| "Assinatura ZIP não encontrada no arquivo .xlsx.".to_owned())?;

    let entry_count = u16::from_le_bytes([bytes[eocd_pos + 10], bytes[eocd_pos + 11]]) as usize;
    let cd_offset = u32::from_le_bytes([
        bytes[eocd_pos + 16],
        bytes[eocd_pos + 17],
        bytes[eocd_pos + 18],
        bytes[eocd_pos + 19],
    ]) as usize;

    let mut out = BTreeMap::new();
    let mut pos = cd_offset;
    for _ in 0..entry_count {
        if pos + 46 > bytes.len() || bytes[pos..pos + 4] != *b"PK\x01\x02" {
            break;
        }
        let method = u16::from_le_bytes([bytes[pos + 10], bytes[pos + 11]]);
        let comp_size = u32::from_le_bytes([
            bytes[pos + 20],
            bytes[pos + 21],
            bytes[pos + 22],
            bytes[pos + 23],
        ]) as usize;
        let uncomp_size = u32::from_le_bytes([
            bytes[pos + 24],
            bytes[pos + 25],
            bytes[pos + 26],
            bytes[pos + 27],
        ]) as usize;
        let name_len = u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[pos + 30], bytes[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([bytes[pos + 32], bytes[pos + 33]]) as usize;
        let local_off = u32::from_le_bytes([
            bytes[pos + 42],
            bytes[pos + 43],
            bytes[pos + 44],
            bytes[pos + 45],
        ]) as usize;

        if pos + 46 + name_len > bytes.len() {
            break;
        }
        let name = String::from_utf8_lossy(&bytes[pos + 46..pos + 46 + name_len]).into_owned();
        pos += 46 + name_len + extra_len + comment_len;

        if !name.starts_with("xl/") || !name.ends_with(".xml") {
            continue;
        }
        if uncomp_size > MAX_XLSX_XML_BYTES {
            return Err(format!(
                "Entrada '{name}' no .xlsx excede o limite de 32 MB."
            ));
        }
        if local_off + 30 > bytes.len() || bytes[local_off..local_off + 4] != *b"PK\x03\x04" {
            continue;
        }
        let l_name_len =
            u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]]) as usize;
        let l_extra_len =
            u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]]) as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let Some(data_end) = data_start.checked_add(comp_size) else {
            continue;
        };
        if data_end > bytes.len() {
            continue;
        }
        let raw_slice = &bytes[data_start..data_end];
        let inflated = match method {
            0 => raw_slice.to_vec(),
            8 => {
                let mut decoder = DeflateDecoder::new(raw_slice);
                let mut buf = Vec::new();
                decoder
                    .by_ref()
                    .take((MAX_XLSX_XML_BYTES as u64) + 1)
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("Falha ao descomprimir '{name}' no .xlsx: {e}"))?;
                if buf.len() > MAX_XLSX_XML_BYTES {
                    return Err(format!(
                        "Entrada '{name}' no .xlsx excede 32 MB ao descomprimir."
                    ));
                }
                buf
            }
            _ => continue,
        };
        if let Ok(xml_str) = String::from_utf8(inflated) {
            out.insert(name, xml_str);
        }
    }
    Ok(out)
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn parse_xlsx_shared_strings(xml: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut rest = xml;
    while let Some(si_start) = rest.find("<si") {
        let after = &rest[si_start..];
        let Some(si_end) = after.find("</si>") else {
            break;
        };
        let block = &after[..si_end];
        let mut combined = String::new();
        let mut inner = block;
        while let Some(t_pos) = inner.find("<t") {
            let t_after = &inner[t_pos..];
            let Some(gt) = t_after.find('>') else {
                break;
            };
            let content_start = &t_after[gt + 1..];
            let Some(t_end) = content_start.find("</t>") else {
                break;
            };
            combined.push_str(&unescape_xml(&content_start[..t_end]));
            inner = &content_start[t_end + 4..];
        }
        strings.push(combined);
        rest = &after[si_end + 5..];
    }
    strings
}

fn xlsx_col_index(cell_ref: &str) -> usize {
    let mut col = 0usize;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            col = col * 26 + usize::from(b.to_ascii_uppercase() - b'A' + 1);
        } else {
            break;
        }
    }
    col.saturating_sub(1)
}

fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pattern = format!("{name}=\"");
    let start = tag.find(&pattern)? + pattern.len();
    let end = tag[start..].find('"')?;
    Some(&tag[start..start + end])
}

fn parse_xlsx_sheet_rows(xml: &str, shared_strings: &[String]) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut rest = xml;
    while let Some(row_start) = rest.find("<row") {
        let after = &rest[row_start..];
        let Some(row_end) = after.find("</row>") else {
            break;
        };
        let row_block = &after[..row_end];
        let mut row_cells: Vec<String> = Vec::new();
        let mut inner = row_block;
        while let Some(c_pos) = inner.find("<c ") {
            let c_after = &inner[c_pos..];
            let Some(tag_end) = c_after.find('>') else {
                break;
            };
            let open_tag = &c_after[..tag_end];
            let self_closing = open_tag.ends_with('/');
            let (cell_body, next_rest) = if self_closing {
                ("", &c_after[tag_end + 1..])
            } else if let Some(c_end) = c_after[tag_end + 1..].find("</c>") {
                (
                    &c_after[tag_end + 1..tag_end + 1 + c_end],
                    &c_after[tag_end + 1 + c_end + 4..],
                )
            } else {
                break;
            };
            inner = next_rest;

            let col = extract_attr(open_tag, "r")
                .map(xlsx_col_index)
                .unwrap_or(row_cells.len());
            if col < 64 && row_cells.len() <= col {
                row_cells.resize(col + 1, String::new());
            }
            let cell_type = extract_attr(open_tag, "t").unwrap_or("");
            let value = if cell_type == "inlineStr" {
                let mut text = String::new();
                if let Some(t_pos) = cell_body.find("<t")
                    && let Some(gt) = cell_body[t_pos..].find('>')
                {
                    let content = &cell_body[t_pos + gt + 1..];
                    if let Some(te) = content.find("</t>") {
                        text = unescape_xml(&content[..te]);
                    }
                }
                text
            } else if let Some(v_start) = cell_body.find("<v>")
                && let Some(v_end) = cell_body[v_start + 3..].find("</v>")
            {
                let raw_val = &cell_body[v_start + 3..v_start + 3 + v_end];
                if cell_type == "s" {
                    raw_val
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| shared_strings.get(idx))
                        .cloned()
                        .unwrap_or_default()
                } else {
                    unescape_xml(raw_val)
                }
            } else {
                String::new()
            };
            if col < row_cells.len() {
                row_cells[col] = value.trim().to_owned();
            }
        }
        if row_cells.iter().any(|c| !c.is_empty()) {
            rows.push(row_cells);
            if rows.len() > MAX_IMPORTED_ROWS + 1 {
                return Err(format!(
                    "Planilha .xlsx excede o limite de {MAX_IMPORTED_ROWS} linhas."
                ));
            }
        }
        rest = &after[row_end + 6..];
    }
    Ok(rows)
}

impl Project {
    /// Classifiable model elements on the active storey (excluding plain 2D annotations/drawings).
    pub fn classifiable_elements(&self) -> Vec<Element> {
        let mut out = Vec::new();
        if self.terrain.is_some() {
            out.push(Element::Terrain(1));
        }
        for w in &self.walls {
            out.push(Element::Wall(w.id));
        }
        for r in &self.rooms {
            out.push(Element::Room(r.id));
        }
        for o in &self.openings {
            out.push(Element::Opening(o.id));
        }
        for f in &self.fixtures {
            out.push(Element::Fixture(f.id));
        }
        for run in &self.runs {
            out.push(Element::Run(run.id));
        }
        out
    }

    /// Resolves the active classification of `element` for `system`
    /// (per-element GUID override first, then type-level assignment).
    pub fn element_classification(
        &self,
        element: Element,
        system: ClassificationSystem,
    ) -> Option<&ClassificationAssignment> {
        let elem_guid = self
            .guids
            .element_guid(element.id())
            .map(Guid::to_uuid_string);
        if let Some(found) = self.classification.assignments.iter().find(|a| {
            a.system == system
                && matches!(
                    &a.target,
                    ClassificationTarget::Element {
                        element: e,
                        element_guid: g,
                    } if *e == element || elem_guid.as_deref() == Some(g.as_str())
                )
        }) {
            return Some(found);
        }
        let type_key = self.element_type_key(element)?;
        self.classification.assignments.iter().find(|a| {
            a.system == system
                && matches!(
                    &a.target,
                    ClassificationTarget::Type { type_key: tk } if *tk == type_key
                )
        })
    }

    /// Returns all classifications across all systems applicable to `element`.
    pub fn all_element_classifications(&self, element: Element) -> Vec<&ClassificationAssignment> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for sys in ClassificationSystem::ALL {
            if let Some(a) = self.element_classification(element, sys)
                && seen.insert((sys, a.code.as_str()))
            {
                out.push(a);
            }
        }
        out
    }

    /// Formats `element`'s classifications for `IfcClassificationReference` export (T-44).
    #[allow(dead_code)]
    pub fn ifc_classification_references(&self, element: Element) -> Vec<IfcClassificationRef> {
        self.all_element_classifications(element)
            .into_iter()
            .map(|a| {
                let custom = self
                    .classification
                    .custom_catalogs
                    .iter()
                    .rev()
                    .find(|c| c.system == a.system);
                IfcClassificationRef {
                    rel_guid: a.guid.clone(),
                    system: a.system,
                    system_name: if a.catalog_name.is_empty() {
                        a.system.label().to_owned()
                    } else {
                        a.catalog_name.clone()
                    },
                    source: custom
                        .map(|c| c.source.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| a.system.source_authority().to_owned()),
                    edition: custom
                        .map(|c| c.edition.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| a.system.default_edition().to_owned()),
                    location: a.system.reference_uri().to_owned(),
                    item_reference: a.code.clone(),
                    name: a.title.clone(),
                }
            })
            .collect()
    }

    /// Runs the deterministic rule & keyword classifier to queue `Pending` proposals
    /// for all unclassified element types in `system` (human review required!).
    pub fn suggest_classifications(
        &mut self,
        system: ClassificationSystem,
    ) -> Vec<ClassificationProposal> {
        let catalog = self.classification.catalog_entries(system);
        if catalog.is_empty() {
            return Vec::new();
        }
        let elements = self.classifiable_elements();
        let mut types: BTreeMap<String, (StyleCategory, Element)> = BTreeMap::new();
        for el in elements {
            if let Some(tk) = self.element_type_key(el) {
                types
                    .entry(tk)
                    .or_insert_with(|| (self.element_style_category(el), el));
            }
        }

        let mut created = Vec::new();
        for (type_key, (cat, sample_el)) in types {
            let target = ClassificationTarget::Type {
                type_key: type_key.clone(),
            };
            // Skip types already classified in this system.
            let already = self
                .classification
                .assignments
                .iter()
                .any(|a| a.system == system && a.target == target);
            if already {
                continue;
            }
            if let Some((code, confidence, rationale)) =
                self.match_best_code(system, &catalog, &type_key, cat, sample_el)
                && let Ok(prop) = self.classification.add_proposal(
                    target,
                    system,
                    &code.code,
                    Some(&code.title),
                    confidence,
                    rationale,
                    ProposalSource::Heuristic,
                )
            {
                created.push(prop);
            }
        }
        created
    }

    fn match_best_code(
        &self,
        system: ClassificationSystem,
        catalog: &[ClassificationCode],
        type_key: &str,
        category: StyleCategory,
        sample: Element,
    ) -> Option<(ClassificationCode, f64, String)> {
        // 1. Direct deterministic semantic rule for standard systems.
        let direct_code: Option<(&str, &str)> = match (system, sample) {
            (ClassificationSystem::Nbr15965, Element::Wall(id)) => {
                let wall = self.walls.iter().find(|w| w.id == id);
                if wall.is_some_and(|w| w.shape.curtain.is_some()) {
                    Some((
                        "3R.30.30",
                        "Parede configurada como fachada cortina envidraçada.",
                    ))
                } else if fold_text(type_key).contains("estrutural") {
                    Some((
                        "3R.30.20",
                        "Alvenaria identificada como estrutural no nome do tipo.",
                    ))
                } else {
                    Some((
                        "3R.30.10",
                        "Parede de alvenaria de vedação vertical (tabela 3R).",
                    ))
                }
            }
            (ClassificationSystem::Nbr15965, Element::Opening(id)) => {
                match self.openings.iter().find(|o| o.id == id).map(|o| o.kind) {
                    Some(OpeningKind::Window) => Some((
                        "3R.40.20",
                        "Abertura do tipo janela (esquadria, tabela 3R).",
                    )),
                    Some(OpeningKind::Gap) => {
                        Some(("3R.40.30", "Vão livre sem folha (tabela 3R)."))
                    }
                    _ => Some((
                        "3R.40.10",
                        "Abertura de porta/portão (esquadria, tabela 3R).",
                    )),
                }
            }
            (ClassificationSystem::Nbr15965, Element::Room(_)) => {
                let f = fold_text(type_key);
                if f.contains("banheiro") || f.contains("lavabo") || f.contains("wc") {
                    Some(("3E.10.40", "Espaço sanitário/banheiro (tabela 3E)."))
                } else if f.contains("cozinha") || f.contains("gourmet") || f.contains("copa") {
                    Some((
                        "3E.10.30",
                        "Espaço de preparo de alimentos/cozinha (tabela 3E).",
                    ))
                } else if f.contains("quarto") || f.contains("suite") || f.contains("dormit") {
                    Some(("3E.10.20", "Espaço de repouso/dormitório (tabela 3E)."))
                } else if f.contains("escrit") || f.contains("office") || f.contains("ti") {
                    Some(("3E.20.10", "Espaço de trabalho/escritório (tabela 3E)."))
                } else if f.contains("servico") || f.contains("lavanderia") {
                    Some(("3E.10.50", "Espaço de serviço/lavanderia (tabela 3E)."))
                } else if f.contains("circula")
                    || f.contains("hall")
                    || f.contains("varanda")
                    || f.contains("garagem")
                {
                    Some((
                        "3E.10.60",
                        "Espaço de circulação/varanda/garagem (tabela 3E).",
                    ))
                } else {
                    Some((
                        "3E.10.10",
                        "Espaço residencial de convivência/estar (tabela 3E).",
                    ))
                }
            }
            (ClassificationSystem::Nbr15965, Element::Fixture(id)) => {
                match self.fixtures.iter().find(|f| f.id == id).map(|f| f.kind) {
                    Some(FixtureKind::Column | FixtureKind::TimberPost) => {
                        Some(("3R.20.10", "Pilar/mourão estrutural (tabela 3R)."))
                    }
                    Some(FixtureKind::Footing) => {
                        Some(("3R.10.10", "Sapata de fundação superficial (tabela 3R)."))
                    }
                    Some(FixtureKind::PileCap) => {
                        Some(("3R.10.20", "Bloco sobre estaca/broca (tabela 3R)."))
                    }
                    Some(k) if k.is_telecom() => Some((
                        "3R.70.30",
                        "Ponto/rack de telecomunicações e cabeamento estruturado.",
                    )),
                    Some(k) if k.is_electrical() => Some((
                        "3R.70.10",
                        "Dispositivo elétrico de baixa tensão (NBR 5410).",
                    )),
                    Some(k) if k.is_plumbing() || k == FixtureKind::WaterTank => Some((
                        "3R.70.40",
                        "Peça sanitária ou reservatório hidrossanitário.",
                    )),
                    Some(
                        FixtureKind::Stove
                        | FixtureKind::WoodStove
                        | FixtureKind::Fridge
                        | FixtureKind::Grill,
                    ) => Some((
                        "4U.20.10",
                        "Eletrodoméstico/equipamento de cozinha (tabela 4U).",
                    )),
                    _ => Some((
                        "4U.10.10",
                        "Mobiliário ou bancada arquitetônica (tabela 4U).",
                    )),
                }
            }
            (ClassificationSystem::Nbr15965, Element::Run(id)) => {
                match self.runs.iter().find(|r| r.id == id).map(|r| r.kind) {
                    Some(RunKind::Beam) => Some(("3R.20.20", "Viga estrutural linear 3D.")),
                    Some(RunKind::StripFooting) => {
                        Some(("3R.10.10", "Sapata corrida / baldrame estrutural."))
                    }
                    Some(RunKind::Pipe | RunKind::Duct) => {
                        Some(("3R.70.40", "Tubulação/duto hidrossanitário ou mecânico."))
                    }
                    Some(RunKind::DownConductor | RunKind::GroundConductor) => {
                        Some(("3R.70.20", "Condutor de SPDA / aterramento (NBR 5419)."))
                    }
                    Some(RunKind::Cable | RunKind::CableTray) => Some((
                        "3R.70.30",
                        "Cabo de dados ou eletrocalha de telecom (NBR 14565).",
                    )),
                    Some(RunKind::Conduit | RunKind::Wire) => {
                        Some(("3R.70.10", "Eletroduto ou condutor elétrico (NBR 5410)."))
                    }
                    None => None,
                }
            }
            (ClassificationSystem::Nbr15965, Element::Terrain(_)) => {
                Some(("3R.50.10", "Terreno e implantação da obra."))
            }
            _ => None,
        };

        if let Some((code_str, reason)) = direct_code
            && let Some(found) = catalog
                .iter()
                .find(|c| c.code.eq_ignore_ascii_case(code_str))
        {
            return Some((found.clone(), 0.92, reason.to_owned()));
        }

        // 2. General keyword & category scoring across any system (including imported SINAPI/TCPO/Uniclass/OmniClass/COBie).
        let tokens: Vec<String> = fold_text(type_key)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 3)
            .map(str::to_owned)
            .collect();
        let mut best: Option<(&ClassificationCode, f64, Vec<String>)> = None;
        for entry in catalog {
            let mut score = 0.0_f64;
            let mut hits = Vec::new();
            if entry.categories.contains(&category) {
                score += 2.0;
            }
            let title_folded = fold_text(&entry.title);
            for tok in &tokens {
                if entry.keywords.iter().any(|k| {
                    let kf = fold_text(k);
                    kf == *tok || (tok.len() >= 4 && (kf.contains(tok) || tok.contains(&kf)))
                }) {
                    score += 3.0;
                    if !hits.contains(tok) {
                        hits.push(tok.clone());
                    }
                } else if title_folded.contains(tok) {
                    score += 1.5;
                    if !hits.contains(tok) {
                        hits.push(tok.clone());
                    }
                }
            }
            if score > 0.0 && best.as_ref().is_none_or(|b| score > b.1) {
                best = Some((entry, score, hits));
            }
        }
        best.map(|(entry, score, hits)| {
            let conf = (0.45 + (score / 10.0)).clamp(0.45, 0.90);
            let reason = if hits.is_empty() {
                format!(
                    "Correspondência por categoria ({}) na tabela {}.",
                    category.label(),
                    system.label()
                )
            } else {
                format!(
                    "Correspondência por palavras-chave ({}) na tabela {}.",
                    hits.join(", "),
                    system.label()
                )
            };
            (entry.clone(), conf, reason)
        })
    }

    /// Runs the BIM classification completeness & validity check (`classification_check`).
    pub fn classification_check(&self, system: ClassificationSystem) -> ClassificationCheckReport {
        let elements = self.classifiable_elements();
        let total_elements = elements.len();
        let mut classified_elements = 0usize;
        let mut cat_totals: BTreeMap<&'static str, (StyleCategory, usize, usize)> = BTreeMap::new();
        let mut type_counts: BTreeMap<String, (StyleCategory, usize, bool)> = BTreeMap::new();

        for el in &elements {
            let cat = self.element_style_category(*el);
            let is_cls = self.element_classification(*el, system).is_some();
            if is_cls {
                classified_elements += 1;
            }
            let ce = cat_totals.entry(cat.label()).or_insert((cat, 0, 0));
            ce.1 += 1;
            if is_cls {
                ce.2 += 1;
            }
            if let Some(tk) = self.element_type_key(*el) {
                let te = type_counts.entry(tk).or_insert((cat, 0, true));
                te.1 += 1;
                if !is_cls {
                    te.2 = false;
                }
            }
        }

        let total_types = type_counts.len();
        let classified_types = type_counts.values().filter(|(_, _, ok)| *ok).count();
        let unclassified: Vec<UnclassifiedType> = type_counts
            .into_iter()
            .filter(|(_, (_, _, ok))| !*ok)
            .map(
                |(type_key, (category, element_count, _))| UnclassifiedType {
                    type_key,
                    category,
                    element_count,
                    system,
                },
            )
            .collect();

        let catalog_codes: BTreeSet<String> = self
            .classification
            .catalog_entries(system)
            .into_iter()
            .map(|c| c.code.to_uppercase())
            .collect();
        let invalid_codes: Vec<String> = if catalog_codes.is_empty() {
            Vec::new()
        } else {
            self.classification
                .assignments
                .iter()
                .filter(|a| a.system == system && !catalog_codes.contains(&a.code.to_uppercase()))
                .map(|a| format!("{} ({})", a.code, a.target.label()))
                .collect()
        };

        let pending_proposals = self
            .classification
            .proposals
            .iter()
            .filter(|p| p.status == ProposalStatus::Pending && p.system == system)
            .count();

        let element_coverage_pct = if total_elements > 0 {
            (classified_elements as f64 / total_elements as f64) * 100.0
        } else {
            100.0
        };
        let type_coverage_pct = if total_types > 0 {
            (classified_types as f64 / total_types as f64) * 100.0
        } else {
            100.0
        };

        let by_category: Vec<CategoryCoverage> = cat_totals
            .into_values()
            .map(|(category, total, classified)| CategoryCoverage {
                category,
                total,
                classified,
                pct: if total > 0 {
                    (classified as f64 / total as f64) * 100.0
                } else {
                    100.0
                },
            })
            .collect();

        let light =
            if !invalid_codes.is_empty() || (total_elements > 0 && element_coverage_pct < 50.0) {
                Light::Red
            } else if (total_elements > 0 && classified_elements < total_elements)
                || pending_proposals > 0
            {
                Light::Yellow
            } else {
                Light::Green
            };

        let summary = if total_elements == 0 {
            format!(
                "Modelo sem elementos para classificar em {}.",
                system.label()
            )
        } else if !invalid_codes.is_empty() {
            format!(
                "{} classificação(ões) em {} não constam no catálogo ativo ({:.0} % dos elementos classificados).",
                invalid_codes.len(),
                system.label(),
                element_coverage_pct
            )
        } else if classified_elements == total_elements && pending_proposals == 0 {
            format!(
                "100 % classificado em {}: {classified_elements}/{total_elements} elementos ({classified_types}/{total_types} tipos).",
                system.label()
            )
        } else {
            format!(
                "Cobertura em {}: {classified_elements}/{total_elements} elementos ({:.0} %), {classified_types}/{total_types} tipos{}; {} proposta(s) aguardando revisão.",
                system.label(),
                element_coverage_pct,
                if !unclassified.is_empty() {
                    format!(" — {} tipo(s) sem código", unclassified.len())
                } else {
                    String::new()
                },
                pending_proposals
            )
        };

        ClassificationCheckReport {
            system,
            total_elements,
            classified_elements,
            unclassified_elements: total_elements.saturating_sub(classified_elements),
            element_coverage_pct,
            total_types,
            classified_types,
            unclassified_types_count: unclassified.len(),
            type_coverage_pct,
            pending_proposals,
            invalid_code_count: invalid_codes.len(),
            invalid_codes,
            by_category,
            unclassified,
            light,
            summary,
        }
    }

    /// Bridges classified elements/types to their geometric quantities and optional
    /// SINAPI/TCPO unit prices (for direct budget integration).
    pub fn classification_takeoff_bridge(
        &self,
        system: ClassificationSystem,
    ) -> Vec<ClassificationTakeoffRow> {
        let base_z = self.active_floor_z_m();
        let mut grouped: BTreeMap<(String, String), ClassificationTakeoffRow> = BTreeMap::new();

        for el in self.classifiable_elements() {
            let Some(assign) = self.element_classification(el, system) else {
                continue;
            };
            let Some(type_key) = self.element_type_key(el) else {
                continue;
            };
            let cat = self.element_style_category(el);
            let (qty, unit) = match el {
                Element::Wall(id) => {
                    let area = self.walls.iter().find(|w| w.id == id).map_or(0.0, |w| {
                        let len = w.length();
                        let h = w.height_m.unwrap_or(self.wall_height);
                        (len * h).max(0.0)
                    });
                    (area, "m²")
                }
                Element::Room(id) => {
                    let area = self
                        .rooms
                        .iter()
                        .find(|r| r.id == id)
                        .and_then(|r| self.room_area(r))
                        .unwrap_or(0.0);
                    (area, "m²")
                }
                Element::Terrain(_) => {
                    let area = self
                        .terrain
                        .as_ref()
                        .map_or(0.0, |t| crate::domain::geometry::polygon_area(&t.outline()));
                    (area, "m²")
                }
                Element::Run(id) => {
                    let len = self.runs.iter().find(|r| r.id == id).map_or(0.0, |r| {
                        let ty = self.resolve_run_type(r);
                        crate::domain::runs::RunGeom::of(base_z, r, &ty).length()
                    });
                    (len, "m")
                }
                Element::Opening(_) | Element::Fixture(_) | Element::Drawing(_) => (1.0, "un"),
            };

            let price = self
                .classification
                .find_code(system, &assign.code)
                .and_then(|c| c.unit_price_brl);

            let key = (assign.code.clone(), type_key.clone());
            let row = grouped
                .entry(key)
                .or_insert_with(|| ClassificationTakeoffRow {
                    system,
                    code: assign.code.clone(),
                    title: assign.title.clone(),
                    table: assign.table.clone(),
                    type_key,
                    category: cat,
                    element_count: 0,
                    quantity: 0.0,
                    unit,
                    unit_price_brl: price,
                    subtotal_brl: None,
                });
            row.element_count += 1;
            row.quantity += qty;
            if let Some(p) = row.unit_price_brl {
                row.subtotal_brl = Some(row.quantity * p);
            }
        }
        grouped.into_values().collect()
    }

    /// Exports all element classifications and linked quantities as semicolon-separated CSV.
    pub fn classification_csv(&self, system: ClassificationSystem) -> String {
        let mut out = String::from(
            "sistema;codigo;titulo;tabela;tipo;categoria;elementos;quantidade;unidade;preco_unitario_brl;subtotal_brl\n",
        );
        for row in self.classification_takeoff_bridge(system) {
            let _ = writeln!(
                out,
                "{};{};{};{};{};{};{};{:.2};{};{};{}",
                row.system.label(),
                row.code.replace(';', ","),
                row.title.replace(';', ","),
                row.table.as_deref().unwrap_or(""),
                row.type_key.replace(';', ","),
                row.category.label(),
                row.element_count,
                row.quantity,
                row.unit,
                row.unit_price_brl
                    .map(|p| format!("{p:.2}"))
                    .unwrap_or_default(),
                row.subtotal_brl
                    .map(|s| format!("{s:.2}"))
                    .unwrap_or_default(),
            );
        }
        out
    }

    /// Exports a COBie 2.4 summary CSV (Facility, Floor, Space, Type, Component).
    pub fn cobie_export_csv(&self) -> String {
        let mut out = String::from(
            "Sheet;Name;Category;Description;ExtSystem;ExtObject;ExtIdentifier;SpaceOrFloor;TagNumber\n",
        );
        let proj_guid = self.guids.project.to_ifc_global_id();
        let _ = writeln!(
            out,
            "Facility;{};COBie.Facility;{};Trazo;IfcBuilding;{};;{}",
            self.name.replace(';', ","),
            self.info.address.replace(';', ","),
            proj_guid,
            self.info.revision.replace(';', ",")
        );
        let floor_name = self
            .floors
            .levels
            .iter()
            .find(|l| Some(l.id) == self.floors.active_floor_id)
            .map_or("Térreo", |f| f.name.as_str());
        let _ = writeln!(
            out,
            "Floor;{floor_name};Floor;Pavimento ativo;Trazo;IfcBuildingStorey;{proj_guid};;0"
        );
        for r in &self.rooms {
            let gid = self
                .guids
                .element_guid(r.id)
                .map(Guid::to_ifc_global_id)
                .unwrap_or_default();
            let cls = self
                .element_classification(Element::Room(r.id), ClassificationSystem::Cobie24)
                .or_else(|| {
                    self.element_classification(
                        Element::Room(r.id),
                        self.classification.active_system,
                    )
                })
                .map(|a| format!("{} : {}", a.code, a.title))
                .unwrap_or_else(|| "COBie.Space".to_owned());
            let area = self.room_area(r).unwrap_or(0.0);
            let _ = writeln!(
                out,
                "Space;{};{};Area {:.2} m2;Trazo;IfcSpace;{};{floor_name};R-{}",
                r.display_name().replace(';', ","),
                cls.replace(';', ","),
                area,
                gid,
                r.id
            );
        }
        for f in &self.fixtures {
            let gid = self
                .guids
                .element_guid(f.id)
                .map(Guid::to_ifc_global_id)
                .unwrap_or_default();
            let room_name = self
                .room_for_fixture(f)
                .map_or(floor_name, |rm| rm.display_name());
            let cls = self
                .element_classification(Element::Fixture(f.id), ClassificationSystem::Cobie24)
                .or_else(|| {
                    self.element_classification(
                        Element::Fixture(f.id),
                        self.classification.active_system,
                    )
                })
                .map(|a| format!("{} : {}", a.code, a.title))
                .unwrap_or_else(|| "COBie.Component".to_owned());
            let _ = writeln!(
                out,
                "Component;{} #{};{};{};Trazo;IfcElement;{};{};F-{}",
                f.kind.label().replace(';', ","),
                f.id,
                cls.replace(';', ","),
                f.kind.key(),
                gid,
                room_name.replace(';', ","),
                f.id
            );
        }
        out
    }

    /// Resolves constructive performance tags (fire rating, thermal U, acoustic dB)
    /// for `element` (per-element GUID override first, then type-level tag).
    pub fn element_performance(&self, element: Element) -> Option<&PerformanceSpec> {
        let elem_guid = self
            .guids
            .element_guid(element.id())
            .map(Guid::to_uuid_string);
        if let Some(found) = self.classification.performance_tags.iter().find(|p| {
            matches!(
                &p.target,
                ClassificationTarget::Element {
                    element: e,
                    element_guid: g,
                } if *e == element || elem_guid.as_deref() == Some(g.as_str())
            )
        }) {
            return Some(&found.spec);
        }
        let type_key = self.element_type_key(element)?;
        self.classification
            .performance_tags
            .iter()
            .find(|p| {
                matches!(
                    &p.target,
                    ClassificationTarget::Type { type_key: tk } if *tk == type_key
                )
            })
            .map(|p| &p.spec)
    }

    /// Returns the active IDS ruleset for this project (custom rules if configured,
    /// otherwise the built-in ABNT NBR 15965 / NBR 15575 delivery preset).
    pub fn effective_ids_rules(&self) -> Vec<IdsRule> {
        if self.classification.ids_rules.is_empty() {
            IdsRule::preset_nbr_delivery()
        } else {
            self.classification.ids_rules.clone()
        }
    }

    /// Human-readable label for a classifiable model element.
    pub fn element_display_label(&self, element: Element) -> String {
        match element {
            Element::Wall(id) => format!("Parede #{id}"),
            Element::Room(id) => self
                .rooms
                .iter()
                .find(|r| r.id == id)
                .map(|r| format!("Ambiente #{} ({})", r.id, r.display_name()))
                .unwrap_or_else(|| format!("Ambiente #{id}")),
            Element::Opening(id) => self
                .openings
                .iter()
                .find(|o| o.id == id)
                .map(|o| {
                    let k = match o.kind {
                        OpeningKind::Door | OpeningKind::SaloonDoor => "Porta",
                        OpeningKind::Window => "Janela",
                        OpeningKind::Gap => "Vão",
                        OpeningKind::Gate => "Portão",
                    };
                    format!("{k} #{id}")
                })
                .unwrap_or_else(|| format!("Abertura #{id}")),
            Element::Fixture(id) => self
                .fixtures
                .iter()
                .find(|f| f.id == id)
                .map(|f| format!("{} #{id}", f.kind.label()))
                .unwrap_or_else(|| format!("Item #{id}")),
            Element::Run(id) => self
                .runs
                .iter()
                .find(|r| r.id == id)
                .map(|r| format!("{} #{id}", r.kind.label()))
                .unwrap_or_else(|| format!("Traçado #{id}")),
            Element::Terrain(_) => "Terreno".to_owned(),
            other => format!("Elemento #{}", other.id()),
        }
    }

    /// Runs customizable IDS (Information Delivery Specification) pre-issue audit checks
    /// against every applicable element in the model.
    pub fn run_ids_audit(&self, rules: &[IdsRule]) -> IdsAuditReport {
        let elements = self.classifiable_elements();
        let active_rules: Vec<&IdsRule> = rules.iter().filter(|r| r.enabled).collect();
        let mut findings: Vec<IdsFinding> = Vec::new();
        let mut checked_elements: BTreeSet<u64> = BTreeSet::new();
        let mut passed_checks = 0usize;
        let mut failed_checks = 0usize;

        for rule in &active_rules {
            for &el in &elements {
                let cat = self.element_style_category(el);
                if !rule.applicability.matches(cat) {
                    continue;
                }
                checked_elements.insert(el.id());
                let label = self.element_display_label(el);
                let perf = self.element_performance(el);

                for req in &rule.requirements {
                    let (passed, message) = match req {
                        IdsRequirement::HasClassification { system } => {
                            if let Some(a) = self.element_classification(el, *system) {
                                (true, format!("{} — {}", a.code, a.title))
                            } else {
                                (false, format!("Sem classificação em {}.", system.label()))
                            }
                        }
                        IdsRequirement::HasFireRating => {
                            let fr = perf.map(|p| p.fire_rating.trim()).filter(|s| !s.is_empty());
                            if let Some(rating) = fr {
                                (true, format!("Resistência ao fogo: {rating}"))
                            } else {
                                (
                                    false,
                                    "Tag de resistência ao fogo (TRRF / EI) ausente.".to_owned(),
                                )
                            }
                        }
                        IdsRequirement::MaxThermalU { max_u_w_m2k } => {
                            match perf.and_then(|p| p.thermal_u_w_m2k) {
                                Some(u) if u <= *max_u_w_m2k + 1e-9 => {
                                    (true, format!("U = {u:.2} W/m²K (≤ {max_u_w_m2k:.2})"))
                                }
                                Some(u) => (
                                    false,
                                    format!(
                                        "U = {u:.2} W/m²K excede o máximo {max_u_w_m2k:.2} W/m²K."
                                    ),
                                ),
                                None => (
                                    false,
                                    format!(
                                        "Transmitância térmica U não informada (máx. {max_u_w_m2k:.2} W/m²K)."
                                    ),
                                ),
                            }
                        }
                        IdsRequirement::MinAcousticDb { min_db } => {
                            match perf.and_then(|p| p.acoustic_db) {
                                Some(db) if db + 1e-9 >= *min_db => {
                                    (true, format!("Acústica = {db:.0} dB (≥ {min_db:.0} dB)"))
                                }
                                Some(db) => (
                                    false,
                                    format!(
                                        "Acústica = {db:.0} dB abaixo do mínimo {min_db:.0} dB."
                                    ),
                                ),
                                None => (
                                    false,
                                    format!(
                                        "Isolamento acústico não informado (mín. {min_db:.0} dB)."
                                    ),
                                ),
                            }
                        }
                        IdsRequirement::HasCustomParameter { parameter_name } => {
                            let found = self
                                .custom_parameters_of(el)
                                .into_iter()
                                .find(|(def, _)| def.name.eq_ignore_ascii_case(parameter_name))
                                .and_then(|(_, val)| val)
                                .map(|v| v.as_text())
                                .filter(|s| !s.trim().is_empty());
                            if let Some(val) = found {
                                (true, format!("{parameter_name} = {val}"))
                            } else {
                                (
                                    false,
                                    format!("Parâmetro \"{parameter_name}\" não preenchido."),
                                )
                            }
                        }
                        IdsRequirement::HasNonEmptyName => {
                            let has_name = match el {
                                Element::Room(id) => self
                                    .rooms
                                    .iter()
                                    .find(|r| r.id == id)
                                    .is_some_and(|r| !r.name.trim().is_empty()),
                                _ => !label.trim().is_empty(),
                            };
                            if has_name {
                                (true, format!("Identificado: {label}"))
                            } else {
                                (false, "Nome do elemento não preenchido.".to_owned())
                            }
                        }
                    };
                    if passed {
                        passed_checks += 1;
                    } else {
                        failed_checks += 1;
                    }
                    findings.push(IdsFinding {
                        rule_id: rule.id.clone(),
                        rule_name: rule.name.clone(),
                        element: el,
                        element_label: label.clone(),
                        passed,
                        message,
                    });
                }
            }
        }

        let total = passed_checks + failed_checks;
        let light = if total == 0 || failed_checks == 0 {
            Light::Green
        } else if passed_checks > failed_checks {
            Light::Yellow
        } else {
            Light::Red
        };
        let summary = if total == 0 {
            "Nenhuma regra IDS ativa aplicada aos elementos do modelo.".to_owned()
        } else if failed_checks == 0 {
            format!(
                "Auditoria IDS aprovada: {passed_checks}/{total} verificações conformes em {} regra(s).",
                active_rules.len()
            )
        } else {
            format!(
                "Auditoria IDS: {passed_checks}/{total} conformes, {failed_checks} pendência(s) antes da emissão."
            )
        };

        IdsAuditReport {
            rules_checked: active_rules.len(),
            elements_checked: checked_elements.len(),
            passed_checks,
            failed_checks,
            light,
            summary,
            findings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::samples::SampleProject;
    use crate::domain::schedules::custom::{Cell, ScheduleResult};

    #[test]
    fn nbr_15965_contains_all_13_official_tables() {
        assert_eq!(NBR_15965_TABLES.len(), 13);
        let codes: Vec<&str> = NBR_15965_TABLES.iter().map(|t| t.code).collect();
        for expected in [
            "0M", "0P", "1F", "1S", "2D", "2F", "2N", "2P", "3E", "3R", "4A", "4U", "5I",
        ] {
            assert!(
                codes.contains(&expected),
                "missing NBR 15965 table {expected}"
            );
        }
        let entries = builtin_catalog(ClassificationSystem::Nbr15965);
        for table in codes {
            assert!(
                entries.iter().any(|e| e.table.as_deref() == Some(table)),
                "built-in NBR 15965 catalog should expose anchor entry for table {table}"
            );
        }
    }

    #[test]
    fn proposals_require_human_review_and_achieve_100_percent_completeness() {
        let mut p = SampleProject::CasaTerrea.build();
        let before = p.classification_check(ClassificationSystem::Nbr15965);
        assert_eq!(before.classified_elements, 0);
        assert_eq!(before.light, Light::Red);

        let proposed = p.suggest_classifications(ClassificationSystem::Nbr15965);
        assert!(!proposed.is_empty());
        // Proposals MUST NOT mutate active assignments until reviewed by a human!
        let pending = p.classification_check(ClassificationSystem::Nbr15965);
        assert_eq!(pending.classified_elements, 0);
        assert_eq!(pending.pending_proposals, proposed.len());

        // Approve all proposals explicitly as human reviewer.
        let ids: Vec<u64> = proposed.iter().map(|pr| pr.id).collect();
        for id in ids {
            let assigned = p
                .classification
                .review_proposal(id, true, Some("Eng. Responsável".to_owned()))
                .unwrap();
            assert!(assigned.is_some());
        }

        let after = p.classification_check(ClassificationSystem::Nbr15965);
        assert_eq!(after.unclassified_elements, 0);
        assert_eq!(after.element_coverage_pct, 100.0);
        assert_eq!(after.light, Light::Green);

        // IFC classification reference is generated deterministically for every element.
        let wall = Element::Wall(p.walls[0].id);
        let refs = p.ifc_classification_references(wall);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].item_reference, "3R.30.10");
        assert_eq!(refs[0].source, "ABNT");
    }

    #[test]
    fn sinapi_csv_and_xlsx_import_bridges_to_quantities_and_budget() {
        let mut p = SampleProject::CasaTerrea.build();
        // Verify SINAPI has zero bundled entries by default (no proprietary third-party data).
        assert!(builtin_catalog(ClassificationSystem::Sinapi).is_empty());

        let sinapi_csv = "codigo;descricao;unidade;preco_unitario\n\
            87495;Alvenaria de vedação de blocos cerâmicos 14 cm;m²;92,50\n\
            91314;Porta de madeira 80x210 cm completa;un;640,00\n";
        let (catalog, summary) =
            parse_classification_csv(sinapi_csv, ClassificationSystem::Sinapi, "SINAPI SP 2026")
                .unwrap();
        assert_eq!(summary.imported_rows, 2);
        assert_eq!(summary.priced_rows, 2);
        p.classification.upsert_catalog(catalog);

        let wall_key = p.element_type_key(Element::Wall(p.walls[0].id)).unwrap();
        p.classification
            .assign(
                ClassificationTarget::Type { type_key: wall_key },
                ClassificationSystem::Sinapi,
                "87495",
                None,
                AssignmentOrigin::Manual,
                None,
            )
            .unwrap();

        let bridge = p.classification_takeoff_bridge(ClassificationSystem::Sinapi);
        assert_eq!(bridge.len(), 1);
        assert_eq!(bridge[0].code, "87495");
        assert!(bridge[0].quantity > 10.0);
        assert!((bridge[0].unit_price_brl.unwrap() - 92.50).abs() < 1e-6);
        assert!(bridge[0].subtotal_brl.unwrap() > 925.0);

        // Also test native pure-Rust .xlsx import using Trazo's own XLSX writer!
        let schedule = ScheduleResult {
            title: "SINAPI".to_owned(),
            headers: vec![
                "codigo".to_owned(),
                "descricao".to_owned(),
                "unidade".to_owned(),
                "preco".to_owned(),
            ],
            numeric: vec![false, false, false, true],
            rows: vec![vec![
                Cell::Text("10010".to_owned()),
                Cell::Text("Piso porcelanato retificado".to_owned()),
                Cell::Text("m2".to_owned()),
                Cell::Number(135.40),
            ]],
            elements: Vec::new(),
            groups: Vec::new(),
            totals: None,
        };
        let xlsx_bytes = crate::io::office::schedule_xlsx(&schedule).unwrap();
        let (xlsx_cat, xlsx_sum) =
            parse_classification_xlsx(&xlsx_bytes, ClassificationSystem::Sinapi, "SINAPI XLSX")
                .unwrap();
        assert_eq!(xlsx_sum.imported_rows, 1);
        assert_eq!(xlsx_cat.entries[0].code, "10010");
        assert!((xlsx_cat.entries[0].unit_price_brl.unwrap() - 135.40).abs() < 1e-6);
    }

    #[test]
    fn cobie_export_contains_facility_floor_spaces_and_components() {
        let mut p = SampleProject::CasaTerrea.build();
        p.ensure_all_guids();
        let cobie = p.cobie_export_csv();
        assert!(cobie.contains("Facility;"));
        assert!(cobie.contains("Floor;"));
        assert!(cobie.contains("Space;"));
        assert!(cobie.contains("Component;"));
    }

    #[test]
    fn performance_tags_and_ids_audit_verify_pre_issue_compliance() {
        let mut p = SampleProject::CasaTerrea.build();
        let rules = p.effective_ids_rules();
        assert_eq!(rules.len(), 3);

        // Before tagging & classification, IDS reports failures on walls & elements.
        let before = p.run_ids_audit(&rules);
        assert!(before.failed_checks > 0);
        assert_ne!(before.light, Light::Green);

        // Approve NBR 15965 classifications for all element types.
        let proposals = p.suggest_classifications(ClassificationSystem::Nbr15965);
        for pr in proposals {
            p.classification
                .review_proposal(pr.id, true, Some("Revisor".to_owned()))
                .unwrap();
        }
        // Assign fire/thermal/acoustic performance specs to every wall type.
        let wall_keys: BTreeSet<String> = p
            .walls
            .iter()
            .filter_map(|w| p.element_type_key(Element::Wall(w.id)))
            .collect();
        for tk in wall_keys {
            p.classification.set_performance(
                ClassificationTarget::Type { type_key: tk },
                PerformanceSpec {
                    fire_rating: "TRRF 60 min".to_owned(),
                    thermal_u_w_m2k: Some(2.1),
                    acoustic_db: Some(45.0),
                    notes: "NBR 15575 Intermediário".to_owned(),
                },
            );
        }

        let after = p.run_ids_audit(&rules);
        assert_eq!(
            after.failed_checks,
            0,
            "remaining failures: {:?}",
            after
                .findings
                .iter()
                .filter(|f| !f.passed)
                .collect::<Vec<_>>()
        );
        assert_eq!(after.light, Light::Green);
        assert!(after.to_csv().contains("APROVADO"));
    }
}
