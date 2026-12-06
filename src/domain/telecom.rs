//! Structured cabling, voice, Wi-Fi and telecommunications infrastructure
//! (ABNT NBR 14565 / NBR 16264, T-42).
//!
//! Models 19" telecommunications racks (FD / AT), RJ45 data outlets, voice
//! outlets, ceiling Wi-Fi access points, shared cable trays (`RunKind::CableTray`)
//! and horizontal/backbone cables (`RunKind::Cable`) over Trazo's unified 3D
//! [`Run`] geometry.
//!
//! Verifies:
//! - Permanent link length (`≤ 90.0 m` for Cat5e/Cat6/Cat6A copper; `300 m`
//!   OM3, `400 m` OM4, `2000 m` OS2 optical fiber) measured along drawn 3D runs
//!   via shortest-path routing (with 3D Manhattan fallback when not yet routed).
//! - Channel length (`≤ 100.0 m` for copper, with total cords `≤ 10.0 m`).
//! - Patch panel port budget with spare capacity, PoE port count and 19" rack
//!   vertical height in rack units (`U`, EIA-310).
//! - Cable tray (`≤ 50 %`) and telecom conduit (`≤ 40 %`) cross-sectional fill
//!   rates (NBR 14565 §10.2 / TIA-569).
//! - Electromagnetic separation between unshielded copper data runs and parallel
//!   power conduits/conductors (`≥ 50 mm`, NBR 14565 §10.3).
//! - Complete bill of materials (cables and 305 m boxes, patch panels, DIO,
//!   19" racks, horizontal organizers, PDU, keystones, wall plates, patch cords,
//!   cable trays and conduits), CSV export and A3 technical diagram SVG.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::domain::fixtures::{Fixture, FixtureKind};
use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::runs::{Justify, Run, RunGeom, RunKind, RunType};
use crate::domain::verdict::Light;

/// ABNT NBR 14565 maximum copper permanent link length, m.
pub const MAX_COPPER_PERMANENT_LINK_M: f64 = 90.0;
/// ABNT NBR 14565 maximum copper channel length, m.
pub const MAX_COPPER_CHANNEL_M: f64 = 100.0;
/// ABNT NBR 14565 maximum combined patch + work-area cord length, m.
pub const MAX_TOTAL_CORDS_M: f64 = 10.0;
/// ABNT NBR 14565 / TIA-569 maximum cross-sectional fill for cable trays, %.
pub const DEFAULT_MAX_TRAY_FILL_PCT: f64 = 50.0;
/// ABNT NBR 14565 / NBR 5410 maximum cross-sectional fill for conduits (≥ 3 cables), %.
pub const DEFAULT_MAX_CONDUIT_FILL_PCT: f64 = 40.0;
/// Minimum parallel horizontal separation between unshielded copper data and power runs, m.
pub const MIN_EMI_SEPARATION_M: f64 = 0.05;
/// Standard copper horizontal cable box length, m (1000 ft).
pub const COPPER_BOX_LENGTH_M: f64 = 305.0;
/// Standard commercial cable tray section length, m.
pub const CABLE_TRAY_BAR_LENGTH_M: f64 = 3.0;
/// Default waste/cut allowance on cable & tray shopping lists, %.
pub const DEFAULT_TELECOM_WASTE_PCT: f64 = 10.0;
/// Commercial 19" rack sizes in rack units (EIA-310).
const COMMERCIAL_RACK_U: [u32; 9] = [6, 8, 12, 16, 20, 24, 32, 42, 44];

/// System name prefix used for auto-generated telecom cable trays.
pub const SYSTEM_TELECOM_TRAY: &str = "Telecom · Eletrocalha";
/// System name prefix used for auto-generated telecom horizontal cabling.
pub const SYSTEM_TELECOM_CABLE: &str = "Telecom · Cabeamento";

/// Supported structured-cabling transmission media (ABNT NBR 14565).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum CableCategory {
    Cat5e,
    #[default]
    Cat6,
    Cat6A,
    FiberOm3,
    FiberOm4,
    FiberOs2,
}

impl CableCategory {
    pub const ALL: [Self; 6] = [
        Self::Cat5e,
        Self::Cat6,
        Self::Cat6A,
        Self::FiberOm3,
        Self::FiberOm4,
        Self::FiberOs2,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cat5e => "Cat5e UTP (1 Gbps · 100 MHz)",
            Self::Cat6 => "Cat6 UTP (1/10 Gbps · 250 MHz)",
            Self::Cat6A => "Cat6A F/UTP (10 Gbps · 500 MHz)",
            Self::FiberOm3 => "Fibra Óptica MMF OM3 (10G · 300 m)",
            Self::FiberOm4 => "Fibra Óptica MMF OM4 (10–40G · 400 m)",
            Self::FiberOs2 => "Fibra Óptica SMF OS2 (Monomodo · 2000 m)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Cat5e => "Cat5e",
            Self::Cat6 => "Cat6",
            Self::Cat6A => "Cat6A",
            Self::FiberOm3 => "Fibra OM3",
            Self::FiberOm4 => "Fibra OM4",
            Self::FiberOs2 => "Fibra OS2",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Cat5e => "cat5e",
            Self::Cat6 => "cat6",
            Self::Cat6A => "cat6a",
            Self::FiberOm3 => "fibra_om3",
            Self::FiberOm4 => "fibra_om4",
            Self::FiberOs2 => "fibra_os2",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().replace('-', "_").as_str() {
            "cat5e" | "cat_5e" | "5e" => Some(Self::Cat5e),
            "cat6" | "cat_6" | "6" => Some(Self::Cat6),
            "cat6a" | "cat_6a" | "6a" => Some(Self::Cat6A),
            "om3" | "fibra_om3" | "fiber_om3" | "mmf_om3" => Some(Self::FiberOm3),
            "om4" | "fibra_om4" | "fiber_om4" | "mmf_om4" => Some(Self::FiberOm4),
            "os2" | "fibra_os2" | "fiber_os2" | "smf" | "monomodo" | "fibra" => {
                Some(Self::FiberOs2)
            }
            _ => None,
        }
    }

    pub fn is_fiber(self) -> bool {
        matches!(self, Self::FiberOm3 | Self::FiberOm4 | Self::FiberOs2)
    }

    /// Whether the cable jacket carries electromagnetic shielding (F/UTP, S/FTP or dielectric fiber).
    pub fn is_shielded_or_dielectric(self) -> bool {
        matches!(
            self,
            Self::Cat6A | Self::FiberOm3 | Self::FiberOm4 | Self::FiberOs2
        )
    }

    /// Typical outer cable diameter, mm.
    pub fn outer_diameter_mm(self) -> f64 {
        match self {
            Self::Cat5e => 5.2,
            Self::Cat6 => 6.0,
            Self::Cat6A => 7.5,
            Self::FiberOm3 | Self::FiberOm4 | Self::FiberOs2 => 3.0,
        }
    }

    /// Outer cross-sectional area of a single cable, mm².
    pub fn area_mm2(self) -> f64 {
        let r = self.outer_diameter_mm() * 0.5;
        std::f64::consts::PI * r * r
    }

    /// Minimum installation bend radius (ABNT NBR 14565: 4×OD UTP, 10×OD fiber), mm.
    pub fn min_bend_radius_mm(self) -> f64 {
        let factor = if self.is_fiber() { 10.0 } else { 4.0 };
        self.outer_diameter_mm() * factor
    }

    /// Maximum permanent link length under ABNT NBR 14565, m.
    pub fn permanent_link_limit_m(self) -> f64 {
        match self {
            Self::Cat5e | Self::Cat6 | Self::Cat6A => MAX_COPPER_PERMANENT_LINK_M,
            Self::FiberOm3 => 300.0,
            Self::FiberOm4 => 400.0,
            Self::FiberOs2 => 2000.0,
        }
    }

    /// Maximum channel length (link + cords) under ABNT NBR 14565, m.
    pub fn channel_limit_m(self) -> f64 {
        match self {
            Self::Cat5e | Self::Cat6 | Self::Cat6A => MAX_COPPER_CHANNEL_M,
            Self::FiberOm3 => 300.0,
            Self::FiberOm4 => 400.0,
            Self::FiberOs2 => 2000.0,
        }
    }

    /// IFC4 `IfcCableSegmentTypeEnum` predefined type for this medium.
    #[allow(dead_code)]
    pub fn ifc_predefined_type(self) -> &'static str {
        if self.is_fiber() {
            ".OPTICALCABLESEGMENT."
        } else {
            ".CABLESEGMENT."
        }
    }
}

/// Optional per-fixture overrides for telecom outlets or racks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelecomOutletOverride {
    /// Custom number of ports (e.g. 1, 2 or 4 RJ45 jacks) at this outlet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ports: Option<u32>,
    /// Override project default cable category for links terminating here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<CableCategory>,
    /// Explicit rack fixture ID serving this outlet (default: nearest rack).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rack_id: Option<u64>,
    /// Optional custom identification tag (e.g. `AT-01`, `D-01`, `RACK-TI`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl TelecomOutletOverride {
    pub fn is_empty(&self) -> bool {
        self.ports.is_none()
            && self.category.is_none()
            && self.rack_id.is_none()
            && self
                .label
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
    }
}

fn default_ports_per_data() -> u32 {
    2
}
fn default_ports_per_voice() -> u32 {
    1
}
fn default_patch_panel_ports() -> u32 {
    24
}
fn default_spare_port_pct() -> f64 {
    20.0
}
fn default_patch_cord_m() -> f64 {
    3.0
}
fn default_work_area_cord_m() -> f64 {
    5.0
}
fn default_slack_m() -> f64 {
    2.5
}
fn default_tray_elevation_m() -> f64 {
    2.55
}
fn default_tray_width_mm() -> f64 {
    100.0
}
fn default_tray_height_mm() -> f64 {
    50.0
}
fn default_max_tray_fill_pct() -> f64 {
    DEFAULT_MAX_TRAY_FILL_PCT
}
fn default_max_conduit_fill_pct() -> f64 {
    DEFAULT_MAX_CONDUIT_FILL_PCT
}
fn default_true() -> bool {
    true
}

/// Project-wide structured cabling settings (ABNT NBR 14565, T-42).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelecomSettings {
    /// Default horizontal cabling medium (`Cat6` by default).
    #[serde(default)]
    pub default_category: CableCategory,
    /// Default RJ45 ports per `DataPoint` (NBR 14565 §6.2.2 recommends 2 per work area).
    #[serde(default = "default_ports_per_data")]
    pub ports_per_data_outlet: u32,
    /// Default ports per `VoicePoint` (1 RJ45/RJ11 port).
    #[serde(default = "default_ports_per_voice")]
    pub ports_per_voice_outlet: u32,
    /// Commercial 19" patch panel size: 12, 24 or 48 ports.
    #[serde(default = "default_patch_panel_ports")]
    pub patch_panel_ports: u32,
    /// Spare capacity reserve applied to patch panels and switches, %.
    #[serde(default = "default_spare_port_pct")]
    pub spare_port_pct: f64,
    /// Patch cord length inside the 19" rack, m (NBR 14565: patch + work-area ≤ 10 m).
    #[serde(default = "default_patch_cord_m")]
    pub patch_cord_m: f64,
    /// Work-area equipment cord length at the outlet, m.
    #[serde(default = "default_work_area_cord_m")]
    pub work_area_cord_m: f64,
    /// Service loop / technical slack per permanent link (rack + outlet), m.
    #[serde(default = "default_slack_m")]
    pub slack_m: f64,
    /// Ceiling-plenum elevation of horizontal cable trays, m above floor.
    #[serde(default = "default_tray_elevation_m")]
    pub tray_elevation_m: f64,
    /// Cable tray width, mm (commercial: 50, 100, 150, 200, 300 mm).
    #[serde(default = "default_tray_width_mm")]
    pub tray_width_mm: f64,
    /// Cable tray height, mm (commercial: 50, 75, 100 mm).
    #[serde(default = "default_tray_height_mm")]
    pub tray_height_mm: f64,
    /// Maximum allowed tray cross-section fill, % (default 50 %).
    #[serde(default = "default_max_tray_fill_pct")]
    pub max_tray_fill_pct: f64,
    /// Maximum allowed conduit cross-section fill, % (default 40 %).
    #[serde(default = "default_max_conduit_fill_pct")]
    pub max_conduit_fill_pct: f64,
    /// Show telecom tags (`R1`, `D1`, `V1`, `AP1`) on floor plan & exports.
    #[serde(default = "default_true")]
    pub show_on_plan: bool,
    /// Per-fixture overrides keyed by `Fixture::id`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outlet_overrides: BTreeMap<u64, TelecomOutletOverride>,
}

impl Default for TelecomSettings {
    fn default() -> Self {
        Self {
            default_category: CableCategory::Cat6,
            ports_per_data_outlet: default_ports_per_data(),
            ports_per_voice_outlet: default_ports_per_voice(),
            patch_panel_ports: default_patch_panel_ports(),
            spare_port_pct: default_spare_port_pct(),
            patch_cord_m: default_patch_cord_m(),
            work_area_cord_m: default_work_area_cord_m(),
            slack_m: default_slack_m(),
            tray_elevation_m: default_tray_elevation_m(),
            tray_width_mm: default_tray_width_mm(),
            tray_height_mm: default_tray_height_mm(),
            max_tray_fill_pct: default_max_tray_fill_pct(),
            max_conduit_fill_pct: default_max_conduit_fill_pct(),
            show_on_plan: true,
            outlet_overrides: BTreeMap::new(),
        }
    }
}

impl TelecomSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn normalized_patch_panel_ports(&self) -> u32 {
        match self.patch_panel_ports {
            0..=16 => 12,
            17..=36 => 24,
            _ => 48,
        }
    }

    pub fn total_cords_m(&self) -> f64 {
        self.patch_cord_m.max(0.0) + self.work_area_cord_m.max(0.0)
    }

    pub fn default_ports_for(&self, kind: FixtureKind) -> u32 {
        match kind {
            FixtureKind::DataPoint => self.ports_per_data_outlet.clamp(1, 8),
            FixtureKind::VoicePoint => self.ports_per_voice_outlet.clamp(1, 4),
            FixtureKind::WifiAp => 1,
            _ => 0,
        }
    }
}

/// Summary of one auto-placed telecom points run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TelecomPlacementReport {
    pub racks: usize,
    pub data_points: usize,
    pub voice_points: usize,
    pub wifi_aps: usize,
}

impl TelecomPlacementReport {
    pub fn total(self) -> usize {
        self.racks + self.data_points + self.voice_points + self.wifi_aps
    }
}

/// One routed or estimated horizontal telecom link from a rack to an outlet.
#[derive(Clone, Debug, PartialEq)]
pub struct TelecomLinkReport {
    pub outlet_id: u64,
    pub tag: String,
    pub kind: FixtureKind,
    pub room: String,
    pub rack_id: Option<u64>,
    pub rack_tag: String,
    pub ports: u32,
    pub is_poe: bool,
    pub category: CableCategory,
    /// True when measured along drawn 3D `RunKind::Cable` / `RunKind::CableTray` paths.
    pub routed_via_runs: bool,
    /// Raw 3D cable path length between rack and outlet (without slack), m.
    pub path_length_m: f64,
    /// Permanent link length (`path_length_m + slack_m`), m.
    pub permanent_link_m: f64,
    /// Normative permanent link limit, m (`90 m` copper; `300/400/2000 m` fiber).
    pub permanent_link_limit_m: f64,
    /// Channel length (`permanent_link_m + patch_cord_m + work_area_cord_m`), m.
    pub channel_m: f64,
    /// Normative channel limit, m (`100 m` copper; `300/400/2000 m` fiber).
    pub channel_limit_m: f64,
    /// Total cable length across all ports at this outlet (`permanent_link_m × ports`), m.
    pub total_cable_m: f64,
    pub permanent_link_light: Light,
    pub channel_light: Light,
    pub light: Light,
}

/// Rack 19" equipment slot for elevation diagram & BOM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RackSlotItem {
    pub label: String,
    pub units_u: u32,
    pub kind: &'static str,
}

/// Port budget and 19" U-sizing summary for one telecom rack (FD/AT).
#[derive(Clone, Debug, PartialEq)]
pub struct TelecomRackReport {
    pub rack_id: Option<u64>,
    pub tag: String,
    pub room: String,
    pub present_on_plan: bool,
    pub outlet_count: usize,
    pub data_ports: u32,
    pub voice_ports: u32,
    pub wifi_poe_ports: u32,
    pub fiber_ports: u32,
    pub active_copper_ports: u32,
    pub total_active_ports: u32,
    pub design_ports_with_spare: u32,
    pub patch_panel_size: u32,
    pub patch_panel_count: u32,
    pub installed_patch_ports: u32,
    pub port_utilisation_pct: f64,
    pub switch_count: u32,
    pub dio_count: u32,
    pub organizer_count: u32,
    pub required_u: u32,
    pub recommended_rack_u: u32,
    pub slots: Vec<RackSlotItem>,
    pub total_cable_m: f64,
    pub worst_link_m: f64,
}

/// Cross-sectional fill check for one cable tray or telecom conduit `Run`.
#[derive(Clone, Debug, PartialEq)]
pub struct PathwayFillCheck {
    pub run_id: u64,
    pub kind: RunKind,
    pub type_name: String,
    pub system: String,
    pub length_m: f64,
    pub cable_count: usize,
    pub cable_area_mm2: f64,
    pub pathway_area_mm2: f64,
    pub fill_pct: f64,
    pub limit_pct: f64,
    pub light: Light,
}

/// Electromagnetic separation warning between parallel unshielded data and power runs.
#[derive(Clone, Debug, PartialEq)]
pub struct EmiProximityWarning {
    pub data_run_id: u64,
    pub power_label: String,
    pub distance_m: f64,
    pub required_m: f64,
}

/// One row of the structured-cabling shopping list.
#[derive(Clone, Debug, PartialEq)]
pub struct TelecomShoppingItem {
    pub category: &'static str,
    pub description: String,
    pub specification: String,
    pub quantity: f64,
    pub unit: &'static str,
    /// Optional commercial packaging note (e.g. "2 caixa(s) de 305 m").
    pub packaging: String,
}

/// Complete ABNT NBR 14565 structured cabling analysis report.
#[derive(Clone, Debug, PartialEq)]
pub struct TelecomReport {
    pub settings: TelecomSettings,
    pub racks: Vec<TelecomRackReport>,
    pub links: Vec<TelecomLinkReport>,
    pub pathway_checks: Vec<PathwayFillCheck>,
    pub emi_warnings: Vec<EmiProximityWarning>,
    pub shopping_list: Vec<TelecomShoppingItem>,
    pub cable_runs_count: usize,
    pub tray_runs_count: usize,
    pub total_tray_length_m: f64,
    pub total_conduit_length_m: f64,
    pub total_ports: u32,
    pub total_cable_net_m: f64,
    pub total_cable_with_waste_m: f64,
    pub worst_permanent_link_m: f64,
    pub worst_channel_m: f64,
    pub failing_links: usize,
    pub warning_links: usize,
    pub missing_rack: bool,
    pub cords_exceed_limit: bool,
    pub overall_light: Light,
    pub summary: String,
    pub warnings: Vec<String>,
}

impl Default for TelecomReport {
    fn default() -> Self {
        Self {
            settings: TelecomSettings::default(),
            racks: Vec::new(),
            links: Vec::new(),
            pathway_checks: Vec::new(),
            emi_warnings: Vec::new(),
            shopping_list: Vec::new(),
            cable_runs_count: 0,
            tray_runs_count: 0,
            total_tray_length_m: 0.0,
            total_conduit_length_m: 0.0,
            total_ports: 0,
            total_cable_net_m: 0.0,
            total_cable_with_waste_m: 0.0,
            worst_permanent_link_m: 0.0,
            worst_channel_m: 0.0,
            failing_links: 0,
            warning_links: 0,
            missing_rack: false,
            cords_exceed_limit: false,
            overall_light: Light::Green,
            summary: String::new(),
            warnings: Vec::new(),
        }
    }
}

impl TelecomReport {
    pub fn has_equipment(&self) -> bool {
        !self.links.is_empty()
            || self.racks.iter().any(|r| r.present_on_plan)
            || self.cable_runs_count > 0
            || self.tray_runs_count > 0
    }
}

#[derive(Clone, Copy, Debug)]
struct Node3 {
    x: f64,
    y: f64,
    z: f64,
}

impl Node3 {
    fn dist(self, other: Self) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        let dz = self.z - other.z;
        (dx * dx + dy * dy + dz * dz).sqrt()
    }
}

#[derive(Clone, Copy, Debug)]
struct HeapState {
    cost: f64,
    node: usize,
}

impl PartialEq for HeapState {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node && self.cost.to_bits() == other.cost.to_bits()
    }
}
impl Eq for HeapState {}

impl Ord for HeapState {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| self.node.cmp(&other.node))
    }
}

impl PartialOrd for HeapState {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct TelecomGraph {
    nodes: Vec<Node3>,
    /// adjacency[u] = Vec<(v, length_m, run_id)>
    adj: Vec<Vec<(usize, f64, u64)>>,
}

impl TelecomGraph {
    fn build(project: &Project) -> Self {
        let base_z = project.active_floor_z_m();
        let mut nodes: Vec<Node3> = Vec::new();
        let mut adj: Vec<Vec<(usize, f64, u64)>> = Vec::new();
        let snap_tol = 0.08;

        let find_or_insert =
            |nodes: &mut Vec<Node3>, adj: &mut Vec<Vec<(usize, f64, u64)>>, p: Node3| -> usize {
                for (idx, existing) in nodes.iter().enumerate() {
                    if existing.dist(p) <= snap_tol {
                        return idx;
                    }
                }
                let idx = nodes.len();
                nodes.push(p);
                adj.push(Vec::new());
                idx
            };

        let telecom_runs: Vec<&Run> = project
            .runs
            .iter()
            .filter(|r| is_telecom_pathway_run(r))
            .collect();

        // Collect all run endpoints and project mid-span T-junctions where another run terminates.
        let mut raw_segments: Vec<(u64, Node3, Node3)> = Vec::new();
        for run in &telecom_runs {
            let ty = project.resolve_run_type(run);
            let geom = RunGeom::of(base_z, run, &ty);
            let a = Node3 {
                x: geom.a[0],
                y: geom.a[1],
                z: geom.a[2],
            };
            let b = Node3 {
                x: geom.b[0],
                y: geom.b[1],
                z: geom.b[2],
            };
            if a.dist(b) > 0.005 {
                raw_segments.push((run.id, a, b));
            }
        }

        // Split any segment where another endpoint lands along its interior (T-junction on a tray).
        let endpoints: Vec<Node3> = raw_segments.iter().flat_map(|(_, a, b)| [*a, *b]).collect();
        for &(run_id, a, b) in &raw_segments {
            let ab = Node3 {
                x: b.x - a.x,
                y: b.y - a.y,
                z: b.z - a.z,
            };
            let len_sq = ab.x * ab.x + ab.y * ab.y + ab.z * ab.z;
            if len_sq < 1e-8 {
                continue;
            }
            let mut ts = vec![0.0_f64, 1.0_f64];
            for &ep in &endpoints {
                let apx = ep.x - a.x;
                let apy = ep.y - a.y;
                let apz = ep.z - a.z;
                let t = (apx * ab.x + apy * ab.y + apz * ab.z) / len_sq;
                if t > 0.01 && t < 0.99 {
                    let proj = Node3 {
                        x: a.x + t * ab.x,
                        y: a.y + t * ab.y,
                        z: a.z + t * ab.z,
                    };
                    if proj.dist(ep) <= 0.12 {
                        ts.push(t);
                    }
                }
            }
            ts.sort_by(f64::total_cmp);
            ts.dedup_by(|u, v| (*u - *v).abs() < 1e-4);
            for w in ts.windows(2) {
                let p0 = Node3 {
                    x: a.x + w[0] * ab.x,
                    y: a.y + w[0] * ab.y,
                    z: a.z + w[0] * ab.z,
                };
                let p1 = Node3 {
                    x: a.x + w[1] * ab.x,
                    y: a.y + w[1] * ab.y,
                    z: a.z + w[1] * ab.z,
                };
                let d = p0.dist(p1);
                if d > 0.005 {
                    let u = find_or_insert(&mut nodes, &mut adj, p0);
                    let v = find_or_insert(&mut nodes, &mut adj, p1);
                    if u != v {
                        adj[u].push((v, d, run_id));
                        adj[v].push((u, d, run_id));
                    }
                }
            }
        }

        Self { nodes, adj }
    }

    fn nearest_node(&self, target: Node3, max_xy: f64, max_z: f64) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (idx, n) in self.nodes.iter().enumerate() {
            let dxy = ((n.x - target.x).powi(2) + (n.y - target.y).powi(2)).sqrt();
            let dz = (n.z - target.z).abs();
            if dxy <= max_xy && dz <= max_z {
                let d = n.dist(target);
                if best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((idx, d));
                }
            }
        }
        best
    }

    /// Shortest 3D path from `start` to `goal` over telecom runs, returning `(length_m, traversed_run_ids)`.
    fn shortest_path(&self, start: Node3, goal: Node3) -> Option<(f64, Vec<u64>)> {
        let (s_idx, s_snap) = self.nearest_node(start, 0.45, 0.70)?;
        let (g_idx, g_snap) = self.nearest_node(goal, 0.55, 1.50)?;
        let n = self.nodes.len();
        let mut dist = vec![f64::INFINITY; n];
        let mut prev: Vec<Option<(usize, u64)>> = vec![None; n];
        let mut heap = BinaryHeap::new();
        dist[s_idx] = 0.0;
        heap.push(HeapState {
            cost: 0.0,
            node: s_idx,
        });

        while let Some(HeapState { cost, node }) = heap.pop() {
            if cost > dist[node] + 1e-9 {
                continue;
            }
            if node == g_idx {
                break;
            }
            for &(next, w, run_id) in &self.adj[node] {
                let nc = cost + w;
                if nc + 1e-9 < dist[next] {
                    dist[next] = nc;
                    prev[next] = Some((node, run_id));
                    heap.push(HeapState {
                        cost: nc,
                        node: next,
                    });
                }
            }
        }

        if !dist[g_idx].is_finite() {
            return None;
        }
        let mut used_runs = Vec::new();
        let mut cur = g_idx;
        while let Some((p, run_id)) = prev[cur] {
            if !used_runs.contains(&run_id) {
                used_runs.push(run_id);
            }
            cur = p;
        }
        Some((dist[g_idx] + s_snap + g_snap, used_runs))
    }
}

fn is_telecom_pathway_run(run: &Run) -> bool {
    match run.kind {
        RunKind::Cable => true,
        // Power trays (T-40) carry the electrical circuits, never data.
        RunKind::CableTray => !crate::domain::electrical::trays::is_power_tray(run),
        RunKind::Conduit => {
            let sys = run.system.to_lowercase();
            sys.contains("telecom")
                || sys.contains("dados")
                || sys.contains("rede")
                || sys.contains("voz")
                || sys.contains("fibra")
                || sys.contains("lógica")
                || sys.contains("logica")
                || run
                    .params
                    .get("telecom_auto")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
        }
        _ => false,
    }
}

fn fixture_z_m(fixture: &Fixture, wall_height: f64) -> f64 {
    match fixture.kind {
        FixtureKind::WifiAp => (wall_height - 0.05).max(2.2),
        FixtureKind::TelecomRack => fixture
            .electrical
            .map(|e| e.height_m)
            .filter(|h| *h > 0.05)
            .unwrap_or(1.20),
        _ => fixture
            .electrical
            .map(|e| e.height_m)
            .filter(|h| *h >= 0.05)
            .unwrap_or(0.30),
    }
}

fn manhattan_3d_path_m(a: Point, za: f64, b: Point, zb: f64, tray_z: f64) -> f64 {
    let horiz = (a.x - b.x).abs() + (a.y - b.y).abs();
    let vert = (tray_z - za).abs() + (tray_z - zb).abs();
    horiz + vert
}

/// Computes commercial 19" rack height in U from active ports and equipment list.
pub fn size_rack_19_inch(
    active_copper_ports: u32,
    fiber_ports: u32,
    patch_panel_size: u32,
    spare_pct: f64,
) -> (u32, u32, u32, u32, u32, u32, Vec<RackSlotItem>) {
    let pp_size = match patch_panel_size {
        0..=16 => 12,
        17..=36 => 24,
        _ => 48,
    };
    let factor = 1.0 + spare_pct.clamp(0.0, 100.0) / 100.0;
    let design_copper = if active_copper_ports == 0 {
        0
    } else {
        (f64::from(active_copper_ports) * factor).ceil() as u32
    };
    let patch_panels = if design_copper == 0 {
        if fiber_ports == 0 { 1 } else { 0 }
    } else {
        design_copper.div_ceil(pp_size)
    };
    let pp_u_each = if pp_size >= 48 { 2 } else { 1 };
    let dio_count = if fiber_ports > 0 {
        fiber_ports.div_ceil(24)
    } else {
        0
    };
    let total_design_ports = design_copper + fiber_ports;
    let switch_ports = if pp_size >= 48 && total_design_ports > 24 {
        48
    } else {
        24
    };
    let switch_count = total_design_ports.max(1).div_ceil(switch_ports);
    let organizer_count = patch_panels + dio_count;

    let mut slots = Vec::new();
    slots.push(RackSlotItem {
        label: "Régua de tomadas 19\" (PDU 8T)".to_owned(),
        units_u: 1,
        kind: "pdu",
    });
    for i in 1..=dio_count {
        slots.push(RackSlotItem {
            label: format!("DIO Óptico #{i} (24 FO)"),
            units_u: 1,
            kind: "dio",
        });
        slots.push(RackSlotItem {
            label: format!("Guia de cabos horizontal #{i}"),
            units_u: 1,
            kind: "organizer",
        });
    }
    for i in 1..=patch_panels {
        slots.push(RackSlotItem {
            label: format!("Patch Panel #{i} ({pp_size}p)"),
            units_u: pp_u_each,
            kind: "patch_panel",
        });
        slots.push(RackSlotItem {
            label: format!("Guia de cabos 1U #{i}"),
            units_u: 1,
            kind: "organizer",
        });
    }
    for i in 1..=switch_count {
        slots.push(RackSlotItem {
            label: format!("Switch Gigabit/PoE #{i} ({switch_ports}p)"),
            units_u: 1,
            kind: "switch",
        });
    }
    slots.push(RackSlotItem {
        label: "Bandeja 19\" (ONT / Roteador / NVR)".to_owned(),
        units_u: 2,
        kind: "shelf",
    });
    slots.push(RackSlotItem {
        label: "No-break / UPS 19\"".to_owned(),
        units_u: 2,
        kind: "ups",
    });

    let net_u: u32 = slots.iter().map(|s| s.units_u).sum();
    let reserve_u = ((f64::from(net_u) * 0.25).ceil() as u32).max(2);
    let required_u = net_u + reserve_u;
    let recommended_u = COMMERCIAL_RACK_U
        .iter()
        .copied()
        .find(|&u| u >= required_u)
        .unwrap_or(44);
    (
        patch_panels,
        switch_count,
        dio_count,
        organizer_count,
        required_u,
        recommended_u,
        slots,
    )
}

fn decimal(value: f64, places: usize) -> String {
    format!("{value:.places$}").replace('.', ",")
}

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Shortest horizontal distance between two 2D segments `a0-a1` and `b0-b1`.
fn segment_distance_2d(a0: Point, a1: Point, b0: Point, b1: Point) -> f64 {
    use crate::domain::geometry::distance_to_segment;
    // Check if segments intersect first.
    let cross =
        |o: Point, p: Point, q: Point| (p.x - o.x) * (q.y - o.y) - (p.y - o.y) * (q.x - o.x);
    let d1 = cross(a0, a1, b0);
    let d2 = cross(a0, a1, b1);
    let d3 = cross(b0, b1, a0);
    let d4 = cross(b0, b1, a1);
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return 0.0;
    }
    distance_to_segment(a0, b0, b1)
        .min(distance_to_segment(a1, b0, b1))
        .min(distance_to_segment(b0, a0, a1))
        .min(distance_to_segment(b1, a0, a1))
}

/// Whether two 2D segments are roughly parallel (`|cos θ| ≥ 0.85`) and overlap by ≥ 0.40 m.
fn parallel_overlap_m(a0: Point, a1: Point, b0: Point, b1: Point) -> f64 {
    let la = a0.distance(a1);
    let lb = b0.distance(b1);
    if la < 0.30 || lb < 0.30 {
        return 0.0;
    }
    let ux = (a1.x - a0.x) / la;
    let uy = (a1.y - a0.y) / la;
    let vx = (b1.x - b0.x) / lb;
    let vy = (b1.y - b0.y) / lb;
    if (ux * vx + uy * vy).abs() < 0.85 {
        return 0.0;
    }
    let t0 = (b0.x - a0.x) * ux + (b0.y - a0.y) * uy;
    let t1 = (b1.x - a0.x) * ux + (b1.y - a0.y) * uy;
    let lo = t0.min(t1).max(0.0);
    let hi = t0.max(t1).min(la);
    (hi - lo).max(0.0)
}

impl Project {
    /// Returns all telecommunications fixtures on the active storey.
    pub fn telecom_devices(&self) -> impl Iterator<Item = &Fixture> {
        self.fixtures.iter().filter(|f| f.kind.is_telecom())
    }

    /// Generates recommended NBR 14565 / NBR 16264 telecom points (19" rack,
    /// RJ45 data points, voice point, ceiling Wi-Fi AP) for rooms that do not
    /// have them yet.
    pub fn generate_telecom_points(&mut self) -> TelecomPlacementReport {
        let mut report = TelecomPlacementReport::default();
        if self.rooms.is_empty() {
            return report;
        }

        // 1. Place a 19" Telecom Rack if none exists on the active storey.
        let has_rack = self
            .fixtures
            .iter()
            .any(|f| f.kind == FixtureKind::TelecomRack);
        if !has_rack {
            let preferred = self
                .rooms
                .iter()
                .find(|r| {
                    let n = r.display_name().to_lowercase();
                    n.contains("servi")
                        || n.contains("hall")
                        || n.contains("circula")
                        || n.contains("escrit")
                        || n.contains("ti")
                        || n.contains("rack")
                        || n.contains("técnic")
                        || n.contains("tecnic")
                })
                .or_else(|| self.rooms.first())
                .cloned();
            if let Some(room) = preferred
                && let Some((lo, hi)) = self.room_bounds(&room)
            {
                let (w, d) = FixtureKind::TelecomRack.default_size();
                let pos = Point::new(
                    (lo.x + w * 0.5 + 0.15).min((lo.x + hi.x) * 0.5),
                    (lo.y + d * 0.5 + 0.15).min((lo.y + hi.y) * 0.5),
                );
                if self
                    .add_fixture(FixtureKind::TelecomRack, pos, w, d, 0)
                    .is_some()
                {
                    report.racks += 1;
                }
            }
        }

        // 2. Place RJ45 data outlets in habitable / work rooms lacking one.
        let rooms_snapshot = self.rooms.clone();
        for room in &rooms_snapshot {
            let name = room.display_name().to_lowercase();
            let room_area = self.room_area(room).unwrap_or(0.0);
            let is_wet_or_circ = name.contains("banheiro")
                || name.contains("lavabo")
                || name.contains("wc")
                || name.contains("circula")
                || name.contains("hall")
                || name.contains("corredor")
                || name.contains("garagem")
                || name.contains("varanda")
                || name.contains("sacada");
            let wants_data = !is_wet_or_circ
                && (name.contains("sala")
                    || name.contains("quarto")
                    || name.contains("suíte")
                    || name.contains("suite")
                    || name.contains("dormit")
                    || name.contains("escrit")
                    || name.contains("home")
                    || name.contains("office")
                    || name.contains("recep")
                    || name.contains("atend")
                    || name.contains("reuni")
                    || room_area >= 6.0);
            if wants_data {
                let already = self.fixtures.iter().any(|f| {
                    f.kind == FixtureKind::DataPoint
                        && self.room_for_fixture(f).is_some_and(|r| r.id == room.id)
                });
                if !already && let Some((lo, hi)) = self.room_bounds(room) {
                    let (w, d) = FixtureKind::DataPoint.default_size();
                    let pos = Point::new((lo.x + hi.x) * 0.5, lo.y + d * 0.5 + 0.08);
                    if self
                        .add_fixture(FixtureKind::DataPoint, pos, w, d, 0)
                        .is_some()
                    {
                        report.data_points += 1;
                    }
                }
            }

            let wants_voice = name.contains("escrit")
                || name.contains("office")
                || name.contains("recep")
                || name.contains("sala");
            if wants_voice {
                let already_voice = self.fixtures.iter().any(|f| {
                    f.kind == FixtureKind::VoicePoint
                        && self.room_for_fixture(f).is_some_and(|r| r.id == room.id)
                });
                if !already_voice
                    && report.voice_points == 0
                    && let Some((lo, _hi)) = self.room_bounds(room)
                {
                    let (w, d) = FixtureKind::VoicePoint.default_size();
                    let pos = Point::new(lo.x + w * 0.5 + 0.35, lo.y + d * 0.5 + 0.08);
                    if self
                        .add_fixture(FixtureKind::VoicePoint, pos, w, d, 0)
                        .is_some()
                    {
                        report.voice_points += 1;
                    }
                }
            }
        }

        // 3. Place at least one ceiling Wi-Fi AP near the geometric centroid of rooms.
        let has_wifi = self.fixtures.iter().any(|f| f.kind == FixtureKind::WifiAp);
        if !has_wifi {
            let mut sx = 0.0;
            let mut sy = 0.0;
            let mut total_a = 0.0;
            let mut centers: Vec<Point> = Vec::new();
            for room in &rooms_snapshot {
                let a = self.room_area(room).unwrap_or(0.1).max(0.1);
                if let Some((c, _, _)) = self.room_label_anchor(room) {
                    sx += c.x * a;
                    sy += c.y * a;
                    total_a += a;
                    centers.push(c);
                }
            }
            if !centers.is_empty() {
                let centroid = if total_a > 0.0 {
                    Point::new(sx / total_a, sy / total_a)
                } else {
                    centers[0]
                };
                let ap_pos = centers
                    .iter()
                    .copied()
                    .min_by(|a, b| a.distance(centroid).total_cmp(&b.distance(centroid)))
                    .unwrap_or(centroid);
                let (w, d) = FixtureKind::WifiAp.default_size();
                if self
                    .add_fixture(FixtureKind::WifiAp, ap_pos, w, d, 0)
                    .is_some()
                {
                    report.wifi_aps += 1;
                }
            }
        }

        report
    }

    /// Synthesizes connected 3D `RunKind::CableTray` + `RunKind::Cable` segments
    /// from each 19" rack to its assigned telecom outlets, replacing previous
    /// auto-generated telecom runs while keeping user-drawn runs intact.
    pub fn generate_telecom_runs(&mut self) -> Result<usize, String> {
        let racks: Vec<Fixture> = self
            .fixtures
            .iter()
            .copied()
            .filter(|f| f.kind == FixtureKind::TelecomRack)
            .collect();
        if racks.is_empty() {
            return Err(
                "Insira um Rack 19\" de telecom (ou gere os pontos telecom) antes de lançar a rede 3D."
                    .to_owned(),
            );
        }
        let outlets: Vec<Fixture> = self
            .fixtures
            .iter()
            .copied()
            .filter(|f| {
                matches!(
                    f.kind,
                    FixtureKind::DataPoint | FixtureKind::VoicePoint | FixtureKind::WifiAp
                )
            })
            .collect();
        if outlets.is_empty() {
            return Err("Não há pontos de dados, voz ou Wi-Fi para rotear até o rack.".to_owned());
        }

        // Remove only previous auto-generated telecom runs.
        self.runs.retain(|r| {
            !r.params
                .get("telecom_auto")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        });

        let wall_h = self.wall_height.max(2.2);
        let tray_z = self
            .telecom
            .tray_elevation_m
            .clamp(2.10, (wall_h - 0.10).max(2.10));
        let tray_w_m = (self.telecom.tray_width_mm / 1000.0).clamp(0.05, 0.60);
        let tray_h_m = (self.telecom.tray_height_mm / 1000.0).clamp(0.03, 0.20);
        let tray_type_name = format!(
            "Eletrocalha Telecom {:.0}×{:.0}",
            self.telecom.tray_width_mm, self.telecom.tray_height_mm
        );
        if !self.run_types.iter().any(|t| t.name == tray_type_name) {
            self.run_types.push(RunType {
                name: tray_type_name.clone(),
                kind: RunKind::CableTray,
                width_m: tray_w_m,
                depth_m: tray_h_m,
                round: false,
                material: "Aço galvanizado".to_owned(),
                profile: None,
            });
        }

        let mut added = 0usize;
        let mut push_segment =
            |project: &mut Project,
             kind: RunKind,
             type_name: &str,
             system: &str,
             start: Point,
             z0: f64,
             end: Point,
             z1: f64,
             extra: &[(&str, serde_json::Value)]| {
                let horiz = start.distance(end);
                let dz = (z1 - z0).abs();
                if horiz < 0.01 && dz < 0.01 {
                    return;
                }
                let mut params = BTreeMap::new();
                params.insert("telecom_auto".to_owned(), serde_json::Value::Bool(true));
                for (k, v) in extra {
                    params.insert((*k).to_owned(), v.clone());
                }
                let run = Run {
                    id: 0,
                    kind,
                    type_name: type_name.to_owned(),
                    start: start.rounded(),
                    end: end.rounded(),
                    offset_m: z0,
                    end_offset_m: Some(z1),
                    justify: Justify::Centre,
                    join: true,
                    system: system.to_owned(),
                    layer_id: None,
                    params,
                };
                if project.add_run(run).is_ok() {
                    added += 1;
                }
            };

        // Group outlets by assigned rack.
        let mut by_rack: BTreeMap<u64, Vec<Fixture>> = BTreeMap::new();
        for outlet in &outlets {
            let rack = self
                .telecom
                .outlet_overrides
                .get(&outlet.id)
                .and_then(|o| o.rack_id)
                .and_then(|rid| racks.iter().find(|r| r.id == rid))
                .or_else(|| {
                    racks.iter().min_by(|a, b| {
                        a.center
                            .distance(outlet.center)
                            .total_cmp(&b.center.distance(outlet.center))
                    })
                });
            if let Some(r) = rack {
                by_rack.entry(r.id).or_default().push(*outlet);
            }
        }

        for (rack_id, group) in &by_rack {
            let Some(rack) = racks.iter().find(|r| r.id == *rack_id) else {
                continue;
            };
            let rack_z = fixture_z_m(rack, wall_h);
            // Vertical cable riser inside/above rack up to tray elevation.
            let default_cat = self.telecom.default_category;
            let cable_type_for = |project: &mut Project, cat: CableCategory| -> String {
                let name = format!("Cabo {}", cat.short_label());
                if !project.run_types.iter().any(|t| t.name == name) {
                    let diam_m = (cat.outer_diameter_mm() / 1000.0).max(0.012);
                    project.run_types.push(RunType {
                        name: name.clone(),
                        kind: RunKind::Cable,
                        width_m: diam_m,
                        depth_m: diam_m,
                        round: true,
                        material: if cat.is_fiber() {
                            "Fibra óptica".to_owned()
                        } else {
                            "Cobre UTP/FTP".to_owned()
                        },
                        profile: None,
                    });
                }
                name
            };

            let rack_riser_type = cable_type_for(self, default_cat);
            push_segment(
                self,
                RunKind::Cable,
                &rack_riser_type,
                SYSTEM_TELECOM_CABLE,
                rack.center,
                rack_z,
                rack.center,
                tray_z,
                &[("rack_id", serde_json::json!(rack_id))],
            );

            // Spine cable tray running along X at rack.center.y spanning all served outlets.
            let mut min_x = rack.center.x;
            let mut max_x = rack.center.x;
            for o in group {
                min_x = min_x.min(o.center.x);
                max_x = max_x.max(o.center.x);
            }
            if max_x - min_x > 0.05 {
                let left = Point::new(min_x, rack.center.y);
                let right = Point::new(max_x, rack.center.y);
                // Split spine at rack.center.x if rack is in the middle so graph connects cleanly.
                if rack.center.x - min_x > 0.05 {
                    push_segment(
                        self,
                        RunKind::CableTray,
                        &tray_type_name,
                        SYSTEM_TELECOM_TRAY,
                        rack.center,
                        tray_z,
                        left,
                        tray_z,
                        &[("rack_id", serde_json::json!(rack_id))],
                    );
                }
                if max_x - rack.center.x > 0.05 {
                    push_segment(
                        self,
                        RunKind::CableTray,
                        &tray_type_name,
                        SYSTEM_TELECOM_TRAY,
                        rack.center,
                        tray_z,
                        right,
                        tray_z,
                        &[("rack_id", serde_json::json!(rack_id))],
                    );
                }
            }

            // Branch cable from spine point (outlet.x, rack.y) to outlet (outlet.x, outlet.y) + drop.
            for o in group {
                let ov = self.telecom.outlet_overrides.get(&o.id);
                let cat = ov
                    .and_then(|x| x.category)
                    .unwrap_or(self.telecom.default_category);
                let ctype = cable_type_for(self, cat);
                let oz = fixture_z_m(o, wall_h);
                let tap = Point::new(o.center.x, rack.center.y);
                if tap.distance(o.center) > 0.02 {
                    push_segment(
                        self,
                        RunKind::Cable,
                        &ctype,
                        SYSTEM_TELECOM_CABLE,
                        tap,
                        tray_z,
                        o.center,
                        tray_z,
                        &[
                            ("outlet_id", serde_json::json!(o.id)),
                            ("categoria", serde_json::json!(cat.key())),
                        ],
                    );
                }
                if (tray_z - oz).abs() > 0.02 {
                    push_segment(
                        self,
                        RunKind::Cable,
                        &ctype,
                        SYSTEM_TELECOM_CABLE,
                        o.center,
                        tray_z,
                        o.center,
                        oz,
                        &[
                            ("outlet_id", serde_json::json!(o.id)),
                            ("categoria", serde_json::json!(cat.key())),
                        ],
                    );
                }
            }
        }

        Ok(added)
    }

    /// Runs the full ABNT NBR 14565 structured cabling analysis on the active project.
    pub fn telecom_report(&self) -> TelecomReport {
        let settings = self.telecom.clone();
        let wall_h = self.wall_height.max(2.2);
        let tray_z = settings
            .tray_elevation_m
            .clamp(2.10, (wall_h - 0.10).max(2.10));
        let pp_size = settings.normalized_patch_panel_ports();
        let cords_m = settings.total_cords_m();
        let slack_m = settings.slack_m.max(0.0);

        let racks_fix: Vec<Fixture> = self
            .telecom_devices()
            .copied()
            .filter(|f| f.kind == FixtureKind::TelecomRack)
            .collect();
        let outlets_fix: Vec<Fixture> = self
            .telecom_devices()
            .copied()
            .filter(|f| {
                matches!(
                    f.kind,
                    FixtureKind::DataPoint | FixtureKind::VoicePoint | FixtureKind::WifiAp
                )
            })
            .collect();

        let graph = TelecomGraph::build(self);
        let base_z = self.active_floor_z_m();

        // Count rack tags deterministically in fixture order.
        let mut rack_tags: BTreeMap<u64, String> = BTreeMap::new();
        for (idx, r) in racks_fix.iter().enumerate() {
            let tag = settings
                .outlet_overrides
                .get(&r.id)
                .and_then(|o| o.label.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("R{}", idx + 1));
            rack_tags.insert(r.id, tag);
        }

        // Accumulate cables passing through each Run ID (count, total area mm²).
        let mut run_cable_load: BTreeMap<u64, (usize, f64)> = BTreeMap::new();

        let mut data_seq = 0usize;
        let mut voice_seq = 0usize;
        let mut wifi_seq = 0usize;
        let mut links: Vec<TelecomLinkReport> = Vec::with_capacity(outlets_fix.len());

        // Reference rack point when no rack is placed yet: electrical panel or plan origin.
        let virtual_rack_pos = self
            .fixtures
            .iter()
            .find(|f| f.kind == FixtureKind::Panel)
            .map(|f| f.center)
            .or_else(|| {
                self.rooms
                    .first()
                    .and_then(|r| self.room_label_anchor(r).map(|(c, _, _)| c))
            })
            .unwrap_or(Point::ORIGIN);

        for outlet in &outlets_fix {
            let ov = settings.outlet_overrides.get(&outlet.id);
            let tag = ov
                .and_then(|o| o.label.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| match outlet.kind {
                    FixtureKind::DataPoint => {
                        data_seq += 1;
                        format!("D{data_seq}")
                    }
                    FixtureKind::VoicePoint => {
                        voice_seq += 1;
                        format!("V{voice_seq}")
                    }
                    FixtureKind::WifiAp => {
                        wifi_seq += 1;
                        format!("AP{wifi_seq}")
                    }
                    _ => format!("T{}", outlet.id),
                });
            let ports = ov
                .and_then(|o| o.ports)
                .unwrap_or_else(|| settings.default_ports_for(outlet.kind))
                .clamp(1, 12);
            let category = ov
                .and_then(|o| o.category)
                .unwrap_or(settings.default_category);
            let room = self.room_for_fixture(outlet).map_or_else(
                || "Área externa / circulação".to_owned(),
                |r| r.display_name().to_owned(),
            );

            let assigned_rack = ov
                .and_then(|o| o.rack_id)
                .and_then(|rid| racks_fix.iter().find(|r| r.id == rid))
                .or_else(|| {
                    racks_fix.iter().min_by(|a, b| {
                        a.center
                            .distance(outlet.center)
                            .total_cmp(&b.center.distance(outlet.center))
                    })
                });
            let (rack_id, rack_tag, rack_pos, rack_z) = match assigned_rack {
                Some(r) => (
                    Some(r.id),
                    rack_tags
                        .get(&r.id)
                        .cloned()
                        .unwrap_or_else(|| "R1".to_owned()),
                    r.center,
                    fixture_z_m(r, wall_h),
                ),
                None => (None, "R1 (não inserido)".to_owned(), virtual_rack_pos, 1.20),
            };

            let oz = fixture_z_m(outlet, wall_h);
            let start_node = Node3 {
                x: outlet.center.x,
                y: outlet.center.y,
                z: base_z + oz,
            };
            let goal_node = Node3 {
                x: rack_pos.x,
                y: rack_pos.y,
                z: base_z + rack_z,
            };

            let (routed_via_runs, path_length_m, traversed) =
                if let Some((len, used)) = graph.shortest_path(start_node, goal_node) {
                    (true, len, used)
                } else {
                    (
                        false,
                        manhattan_3d_path_m(outlet.center, oz, rack_pos, rack_z, tray_z),
                        Vec::new(),
                    )
                };

            let cable_area = category.area_mm2() * f64::from(ports);
            for rid in traversed {
                let entry = run_cable_load.entry(rid).or_insert((0, 0.0));
                entry.0 += ports as usize;
                entry.1 += cable_area;
            }

            let permanent_link_m = path_length_m + slack_m;
            let permanent_link_limit_m = category.permanent_link_limit_m();
            let channel_m = if category.is_fiber() {
                permanent_link_m + cords_m.min(4.0)
            } else {
                permanent_link_m + cords_m
            };
            let channel_limit_m = category.channel_limit_m();
            let permanent_link_light =
                Light::from_utilisation(permanent_link_m / permanent_link_limit_m);
            let channel_light = Light::from_utilisation(channel_m / channel_limit_m);
            let light = permanent_link_light.max(channel_light);
            let total_cable_m = permanent_link_m * f64::from(ports);

            links.push(TelecomLinkReport {
                outlet_id: outlet.id,
                tag,
                kind: outlet.kind,
                room,
                rack_id,
                rack_tag,
                ports,
                is_poe: outlet.kind == FixtureKind::WifiAp,
                category,
                routed_via_runs,
                path_length_m,
                permanent_link_m,
                permanent_link_limit_m,
                channel_m,
                channel_limit_m,
                total_cable_m,
                permanent_link_light,
                channel_light,
                light,
            });
        }

        // Build per-rack summaries.
        let mut racks: Vec<TelecomRackReport> = Vec::new();
        let build_rack = |rack_id: Option<u64>,
                          tag: String,
                          room: String,
                          present_on_plan: bool|
         -> TelecomRackReport {
            let served: Vec<&TelecomLinkReport> =
                links.iter().filter(|l| l.rack_id == rack_id).collect();
            let mut data_ports = 0u32;
            let mut voice_ports = 0u32;
            let mut wifi_poe_ports = 0u32;
            let mut fiber_ports = 0u32;
            let mut active_copper_ports = 0u32;
            let mut total_cable_m = 0.0_f64;
            let mut worst_link_m = 0.0_f64;
            for l in &served {
                match l.kind {
                    FixtureKind::DataPoint => data_ports += l.ports,
                    FixtureKind::VoicePoint => voice_ports += l.ports,
                    FixtureKind::WifiAp => wifi_poe_ports += l.ports,
                    _ => {}
                }
                if l.category.is_fiber() {
                    fiber_ports += l.ports;
                } else {
                    active_copper_ports += l.ports;
                }
                total_cable_m += l.total_cable_m;
                worst_link_m = worst_link_m.max(l.permanent_link_m);
            }
            let total_active_ports = data_ports + voice_ports + wifi_poe_ports;
            let factor = 1.0 + settings.spare_port_pct.clamp(0.0, 100.0) / 100.0;
            let design_ports_with_spare = (f64::from(total_active_ports) * factor).ceil() as u32;
            let (
                patch_panel_count,
                switch_count,
                dio_count,
                organizer_count,
                required_u,
                recommended_rack_u,
                slots,
            ) = size_rack_19_inch(
                active_copper_ports,
                fiber_ports,
                pp_size,
                settings.spare_port_pct,
            );
            let installed_patch_ports = patch_panel_count * pp_size + dio_count * 24;
            let port_utilisation_pct = if installed_patch_ports > 0 {
                (f64::from(total_active_ports) / f64::from(installed_patch_ports)) * 100.0
            } else {
                0.0
            };
            TelecomRackReport {
                rack_id,
                tag,
                room,
                present_on_plan,
                outlet_count: served.len(),
                data_ports,
                voice_ports,
                wifi_poe_ports,
                fiber_ports,
                active_copper_ports,
                total_active_ports,
                design_ports_with_spare,
                patch_panel_size: pp_size,
                patch_panel_count,
                installed_patch_ports,
                port_utilisation_pct,
                switch_count,
                dio_count,
                organizer_count,
                required_u,
                recommended_rack_u,
                slots,
                total_cable_m,
                worst_link_m,
            }
        };

        if racks_fix.is_empty() {
            if !links.is_empty() {
                racks.push(build_rack(
                    None,
                    "R1 (não inserido)".to_owned(),
                    "—".to_owned(),
                    false,
                ));
            }
        } else {
            for r in &racks_fix {
                let tag = rack_tags
                    .get(&r.id)
                    .cloned()
                    .unwrap_or_else(|| "R1".to_owned());
                let room = self.room_for_fixture(r).map_or_else(
                    || "Área técnica".to_owned(),
                    |rm| rm.display_name().to_owned(),
                );
                racks.push(build_rack(Some(r.id), tag, room, true));
            }
        }

        // Pathway fill verification on CableTray & telecom Conduit runs.
        let mut pathway_checks: Vec<PathwayFillCheck> = Vec::new();
        let mut cable_runs_count = 0usize;
        let mut tray_runs_count = 0usize;
        let mut total_tray_length_m = 0.0_f64;
        let mut total_conduit_length_m = 0.0_f64;
        let total_ports: u32 = links.iter().map(|l| l.ports).sum();
        let default_bundle_area = f64::from(total_ports) * settings.default_category.area_mm2();

        for run in &self.runs {
            if !is_telecom_pathway_run(run) {
                continue;
            }
            let ty = self.resolve_run_type(run);
            let geom = RunGeom::of(base_z, run, &ty);
            match run.kind {
                RunKind::Cable => {
                    cable_runs_count += 1;
                }
                RunKind::CableTray => {
                    tray_runs_count += 1;
                    let run_len = geom.length();
                    total_tray_length_m += run_len;
                    let pathway_area_mm2 = (ty.width_m * 1000.0) * (ty.depth_m * 1000.0);
                    let (cable_count, cable_area_mm2) = run_cable_load
                        .get(&run.id)
                        .copied()
                        .unwrap_or((total_ports as usize, default_bundle_area));
                    let fill_pct = if pathway_area_mm2 > 1.0 {
                        (cable_area_mm2 / pathway_area_mm2) * 100.0
                    } else {
                        100.0
                    };
                    let limit_pct = settings.max_tray_fill_pct.clamp(20.0, 60.0);
                    let light = Light::from_utilisation(fill_pct / limit_pct);
                    pathway_checks.push(PathwayFillCheck {
                        run_id: run.id,
                        kind: run.kind,
                        type_name: run.type_name.clone(),
                        system: run.system.clone(),
                        length_m: run_len,
                        cable_count,
                        cable_area_mm2,
                        pathway_area_mm2,
                        fill_pct,
                        limit_pct,
                        light,
                    });
                }
                RunKind::Conduit => {
                    let run_len = geom.length();
                    total_conduit_length_m += run_len;
                    let radius_mm = (ty.width_m * 1000.0) * 0.5;
                    let pathway_area_mm2 = std::f64::consts::PI * radius_mm * radius_mm;
                    let (cable_count, cable_area_mm2) =
                        run_cable_load.get(&run.id).copied().unwrap_or((0, 0.0));
                    let fill_pct = if pathway_area_mm2 > 1.0 {
                        (cable_area_mm2 / pathway_area_mm2) * 100.0
                    } else {
                        100.0
                    };
                    let limit_pct = settings.max_conduit_fill_pct.clamp(20.0, 53.0);
                    let light = Light::from_utilisation(fill_pct / limit_pct);
                    pathway_checks.push(PathwayFillCheck {
                        run_id: run.id,
                        kind: run.kind,
                        type_name: run.type_name.clone(),
                        system: run.system.clone(),
                        length_m: run_len,
                        cable_count,
                        cable_area_mm2,
                        pathway_area_mm2,
                        fill_pct,
                        limit_pct,
                        light,
                    });
                }
                _ => {}
            }
        }

        // EMI proximity check: parallel unshielded copper runs vs power runs / conduits.
        let mut emi_warnings: Vec<EmiProximityWarning> = Vec::new();
        if !settings.default_category.is_shielded_or_dielectric() {
            let power_segments: Vec<(String, Point, Point)> = self
                .runs
                .iter()
                .filter(|r| {
                    matches!(r.kind, RunKind::Wire)
                        || (r.kind == RunKind::Conduit && !is_telecom_pathway_run(r))
                })
                .map(|r| (format!("{} #{}", r.kind.label(), r.id), r.start, r.end))
                .chain(self.valid_conduits().filter_map(|c| {
                    let a = self.fixtures.iter().find(|f| f.id == c.from)?;
                    let b = self.fixtures.iter().find(|f| f.id == c.to)?;
                    Some((format!("Eletroduto #{}", c.id), a.center, b.center))
                }))
                .collect();

            for run in &self.runs {
                if !matches!(run.kind, RunKind::Cable | RunKind::CableTray) {
                    continue;
                }
                let run_cat = run
                    .params
                    .get("categoria")
                    .and_then(|v| v.as_str())
                    .and_then(CableCategory::parse)
                    .unwrap_or(settings.default_category);
                if run_cat.is_shielded_or_dielectric() {
                    continue;
                }
                for (plabel, pa, pb) in &power_segments {
                    if parallel_overlap_m(run.start, run.end, *pa, *pb) >= 0.40 {
                        let dist = segment_distance_2d(run.start, run.end, *pa, *pb);
                        if dist < MIN_EMI_SEPARATION_M {
                            emi_warnings.push(EmiProximityWarning {
                                data_run_id: run.id,
                                power_label: plabel.clone(),
                                distance_m: dist,
                                required_m: MIN_EMI_SEPARATION_M,
                            });
                            break;
                        }
                    }
                }
            }
        }

        // Shopping list (BOM).
        let mut shopping_list: Vec<TelecomShoppingItem> = Vec::new();
        let waste_factor = 1.0 + DEFAULT_TELECOM_WASTE_PCT / 100.0;
        let mut cable_by_cat: BTreeMap<CableCategory, (f64, u32)> = BTreeMap::new();
        for l in &links {
            let entry = cable_by_cat.entry(l.category).or_insert((0.0, 0));
            entry.0 += l.total_cable_m;
            entry.1 += l.ports;
        }
        let mut total_cable_net_m = 0.0_f64;
        for (cat, (net_m, _ports)) in &cable_by_cat {
            total_cable_net_m += *net_m;
            let with_waste = net_m * waste_factor;
            let packaging = if cat.is_fiber() {
                format!("Lances de {:.0} m (com 10 % de folga)", with_waste.ceil())
            } else {
                let boxes = (with_waste / COPPER_BOX_LENGTH_M).ceil().max(1.0) as u32;
                format!("{boxes} caixa(s) de 305 m")
            };
            shopping_list.push(TelecomShoppingItem {
                category: "Cabeamento",
                description: format!("Cabo {}", cat.short_label()),
                specification: format!(
                    "{} · Ø{} mm · raio mín. {:.0} mm",
                    cat.label(),
                    decimal(cat.outer_diameter_mm(), 1),
                    cat.min_bend_radius_mm()
                ),
                quantity: (with_waste * 10.0).ceil() / 10.0,
                unit: "m",
                packaging,
            });
        }
        let total_cable_with_waste_m = total_cable_net_m * waste_factor;

        // Racks & active/passive 19" components.
        for r in &racks {
            shopping_list.push(TelecomShoppingItem {
                category: "Rack 19\"",
                description: format!("Rack 19\" {} ({}U)", r.tag, r.recommended_rack_u),
                specification: format!(
                    "Padrão EIA-310 · {} portas ativas ({}U ocupados + reserva)",
                    r.total_active_ports, r.required_u
                ),
                quantity: 1.0,
                unit: "un",
                packaging: format!("{}U × 19\"", r.recommended_rack_u),
            });
            if r.patch_panel_count > 0 {
                shopping_list.push(TelecomShoppingItem {
                    category: "Rack 19\"",
                    description: format!(
                        "Patch Panel 19\" {} portas ({})",
                        r.patch_panel_size,
                        settings.default_category.short_label()
                    ),
                    specification: format!(
                        "Rack {} · {} portas instaladas",
                        r.tag, r.installed_patch_ports
                    ),
                    quantity: f64::from(r.patch_panel_count),
                    unit: "un",
                    packaging: format!("{}U", if r.patch_panel_size >= 48 { 2 } else { 1 }),
                });
            }
            if r.dio_count > 0 {
                shopping_list.push(TelecomShoppingItem {
                    category: "Rack 19\"",
                    description: "Distribuidor Interno Óptico (DIO 19\" 24 FO)".to_owned(),
                    specification: format!("Rack {} · terminação de fibra óptica", r.tag),
                    quantity: f64::from(r.dio_count),
                    unit: "un",
                    packaging: "1U".to_owned(),
                });
            }
            if r.organizer_count > 0 {
                shopping_list.push(TelecomShoppingItem {
                    category: "Rack 19\"",
                    description: "Guia de cabos horizontal 19\" 1U".to_owned(),
                    specification: format!("Rack {} · organização frontal", r.tag),
                    quantity: f64::from(r.organizer_count),
                    unit: "un",
                    packaging: "1U".to_owned(),
                });
            }
            shopping_list.push(TelecomShoppingItem {
                category: "Rack 19\"",
                description: "Régua de tomadas 19\" (PDU 8 tomadas 20 A)".to_owned(),
                specification: format!("Rack {} · alimentação dos ativos", r.tag),
                quantity: 1.0,
                unit: "un",
                packaging: "1U".to_owned(),
            });
        }

        // Outlets, keystones & cords.
        let copper_ports: u32 = links
            .iter()
            .filter(|l| !l.category.is_fiber())
            .map(|l| l.ports)
            .sum();
        if copper_ports > 0 {
            shopping_list.push(TelecomShoppingItem {
                category: "Terminação",
                description: format!(
                    "Conector fêmea RJ45 (Keystone {})",
                    settings.default_category.short_label()
                ),
                specification: "T568A/T568B · 1 keystone por porta nas estações".to_owned(),
                quantity: f64::from(copper_ports),
                unit: "un",
                packaging: "Fêmea RJ45".to_owned(),
            });
            shopping_list.push(TelecomShoppingItem {
                category: "Cordões",
                description: format!(
                    "Patch cord {} ({} m · rack)",
                    settings.default_category.short_label(),
                    decimal(settings.patch_cord_m, 1)
                ),
                specification: "Conexão patch panel ↔ switch".to_owned(),
                quantity: f64::from(copper_ports),
                unit: "un",
                packaging: "Certificado fábrica".to_owned(),
            });
            shopping_list.push(TelecomShoppingItem {
                category: "Cordões",
                description: format!(
                    "Cordão de estação {} ({} m)",
                    settings.default_category.short_label(),
                    decimal(settings.work_area_cord_m, 1)
                ),
                specification: "Conexão tomada RJ45 ↔ equipamento".to_owned(),
                quantity: f64::from(copper_ports),
                unit: "un",
                packaging: "Certificado fábrica".to_owned(),
            });
        }
        let wall_outlets = links
            .iter()
            .filter(|l| matches!(l.kind, FixtureKind::DataPoint | FixtureKind::VoicePoint))
            .count();
        if wall_outlets > 0 {
            shopping_list.push(TelecomShoppingItem {
                category: "Terminação",
                description: "Espelho 4×2\" com suporte para módulos RJ45".to_owned(),
                specification: "Pontos de dados e voz em parede".to_owned(),
                quantity: wall_outlets as f64,
                unit: "un",
                packaging: "4×2\"".to_owned(),
            });
        }
        let wifi_count = links
            .iter()
            .filter(|l| l.kind == FixtureKind::WifiAp)
            .count();
        if wifi_count > 0 {
            shopping_list.push(TelecomShoppingItem {
                category: "Sem fio",
                description: "Ponto de acesso Wi-Fi corporativo/residencial (PoE)".to_owned(),
                specification: "Montagem em teto · alimentação PoE via switch do rack".to_owned(),
                quantity: wifi_count as f64,
                unit: "un",
                packaging: "IEEE 802.3af/at".to_owned(),
            });
        }
        if total_tray_length_m > 0.05 {
            let tray_with_waste = total_tray_length_m * waste_factor;
            let bars = (tray_with_waste / CABLE_TRAY_BAR_LENGTH_M).ceil().max(1.0) as u32;
            shopping_list.push(TelecomShoppingItem {
                category: "Infraestrutura",
                description: format!(
                    "Eletrocalha perfurada {:.0}×{:.0} mm (aço galvanizado)",
                    settings.tray_width_mm, settings.tray_height_mm
                ),
                specification: "Distribuição horizontal dedicada de telecomunicações".to_owned(),
                quantity: (tray_with_waste * 10.0).ceil() / 10.0,
                unit: "m",
                packaging: format!("{bars} barra(s) de 3 m"),
            });
        }
        if total_conduit_length_m > 0.05 {
            let cond_with_waste = total_conduit_length_m * waste_factor;
            shopping_list.push(TelecomShoppingItem {
                category: "Infraestrutura",
                description: "Eletroduto exclusivo para telecomunicações".to_owned(),
                specification: "Separação física dos circuitos de energia (NBR 14565)".to_owned(),
                quantity: (cond_with_waste * 10.0).ceil() / 10.0,
                unit: "m",
                packaging: "PVC/Aço dedicado".to_owned(),
            });
        }

        // Aggregate overall checks & plain-language summary.
        let worst_permanent_link_m = links
            .iter()
            .map(|l| l.permanent_link_m)
            .fold(0.0_f64, f64::max);
        let worst_channel_m = links.iter().map(|l| l.channel_m).fold(0.0_f64, f64::max);
        let failing_links = links.iter().filter(|l| l.light == Light::Red).count();
        let warning_links = links.iter().filter(|l| l.light == Light::Yellow).count();
        let missing_rack = racks_fix.is_empty() && !links.is_empty();
        let has_copper = links.iter().any(|l| !l.category.is_fiber());
        let cords_exceed_limit = has_copper && cords_m > MAX_TOTAL_CORDS_M + 1e-6;

        let mut warnings = Vec::new();
        if missing_rack {
            warnings.push(
                "Há pontos de dados/voz/Wi-Fi sem um Rack 19\" inserido na planta: comprimentos estimados a partir do quadro ou centro da planta."
                    .to_owned(),
            );
        }
        if cords_exceed_limit {
            warnings.push(format!(
                "A soma de patch cord + cordão de estação ({} m) ultrapassa o limite de 10 m da NBR 14565.",
                decimal(cords_m, 1)
            ));
        }
        let unrouted = links.iter().filter(|l| !l.routed_via_runs).count();
        if unrouted > 0 && !missing_rack {
            warnings.push(format!(
                "{unrouted} ponto(s) ainda estão com comprimento estimado em rota ortogonal 3D: use \"Gerar rede 3D\" para lançar calhas e cabos reais."
            ));
        }
        for pc in &pathway_checks {
            if pc.light == Light::Red {
                warnings.push(format!(
                    "{} #{}: taxa de ocupação {} % excede o limite de {:.0} % da NBR 14565 — aumente a seção.",
                    pc.kind.label(),
                    pc.run_id,
                    decimal(pc.fill_pct, 1),
                    pc.limit_pct
                ));
            }
        }
        if !emi_warnings.is_empty() {
            warnings.push(format!(
                "{} trecho(s) de cabo UTP paralelo(s) a menos de 50 mm de circuitos de energia (NBR 14565 §10.3): separe fisicamente ou use Cat6A blindado/divisória metálica.",
                emi_warnings.len()
            ));
        }

        let mut overall_light = Light::Green;
        if failing_links > 0
            || cords_exceed_limit
            || pathway_checks.iter().any(|p| p.light == Light::Red)
        {
            overall_light = Light::Red;
        } else if warning_links > 0
            || missing_rack
            || pathway_checks.iter().any(|p| p.light == Light::Yellow)
            || !emi_warnings.is_empty()
        {
            overall_light = Light::Yellow;
        }

        let summary = if links.is_empty() && racks_fix.is_empty() {
            "Nenhum rack ou ponto de dados/voz/Wi-Fi lançado. Use \"Gerar pontos telecom\" ou insira um Rack 19\" e pontos RJ45."
                .to_owned()
        } else if overall_light == Light::Red {
            if failing_links > 0 {
                format!(
                    "{failing_links} enlace(s) excedem o limite normativo da NBR 14565 (maior enlace: {} m, canal: {} m): aproxime o rack, adicione um rack secundário ou migre o trecho para fibra óptica.",
                    decimal(worst_permanent_link_m, 1),
                    decimal(worst_channel_m, 1)
                )
            } else if cords_exceed_limit {
                format!(
                    "Os cordões de manobra somam {} m (máximo 10 m na NBR 14565): reduza o patch cord ou o cordão de estação.",
                    decimal(cords_m, 1)
                )
            } else {
                "Há eletrocalha ou eletroduto de telecom acima da taxa máxima de ocupação da NBR 14565: amplie a seção."
                    .to_owned()
            }
        } else if overall_light == Light::Yellow {
            format!(
                "{} ponto(s) ({total_ports} portas) atendem à NBR 14565 com pontos de atenção (maior enlace: {} m / canal {} m).",
                links.len(),
                decimal(worst_permanent_link_m, 1),
                decimal(worst_channel_m, 1)
            )
        } else {
            format!(
                "Cabeamento estruturado conforme NBR 14565: {} ponto(s) ({total_ports} portas), maior enlace {} m (≤ 90 m) e canal {} m (≤ 100 m).",
                links.len(),
                decimal(worst_permanent_link_m, 1),
                decimal(worst_channel_m, 1)
            )
        };

        TelecomReport {
            settings,
            racks,
            links,
            pathway_checks,
            emi_warnings,
            shopping_list,
            cable_runs_count,
            tray_runs_count,
            total_tray_length_m,
            total_conduit_length_m,
            total_ports,
            total_cable_net_m,
            total_cable_with_waste_m,
            worst_permanent_link_m,
            worst_channel_m,
            failing_links,
            warning_links,
            missing_rack,
            cords_exceed_limit,
            overall_light,
            summary,
            warnings,
        }
    }

    /// Exports the structured cabling report (links, racks and shopping list) as semicolon-separated CSV.
    pub fn telecom_report_csv(&self) -> String {
        let rep = self.telecom_report();
        let mut out = String::new();
        out.push_str("# Cabeamento Estruturado — ABNT NBR 14565\n");
        out.push_str(
            "secao;tag;tipo;comodo;rack;portas;categoria;origem_rota;enlace_permanente_m;limite_enlace_m;canal_m;limite_canal_m;cabo_total_m;status\n",
        );
        for l in &rep.links {
            let _ = writeln!(
                out,
                "ENLACE;{};{};{};{};{};{};{};{:.2};{:.1};{:.2};{:.1};{:.2};{}",
                l.tag,
                l.kind.label(),
                l.room.replace(';', ","),
                l.rack_tag.replace(';', ","),
                l.ports,
                l.category.short_label(),
                if l.routed_via_runs {
                    "rede_3d"
                } else {
                    "estimado_3d"
                },
                l.permanent_link_m,
                l.permanent_link_limit_m,
                l.channel_m,
                l.channel_limit_m,
                l.total_cable_m,
                l.light.label()
            );
        }
        out.push_str("\n# Racks 19\" e Patch Panels\n");
        out.push_str("secao;rack;comodo;pontos;portas_ativas;patch_panels;portas_instaladas;ocupacao_pct;switches;u_necessarios;rack_comercial_u;cabo_total_m\n");
        for r in &rep.racks {
            let _ = writeln!(
                out,
                "RACK;{};{};{};{};{};{};{:.1};{};{};{}U;{:.2}",
                r.tag.replace(';', ","),
                r.room.replace(';', ","),
                r.outlet_count,
                r.total_active_ports,
                r.patch_panel_count,
                r.installed_patch_ports,
                r.port_utilisation_pct,
                r.switch_count,
                r.required_u,
                r.recommended_rack_u,
                r.total_cable_m
            );
        }
        out.push_str("\n# Lista de Compras (com 10% de sobra)\n");
        out.push_str("secao;categoria;item;especificacao;quantidade;unidade;embalagem\n");
        for item in &rep.shopping_list {
            let _ = writeln!(
                out,
                "COMPRA;{};{};{};{:.1};{};{}",
                item.category,
                item.description.replace(';', ","),
                item.specification.replace(';', ","),
                item.quantity,
                item.unit,
                item.packaging.replace(';', ",")
            );
        }
        out
    }
}

/// Renders an A3 landscape SVG technical sheet showing the 19" Rack U-elevation,
/// NBR 14565 horizontal link schedule (90 m / 100 m verification) and BOM.
pub fn telecom_diagram_svg(project: &Project) -> String {
    let rep = project.telecom_report();
    let w = 420.0_f64;
    let h = 297.0_f64;
    let mut svg = String::with_capacity(8192);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}mm\" height=\"{h}mm\">"
    );
    svg.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>");
    svg.push_str("<rect x=\"10\" y=\"10\" width=\"400\" height=\"277\" fill=\"none\" stroke=\"#1f2937\" stroke-width=\"0.7\"/>");
    let _ = writeln!(
        svg,
        "<text x=\"16\" y=\"21\" font-family=\"sans-serif\" font-size=\"6.2\" font-weight=\"bold\" fill=\"#111827\">CABEAMENTO ESTRUTURADO (ABNT NBR 14565) — {}</text>",
        xml_escape(&project.name)
    );
    let badge_fill = match rep.overall_light {
        Light::Green => "#15803d",
        Light::Yellow => "#b45309",
        Light::Red => "#b91c1c",
    };
    let _ = writeln!(
        svg,
        "<rect x=\"330\" y=\"14\" width=\"74\" height=\"9\" rx=\"2\" fill=\"{badge_fill}\"/>\
         <text x=\"367\" y=\"20.2\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"4.2\" font-weight=\"bold\" fill=\"#ffffff\">STATUS: {}</text>",
        rep.overall_light.label().to_uppercase()
    );
    let _ = writeln!(
        svg,
        "<text x=\"16\" y=\"28\" font-family=\"sans-serif\" font-size=\"3.6\" fill=\"#374151\">{}</text>",
        xml_escape(&rep.summary)
    );
    svg.push_str(
        "<line x1=\"10\" y1=\"32\" x2=\"410\" y2=\"32\" stroke=\"#d1d5db\" stroke-width=\"0.4\"/>",
    );

    // Left column: 19" Rack Elevation Diagram.
    let _ = writeln!(
        svg,
        "<text x=\"16\" y=\"40\" font-family=\"sans-serif\" font-size=\"4.6\" font-weight=\"bold\" fill=\"#1e3a8a\">1. ELEVAÇÃO DO RACK 19\" (EIA-310)</text>"
    );
    if let Some(rack) = rep.racks.first() {
        let rx = 18.0_f64;
        let ry = 46.0_f64;
        let rw = 94.0_f64;
        let total_u = rack.recommended_rack_u.max(6);
        let u_h = (155.0 / f64::from(total_u)).clamp(4.0, 12.0);
        let rh = u_h * f64::from(total_u);
        let _ = writeln!(
            svg,
            "<rect x=\"{rx:.1}\" y=\"{ry:.1}\" width=\"{rw:.1}\" height=\"{rh:.1}\" fill=\"#f8fafc\" stroke=\"#1f2937\" stroke-width=\"0.8\"/>"
        );
        // Side 19" mounting rails.
        let _ = writeln!(
            svg,
            "<rect x=\"{:.1}\" y=\"{ry:.1}\" width=\"5\" height=\"{rh:.1}\" fill=\"#e2e8f0\" stroke=\"#94a3b8\" stroke-width=\"0.3\"/>",
            rx
        );
        let _ = writeln!(
            svg,
            "<rect x=\"{:.1}\" y=\"{ry:.1}\" width=\"5\" height=\"{rh:.1}\" fill=\"#e2e8f0\" stroke=\"#94a3b8\" stroke-width=\"0.3\"/>",
            rx + rw - 5.0
        );
        let mut cur_u = 0u32;
        for slot in &rack.slots {
            if cur_u + slot.units_u > total_u {
                break;
            }
            let sy = ry + f64::from(cur_u) * u_h;
            let sh = f64::from(slot.units_u) * u_h;
            let fill = match slot.kind {
                "patch_panel" => "#dbeafe",
                "switch" => "#dcfce7",
                "dio" => "#fef3c7",
                "organizer" => "#e5e7eb",
                "pdu" => "#fee2e2",
                "ups" => "#ede9fe",
                _ => "#f3f4f6",
            };
            let _ = writeln!(
                svg,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"{fill}\" stroke=\"#334155\" stroke-width=\"0.35\"/>",
                rx + 5.5,
                sy + 0.4,
                rw - 11.0,
                (sh - 0.8).max(2.0)
            );
            let _ = writeln!(
                svg,
                "<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#111827\">{}U · {}</text>",
                rx + 8.0,
                sy + sh * 0.62,
                slot.units_u,
                xml_escape(&slot.label)
            );
            cur_u += slot.units_u;
        }
        let free_u = total_u.saturating_sub(cur_u);
        if free_u > 0 {
            let sy = ry + f64::from(cur_u) * u_h;
            let sh = f64::from(free_u) * u_h;
            let _ = writeln!(
                svg,
                "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"3.2\" fill=\"#64748b\">Reserva livre: {}U</text>",
                rx + rw * 0.5,
                sy + sh * 0.55,
                free_u
            );
        }
        let info_y = ry + rh + 8.0;
        let _ = writeln!(
            svg,
            "<text x=\"18\" y=\"{info_y:.1}\" font-family=\"sans-serif\" font-size=\"3.4\" font-weight=\"bold\" fill=\"#111827\">{} ({}) — {}U comercial</text>",
            xml_escape(&rack.tag),
            xml_escape(&rack.room),
            rack.recommended_rack_u
        );
        let _ = writeln!(
            svg,
            "<text x=\"18\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"3.1\" fill=\"#374151\">Portas ativas: {} / {} instaladas ({:.0} %) · {} patch panel(s) · {} switch(es)</text>",
            info_y + 5.0,
            rack.total_active_ports,
            rack.installed_patch_ports,
            rack.port_utilisation_pct,
            rack.patch_panel_count,
            rack.switch_count
        );
    } else {
        svg.push_str("<text x=\"18\" y=\"52\" font-family=\"sans-serif\" font-size=\"3.6\" fill=\"#64748b\">Nenhum rack ou ponto cadastrado.</text>");
    }

    // Right column top: Horizontal Links Table.
    let tx = 122.0_f64;
    let _ = writeln!(
        svg,
        "<text x=\"{tx}\" y=\"40\" font-family=\"sans-serif\" font-size=\"4.6\" font-weight=\"bold\" fill=\"#1e3a8a\">2. ENLACES HORIZONTAIS (ENLACE ≤ 90 m · CANAL ≤ 100 m)</text>"
    );
    let mut y = 48.0_f64;
    let _ = writeln!(
        svg,
        "<rect x=\"{tx}\" y=\"{:.1}\" width=\"282\" height=\"6.5\" fill=\"#1e293b\"/>",
        y - 4.5
    );
    for (col_x, title) in [
        (124.0, "Tag"),
        (140.0, "Cômodo"),
        (188.0, "Rack"),
        (206.0, "Portas"),
        (222.0, "Mídia"),
        (248.0, "Rota"),
        (274.0, "Enlace"),
        (304.0, "Canal"),
        (334.0, "Cabo total"),
        (372.0, "Status"),
    ] {
        let _ = writeln!(
            svg,
            "<text x=\"{col_x}\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"3.0\" font-weight=\"bold\" fill=\"#ffffff\">{title}</text>"
        );
    }
    y += 6.0;
    for (idx, link) in rep.links.iter().take(18).enumerate() {
        if idx % 2 == 1 {
            let _ = writeln!(
                svg,
                "<rect x=\"{tx}\" y=\"{:.1}\" width=\"282\" height=\"5.5\" fill=\"#f8fafc\"/>",
                y - 4.0
            );
        }
        let status_color = match link.light {
            Light::Green => "#15803d",
            Light::Yellow => "#b45309",
            Light::Red => "#b91c1c",
        };
        let room_short: String = link.room.chars().take(18).collect();
        let _ = writeln!(
            svg,
            "<text x=\"124\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" font-weight=\"bold\" fill=\"#111827\">{}</text>\
             <text x=\"140\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#374151\">{}</text>\
             <text x=\"188\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#374151\">{}</text>\
             <text x=\"208\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#111827\">{}</text>\
             <text x=\"222\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#374151\">{}</text>\
             <text x=\"248\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.8\" fill=\"#475569\">{}</text>\
             <text x=\"274\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#111827\">{} m</text>\
             <text x=\"304\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#111827\">{} m</text>\
             <text x=\"334\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#111827\">{} m</text>\
             <text x=\"372\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" font-weight=\"bold\" fill=\"{status_color}\">{}</text>",
            xml_escape(&link.tag),
            xml_escape(&room_short),
            xml_escape(&link.rack_tag),
            link.ports,
            link.category.short_label(),
            if link.routed_via_runs {
                "Rede 3D"
            } else {
                "Estimado"
            },
            decimal(link.permanent_link_m, 1),
            decimal(link.channel_m, 1),
            decimal(link.total_cable_m, 1),
            link.light.label()
        );
        y += 5.5;
    }

    // Right column bottom: Shopping List.
    let by = y.max(162.0) + 8.0;
    let _ = writeln!(
        svg,
        "<text x=\"{tx}\" y=\"{by:.1}\" font-family=\"sans-serif\" font-size=\"4.6\" font-weight=\"bold\" fill=\"#1e3a8a\">3. LISTA DE MATERIAIS (COM 10 % DE SOBRA)</text>"
    );
    let mut sy = by + 6.5;
    for (idx, item) in rep.shopping_list.iter().take(16).enumerate() {
        if sy > 276.0 {
            break;
        }
        if idx % 2 == 1 {
            let _ = writeln!(
                svg,
                "<rect x=\"{tx}\" y=\"{:.1}\" width=\"282\" height=\"5.2\" fill=\"#f8fafc\"/>",
                sy - 3.8
            );
        }
        let desc: String = item.description.chars().take(46).collect();
        let _ = writeln!(
            svg,
            "<text x=\"124\" y=\"{sy:.1}\" font-family=\"sans-serif\" font-size=\"2.8\" fill=\"#475569\">{}</text>\
             <text x=\"158\" y=\"{sy:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" fill=\"#111827\">{}</text>\
             <text x=\"318\" y=\"{sy:.1}\" font-family=\"sans-serif\" font-size=\"2.9\" font-weight=\"bold\" fill=\"#111827\">{} {}</text>\
             <text x=\"352\" y=\"{sy:.1}\" font-family=\"sans-serif\" font-size=\"2.8\" fill=\"#374151\">{}</text>",
            xml_escape(item.category),
            xml_escape(&desc),
            decimal(item.quantity, 1),
            item.unit,
            xml_escape(&item.packaging)
        );
        sy += 5.2;
    }

    svg.push_str("<text x=\"16\" y=\"284\" font-family=\"sans-serif\" font-size=\"2.8\" fill=\"#6b7280\">Pré-dimensionamento preliminar segundo ABNT NBR 14565 / NBR 16264. Confirmar certificação de enlaces e detalhamento executivo com profissional habilitado.</text>");
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::samples::SampleProject;

    /// Worked hand calculation 1 (ABNT NBR 14565 §8.3):
    /// Office floor with 19" Rack at (1.0, 1.0) z=1.20 m and Cat6 2-port RJ45
    /// outlet at (25.0, 11.0) z=0.30 m, ceiling cable tray at z=2.55 m,
    /// slack=2.5 m, patch cord=3.0 m, work-area cord=5.0 m.
    /// Exact 3D Manhattan path: |25-1| + |11-1| + |2.55-0.30| + |2.55-1.20|
    ///   = 24.0 + 10.0 + 2.25 + 1.35 = 37.60 m.
    /// Permanent link = 37.60 + 2.50 = 40.10 m (≤ 90 m -> Green).
    /// Channel = 40.10 + 3.0 + 5.0 = 48.10 m (≤ 100 m -> Green).
    /// Total Cat6 cable for 2 ports = 80.20 m net.
    #[test]
    fn worked_example_1_nbr14565_copper_permanent_link_and_channel() {
        let mut p = Project::default();
        p.set_terrain(Point::new(0.0, 0.0), Point::new(40.0, 20.0))
            .unwrap();
        p.add_room(Point::new(0.5, 0.5), Point::new(30.0, 15.0), "Escritório")
            .unwrap();
        let (rw, rd) = FixtureKind::TelecomRack.default_size();
        p.add_fixture(FixtureKind::TelecomRack, Point::new(1.0, 1.0), rw, rd, 0)
            .unwrap();
        let (dw, dd) = FixtureKind::DataPoint.default_size();
        p.add_fixture(FixtureKind::DataPoint, Point::new(25.0, 11.0), dw, dd, 0)
            .unwrap();

        let rep = p.telecom_report();
        assert_eq!(rep.links.len(), 1);
        let l = &rep.links[0];
        assert!(
            (l.path_length_m - 37.60).abs() < 1e-6,
            "got {}",
            l.path_length_m
        );
        assert!((l.permanent_link_m - 40.10).abs() < 1e-6);
        assert!((l.channel_m - 48.10).abs() < 1e-6);
        assert!((l.total_cable_m - 80.20).abs() < 1e-6);
        assert_eq!(l.light, Light::Green);
        assert_eq!(rep.overall_light, Light::Green);

        // Now materialize 3D runs (CableTray + Cable) and verify Dijkstra measures the exact 3D path!
        let runs_added = p.generate_telecom_runs().unwrap();
        assert!(runs_added >= 4, "expected tray + riser + branch + drop");
        let rep3d = p.telecom_report();
        assert!(rep3d.links[0].routed_via_runs);
        assert!(
            (rep3d.links[0].permanent_link_m - 40.10).abs() < 0.05,
            "3D routed permanent link should match exact 40.10 m, got {}",
            rep3d.links[0].permanent_link_m
        );
    }

    /// Worked hand calculation 2 (ABNT NBR 14565 §8.3 limit violation & fiber upgrade):
    /// Long industrial warehouse: Rack at (1.0, 1.0) and DataPoint at (70.0, 26.0).
    /// Path = 69 + 25 + 2.25 + 1.35 = 97.60 m; Permanent link = 100.10 m (> 90 m -> Red!),
    /// Channel = 108.10 m (> 100 m -> Red!).
    /// Switching that link to Optical Fiber OM3 (limit 300 m) turns it Green!
    #[test]
    fn worked_example_2_nbr14565_90m_violation_alerts_red_and_fiber_resolves() {
        let mut p = Project::default();
        p.set_terrain(Point::new(0.0, 0.0), Point::new(90.0, 40.0))
            .unwrap();
        p.add_room(Point::new(0.5, 0.5), Point::new(80.0, 35.0), "Galpão")
            .unwrap();
        let (rw, rd) = FixtureKind::TelecomRack.default_size();
        p.add_fixture(FixtureKind::TelecomRack, Point::new(1.0, 1.0), rw, rd, 0)
            .unwrap();
        let (dw, dd) = FixtureKind::DataPoint.default_size();
        let outlet_id = p
            .add_fixture(FixtureKind::DataPoint, Point::new(70.0, 26.0), dw, dd, 0)
            .unwrap();

        let rep = p.telecom_report();
        assert_eq!(rep.failing_links, 1);
        assert_eq!(rep.links[0].permanent_link_light, Light::Red);
        assert_eq!(rep.links[0].channel_light, Light::Red);
        assert_eq!(rep.overall_light, Light::Red);
        assert!(rep.links[0].permanent_link_m > 90.0);

        // Switching this specific outlet link to OM3 optical fiber resolves the 90 m copper limit.
        p.telecom.outlet_overrides.insert(
            outlet_id,
            TelecomOutletOverride {
                category: Some(CableCategory::FiberOm3),
                ..Default::default()
            },
        );
        let rep_fiber = p.telecom_report();
        assert_eq!(rep_fiber.failing_links, 0);
        assert_eq!(rep_fiber.links[0].light, Light::Green);
        assert_eq!(rep_fiber.overall_light, Light::Green);
        assert!(rep_fiber.racks[0].dio_count >= 1);
    }

    #[test]
    fn rack_patch_panel_port_budget_and_u_sizing() {
        // 30 active copper ports with 20% spare -> 36 design ports -> 2 × 24p patch panels = 48 installed ports.
        let (pp, sw, dio, org, req_u, rec_u, slots) = size_rack_19_inch(30, 0, 24, 20.0);
        assert_eq!(pp, 2);
        assert_eq!(sw, 2);
        assert_eq!(dio, 0);
        assert_eq!(org, 2);
        // Slots: 1U PDU + 2×(1U PP + 1U org) + 2×1U switch + 2U shelf + 2U UPS = 11U + 25% reserve (3U) = 14U -> 16U commercial.
        assert_eq!(req_u, 14);
        assert_eq!(rec_u, 16);
        assert!(!slots.is_empty());
    }

    #[test]
    fn casa_terrea_auto_generation_3d_routing_csv_and_svg_succeed() {
        let mut p = SampleProject::CasaTerrea.build();
        let placed = p.generate_telecom_points();
        assert!(placed.racks >= 1);
        assert!(placed.data_points >= 2);
        assert!(placed.wifi_aps >= 1);

        let runs_added = p.generate_telecom_runs().unwrap();
        assert!(runs_added > 0);
        let rep = p.telecom_report();
        assert!(rep.has_equipment());
        assert_eq!(rep.overall_light, Light::Green);
        assert!(rep.links.iter().all(|l| l.routed_via_runs));
        assert!(rep.total_cable_net_m > 10.0);
        assert!(!rep.shopping_list.is_empty());

        let csv = p.telecom_report_csv();
        assert!(csv.contains("ENLACE;"));
        assert!(csv.contains("RACK;"));
        assert!(csv.contains("COMPRA;"));

        let svg = telecom_diagram_svg(&p);
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("NBR 14565"));
        assert!(svg.ends_with("</svg>"));
    }

    #[test]
    fn tray_fill_above_50_percent_flags_red() {
        let mut p = Project::default();
        p.set_terrain(Point::new(0.0, 0.0), Point::new(20.0, 15.0))
            .unwrap();
        p.add_room(Point::new(1.0, 1.0), Point::new(15.0, 10.0), "Sala TI")
            .unwrap();
        // Tiny 50×30 mm tray = 1500 mm² -> 50% limit = 750 mm².
        // Cat6A OD 7.5 mm -> area 44.18 mm²/cable -> 20 cables = 883.6 mm² (58.9% > 50% -> Red).
        p.telecom.default_category = CableCategory::Cat6A;
        p.telecom.tray_width_mm = 50.0;
        p.telecom.tray_height_mm = 30.0;
        p.telecom.ports_per_data_outlet = 4;
        let (rw, rd) = FixtureKind::TelecomRack.default_size();
        p.add_fixture(FixtureKind::TelecomRack, Point::new(2.0, 2.0), rw, rd, 0)
            .unwrap();
        let (dw, dd) = FixtureKind::DataPoint.default_size();
        for i in 0..5 {
            p.add_fixture(
                FixtureKind::DataPoint,
                Point::new(6.0 + f64::from(i) * 1.5, 8.0),
                dw,
                dd,
                0,
            )
            .unwrap();
        }
        p.generate_telecom_runs().unwrap();
        let rep = p.telecom_report();
        assert!(
            rep.pathway_checks.iter().any(|c| c.light == Light::Red),
            "expected overcrowded 50x30 tray to fail 50% fill check: {:?}",
            rep.pathway_checks
        );
        assert_eq!(rep.overall_light, Light::Red);
    }
}
