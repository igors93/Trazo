//! Parametric families (`.trazof`, T-27): a family is parameters (with
//! formulas), types, reference planes held by EQ and Lock constraints,
//! solids (extrusion, revolve, blend, sweep, swept blend) with boolean
//! voids, a plan symbol by level of detail, nested families and MEP /
//! structural connectors. A wall-hosted family (window, door) also says
//! how big a hole it cuts. Lengths are millimetres inside the family.

pub mod catalog;
pub mod csg;
pub mod formula;
pub mod mesh;
pub mod project;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use csg::P3;

/// What a family is, for schedules, hosting and the catalogue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FamilyCategory {
    Window,
    Door,
    #[default]
    Furniture,
    Plumbing,
    Electrical,
    Lighting,
    Lightning,
    Data,
    Structural,
    Generic,
}

impl FamilyCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Window => "Janela",
            Self::Door => "Porta",
            Self::Furniture => "Mobiliário",
            Self::Plumbing => "Louças e peças hidráulicas",
            Self::Electrical => "Quadros elétricos",
            Self::Lighting => "Luminárias",
            Self::Lightning => "SPDA",
            Self::Data => "Dados e telecom",
            Self::Structural => "Estrutura",
            Self::Generic => "Genérico",
        }
    }

    /// Hosted in a wall, cutting it.
    pub fn hosted(self) -> bool {
        matches!(self, Self::Window | Self::Door)
    }
}

/// A family parameter. With a formula it is driven; without, its value
/// comes from the instance (instance parameters) or from the type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FamilyParameter {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub instance: bool,
    /// Value when no type gives one.
    #[serde(default)]
    pub default: f64,
}

/// A named set of type parameter values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FamilyType {
    pub name: String,
    #[serde(default)]
    pub values: Vec<(String, f64)>,
}

/// Axis a reference plane is perpendicular to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
    Z,
}

/// A reference plane; `at` fixes it with a formula.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefPlane {
    pub name: String,
    pub axis: Axis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// Constraints between reference planes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum PlaneConstraint {
    /// Equal spacing between consecutive planes (EQ).
    Eq { planes: Vec<String> },
    /// `to` sits `distance` (formula) from `from` (a locked dimension).
    Lock {
        from: String,
        to: String,
        distance: String,
    },
}

/// The plane a profile is drawn on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchPlane {
    #[default]
    Plan,
    Front,
    Side,
}

type Profile = Vec<[String; 2]>;

/// The shape of a solid; every number is a formula.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "forma", rename_all = "snake_case")]
pub enum SolidShape {
    Extrusion {
        #[serde(default)]
        plane: SketchPlane,
        profile: Profile,
        start: String,
        end: String,
    },
    Revolve {
        /// (radius, z).
        profile: Profile,
        #[serde(default = "zero_pair")]
        centre: [String; 2],
        angle: String,
    },
    Blend {
        bottom: Profile,
        top: Profile,
        start: String,
        end: String,
    },
    Sweep {
        path: Vec<[String; 3]>,
        profile: Profile,
    },
    SweptBlend {
        path: Vec<[String; 3]>,
        start_profile: Profile,
        end_profile: Profile,
    },
}

fn zero_pair() -> [String; 2] {
    ["0".to_owned(), "0".to_owned()]
}

/// A solid or a void.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Solid {
    pub name: String,
    pub shape: SolidShape,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub void: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
    /// Shown when the formula is not 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<String>,
}

/// Level of detail of a plan symbol line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Detail {
    #[default]
    Coarse,
    Medium,
    Fine,
}

/// A plan symbol line, shown from `detail` up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolLine {
    pub a: [String; 2],
    pub b: [String; 2],
    #[serde(default)]
    pub detail: Detail,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<String>,
}

/// A family placed inside another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NestedFamily {
    pub family: String,
    #[serde(default)]
    pub type_name: String,
    pub at: [String; 3],
    #[serde(default = "zero")]
    pub rotation: String,
    /// Child parameter ← parent formula.
    #[serde(default)]
    pub values: Vec<(String, String)>,
}

fn zero() -> String {
    "0".to_owned()
}

/// An expression or literal coordinate/scalar in a family connector.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CoordExpr {
    Num(f64),
    Formula(String),
}

impl CoordExpr {
    pub fn from_num(value: f64) -> Self {
        Self::Num(value)
    }

    pub fn from_formula(text: impl Into<String>) -> Self {
        Self::Formula(text.into())
    }

    pub fn eval_with(&self, eval: &impl Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
        match self {
            Self::Num(v) => {
                if v.is_finite() {
                    Ok(*v)
                } else {
                    Err("Valor de conector não finito.".to_owned())
                }
            }
            Self::Formula(text) => eval(text),
        }
    }
}

/// Pipe medium/domain for plumbing & fire connectors (T-36 / T-39).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipeDomain {
    #[serde(alias = "cold_water")]
    Cold,
    #[serde(alias = "hot_water")]
    Hot,
    #[serde(alias = "sewage")]
    Waste,
    Vent,
    #[serde(alias = "rain")]
    Storm,
    Gas,
    Fire,
}

impl PipeDomain {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cold => "água fria",
            Self::Hot => "água quente",
            Self::Waste => "esgoto",
            Self::Vent => "ventilação",
            Self::Storm => "águas pluviais",
            Self::Gas => "gás",
            Self::Fire => "incêndio",
        }
    }
}

/// Flow direction at a connector port.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorFlow {
    In,
    Out,
    #[default]
    Both,
}

impl ConnectorFlow {
    pub fn label(self) -> &'static str {
        match self {
            Self::In => "entrada",
            Self::Out => "saída",
            Self::Both => "bidirecional",
        }
    }

    fn is_both(&self) -> bool {
        *self == Self::Both
    }
}

/// Electrical circuit topology of a power/switch connector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerSystem {
    #[default]
    #[serde(alias = "power-balanced")]
    PowerBalanced,
    #[serde(alias = "power-unbalanced")]
    PowerUnbalanced,
    Switch,
}

impl PowerSystem {
    pub fn label(self) -> &'static str {
        match self {
            Self::PowerBalanced => "força equilibrada",
            Self::PowerUnbalanced => "força por fase",
            Self::Switch => "comando/interruptor",
        }
    }
}

/// Apparent load per connector (single total or per-phase list in VA).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LoadSpec {
    One(CoordExpr),
    PerPhase(Vec<CoordExpr>),
}

/// What a connector joins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorKind {
    #[serde(alias = "electrical")]
    Power,
    Switch,
    Pipe,
    Duct,
    Data,
    Earthing,
    Structural,
}

impl ConnectorKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Power => "elétrico",
            Self::Switch => "interruptor",
            Self::Pipe => "tubulação",
            Self::Duct => "duto",
            Self::Data => "dados/rede",
            Self::Earthing => "aterramento/SPDA",
            Self::Structural => "estrutural",
        }
    }
}

fn default_one_u8() -> u8 {
    1
}

fn is_one_u8(v: &u8) -> bool {
    *v == 1
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Connector {
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guid: Option<crate::domain::guid::Guid>,
    pub name: String,
    pub kind: ConnectorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<PowerSystem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<PipeDomain>,
    #[serde(default, skip_serializing_if = "ConnectorFlow::is_both")]
    pub flow: ConnectorFlow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[CoordExpr; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<[CoordExpr; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<CoordExpr>,
    #[serde(default = "default_one_u8", skip_serializing_if = "is_one_u8")]
    pub poles: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage: Option<CoordExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_va: Option<LoadSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_factor: Option<CoordExpr>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub classification: String,
}

/// The hole a hosted family cuts in its wall (mm formulas).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostCut {
    pub width: String,
    pub height: String,
    #[serde(default = "zero")]
    pub sill: String,
}

/// A parametric family.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Family {
    #[serde(default = "format_version")]
    pub format: u32,
    pub name: String,
    #[serde(default)]
    pub category: FamilyCategory,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub parameters: Vec<FamilyParameter>,
    #[serde(default)]
    pub types: Vec<FamilyType>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planes: Vec<RefPlane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<PlaneConstraint>,
    #[serde(default)]
    pub solids: Vec<Solid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbol: Vec<SymbolLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested: Vec<NestedFamily>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connectors: Vec<Connector>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_cut: Option<HostCut>,
}

fn format_version() -> u32 {
    1
}

/// A worked-out connector on a family instance (local mm & engineering attributes).
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedConnector {
    pub id: u64,
    pub guid: Option<crate::domain::guid::Guid>,
    pub name: String,
    pub kind: ConnectorKind,
    pub system: Option<PowerSystem>,
    pub domain: Option<PipeDomain>,
    pub flow: ConnectorFlow,
    pub at_mm: Option<P3>,
    pub direction: Option<[f64; 3]>,
    pub size_mm: Option<f64>,
    pub poles: u8,
    pub voltage: Option<f64>,
    pub load_va: Option<f64>,
    pub load_va_by_phase: Vec<f64>,
    pub power_factor: Option<f64>,
    pub classification: String,
}

impl PlacedConnector {
    /// IFC property entries ready for Pset_ElectricalDeviceCommon / pipe port mapping.
    pub fn ifc_property_entries(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        if let Some(sys) = self.system {
            out.push(("System", sys.label().to_owned()));
        }
        if let Some(dom) = self.domain {
            out.push(("Domain", dom.label().to_owned()));
        }
        if matches!(self.kind, ConnectorKind::Power | ConnectorKind::Switch) {
            out.push(("NumberOfPoles", self.poles.to_string()));
            if let Some(v) = self.voltage {
                out.push(("RatedVoltage", format!("{v:.1}")));
            }
            if let Some(pf) = self.power_factor {
                out.push(("PowerFactor", format!("{pf:.3}")));
            }
            if let Some(va) = self.load_va {
                out.push(("LoadVA", format!("{va:.1}")));
            }
        }
        if !self.classification.is_empty() {
            out.push(("Classification", self.classification.clone()));
        }
        out
    }
}

/// A family worked out for one type and instance.
#[derive(Clone, Debug, Default)]
pub struct Evaluated {
    /// Parameters and reference planes, mm.
    pub values: BTreeMap<String, f64>,
    /// Triangles per solid (name, material, triangles), mm.
    pub solids: Vec<(String, String, Vec<[P3; 3]>)>,
    /// Plan symbol lines, mm.
    pub symbol: Vec<([f64; 2], [f64; 2])>,
    pub connectors: Vec<PlacedConnector>,
    /// Width, height and sill of the wall hole, mm.
    pub cut: Option<(f64, f64, f64)>,
}

impl Evaluated {
    pub fn triangles(&self) -> impl Iterator<Item = &[P3; 3]> {
        self.solids.iter().flat_map(|s| s.2.iter())
    }
}

/// Most nesting levels.
const MAX_DEPTH: usize = 4;

fn rotate_z(p: P3, deg: f64) -> P3 {
    let (s, c) = deg.to_radians().sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]]
}

impl Family {
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("A família precisa de nome.".to_owned());
        }
        let mut names: Vec<&str> = self.parameters.iter().map(|p| p.name.as_str()).collect();
        names.extend(self.planes.iter().map(|p| p.name.as_str()));
        names.sort_unstable();
        if names.windows(2).any(|w| w[0].eq_ignore_ascii_case(w[1])) {
            return Err(
                "Parâmetros e planos de referência precisam de nomes diferentes.".to_owned(),
            );
        }
        self.check_connectors()?;
        Ok(())
    }

    fn check_connectors(&self) -> Result<(), String> {
        let mut power_count = 0usize;
        let mut conn_names: Vec<&str> = Vec::with_capacity(self.connectors.len());
        for c in &self.connectors {
            let label = c.name.trim();
            if label.is_empty() {
                return Err("Todo conector da família precisa de nome.".to_owned());
            }
            if conn_names.iter().any(|n| n.eq_ignore_ascii_case(label)) {
                return Err(format!("Conector duplicado: '{label}'."));
            }
            conn_names.push(label);
            match c.kind {
                ConnectorKind::Power | ConnectorKind::Switch => {
                    if c.kind == ConnectorKind::Power {
                        power_count += 1;
                        if power_count > 1 {
                            return Err(
                                "Uma família pode ter no máximo um conector elétrico de força."
                                    .to_owned(),
                            );
                        }
                        if c.system == Some(PowerSystem::Switch) {
                            return Err(format!(
                                "Conector '{label}': força não pode usar sistema 'interruptor'."
                            ));
                        }
                    } else if matches!(
                        c.system,
                        Some(PowerSystem::PowerBalanced | PowerSystem::PowerUnbalanced)
                    ) {
                        return Err(format!(
                            "Conector '{label}': interruptor deve usar sistema 'switch' ou padrão."
                        ));
                    }
                    if c.domain.is_some() {
                        return Err(format!(
                            "Conector '{label}': conector elétrico não usa domínio hidráulico."
                        ));
                    }
                    if c.size.is_some() {
                        return Err(format!(
                            "Conector '{label}': conector elétrico não define bitola (DN)."
                        ));
                    }
                    if c.flow != ConnectorFlow::Both {
                        return Err(format!(
                            "Conector '{label}': conector elétrico deve ter fluxo bidirecional."
                        ));
                    }
                    if !(1..=3).contains(&c.poles) {
                        return Err(format!(
                            "Conector '{label}': número de polos deve ser 1, 2 ou 3."
                        ));
                    }
                    if let Some(LoadSpec::PerPhase(phases)) = &c.load_va {
                        if c.system != Some(PowerSystem::PowerUnbalanced) {
                            return Err(format!(
                                "Conector '{label}': carga por fase exige sistema 'power_unbalanced'."
                            ));
                        }
                        if phases.len() != usize::from(c.poles) {
                            return Err(format!(
                                "Conector '{label}': informe {} carga(s) para {} polo(s).",
                                c.poles, c.poles
                            ));
                        }
                    }
                }
                ConnectorKind::Pipe
                | ConnectorKind::Duct
                | ConnectorKind::Data
                | ConnectorKind::Earthing
                | ConnectorKind::Structural => {
                    if c.system.is_some() {
                        return Err(format!(
                            "Conector '{label}': apenas conectores elétricos usam sistema de força/comando."
                        ));
                    }
                    if c.load_va.is_some() {
                        return Err(format!(
                            "Conector '{label}': apenas conectores elétricos informam carga (VA)."
                        ));
                    }
                    if matches!(
                        c.kind,
                        ConnectorKind::Pipe | ConnectorKind::Data | ConnectorKind::Earthing
                    ) && c.at.is_none()
                    {
                        return Err(format!(
                            "Conector '{label}' ({}) precisa de coordenadas locais [x, y, z].",
                            c.kind.label()
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// The parameter values for `type_name` with instance `overrides`,
    /// formulas in dependency order, and the reference planes solved.
    pub fn values(
        &self,
        type_name: &str,
        overrides: &[(String, f64)],
    ) -> Result<BTreeMap<String, f64>, String> {
        self.check()?;
        let family_type = if type_name.trim().is_empty() {
            self.types.first()
        } else {
            Some(
                self.types
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(type_name))
                    .ok_or_else(|| {
                        format!(
                            "Tipo '{type_name}' não encontrado na família '{}'.",
                            self.name
                        )
                    })?,
            )
        };
        let mut values: BTreeMap<String, f64> = BTreeMap::new();
        let mut pending: Vec<(&FamilyParameter, formula::Expr)> = Vec::new();
        for p in &self.parameters {
            if let Some(text) = &p.formula {
                let expr =
                    formula::parse(text).map_err(|e| format!("Fórmula de {}: {e}", p.name))?;
                pending.push((p, expr));
                continue;
            }
            let from_instance = p
                .instance
                .then(|| {
                    overrides
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case(&p.name))
                })
                .flatten()
                .map(|(_, v)| *v);
            let from_type = family_type
                .and_then(|t| {
                    t.values
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case(&p.name))
                })
                .map(|(_, v)| *v);
            values.insert(
                p.name.clone(),
                from_instance.or(from_type).unwrap_or(p.default),
            );
        }
        for (name, _) in overrides {
            if let Some(p) = self
                .parameters
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(name))
                && (!p.instance || p.formula.is_some())
            {
                return Err(format!(
                    "{} é parâmetro de tipo ou calculado: mude o tipo ou a fórmula, não a instância.",
                    p.name
                ));
            }
        }
        // Planes may be read by formulas: solve them once the parameters
        // they need are known; formulas may need planes in turn.
        let plane_names: Vec<String> = self.planes.iter().map(|p| p.name.clone()).collect();
        let mut planes_done = self.planes.is_empty();
        for _ in 0..(pending.len() + 2) {
            let mut progressed = false;
            let mut still = Vec::new();
            for (p, expr) in pending {
                let mut needs = Vec::new();
                expr.names(&mut needs);
                let ready = needs.iter().all(|n| {
                    find(&values, n).is_some()
                        || (!plane_names.iter().any(|pn| pn.eq_ignore_ascii_case(n))
                            && !self
                                .parameters
                                .iter()
                                .any(|q| q.name.eq_ignore_ascii_case(n)))
                });
                if ready {
                    let v = expr
                        .eval(&|n| find(&values, n).ok_or(format!("'{n}' não existe na família.")))
                        .map_err(|e| format!("Fórmula de {}: {e}", p.name))?;
                    values.insert(p.name.clone(), v);
                    progressed = true;
                } else {
                    still.push((p, expr));
                }
            }
            pending = still;
            if !planes_done && let Ok(solved) = self.solve_planes(&values) {
                values.extend(solved);
                planes_done = true;
                progressed = true;
            }
            if pending.is_empty() && planes_done {
                break;
            }
            if !progressed {
                break;
            }
        }
        if !pending.is_empty() {
            let names: Vec<&str> = pending.iter().map(|(p, _)| p.name.as_str()).collect();
            return Err(format!(
                "Referência circular ou nome desconhecido em: {}.",
                names.join(", ")
            ));
        }
        if !planes_done {
            values.extend(self.solve_planes(&values)?);
        }
        Ok(values)
    }

    /// Positions of the reference planes (mm), axis by axis, from their
    /// fixed formulas, EQ and Lock constraints (least squares; conflicts and
    /// free planes are reported).
    pub fn solve_planes(
        &self,
        values: &BTreeMap<String, f64>,
    ) -> Result<BTreeMap<String, f64>, String> {
        let mut out = BTreeMap::new();
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            let planes: Vec<&RefPlane> = self.planes.iter().filter(|p| p.axis == axis).collect();
            if planes.is_empty() {
                continue;
            }
            let n = planes.len();
            let index = |name: &str| {
                planes
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(name))
            };
            let eval = |text: &str| {
                formula::evaluate(text, &|k| {
                    find(values, k).ok_or(format!("'{k}' não existe."))
                })
            };
            let mut rows: Vec<(Vec<f64>, f64)> = Vec::new();
            for (i, plane) in planes.iter().enumerate() {
                if let Some(at) = &plane.at {
                    let mut row = vec![0.0; n];
                    row[i] = 1.0;
                    rows.push((
                        row,
                        eval(at).map_err(|e| format!("Plano {}: {e}", plane.name))?,
                    ));
                }
            }
            for c in &self.constraints {
                match c {
                    PlaneConstraint::Lock { from, to, distance } => {
                        let (Some(a), Some(b)) = (index(from), index(to)) else {
                            continue;
                        };
                        let mut row = vec![0.0; n];
                        row[b] += 1.0;
                        row[a] -= 1.0;
                        rows.push((
                            row,
                            eval(distance).map_err(|e| format!("Cota {from}–{to}: {e}"))?,
                        ));
                    }
                    PlaneConstraint::Eq { planes: names } => {
                        let ids: Vec<usize> = names.iter().filter_map(|nm| index(nm)).collect();
                        if ids.len() != names.len() {
                            continue;
                        }
                        for w in ids.windows(3) {
                            let mut row = vec![0.0; n];
                            row[w[1]] += 2.0;
                            row[w[0]] -= 1.0;
                            row[w[2]] -= 1.0;
                            rows.push((row, 0.0));
                        }
                    }
                }
            }
            let solution = least_squares(&rows, n).ok_or_else(|| {
                format!(
                    "Planos de referência sem posição definida no eixo {axis:?}: fixe um deles ou trave uma cota."
                )
            })?;
            for (row, rhs) in &rows {
                let lhs: f64 = row.iter().zip(&solution).map(|(a, x)| a * x).sum();
                if (lhs - rhs).abs() > 1e-6 {
                    return Err(format!(
                        "Restrições conflitantes entre planos de referência no eixo {axis:?}."
                    ));
                }
            }
            for (plane, x) in planes.iter().zip(solution) {
                out.insert(plane.name.clone(), x);
            }
        }
        Ok(out)
    }

    /// Works the family out: values, solids less voids, symbol at `detail`,
    /// connectors, wall hole, nested families from `library`.
    pub fn evaluate(
        &self,
        type_name: &str,
        overrides: &[(String, f64)],
        detail: Detail,
        library: &dyn Fn(&str) -> Option<Family>,
    ) -> Result<Evaluated, String> {
        self.evaluate_at(type_name, overrides, detail, library, 0)
    }

    fn evaluate_at(
        &self,
        type_name: &str,
        overrides: &[(String, f64)],
        detail: Detail,
        library: &dyn Fn(&str) -> Option<Family>,
        depth: usize,
    ) -> Result<Evaluated, String> {
        if depth > MAX_DEPTH {
            return Err(
                "Famílias aninhadas demais (ou uma família dentro de si mesma).".to_owned(),
            );
        }
        let values = self.values(type_name, overrides)?;
        let eval = |text: &str| {
            formula::evaluate(text, &|k| {
                find(&values, k).ok_or(format!("'{k}' não existe na família."))
            })
        };
        let shown = |cond: &Option<String>| -> Result<bool, String> {
            Ok(match cond {
                Some(c) => eval(c)? != 0.0,
                None => true,
            })
        };
        let profile = |p: &Profile| -> Result<Vec<[f64; 2]>, String> {
            p.iter().map(|[u, v]| Ok([eval(u)?, eval(v)?])).collect()
        };
        let path = |p: &[[String; 3]]| -> Result<Vec<P3>, String> {
            p.iter()
                .map(|[x, y, z]| Ok([eval(x)?, eval(y)?, eval(z)?]))
                .collect()
        };
        let mut positives = Vec::new();
        let mut voids = Vec::new();
        for solid in &self.solids {
            if !shown(&solid.visible).map_err(|e| format!("{}: {e}", solid.name))? {
                continue;
            }
            let tris = match &solid.shape {
                SolidShape::Extrusion {
                    plane,
                    profile: p,
                    start,
                    end,
                } => {
                    let frame = match plane {
                        SketchPlane::Plan => mesh::Frame::Plan,
                        SketchPlane::Front => mesh::Frame::Front,
                        SketchPlane::Side => mesh::Frame::Side,
                    };
                    mesh::extrusion(frame, &profile(p)?, eval(start)?, eval(end)?)
                }
                SolidShape::Revolve {
                    profile: p,
                    centre,
                    angle,
                } => mesh::revolve(
                    &profile(p)?,
                    [eval(&centre[0])?, eval(&centre[1])?],
                    eval(angle)?,
                ),
                SolidShape::Blend {
                    bottom,
                    top,
                    start,
                    end,
                } => mesh::blend(&profile(bottom)?, &profile(top)?, eval(start)?, eval(end)?),
                SolidShape::Sweep {
                    path: p,
                    profile: q,
                } => {
                    let q = profile(q)?;
                    mesh::sweep(&path(p)?, &q, &q)
                }
                SolidShape::SweptBlend {
                    path: p,
                    start_profile,
                    end_profile,
                } => mesh::sweep(&path(p)?, &profile(start_profile)?, &profile(end_profile)?),
            };
            if tris.is_empty() {
                continue;
            }
            if solid.void {
                voids.push(tris);
            } else {
                positives.push((solid.name.clone(), solid.material.clone(), tris));
            }
        }
        let bbox = |tris: &[[P3; 3]]| {
            let mut lo = [f64::MAX; 3];
            let mut hi = [f64::MIN; 3];
            for t in tris {
                for p in t {
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
            }
            (lo, hi)
        };
        let overlap = |a: &([f64; 3], [f64; 3]), b: &([f64; 3], [f64; 3])| {
            (0..3).all(|k| a.0[k] < b.1[k] && b.0[k] < a.1[k])
        };
        let mut solids = Vec::new();
        for (name, material, mut tris) in positives {
            for void in &voids {
                if overlap(&bbox(&tris), &bbox(void)) {
                    let cut = csg::subtract(csg::from_triangles(&tris), csg::from_triangles(void))
                        .map_err(|e| format!("{name}: {e}"))?;
                    tris = csg::triangles(&cut);
                }
            }
            solids.push((name, material, tris));
        }
        let mut symbol = Vec::new();
        for line in &self.symbol {
            if line.detail <= detail && shown(&line.visible)? {
                symbol.push((
                    [eval(&line.a[0])?, eval(&line.a[1])?],
                    [eval(&line.b[0])?, eval(&line.b[1])?],
                ));
            }
        }
        let mut connectors = Vec::with_capacity(self.connectors.len());
        for c in &self.connectors {
            let at_mm = match &c.at {
                Some([x, y, z]) => Some([
                    x.eval_with(&eval)?,
                    y.eval_with(&eval)?,
                    z.eval_with(&eval)?,
                ]),
                None => None,
            };
            let mut direction = match &c.direction {
                Some([x, y, z]) => Some([
                    x.eval_with(&eval)?,
                    y.eval_with(&eval)?,
                    z.eval_with(&eval)?,
                ]),
                None => None,
            };
            if c.kind == ConnectorKind::Pipe
                && let Some(dir) = direction
            {
                let norm = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
                if norm <= 1e-6 || !norm.is_finite() {
                    return Err(format!(
                        "Conector '{}': direção da tubulação não pode ser nula.",
                        c.name
                    ));
                }
                direction = Some([dir[0] / norm, dir[1] / norm, dir[2] / norm]);
            }
            let size_mm = match &c.size {
                Some(s) => {
                    let dn = s.eval_with(&eval)?;
                    if dn <= 0.0 || dn > 2000.0 || !dn.is_finite() {
                        return Err(format!(
                            "Conector '{}': bitola fora da faixa (0 < DN ≤ 2000 mm).",
                            c.name
                        ));
                    }
                    Some(dn)
                }
                None => None,
            };
            let voltage = match &c.voltage {
                Some(v) => {
                    let val = v.eval_with(&eval)?;
                    if val <= 0.0 || val > 100_000.0 || !val.is_finite() {
                        return Err(format!("Conector '{}': tensão inválida ({val} V).", c.name));
                    }
                    Some(val)
                }
                None => None,
            };
            let power_factor = match &c.power_factor {
                Some(pf) => {
                    let val = pf.eval_with(&eval)?;
                    if val <= 0.0 || val > 1.0 + 1e-9 || !val.is_finite() {
                        return Err(format!(
                            "Conector '{}': fator de potência inválido ({val}).",
                            c.name
                        ));
                    }
                    Some(val.min(1.0))
                }
                None => None,
            };
            let (load_va, load_va_by_phase) = match &c.load_va {
                None => (None, Vec::new()),
                Some(LoadSpec::One(expr)) => {
                    let val = expr.eval_with(&eval)?;
                    if val < 0.0 || val > 1e9 || !val.is_finite() {
                        return Err(format!("Conector '{}': carga VA inválida ({val}).", c.name));
                    }
                    (Some(val), Vec::new())
                }
                Some(LoadSpec::PerPhase(list)) => {
                    let mut phases = Vec::with_capacity(list.len());
                    for expr in list {
                        let val = expr.eval_with(&eval)?;
                        if val < 0.0 || val > 1e9 || !val.is_finite() {
                            return Err(format!(
                                "Conector '{}': carga por fase inválida ({val}).",
                                c.name
                            ));
                        }
                        phases.push(val);
                    }
                    let total = phases.iter().sum();
                    (Some(total), phases)
                }
            };
            connectors.push(PlacedConnector {
                id: c.id,
                guid: c.guid,
                name: c.name.clone(),
                kind: c.kind,
                system: c.system,
                domain: c.domain,
                flow: c.flow,
                at_mm,
                direction,
                size_mm,
                poles: c.poles,
                voltage,
                load_va,
                load_va_by_phase,
                power_factor,
                classification: c.classification.clone(),
            });
        }
        let cut = match &self.host_cut {
            Some(h) => Some((eval(&h.width)?, eval(&h.height)?, eval(&h.sill)?)),
            None => None,
        };
        let mut out = Evaluated {
            values: values.clone(),
            solids,
            symbol,
            connectors,
            cut,
        };
        for child in &self.nested {
            let family = library(&child.family)
                .ok_or_else(|| format!("Família aninhada '{}' não encontrada.", child.family))?;
            if family.name.eq_ignore_ascii_case(&self.name) {
                return Err("Uma família não pode conter a si mesma.".to_owned());
            }
            let child_values = child
                .values
                .iter()
                .map(|(k, f)| Ok((k.clone(), eval(f)?)))
                .collect::<Result<Vec<_>, String>>()?;
            let nested =
                family.evaluate_at(&child.type_name, &child_values, detail, library, depth + 1)?;
            let at = [
                eval(&child.at[0])?,
                eval(&child.at[1])?,
                eval(&child.at[2])?,
            ];
            let rot = eval(&child.rotation)?;
            let place = |p: P3| {
                let r = rotate_z(p, rot);
                [r[0] + at[0], r[1] + at[1], r[2] + at[2]]
            };
            for (name, material, tris) in nested.solids {
                out.solids.push((
                    format!("{}/{name}", family.name),
                    material,
                    tris.iter()
                        .map(|t| [place(t[0]), place(t[1]), place(t[2])])
                        .collect(),
                ));
            }
            for (a, b) in nested.symbol {
                let (pa, pb) = (place([a[0], a[1], 0.0]), place([b[0], b[1], 0.0]));
                out.symbol.push(([pa[0], pa[1]], [pb[0], pb[1]]));
            }
            for mut c in nested.connectors {
                c.at_mm = c.at_mm.map(&place);
                c.direction = c.direction.map(|d| rotate_z(d, rot));
                out.connectors.push(c);
            }
        }
        if out.symbol.is_empty() {
            // No drawn symbol: the plan outline of the solids.
            let all: Vec<[P3; 3]> = out.triangles().copied().collect();
            if !all.is_empty() {
                let (lo, hi) = bbox(&all);
                let c = [
                    [lo[0], lo[1]],
                    [hi[0], lo[1]],
                    [hi[0], hi[1]],
                    [lo[0], hi[1]],
                ];
                for i in 0..4 {
                    out.symbol.push((c[i], c[(i + 1) % 4]));
                }
            }
        }
        Ok(out)
    }

    /// Writes the family as `.trazof` (JSON).
    pub fn to_trazof(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

    /// Reads a `.trazof`.
    pub fn from_trazof(text: &str) -> Result<Family, String> {
        let family: Family =
            serde_json::from_str(text).map_err(|e| format!("Arquivo .trazof inválido: {e}"))?;
        if family.format > format_version() {
            return Err("O .trazof é de uma versão mais nova do Trazo.".to_owned());
        }
        family.check()?;
        Ok(family)
    }
}

fn find(values: &BTreeMap<String, f64>, name: &str) -> Option<f64> {
    values
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| *v)
}

#[allow(clippy::needless_range_loop)]
/// Least-squares solution of `rows` (normal equations, Gauss with partial
/// pivoting); `None` when some unknown is left free.
fn least_squares(rows: &[(Vec<f64>, f64)], n: usize) -> Option<Vec<f64>> {
    let mut m = vec![vec![0.0; n + 1]; n];
    for (row, rhs) in rows {
        for i in 0..n {
            for j in 0..n {
                m[i][j] += row[i] * row[j];
            }
            m[i][n] += row[i] * rhs;
        }
    }
    for col in 0..n {
        let pivot = (col..n).max_by(|a, b| m[*a][col].abs().total_cmp(&m[*b][col].abs()))?;
        if m[pivot][col].abs() < 1e-9 {
            return None;
        }
        m.swap(col, pivot);
        for r in 0..n {
            if r != col {
                let f = m[r][col] / m[col][col];
                for c in col..=n {
                    m[r][c] -= f * m[col][c];
                }
            }
        }
    }
    Some((0..n).map(|i| m[i][n] / m[i][i]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::model::Project;

    #[test]
    fn explicit_unknown_family_type_does_not_fall_back_to_first_type() {
        let family = Family::from_trazof(
            r#"{
            "name": "Mesa",
            "parameters": [{"name": "Largura", "default": 900}],
            "types": [
                {"name": "Pequena", "values": [["Largura", 1000]]},
                {"name": "Grande", "values": [["Largura", 2000]]}
            ]
        }"#,
        )
        .unwrap();
        assert_eq!(family.values("", &[]).unwrap()["Largura"], 1000.0);
        assert_eq!(family.values("Grande", &[]).unwrap()["Largura"], 2000.0);
        assert!(
            family
                .values("Inexistente", &[])
                .unwrap_err()
                .contains("não encontrado")
        );

        let mut project = Project::default();
        project.families.push(family);
        let result = project.place_family(
            "Mesa",
            "Inexistente",
            super::super::geometry::Point::ORIGIN,
            0.0,
            Vec::new(),
        );
        assert!(result.unwrap_err().contains("Inexistente"));
        assert!(project.family_instances.is_empty());
    }

    #[test]
    fn eq_and_lock_constraints_place_the_planes() {
        let family = Family {
            format: 1,
            name: "Teste".to_owned(),
            category: FamilyCategory::Generic,
            description: String::new(),
            parameters: vec![FamilyParameter {
                name: "Largura".to_owned(),
                formula: None,
                instance: true,
                default: 1200.0,
            }],
            types: Vec::new(),
            planes: vec![
                RefPlane {
                    name: "Esquerda".to_owned(),
                    axis: Axis::X,
                    at: Some("0".to_owned()),
                },
                RefPlane {
                    name: "Centro".to_owned(),
                    axis: Axis::X,
                    at: None,
                },
                RefPlane {
                    name: "Direita".to_owned(),
                    axis: Axis::X,
                    at: None,
                },
            ],
            constraints: vec![
                PlaneConstraint::Lock {
                    from: "Esquerda".to_owned(),
                    to: "Direita".to_owned(),
                    distance: "Largura".to_owned(),
                },
                PlaneConstraint::Eq {
                    planes: vec![
                        "Esquerda".to_owned(),
                        "Centro".to_owned(),
                        "Direita".to_owned(),
                    ],
                },
            ],
            solids: vec![Solid {
                name: "Caixa".to_owned(),
                shape: SolidShape::Extrusion {
                    plane: SketchPlane::Plan,
                    profile: vec![
                        ["Esquerda".to_owned(), "0".to_owned()],
                        ["Direita".to_owned(), "0".to_owned()],
                        ["Direita".to_owned(), "100".to_owned()],
                        ["Esquerda".to_owned(), "100".to_owned()],
                    ],
                    start: "0".to_owned(),
                    end: "Centro".to_owned(),
                },
                void: false,
                material: String::new(),
                visible: None,
            }],
            symbol: Vec::new(),
            nested: Vec::new(),
            connectors: Vec::new(),
            host_cut: None,
        };
        let values = family.values("", &[("Largura".to_owned(), 800.0)]).unwrap();
        assert!((find(&values, "Centro").unwrap() - 400.0).abs() < 1e-9);
        assert!((find(&values, "Direita").unwrap() - 800.0).abs() < 1e-9);
        let evaluated = family
            .evaluate("", &[("Largura".to_owned(), 800.0)], Detail::Fine, &|_| {
                None
            })
            .unwrap();
        let v: f64 = csg::volume(&evaluated.triangles().copied().collect::<Vec<_>>());
        assert!((v - 800.0 * 100.0 * 400.0).abs() < 1e-3, "{v}");
        assert_eq!(evaluated.symbol.len(), 4);
        // A round trip through .trazof keeps the family.
        let again = Family::from_trazof(&family.to_trazof().unwrap()).unwrap();
        assert_eq!(again, family);
    }
}
