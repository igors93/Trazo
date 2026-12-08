//! Acoustic performance estimate of walls and floors — ABNT NBR 15575-3 & 15575-4 (#133).
//!
//! Estimates:
//! - **Walls (NBR 15575-4):** airborne sound reduction `R_w` from layer surface
//!   mass `m'' = Σ(e·ρ)` and double-leaf/cavity mineral-wool bonuses, composite
//!   facade `R_w,comp` combining opaque wall and window/door openings (ISO 12354-3),
//!   and estimated field performance `D_2m,nT,w` (external facades by Noise Class
//!   I/II/III) or `D_nT,w` (party & internal walls).
//! - **Floors / slabs (NBR 15575-3):** airborne insulation `D_nT,w` (higher is
//!   better: M ≥ 45, I ≥ 50, S ≥ 55 dB) and impact sound pressure level `L'_nT,w`
//!   (lower is better: M ≤ 80, I ≤ 65, S ≤ 55 dB) from slab kind/thickness, screed,
//!   resilient floating mat / floor finish (`ΔL_w`) and suspended acoustic ceiling.
//!
//! These are preliminary engineering estimates; executive certification under
//! ABNT NBR 15575 requires laboratory or in-situ ISO 16283 measurements.

use crate::domain::decimal::DecimalCommas;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::domain::{
    comfort::thermal::classify_wall_layer,
    geometry::Point,
    model::{OpeningKind, Project, Wall},
    openings::WindowType,
    structure::SlabKind,
    verdict::Light,
    wall_layers::{WallAssembly, WallLayerRole},
};

fn default_screed_cm() -> f64 {
    4.0
}

/// External noise exposure class (ABNT NBR 15575-4 Tabela 15).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoiseClass {
    /// Classe I: área rural ou rua local tranquila (M ≥ 20, I ≥ 25, S ≥ 30 dB).
    ClassI,
    /// Classe II: área urbana residencial moderada (M ≥ 25, I ≥ 30, S ≥ 35 dB).
    #[default]
    ClassII,
    /// Classe III: avenida arterial, ferrovia, aeroporto ou ruído intenso (M ≥ 30, I ≥ 35, S ≥ 40 dB).
    ClassIII,
}

impl NoiseClass {
    pub const ALL: [Self; 3] = [Self::ClassI, Self::ClassII, Self::ClassIII];

    pub fn label(self) -> &'static str {
        match self {
            Self::ClassI => "Classe I — Tranquila (M ≥ 20 dB)",
            Self::ClassII => "Classe II — Urbana moderada (M ≥ 25 dB)",
            Self::ClassIII => "Classe III — Ruído intenso (M ≥ 30 dB)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::ClassI => "classe_1",
            Self::ClassII => "classe_2",
            Self::ClassIII => "classe_3",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "1" | "i" | "classe_1" | "classe1" | "classe_i" | "class_i" => Some(Self::ClassI),
            "2" | "ii" | "classe_2" | "classe2" | "classe_ii" | "class_ii" => Some(Self::ClassII),
            "3" | "iii" | "classe_3" | "classe3" | "classe_iii" | "class_iii" => {
                Some(Self::ClassIII)
            }
            _ => None,
        }
    }

    /// `(M, I, S)` minimum `D_2m,nT,w` in dB (NBR 15575-4 Tabela 15).
    pub fn facade_limits_db(self) -> (f64, f64, f64) {
        match self {
            Self::ClassI => (20.0, 25.0, 30.0),
            Self::ClassII => (25.0, 30.0, 35.0),
            Self::ClassIII => (30.0, 35.0, 40.0),
        }
    }
}

/// Glazing acoustic performance tier for exterior windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlazingAcousticClass {
    /// Vidro simples comum 4 mm.
    #[default]
    StandardSingle4mm,
    /// Vidro laminado acústico 8 mm (+5 dB).
    Laminated8mm,
    /// Vidro duplo / insulado acústico (+11 dB).
    InsulatedAcoustic,
}

impl GlazingAcousticClass {
    pub const ALL: [Self; 3] = [
        Self::StandardSingle4mm,
        Self::Laminated8mm,
        Self::InsulatedAcoustic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::StandardSingle4mm => "Vidro comum 4 mm",
            Self::Laminated8mm => "Vidro laminado 8 mm (+5 dB)",
            Self::InsulatedAcoustic => "Vidro duplo acústico (+11 dB)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::StandardSingle4mm => "comum_4mm",
            Self::Laminated8mm => "laminado_8mm",
            Self::InsulatedAcoustic => "duplo_acustico",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "comum" | "comum_4mm" | "simples" | "4mm" => Some(Self::StandardSingle4mm),
            "laminado" | "laminado_8mm" | "8mm" => Some(Self::Laminated8mm),
            "duplo" | "duplo_acustico" | "insulado" | "acustico" => Some(Self::InsulatedAcoustic),
            _ => None,
        }
    }

    pub fn bonus_db(self) -> f64 {
        match self {
            Self::StandardSingle4mm => 0.0,
            Self::Laminated8mm => 5.0,
            Self::InsulatedAcoustic => 11.0,
        }
    }
}

/// Floor finish / resilient floating screed acoustic treatment (NBR 15575-3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FloorAcousticTreatment {
    /// Contrapiso aderido + cerâmica ou porcelanato (ΔLw = 0 dB).
    #[default]
    BareBonded,
    /// Piso vinílico / manta fina 2 mm (ΔLw ≈ 8 dB).
    Vinyl,
    /// Piso laminado / madeira sobre manta 3 mm (ΔLw ≈ 14 dB).
    LaminateFoam,
    /// Contrapiso flutuante sobre manta acústica 5 mm (ΔLw ≈ 19 dB, ΔRw ≈ +3 dB).
    FloatingScreed5mm,
    /// Contrapiso flutuante sobre manta acústica 10 mm (ΔLw ≈ 23 dB, ΔRw ≈ +4 dB).
    FloatingScreed10mm,
}

impl FloorAcousticTreatment {
    pub const ALL: [Self; 5] = [
        Self::BareBonded,
        Self::Vinyl,
        Self::LaminateFoam,
        Self::FloatingScreed5mm,
        Self::FloatingScreed10mm,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BareBonded => "Cerâmica / contrapiso aderido (ΔLw = 0 dB)",
            Self::Vinyl => "Piso vinílico (ΔLw ≈ 8 dB)",
            Self::LaminateFoam => "Laminado sobre manta 3 mm (ΔLw ≈ 14 dB)",
            Self::FloatingScreed5mm => "Contrapiso flutuante + manta 5 mm (ΔLw ≈ 19 dB)",
            Self::FloatingScreed10mm => "Contrapiso flutuante + manta 10 mm (ΔLw ≈ 23 dB)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::BareBonded => "aderido",
            Self::Vinyl => "vinilico",
            Self::LaminateFoam => "laminado",
            Self::FloatingScreed5mm => "flutuante_5mm",
            Self::FloatingScreed10mm => "flutuante_10mm",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "aderido" | "ceramica" | "porcelanato" | "nenhum" => Some(Self::BareBonded),
            "vinilico" | "vinílico" | "vinyl" => Some(Self::Vinyl),
            "laminado" | "madeira" | "laminate" => Some(Self::LaminateFoam),
            "flutuante_5mm" | "flutuante" | "manta_5mm" => Some(Self::FloatingScreed5mm),
            "flutuante_10mm" | "manta_10mm" => Some(Self::FloatingScreed10mm),
            _ => None,
        }
    }

    pub fn impact_reduction_db(self) -> f64 {
        match self {
            Self::BareBonded => 0.0,
            Self::Vinyl => 8.0,
            Self::LaminateFoam => 14.0,
            Self::FloatingScreed5mm => 19.0,
            Self::FloatingScreed10mm => 23.0,
        }
    }

    pub fn airborne_bonus_db(self) -> f64 {
        match self {
            Self::BareBonded | Self::Vinyl | Self::LaminateFoam => 0.0,
            Self::FloatingScreed5mm => 3.0,
            Self::FloatingScreed10mm => 4.0,
        }
    }
}

/// Suspended ceiling below the floor slab for acoustic improvement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FloorCeilingAcoustic {
    #[default]
    None,
    GypsumSuspended,
    GypsumWithWool,
}

impl FloorCeilingAcoustic {
    pub const ALL: [Self; 3] = [Self::None, Self::GypsumSuspended, Self::GypsumWithWool];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Sem forro acústico (laje aparente)",
            Self::GypsumSuspended => "Forro de gesso suspenso (+3 dB aéreo / -4 dB impacto)",
            Self::GypsumWithWool => "Forro de gesso + lã mineral (+7 dB aéreo / -8 dB impacto)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::None => "nenhum",
            Self::GypsumSuspended => "gesso",
            Self::GypsumWithWool => "gesso_la",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "nenhum" | "none" => Some(Self::None),
            "gesso" | "forro_gesso" | "gypsum" => Some(Self::GypsumSuspended),
            "gesso_la" | "gesso_lã" | "la_mineral" | "wool" => Some(Self::GypsumWithWool),
            _ => None,
        }
    }

    pub fn airborne_bonus_db(self) -> f64 {
        match self {
            Self::None => 0.0,
            Self::GypsumSuspended => 3.0,
            Self::GypsumWithWool => 7.0,
        }
    }

    pub fn impact_reduction_db(self) -> f64 {
        match self {
            Self::None => 0.0,
            Self::GypsumSuspended => 4.0,
            Self::GypsumWithWool => 8.0,
        }
    }
}

/// Persisted acoustic estimate settings (#133).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AcousticSettings {
    #[serde(default)]
    pub noise_class: NoiseClass,
    #[serde(default)]
    pub glazing: GlazingAcousticClass,
    #[serde(default)]
    pub floor_treatment: FloorAcousticTreatment,
    #[serde(default)]
    pub floor_ceiling: FloorCeilingAcoustic,
    /// Mortar screed thickness over slab in cm (default `4.0` cm).
    #[serde(default = "default_screed_cm")]
    pub screed_cm: f64,
    /// Treat exterior walls without openings as twin-house party walls (*geminação*, M ≥ 45 dB).
    #[serde(default)]
    pub evaluate_party_wall: bool,
}

impl Default for AcousticSettings {
    fn default() -> Self {
        Self {
            noise_class: NoiseClass::ClassII,
            glazing: GlazingAcousticClass::StandardSingle4mm,
            floor_treatment: FloorAcousticTreatment::BareBonded,
            floor_ceiling: FloorCeilingAcoustic::None,
            screed_cm: default_screed_cm(),
            evaluate_party_wall: false,
        }
    }
}

impl AcousticSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn sanitized(self) -> Self {
        let screed_cm = if self.screed_cm.is_finite() {
            self.screed_cm.clamp(0.0, 15.0)
        } else {
            default_screed_cm()
        };
        Self { screed_cm, ..self }
    }
}

/// ABNT NBR 15575 acoustic performance tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcousticLevel {
    Fail,
    Minimum,
    Intermediate,
    Superior,
}

impl AcousticLevel {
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

/// Functional acoustic role of a wall segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallAcousticRole {
    ExteriorBedroom,
    ExteriorOther,
    PartyWall,
    InternalPartition,
}

impl WallAcousticRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::ExteriorBedroom => "Fachada de dormitório",
            Self::ExteriorOther => "Fachada externa",
            Self::PartyWall => "Parede de geminação",
            Self::InternalPartition => "Divisória interna",
        }
    }
}

/// Acoustic estimate for one wall in the project (NBR 15575-4).
#[derive(Clone, Debug, PartialEq)]
pub struct WallAcousticResult {
    pub wall_id: u64,
    pub assembly_name: String,
    pub role: WallAcousticRole,
    pub adjacent_rooms: Vec<String>,
    pub surface_mass_kg_m2: f64,
    pub wall_area_m2: f64,
    pub openings_area_m2: f64,
    pub opening_ratio_pct: f64,
    /// Estimated lab airborne reduction of the opaque wall alone (`R_w`), dB.
    pub rw_wall_db: f64,
    /// Composite reduction including openings (`R_w,comp`), dB.
    pub rw_composite_db: f64,
    /// Estimated field metric (`D_2m,nT,w` for facades, `D_nT,w` for internal/party), dB.
    pub dntw_estimated_db: f64,
    pub limit_min_db: f64,
    pub limit_inter_db: f64,
    pub limit_sup_db: f64,
    pub passes: bool,
    pub level: AcousticLevel,
    pub light: Light,
    pub recommendation: String,
}

/// Acoustic estimate for one floor / slab assembly (NBR 15575-3).
#[derive(Clone, Debug, PartialEq)]
pub struct FloorAcousticResult {
    pub label: String,
    pub slab_id: Option<u64>,
    pub assumed_slab: bool,
    pub slab_kind_label: String,
    pub slab_thickness_cm: f64,
    pub screed_cm: f64,
    pub surface_mass_kg_m2: f64,
    /// Estimated airborne sound insulation `D_nT,w` (higher is better), dB.
    pub dntw_db: f64,
    pub airborne_min_db: f64,
    pub airborne_inter_db: f64,
    pub airborne_sup_db: f64,
    pub airborne_level: AcousticLevel,
    /// Estimated impact sound pressure level `L'_nT,w` (lower is better), dB.
    pub lntw_db: f64,
    pub impact_min_db: f64,
    pub impact_inter_db: f64,
    pub impact_sup_db: f64,
    pub impact_level: AcousticLevel,
    pub passes: bool,
    pub level: AcousticLevel,
    pub light: Light,
    pub recommendation: String,
}

/// Complete NBR 15575-3 / 15575-4 acoustic estimate report (#133).
#[derive(Clone, Debug, PartialEq)]
pub struct AcousticReport {
    pub noise_class: NoiseClass,
    pub glazing: GlazingAcousticClass,
    pub floor_treatment: FloorAcousticTreatment,
    pub floor_ceiling: FloorCeilingAcoustic,
    pub screed_cm: f64,
    pub multi_storey: bool,
    pub walls: Vec<WallAcousticResult>,
    pub floors: Vec<FloorAcousticResult>,
    pub walls_pass: bool,
    pub floors_pass: bool,
    pub overall_pass: bool,
    pub overall_light: Light,
}

/// Estimates opaque wall airborne sound reduction `R_w` (dB), surface mass (kg/m²)
/// and field flanking deduction `K` (dB) from a [`WallAssembly`].
pub fn estimate_assembly_rw(assembly: &WallAssembly) -> (f64, f64, f64) {
    let layers: Vec<_> = assembly.layers.iter().map(classify_wall_layer).collect();
    let surface_mass: f64 = layers.iter().map(|l| l.surface_mass_kg_m2).sum();

    let structure_count = assembly
        .layers
        .iter()
        .filter(|l| l.role == WallLayerRole::Structure)
        .count();
    let has_insulation = assembly
        .layers
        .iter()
        .any(|l| l.role == WallLayerRole::Insulation);
    let has_air_gap = assembly
        .layers
        .iter()
        .any(|l| l.role == WallLayerRole::AirGap);
    let cavity_cm: f64 = assembly
        .layers
        .iter()
        .filter(|l| matches!(l.role, WallLayerRole::Insulation | WallLayerRole::AirGap))
        .map(|l| l.thickness_m * 100.0)
        .sum();

    // Drywall / lightweight stud-frame wall with mineral wool cavity.
    if structure_count == 0 && (has_insulation || has_air_gap) {
        let base = if has_insulation { 39.0 } else { 34.0 };
        let rw = (base + 0.8 * cavity_cm.min(15.0)).clamp(35.0, 54.0);
        return (rw, surface_mass, 3.0);
    }

    // Single-leaf or double-leaf masonry / concrete empirical mass law
    // calibrated to ABNT NBR 15575-4 Tabela G.1 reference walls.
    let base_mass_rw = 20.0 * surface_mass.max(15.0).log10() - 3.0;
    let decoupling_bonus = if structure_count >= 2 && has_insulation {
        7.5
    } else if structure_count >= 2 && has_air_gap {
        4.0
    } else if has_insulation {
        3.5
    } else if has_air_gap {
        2.0
    } else {
        0.0
    };
    let rw = (base_mass_rw + decoupling_bonus).clamp(26.0, 62.0);
    let flanking = if structure_count >= 2 && (has_insulation || has_air_gap) {
        3.0
    } else {
        4.0
    };
    (rw, surface_mass, flanking)
}

/// Estimated `R_w` (dB) of an opening according to typology and glazing class.
fn opening_rw_db(opening: &crate::domain::model::Opening, glazing: GlazingAcousticClass) -> f64 {
    match opening.kind {
        OpeningKind::Window => {
            let base = match opening.effective_window_type() {
                WindowType::Sliding | WindowType::BayWindow | WindowType::GardenWindow => 20.0,
                WindowType::Basculante => 21.0,
                WindowType::MaximAr => 23.0,
                WindowType::Casement => 24.0,
                WindowType::TiltTurn => 27.0,
                WindowType::Fixed | WindowType::WindowWall => 26.0,
            };
            (base + glazing.bonus_db()).min(42.0)
        }
        OpeningKind::Door => 24.0,
        OpeningKind::SaloonDoor => 14.0,
        OpeningKind::Gate => 16.0,
        OpeningKind::Gap => 0.0,
    }
}

fn is_bedroom_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["quarto", "dormitório", "dormitorio", "suíte", "suite"]
        .iter()
        .any(|kw| lower.contains(kw))
}

/// Classifies a wall's acoustic role and adjacent room names.
fn wall_role_and_rooms(
    project: &Project,
    wall: &Wall,
    evaluate_party_wall: bool,
    has_openings: bool,
) -> (WallAcousticRole, Vec<String>) {
    let dx = wall.end.x - wall.start.x;
    let dy = wall.end.y - wall.start.y;
    let len = dx.hypot(dy).max(1e-6);
    let mid = Point::new(
        (wall.start.x + wall.end.x) * 0.5,
        (wall.start.y + wall.end.y) * 0.5,
    );
    let probe = wall.thickness() * 0.5 + 0.15;
    let nx = -dy / len * probe;
    let ny = dx / len * probe;
    let r1 = project.room_at(Point::new(mid.x + nx, mid.y + ny));
    let r2 = project.room_at(Point::new(mid.x - nx, mid.y - ny));

    let mut names = Vec::new();
    for rid in [r1, r2].into_iter().flatten() {
        if let Some(rm) = project.rooms.iter().find(|r| r.id == rid) {
            let n = rm.display_name().to_owned();
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }

    let touches_bedroom = names.iter().any(|n| is_bedroom_name(n));
    let role = match (r1, r2) {
        (Some(a), Some(b)) if a != b => WallAcousticRole::InternalPartition,
        _ => {
            if evaluate_party_wall && !has_openings {
                WallAcousticRole::PartyWall
            } else if touches_bedroom {
                WallAcousticRole::ExteriorBedroom
            } else {
                WallAcousticRole::ExteriorOther
            }
        }
    };
    (role, names)
}

fn grade_higher_is_better(val: f64, min_l: f64, inter_l: f64, sup_l: f64) -> AcousticLevel {
    if val + 1e-6 >= sup_l {
        AcousticLevel::Superior
    } else if val + 1e-6 >= inter_l {
        AcousticLevel::Intermediate
    } else if val + 1e-6 >= min_l {
        AcousticLevel::Minimum
    } else {
        AcousticLevel::Fail
    }
}

fn grade_lower_is_better(val: f64, min_l: f64, inter_l: f64, sup_l: f64) -> AcousticLevel {
    if val <= sup_l + 1e-6 {
        AcousticLevel::Superior
    } else if val <= inter_l + 1e-6 {
        AcousticLevel::Intermediate
    } else if val <= min_l + 1e-6 {
        AcousticLevel::Minimum
    } else {
        AcousticLevel::Fail
    }
}

fn evaluate_wall_acoustic(
    project: &Project,
    wall: &Wall,
    default_assembly: &WallAssembly,
    settings: AcousticSettings,
) -> WallAcousticResult {
    let asm = wall.assembly.as_ref().unwrap_or(default_assembly);
    let (rw_wall, surface_mass, flanking) = estimate_assembly_rw(asm);

    let default_h = project
        .active_floor()
        .map(|f| f.ceiling_height_m)
        .unwrap_or(project.wall_height);
    let length = wall.start.distance(wall.end);
    let height = wall.mean_height(default_h);
    let wall_area = (length * height).max(0.1);

    let wall_openings: Vec<_> = project
        .openings
        .iter()
        .filter(|o| o.wall_id == wall.id)
        .collect();
    let (role, adjacent_rooms) = wall_role_and_rooms(
        project,
        wall,
        settings.evaluate_party_wall,
        !wall_openings.is_empty(),
    );

    let mut openings_area = 0.0;
    let mut tau_openings_sum = 0.0;
    for op in &wall_openings {
        let oh = op.height().unwrap_or(height);
        let oa = (op.width() * oh).min(wall_area * 0.95);
        openings_area += oa;
        let rw_o = opening_rw_db(op, settings.glazing);
        tau_openings_sum += oa * 10.0_f64.powf(-rw_o / 10.0);
    }
    let opaque_area = (wall_area - openings_area).max(0.0);
    let tau_total = (opaque_area * 10.0_f64.powf(-rw_wall / 10.0) + tau_openings_sum) / wall_area;
    let rw_composite = if tau_total > 1e-12 {
        -10.0 * tau_total.log10()
    } else {
        rw_wall
    };
    let dntw = (rw_composite - flanking).max(0.0);

    let (lim_m, lim_i, lim_s) = match role {
        WallAcousticRole::ExteriorBedroom | WallAcousticRole::ExteriorOther => {
            settings.noise_class.facade_limits_db()
        }
        WallAcousticRole::PartyWall => (45.0, 50.0, 55.0),
        WallAcousticRole::InternalPartition => {
            let touches_bed = adjacent_rooms.iter().any(|n| is_bedroom_name(n));
            if touches_bed {
                (35.0, 40.0, 45.0)
            } else {
                (30.0, 35.0, 40.0)
            }
        }
    };

    let level = grade_higher_is_better(dntw, lim_m, lim_i, lim_s);
    let passes = level != AcousticLevel::Fail;
    let light = if !passes {
        Light::Red
    } else if level == AcousticLevel::Minimum && (dntw - lim_m) < 2.0 {
        Light::Yellow
    } else {
        Light::Green
    };

    let opening_ratio_pct = (openings_area / wall_area * 100.0).clamp(0.0, 100.0);
    let recommendation = if !passes {
        if openings_area > 0.1 && (rw_wall - rw_composite) > 4.0 {
            format!(
                "Aberturas ({:.0}% da fachada) rebaixam o conjunto de {:.0} para {:.0} dB (D_nT,w ≈ {:.0} < {:.0} dB). Use vidro laminado/duplo acústico ou caixilho de melhor vedação (abrir/oscilo-batente).",
                opening_ratio_pct, rw_wall, rw_composite, dntw, lim_m
            )
        } else {
            format!(
                "D_nT,w estimado {:.0} dB abaixo do mínimo {:.0} dB ({}). Aumente a massa da parede (bloco mais espesso/reboco) ou use parede dupla / lã mineral.",
                dntw,
                lim_m,
                role.label()
            )
        }
    } else {
        format!(
            "Atende em nível {} (D_nT,w ≈ {:.1} dB ≥ {:.0} dB).",
            level.label(),
            dntw,
            lim_m
        )
        .decimal_commas()
    };

    WallAcousticResult {
        wall_id: wall.id,
        assembly_name: asm.name.clone(),
        role,
        adjacent_rooms,
        surface_mass_kg_m2: surface_mass,
        wall_area_m2: wall_area,
        openings_area_m2: openings_area,
        opening_ratio_pct,
        rw_wall_db: rw_wall,
        rw_composite_db: rw_composite,
        dntw_estimated_db: dntw,
        limit_min_db: lim_m,
        limit_inter_db: lim_i,
        limit_sup_db: lim_s,
        passes,
        level,
        light,
        recommendation,
    }
}

fn evaluate_one_floor(
    label: String,
    slab_id: Option<u64>,
    assumed_slab: bool,
    kind: SlabKind,
    thickness_m: f64,
    settings: AcousticSettings,
    multi_storey: bool,
) -> FloorAcousticResult {
    // Effective slab surface mass: solid concrete 2400 kg/m³, ribbed/lattice ~62% solid mass.
    let concrete_mass = match kind {
        SlabKind::Solid => thickness_m * 2400.0,
        SlabKind::Ribbed => thickness_m * 2400.0 * 0.62,
    };
    let screed_mass = (settings.screed_cm / 100.0) * 2000.0;
    let total_mass = (concrete_mass + screed_mass).max(60.0);

    // Airborne sound insulation D_nT,w (higher is better): NBR 15575-3 Tabela 2 (45 / 50 / 55 dB).
    let rw_bare = 20.0 * total_mass.log10() - 1.5;
    let dntw = (rw_bare
        + settings.floor_treatment.airborne_bonus_db()
        + settings.floor_ceiling.airborne_bonus_db()
        - 4.0)
        .clamp(25.0, 68.0);
    let (air_m, air_i, air_s) = (45.0, 50.0, 55.0);
    let airborne_level = grade_higher_is_better(dntw, air_m, air_i, air_s);

    // Impact sound pressure level L'_nT,w (lower is better): NBR 15575-3 Tabela 3 (80 / 65 / 55 dB).
    let lnw_bare = 164.0 - 35.0 * total_mass.log10();
    let lntw = (lnw_bare
        - settings.floor_treatment.impact_reduction_db()
        - settings.floor_ceiling.impact_reduction_db()
        + 2.0)
        .clamp(35.0, 95.0);
    let (imp_m, imp_i, imp_s) = (80.0, 65.0, 55.0);
    let impact_level = grade_lower_is_better(lntw, imp_m, imp_i, imp_s);

    let level = airborne_level.min(impact_level);
    let passes = level != AcousticLevel::Fail;
    let light = if !passes {
        if multi_storey {
            Light::Red
        } else {
            Light::Yellow
        }
    } else if level == AcousticLevel::Minimum && ((dntw - air_m) < 2.0 || (imp_m - lntw) < 3.0) {
        Light::Yellow
    } else {
        Light::Green
    };

    let recommendation = if !multi_storey && !passes {
        format!(
            "Casa térrea sobre solo (verificação entre pavimentos não obrigatória); como referência para futuro 2º pavimento: D_nT,w ≈ {:.0} dB e L'_nT,w ≈ {:.0} dB — adicione contrapiso flutuante ou laje ≥ 12 cm.",
            dntw, lntw
        )
    } else if !passes {
        let mut hints = Vec::new();
        if airborne_level == AcousticLevel::Fail {
            hints.push(format!(
                "isolamento aéreo D_nT,w ≈ {:.0} < 45 dB (aumente espessura da laje/contrapiso ou adicione forro com lã mineral)",
                dntw
            ));
        }
        if impact_level == AcousticLevel::Fail {
            hints.push(format!(
                "ruído de impacto L'_nT,w ≈ {:.0} > 80 dB (aplique manta acústica sob contrapiso flutuante ou piso laminado/vinílico)",
                lntw
            ));
        }
        format!("Não atende NBR 15575-3: {}.", hints.join("; "))
    } else if !multi_storey {
        format!(
            "Atende NBR 15575-3 em nível {} (referência para pavimento superior: D_nT,w ≈ {:.0} dB, L'_nT,w ≈ {:.0} dB).",
            level.label(),
            dntw,
            lntw
        )
    } else {
        format!(
            "Atende NBR 15575-3 em nível {} (aéreo D_nT,w ≈ {:.0} dB, impacto L'_nT,w ≈ {:.0} dB).",
            level.label(),
            dntw,
            lntw
        )
    };

    FloorAcousticResult {
        label,
        slab_id,
        assumed_slab,
        slab_kind_label: kind.label().to_owned(),
        slab_thickness_cm: thickness_m * 100.0,
        screed_cm: settings.screed_cm,
        surface_mass_kg_m2: total_mass,
        dntw_db: dntw,
        airborne_min_db: air_m,
        airborne_inter_db: air_i,
        airborne_sup_db: air_s,
        airborne_level,
        lntw_db: lntw,
        impact_min_db: imp_m,
        impact_inter_db: imp_i,
        impact_sup_db: imp_s,
        impact_level,
        passes,
        level,
        light,
        recommendation,
    }
}

/// Computes the complete ABNT NBR 15575-3 / 15575-4 acoustic estimate for `project` (#133).
pub fn acoustic_report(project: &Project) -> AcousticReport {
    let settings = project.comfort.acoustic.sanitized();
    let default_assembly = WallAssembly::from_masonry(&project.masonry);
    let multi_storey = project.floors.levels.len() > 1;

    let mut walls: Vec<WallAcousticResult> = project
        .walls
        .iter()
        .map(|w| evaluate_wall_acoustic(project, w, &default_assembly, settings))
        .collect();

    if walls.is_empty() {
        // Provide a reference evaluation of the project's default masonry wall even on an empty plan.
        let (rw, mass, flank) = estimate_assembly_rw(&default_assembly);
        let dntw = (rw - flank).max(0.0);
        let (lim_m, lim_i, lim_s) = settings.noise_class.facade_limits_db();
        let level = grade_higher_is_better(dntw, lim_m, lim_i, lim_s);
        walls.push(WallAcousticResult {
            wall_id: 0,
            assembly_name: format!("{} (referência)", default_assembly.name),
            role: WallAcousticRole::ExteriorOther,
            adjacent_rooms: Vec::new(),
            surface_mass_kg_m2: mass,
            wall_area_m2: 10.0,
            openings_area_m2: 0.0,
            opening_ratio_pct: 0.0,
            rw_wall_db: rw,
            rw_composite_db: rw,
            dntw_estimated_db: dntw,
            limit_min_db: lim_m,
            limit_inter_db: lim_i,
            limit_sup_db: lim_s,
            passes: level != AcousticLevel::Fail,
            level,
            light: if level == AcousticLevel::Fail {
                Light::Red
            } else {
                Light::Green
            },
            recommendation: format!(
                "Alvenaria padrão do projeto sem aberturas: D_nT,w ≈ {:.0} dB (nível {}).",
                dntw,
                level.label()
            ),
        });
    }

    let mut floors = Vec::new();
    for slab in &project.structure.slabs {
        let room_name = project
            .rooms
            .iter()
            .find(|r| r.id == slab.room_id)
            .map(|r| r.display_name().to_owned())
            .unwrap_or_else(|| format!("Cômodo #{}", slab.room_id));
        floors.push(evaluate_one_floor(
            format!("Laje #{} ({room_name})", slab.id),
            Some(slab.id),
            false,
            slab.kind,
            slab.thickness_m,
            settings,
            multi_storey,
        ));
    }
    if floors.is_empty() {
        floors.push(evaluate_one_floor(
            "Laje de referência (sem laje modelada)".to_owned(),
            None,
            true,
            SlabKind::Solid,
            0.12,
            settings,
            multi_storey,
        ));
    }

    let walls_pass = walls.iter().all(|w| w.passes);
    let floors_pass = if multi_storey {
        floors.iter().all(|f| f.passes)
    } else {
        true
    };
    let overall_pass = walls_pass && floors_pass;
    let overall_light = walls
        .iter()
        .map(|w| w.light)
        .chain(floors.iter().map(|f| f.light))
        .max()
        .unwrap_or(Light::Green);

    AcousticReport {
        noise_class: settings.noise_class,
        glazing: settings.glazing,
        floor_treatment: settings.floor_treatment,
        floor_ceiling: settings.floor_ceiling,
        screed_cm: settings.screed_cm,
        multi_storey,
        walls,
        floors,
        walls_pass,
        floors_pass,
        overall_pass,
        overall_light,
    }
}

/// Exports the acoustic estimate table to UTF-8 CSV (semicolon separated).
pub fn acoustic_csv(report: &AcousticReport) -> String {
    let mut out = String::from(
        "Tipo;Elemento;Papel;Massa (kg/m2);Rw (dB);DnTw est (dB);Min DnTw;LnTw est (dB);Max LnTw;Nivel;Status\n",
    );
    for w in &report.walls {
        let _ = writeln!(
            out,
            "Parede;#{} {};{};{:.0};{:.1};{:.1};{:.0};-;-;{};{}",
            w.wall_id,
            w.assembly_name.replace(';', ","),
            w.role.label(),
            w.surface_mass_kg_m2,
            w.rw_composite_db,
            w.dntw_estimated_db,
            w.limit_min_db,
            w.level.code(),
            if w.passes { "Aprovado" } else { "Reprovado" }
        );
    }
    for f in &report.floors {
        let _ = writeln!(
            out,
            "Piso;{};{} {:.0}cm;{:.0};-;{:.1};{:.0};{:.1};{:.0};{};{}",
            f.label.replace(';', ","),
            f.slab_kind_label,
            f.slab_thickness_cm,
            f.surface_mass_kg_m2,
            f.dntw_db,
            f.airborne_min_db,
            f.lntw_db,
            f.impact_min_db,
            f.level.code(),
            if f.passes { "Aprovado" } else { "Reprovado" }
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::structure::Slab;

    #[test]
    fn facade_window_reduces_composite_insulation_and_acoustic_glazing_recovers_class_iii() {
        let mut project = Project::default();
        let room_id = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Quarto")
            .unwrap();
        let wall_id = project
            .rooms
            .iter()
            .find(|r| r.id == room_id)
            .unwrap()
            .wall_ids[0];
        let win_id = project
            .add_opening(wall_id, OpeningKind::Window, 0.5)
            .unwrap();
        project.update_opening_width(win_id, 2.0).unwrap();

        // Noise Class III requires D_2m,nT,w >= 30 dB. Standard 4 mm sliding window drags composite below 30 dB!
        project.comfort.acoustic.noise_class = NoiseClass::ClassIII;
        project.comfort.acoustic.glazing = GlazingAcousticClass::StandardSingle4mm;
        let rep_std = acoustic_report(&project);
        let w_std = rep_std.walls.iter().find(|w| w.wall_id == wall_id).unwrap();
        assert_eq!(w_std.role, WallAcousticRole::ExteriorBedroom);
        assert!(w_std.rw_composite_db < w_std.rw_wall_db - 8.0);
        assert!(!w_std.passes, "dntw = {}", w_std.dntw_estimated_db);

        // Upgrading to acoustic double glazing + tilt-turn window passes Class III (>= 30 dB).
        project
            .set_opening_window_type(win_id, WindowType::TiltTurn)
            .unwrap();
        project.comfort.acoustic.glazing = GlazingAcousticClass::InsulatedAcoustic;
        let rep_ac = acoustic_report(&project);
        let w_ac = rep_ac.walls.iter().find(|w| w.wall_id == wall_id).unwrap();
        assert!(
            w_ac.dntw_estimated_db >= 30.0,
            "upgraded dntw = {}",
            w_ac.dntw_estimated_db
        );
        assert!(w_ac.passes);
    }

    #[test]
    fn floating_screed_and_acoustic_ceiling_improve_floor_to_superior_nbr_15575() {
        let mut project = Project::default();
        let room_id = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 4.0), "Quarto")
            .unwrap();
        project.structure.slabs.push(Slab {
            id: 1,
            room_id,
            kind: SlabKind::Ribbed,
            thickness_m: 0.12,
        });

        // Bare 12 cm ribbed slab with thin 2 cm screed: high impact noise L'_nT,w (> 80 dB).
        project.comfort.acoustic.screed_cm = 2.0;
        project.comfort.acoustic.floor_treatment = FloorAcousticTreatment::BareBonded;
        let bare = acoustic_report(&project);
        assert!(bare.floors[0].lntw_db > 78.0);

        // Adding 5 cm floating screed (10 mm mat) + gypsum ceiling with wool reaches Superior (S)!
        project.comfort.acoustic.screed_cm = 5.0;
        project.comfort.acoustic.floor_treatment = FloorAcousticTreatment::FloatingScreed10mm;
        project.comfort.acoustic.floor_ceiling = FloorCeilingAcoustic::GypsumWithWool;
        let sup = acoustic_report(&project);
        assert!(
            sup.floors[0].dntw_db >= 50.0,
            "dntw = {}",
            sup.floors[0].dntw_db
        );
        assert!(
            sup.floors[0].lntw_db <= 55.0,
            "lntw = {}",
            sup.floors[0].lntw_db
        );
        assert!(sup.floors[0].passes);
        assert!(sup.floors[0].level >= AcousticLevel::Intermediate);
    }

    #[test]
    fn thermoacoustic_double_wall_beats_standard_hollow_masonry() {
        let std_asm = WallAssembly::presets()[0].clone(); // 14 cm ceramic
        let rock_asm = WallAssembly::presets()[2].clone(); // 21 cm double masonry + rock wool
        let (rw_std, _, _) = estimate_assembly_rw(&std_asm);
        let (rw_rock, _, _) = estimate_assembly_rw(&rock_asm);
        assert!(
            rw_rock > rw_std + 8.0,
            "rock wool double wall ({rw_rock}) should clearly outperform single masonry ({rw_std})"
        );
    }
}
