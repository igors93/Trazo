//! Procedural Wood Frame & Light Steel Frame (LSF) member generation and BOM/cut planning.
//!
//! Framing members are computed deterministically from walls, framed slabs, and framed roofs
//! (`Roof` & `SkeletonRoof`) on demand and are never persisted individually. Moving an opening,
//! sloping a wall top, resizing a slab or changing a roof pitch immediately updates every stud,
//! plate, header, jack, king, joist, trimmer, rafter, ridge board and 1D stock cutting plan.

pub mod cut_plan;
pub mod floor;
pub mod roof;
#[cfg(test)]
mod tests;
pub mod wall;

use serde::{Deserialize, Serialize};

use crate::domain::geometry::Point;
use crate::domain::model::Project;

pub use cut_plan::{CutListRow, CutPlanResult, pack_cut_plan, summarize_cuts};

/// Minimum distance between double top plate splices (`24 in` = `0.61 m`, IRC R602.3.2).
pub const TOP_SPLICE_STAGGER_M: f64 = 0.61;
/// Maximum allowed stud/joist grid stations per single host element.
pub const MAX_STATIONS: usize = 1024;
/// Vertical bearing tolerance for slab joists or roof rafters over walls/beams (10 mm).
pub const BEARING_TOL_M: f64 = 0.010;
/// Shortest cripple as a multiple of stud thickness (shorter voids receive flat blocking).
const MIN_CRIPPLE_THICKNESS_MULT: f64 = 3.0;
const EPS: f64 = 1e-6;

/// Structural framing construction system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FramingSystem {
    /// Treated structural timber studs/plates/joists/rafters (ABNT NBR 7190 / Wood Frame).
    #[default]
    WoodFrame,
    /// Cold-formed galvanized steel profiles (ABNT NBR 15253 / NBR 6355 LSF).
    LightSteelFrame,
}

impl FramingSystem {
    pub fn label(self) -> &'static str {
        match self {
            Self::WoodFrame => "Wood Frame (madeira)",
            Self::LightSteelFrame => "Light Steel Frame (LSF)",
        }
    }

    #[allow(dead_code)]
    pub fn key(self) -> &'static str {
        match self {
            Self::WoodFrame => "wood_frame",
            Self::LightSteelFrame => "lsf",
        }
    }

    /// Default equivalent self-weight per square metre of framed wall face (kN/m²),
    /// including OSBs/cementitious or gypsum boards & insulation.
    pub fn wall_areal_weight_kn_m2(self) -> f64 {
        match self {
            Self::WoodFrame => 0.35,
            Self::LightSteelFrame => 0.28,
        }
    }

    /// Default commercial stock bar lengths in metres (shortest first).
    pub fn default_stock_m(self) -> Vec<f64> {
        match self {
            Self::WoodFrame => vec![2.44, 3.05, 3.66, 4.27, 4.88, 6.10],
            Self::LightSteelFrame => vec![3.00, 6.00],
        }
    }
}

/// Grid layout origin along the framed wall/floor/roof.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FramingLayout {
    #[default]
    Start,
    End,
    Centre,
}

/// Corner stud assembly for exterior/intersecting L-corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerStyle {
    #[default]
    ThreeStud,
    TwoStud,
    None,
}

/// Tee junction backing studs where an interior wall meets another wall's face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeeStyle {
    #[default]
    Studs,
    None,
}

/// Opening lintel/header sizing bracket (up to clear rough opening width `up_to_m`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeaderSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_to_m: Option<f64>,
    pub depth_m: f64,
    #[serde(default = "default_one")]
    pub plies: u32,
    #[serde(default)]
    pub flat: bool,
}

fn default_one() -> u32 {
    1
}

impl HeaderSpec {
    pub fn height_m(&self) -> f64 {
        if self.flat {
            self.depth_m * f64::from(self.plies.max(1))
        } else {
            self.depth_m
        }
    }
}

/// Complete parametric framing specification for a wall, floor/slab, or roof.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FramingSpec {
    pub name: String,
    pub system: FramingSystem,
    /// Optional catalogued LSF profile name (e.g. `"Ue 90x40x12x0.95"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steel_profile: Option<String>,
    /// Grid centre-to-centre spacing, metres (typically `0.400`, `0.4064` or `0.600`).
    pub spacing_m: f64,
    pub layout: FramingLayout,
    /// Single-member thickness / flange width, metres (`0.038` m Wood Frame `2x`, `0.040` m LSF).
    pub thickness_m: f64,
    /// Depth perpendicular to thickness (used for floor joists / roof rafters when not tied to a wall layer), metres.
    pub member_depth_m: f64,
    pub bottom_plates: u32,
    pub top_plates: u32,
    pub kings: u32,
    pub jacks: u32,
    /// `[each_side_width_total, top_clearance]`, metres.
    pub window_rough_m: [f64; 2],
    pub door_rough_m: [f64; 2],
    pub headers: Vec<HeaderSpec>,
    pub sill_plates: u32,
    pub corner: CornerStyle,
    pub tee: TeeStyle,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocking_heights_m: Vec<f64>,
    /// Commercial stock lengths, shortest first, metres.
    pub stock_m: Vec<f64>,
    /// Perimeter rim joist / eave fascia board.
    pub rim: bool,
    /// Lap past bearing centre-line for continuous spliced joists/rafters (`0.0` = butt joint).
    pub lap_m: f64,
    /// Maximum unbraced span between solid blocking rows, metres (`0.0` = disabled).
    pub bridging_m: f64,
    /// Trimmer/header plies around floor/roof openings.
    pub trimmers: u32,
    /// Place twin joists under parallel partition walls standing on a framed floor.
    pub under_partitions: bool,
    /// Add a ridge board along meeting roof ridges.
    pub ridge: bool,
    /// Kerf allowance per saw cut for 1D stock packing, metres.
    pub kerf_m: f64,
}

impl Default for FramingSpec {
    fn default() -> Self {
        Self::wood_2x4()
    }
}

impl FramingSpec {
    /// Standard 2×4 treated pine Wood Frame wall (`38×89 mm @ 406 mm`).
    pub fn wood_2x4() -> Self {
        Self {
            name: "Wood Frame 2x4 @ 40 cm".to_owned(),
            system: FramingSystem::WoodFrame,
            steel_profile: None,
            spacing_m: 0.4064,
            layout: FramingLayout::Start,
            thickness_m: 0.038,
            member_depth_m: 0.089,
            bottom_plates: 1,
            top_plates: 2,
            kings: 1,
            jacks: 1,
            window_rough_m: [0.025, 0.015],
            door_rough_m: [0.050, 0.040],
            headers: vec![
                HeaderSpec {
                    up_to_m: Some(1.25),
                    depth_m: 0.184,
                    plies: 2,
                    flat: false,
                },
                HeaderSpec {
                    up_to_m: None,
                    depth_m: 0.235,
                    plies: 2,
                    flat: false,
                },
            ],
            sill_plates: 1,
            corner: CornerStyle::ThreeStud,
            tee: TeeStyle::Studs,
            blocking_heights_m: Vec::new(),
            stock_m: FramingSystem::WoodFrame.default_stock_m(),
            rim: true,
            lap_m: 0.0,
            bridging_m: 0.0,
            trimmers: 2,
            under_partitions: true,
            ridge: true,
            kerf_m: 0.003,
        }
    }

    /// Deep 2×6 structural Wood Frame wall or floor joist (`38×140 mm @ 406 mm`).
    pub fn wood_2x6() -> Self {
        let mut s = Self::wood_2x4();
        s.name = "Wood Frame 2x6 @ 40 cm".to_owned();
        s.member_depth_m = 0.140;
        s
    }

    /// Heavy timber floor/roof joist framing (`38×184 mm @ 406 mm`).
    pub fn wood_floor_2x8() -> Self {
        let mut s = Self::wood_2x4();
        s.name = "Wood Frame Vigota 2x8 @ 40 cm".to_owned();
        s.member_depth_m = 0.184;
        s.bridging_m = 2.40;
        s
    }

    /// ABNT NBR 15253 Light Steel Frame (`Ue 90x40x12x0.95 @ 400 mm`).
    pub fn lsf_90() -> Self {
        Self {
            name: "LSF Ue 90x40x0,95 @ 40 cm".to_owned(),
            system: FramingSystem::LightSteelFrame,
            steel_profile: Some("Ue 90x40x12x0.95".to_owned()),
            spacing_m: 0.40,
            layout: FramingLayout::Start,
            thickness_m: 0.040,
            member_depth_m: 0.090,
            bottom_plates: 1,
            top_plates: 1,
            kings: 1,
            jacks: 1,
            window_rough_m: [0.020, 0.015],
            door_rough_m: [0.040, 0.030],
            headers: vec![
                HeaderSpec {
                    up_to_m: Some(1.40),
                    depth_m: 0.140,
                    plies: 2,
                    flat: false,
                },
                HeaderSpec {
                    up_to_m: None,
                    depth_m: 0.200,
                    plies: 2,
                    flat: false,
                },
            ],
            sill_plates: 1,
            corner: CornerStyle::ThreeStud,
            tee: TeeStyle::Studs,
            blocking_heights_m: vec![1.20],
            stock_m: FramingSystem::LightSteelFrame.default_stock_m(),
            rim: true,
            lap_m: 0.0,
            bridging_m: 2.00,
            trimmers: 2,
            under_partitions: true,
            ridge: true,
            kerf_m: 0.002,
        }
    }

    /// Structural LSF for taller walls / floor joists (`Ue 140x40x12x1.25 @ 400 mm`).
    pub fn lsf_140() -> Self {
        let mut s = Self::lsf_90();
        s.name = "LSF Ue 140x40x1,25 @ 40 cm".to_owned();
        s.steel_profile = Some("Ue 140x40x12x1.25".to_owned());
        s.member_depth_m = 0.140;
        s
    }

    pub fn presets() -> Vec<Self> {
        vec![
            Self::wood_2x4(),
            Self::wood_2x6(),
            Self::wood_floor_2x8(),
            Self::lsf_90(),
            Self::lsf_140(),
        ]
    }

    pub fn longest_stock_m(&self) -> f64 {
        self.stock_m
            .iter()
            .copied()
            .filter(|v| v.is_finite() && *v > 0.0)
            .fold(6.10, f64::max)
    }

    /// Validates framing type parameters before generation.
    pub fn validate(&self) -> Result<(), String> {
        if !self.spacing_m.is_finite() || !(0.10..=2.0).contains(&self.spacing_m) {
            return Err(format!(
                "Espaçamento de framing inválido ({} m).",
                self.spacing_m
            ));
        }
        if !self.thickness_m.is_finite() || !(0.015..=0.25).contains(&self.thickness_m) {
            return Err(format!(
                "Espessura do perfil de framing inválida ({} m).",
                self.thickness_m
            ));
        }
        if !self.member_depth_m.is_finite() || !(0.04..=0.60).contains(&self.member_depth_m) {
            return Err(format!(
                "Altura do perfil de framing inválida ({} m).",
                self.member_depth_m
            ));
        }
        if self.stock_m.is_empty() || self.stock_m.iter().any(|v| !v.is_finite() || *v <= 0.2) {
            return Err("Comprimentos comerciais (stock_m) do framing inválidos.".to_owned());
        }
        Ok(())
    }
}

/// Member semantic role within wall, floor, or roof framing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    BottomPlate,
    TopPlate,
    Stud,
    King,
    Jack,
    Cripple,
    Header,
    Sill,
    Blocking,
    Joist,
    Rim,
    Trimmer,
    Rafter,
    Ridge,
}

impl Role {
    pub fn label_pt(self) -> &'static str {
        match self {
            Self::BottomPlate => "Guia inferior",
            Self::TopPlate => "Guia superior",
            Self::Stud => "Montante",
            Self::King => "Montante mestre",
            Self::Jack => "Ombro / apoio verga",
            Self::Cripple => "Montante curto",
            Self::Header => "Verga",
            Self::Sill => "Peitoril / contraverga",
            Self::Blocking => "Travamento",
            Self::Joist => "Vigota piso",
            Self::Rim => "Vigota borda / testeira",
            Self::Trimmer => "Vigota cabeceira",
            Self::Rafter => "Caibro",
            Self::Ridge => "Cumeeira",
        }
    }

    #[allow(dead_code)]
    pub fn upright(self) -> bool {
        matches!(self, Self::Stud | Role::King | Role::Jack | Role::Cripple)
    }
}

/// Direction along which the cut length of a member is measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grain {
    Up,
    Along,
    Across,
}

/// One generated framing member positioned in a local `(s, across, z)` prism anchored on `origin`
/// and `axis_s` (unit vector in plan, with `across` pointing left of `axis_s` in plan space).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FramingMember {
    pub host: String,
    pub system: FramingSystem,
    pub steel_profile: Option<String>,
    pub key: String,
    pub role: Role,
    /// `[thickness_m, depth_m]` of one ply.
    pub section_m: [f64; 2],
    pub plies: u32,
    pub grain: Grain,
    pub length_m: f64,
    pub s_m: [f64; 2],
    pub across_m: [f64; 2],
    pub bottom_z: [f64; 2],
    pub top_z: [f64; 2],
    pub origin: Point,
    pub axis_s: Point,
}

impl FramingMember {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        host: impl Into<String>,
        spec: &FramingSpec,
        key: impl Into<String>,
        (role, grain): (Role, Grain),
        section_m: [f64; 2],
        plies: u32,
        [s, across]: [[f64; 2]; 2],
        [bottom, top]: [[f64; 2]; 2],
        (origin, axis_s): (Point, Point),
    ) -> Self {
        let length_m = match grain {
            Grain::Up => (top[0] - bottom[0]).max(top[1] - bottom[1]).max(0.0),
            Grain::Along => {
                let ds = s[1] - s[0];
                let dz = (bottom[1] - bottom[0] + top[1] - top[0]) * 0.5;
                ds.hypot(dz).max(0.0)
            }
            Grain::Across => (across[1] - across[0]).abs(),
        };
        Self {
            host: host.into(),
            system: spec.system,
            steel_profile: spec.steel_profile.clone(),
            key: key.into(),
            role,
            section_m,
            plies: plies.max(1),
            grain,
            length_m,
            s_m: s,
            across_m: across,
            bottom_z: bottom,
            top_z: top,
            origin,
            axis_s,
        }
    }

    /// Plan polygon (counter-clockwise in plan coords) + `(bottom_z0, top_z0, bottom_z1, top_z1)`
    /// along its `s_m` axis for 3D extrusion.
    pub fn plan_quad(&self) -> [Point; 4] {
        // Note `across` increases toward the left of `axis_s`: (-axis_s.y, axis_s.x).
        let n = Point::new(-self.axis_s.y, self.axis_s.x);
        let pt = |s: f64, a: f64| {
            Point::new(
                self.origin.x + self.axis_s.x * s + n.x * a,
                self.origin.y + self.axis_s.y * s + n.y * a,
            )
        };
        [
            pt(self.s_m[0], self.across_m[0]),
            pt(self.s_m[1], self.across_m[0]),
            pt(self.s_m[1], self.across_m[1]),
            pt(self.s_m[0], self.across_m[1]),
        ]
    }
}

/// Consolidated procedural framing takeoff & 1D stock cutting plan across an entire project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectFramingReport {
    pub members: Vec<FramingMember>,
    pub warnings: Vec<String>,
    pub cut_rows: Vec<CutListRow>,
    pub cut_plan: CutPlanResult,
}

impl ProjectFramingReport {
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.members.is_empty() && self.warnings.is_empty()
    }
}

impl Project {
    /// Generates all procedural Wood Frame / Light Steel Frame members, BOM, and 1D stock cut plan
    /// across the project's active floor walls, framed slabs, and framed roofs (`Roof` + `SkeletonRoof`).
    pub fn framing_report(&self) -> ProjectFramingReport {
        let mut members = Vec::new();
        let mut warnings = Vec::new();
        wall::generate_wall_framing(self, &mut members, &mut warnings);
        floor::generate_floor_framing(self, &mut members, &mut warnings);
        roof::generate_roof_framing(self, &mut members, &mut warnings);

        let cut_rows = summarize_cuts(&members);
        // Pack using the first explicit stock schedule found on any framed element, falling back
        // to the dominant system's commercial stock list.
        let default_stock = members
            .first()
            .map(|m| m.system.default_stock_m())
            .unwrap_or_else(|| FramingSystem::WoodFrame.default_stock_m());
        let kerf = members
            .first()
            .map(|m| match m.system {
                FramingSystem::WoodFrame => 0.003,
                FramingSystem::LightSteelFrame => 0.002,
            })
            .unwrap_or(0.003);
        let cut_plan = pack_cut_plan(&members, &default_stock, kerf);

        ProjectFramingReport {
            members,
            warnings,
            cut_rows,
            cut_plan,
        }
    }
}

pub(crate) fn grid_stations(start: f64, end: f64, spacing: f64, layout: FramingLayout) -> Vec<f64> {
    if !start.is_finite() || !end.is_finite() || !spacing.is_finite() || spacing <= 1e-4 {
        return Vec::new();
    }
    let span = end - start;
    if span <= EPS {
        return Vec::new();
    }
    let count = (span / spacing).floor().min(MAX_STATIONS as f64) as usize;
    let mut stations = Vec::with_capacity(count + 2);
    match layout {
        FramingLayout::Start => {
            for k in 1..=count + 1 {
                let s = start + (k as f64) * spacing;
                if s < end - EPS {
                    stations.push(s);
                }
            }
        }
        FramingLayout::End => {
            for k in 1..=count + 1 {
                let s = end - (k as f64) * spacing;
                if s > start + EPS {
                    stations.push(s);
                }
            }
            stations.sort_by(f64::total_cmp);
        }
        FramingLayout::Centre => {
            let mid = 0.5 * (start + end);
            if mid > start + EPS && mid < end - EPS {
                stations.push(mid);
            }
            for k in 1..=count / 2 + 1 {
                let d = (k as f64) * spacing;
                if mid - d > start + EPS {
                    stations.push(mid - d);
                }
                if mid + d < end - EPS {
                    stations.push(mid + d);
                }
            }
            stations.sort_by(f64::total_cmp);
        }
    }
    stations
}

pub(crate) fn select_header(spec: &FramingSpec, clear_width_m: f64) -> Option<&HeaderSpec> {
    spec.headers
        .iter()
        .find(|h| h.up_to_m.is_none_or(|limit| clear_width_m <= limit + EPS))
        .or_else(|| spec.headers.last())
}
