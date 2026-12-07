//! Thermal performance — ABNT NBR 15575 (simplified method) & ABNT NBR 15220 (#131).
//!
//! Computes layer-by-layer thermal resistance `R_T`, thermal transmittance `U`
//! [W/(m²·K)], thermal capacity `C_T` [kJ/(m²·K)], thermal delay `φ` [h] and
//! solar heat gain factor `FS_o` [%] for external walls (`WallAssembly` or
//! default `Masonry`) and roofs (`Roof` / `SkeletonRoof` with tile, optional
//! insulation, attic air cavity, reflective foil and ceiling/slab), and checks
//! them against the ABNT NBR 15575-4 / NBR 15575-5 simplified criteria for the
//! project's NBR 15220-3 bioclimatic zone (ZB 1–8).

use crate::domain::decimal::DecimalCommas;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::domain::{
    model::Project,
    roof::TileKind,
    verdict::Light,
    wall_layers::{WallAssembly, WallLayer, WallLayerRole},
};

/// Default fallback bioclimatic zone (ZB 3 — São Paulo / Belo Horizonte) when unset.
pub const DEFAULT_FALLBACK_BIOCLIMATIC_ZONE: u8 = 3;
/// Interior surface thermal resistance — horizontal flow (walls), m²·K/W (NBR 15220-2 Table A.1).
pub const R_SI_WALL: f64 = 0.13;
/// Exterior surface thermal resistance (walls and roofs), m²·K/W (NBR 15220-2 Table A.1).
pub const R_SE: f64 = 0.04;
/// Interior surface thermal resistance — descending flow (roofs, summer), m²·K/W (NBR 15220-2 Table A.1).
pub const R_SI_ROOF_DESC: f64 = 0.17;
/// Interior surface thermal resistance — ascending flow (roofs, winter), m²·K/W (NBR 15220-2 Table A.1).
pub const R_SI_ROOF_ASC: f64 = 0.10;

fn default_wall_absorptance() -> f64 {
    0.40
}

/// Ceiling or slab layer beneath the roof framing for thermal evaluation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoofCeilingKind {
    /// Follow the model: no ceiling if `roof.exposed`, concrete slab if slabs exist, else gypsum.
    #[default]
    Auto,
    /// Exposed roof tiles/sheets without ceiling (*telha aparente*).
    None,
    /// 10 cm reinforced concrete slab + unventilated attic air cavity.
    ConcreteSlab10,
    /// 12 cm reinforced concrete slab + unventilated attic air cavity.
    ConcreteSlab12,
    /// 1.25 cm gypsum board ceiling + attic air cavity.
    Gypsum,
    /// 1.0 cm PVC ceiling + attic air cavity.
    Pvc,
    /// 1.5 cm timber ceiling + attic air cavity.
    Wood,
}

impl RoofCeilingKind {
    pub const ALL: [Self; 7] = [
        Self::Auto,
        Self::None,
        Self::ConcreteSlab10,
        Self::ConcreteSlab12,
        Self::Gypsum,
        Self::Pvc,
        Self::Wood,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automático (do modelo)",
            Self::None => "Sem forro (telha aparente)",
            Self::ConcreteSlab10 => "Laje de concreto 10 cm",
            Self::ConcreteSlab12 => "Laje de concreto 12 cm",
            Self::Gypsum => "Forro de gesso (1,25 cm)",
            Self::Pvc => "Forro de PVC (1 cm)",
            Self::Wood => "Forro de madeira (1,5 cm)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::None => "nenhum",
            Self::ConcreteSlab10 => "laje_10",
            Self::ConcreteSlab12 => "laje_12",
            Self::Gypsum => "gesso",
            Self::Pvc => "pvc",
            Self::Wood => "madeira",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "auto" | "automatico" | "automático" => Some(Self::Auto),
            "nenhum" | "none" | "sem_forro" | "aparente" => Some(Self::None),
            "laje_10" | "laje10" | "laje" | "concreto_10" => Some(Self::ConcreteSlab10),
            "laje_12" | "laje12" | "concreto_12" => Some(Self::ConcreteSlab12),
            "gesso" | "gypsum" | "drywall" => Some(Self::Gypsum),
            "pvc" => Some(Self::Pvc),
            "madeira" | "wood" => Some(Self::Wood),
            _ => None,
        }
    }
}

/// Optional thermal insulation blanket installed in the roof / attic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoofInsulationKind {
    #[default]
    None,
    RockWool,
    GlassWool,
    Eps,
    PuPir,
}

impl RoofInsulationKind {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::RockWool,
        Self::GlassWool,
        Self::Eps,
        Self::PuPir,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Sem isolante adicional",
            Self::RockWool => "Lã de rocha (λ = 0,045)",
            Self::GlassWool => "Lã de vidro (λ = 0,045)",
            Self::Eps => "EPS / Isopor (λ = 0,040)",
            Self::PuPir => "Poliuretano / PIR (λ = 0,030)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::None => "nenhum",
            Self::RockWool => "la_rocha",
            Self::GlassWool => "la_vidro",
            Self::Eps => "eps",
            Self::PuPir => "pu_pir",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "nenhum" | "none" => Some(Self::None),
            "la_rocha" | "la_de_rocha" | "rock_wool" => Some(Self::RockWool),
            "la_vidro" | "la_de_vidro" | "glass_wool" => Some(Self::GlassWool),
            "eps" | "isopor" => Some(Self::Eps),
            "pu_pir" | "pu" | "pir" | "poliuretano" => Some(Self::PuPir),
            _ => None,
        }
    }

    /// `(lambda [W/(m·K)], density [kg/m³], specific_heat [kJ/(kg·K)])` (NBR 15220-2 Table B.3).
    pub fn properties(self) -> Option<(f64, f64, f64)> {
        match self {
            Self::None => None,
            Self::RockWool => Some((0.045, 60.0, 0.84)),
            Self::GlassWool => Some((0.045, 25.0, 0.84)),
            Self::Eps => Some((0.040, 20.0, 1.42)),
            Self::PuPir => Some((0.030, 35.0, 1.67)),
        }
    }
}

/// Persisted NBR 15575 thermal evaluation settings (#131).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThermalSettings {
    /// Exterior wall solar absorptance `α` (`0.10..=0.98`; default `0.40` = light paint).
    #[serde(default = "default_wall_absorptance")]
    pub wall_absorptance: f64,
    /// Optional override for roof exterior solar absorptance `α`. When `None`, derived from `TileKind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_absorptance_override: Option<f64>,
    /// Ceiling / slab assembly below the roof.
    #[serde(default)]
    pub roof_ceiling: RoofCeilingKind,
    /// Low-emissivity reflective aluminium foil under tiles (*subcobertura aluminizada*).
    #[serde(default)]
    pub roof_reflective_foil: bool,
    /// Ventilated attic air space (enables NBR 15575-5 `FV = 1.17` factor in ZB 8).
    #[serde(default)]
    pub roof_ventilated_attic: bool,
    /// Optional thermal insulation blanket over the ceiling / under the roof.
    #[serde(default)]
    pub roof_insulation: RoofInsulationKind,
    /// Roof insulation thickness in centimetres (`0..=20`).
    #[serde(default)]
    pub roof_insulation_cm: f64,
}

impl Default for ThermalSettings {
    fn default() -> Self {
        Self {
            wall_absorptance: default_wall_absorptance(),
            roof_absorptance_override: None,
            roof_ceiling: RoofCeilingKind::Auto,
            roof_reflective_foil: false,
            roof_ventilated_attic: false,
            roof_insulation: RoofInsulationKind::None,
            roof_insulation_cm: 0.0,
        }
    }
}

impl ThermalSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn sanitized(self) -> Self {
        let wall_absorptance = if self.wall_absorptance.is_finite() {
            self.wall_absorptance.clamp(0.10, 0.98)
        } else {
            default_wall_absorptance()
        };
        let roof_absorptance_override = self
            .roof_absorptance_override
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.10, 0.98));
        let roof_insulation_cm = if self.roof_insulation_cm.is_finite() {
            self.roof_insulation_cm.clamp(0.0, 20.0)
        } else {
            0.0
        };
        Self {
            wall_absorptance,
            roof_absorptance_override,
            roof_insulation_cm,
            ..self
        }
    }
}

/// ABNT NBR 15575 performance level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalPerformanceLevel {
    Fail,
    Minimum,
    Intermediate,
    Superior,
}

impl ThermalPerformanceLevel {
    pub fn code(self) -> &'static str {
        match self {
            Self::Fail => "Reprovado",
            Self::Minimum => "M",
            Self::Intermediate => "I",
            Self::Superior => "S",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Fail => "Não atende",
            Self::Minimum => "Mínimo (M)",
            Self::Intermediate => "Intermediário (I)",
            Self::Superior => "Superior (S)",
        }
    }
}

/// Thermophysical properties of one material layer (ABNT NBR 15220-2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThermalLayerBreakdown {
    pub name: String,
    pub thickness_m: f64,
    /// Thermal conductivity `λ` in W/(m·K), `None` for air cavities or hollow-block effective `R`.
    pub conductivity_w_mk: Option<f64>,
    /// Bulk/apparent density `ρ` in kg/m³.
    pub density_kg_m3: f64,
    /// Specific heat `c` in kJ/(kg·K).
    pub specific_heat_kj_kgk: f64,
    /// Layer thermal resistance `R` in m²·K/W.
    pub resistance_m2k_w: f64,
    /// Layer thermal capacity `C_T = e · ρ · c` in kJ/(m²·K).
    pub capacity_kj_m2k: f64,
    /// Layer surface mass `m'' = e · ρ` in kg/m² (reused by acoustic estimates #133).
    pub surface_mass_kg_m2: f64,
    pub note: String,
}

/// Thermal evaluation of one exterior wall assembly type in the project.
#[derive(Clone, Debug, PartialEq)]
pub struct WallThermalResult {
    pub assembly_name: String,
    pub wall_ids: Vec<u64>,
    pub total_thickness_m: f64,
    pub absorptance: f64,
    pub layers: Vec<ThermalLayerBreakdown>,
    /// Total thermal resistance `R_T = R_si + ΣR + R_se` [m²·K/W].
    pub r_total_m2k_w: f64,
    /// Thermal transmittance `U = 1 / R_T` [W/(m²·K)].
    pub u_value_w_m2k: f64,
    /// NBR 15575-4 maximum allowed `U` for the active zone & absorptance [W/(m²·K)].
    pub u_limit_w_m2k: f64,
    pub u_passes: bool,
    /// Thermal capacity `C_T` [kJ/(m²·K)].
    pub thermal_capacity_kj_m2k: f64,
    /// NBR 15575-4 minimum `C_T` (`Some(130.0)` in ZB 1–7, `None` in ZB 8).
    pub ct_limit_kj_m2k: Option<f64>,
    pub ct_passes: bool,
    /// Thermal delay `φ` [hours] (NBR 15220-2 Eq. B.2).
    pub thermal_delay_h: f64,
    /// Solar heat gain factor `FS_o = 100 · U · α · R_se` [%].
    pub solar_factor_pct: f64,
    pub passes: bool,
    pub level: ThermalPerformanceLevel,
    pub light: Light,
    pub recommendation: String,
}

/// Thermal evaluation of one roof assembly in the project.
#[derive(Clone, Debug, PartialEq)]
pub struct RoofThermalResult {
    pub label: String,
    pub roof_id: Option<u64>,
    pub assumed_roof: bool,
    pub tile_label: String,
    pub ceiling_label: String,
    pub absorptance: f64,
    pub ventilated_attic: bool,
    pub reflective_foil: bool,
    pub layers: Vec<ThermalLayerBreakdown>,
    /// Total descending (summer) thermal resistance `R_T` [m²·K/W].
    pub r_total_m2k_w: f64,
    /// Descending (summer) thermal transmittance `U` [W/(m²·K)] checked by NBR 15575-5.
    pub u_value_w_m2k: f64,
    /// Ascending (winter) thermal transmittance `U_asc` [W/(m²·K)] for reference.
    pub u_ascending_w_m2k: f64,
    pub u_limit_min: f64,
    pub u_limit_inter: f64,
    pub u_limit_sup: f64,
    pub thermal_capacity_kj_m2k: f64,
    pub thermal_delay_h: f64,
    pub solar_factor_pct: f64,
    pub passes: bool,
    pub level: ThermalPerformanceLevel,
    pub light: Light,
    pub recommendation: String,
}

/// Complete NBR 15575 simplified thermal performance report (#131).
#[derive(Clone, Debug, PartialEq)]
pub struct ThermalReport {
    pub bioclimatic_zone: u8,
    pub zone_is_fallback: bool,
    pub location_label: String,
    pub zone_summary: String,
    pub zone_strategies: Vec<String>,
    pub walls: Vec<WallThermalResult>,
    pub roofs: Vec<RoofThermalResult>,
    pub walls_pass: bool,
    pub roofs_pass: bool,
    pub overall_pass: bool,
    pub overall_light: Light,
}

/// Typical exterior solar absorptance `α` by roof tile type (NBR 15220-2 Table B.2).
pub fn default_tile_absorptance(tile: TileKind) -> f64 {
    match tile {
        TileKind::Ceramic | TileKind::Roman | TileKind::American => 0.65,
        TileKind::Concrete => 0.65,
        TileKind::FiberCement => 0.65,
        TileKind::Metal => 0.40,
    }
}

/// NBR 15220-3 bioclimatic zone title and passive architectural guidelines.
pub fn bioclimatic_zone_guidance(zb: u8) -> (&'static str, Vec<&'static str>) {
    match zb.clamp(1, 8) {
        1 => (
            "ZB 1 — Clima frio (ex.: Curitiba, Caxias do Sul)",
            vec![
                "Aquecimento solar passivo: priorize aberturas voltadas ao Norte para captar sol de inverno.",
                "Paredes pesadas (C_T ≥ 130 kJ/m²·K) e baixa transmitância (U ≤ 2,5 W/m²·K) retêm calor interno.",
                "Vedação de frestas e cobertura isolada (U ≤ 2,3 M / 1,5 I / 1,0 S).",
            ],
        ),
        2 => (
            "ZB 2 — Frio moderado (ex.: Ponta Grossa, Lages, Pelotas)",
            vec![
                "Ventilação cruzada no verão combinada com aquecimento solar passivo no inverno.",
                "Paredes com U ≤ 2,5 W/m²·K e C_T ≥ 130 kJ/m²·K; cobertura com U ≤ 2,3 W/m²·K.",
            ],
        ),
        3 => (
            "ZB 3 — Temperado / ameno (ex.: São Paulo, Belo Horizonte, Porto Alegre, Florianópolis)",
            vec![
                "Ventilação cruzada seletiva no verão e insolação de inverno nas fachadas Norte.",
                "Cores claras na fachada (α ≤ 0,6) permitem U ≤ 3,7 W/m²·K; fachadas escuras exigem U ≤ 2,5 W/m²·K.",
                "Cobertura com forro ou laje (e manta refletiva para nível Intermediário/Superior).",
            ],
        ),
        4 => (
            "ZB 4 — Quente e seco com noites amenas (ex.: Brasília, Goiânia)",
            vec![
                "Alta inércia térmica (paredes pesadas) aliada a resfriamento evaporativo e ventilação noturna.",
                "Sombreamento de aberturas Leste/Oeste e cobertura isolada com cores claras.",
            ],
        ),
        5 => (
            "ZB 5 — Litorâneo ameno (ex.: Santos, Niterói)",
            vec![
                "Ventilação cruzada permanente no verão e sombreamento de fachadas.",
                "Paredes claras (α ≤ 0,6) e cobertura isolada com subcobertura refletiva.",
            ],
        ),
        6 => (
            "ZB 6 — Quente seco / transição (ex.: Campo Grande, Ribeirão Preto)",
            vec![
                "Paredes de alta inércia térmica (C_T ≥ 130 kJ/m²·K), sombreamento rigoroso e ventilação seletiva.",
                "Cores claras em fachada e cobertura para reduzir ganho solar (FS_o).",
            ],
        ),
        7 => (
            "ZB 7 — Muito quente e seco (ex.: Cuiabá, Teresina, Petrolina)",
            vec![
                "Paredes pesadas de alta inércia térmica e cobertura com alta refletância (α ≤ 0,4) ou forte isolamento.",
                "Sombreamento total de janelas (beirais generosos, brises) e resfriamento evaporativo.",
            ],
        ),
        _ => (
            "ZB 8 — Quente e úmido (ex.: Rio de Janeiro, Salvador, Recife, Fortaleza, Manaus, Belém)",
            vec![
                "Ventilação cruzada permanente e generosa em todos os ambientes de permanência prolongada.",
                "Cobertura muito refletiva (α ≤ 0,4), ático ventilado (FV = 1,17) e subcobertura aluminizada.",
                "Sem exigência mínima de capacidade térmica para paredes (paredes leves e sombreadas funcionam bem).",
            ],
        ),
    }
}

/// Classifies one [`WallLayer`] into ABNT NBR 15220-2 thermophysical properties.
pub fn classify_wall_layer(layer: &WallLayer) -> ThermalLayerBreakdown {
    let e = layer.thickness_m.max(0.002);
    let lower = layer.name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));

    match layer.role {
        WallLayerRole::AirGap => {
            let reflective = has(&["alumin", "reflet", "foil", "manta"]);
            let r = if reflective {
                if e < 0.02 { 0.29 } else { 0.34 }
            } else if e < 0.015 {
                0.14
            } else {
                0.16
            };
            ThermalLayerBreakdown {
                name: layer.name.clone(),
                thickness_m: e,
                conductivity_w_mk: None,
                density_kg_m3: 1.2,
                specific_heat_kj_kgk: 1.0,
                resistance_m2k_w: r,
                capacity_kj_m2k: 0.0,
                surface_mass_kg_m2: 0.0,
                note: if reflective {
                    "Câmara de ar vertical baixa emissividade (NBR 15220-2 Tab. B.1)".to_owned()
                } else {
                    "Câmara de ar vertical não ventilada (NBR 15220-2 Tab. B.1)".to_owned()
                },
            }
        }
        WallLayerRole::Insulation => {
            let (lambda, rho, c, note) = if has(&["pir", "poliuret", "pu"]) {
                (
                    0.030,
                    35.0,
                    1.67,
                    "Poliuretano / PIR (NBR 15220-2 Tab. B.3)",
                )
            } else if has(&["eps", "isopor", "poliestir", "xps"]) {
                (
                    0.040,
                    20.0,
                    1.42,
                    "Poliestireno expandido EPS (NBR 15220-2 Tab. B.3)",
                )
            } else if has(&["vidro"]) {
                (0.045, 25.0, 0.84, "Lã de vidro (NBR 15220-2 Tab. B.3)")
            } else {
                (
                    0.045,
                    60.0,
                    0.84,
                    "Lã de rocha / mineral (NBR 15220-2 Tab. B.3)",
                )
            };
            ThermalLayerBreakdown {
                name: layer.name.clone(),
                thickness_m: e,
                conductivity_w_mk: Some(lambda),
                density_kg_m3: rho,
                specific_heat_kj_kgk: c,
                resistance_m2k_w: e / lambda,
                capacity_kj_m2k: e * rho * c,
                surface_mass_kg_m2: e * rho,
                note: note.to_owned(),
            }
        }
        WallLayerRole::Plaster => {
            let (lambda, rho, c, note) = if has(&["gesso"]) {
                (
                    0.35,
                    900.0,
                    1.00,
                    "Gesso liso / reboco de gesso (NBR 15220-2)",
                )
            } else {
                (
                    1.15,
                    2000.0,
                    1.00,
                    "Argamassa comum de reboco/emboço (NBR 15220-2)",
                )
            };
            ThermalLayerBreakdown {
                name: layer.name.clone(),
                thickness_m: e,
                conductivity_w_mk: Some(lambda),
                density_kg_m3: rho,
                specific_heat_kj_kgk: c,
                resistance_m2k_w: e / lambda,
                capacity_kj_m2k: e * rho * c,
                surface_mass_kg_m2: e * rho,
                note: note.to_owned(),
            }
        }
        WallLayerRole::Finish => {
            let (lambda, rho, c, note) = if has(&["gesso", "acartonado", "drywall", "chapa"]) {
                (0.35, 900.0, 1.00, "Chapa de gesso acartonado (NBR 15220-2)")
            } else if has(&["cerâm", "ceram", "porcelan", "azulej"]) {
                (1.05, 2000.0, 0.92, "Revestimento cerâmico (NBR 15220-2)")
            } else if has(&["madeir", "lambril"]) {
                (0.15, 600.0, 1.34, "Revestimento de madeira (NBR 15220-2)")
            } else {
                (
                    1.15,
                    1600.0,
                    1.00,
                    "Acabamento / massa corrida e pintura (NBR 15220-2)",
                )
            };
            ThermalLayerBreakdown {
                name: layer.name.clone(),
                thickness_m: e,
                conductivity_w_mk: Some(lambda),
                density_kg_m3: rho,
                specific_heat_kj_kgk: c,
                resistance_m2k_w: e / lambda,
                capacity_kj_m2k: e * rho * c,
                surface_mass_kg_m2: e * rho,
                note: note.to_owned(),
            }
        }
        WallLayerRole::Structure => {
            if has(&["celular", "autoclav", "aac"]) {
                let (lambda, rho, c) = (0.25, 550.0, 1.00);
                ThermalLayerBreakdown {
                    name: layer.name.clone(),
                    thickness_m: e,
                    conductivity_w_mk: Some(lambda),
                    density_kg_m3: rho,
                    specific_heat_kj_kgk: c,
                    resistance_m2k_w: e / lambda,
                    capacity_kj_m2k: e * rho * c,
                    surface_mass_kg_m2: e * rho,
                    note: "Concreto celular autoclavado (NBR 15220-2 Tab. B.3)".to_owned(),
                }
            } else if has(&["maciço", "macico"]) {
                let (lambda, rho, c) = (0.90, 1600.0, 0.92);
                ThermalLayerBreakdown {
                    name: layer.name.clone(),
                    thickness_m: e,
                    conductivity_w_mk: Some(lambda),
                    density_kg_m3: rho,
                    specific_heat_kj_kgk: c,
                    resistance_m2k_w: e / lambda,
                    capacity_kj_m2k: e * rho * c,
                    surface_mass_kg_m2: e * rho,
                    note: "Tijolo cerâmico maciço (NBR 15220-2 Tab. B.3)".to_owned(),
                }
            } else if has(&["concreto armado", "parede de concreto", "moldada"]) {
                let (lambda, rho, c) = (1.75, 2400.0, 1.00);
                ThermalLayerBreakdown {
                    name: layer.name.clone(),
                    thickness_m: e,
                    conductivity_w_mk: Some(lambda),
                    density_kg_m3: rho,
                    specific_heat_kj_kgk: c,
                    resistance_m2k_w: e / lambda,
                    capacity_kj_m2k: e * rho * c,
                    surface_mass_kg_m2: e * rho,
                    note: "Concreto armado maciço (NBR 15220-2 Tab. B.3)".to_owned(),
                }
            } else if has(&["concreto"]) {
                // Hollow concrete masonry block (NBR 15220-2 Anexo D effective thermal resistance).
                let r = (0.10 + 0.60 * e).clamp(0.13, 0.30);
                let rho = 1350.0;
                let c = 1.00;
                ThermalLayerBreakdown {
                    name: layer.name.clone(),
                    thickness_m: e,
                    conductivity_w_mk: None,
                    density_kg_m3: rho,
                    specific_heat_kj_kgk: c,
                    resistance_m2k_w: r,
                    capacity_kj_m2k: e * rho * c,
                    surface_mass_kg_m2: e * rho,
                    note:
                        "Bloco vazado de concreto — resistência equivalente (NBR 15220-2 Anexo D)"
                            .to_owned(),
                }
            } else if has(&["madeira", "wood", "steel"]) {
                let (lambda, rho, c) = (0.15, 600.0, 1.34);
                ThermalLayerBreakdown {
                    name: layer.name.clone(),
                    thickness_m: e,
                    conductivity_w_mk: Some(lambda),
                    density_kg_m3: rho,
                    specific_heat_kj_kgk: c,
                    resistance_m2k_w: e / lambda,
                    capacity_kj_m2k: e * rho * c,
                    surface_mass_kg_m2: e * rho,
                    note: "Estrutura em madeira (NBR 15220-2 Tab. B.3)".to_owned(),
                }
            } else {
                // Default Brazilian hollow ceramic masonry block (6/8/9 holes, NBR 15220-2 Tabela D.3).
                // Calibrated to 9 cm -> R ≈ 0.24, 11.5 cm -> 0.28, 14 cm -> 0.31, 19 cm -> 0.38 m²·K/W.
                let r = (0.12 + 1.35 * e).clamp(0.18, 0.45);
                let rho = 920.0;
                let c = 0.92;
                ThermalLayerBreakdown {
                    name: layer.name.clone(),
                    thickness_m: e,
                    conductivity_w_mk: None,
                    density_kg_m3: rho,
                    specific_heat_kj_kgk: c,
                    resistance_m2k_w: r,
                    capacity_kj_m2k: e * rho * c,
                    surface_mass_kg_m2: e * rho,
                    note: "Bloco/tijolo cerâmico furado — resistência equivalente (NBR 15220-2 Tab. D.3)"
                        .to_owned(),
                }
            }
        }
    }
}

/// Computes thermal delay `φ` in hours (ABNT NBR 15220-2 Eq. B.2).
fn thermal_delay_hours(r_layers: f64, layers: &[ThermalLayerBreakdown]) -> f64 {
    if r_layers <= 1e-6 || layers.is_empty() {
        return 0.0;
    }
    let ext = &layers[0];
    let b0: f64 = layers.iter().map(|l| l.capacity_kj_m2k).sum::<f64>() - ext.capacity_kj_m2k;
    let b1 = 0.226 * (b0 / r_layers.max(1e-4));
    let b2 = if ext.resistance_m2k_w > 1e-6 && ext.capacity_kj_m2k > 1e-6 {
        let lambda_ext = ext.thickness_m / ext.resistance_m2k_w;
        0.205
            * (lambda_ext * ext.density_kg_m3 * ext.specific_heat_kj_kgk / r_layers)
            * (ext.resistance_m2k_w - (r_layers - ext.resistance_m2k_w) / 10.0)
    } else {
        0.0
    };
    let rad = (b1 + b2).max(0.0).sqrt();
    (1.382 * r_layers * rad).clamp(0.2, 24.0)
}

/// Evaluates one wall assembly against ABNT NBR 15575-4 Tabelas 11 & 12 for `zb` and `absorptance`.
pub fn evaluate_wall_assembly(
    assembly: &WallAssembly,
    wall_ids: Vec<u64>,
    zb: u8,
    absorptance: f64,
    zone_is_fallback: bool,
) -> WallThermalResult {
    let zb = zb.clamp(1, 8);
    let alpha = absorptance.clamp(0.10, 0.98);
    let layers: Vec<ThermalLayerBreakdown> =
        assembly.layers.iter().map(classify_wall_layer).collect();
    let total_thickness_m: f64 = layers.iter().map(|l| l.thickness_m).sum();
    let r_layers: f64 = layers.iter().map(|l| l.resistance_m2k_w).sum();
    let r_total = R_SI_WALL + r_layers + R_SE;
    let u_val = 1.0 / r_total.max(1e-6);
    let ct_val: f64 = layers.iter().map(|l| l.capacity_kj_m2k).sum();
    let delay_h = thermal_delay_hours(r_layers, &layers);
    let solar_factor_pct = 100.0 * u_val * alpha * R_SE;

    // ABNT NBR 15575-4:2021 Tabelas 11 e 12 (Método Simplificado).
    let u_limit = if zb <= 2 {
        2.5
    } else if alpha <= 0.60 + 1e-9 {
        3.7
    } else {
        2.5
    };
    let ct_limit = if zb <= 7 { Some(130.0) } else { None };

    let u_passes = u_val <= u_limit + 1e-6;
    let ct_passes = ct_limit.is_none_or(|min_ct| ct_val + 1e-6 >= min_ct);
    let passes = u_passes && ct_passes;

    let level = if !passes {
        ThermalPerformanceLevel::Fail
    } else if u_val <= u_limit * 0.70 {
        ThermalPerformanceLevel::Superior
    } else if u_val <= u_limit * 0.85 {
        ThermalPerformanceLevel::Intermediate
    } else {
        ThermalPerformanceLevel::Minimum
    };

    let u_util = u_val / u_limit;
    let ct_util = ct_limit.map_or(0.0, |min_ct| min_ct / ct_val.max(1e-6));
    let mut light = if !passes {
        Light::Red
    } else if zone_is_fallback || u_util > 0.90 || ct_util > 0.95 {
        Light::Yellow
    } else {
        Light::Green
    };
    if !passes {
        light = Light::Red;
    }

    let recommendation = if !u_passes && !ct_passes {
        format!(
            "Aumente a espessura/massa da parede (para C_T ≥ 130 kJ/m²·K) e reduza a transmitância U ≤ {:.1} W/m²·K usando bloco mais espesso, camada de ar ou isolante.",
            u_limit
        )
        .decimal_commas()
    } else if !u_passes {
        if zb >= 3 && alpha > 0.60 {
            format!(
                "U = {:.2} W/m²·K excede {:.1} W/m²·K para cor escura (α = {:.2}). Pintar a fachada em cor clara (α ≤ 0,60) eleva o limite para 3,7 W/m²·K, ou adicione isolamento térmico.",
                u_val, u_limit, alpha
            )
            .decimal_commas()
        } else {
            format!(
                "U = {:.2} W/m²·K excede o limite de {:.1} W/m²·K (ZB {zb}). Troque para bloco cerâmico mais espesso, parede dupla ou adicione isolamento/lã mineral.",
                u_val, u_limit
            )
            .decimal_commas()
        }
    } else if !ct_passes {
        format!(
            "Capacidade térmica C_T = {:.0} kJ/m²·K abaixo do mínimo 130 kJ/m²·K na ZB {zb} (método simplificado). Aumente o reboco/alvenaria ou comprove por simulação térmica NBR 15575.",
            ct_val
        )
    } else {
        format!(
            "Atende à NBR 15575-4 na ZB {zb} (U = {:.2} ≤ {:.1} W/m²·K{}).",
            u_val,
            u_limit,
            ct_limit
                .map(|m| format!(", C_T = {:.0} ≥ {:.0} kJ/m²·K", ct_val, m))
                .unwrap_or_else(|| ", sem exigência mínima de C_T na ZB 8".to_owned())
        )
        .replace('.', ",")
    };

    WallThermalResult {
        assembly_name: assembly.name.clone(),
        wall_ids,
        total_thickness_m,
        absorptance: alpha,
        layers,
        r_total_m2k_w: r_total,
        u_value_w_m2k: u_val,
        u_limit_w_m2k: u_limit,
        u_passes,
        thermal_capacity_kj_m2k: ct_val,
        ct_limit_kj_m2k: ct_limit,
        ct_passes,
        thermal_delay_h: delay_h,
        solar_factor_pct,
        passes,
        level,
        light,
        recommendation,
    }
}

/// Builds the roof tile layer breakdown from [`TileKind`] (NBR 15220-2 Table B.3).
fn roof_tile_layer(tile: TileKind) -> ThermalLayerBreakdown {
    let (e, lambda, rho, c, note) = match tile {
        TileKind::Ceramic | TileKind::Roman | TileKind::American => (
            0.012,
            1.05,
            2000.0,
            0.92,
            "Telha cerâmica 1,2 cm (NBR 15220-2)",
        ),
        TileKind::Concrete => (
            0.015,
            1.75,
            2200.0,
            1.00,
            "Telha de concreto 1,5 cm (NBR 15220-2)",
        ),
        TileKind::FiberCement => (
            0.006,
            0.65,
            1800.0,
            0.84,
            "Telha de fibrocimento 6 mm (NBR 15220-2)",
        ),
        TileKind::Metal => (
            0.001,
            55.0,
            7800.0,
            0.46,
            "Telha metálica de aço/alumínio (NBR 15220-2)",
        ),
    };
    ThermalLayerBreakdown {
        name: tile.label().to_owned(),
        thickness_m: e,
        conductivity_w_mk: Some(lambda),
        density_kg_m3: rho,
        specific_heat_kj_kgk: c,
        resistance_m2k_w: e / lambda,
        capacity_kj_m2k: e * rho * c,
        surface_mass_kg_m2: e * rho,
        note: note.to_owned(),
    }
}

/// Resolves effective ceiling kind for a roof when `RoofCeilingKind::Auto` is active.
fn resolve_ceiling_kind(
    configured: RoofCeilingKind,
    roof_exposed: bool,
    project_has_slabs: bool,
) -> RoofCeilingKind {
    match configured {
        RoofCeilingKind::Auto => {
            if roof_exposed {
                RoofCeilingKind::None
            } else if project_has_slabs {
                RoofCeilingKind::ConcreteSlab10
            } else {
                RoofCeilingKind::Gypsum
            }
        }
        other => other,
    }
}

/// Builds the optional ceiling / slab layer below the attic air space.
fn ceiling_layer(kind: RoofCeilingKind) -> Option<ThermalLayerBreakdown> {
    let (name, e, lambda, rho, c, note) = match kind {
        RoofCeilingKind::Auto | RoofCeilingKind::None => return None,
        RoofCeilingKind::ConcreteSlab10 => (
            "Laje de concreto 10 cm",
            0.10,
            1.75,
            2400.0,
            1.00,
            "Laje maciça de concreto armado (NBR 15220-2 Tab. B.3)",
        ),
        RoofCeilingKind::ConcreteSlab12 => (
            "Laje de concreto 12 cm",
            0.12,
            1.75,
            2400.0,
            1.00,
            "Laje maciça de concreto armado (NBR 15220-2 Tab. B.3)",
        ),
        RoofCeilingKind::Gypsum => (
            "Forro de gesso acartonado",
            0.0125,
            0.35,
            900.0,
            1.00,
            "Forro de gesso 1,25 cm (NBR 15220-2 Tab. B.3)",
        ),
        RoofCeilingKind::Pvc => (
            "Forro de PVC",
            0.010,
            0.20,
            1300.0,
            0.96,
            "Forro de PVC 1 cm (NBR 15220-2 Tab. B.3)",
        ),
        RoofCeilingKind::Wood => (
            "Forro de madeira",
            0.015,
            0.15,
            600.0,
            1.34,
            "Forro de madeira 1,5 cm (NBR 15220-2 Tab. B.3)",
        ),
    };
    Some(ThermalLayerBreakdown {
        name: name.to_owned(),
        thickness_m: e,
        conductivity_w_mk: Some(lambda),
        density_kg_m3: rho,
        specific_heat_kj_kgk: c,
        resistance_m2k_w: e / lambda,
        capacity_kj_m2k: e * rho * c,
        surface_mass_kg_m2: e * rho,
        note: note.to_owned(),
    })
}

/// Input descriptor for evaluating a single roof system with [`evaluate_roof`].
#[derive(Clone, Debug)]
pub struct RoofThermalSpec {
    pub label: String,
    pub roof_id: Option<u64>,
    pub assumed_roof: bool,
    pub tile: TileKind,
    pub roof_exposed: bool,
    pub project_has_slabs: bool,
}

/// Evaluates one roof system against ABNT NBR 15575-5 Tabela 14.
pub fn evaluate_roof(
    spec: RoofThermalSpec,
    settings: ThermalSettings,
    zb: u8,
    zone_is_fallback: bool,
) -> RoofThermalResult {
    let RoofThermalSpec {
        label,
        roof_id,
        assumed_roof,
        tile,
        roof_exposed,
        project_has_slabs,
    } = spec;
    let settings = settings.sanitized();
    let zb = zb.clamp(1, 8);
    let alpha = settings
        .roof_absorptance_override
        .unwrap_or_else(|| default_tile_absorptance(tile));
    let ceiling_kind = resolve_ceiling_kind(settings.roof_ceiling, roof_exposed, project_has_slabs);

    let mut layers = vec![roof_tile_layer(tile)];

    if let Some(ceil) = ceiling_layer(ceiling_kind) {
        // Attic air cavity between roof tile and ceiling (NBR 15220-2 Table B.1, descending flow).
        let r_air = if settings.roof_reflective_foil {
            0.61
        } else {
            0.21
        };
        layers.push(ThermalLayerBreakdown {
            name: if settings.roof_reflective_foil {
                "Câmara de ar do ático + manta refletiva".to_owned()
            } else {
                "Câmara de ar do ático".to_owned()
            },
            thickness_m: 0.25,
            conductivity_w_mk: None,
            density_kg_m3: 1.2,
            specific_heat_kj_kgk: 1.0,
            resistance_m2k_w: r_air,
            capacity_kj_m2k: 0.0,
            surface_mass_kg_m2: 0.0,
            note: if settings.roof_reflective_foil {
                "Câmara de ar horizontal baixa emissividade — fluxo descendente (NBR 15220-2 Tab. B.1)"
                    .to_owned()
            } else {
                "Câmara de ar horizontal alta emissividade — fluxo descendente (NBR 15220-2 Tab. B.1)"
                    .to_owned()
            },
        });

        if let Some((lambda, rho, c)) = settings.roof_insulation.properties()
            && settings.roof_insulation_cm > 0.1
        {
            let e = settings.roof_insulation_cm / 100.0;
            layers.push(ThermalLayerBreakdown {
                name: format!(
                    "{} ({:.0} cm)",
                    settings.roof_insulation.label(),
                    settings.roof_insulation_cm
                ),
                thickness_m: e,
                conductivity_w_mk: Some(lambda),
                density_kg_m3: rho,
                specific_heat_kj_kgk: c,
                resistance_m2k_w: e / lambda,
                capacity_kj_m2k: e * rho * c,
                surface_mass_kg_m2: e * rho,
                note: "Isolante térmico de cobertura (NBR 15220-2 Tab. B.3)".to_owned(),
            });
        }

        layers.push(ceil);
    } else if let Some((lambda, rho, c)) = settings.roof_insulation.properties()
        && settings.roof_insulation_cm > 0.1
    {
        // Under-tile sandwich insulation even without suspended ceiling.
        let e = settings.roof_insulation_cm / 100.0;
        layers.push(ThermalLayerBreakdown {
            name: format!(
                "{} ({:.0} cm)",
                settings.roof_insulation.label(),
                settings.roof_insulation_cm
            ),
            thickness_m: e,
            conductivity_w_mk: Some(lambda),
            density_kg_m3: rho,
            specific_heat_kj_kgk: c,
            resistance_m2k_w: e / lambda,
            capacity_kj_m2k: e * rho * c,
            surface_mass_kg_m2: e * rho,
            note: "Isolante térmico sob telha / telha termoacústica (NBR 15220-2)".to_owned(),
        });
    } else if settings.roof_reflective_foil {
        // Reflective foil directly beneath exposed tiles gives modest radiant barrier resistance.
        layers.push(ThermalLayerBreakdown {
            name: "Subcobertura aluminizada (sem forro)".to_owned(),
            thickness_m: 0.005,
            conductivity_w_mk: None,
            density_kg_m3: 2.0,
            specific_heat_kj_kgk: 1.0,
            resistance_m2k_w: 0.25,
            capacity_kj_m2k: 0.0,
            surface_mass_kg_m2: 0.0,
            note: "Barreira radiante sob telha aparente".to_owned(),
        });
    }

    let r_layers: f64 = layers.iter().map(|l| l.resistance_m2k_w).sum();
    let r_total = R_SI_ROOF_DESC + r_layers + R_SE;
    let u_val = 1.0 / r_total.max(1e-6);
    let r_asc = R_SI_ROOF_ASC + r_layers + R_SE;
    let u_asc = 1.0 / r_asc.max(1e-6);
    let ct_val: f64 = layers.iter().map(|l| l.capacity_kj_m2k).sum();
    let delay_h = thermal_delay_hours(r_layers, &layers);
    let solar_factor_pct = 100.0 * u_val * alpha * R_SE;

    // ABNT NBR 15575-5:2021 Tabela 14 — Minimum (M), Intermediate (I), Superior (S).
    let fv = if zb == 8 && settings.roof_ventilated_attic {
        1.17
    } else {
        1.0
    };
    let (u_min, u_inter, u_sup) = if zb <= 2 {
        (2.3, 1.5, 1.0)
    } else if zb <= 6 {
        if alpha <= 0.60 + 1e-9 {
            (2.3, 1.5, 1.0)
        } else {
            (1.5, 1.0, 0.5)
        }
    } else if alpha <= 0.40 + 1e-9 {
        (2.3 * fv, 1.5 * fv, 1.0 * fv)
    } else {
        (1.5 * fv, 1.0 * fv, 0.5 * fv)
    };

    let level = if u_val <= u_sup + 1e-6 {
        ThermalPerformanceLevel::Superior
    } else if u_val <= u_inter + 1e-6 {
        ThermalPerformanceLevel::Intermediate
    } else if u_val <= u_min + 1e-6 {
        ThermalPerformanceLevel::Minimum
    } else {
        ThermalPerformanceLevel::Fail
    };
    let passes = level != ThermalPerformanceLevel::Fail;

    let light = if !passes {
        Light::Red
    } else if zone_is_fallback
        || (level == ThermalPerformanceLevel::Minimum && u_val / u_min > 0.90)
    {
        Light::Yellow
    } else {
        Light::Green
    };

    let recommendation = if !passes {
        if ceiling_kind == RoofCeilingKind::None {
            format!(
                "Cobertura sem forro resulta em U = {:.2} W/m²·K (limite {:.2} na ZB {zb}). Adicione forro ou laje + manta refletiva (ou telha termoacústica).",
                u_val, u_min
            )
            .decimal_commas()
        } else if !settings.roof_reflective_foil {
            format!(
                "U = {:.2} W/m²·K excede {:.2} W/m²·K na ZB {zb}. Adicione manta térmica aluminizada sob a telha ou isolante (lã de rocha/vidro/EPS) sobre o forro.",
                u_val, u_min
            )
            .decimal_commas()
        } else {
            format!(
                "U = {:.2} W/m²·K excede {:.2} W/m²·K na ZB {zb}. Acrescente isolante térmico (3–5 cm de lã mineral ou EPS) ou use telha mais clara (α ≤ 0,40).",
                u_val, u_min
            )
            .decimal_commas()
        }
    } else {
        format!(
            "Atende à NBR 15575-5 nível {} na ZB {zb} (U = {:.2} ≤ {:.2} W/m²·K).",
            level.label(),
            u_val,
            u_min
        )
        .decimal_commas()
    };

    RoofThermalResult {
        label,
        roof_id,
        assumed_roof,
        tile_label: tile.label().to_owned(),
        ceiling_label: ceiling_kind.label().to_owned(),
        absorptance: alpha,
        ventilated_attic: settings.roof_ventilated_attic,
        reflective_foil: settings.roof_reflective_foil,
        layers,
        r_total_m2k_w: r_total,
        u_value_w_m2k: u_val,
        u_ascending_w_m2k: u_asc,
        u_limit_min: u_min,
        u_limit_inter: u_inter,
        u_limit_sup: u_sup,
        thermal_capacity_kj_m2k: ct_val,
        thermal_delay_h: delay_h,
        solar_factor_pct,
        passes,
        level,
        light,
        recommendation,
    }
}

/// Checks whether a wall is on the building exterior (not separating two enclosed rooms).
fn is_exterior_wall(project: &Project, wall: &crate::domain::model::Wall) -> bool {
    let dx = wall.end.x - wall.start.x;
    let dy = wall.end.y - wall.start.y;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        return false;
    }
    let mid = crate::domain::geometry::Point::new(
        (wall.start.x + wall.end.x) * 0.5,
        (wall.start.y + wall.end.y) * 0.5,
    );
    let probe = wall.thickness() * 0.5 + 0.15;
    let nx = -dy / len * probe;
    let ny = dx / len * probe;
    let p1 = crate::domain::geometry::Point::new(mid.x + nx, mid.y + ny);
    let p2 = crate::domain::geometry::Point::new(mid.x - nx, mid.y - ny);
    !(project.room_at(p1).is_some() && project.room_at(p2).is_some())
}

/// Computes the full ABNT NBR 15575 simplified thermal performance report for `project` (#131).
pub fn thermal_report(project: &Project) -> ThermalReport {
    let settings = project.comfort.thermal.sanitized();
    let (zb, zone_is_fallback) = match project.codes.site.bioclimatic_zone {
        Some(z) if (1..=8).contains(&z) => (z, false),
        _ => (DEFAULT_FALLBACK_BIOCLIMATIC_ZONE, true),
    };
    let location_label = project
        .codes
        .site
        .location_label()
        .unwrap_or_else(|| format!("Zona não definida (padrão ZB {zb})"));
    let (zone_summary, strategies) = bioclimatic_zone_guidance(zb);

    // 1. Group exterior walls by their distinct assembly (or default project masonry).
    let default_assembly = WallAssembly::from_masonry(&project.masonry);
    let mut grouped: BTreeMap<String, (WallAssembly, Vec<u64>)> = BTreeMap::new();
    for wall in &project.walls {
        if !is_exterior_wall(project, wall) {
            continue;
        }
        let asm = wall
            .assembly
            .clone()
            .unwrap_or_else(|| default_assembly.clone());
        let key = format!(
            "{}::{:.3}::{}",
            asm.name,
            asm.total_thickness(),
            asm.layers.len()
        );
        grouped
            .entry(key)
            .and_modify(|(_, ids)| ids.push(wall.id))
            .or_insert_with(|| (asm, vec![wall.id]));
    }
    if grouped.is_empty() {
        grouped.insert("default".to_owned(), (default_assembly, Vec::new()));
    }

    let walls: Vec<WallThermalResult> = grouped
        .into_values()
        .map(|(asm, ids)| {
            evaluate_wall_assembly(&asm, ids, zb, settings.wall_absorptance, zone_is_fallback)
        })
        .collect();

    // 2. Evaluate all modelled roofs (timber roofs + skeleton roofs), or a reference roof if none exist.
    let has_slabs = !project.structure.slabs.is_empty();
    let mut roofs = Vec::new();
    for roof in &project.structure.roofs {
        roofs.push(evaluate_roof(
            RoofThermalSpec {
                label: format!("Telhado #{} ({})", roof.id, roof.style.label()),
                roof_id: Some(roof.id),
                assumed_roof: false,
                tile: roof.tile,
                roof_exposed: roof.exposed,
                project_has_slabs: has_slabs,
            },
            settings,
            zb,
            zone_is_fallback,
        ));
    }
    for sroof in &project.skeleton_roofs {
        roofs.push(evaluate_roof(
            RoofThermalSpec {
                label: format!("Cobertura livre #{}", sroof.id),
                roof_id: Some(sroof.id),
                assumed_roof: false,
                tile: sroof.tile,
                roof_exposed: false,
                project_has_slabs: has_slabs,
            },
            settings,
            zb,
            zone_is_fallback,
        ));
    }
    if roofs.is_empty() {
        roofs.push(evaluate_roof(
            RoofThermalSpec {
                label: "Cobertura de referência (sem telhado modelado)".to_owned(),
                roof_id: None,
                assumed_roof: true,
                tile: TileKind::Ceramic,
                roof_exposed: false,
                project_has_slabs: has_slabs,
            },
            settings,
            zb,
            zone_is_fallback,
        ));
    }

    let walls_pass = walls.iter().all(|w| w.passes);
    let roofs_pass = roofs.iter().all(|r| r.passes);
    let overall_pass = walls_pass && roofs_pass;
    let overall_light = walls
        .iter()
        .map(|w| w.light)
        .chain(roofs.iter().map(|r| r.light))
        .max()
        .unwrap_or(Light::Green);

    ThermalReport {
        bioclimatic_zone: zb,
        zone_is_fallback,
        location_label,
        zone_summary: zone_summary.to_owned(),
        zone_strategies: strategies.into_iter().map(str::to_owned).collect(),
        walls,
        roofs,
        walls_pass,
        roofs_pass,
        overall_pass,
        overall_light,
    }
}

/// Exports the thermal performance summary to UTF-8 CSV (semicolon separated).
pub fn thermal_csv(report: &ThermalReport) -> String {
    let mut out = String::from(
        "Elemento;Nome;ZB;Absortancia;U (W/m2K);U limite;CT (kJ/m2K);CT limite;Atraso (h);FSo (%);Nivel;Status\n",
    );
    for w in &report.walls {
        let ct_lim = w
            .ct_limit_kj_m2k
            .map(|v| format!("{v:.0}"))
            .unwrap_or_else(|| "N/A".to_owned());
        let _ = writeln!(
            out,
            "Parede;{};ZB {};{:.2};{:.2};{:.2};{:.1};{};{:.1};{:.1};{};{}",
            w.assembly_name.replace(';', ","),
            report.bioclimatic_zone,
            w.absorptance,
            w.u_value_w_m2k,
            w.u_limit_w_m2k,
            w.thermal_capacity_kj_m2k,
            ct_lim,
            w.thermal_delay_h,
            w.solar_factor_pct,
            w.level.code(),
            if w.passes { "Aprovado" } else { "Reprovado" }
        );
    }
    for r in &report.roofs {
        let _ = writeln!(
            out,
            "Cobertura;{};ZB {};{:.2};{:.2};{:.2};{:.1};-;{:.1};{:.1};{};{}",
            r.label.replace(';', ","),
            report.bioclimatic_zone,
            r.absorptance,
            r.u_value_w_m2k,
            r.u_limit_min,
            r.thermal_capacity_kj_m2k,
            r.thermal_delay_h,
            r.solar_factor_pct,
            r.level.code(),
            if r.passes { "Aprovado" } else { "Reprovado" }
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        geometry::Point,
        masonry::Masonry,
        roof::{Roof, RoofSide},
    };

    #[test]
    fn ceramic_hollow_block_passes_nbr_15575_in_zb3_while_drywall_fails_thermal_capacity() {
        let mut project = Project::default();
        project.apply_site_preset("sao_paulo_sp").unwrap(); // ZB 3
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 4.0), "Sala")
            .unwrap();

        // Default masonry: 9 cm 6-hole ceramic block + 2 x 1.5 cm plaster -> passes ZB 3.
        let rep = thermal_report(&project);
        assert_eq!(rep.bioclimatic_zone, 3);
        assert!(!rep.zone_is_fallback);
        assert_eq!(rep.walls.len(), 1);
        let w = &rep.walls[0];
        assert!(
            w.u_passes,
            "U = {} limit = {}",
            w.u_value_w_m2k, w.u_limit_w_m2k
        );
        assert!(
            w.ct_passes,
            "CT = {} limit = {:?}",
            w.thermal_capacity_kj_m2k, w.ct_limit_kj_m2k
        );
        assert!(w.passes);

        // Drywall 11.5 cm on wall #1: great U (< 0.8), but CT < 130 -> fails simplified CT in ZB 3,
        // and PASSES in ZB 8 (Rio de Janeiro, where CT has no minimum requirement).
        let drywall = WallAssembly::presets()[3].clone();
        let wid = project.walls[0].id;
        project.set_wall_assembly(wid, Some(drywall)).unwrap();
        let rep_zb3 = thermal_report(&project);
        let dw_zb3 = rep_zb3
            .walls
            .iter()
            .find(|w| w.assembly_name.contains("Drywall"))
            .unwrap();
        assert!(dw_zb3.u_passes);
        assert!(!dw_zb3.ct_passes);
        assert!(!dw_zb3.passes);

        project.apply_site_preset("rio_de_janeiro_rj").unwrap(); // ZB 8
        let rep_zb8 = thermal_report(&project);
        let dw_zb8 = rep_zb8
            .walls
            .iter()
            .find(|w| w.assembly_name.contains("Drywall"))
            .unwrap();
        assert!(dw_zb8.ct_limit_kj_m2k.is_none());
        assert!(dw_zb8.passes);
    }

    #[test]
    fn exposed_fibercement_roof_fails_and_ceiling_with_reflective_foil_passes_intermediate() {
        let mut project = Project::default();
        project.apply_site_preset("curitiba_pr").unwrap(); // ZB 1
        let mut roof = Roof::new(
            Point::new(0.0, 0.0),
            Point::new(6.0, 6.0),
            RoofSide::North,
            4.0,
            2.8,
        );
        roof.tile = TileKind::FiberCement;
        roof.exposed = true;
        project.structure.roofs.push(roof);

        // Exposed 6 mm fibercement: U ≈ 4.5 W/(m²·K) -> fails ZB 1 (limit 2.3).
        let bare = thermal_report(&project);
        assert!(!bare.roofs_pass);
        assert_eq!(bare.roofs[0].level, ThermalPerformanceLevel::Fail);
        assert!(bare.roofs[0].u_value_w_m2k > 3.5);

        // Adding gypsum ceiling + reflective foil drops U below 1.5 -> Intermediate (I)!
        project.comfort.thermal.roof_ceiling = RoofCeilingKind::Gypsum;
        project.comfort.thermal.roof_reflective_foil = true;
        let improved = thermal_report(&project);
        assert!(improved.roofs_pass);
        assert!(improved.roofs[0].u_value_w_m2k < 1.5);
        assert!(improved.roofs[0].level >= ThermalPerformanceLevel::Intermediate);
    }

    #[test]
    fn dark_facade_tightens_u_limit_in_zb3_to_zb8() {
        let mut project = Project::default();
        project.apply_site_preset("brasilia_df").unwrap(); // ZB 4
        // 9 cm hollow concrete block: U ≈ 2.8 W/(m²·K).
        project.masonry = Masonry::presets()
            .into_iter()
            .find(|m| m.name.contains("concreto 9"))
            .unwrap();
        project.comfort.thermal.wall_absorptance = 0.40; // light paint -> limit 3.7
        let light_rep = thermal_report(&project);
        assert!((light_rep.walls[0].u_limit_w_m2k - 3.7).abs() < 1e-6);
        assert!(light_rep.walls[0].u_passes);

        project.comfort.thermal.wall_absorptance = 0.80; // dark paint -> limit 2.5
        let dark_rep = thermal_report(&project);
        assert!((dark_rep.walls[0].u_limit_w_m2k - 2.5).abs() < 1e-6);
        assert!(!dark_rep.walls[0].u_passes);
    }

    #[test]
    fn single_layer_concrete_wall_thermal_delay_matches_nbr_15220() {
        let layer = ThermalLayerBreakdown {
            name: "Concreto maciço".to_owned(),
            thickness_m: 0.15,
            conductivity_w_mk: Some(1.75),
            density_kg_m3: 2400.0,
            specific_heat_kj_kgk: 1.0,
            resistance_m2k_w: 0.15 / 1.75,
            capacity_kj_m2k: 0.15 * 2400.0 * 1.0,
            surface_mass_kg_m2: 0.15 * 2400.0,
            note: String::new(),
        };
        let phi = thermal_delay_hours(layer.resistance_m2k_w, &[layer]);
        assert!(
            (phi - 3.48).abs() < 0.1,
            "expected NBR 15220-2 thermal delay ~3.48 h for 15 cm concrete, got {phi}"
        );
    }
}
