//! The NBR tables the plumbing design reads from the project's plumbing
//! building code, or from the bundled NBR / CBPMESP IT-22 packs when the
//! project's code has no such section.

use serde::Deserialize;

use crate::domain::codes::{CodeDiscipline, builtin_codes};
use crate::domain::fixtures::FixtureKind;
use crate::domain::model::Project;

/// One fixture's water and drain figures.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FixtureFigures {
    /// The pack's name for the fixture (`wc`, `lav`, `sink`, `shower`).
    pub kind: String,
    /// Design flow of cold water, L/s.
    pub cold_flow: f64,
    /// Design flow of hot water, L/s, when the pack gives one.
    #[serde(default)]
    pub hot_flow: Option<f64>,
    /// Relative weight (*peso relativo*) for the probable flow, NBR 5626.
    pub weight: f64,
    /// Drainage fixture units (*UHC*), NBR 8160.
    pub uhc: f64,
    /// The least drain (*ramal de descarga*), DN.
    pub drain_dn: f64,
    /// True when the pack has no row for the fixture and the figures are
    /// Trazo's reference values.
    #[serde(skip)]
    pub trazo_reference: bool,
}

#[derive(Deserialize)]
struct FixturesSection {
    fixtures: Vec<FixtureFigures>,
}

/// The pack's name for a fixture kind.
fn pack_kind(kind: FixtureKind) -> Option<&'static str> {
    match kind {
        FixtureKind::Toilet => Some("wc"),
        FixtureKind::Washbasin => Some("lav"),
        FixtureKind::KitchenSink => Some("sink"),
        FixtureKind::Shower => Some("shower"),
        _ => None,
    }
}

/// Trazo's reference figures, for the fixtures the pack leaves out: NBR 5626 / NBR 8160.
fn reference_figures(kind: FixtureKind) -> Option<FixtureFigures> {
    let (key, flow, weight, uhc, dn) = match kind {
        FixtureKind::Toilet => ("wc", 0.15, 0.3, 6.0, 100.0),
        FixtureKind::Washbasin => ("lav", 0.15, 0.3, 1.0, 40.0),
        FixtureKind::KitchenSink => ("sink", 0.25, 0.7, 3.0, 50.0),
        FixtureKind::Shower => ("shower", 0.20, 0.4, 2.0, 40.0),
        FixtureKind::Washer => ("washer", 0.30, 1.0, 3.0, 50.0),
        FixtureKind::Bathtub => ("bathtub", 0.30, 1.0, 2.0, 40.0),
        _ => return None,
    };
    Some(FixtureFigures {
        kind: key.to_owned(),
        cold_flow: flow,
        hot_flow: None,
        weight,
        uhc,
        drain_dn: dn,
        trazo_reference: true,
    })
}

/// Resolves a section from the project's plumbing code or the specified bundled pack (`"nbr"`, `"cbpmesp-it22"`).
pub(crate) fn section_for_code<T>(project: &Project, fallback_code: &str, name: &str) -> Option<T>
where
    T: for<'de> Deserialize<'de>,
{
    project
        .codes
        .resolve_typed::<T>(CodeDiscipline::Plumbing, name)
        .or_else(|| {
            builtin_codes()
                .iter()
                .find(|c| c.discipline == CodeDiscipline::Plumbing && c.code == fallback_code)
                .and_then(|c| c.sections.get(name))
                .and_then(|value| serde_json::from_value(value.clone()).ok())
        })
}

/// A section of the project's plumbing code; the bundled NBR pack's when
/// the project's code has none.
pub(crate) fn section<T>(project: &Project, name: &str) -> Option<T>
where
    T: for<'de> Deserialize<'de>,
{
    section_for_code(project, "nbr", name)
}

fn builtin_nbr<T>(name: &str) -> Option<T>
where
    T: for<'de> Deserialize<'de>,
{
    builtin_codes()
        .iter()
        .find(|c| c.discipline == CodeDiscipline::Plumbing && c.code == "nbr")
        .and_then(|c| c.sections.get(name))
        .and_then(|value| serde_json::from_value(value.clone()).ok())
}

/// The figures of every plumbing fixture kind, read once.
#[derive(Clone, Debug, Default)]
pub struct FixtureTable {
    rows: Vec<FixtureFigures>,
}

impl FixtureTable {
    pub fn for_project(project: &Project) -> Self {
        let rows = section::<FixturesSection>(project, "fixtures")
            .map(|s| s.fixtures)
            .unwrap_or_default();
        Self { rows }
    }

    /// The figures of `kind`, or `None` when it takes no water.
    pub fn figures(&self, kind: FixtureKind) -> Option<FixtureFigures> {
        if !kind.is_plumbing() {
            return None;
        }
        pack_kind(kind)
            .and_then(|key| self.rows.iter().find(|row| row.kind == key).cloned())
            .or_else(|| reference_figures(kind))
    }
}

fn default_weights_method() -> String {
    "weights".to_owned()
}

/// Cold-water rules (NBR 5626): flow method, probable flow, speed limit,
/// least pressure at a point of use, pipes and fittings.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ColdWaterRules {
    /// Flow method: `"weights"` (`Q = c·√ΣP`) or `"sum"` (`ΣQ_i`).
    #[serde(default = "default_weights_method")]
    pub flow_method: String,
    /// `c` of the probable flow `Q = c·√ΣP` (L/s).
    pub flow_coefficient: f64,
    /// Fastest the water may run, m/s.
    pub max_speed: f64,
    /// Least dynamic pressure at a point of use, kPa.
    pub min_use_kpa: f64,
    /// Roughness of the pipe wall, mm.
    pub roughness: f64,
    /// PVC pipes: outside diameter (DN) and wall, mm.
    pub pipes: Vec<[f64; 2]>,
    /// The fittings of the equivalent-length table, in its column order.
    pub fittings: Vec<String>,
    /// Equivalent lengths, m: DN, then one column per fitting.
    pub equivalent_lengths: Vec<Vec<f64>>,
}

impl Default for ColdWaterRules {
    /// Reads the bundled `nbr` pack; falls back to empty collections only if pack is unavailable.
    fn default() -> Self {
        builtin_nbr("cold_water").unwrap_or(Self {
            flow_method: default_weights_method(),
            flow_coefficient: 0.3,
            max_speed: 3.0,
            min_use_kpa: 10.0,
            roughness: 0.0015,
            pipes: Vec::new(),
            fittings: Vec::new(),
            equivalent_lengths: Vec::new(),
        })
    }
}

impl ColdWaterRules {
    pub fn for_project(project: &Project) -> Self {
        section(project, "cold_water").unwrap_or_else(Self::default)
    }

    pub fn is_sum_method(&self) -> bool {
        self.flow_method.trim().eq_ignore_ascii_case("sum")
    }

    /// Inside diameter of a PVC pipe, mm.
    pub fn inner_mm(&self, dn: f64) -> f64 {
        self.pipes
            .iter()
            .find(|[d, _]| (*d - dn).abs() < 1e-9)
            .map_or(dn * 0.85, |[d, wall]| d - 2.0 * wall)
    }

    /// The commercial DNs, smallest first.
    pub fn dns(&self) -> Vec<f64> {
        let mut dns: Vec<f64> = self.pipes.iter().map(|[d, _]| *d).collect();
        dns.sort_by(f64::total_cmp);
        dns
    }

    /// Equivalent length of a fitting on a pipe of `dn`, m; the nearest
    /// larger row of the table when `dn` has none.
    pub fn equivalent_m(&self, dn: f64, fitting: &str) -> f64 {
        let Some(column) = self.fittings.iter().position(|f| f == fitting) else {
            return 0.0;
        };
        self.equivalent_lengths
            .iter()
            .find(|row| row.first().is_some_and(|d| *d >= dn - 1e-9))
            .or_else(|| self.equivalent_lengths.last())
            .and_then(|row| row.get(column + 1).copied())
            .unwrap_or(0.0)
    }

    /// Least pressure at a point of use, metres of water (*mca*).
    pub fn min_use_m(&self) -> f64 {
        self.min_use_kpa / super::network::GRAVITY
    }
}

/// Reservoir rules (NBR 5626): reserve days, compartments, pumps, refill time, upper/lower split.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ReservoirRules {
    pub min_days: f64,
    pub max_days: f64,
    #[serde(default)]
    pub refill_hours: f64,
    #[serde(default)]
    pub refill_hours_house: f64,
    #[serde(default)]
    pub min_pumps: u32,
    #[serde(default)]
    pub min_compartments: u32,
    #[serde(default)]
    pub usual_lower_percent: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReservoirSplit {
    pub compartments: u32,
    pub lower_l: f64,
    pub upper_l: f64,
    pub pumps: u32,
    pub refill_flow_l_min: f64,
}

impl Default for ReservoirRules {
    fn default() -> Self {
        builtin_nbr("reservoir").unwrap_or(Self {
            min_days: 1.0,
            max_days: 3.0,
            refill_hours: 6.0,
            refill_hours_house: 3.0,
            min_pumps: 2,
            min_compartments: 2,
            usual_lower_percent: 60.0,
        })
    }
}

impl ReservoirRules {
    pub fn for_project(project: &Project) -> Self {
        section(project, "reservoir").unwrap_or_else(Self::default)
    }

    /// Computes compartment count, upper/lower volume split (when multi-storey or >2,000 L),
    /// standby pump count (`min_pumps`), and refill pumping rate in L/min.
    pub fn split_advice(&self, tank_l: f64, daily_l: f64, floors: u8) -> ReservoirSplit {
        let lower_frac = (self.usual_lower_percent / 100.0).clamp(0.0, 0.9);
        let split_lower = floors > 2 || tank_l >= 3000.0;
        let lower_l = if split_lower {
            (tank_l * lower_frac).round()
        } else {
            0.0
        };
        let upper_l = (tank_l - lower_l).max(0.0);
        let pumps = if split_lower {
            self.min_pumps.max(2)
        } else {
            0
        };
        let compartments = if tank_l >= 2000.0 || floors > 1 {
            self.min_compartments.max(2)
        } else {
            1
        };
        let hours = if floors > 2 {
            self.refill_hours.max(1.0)
        } else {
            self.refill_hours_house.max(1.0)
        };
        let refill_flow_l_min = daily_l / (hours * 60.0);
        ReservoirSplit {
            compartments,
            lower_l,
            upper_l,
            pumps,
            refill_flow_l_min,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct VentStackRow {
    pub served: f64,
    pub units: f64,
    pub longest: Vec<[f64; 2]>,
}

/// Sewage rules (NBR 8160): branches, mains, stacks, vent stacks, trap-to-vent distances.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DrainageRules {
    /// Commercial DNs, mm.
    pub dns: Vec<f64>,
    /// The least DN of a main (*subcoletor*, *coletor predial*).
    pub main_min_dn: f64,
    /// Branches (*ramais de esgoto*): DN and the most units it takes.
    pub branch: Vec<[f64; 2]>,
    /// The slopes of the mains' table, as fractions.
    pub main_slopes: Vec<f64>,
    /// Mains: DN, then the most units at each slope (0 where not allowed).
    pub main: Vec<Vec<f64>>,
    /// Stacks (*tubos de queda*, Tabela 6): `[dn, uhc_up_to_3_storeys, uhc_above_3_storeys]`.
    #[serde(default)]
    pub stack: Vec<[f64; 3]>,
    /// Branch vents without a water closet: most units, DN.
    pub branch_vent_no_wc: Vec<[f64; 2]>,
    /// Branch vents with a water closet: most units, DN.
    pub branch_vent_wc: Vec<[f64; 2]>,
    /// Vent stacks (*colunas de ventilação*, Tabela 2).
    #[serde(default)]
    pub vent_stacks: Vec<VentStackRow>,
    /// Maximum distance from trap to vent branch (Tabela 1): `[dn, max_mm]`.
    #[serde(default)]
    pub trap_to_vent: Vec<[f64; 2]>,
}

impl Default for DrainageRules {
    fn default() -> Self {
        builtin_nbr("drainage").unwrap_or(Self {
            dns: Vec::new(),
            main_min_dn: 100.0,
            branch: Vec::new(),
            main_slopes: Vec::new(),
            main: Vec::new(),
            stack: Vec::new(),
            branch_vent_no_wc: Vec::new(),
            branch_vent_wc: Vec::new(),
            vent_stacks: Vec::new(),
            trap_to_vent: Vec::new(),
        })
    }
}

impl DrainageRules {
    pub fn for_project(project: &Project) -> Self {
        section(project, "drainage").unwrap_or_else(Self::default)
    }

    /// The least branch that takes `uhc` units, DN.
    pub fn branch_dn(&self, uhc: f64) -> f64 {
        self.branch
            .iter()
            .find(|[_, most]| *most >= uhc - 1e-9)
            .map_or(self.main_min_dn, |[dn, _]| *dn)
    }

    /// The least main that takes `uhc` units at `slope`: DN and its capacity.
    pub fn main_dn(&self, uhc: f64, slope: f64) -> (f64, f64) {
        let column = self
            .main_slopes
            .iter()
            .rposition(|s| *s <= slope + 1e-9)
            .map_or(1, |i| i + 1);
        self.main
            .iter()
            .filter(|row| row.first().is_some_and(|dn| *dn >= self.main_min_dn - 1e-9))
            .find_map(|row| {
                let most = row.get(column).copied().unwrap_or(0.0);
                (most >= uhc - 1e-9 && most > 0.0).then(|| (row[0], most))
            })
            .unwrap_or_else(|| {
                let last = self.main.last().cloned().unwrap_or_default();
                (
                    last.first().copied().unwrap_or(self.main_min_dn),
                    last.get(column).copied().unwrap_or(0.0),
                )
            })
    }

    /// The vent of a branch of `uhc` units, DN.
    pub fn vent_dn(&self, uhc: f64, with_wc: bool) -> f64 {
        let table = if with_wc {
            &self.branch_vent_wc
        } else {
            &self.branch_vent_no_wc
        };
        table
            .iter()
            .find(|[most, _]| *most >= uhc - 1e-9)
            .or(table.last())
            .map_or(50.0, |[_, dn]| *dn)
    }

    /// Least soil stack (*tubo de queda*) DN for `uhc` and storey count (NBR 8160 Tabela 6).
    pub fn stack_dn(&self, uhc: f64, floors: u8) -> f64 {
        let idx = if floors > 3 { 2 } else { 1 };
        self.stack
            .iter()
            .find(|row| row[0] >= 50.0 && row[idx] >= uhc - 1e-9)
            .or(self.stack.last())
            .map_or(self.main_min_dn, |row| row[0])
    }

    /// Minimum vent stack DN serving `served_dn` carrying `uhc` over `height_m` (NBR 8160 Tabela 2).
    pub fn vent_stack_dn(&self, served_dn: f64, uhc: f64, height_m: f64) -> f64 {
        let row = self
            .vent_stacks
            .iter()
            .find(|r| r.served >= served_dn - 1e-9 && r.units >= uhc - 1e-9)
            .or_else(|| {
                self.vent_stacks
                    .iter()
                    .rev()
                    .find(|r| r.served <= served_dn + 1e-9)
            });
        let Some(row) = row else {
            return 50.0;
        };
        row.longest
            .iter()
            .find(|[_, max_len]| *max_len >= height_m - 1e-9)
            .or(row.longest.last())
            .map_or(50.0, |[dn, _]| *dn)
    }

    /// Maximum allowed distance from trap seal to vent branch in metres (NBR 8160 Tabela 1).
    pub fn max_trap_to_vent_m(&self, dn: f64) -> Option<f64> {
        self.trap_to_vent
            .iter()
            .find(|[d, _]| *d >= dn - 1e-9)
            .or(self.trap_to_vent.last())
            .map(|[_, mm]| *mm / 1000.0)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StormRoughness {
    pub material: String,
    pub n: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StormLengthCurve {
    pub length: Option<f64>,
    pub c: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StormAbacus {
    pub depths: Vec<[f64; 3]>,
    pub lengths: Vec<StormLengthCurve>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StormCurves {
    pub edge: StormAbacus,
}

/// Storm-water rules read from `nbr.json` (`storm` section, NBR 10844).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StormRules {
    pub default_rain: f64,
    pub default_rain_max_area: f64,
    pub min_downpipe: f64,
    pub min_slope: f64,
    pub roughness: Vec<StormRoughness>,
    pub diameter_axis: [f64; 2],
    pub depth_range: [f64; 2],
    pub min_length: f64,
    pub downpipe_curves: StormCurves,
}

impl StormRules {
    pub fn for_project(project: &Project) -> Option<Self> {
        section(project, "storm")
    }

    pub fn n_for(&self, material: &str) -> f64 {
        self.roughness
            .iter()
            .find(|r| r.material.eq_ignore_ascii_case(material))
            .or_else(|| self.roughness.first())
            .map_or(0.011, |r| r.n)
    }

    /// Horizontal storm collector sizing at **2/3 full** (`y/D <= 0.667`) via Manning's
    /// partially-filled circular section formula (NBR 10844 §5.5).
    /// Returns `(dn_mm, fill_ratio, velocity_m_s)`.
    pub fn horizontal_drain_2_3_full(
        &self,
        flow_l_min: f64,
        slope: f64,
        n: f64,
    ) -> (f64, f64, f64) {
        let q_target = (flow_l_min.max(0.0)) / 60_000.0;
        let s = slope.max(self.min_slope);
        let fill: f64 = 2.0 / 3.0;
        // Central angle theta for fill depth y/D = 2/3: theta = 2 * acos(1 - 2 * 2/3)
        let theta: f64 = 2.0 * (1.0_f64 - 2.0 * fill).acos();
        let candidates = [75.0_f64, 100.0, 150.0, 200.0, 250.0, 300.0];
        let mut chosen = (300.0, 1.0, 0.0);
        for &dn in &candidates {
            let d = dn / 1000.0;
            let area_23 = d * d / 8.0 * (theta - theta.sin());
            let wet_p = d * theta / 2.0;
            let rh = area_23 / wet_p.max(1e-9);
            let q_cap = (area_23 / n.max(1e-6)) * rh.powf(2.0 / 3.0) * s.sqrt();
            if q_cap >= q_target - 1e-9 || dn == 300.0 {
                let ratio = (q_target / q_cap.max(1e-9)) * fill;
                let vel = if area_23 > 0.0 {
                    q_target / (area_23 * (q_target / q_cap.max(1e-9)).clamp(0.05, 1.0))
                } else {
                    0.0
                };
                chosen = (dn, ratio.min(1.0), vel);
                if q_cap >= q_target - 1e-9 {
                    break;
                }
            }
        }
        chosen
    }
}
