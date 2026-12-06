//! Editable distribution boards and the connections between equipment (T-40).
//!
//! Trazo sizes every circuit by itself (NBR 5410); the person may then edit
//! each board as on a real panel schedule: name it, give its size in DIN
//! modules, keep spare positions, add the surge protector, group circuits
//! under residual-current devices (DR), and, per circuit, write its
//! description, choose the breaker and its curve, or pin it to phases. The
//! edits are kept in [`ElectricalDesign`] and the load schedule applies them
//! ([`Project::complete_schedule`]), so the single-line diagram, the
//! shopping list and the checks all follow the edited board. A breaker
//! chosen by hand still has to protect its wire (`Ib ≤ In ≤ Iz`, §5.3.4.1):
//! the wire grows with it, and a breaker under the circuit's current is red.
//!
//! The connections name what the drawing cannot show: the feeder from one
//! board to another, the circuit that supplies a piece of equipment (a pump
//! of the plumbing model, an air conditioner…) with its power, and the
//! control wiring between equipment (a float switch to its pump). A pump
//! connected to a circuit adds its motor's apparent power to it.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::domain::distribution::selectivity::BreakerCurve;
use crate::domain::fixtures::FixtureKind;
use crate::domain::model::Project;

use super::{CircuitKind, LoadSchedule, trays};

/// Spare positions a board needs for `n` circuits (NBR 5410 §6.5.4.7,
/// Tabela 59): 2 up to 6, 3 up to 12, 4 up to 30, 15 % beyond.
pub fn required_reserves(n: usize) -> u32 {
    match n {
        0..=6 => 2,
        7..=12 => 3,
        13..=30 => 4,
        _ => (0.15 * n as f64).ceil() as u32,
    }
}

/// Commercial board sizes, DIN modules.
pub const BOARD_SIZES: [u32; 15] = [6, 8, 12, 16, 18, 24, 28, 32, 36, 44, 48, 56, 64, 72, 96];
/// Motor efficiency and power factor assumed for a pump's apparent power.
pub const MOTOR_EFFICIENCY: f64 = 0.80;
pub const MOTOR_POWER_FACTOR: f64 = 0.80;

/// A group of circuits behind one residual-current device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RcdGroup {
    /// "DR1"…
    pub name: String,
    /// Rated current, A.
    pub rating_a: f64,
    /// Rated residual current, mA (30 for protection of people).
    pub sensitivity_ma: f64,
    /// 2 or 4 poles.
    pub poles: u8,
    pub circuits: Vec<u32>,
}

/// What the person set on one board.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardConfig {
    /// The board's fixture (`FixtureKind::Panel`).
    pub panel_id: u64,
    /// Its name on the drawings ("QDG", "QD Área gourmet"); empty keeps Trazo's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Size in DIN modules; `None` lets Trazo recommend one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modules: Option<u32>,
    /// Spare positions; `None` keeps the least of Tabela 59.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserves: Option<u32>,
    /// A surge protector (DPS) in this board.
    #[serde(default)]
    pub dps: bool,
    /// Residual-current devices shared by circuits; empty means one DR per
    /// circuit that needs it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rcd_groups: Vec<RcdGroup>,
}

/// What the person set on one circuit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CircuitEdit {
    pub number: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Breaker chosen by hand, A.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaker_a: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<BreakerCurve>,
    /// Phases pinned by hand (0 = A, 1 = B, 2 = C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phases: Option<Vec<u8>>,
}

/// What a connection is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// Feeder from one board to another (*alimentador*).
    Feeder,
    /// A circuit supplying a piece of equipment.
    Supply,
    /// Control or signal wiring between equipment (*comando*).
    Control,
}

impl LinkKind {
    pub const ALL: [LinkKind; 3] = [LinkKind::Feeder, LinkKind::Supply, LinkKind::Control];

    pub fn label(self) -> &'static str {
        match self {
            Self::Feeder => "Alimentador",
            Self::Supply => "Alimentação de equipamento",
            Self::Control => "Comando",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Feeder => "alimentador",
            Self::Supply => "equipamento",
            Self::Control => "comando",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        let key = raw.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|k| k.key() == key)
            .or(match key.as_str() {
                "alimentacao" | "circuito" => Some(Self::Supply),
                "sinal" | "controle" => Some(Self::Control),
                _ => None,
            })
    }
}

/// A connection between two elements of the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ElectricalLink {
    pub id: u64,
    pub kind: LinkKind,
    /// Upstream element: a board, or the commanding device.
    pub from: u64,
    /// Downstream element: a board, a device or a piece of plumbing equipment.
    pub to: u64,
    /// The circuit that supplies the equipment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit: Option<u32>,
    /// Apparent power of the equipment, VA; a pump without it takes its motor's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_va: Option<f64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

/// The editable electrical design kept with the project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ElectricalDesign {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards: Vec<BoardConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub circuits: Vec<CircuitEdit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<ElectricalLink>,
}

impl ElectricalDesign {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn board(&self, panel_id: u64) -> Option<&BoardConfig> {
        self.boards.iter().find(|b| b.panel_id == panel_id)
    }

    pub fn circuit(&self, number: u32) -> Option<&CircuitEdit> {
        self.circuits.iter().find(|c| c.number == number)
    }
}

/// Apparent power of a motor of `cv` horsepower, VA, at the assumed
/// efficiency and power factor.
pub fn motor_va(cv: f64) -> f64 {
    cv * 735.5 / (MOTOR_EFFICIENCY * MOTOR_POWER_FACTOR)
}

impl Project {
    fn is_panel(&self, id: u64) -> bool {
        self.fixtures
            .iter()
            .any(|f| f.id == id && f.kind == FixtureKind::Panel)
    }

    /// Whether an id names an element a connection may reach.
    fn link_target_name(&self, id: u64) -> Option<String> {
        if let Some(f) = self.fixtures.iter().find(|f| f.id == id) {
            return Some(
                self.panel_label(id)
                    .unwrap_or_else(|| format!("{} {id}", f.kind.label())),
            );
        }
        self.plumbing
            .equipment
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.display_name())
    }

    /// Sets a board's configuration; nothing changes when a value is refused.
    pub fn configure_board(&mut self, mut config: BoardConfig) -> Result<(), String> {
        if !self.is_panel(config.panel_id) {
            return Err(format!(
                "O elemento {} não é um quadro de distribuição.",
                config.panel_id
            ));
        }
        config.name = config.name.trim().to_owned();
        if config.name.chars().count() > 30 {
            return Err("O nome do quadro deve ter até 30 caracteres.".to_owned());
        }
        if let Some(m) = config.modules
            && !(2..=200).contains(&m)
        {
            return Err("O quadro deve ter de 2 a 200 módulos.".to_owned());
        }
        if config.reserves.is_some_and(|r| r > 100) {
            return Err("No máximo 100 reservas.".to_owned());
        }
        let mut names = HashSet::new();
        for g in &config.rcd_groups {
            if g.name.trim().is_empty()
                || g.name.chars().count() > 12
                || !names.insert(g.name.trim())
            {
                return Err("Cada DR precisa de um nome único de até 12 caracteres.".to_owned());
            }
            if !g.rating_a.is_finite() || !(10.0..=125.0).contains(&g.rating_a) {
                return Err(format!(
                    "{}: a corrente do DR deve ficar entre 10 e 125 A.",
                    g.name
                ));
            }
            if !g.sensitivity_ma.is_finite() || !(10.0..=1000.0).contains(&g.sensitivity_ma) {
                return Err(format!(
                    "{}: a sensibilidade deve ficar entre 10 e 1000 mA.",
                    g.name
                ));
            }
            if g.poles != 2 && g.poles != 4 {
                return Err(format!("{}: o DR tem 2 ou 4 polos.", g.name));
            }
            if g.circuits.iter().any(|c| *c == 0 || *c > 10_000) {
                return Err(format!("{}: circuitos numerados de 1 a 10000.", g.name));
            }
        }
        match self
            .electrical_design
            .boards
            .iter_mut()
            .find(|b| b.panel_id == config.panel_id)
        {
            Some(slot) => *slot = config,
            None => self.electrical_design.boards.push(config),
        }
        Ok(())
    }

    /// Sets what was edited on a circuit; an empty edit clears it.
    pub fn edit_circuit(&mut self, mut edit: CircuitEdit) -> Result<(), String> {
        if edit.number == 0 || edit.number > 10_000 {
            return Err("Os circuitos são numerados de 1 a 10000.".to_owned());
        }
        edit.description = edit.description.trim().to_owned();
        if edit.description.chars().count() > 60 {
            return Err("A descrição deve ter até 60 caracteres.".to_owned());
        }
        if let Some(b) = edit.breaker_a
            && !super::BREAKERS.iter().any(|r| (r - b).abs() < 1e-9)
        {
            return Err(format!(
                "Disjuntor de {b} A não é comercial; use {}.",
                super::BREAKERS
                    .iter()
                    .map(|r| format!("{r:.0}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(phases) = &edit.phases {
            let mut sorted = phases.clone();
            sorted.sort_unstable();
            sorted.dedup();
            if phases.is_empty()
                || phases.len() > 3
                || sorted.len() != phases.len()
                || phases.iter().any(|p| *p > 2)
            {
                return Err("Fases inválidas: use A, B ou C, sem repetir.".to_owned());
            }
        }
        self.electrical_design
            .circuits
            .retain(|c| c.number != edit.number);
        let empty = edit.description.is_empty()
            && edit.breaker_a.is_none()
            && edit.curve.is_none()
            && edit.phases.is_none();
        if !empty {
            self.electrical_design.circuits.push(edit);
            self.electrical_design.circuits.sort_by_key(|c| c.number);
        }
        Ok(())
    }

    /// Connects two elements; returns the connection's id.
    pub fn add_electrical_link(&mut self, mut link: ElectricalLink) -> Result<u64, String> {
        link.label = link.label.trim().to_owned();
        if link.from == link.to {
            return Err("Uma ligação precisa de dois elementos diferentes.".to_owned());
        }
        for id in [link.from, link.to] {
            if self.link_target_name(id).is_none() {
                return Err(format!("Não existe elemento com id {id} para ligar."));
            }
        }
        match link.kind {
            LinkKind::Feeder => {
                if !self.is_panel(link.from) || !self.is_panel(link.to) {
                    return Err("Um alimentador liga dois quadros de distribuição.".to_owned());
                }
            }
            LinkKind::Supply => {
                if !self.is_panel(link.from) {
                    return Err("A alimentação de um equipamento sai de um quadro.".to_owned());
                }
                if link.circuit.is_none_or(|c| c == 0 || c > 10_000) {
                    return Err(
                        "Informe o circuito (1 a 10000) que alimenta o equipamento.".to_owned()
                    );
                }
            }
            LinkKind::Control => {}
        }
        if let Some(p) = link.power_va
            && (!p.is_finite() || !(1.0..=200_000.0).contains(&p))
        {
            return Err("A potência deve ficar entre 1 e 200000 VA.".to_owned());
        }
        if link.label.chars().count() > 40 {
            return Err("O nome da ligação deve ter até 40 caracteres.".to_owned());
        }
        let id = self.id();
        link.id = id;
        self.electrical_design.links.push(link);
        Ok(id)
    }

    pub fn remove_electrical_link(&mut self, id: u64) -> bool {
        let before = self.electrical_design.links.len();
        self.electrical_design.links.retain(|l| l.id != id);
        self.electrical_design.links.len() < before
    }

    /// The loads the connections add to circuits: circuit → (VA, names).
    pub fn linked_loads(&self) -> BTreeMap<u32, (f64, Vec<String>)> {
        let mut out: BTreeMap<u32, (f64, Vec<String>)> = BTreeMap::new();
        let supplies: Vec<&ElectricalLink> = self
            .electrical_design
            .links
            .iter()
            .filter(|l| l.kind == LinkKind::Supply && l.circuit.is_some())
            .collect();
        if supplies.is_empty() {
            return out;
        }
        let pumps_need_motor = supplies.iter().any(|l| {
            l.power_va.is_none()
                && self
                    .plumbing
                    .equipment
                    .iter()
                    .any(|e| e.id == l.to && e.kind.is_pump())
        });
        let motors: HashMap<u64, f64> = if pumps_need_motor {
            crate::domain::plumbing::connectivity::network_analysis(self)
                .pumps
                .iter()
                .filter_map(|p| p.motor_cv.map(|cv| (p.equipment_id, cv)))
                .collect()
        } else {
            HashMap::new()
        };
        for link in supplies {
            let Some(circuit) = link.circuit else {
                continue;
            };
            let power = link
                .power_va
                .or_else(|| motors.get(&link.to).map(|cv| motor_va(*cv)));
            let Some(power) = power else {
                continue;
            };
            let name = self
                .link_target_name(link.to)
                .unwrap_or_else(|| format!("Equipamento {}", link.to));
            let entry = out.entry(circuit).or_default();
            entry.0 += power;
            entry.1.push(name);
        }
        out
    }

    /// The board each circuit hangs from.
    pub fn circuit_boards(&self) -> HashMap<u32, u64> {
        let tree = self.conduit_tree();
        let mut out: HashMap<u32, u64> = HashMap::new();
        for device in self.electrical_devices() {
            if let Some(c) = device.electrical.and_then(|d| d.circuit)
                && let Some(board) = self.serving_board(&tree, device)
            {
                out.entry(c).or_insert(board);
            }
        }
        for link in &self.electrical_design.links {
            if link.kind == LinkKind::Supply
                && let Some(c) = link.circuit
            {
                out.entry(c).or_insert(link.from);
            }
        }
        out
    }
}

/// A finding on a board or a connection.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BoardIssue {
    pub error: bool,
    pub circuit: Option<u32>,
    pub message: String,
}

/// One row of an edited board.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BoardRow {
    pub circuit: u32,
    pub description: String,
    pub kind: String,
    pub poles: u8,
    pub phases: String,
    pub power_va: f64,
    pub current_a: f64,
    pub breaker_a: Option<f64>,
    pub curve: BreakerCurve,
    pub wire_mm2: Option<f64>,
    /// Conductor capacity with the grouping factor, A.
    pub capacity_a: Option<f64>,
    pub grouping_factor: Option<f64>,
    pub rcd: Option<String>,
    pub needs_rcd: bool,
    pub motor: bool,
}

/// One board as the person edited it, with its findings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BoardSchedule {
    pub panel_id: u64,
    pub label: String,
    pub main: bool,
    pub rows: Vec<BoardRow>,
    pub reserves: u32,
    pub reserves_required: u32,
    pub modules_used: u32,
    pub modules: Option<u32>,
    pub recommended_modules: Option<u32>,
    pub dps: bool,
    pub rcd_groups: Vec<RcdGroup>,
    pub issues: Vec<BoardIssue>,
}

/// Every board with its edits applied and checked.
pub fn board_schedules(project: &Project, schedule: &LoadSchedule) -> Vec<BoardSchedule> {
    let panels = project.panels();
    if panels.is_empty() {
        return Vec::new();
    }
    let main_id = panels[0].id;
    let boards = project.circuit_boards();
    let design = &project.electrical_design;
    let motors: HashSet<u32> = design
        .links
        .iter()
        .filter(|l| {
            l.kind == LinkKind::Supply
                && project
                    .plumbing
                    .equipment
                    .iter()
                    .any(|e| e.id == l.to && e.kind.is_pump())
        })
        .filter_map(|l| l.circuit)
        .collect();
    let supply_phases = u32::from(schedule.supply.phases().max(1));
    panels
        .iter()
        .map(|panel| {
            let config = design.board(panel.id).cloned().unwrap_or(BoardConfig {
                panel_id: panel.id,
                dps: panel.id == main_id && project.electrical.earthing.has_dps_at_entrance,
                ..BoardConfig::default()
            });
            let label = if config.name.is_empty() {
                project
                    .panel_label(panel.id)
                    .unwrap_or_else(|| format!("Q{}", panel.id))
            } else {
                config.name.clone()
            };
            let mut issues = Vec::new();
            let mut rows = Vec::new();
            for row in schedule.circuits.iter().filter(|r| {
                boards.get(&r.number).copied().unwrap_or(main_id) == panel.id
            }) {
                let edit = design.circuit(row.number);
                let rcd = config
                    .rcd_groups
                    .iter()
                    .find(|g| g.circuits.contains(&row.number))
                    .map(|g| g.name.clone());
                let factor = row.grouping_factor.unwrap_or(1.0);
                let capacity = row
                    .wire_mm2
                    .and_then(trays::capacity_a)
                    .map(|c| c * factor);
                let motor = motors.contains(&row.number);
                let curve = edit.and_then(|e| e.curve).unwrap_or(if row.kind == CircuitKind::Lighting {
                    BreakerCurve::B
                } else {
                    BreakerCurve::C
                });
                if let Some(breaker) = row.breaker_a {
                    if breaker + 1e-9 < row.current_a {
                        issues.push(BoardIssue {
                            error: true,
                            circuit: Some(row.number),
                            message: format!(
                                "Circuito {}: disjuntor de {breaker:.0} A abaixo da corrente de {} A; ele vai desarmar.",
                                row.number,
                                format!("{:.1}", row.current_a).replace('.', ",")
                            ),
                        });
                    }
                    if capacity.is_some_and(|iz| iz + 1e-9 < breaker) {
                        issues.push(BoardIssue {
                            error: true,
                            circuit: Some(row.number),
                            message: format!(
                                "Circuito {}: o fio não suporta o disjuntor de {breaker:.0} A (Ib ≤ In ≤ Iz, NBR 5410 §5.3.4.1).",
                                row.number
                            ),
                        });
                    }
                } else {
                    issues.push(BoardIssue {
                        error: true,
                        circuit: Some(row.number),
                        message: format!(
                            "Circuito {}: nenhum disjuntor comercial atende {} A; divida o circuito.",
                            row.number,
                            format!("{:.1}", row.current_a).replace('.', ",")
                        ),
                    });
                }
                if motor && curve == BreakerCurve::B {
                    issues.push(BoardIssue {
                        error: false,
                        circuit: Some(row.number),
                        message: format!(
                            "Circuito {}: motor de bomba em disjuntor curva B pode desarmar na partida; use curva C.",
                            row.number
                        ),
                    });
                }
                if let Some(phases) = edit.and_then(|e| e.phases.as_ref())
                    && phases.iter().any(|p| u32::from(*p) >= supply_phases)
                {
                    issues.push(BoardIssue {
                        error: true,
                        circuit: Some(row.number),
                        message: format!(
                            "Circuito {}: fase fixada que a ligação {} não tem.",
                            row.number,
                            schedule.supply.label().to_lowercase()
                        ),
                    });
                }
                rows.push(BoardRow {
                    circuit: row.number,
                    description: edit
                        .map(|e| e.description.clone())
                        .filter(|d| !d.is_empty())
                        .unwrap_or_else(|| {
                            if row.rooms.is_empty() {
                                row.kind.label().to_owned()
                            } else {
                                format!("{} · {}", row.kind.short(), row.rooms.join(", "))
                            }
                        }),
                    kind: row.kind.short().to_owned(),
                    poles: row.poles,
                    phases: crate::domain::distribution::phase_label(&row.phases),
                    power_va: row.power_va,
                    current_a: row.current_a,
                    breaker_a: row.breaker_a,
                    curve,
                    wire_mm2: row.wire_mm2,
                    capacity_a: capacity,
                    grouping_factor: row.grouping_factor,
                    rcd,
                    needs_rcd: row.needs_rcd,
                    motor,
                });
            }
            // Residual-current devices.
            if !config.rcd_groups.is_empty() {
                for row in rows.iter().filter(|r| r.needs_rcd && r.rcd.is_none()) {
                    issues.push(BoardIssue {
                        error: true,
                        circuit: Some(row.circuit),
                        message: format!(
                            "Circuito {}: área molhada ou externa sem DR de 30 mA (NBR 5410 §5.1.3.2.2); inclua-o num DR.",
                            row.circuit
                        ),
                    });
                }
                for g in &config.rcd_groups {
                    let protected: Vec<&BoardRow> =
                        rows.iter().filter(|r| g.circuits.contains(&r.circuit)).collect();
                    if g.sensitivity_ma > 30.0 + 1e-9 && protected.iter().any(|r| r.needs_rcd) {
                        issues.push(BoardIssue {
                            error: true,
                            circuit: None,
                            message: format!(
                                "{}: {} mA não protege pessoas; circuitos de áreas molhadas pedem DR de 30 mA (NBR 5410 §5.1.3.2.2).",
                                g.name, g.sensitivity_ma
                            ),
                        });
                    }
                    let load: f64 = protected.iter().map(|r| r.current_a).sum();
                    if load > g.rating_a + 1e-9 {
                        issues.push(BoardIssue {
                            error: false,
                            circuit: None,
                            message: format!(
                                "{}: {} A de carga nos circuitos para um DR de {:.0} A; use um DR maior ou divida o grupo.",
                                g.name,
                                format!("{load:.1}").replace('.', ","),
                                g.rating_a
                            ),
                        });
                    }
                    for c in g.circuits.iter().filter(|c| !rows.iter().any(|r| r.circuit == **c)) {
                        issues.push(BoardIssue {
                            error: false,
                            circuit: Some(*c),
                            message: format!("{}: o circuito {c} não está neste quadro.", g.name),
                        });
                    }
                }
            }
            // Spare positions (Tabela 59) and DIN modules.
            let required = required_reserves(rows.len());
            let reserves = config.reserves.unwrap_or(required);
            if reserves < required {
                issues.push(BoardIssue {
                    error: true,
                    circuit: None,
                    message: format!(
                        "{label}: {reserves} reserva(s) para {} circuito(s); a NBR 5410 (Tabela 59) pede {required}.",
                        rows.len()
                    ),
                });
            }
            let breakers: u32 = rows.iter().map(|r| u32::from(r.poles.max(1))).sum();
            let rcd_modules: u32 = if config.rcd_groups.is_empty() {
                2 * rows.iter().filter(|r| r.needs_rcd).count() as u32
            } else {
                config.rcd_groups.iter().map(|g| u32::from(g.poles)).sum()
            };
            let main_breaker = if panel.id == main_id {
                supply_phases
            } else {
                2
            };
            let dps_modules = if config.dps { supply_phases + 1 } else { 0 };
            let used = breakers + reserves + rcd_modules + main_breaker + dps_modules;
            let recommended = BOARD_SIZES.into_iter().find(|m| *m >= used);
            if let Some(m) = config.modules
                && used > m
            {
                issues.push(BoardIssue {
                    error: true,
                    circuit: None,
                    message: format!(
                        "{label}: {used} módulos DIN necessários num quadro de {m}; use um quadro de {}.",
                        recommended.map_or("mais de 96".to_owned(), |r| r.to_string())
                    ),
                });
            }
            if panel.id == main_id && !config.dps {
                issues.push(BoardIssue {
                    error: false,
                    circuit: None,
                    message: format!(
                        "{label}: sem DPS no quadro de entrada; a NBR 5410 §5.4.2 pede proteção contra surtos onde há trovoadas."
                    ),
                });
            }
            BoardSchedule {
                panel_id: panel.id,
                label,
                main: panel.id == main_id,
                rows,
                reserves,
                reserves_required: required,
                modules_used: used,
                modules: config.modules,
                recommended_modules: recommended,
                dps: config.dps,
                rcd_groups: config.rcd_groups,
                issues,
            }
        })
        .collect()
}

/// The connections, checked.
pub fn link_issues(project: &Project, schedule: &LoadSchedule) -> Vec<BoardIssue> {
    let mut issues = Vec::new();
    let links = &project.electrical_design.links;
    let mut fed: HashMap<u64, usize> = HashMap::new();
    for link in links {
        for id in [link.from, link.to] {
            if project.link_target_name(id).is_none() {
                issues.push(BoardIssue {
                    error: true,
                    circuit: link.circuit,
                    message: format!(
                        "Ligação {} ({}): o elemento {id} não existe mais; remova ou refaça a ligação.",
                        link.id,
                        link.kind.label().to_lowercase()
                    ),
                });
            }
        }
        match link.kind {
            LinkKind::Feeder => {
                *fed.entry(link.to).or_default() += 1;
                if project.panels().first().is_some_and(|m| m.id == link.to) {
                    issues.push(BoardIssue {
                        error: true,
                        circuit: None,
                        message: "O quadro geral não é alimentado por outro quadro; inverta o alimentador.".to_owned(),
                    });
                }
            }
            LinkKind::Supply => {
                if let Some(c) = link.circuit
                    && !schedule.circuits.iter().any(|r| r.number == c)
                {
                    issues.push(BoardIssue {
                        error: true,
                        circuit: Some(c),
                        message: format!(
                            "Ligação {}: o circuito {c} não existe no quadro de cargas.",
                            link.id
                        ),
                    });
                }
            }
            LinkKind::Control => {}
        }
    }
    for (board, n) in fed {
        if n > 1 {
            issues.push(BoardIssue {
                error: true,
                circuit: None,
                message: format!(
                    "{} tem {n} alimentadores; cada quadro é alimentado por um só.",
                    project
                        .panel_label(board)
                        .unwrap_or_else(|| format!("Quadro {board}"))
                ),
            });
        }
    }
    // Feeders may not close a loop.
    let mut parent: HashMap<u64, u64> = HashMap::new();
    for link in links.iter().filter(|l| l.kind == LinkKind::Feeder) {
        parent.insert(link.to, link.from);
    }
    for &start in parent.keys() {
        let mut at = start;
        let mut steps = 0;
        while let Some(&up) = parent.get(&at) {
            at = up;
            steps += 1;
            if at == start || steps > parent.len() {
                issues.push(BoardIssue {
                    error: true,
                    circuit: None,
                    message: "Os alimentadores formam um anel entre quadros; cada quadro recebe energia de um só lado.".to_owned(),
                });
                break;
            }
        }
        if steps > parent.len() || at == start {
            break;
        }
    }
    // Pumps of the plumbing model with nothing to run them.
    if !project.panels().is_empty() {
        for pump in project
            .plumbing
            .equipment
            .iter()
            .filter(|e| e.kind.is_pump())
        {
            let supplied = links
                .iter()
                .any(|l| l.kind == LinkKind::Supply && l.to == pump.id);
            if !supplied {
                issues.push(BoardIssue {
                    error: false,
                    circuit: None,
                    message: format!(
                        "{} não tem circuito: ligue-a a um circuito exclusivo do quadro (conexão de alimentação).",
                        pump.display_name()
                    ),
                });
            }
        }
    }
    issues
}

/// The connections and the power trays on the plan (*screen equals paper*):
/// each connection dashed between its elements with its label, each power
/// tray tagged with its circuits, grouping factor and fill.
pub fn electrical_design_marks(project: &Project) -> Vec<crate::domain::conduits::PlanMark> {
    use crate::domain::conduits::PlanMark;
    use crate::domain::geometry::Point;
    let mut marks = Vec::new();
    let position = |id: u64| -> Option<Point> {
        project
            .fixtures
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.center)
            .or_else(|| {
                project
                    .plumbing
                    .equipment
                    .iter()
                    .find(|e| e.id == id)
                    .map(|e| e.at)
            })
    };
    for link in &project.electrical_design.links {
        let (Some(a), Some(b)) = (position(link.from), position(link.to)) else {
            continue;
        };
        marks.push(PlanMark::Line {
            points: vec![a, b],
            dashed: true,
            heavy: link.kind == LinkKind::Feeder,
        });
        let text = match (link.kind, link.circuit) {
            (LinkKind::Supply, Some(c)) => format!("C{c}"),
            (LinkKind::Feeder, _) => "Alim.".to_owned(),
            _ => "Cmd.".to_owned(),
        };
        let text = if link.label.is_empty() {
            text
        } else {
            format!("{text} · {}", link.label)
        };
        marks.push(PlanMark::Text {
            anchor: a.midpoint(b),
            text,
        });
    }
    let has_trays = project.runs.iter().any(trays::is_power_tray);
    if has_trays {
        let schedule = project.cached_load_schedule();
        for tray in trays::power_tray_checks(project, &schedule) {
            let Some(run) = project.runs.iter().find(|r| r.id == tray.run_id) else {
                continue;
            };
            let circuits = if tray.circuits.is_empty() {
                "sem circuitos".to_owned()
            } else {
                tray.circuits
                    .iter()
                    .map(|c| format!("C{c}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            marks.push(PlanMark::Text {
                anchor: run
                    .start
                    .midpoint(run.end)
                    .translated(Point::new(0.0, -0.25)),
                text: format!(
                    "EL {:.0}×{:.0} · {circuits} · f {} · {:.0} %",
                    tray.width_mm,
                    tray.depth_mm,
                    format!("{:.2}", tray.factor).replace('.', ","),
                    tray.fill_percent
                ),
            });
        }
    }
    marks
}
