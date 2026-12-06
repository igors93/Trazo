//! The plumbing equipment placed in the model (T-39): valves, pumps,
//! reservoirs, water meters and the boxes of the gravity systems.
//!
//! The pipes are [`Run`](crate::domain::runs::Run)s; the equipment sits on
//! them, at their ends or on their nodes, and gives the connected network
//! what geometry alone cannot say: where the water comes from (a reservoir,
//! a meter, a pump), where the sewage and the rain go (an inspection or a
//! rain box), and which valves isolate and protect each line. The fittings
//! (elbows, tees, reducers) are never stored: [`super::connectivity`] derives
//! them from the pipes, so they cannot disagree with the drawing.

use serde::{Deserialize, Serialize};

use crate::domain::conduits::PlanMark;
use crate::domain::geometry::Point;
use crate::domain::model::Project;

/// Largest coordinate accepted for a piece of equipment, m.
const COORD_LIMIT_M: f64 = 10_000.0;
/// Elevations accepted, m above the storey's floor (buried boxes go below).
const Z_RANGE_M: (f64, f64) = (-10.0, 60.0);

/// The hydraulic system a pipe or a piece of equipment belongs to, read
/// from the run's free `system` name ("Água fria", "AF", "Esgoto"…).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemClass {
    /// Água fria (pressurised, drinking water).
    Cold,
    /// Água quente.
    Hot,
    /// Esgoto sanitário (gravity).
    Sewage,
    /// Ventilação do esgoto.
    Vent,
    /// Águas pluviais (gravity).
    Rain,
    /// Combate a incêndio (hidrantes).
    Fire,
    /// Gás.
    Gas,
    /// Anything Trazo cannot place.
    Other,
}

impl SystemClass {
    pub const ALL: [SystemClass; 8] = [
        SystemClass::Cold,
        SystemClass::Hot,
        SystemClass::Sewage,
        SystemClass::Vent,
        SystemClass::Rain,
        SystemClass::Fire,
        SystemClass::Gas,
        SystemClass::Other,
    ];

    /// Classifies a run's system name; empty names are cold water, the
    /// usual default of a pipe drawn without one.
    pub fn of(system: &str) -> Self {
        let s = system.trim().to_lowercase();
        if s.is_empty() || s == "hidráulica" || s == "hidraulica" {
            return Self::Cold;
        }
        let has = |needle: &str| s.contains(needle);
        if has("incênd") || has("incend") || has("hidrante") || has("sprinkler") || s == "in" {
            Self::Fire
        } else if has("quente") || s == "aq" {
            Self::Hot
        } else if has("ventila") || s == "ve" || s == "tv" {
            Self::Vent
        } else if has("esgoto") || has("sanit") || s == "es" || s == "eg" {
            Self::Sewage
        } else if has("pluvi") || has("chuva") || s == "ap" {
            Self::Rain
        } else if has("gás") || has("gas") || has("glp") {
            Self::Gas
        } else if has("fria") || has("água") || has("agua") || has("potáv") || s == "af" {
            Self::Cold
        } else {
            Self::Other
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cold => "Água fria",
            Self::Hot => "Água quente",
            Self::Sewage => "Esgoto",
            Self::Vent => "Ventilação",
            Self::Rain => "Águas pluviais",
            Self::Fire => "Incêndio",
            Self::Gas => "Gás",
            Self::Other => "Outro",
        }
    }

    /// The name tools and files use.
    pub fn key(self) -> &'static str {
        match self {
            Self::Cold => "agua_fria",
            Self::Hot => "agua_quente",
            Self::Sewage => "esgoto",
            Self::Vent => "ventilacao",
            Self::Rain => "pluvial",
            Self::Fire => "incendio",
            Self::Gas => "gas",
            Self::Other => "outro",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        let key = raw.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|s| s.key() == key)
            .or_else(|| (!key.is_empty()).then(|| Self::of(&key)))
            .filter(|s| *s != Self::Other)
    }

    /// Gravity lines: they need a fall and an outfall, never a source.
    pub fn is_gravity(self) -> bool {
        matches!(self, Self::Sewage | Self::Rain)
    }

    /// Pressurised water lines: they need a source.
    pub fn is_pressurised(self) -> bool {
        matches!(self, Self::Cold | Self::Hot | Self::Fire)
    }

    /// Whether pipes of the two systems may share a node. Sewage takes its
    /// vents; every other meeting of two systems is a cross-connection
    /// (drinking water touching sewage or rain is a contamination path, NBR
    /// 5626 §5.4: *conexão cruzada*).
    pub fn may_join(self, other: Self) -> bool {
        self == other
            || matches!(
                (self, other),
                (Self::Sewage, Self::Vent) | (Self::Vent, Self::Sewage)
            )
    }

    /// Plan and 3D ink.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Cold => [21, 101, 192],
            Self::Hot => [216, 67, 21],
            Self::Sewage => [109, 76, 65],
            Self::Vent => [141, 110, 99],
            Self::Rain => [0, 137, 123],
            Self::Fire => [198, 40, 40],
            Self::Gas => [249, 168, 37],
            Self::Other => [96, 125, 139],
        }
    }

    pub fn hex(self) -> String {
        let [r, g, b] = self.rgb();
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

/// What a piece of equipment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EquipmentKind {
    /// Registro de gaveta: isolates a line, fully open in use.
    GateValve,
    /// Registro de pressão: regulates the shower.
    GlobeValve,
    /// Registro de esfera.
    BallValve,
    /// Válvula de retenção: lets the water run one way only.
    CheckValve,
    /// Válvula de pé com crivo, at the suction of a pump.
    FootValve,
    /// Torneira de boia, filling a reservoir.
    FloatValve,
    /// Hidrômetro: the utility's meter, where the street water comes in.
    WaterMeter,
    /// Bomba de recalque: lifts the water from the lower to the upper reservoir.
    SupplyPump,
    /// Pressurizador: raises the pressure of a line.
    BoosterPump,
    /// Bomba de incêndio (IT-22).
    FirePump,
    /// Reservatório superior (caixa-d'água).
    UpperTank,
    /// Reservatório inferior (cisterna).
    LowerTank,
    /// Registro de recalque do Corpo de Bombeiros (hidrante de passeio).
    FireConnection,
    /// Caixa de inspeção.
    InspectionBox,
    /// Caixa de gordura.
    GreaseTrap,
    /// Caixa sifonada.
    FloorTrap,
    /// Caixa de areia / caixa pluvial.
    RainBox,
}

impl EquipmentKind {
    pub const ALL: [EquipmentKind; 17] = [
        EquipmentKind::GateValve,
        EquipmentKind::GlobeValve,
        EquipmentKind::BallValve,
        EquipmentKind::CheckValve,
        EquipmentKind::FootValve,
        EquipmentKind::FloatValve,
        EquipmentKind::WaterMeter,
        EquipmentKind::SupplyPump,
        EquipmentKind::BoosterPump,
        EquipmentKind::FirePump,
        EquipmentKind::UpperTank,
        EquipmentKind::LowerTank,
        EquipmentKind::FireConnection,
        EquipmentKind::InspectionBox,
        EquipmentKind::GreaseTrap,
        EquipmentKind::FloorTrap,
        EquipmentKind::RainBox,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::GateValve => "Registro de gaveta",
            Self::GlobeValve => "Registro de pressão",
            Self::BallValve => "Registro de esfera",
            Self::CheckValve => "Válvula de retenção",
            Self::FootValve => "Válvula de pé com crivo",
            Self::FloatValve => "Torneira de boia",
            Self::WaterMeter => "Hidrômetro",
            Self::SupplyPump => "Bomba de recalque",
            Self::BoosterPump => "Pressurizador",
            Self::FirePump => "Bomba de incêndio",
            Self::UpperTank => "Reservatório superior",
            Self::LowerTank => "Reservatório inferior (cisterna)",
            Self::FireConnection => "Registro de recalque (bombeiros)",
            Self::InspectionBox => "Caixa de inspeção",
            Self::GreaseTrap => "Caixa de gordura",
            Self::FloorTrap => "Caixa sifonada",
            Self::RainBox => "Caixa de areia (pluvial)",
        }
    }

    /// The name tools and files use.
    pub fn key(self) -> &'static str {
        match self {
            Self::GateValve => "registro_gaveta",
            Self::GlobeValve => "registro_pressao",
            Self::BallValve => "registro_esfera",
            Self::CheckValve => "valvula_retencao",
            Self::FootValve => "valvula_pe",
            Self::FloatValve => "torneira_boia",
            Self::WaterMeter => "hidrometro",
            Self::SupplyPump => "bomba_recalque",
            Self::BoosterPump => "pressurizador",
            Self::FirePump => "bomba_incendio",
            Self::UpperTank => "reservatorio_superior",
            Self::LowerTank => "reservatorio_inferior",
            Self::FireConnection => "registro_recalque",
            Self::InspectionBox => "caixa_inspecao",
            Self::GreaseTrap => "caixa_gordura",
            Self::FloorTrap => "caixa_sifonada",
            Self::RainBox => "caixa_areia",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        let key = raw.trim().to_lowercase().replace([' ', '-'], "_");
        let alias = match key.as_str() {
            "gaveta" | "registro" => Some(Self::GateValve),
            "pressao" | "registro_de_pressao" => Some(Self::GlobeValve),
            "esfera" => Some(Self::BallValve),
            "retencao" | "valvula_de_retencao" => Some(Self::CheckValve),
            "pe" | "valvula_de_pe" | "crivo" => Some(Self::FootValve),
            "boia" => Some(Self::FloatValve),
            "medidor" => Some(Self::WaterMeter),
            "bomba" | "recalque" => Some(Self::SupplyPump),
            "booster" => Some(Self::BoosterPump),
            "caixa_dagua" | "caixa_d_agua" | "caixa_agua" | "superior" => Some(Self::UpperTank),
            "cisterna" | "inferior" => Some(Self::LowerTank),
            "hidrante_passeio" => Some(Self::FireConnection),
            "ci" => Some(Self::InspectionBox),
            "cg" => Some(Self::GreaseTrap),
            "cs" => Some(Self::FloorTrap),
            "ca" | "caixa_pluvial" => Some(Self::RainBox),
            _ => None,
        };
        alias.or_else(|| Self::ALL.into_iter().find(|k| k.key() == key))
    }

    /// The short tag drawn beside the symbol.
    pub fn tag(self) -> &'static str {
        match self {
            Self::GateValve => "RG",
            Self::GlobeValve => "RP",
            Self::BallValve => "RE",
            Self::CheckValve => "VR",
            Self::FootValve => "VP",
            Self::FloatValve => "TB",
            Self::WaterMeter => "HD",
            Self::SupplyPump => "BR",
            Self::BoosterPump => "PZ",
            Self::FirePump => "BI",
            Self::UpperTank => "RS",
            Self::LowerTank => "RI",
            Self::FireConnection => "RR",
            Self::InspectionBox => "CI",
            Self::GreaseTrap => "CG",
            Self::FloorTrap => "CS",
            Self::RainBox => "CA",
        }
    }

    pub fn is_valve(self) -> bool {
        matches!(
            self,
            Self::GateValve
                | Self::GlobeValve
                | Self::BallValve
                | Self::CheckValve
                | Self::FootValve
                | Self::FloatValve
        )
    }

    pub fn is_pump(self) -> bool {
        matches!(self, Self::SupplyPump | Self::BoosterPump | Self::FirePump)
    }

    pub fn is_tank(self) -> bool {
        matches!(self, Self::UpperTank | Self::LowerTank)
    }

    pub fn is_box(self) -> bool {
        matches!(
            self,
            Self::InspectionBox | Self::GreaseTrap | Self::FloorTrap | Self::RainBox
        )
    }

    /// The system a new piece of this kind joins when none is given.
    pub fn default_system(self) -> SystemClass {
        match self {
            Self::FirePump | Self::FireConnection => SystemClass::Fire,
            Self::InspectionBox | Self::GreaseTrap | Self::FloorTrap => SystemClass::Sewage,
            Self::RainBox => SystemClass::Rain,
            _ => SystemClass::Cold,
        }
    }

    /// The usual height of a new piece over the storey's floor, m.
    pub fn default_z_m(self, wall_height_m: f64) -> f64 {
        match self {
            Self::UpperTank => wall_height_m + 0.20,
            Self::LowerTank => -1.50,
            Self::InspectionBox | Self::GreaseTrap | Self::RainBox => -0.40,
            Self::FloorTrap => -0.15,
            Self::GlobeValve => 1.10,
            Self::GateValve | Self::BallValve => 1.80,
            Self::WaterMeter | Self::FireConnection => 0.40,
            Self::SupplyPump | Self::BoosterPump | Self::FirePump => 0.20,
            Self::CheckValve | Self::FootValve | Self::FloatValve => 0.50,
        }
    }

    /// Whether the system may be `class` (a box of the rain on a sewage
    /// line, a pump on a sewage line… are refused).
    pub fn accepts(self, class: SystemClass) -> bool {
        match self {
            Self::InspectionBox => matches!(class, SystemClass::Sewage | SystemClass::Rain),
            Self::GreaseTrap | Self::FloorTrap => class == SystemClass::Sewage,
            Self::RainBox => class == SystemClass::Rain,
            Self::FireConnection | Self::FirePump => class == SystemClass::Fire,
            Self::UpperTank | Self::LowerTank => {
                matches!(class, SystemClass::Cold | SystemClass::Fire)
            }
            Self::WaterMeter | Self::SupplyPump | Self::BoosterPump | Self::FloatValve => {
                class == SystemClass::Cold
            }
            Self::FootValve => matches!(class, SystemClass::Cold | SystemClass::Fire),
            Self::GateValve | Self::GlobeValve | Self::BallValve | Self::CheckValve => {
                matches!(
                    class,
                    SystemClass::Cold | SystemClass::Hot | SystemClass::Fire | SystemClass::Gas
                )
            }
        }
    }
}

/// One piece of plumbing equipment in the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlumbingEquipment {
    pub id: u64,
    pub kind: EquipmentKind,
    /// Plan position, m.
    pub at: Point,
    /// Elevation of its connection over the storey's floor, m (the base of
    /// a reservoir, the axis of a valve, the bottom of a buried box).
    pub z_m: f64,
    /// System it belongs to.
    pub system: SystemClass,
    /// Nominal size of its connection, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dn_mm: Option<f64>,
    /// Useful volume of a reservoir, L.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_l: Option<f64>,
    /// Height of a reservoir (water depth), m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
    /// Rated flow of a pump, L/s (from its catalogue curve).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_l_s: Option<f64>,
    /// Rated total head of a pump at that flow, m.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_m: Option<f64>,
    /// Name given by the person ("B1", "Caixa da cozinha").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

impl PlumbingEquipment {
    /// "RS-3 Reservatório superior" or the name the person gave.
    pub fn display_name(&self) -> String {
        if self.label.trim().is_empty() {
            format!("{}-{} {}", self.kind.tag(), self.id, self.kind.label())
        } else {
            self.label.clone()
        }
    }

    /// The short tag on the plan.
    pub fn tag(&self) -> String {
        if self.label.trim().is_empty() {
            format!("{}-{}", self.kind.tag(), self.id)
        } else {
            self.label.clone()
        }
    }

    /// Height of the water of a reservoir: given, or the cube-shaped tank of
    /// its volume (a 1 000 L tank is about 1 m tall).
    pub fn tank_height_m(&self) -> f64 {
        self.height_m.unwrap_or_else(|| {
            (self.volume_l.unwrap_or(1000.0).max(100.0) / 1000.0)
                .cbrt()
                .clamp(0.6, 4.0)
        })
    }

    /// Plan side of the symbol, m.
    pub fn plan_size_m(&self) -> f64 {
        if self.kind.is_tank() {
            (self.volume_l.unwrap_or(1000.0).max(100.0) / 1000.0 / self.tank_height_m())
                .sqrt()
                .clamp(0.6, 8.0)
        } else if self.kind.is_pump() {
            0.50
        } else if self.kind.is_box() {
            match self.kind {
                EquipmentKind::FloorTrap => 0.30,
                _ => 0.60,
            }
        } else {
            0.25
        }
    }

    /// Checks the values a person or an assistant may type.
    pub fn validate(&self) -> Result<(), String> {
        let name = self.kind.label();
        if !self.at.x.is_finite()
            || !self.at.y.is_finite()
            || self.at.x.abs() > COORD_LIMIT_M
            || self.at.y.abs() > COORD_LIMIT_M
        {
            return Err(format!("{name}: posição inválida."));
        }
        if !self.z_m.is_finite() || !(Z_RANGE_M.0..=Z_RANGE_M.1).contains(&self.z_m) {
            return Err(format!(
                "{name}: a elevação deve ficar entre {} e {} m.",
                Z_RANGE_M.0, Z_RANGE_M.1
            ));
        }
        if !self.kind.accepts(self.system) {
            return Err(format!(
                "{name} não pertence ao sistema {}.",
                self.system.label().to_lowercase()
            ));
        }
        let positive = |value: Option<f64>, what: &str, range: (f64, f64)| match value {
            Some(v) if !v.is_finite() || v < range.0 || v > range.1 => Err(format!(
                "{name}: {what} deve ficar entre {} e {}.",
                range.0, range.1
            )),
            _ => Ok(()),
        };
        positive(self.dn_mm, "o DN (mm)", (15.0, 400.0))?;
        positive(self.volume_l, "o volume (L)", (50.0, 1_000_000.0))?;
        positive(self.height_m, "a altura (m)", (0.2, 10.0))?;
        positive(self.flow_l_s, "a vazão (L/s)", (0.01, 200.0))?;
        positive(self.head_m, "a altura manométrica (m)", (0.5, 300.0))?;
        if self.volume_l.is_some() && !self.kind.is_tank() {
            return Err(format!("{name}: só reservatórios têm volume."));
        }
        if (self.flow_l_s.is_some() || self.head_m.is_some()) && !self.kind.is_pump() {
            return Err(format!("{name}: só bombas têm vazão e altura manométrica."));
        }
        if self.label.chars().count() > 40 {
            return Err(format!("{name}: o nome deve ter até 40 caracteres."));
        }
        Ok(())
    }
}

/// The values that may be changed on a piece of equipment; `None` keeps
/// the current value, `Some(None)` clears an optional one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EquipmentEdit {
    pub at: Option<Point>,
    pub z_m: Option<f64>,
    pub system: Option<SystemClass>,
    pub dn_mm: Option<Option<f64>>,
    pub volume_l: Option<Option<f64>>,
    pub height_m: Option<Option<f64>>,
    pub flow_l_s: Option<Option<f64>>,
    pub head_m: Option<Option<f64>>,
    pub label: Option<String>,
}

impl Project {
    /// Places a piece of plumbing equipment; returns its id.
    pub fn add_plumbing_equipment(
        &mut self,
        mut equipment: PlumbingEquipment,
    ) -> Result<u64, String> {
        equipment.label = equipment.label.trim().to_owned();
        equipment.validate()?;
        let id = self.id();
        equipment.id = id;
        self.plumbing.equipment.push(equipment);
        Ok(id)
    }

    /// Changes a piece of equipment; nothing changes when a value is refused.
    pub fn edit_plumbing_equipment(&mut self, id: u64, edit: EquipmentEdit) -> Result<(), String> {
        let current = self
            .plumbing
            .equipment
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("Equipamento hidráulico {id} não encontrado."))?;
        let mut next = current.clone();
        if let Some(at) = edit.at {
            next.at = at;
        }
        if let Some(z) = edit.z_m {
            next.z_m = z;
        }
        if let Some(system) = edit.system {
            next.system = system;
        }
        if let Some(dn) = edit.dn_mm {
            next.dn_mm = dn;
        }
        if let Some(volume) = edit.volume_l {
            next.volume_l = volume;
        }
        if let Some(height) = edit.height_m {
            next.height_m = height;
        }
        if let Some(flow) = edit.flow_l_s {
            next.flow_l_s = flow;
        }
        if let Some(head) = edit.head_m {
            next.head_m = head;
        }
        if let Some(label) = edit.label {
            next.label = label.trim().to_owned();
        }
        next.validate()?;
        if let Some(slot) = self.plumbing.equipment.iter_mut().find(|e| e.id == id) {
            *slot = next;
        }
        Ok(())
    }

    /// Removes a piece of equipment; `false` when there was none.
    pub fn remove_plumbing_equipment(&mut self, id: u64) -> bool {
        let before = self.plumbing.equipment.len();
        self.plumbing.equipment.retain(|e| e.id != id);
        self.plumbing.equipment.len() < before
    }

    /// The upper reservoir placed in the model that feeds the cold water,
    /// the largest when there are several.
    pub fn upper_reservoir(&self) -> Option<&PlumbingEquipment> {
        self.plumbing
            .equipment
            .iter()
            .filter(|e| e.kind == EquipmentKind::UpperTank && e.system == SystemClass::Cold)
            .max_by(|a, b| {
                a.volume_l
                    .unwrap_or(0.0)
                    .total_cmp(&b.volume_l.unwrap_or(0.0))
            })
    }
}

/// The direction of the pipe nearest to `at` (a valve is drawn along it),
/// horizontal when no pipe passes within half a metre.
fn pipe_direction_at(project: &Project, at: Point) -> Point {
    let mut best: Option<(f64, Point)> = None;
    for run in project
        .runs
        .iter()
        .filter(|r| r.kind == crate::domain::runs::RunKind::Pipe)
    {
        let d = crate::domain::geometry::distance_to_segment(at, run.start, run.end);
        let Some(dir) = run.end.minus(run.start).normalized() else {
            continue;
        };
        if d <= 0.5 && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, dir));
        }
    }
    best.map_or(Point::new(1.0, 0.0), |(_, dir)| dir)
}

/// The plan symbols of one piece of equipment, in plan metres: valves as
/// the bow tie of Brazilian plumbing drawings (with a bar for a check
/// valve), pumps as a circle with the impeller's triangle, reservoirs and
/// boxes as their outline, every one with its tag.
pub fn equipment_marks(project: &Project, equipment: &PlumbingEquipment) -> Vec<PlanMark> {
    let at = equipment.at;
    let half = equipment.plan_size_m() / 2.0;
    let mut marks = Vec::new();
    let line = |points: Vec<Point>, heavy: bool| PlanMark::Line {
        points,
        dashed: false,
        heavy,
    };
    let kind = equipment.kind;
    if kind.is_valve() || kind == EquipmentKind::WaterMeter {
        let dir = pipe_direction_at(project, at);
        let normal = Point::new(-dir.y, dir.x);
        let p = |u: f64, v: f64| at.translated(dir.scaled(u)).translated(normal.scaled(v));
        if kind == EquipmentKind::WaterMeter {
            marks.push(PlanMark::Circle {
                center: at,
                radius: half,
            });
            marks.push(line(vec![p(-half, 0.0), p(half, 0.0)], true));
        } else {
            // Bow tie: two triangles meeting at the centre.
            marks.push(line(
                vec![
                    p(-half, -half * 0.6),
                    p(half, half * 0.6),
                    p(half, -half * 0.6),
                    p(-half, half * 0.6),
                    p(-half, -half * 0.6),
                ],
                true,
            ));
            match kind {
                EquipmentKind::CheckValve => {
                    marks.push(line(vec![p(half, -half * 0.9), p(half, half * 0.9)], true));
                }
                EquipmentKind::GlobeValve => {
                    marks.push(PlanMark::Circle {
                        center: at,
                        radius: half * 0.25,
                    });
                }
                EquipmentKind::FootValve => {
                    marks.push(line(vec![p(-half, -half), p(-half, half)], false));
                }
                _ => {}
            }
        }
    } else if kind.is_pump() {
        marks.push(PlanMark::Circle {
            center: at,
            radius: half,
        });
        let r = half * 0.75;
        marks.push(line(
            vec![
                Point::new(at.x - r * 0.6, at.y - r * 0.7),
                Point::new(at.x + r, at.y),
                Point::new(at.x - r * 0.6, at.y + r * 0.7),
                Point::new(at.x - r * 0.6, at.y - r * 0.7),
            ],
            true,
        ));
    } else {
        // Reservoirs, boxes and the fire department connection: their outline.
        let corners = vec![
            Point::new(at.x - half, at.y - half),
            Point::new(at.x + half, at.y - half),
            Point::new(at.x + half, at.y + half),
            Point::new(at.x - half, at.y + half),
            Point::new(at.x - half, at.y - half),
        ];
        marks.push(PlanMark::Line {
            points: corners,
            dashed: kind == EquipmentKind::LowerTank,
            heavy: true,
        });
        if kind == EquipmentKind::FloorTrap {
            marks.push(PlanMark::Circle {
                center: at,
                radius: half * 0.6,
            });
        }
    }
    let text = match (kind.is_tank(), equipment.volume_l) {
        (true, Some(volume)) => format!("{} {:.0} L", equipment.tag(), volume),
        _ => equipment.tag(),
    };
    marks.push(PlanMark::Text {
        anchor: Point::new(at.x, at.y + half + 0.22),
        text,
    });
    marks
}

/// Every piece of equipment, grouped by the system whose ink draws it.
pub fn plumbing_equipment_marks(project: &Project) -> Vec<(SystemClass, Vec<PlanMark>)> {
    let mut by_system: Vec<(SystemClass, Vec<PlanMark>)> = Vec::new();
    for equipment in &project.plumbing.equipment {
        let marks = equipment_marks(project, equipment);
        match by_system.iter_mut().find(|(s, _)| *s == equipment.system) {
            Some((_, list)) => list.extend(marks),
            None => by_system.push((equipment.system, marks)),
        }
    }
    by_system
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tank(volume: f64) -> PlumbingEquipment {
        PlumbingEquipment {
            id: 0,
            kind: EquipmentKind::UpperTank,
            at: Point::new(2.0, 3.0),
            z_m: 3.0,
            system: SystemClass::Cold,
            dn_mm: Some(32.0),
            volume_l: Some(volume),
            height_m: None,
            flow_l_s: None,
            head_m: None,
            label: String::new(),
        }
    }

    #[test]
    fn system_names_are_classified_and_only_sewage_takes_its_vents() {
        assert_eq!(SystemClass::of("Água fria"), SystemClass::Cold);
        assert_eq!(SystemClass::of("AF"), SystemClass::Cold);
        assert_eq!(SystemClass::of(""), SystemClass::Cold);
        assert_eq!(SystemClass::of("Água quente"), SystemClass::Hot);
        assert_eq!(SystemClass::of("Esgoto"), SystemClass::Sewage);
        assert_eq!(SystemClass::of("Ventilação"), SystemClass::Vent);
        assert_eq!(SystemClass::of("Águas pluviais"), SystemClass::Rain);
        assert_eq!(
            SystemClass::of("Incêndio (Hidrantes IT-22)"),
            SystemClass::Fire
        );
        assert_eq!(SystemClass::of("Gás GLP"), SystemClass::Gas);
        assert!(SystemClass::Sewage.may_join(SystemClass::Vent));
        assert!(!SystemClass::Cold.may_join(SystemClass::Sewage));
        assert!(!SystemClass::Cold.may_join(SystemClass::Rain));
        assert!(!SystemClass::Cold.may_join(SystemClass::Hot));
    }

    #[test]
    fn equipment_is_validated_and_edited_as_one_change() {
        let mut project = Project::default();
        let id = project.add_plumbing_equipment(tank(1000.0)).unwrap();
        assert_eq!(project.upper_reservoir().map(|e| e.id), Some(id));
        // A pump has no volume; a box does not go on the drinking water.
        let mut bad = tank(1000.0);
        bad.kind = EquipmentKind::SupplyPump;
        assert!(project.add_plumbing_equipment(bad).is_err());
        let mut wrong_system = tank(1000.0);
        wrong_system.kind = EquipmentKind::InspectionBox;
        wrong_system.volume_l = None;
        assert!(project.add_plumbing_equipment(wrong_system).is_err());
        // A refused edit leaves the equipment as it was.
        let before = project.plumbing.equipment.clone();
        assert!(
            project
                .edit_plumbing_equipment(
                    id,
                    EquipmentEdit {
                        z_m: Some(f64::NAN),
                        ..EquipmentEdit::default()
                    }
                )
                .is_err()
        );
        assert_eq!(project.plumbing.equipment, before);
        project
            .edit_plumbing_equipment(
                id,
                EquipmentEdit {
                    volume_l: Some(Some(2000.0)),
                    label: Some("Caixa principal".to_owned()),
                    ..EquipmentEdit::default()
                },
            )
            .unwrap();
        assert_eq!(project.plumbing.equipment[0].volume_l, Some(2000.0));
        assert_eq!(
            project.plumbing.equipment[0].display_name(),
            "Caixa principal"
        );
        assert!(project.remove_plumbing_equipment(id));
        assert!(!project.remove_plumbing_equipment(id));
    }

    #[test]
    fn every_kind_has_a_symbol_and_a_tag_and_reads_back_from_its_key() {
        let project = Project::default();
        for kind in EquipmentKind::ALL {
            assert_eq!(EquipmentKind::from_key(kind.key()), Some(kind));
            let equipment = PlumbingEquipment {
                kind,
                system: kind.default_system(),
                volume_l: kind.is_tank().then_some(500.0),
                ..tank(500.0)
            };
            equipment.validate().unwrap();
            let marks = equipment_marks(&project, &equipment);
            assert!(marks.len() >= 2, "{kind:?}");
            assert!(
                marks.iter().any(
                    |m| matches!(m, PlanMark::Text { text, .. } if text.starts_with(kind.tag()))
                )
            );
        }
        assert_eq!(
            EquipmentKind::from_key("cisterna"),
            Some(EquipmentKind::LowerTank)
        );
    }

    #[test]
    fn equipment_survives_a_save_round_trip() {
        let mut project = Project::default();
        project.add_plumbing_equipment(tank(1500.0)).unwrap();
        let text = serde_json::to_string(&project.plumbing).unwrap();
        let back: crate::domain::plumbing::PlumbingSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.equipment, project.plumbing.equipment);
        // Old files without equipment still read.
        let old: crate::domain::plumbing::PlumbingSettings = serde_json::from_str("{}").unwrap();
        assert!(old.equipment.is_empty());
    }
}
