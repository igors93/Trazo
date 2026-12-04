//! Unified linear 3D runs (T-36): pipes, ducts, electrical conduits, cable
//! trays, conductors, SPDA down/ground conductors, data cables, structural
//! beams and strip footings.
//!
//! Coordinates are stored in Trazo's model units: metres (`Point` in plan XY,
//! `offset_m` / `end_offset_m` upwards in Z relative to the storey elevation).
//! A run carries only its endpoints, offsets, justification, section type and
//! system name; 2D footprints, mitered corners, sloped prisms and clipped 3D
//! tubes are derived deterministically on demand.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use super::geometry::{Point, polygon_area};
use super::graphics::StyleCategory;
use super::model::{Project, Wall};

/// Geometric tolerance in metres (1 mm), matching Trazo's join precision.
pub const TOL_M: f64 = 0.001;
/// Maximum allowed slope from horizontal (degrees) for structural runs (beam / strip footing).
pub const MAX_SLOPE_DEG: f64 = 75.0;
/// Polygon sides for circular run cross-sections and cylindrical meshes.
pub const CIRCLE_SIDES: usize = 24;

fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// All disciplines supported by [`Run`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    Beam,
    #[serde(alias = "stripfooting")]
    StripFooting,
    Pipe,
    Duct,
    Conduit,
    #[serde(alias = "cabletray")]
    CableTray,
    Wire,
    #[serde(alias = "downconductor")]
    DownConductor,
    #[serde(alias = "groundconductor")]
    GroundConductor,
    Cable,
}

/// IFC4 class, predefined type and legacy category table.
const IFC_TABLE: &[(RunKind, &str, &str)] = &[
    (RunKind::Beam, "IFCBEAM", ".BEAM."),
    (RunKind::StripFooting, "IFCFOOTING", ".STRIP_FOOTING."),
    (RunKind::Pipe, "IFCPIPESEGMENT", ".RIGIDSEGMENT."),
    (RunKind::Duct, "IFCDUCTSEGMENT", ".RIGIDSEGMENT."),
    (
        RunKind::Conduit,
        "IFCCABLECARRIERSEGMENT",
        ".CONDUITSEGMENT.",
    ),
    (
        RunKind::CableTray,
        "IFCCABLECARRIERSEGMENT",
        ".CABLETRAYSEGMENT.",
    ),
    (
        RunKind::CableTray,
        "IFCCABLECARRIERSEGMENT",
        ".CABLELADDERSEGMENT.",
    ),
    (RunKind::Wire, "IFCCABLESEGMENT", ".CABLESEGMENT."),
    (
        RunKind::DownConductor,
        "IFCCABLESEGMENT",
        ".CONDUCTORSEGMENT.",
    ),
    (
        RunKind::GroundConductor,
        "IFCCABLESEGMENT",
        ".CONDUCTORSEGMENT.",
    ),
    (RunKind::Cable, "IFCCABLESEGMENT", ".CABLESEGMENT."),
];

impl RunKind {
    pub const ALL: [RunKind; 10] = [
        RunKind::Beam,
        RunKind::StripFooting,
        RunKind::Pipe,
        RunKind::Duct,
        RunKind::Conduit,
        RunKind::CableTray,
        RunKind::Wire,
        RunKind::DownConductor,
        RunKind::GroundConductor,
        RunKind::Cable,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Beam => "Viga",
            Self::StripFooting => "Sapata corrida",
            Self::Pipe => "Tubulação",
            Self::Duct => "Duto",
            Self::Conduit => "Eletroduto",
            Self::CableTray => "Eletrocalha",
            Self::Wire => "Condutor elétrico",
            Self::DownConductor => "Descida SPDA",
            Self::GroundConductor => "Aterramento SPDA",
            Self::Cable => "Cabo de dados",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Beam => "viga",
            Self::StripFooting => "sapata_corrida",
            Self::Pipe => "tubo",
            Self::Duct => "duto",
            Self::Conduit => "eletroduto",
            Self::CableTray => "eletrocalha",
            Self::Wire => "condutor",
            Self::DownConductor => "descida_spda",
            Self::GroundConductor => "aterramento_spda",
            Self::Cable => "cabo_dados",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        let key = raw.trim().to_lowercase();
        match key.as_str() {
            "viga" | "beam" => Some(Self::Beam),
            "sapata" | "sapata_corrida" | "stripfooting" | "strip_footing" => {
                Some(Self::StripFooting)
            }
            "tubo" | "tubulacao" | "tubulação" | "pipe" => Some(Self::Pipe),
            "duto" | "duct" => Some(Self::Duct),
            "eletroduto" | "conduit" => Some(Self::Conduit),
            "eletrocalha" | "cabletray" | "cable_tray" => Some(Self::CableTray),
            "condutor" | "fio" | "wire" => Some(Self::Wire),
            "descida_spda" | "downconductor" | "down_conductor" => Some(Self::DownConductor),
            "aterramento_spda" | "groundconductor" | "ground_conductor" => {
                Some(Self::GroundConductor)
            }
            "cabo" | "cabo_dados" | "cable" => Some(Self::Cable),
            _ => Self::ALL
                .into_iter()
                .find(|k| k.label().to_lowercase() == key),
        }
    }

    /// Whether this kind may stand upright (vertical riser / drop / down conductor).
    /// Beams and strip footings run along spans; vertical concrete/steel supports are columns.
    pub fn may_stand(self) -> bool {
        !matches!(self, Self::Beam | Self::StripFooting)
    }

    /// Default Z justification for this kind.
    pub fn default_justify(self) -> Justify {
        if self.may_stand() {
            Justify::Centre
        } else {
            Justify::Top
        }
    }

    pub fn style_category(self) -> StyleCategory {
        match self {
            Self::Beam | Self::StripFooting => StyleCategory::Structure,
            Self::Pipe | Self::Duct => StyleCategory::Plumbing,
            Self::Conduit
            | Self::CableTray
            | Self::Wire
            | Self::DownConductor
            | Self::GroundConductor
            | Self::Cable => StyleCategory::Electrical,
        }
    }

    pub fn default_type_name(self) -> &'static str {
        match self {
            Self::Beam => "Viga padrão 15×40",
            Self::StripFooting => "Sapata corrida 40×40",
            Self::Pipe => "PVC Soldável Ø25",
            Self::Duct => "Duto retangular 20×15",
            Self::Conduit => "Eletroduto PVC Ø25",
            Self::CableTray => "Eletrocalha 100×50",
            Self::Wire => "Condutor 2,5 mm²",
            Self::DownConductor => "Descida SPDA #35",
            Self::GroundConductor => "Anel aterramento #50",
            Self::Cable => "Cabo UTP Cat6",
        }
    }

    /// IFC4 entity class & predefined type (placeholder mapping used in T-36 / T-44).
    pub fn ifc_mapping(self) -> (&'static str, &'static str) {
        IFC_TABLE
            .iter()
            .find(|(k, _, _)| *k == self)
            .map_or(("IFCBEAM", ".BEAM."), |(_, class, kind)| (*class, *kind))
    }

    pub fn from_ifc(class: &str, kind: Option<&str>, declared: Option<RunKind>) -> Option<Self> {
        let norm_class = if class.eq_ignore_ascii_case("IFCBEAMSTANDARDCASE") {
            "IFCBEAM"
        } else {
            class
        };
        let rows: Vec<_> = IFC_TABLE
            .iter()
            .filter(|(_, c, _)| c.eq_ignore_ascii_case(norm_class))
            .collect();
        if let Some(d) = declared
            && rows.iter().any(|(rk, ..)| *rk == d)
        {
            return Some(d);
        }
        if let Some(k) = kind {
            let trimmed = k.trim_matches('.');
            if let Some((rk, ..)) = rows
                .iter()
                .find(|(_, _, pt)| pt.trim_matches('.').eq_ignore_ascii_case(trimmed))
            {
                return Some(*rk);
            }
        }
        rows.first().map(|(rk, ..)| *rk)
    }

    /// Plan & 3D RGB colour matching Brazilian discipline conventions.
    pub fn default_color_rgb(self) -> [u8; 3] {
        match self {
            Self::Beam => [138, 146, 158],
            Self::StripFooting => [124, 114, 102],
            Self::Pipe => [34, 128, 210],
            Self::Duct => [92, 162, 180],
            Self::Conduit => [216, 67, 52],
            Self::CableTray => [198, 120, 42],
            Self::Wire => [225, 160, 38],
            Self::DownConductor | Self::GroundConductor => [46, 152, 86],
            Self::Cable => [128, 86, 198],
        }
    }
}

/// Which edge of the section matches `offset_m` / `end_offset_m`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    Top,
    #[default]
    #[serde(alias = "center")]
    Centre,
    Bottom,
}

impl Justify {
    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Topo",
            Self::Centre => "Centro",
            Self::Bottom => "Base",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "top" | "topo" | "superior" => Some(Self::Top),
            "centre" | "center" | "centro" | "eixo" => Some(Self::Centre),
            "bottom" | "base" | "inferior" => Some(Self::Bottom),
            _ => None,
        }
    }
}

/// Parametric cross-section shape for steel/hollow/channel profiles (ready for T-37).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SectionShapeKind {
    #[serde(alias = "h")]
    I,
    #[serde(alias = "c", alias = "channel")]
    U,
    #[serde(alias = "angle")]
    L,
    #[serde(alias = "tee")]
    T,
    #[serde(alias = "shs", alias = "tube")]
    Rhs,
    #[serde(alias = "pipe")]
    Chs,
}

/// Structural steel or hollow cross-section (metres) used by [`RunType`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunProfile {
    pub shape: SectionShapeKind,
    pub name: String,
    /// Total height/web depth, metres.
    pub depth_m: f64,
    /// Flange/overall width, metres.
    pub flange_m: f64,
    /// Web/wall thickness, metres.
    pub web_thickness_m: f64,
    /// Flange thickness (same as `web_thickness_m` for L/RHS/CHS), metres.
    pub flange_thickness_m: f64,
    /// Rotated 180° around axis (e.g. inverted T).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turned: bool,
}

impl RunProfile {
    /// Decomposes the cross-section into axis-aligned rectangles `[x0, y0, x1, y1]`
    /// in local metres (`x` across left, `y` up), centred at `(0, 0)`.
    pub fn rect_pieces_m(&self) -> Vec<[f64; 4]> {
        let w = self.flange_m.max(0.01);
        let h = self.depth_m.max(0.01);
        let tw = self.web_thickness_m.clamp(0.002, w * 0.45);
        let tf = self.flange_thickness_m.clamp(0.002, h * 0.45);
        let (hw, hh) = (w * 0.5, h * 0.5);
        let mut rects = match self.shape {
            SectionShapeKind::I => vec![
                [-hw, hh - tf, hw, hh],
                [-hw, -hh, hw, -hh + tf],
                [-tw * 0.5, -hh + tf, tw * 0.5, hh - tf],
            ],
            SectionShapeKind::U => vec![
                [-hw, hh - tf, hw, hh],
                [-hw, -hh, hw, -hh + tf],
                [-hw, -hh + tf, -hw + tw, hh - tf],
            ],
            SectionShapeKind::L => vec![[-hw, -hh, hw, -hh + tf], [-hw, -hh + tf, -hw + tw, hh]],
            SectionShapeKind::T => {
                vec![[-hw, hh - tf, hw, hh], [-tw * 0.5, -hh, tw * 0.5, hh - tf]]
            }
            SectionShapeKind::Rhs => {
                if w <= 2.0 * tw || h <= 2.0 * tf {
                    vec![[-hw, -hh, hw, hh]]
                } else {
                    vec![
                        [-hw, hh - tf, hw, hh],
                        [-hw, -hh, hw, -hh + tf],
                        [-hw, -hh + tf, -hw + tw, hh - tf],
                        [hw - tw, -hh + tf, hw, hh - tf],
                    ]
                }
            }
            SectionShapeKind::Chs => vec![[-hw, -hh, hw, hh]],
        };
        if self.turned {
            for r in &mut rects {
                let (x0, y0, x1, y1) = (r[0], r[1], r[2], r[3]);
                *r = [-x1, -y1, -x0, -y0];
            }
        }
        rects
    }
}

/// Reusable dimension & material type for a [`Run`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunType {
    pub name: String,
    pub kind: RunKind,
    /// Cross-sectional width (or outer diameter when `round`), metres.
    pub width_m: f64,
    /// Cross-sectional depth/height, metres (ignored when `round`).
    pub depth_m: f64,
    #[serde(default)]
    pub round: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<RunProfile>,
}

/// Built-in default [`RunType`] catalogue for every [`RunKind`].
pub fn default_run_types() -> Vec<RunType> {
    vec![
        RunType {
            name: RunKind::Beam.default_type_name().to_owned(),
            kind: RunKind::Beam,
            width_m: 0.15,
            depth_m: 0.40,
            round: false,
            material: "Concreto C25".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::StripFooting.default_type_name().to_owned(),
            kind: RunKind::StripFooting,
            width_m: 0.40,
            depth_m: 0.40,
            round: false,
            material: "Concreto C25".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::Pipe.default_type_name().to_owned(),
            kind: RunKind::Pipe,
            width_m: 0.025,
            depth_m: 0.025,
            round: true,
            material: "PVC Soldável".to_owned(),
            profile: None,
        },
        RunType {
            name: "PVC Esgoto Ø100".to_owned(),
            kind: RunKind::Pipe,
            width_m: 0.100,
            depth_m: 0.100,
            round: true,
            material: "PVC Esgoto".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::Duct.default_type_name().to_owned(),
            kind: RunKind::Duct,
            width_m: 0.20,
            depth_m: 0.15,
            round: false,
            material: "Aço galvanizado".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::Conduit.default_type_name().to_owned(),
            kind: RunKind::Conduit,
            width_m: 0.025,
            depth_m: 0.025,
            round: true,
            material: "PVC Rígido".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::CableTray.default_type_name().to_owned(),
            kind: RunKind::CableTray,
            width_m: 0.10,
            depth_m: 0.05,
            round: false,
            material: "Chapa galvanizada".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::Wire.default_type_name().to_owned(),
            kind: RunKind::Wire,
            width_m: 0.008,
            depth_m: 0.008,
            round: true,
            material: "Cobre 750 V".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::DownConductor.default_type_name().to_owned(),
            kind: RunKind::DownConductor,
            width_m: 0.010,
            depth_m: 0.010,
            round: true,
            material: "Cabo de cobre nu".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::GroundConductor.default_type_name().to_owned(),
            kind: RunKind::GroundConductor,
            width_m: 0.012,
            depth_m: 0.012,
            round: true,
            material: "Cobre nu enterrado".to_owned(),
            profile: None,
        },
        RunType {
            name: RunKind::Cable.default_type_name().to_owned(),
            kind: RunKind::Cable,
            width_m: 0.008,
            depth_m: 0.008,
            round: true,
            material: "UTP Cat6".to_owned(),
            profile: None,
        },
    ]
}

/// Linear 3D element spanning between two plan points (or vertically when `start == end`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: u64,
    pub kind: RunKind,
    #[serde(rename = "type", alias = "type_name")]
    pub type_name: String,
    pub start: Point,
    pub end: Point,
    /// Height relative to storey elevation (or bottom/top/centre per `justify`), metres.
    #[serde(default)]
    pub offset_m: f64,
    /// End height relative to storey elevation; `None` keeps flat/level at `offset_m`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_offset_m: Option<f64>,
    #[serde(default)]
    pub justify: Justify,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub join: bool,
    /// Named distribution system (e.g., `"Água fria"`, `"Esgoto"`, `"Circuito 1"`, `"SPDA"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub system: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, serde_json::Value>,
}

/// Plane `z(p) = z0 + slope.x * p.x + slope.y * p.y` in world metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaneZ {
    pub z0: f64,
    pub slope: Point,
}

impl PlaneZ {
    pub fn flat(z: f64) -> Self {
        Self {
            z0: z,
            slope: Point::ORIGIN,
        }
    }

    pub fn at(self, p: Point) -> f64 {
        self.z0 + self.slope.x * p.x + self.slope.y * p.y
    }
}

/// Evaluated 3D centreline & section geometry of a [`Run`], all units in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunGeom {
    /// Start centreline `(x, y, z)` in plan XY & world elevation Z (metres).
    pub a: [f64; 3],
    /// End centreline `(x, y, z)` in plan XY & world elevation Z (metres).
    pub b: [f64; 3],
    pub width_m: f64,
    pub depth_m: f64,
    pub round: bool,
}

impl RunGeom {
    /// Resolves `r` at storey elevation `base_z_m` using section type `ty`.
    pub fn of(base_z_m: f64, r: &Run, ty: &RunType) -> Self {
        let width_m = ty.width_m.max(0.004);
        let depth_m = if ty.round {
            width_m
        } else {
            ty.depth_m.max(0.004)
        };
        let z0 = base_z_m + r.offset_m;
        let z1 = base_z_m + r.end_offset_m.unwrap_or(r.offset_m);
        let g = Self {
            a: [r.start.x, r.start.y, z0],
            b: [r.end.x, r.end.y, z1],
            width_m,
            depth_m,
            round: ty.round,
        };
        let shift = match r.justify {
            Justify::Top => -g.half(),
            Justify::Centre => 0.0,
            Justify::Bottom => g.half(),
        };
        Self {
            a: [g.a[0], g.a[1], z0 + shift],
            b: [g.b[0], g.b[1], z1 + shift],
            ..g
        }
    }

    /// True 3D length along centreline, metres.
    pub fn length(self) -> f64 {
        self.plan_length().hypot(self.b[2] - self.a[2])
    }

    /// Horizontal length projected onto XY plan, metres.
    pub fn plan_length(self) -> f64 {
        (self.b[0] - self.a[0]).hypot(self.b[1] - self.a[1])
    }

    /// Whether the run is vertical (a riser or drop).
    pub fn vertical(self) -> bool {
        self.plan_length() <= TOL_M
    }

    /// Half vertical section height measured strictly along Z (`depth / 2 * sec(theta)` for slopes, `0` when vertical).
    pub fn half(self) -> f64 {
        let plan = self.plan_length();
        if plan > TOL_M {
            self.depth_m * 0.5 * self.length() / plan
        } else {
            0.0
        }
    }

    pub fn slope_deg(self) -> f64 {
        if self.vertical() {
            90.0
        } else {
            (self.b[2] - self.a[2])
                .abs()
                .atan2(self.plan_length())
                .to_degrees()
        }
    }

    /// Whether both ends share the same Z and the run is horizontal (eligible for mitering).
    pub fn joinable(self) -> bool {
        !self.vertical() && (self.b[2] - self.a[2]).abs() <= TOL_M
    }

    pub fn z_span(self) -> (f64, f64) {
        let h = self.half();
        (self.a[2].min(self.b[2]) - h, self.a[2].max(self.b[2]) + h)
    }

    pub fn start_plan(self) -> Point {
        Point::new(self.a[0], self.a[1])
    }

    pub fn end_plan(self) -> Point {
        Point::new(self.b[0], self.b[1])
    }

    fn along(self) -> Point {
        if self.vertical() {
            Point::new(1.0, 0.0)
        } else {
            Point::new(self.b[0] - self.a[0], self.b[1] - self.a[1])
                .normalized()
                .unwrap_or(Point::new(1.0, 0.0))
        }
    }

    /// Plain unmitered footprint polygon in plan coordinates (CCW in plan axes).
    pub fn footprint(self) -> Vec<Point> {
        let a = self.start_plan();
        if !self.vertical() {
            let b = self.end_plan();
            let u = self.along();
            let n = Point::new(-u.y, u.x).scaled(self.width_m * 0.5);
            return vec![a.minus(n), b.minus(n), b.translated(n), a.translated(n)];
        }
        if self.round {
            let r = self.width_m * 0.5;
            return (0..CIRCLE_SIDES)
                .map(|i| {
                    let ang = TAU * i as f64 / CIRCLE_SIDES as f64;
                    Point::new(a.x + r * ang.cos(), a.y + r * ang.sin())
                })
                .collect();
        }
        let (hw, hd) = (self.width_m * 0.5, self.depth_m * 0.5);
        vec![
            Point::new(a.x - hw, a.y - hd),
            Point::new(a.x + hw, a.y - hd),
            Point::new(a.x + hw, a.y + hd),
            Point::new(a.x - hw, a.y + hd),
        ]
    }

    /// Footprint together with exact bottom and top capping planes.
    pub fn prism(self) -> (Vec<Point>, PlaneZ, PlaneZ) {
        let ring = self.footprint();
        if self.vertical() {
            let (lo, hi) = self.z_span();
            return (ring, PlaneZ::flat(lo), PlaneZ::flat(hi));
        }
        let a = self.start_plan();
        let along = self.along();
        let grade = (self.b[2] - self.a[2]) / self.plan_length();
        let slope = along.scaled(grade);
        let z_origin = self.a[2] - (slope.x * a.x + slope.y * a.y);
        let h = self.half();
        (
            ring,
            PlaneZ {
                z0: z_origin - h,
                slope,
            },
            PlaneZ {
                z0: z_origin + h,
                slope,
            },
        )
    }

    /// Swept structural sub-rectangles from `profile` between bottom and top planes (non-vertical only).
    pub fn swept_prisms(self, profile: &RunProfile) -> Vec<(Vec<Point>, PlaneZ, PlaneZ)> {
        if self.vertical() {
            return Vec::new();
        }
        let a = self.start_plan();
        let b = self.end_plan();
        let along = self.along();
        let normal = Point::new(-along.y, along.x);
        let grade = (self.b[2] - self.a[2]) / self.plan_length();
        let slope = along.scaled(grade);
        let z_origin = self.a[2] - (slope.x * a.x + slope.y * a.y);
        let sec = self.length() / self.plan_length();
        profile
            .rect_pieces_m()
            .into_iter()
            .filter_map(|[x0, y0, x1, y1]| {
                if (x1 - x0).abs() <= 1e-6 || (y1 - y0).abs() <= 1e-6 {
                    return None;
                }
                let p0 = normal.scaled(x0);
                let p1 = normal.scaled(x1);
                let ring = vec![
                    a.translated(p0),
                    b.translated(p0),
                    b.translated(p1),
                    a.translated(p1),
                ];
                let z0 = y0.min(y1) * sec;
                let z1 = y0.max(y1) * sec;
                Some((
                    ring,
                    PlaneZ {
                        z0: z_origin + z0,
                        slope,
                    },
                    PlaneZ {
                        z0: z_origin + z1,
                        slope,
                    },
                ))
            })
            .collect()
    }

    /// Triangulated cylinder mesh in plan-Z space `(x, y, z)` (first `caps` tris are end caps).
    pub fn tube_triangles(self) -> (Vec<[[f64; 3]; 3]>, usize) {
        let len = self.length().max(1e-6);
        let dir = [
            (self.b[0] - self.a[0]) / len,
            (self.b[1] - self.a[1]) / len,
            (self.b[2] - self.a[2]) / len,
        ];
        let mut ref_up = if dir[2].abs() < 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let u = cross3(ref_up, dir);
        let u = norm3(u).unwrap_or([1.0, 0.0, 0.0]);
        ref_up = cross3(dir, u);
        let r = self.width_m * 0.5;
        let ring = |center: [f64; 3]| -> Vec<[f64; 3]> {
            (0..CIRCLE_SIDES)
                .map(|k| {
                    let ang = TAU * k as f64 / CIRCLE_SIDES as f64;
                    let (ca, sa) = (r * ang.cos(), r * ang.sin());
                    [
                        center[0] + u[0] * ca + ref_up[0] * sa,
                        center[1] + u[1] * ca + ref_up[1] * sa,
                        center[2] + u[2] * ca + ref_up[2] * sa,
                    ]
                })
                .collect()
        };
        let ra = ring(self.a);
        let rb = ring(self.b);
        let mut tris = Vec::with_capacity(4 * CIRCLE_SIDES);
        for k in 0..CIRCLE_SIDES {
            let kn = (k + 1) % CIRCLE_SIDES;
            tris.push([self.a, ra[kn], ra[k]]);
            tris.push([self.b, rb[k], rb[kn]]);
        }
        let caps = 2 * CIRCLE_SIDES;
        for k in 0..CIRCLE_SIDES {
            let kn = (k + 1) % CIRCLE_SIDES;
            tris.push([ra[k], ra[kn], rb[k]]);
            tris.push([ra[kn], rb[kn], rb[k]]);
        }
        (tris, caps)
    }

    /// Rejects zero-length runs and beams/strip-footings steeper than `75°` or vertical.
    pub fn check(who: &str, kind: RunKind, g: &Self) -> Result<(), String> {
        let len = g.length();
        if !len.is_finite() || len <= TOL_M {
            return Err(format!("{who}: trecho curto demais ({len:.4} m)."));
        }
        if !kind.may_stand() {
            if g.vertical() {
                return Err(format!(
                    "{who}: {} não pode ser vertical (use um pilar para elementos verticais).",
                    kind.label()
                ));
            }
            let slope = g.slope_deg();
            if slope > MAX_SLOPE_DEG {
                return Err(format!(
                    "{who}: inclinação de {slope:.1}° excede o limite de {MAX_SLOPE_DEG:.0}° para {}.",
                    kind.label()
                ));
            }
        }
        Ok(())
    }
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(v: [f64; 3]) -> Option<[f64; 3]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (l > 1e-9).then_some([v[0] / l, v[1] / l, v[2] / l])
}

// ---------------------------------------------------------------- mitering

#[derive(Clone, Copy, Debug)]
struct Arm {
    mine: bool,
    way: Point,
    ccw: Point,
    cw: Point,
    thick: f64,
}

fn overlapped_z(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

fn run_arm_at(g: &RunGeom, s: f64, forward: bool, mine: bool) -> Arm {
    let a = g.start_plan();
    let t = g.along();
    let n = Point::new(-t.y, t.x).scaled(g.width_m * 0.5);
    let p = a.translated(t.scaled(s));
    let (way, ccw, cw) = if forward {
        (t, p.translated(n), p.minus(n))
    } else {
        (t.scaled(-1.0), p.minus(n), p.translated(n))
    };
    Arm {
        mine,
        way,
        ccw,
        cw,
        thick: g.width_m,
    }
}

fn run_arm(g: &RunGeom, at_end: bool, mine: bool) -> Arm {
    run_arm_at(g, if at_end { g.plan_length() } else { 0.0 }, !at_end, mine)
}

fn wall_arm_at(w: &Wall, s: f64, forward: bool) -> Option<Arm> {
    if w.is_arc() {
        return None;
    }
    let dir = w.end.minus(w.start).normalized()?;
    let thick = w.thickness();
    let n = Point::new(-dir.y, dir.x).scaled(thick * 0.5);
    let p = w.start.translated(dir.scaled(s));
    let (way, ccw, cw) = if forward {
        (dir, p.translated(n), p.minus(n))
    } else {
        (dir.scaled(-1.0), p.minus(n), p.translated(n))
    };
    Some(Arm {
        mine: false,
        way,
        ccw,
        cw,
        thick,
    })
}

fn lying_on_run(g: &RunGeom, node: Point) -> Option<f64> {
    let a = g.start_plan();
    let t = g.along();
    let rel = node.minus(a);
    let s = rel.dot(t);
    let across = rel.dot(Point::new(-t.y, t.x));
    (s > TOL_M && s < g.plan_length() - TOL_M && across.abs() <= g.width_m * 0.5 + TOL_M)
        .then_some(s)
}

fn lying_on_wall(w: &Wall, node: Point) -> Option<f64> {
    if w.is_arc() {
        return None;
    }
    let len = w.length();
    let t = w.end.minus(w.start).normalized()?;
    let rel = node.minus(w.start);
    let s = rel.dot(t);
    let across = rel.dot(Point::new(-t.y, t.x));
    (s > TOL_M && s < len - TOL_M && across.abs() <= w.thickness() * 0.5 + TOL_M).then_some(s)
}

fn arms_at_node(
    base_z_m: f64,
    run: &Run,
    geom: &RunGeom,
    at_end: bool,
    all_runs: &[Run],
    walls: &[Wall],
    resolve_type: &impl Fn(&Run) -> RunType,
) -> (Vec<Arm>, bool) {
    let mut arms = vec![run_arm(geom, at_end, true)];
    let mut through = false;
    if !run.join || !geom.joinable() {
        return (arms, false);
    }
    let node = if at_end {
        geom.end_plan()
    } else {
        geom.start_plan()
    };
    let span = geom.z_span();
    for other in all_runs {
        if other.id == run.id || !other.join || other.kind != run.kind {
            continue;
        }
        let og = RunGeom::of(base_z_m, other, &resolve_type(other));
        if !og.joinable() || !overlapped_z(span, og.z_span()) {
            continue;
        }
        if og.start_plan().distance(node) <= TOL_M {
            arms.push(run_arm(&og, false, false));
        } else if og.end_plan().distance(node) <= TOL_M {
            arms.push(run_arm(&og, true, false));
        } else if let Some(s) = lying_on_run(&og, node) {
            arms.push(run_arm_at(&og, s, true, false));
            arms.push(run_arm_at(&og, s, false, false));
            through = true;
        }
    }
    if run.kind == RunKind::StripFooting {
        for w in walls {
            if w.is_arc() || (span.1 - base_z_m).abs() > TOL_M {
                continue;
            }
            if w.start.distance(node) <= TOL_M {
                if let Some(arm) = wall_arm_at(w, 0.0, true) {
                    arms.push(arm);
                }
            } else if w.end.distance(node) <= TOL_M {
                if let Some(arm) = wall_arm_at(w, w.length(), false) {
                    arms.push(arm);
                }
            } else if let Some(s) = lying_on_wall(w, node) {
                if let Some(a1) = wall_arm_at(w, s, true) {
                    arms.push(a1);
                }
                if let Some(a2) = wall_arm_at(w, s, false) {
                    arms.push(a2);
                }
                through = true;
            }
        }
    }
    arms.sort_by(|a, b| a.way.y.atan2(a.way.x).total_cmp(&b.way.y.atan2(b.way.x)));
    (arms, through)
}

fn line_intersection(p0: Point, p1: Point, q0: Point, q1: Point) -> Option<Point> {
    let r = p1.minus(p0);
    let s = q1.minus(q0);
    let denom = r.x * s.y - r.y * s.x;
    if denom.abs() <= 1e-12 {
        return None;
    }
    let qp = q0.minus(p0);
    let t = (qp.x * s.y - qp.y * s.x) / denom;
    Some(Point::new(p0.x + t * r.x, p0.y + t * r.y))
}

fn end_cap(
    base_z_m: f64,
    run: &Run,
    geom: &RunGeom,
    at_end: bool,
    all_runs: &[Run],
    walls: &[Wall],
    resolve_type: &impl Fn(&Run) -> RunType,
) -> Vec<Point> {
    let (arms, through) = arms_at_node(base_z_m, run, geom, at_end, all_runs, walls, resolve_type);
    let n = arms.len();
    let Some(i) = arms.iter().position(|a| a.mine) else {
        return Vec::new();
    };
    if n < 2 {
        return vec![arms[i].cw, arms[i].ccw];
    }
    let (prev, me, next) = (&arms[(i + n - 1) % n], &arms[i], &arms[(i + 1) % n]);
    let node = if at_end {
        geom.end_plan()
    } else {
        geom.start_plan()
    };
    let limit = arms.iter().map(|a| a.thick).fold(0.0, f64::max);
    let meet = |face: Point, other: Point, other_way: Point| {
        line_intersection(
            face,
            face.translated(me.way),
            other,
            other.translated(other_way),
        )
        .filter(|c| (-limit..=limit).contains(&c.minus(node).dot(me.way)))
        .unwrap_or(face)
    };
    let (cw, ccw) = (
        meet(me.cw, prev.ccw, prev.way),
        meet(me.ccw, next.cw, next.way),
    );
    if through {
        vec![cw, ccw]
    } else {
        vec![cw, node, ccw]
    }
}

fn cap_is_plain(geom: &RunGeom, at_end: bool, cap: &[Point]) -> bool {
    let sq = run_arm(geom, at_end, true);
    cap.len() == 2 && cap[0].distance(sq.cw) <= 1e-6 && cap[1].distance(sq.ccw) <= 1e-6
}

/// Mitered 2D outline polygon (in metres) of `run`, joining same-kind runs and
/// (for strip footings) straight walls at shared endpoints/T-junctions.
pub fn run_outline(
    base_z_m: f64,
    run: &Run,
    ty: &RunType,
    all_runs: &[Run],
    walls: &[Wall],
    resolve_type: &impl Fn(&Run) -> RunType,
) -> Vec<Point> {
    let geom = RunGeom::of(base_z_m, run, ty);
    if !geom.joinable() {
        return geom.footprint();
    }
    let start = end_cap(base_z_m, run, &geom, false, all_runs, walls, resolve_type);
    let end = end_cap(base_z_m, run, &geom, true, all_runs, walls, resolve_type);
    if cap_is_plain(&geom, false, &start) && cap_is_plain(&geom, true, &end) {
        return geom.footprint();
    }
    let mut ring = start;
    ring.extend(end);
    ring.dedup_by(|a, b| a.distance(*b) <= 1e-6);
    if ring.len() >= 3 && polygon_area(&ring) < 0.0 {
        ring.reverse();
    }
    ring
}

/// Miter cutting half-space planes `(p0, p1, inside_pt)` at one end of a flat joined run.
pub fn end_cuts(
    base_z_m: f64,
    run: &Run,
    ty: &RunType,
    at_end: bool,
    all_runs: &[Run],
    walls: &[Wall],
    resolve_type: &impl Fn(&Run) -> RunType,
) -> Vec<(Point, Point, Point)> {
    let geom = RunGeom::of(base_z_m, run, ty);
    if !geom.joinable() {
        return Vec::new();
    }
    let cap = end_cap(base_z_m, run, &geom, at_end, all_runs, walls, resolve_type);
    if cap.len() < 2 || cap_is_plain(&geom, at_end, &cap) {
        return Vec::new();
    }
    let inside = if at_end {
        geom.start_plan()
    } else {
        geom.end_plan()
    };
    let mut cuts: Vec<(Point, Point, Point)> = Vec::new();
    for seg in cap.windows(2) {
        let (p0, p1) = (seg[0], seg[1]);
        let d = p1.minus(p0);
        let dl = d.length();
        if dl <= 1e-9 {
            continue;
        }
        let same_line = cuts.iter().any(|&(q0, q1, _)| {
            let e = q1.minus(q0);
            let el = e.length();
            let cross = (d.x * e.y - d.y * e.x).abs();
            let off = ((q0.x - p0.x) * d.y - (q0.y - p0.y) * d.x).abs();
            cross <= 1e-9 * dl * el && off <= 1e-6 * dl
        });
        if !same_line {
            cuts.push((p0, p1, inside));
        }
    }
    cuts
}

/// Clips cylindrical triangles `(x, y, z)` against upright miter planes and re-caps cut faces cleanly.
pub fn clip_tube(
    tris: Vec<[[f64; 3]; 3]>,
    caps: usize,
    cuts: &[(Point, Point, Point)],
) -> (Vec<[[f64; 3]; 3]>, usize) {
    const EPS: f64 = 1e-6;
    if cuts.is_empty() {
        return (tris, caps);
    }
    type VertexKey = (u64, u64);
    type EdgeKey = (VertexKey, VertexKey);
    let key = |q: [f64; 3]| -> VertexKey {
        let x = if q[0] == 0.0 { 0.0 } else { q[0] }.to_bits();
        let y = if q[1] == 0.0 { 0.0 } else { q[1] }.to_bits();
        (x, y)
    };
    let edge_key = |a: [f64; 3], b: [f64; 3]| -> EdgeKey {
        let (ka, kb) = (key(a), key(b));
        if ka <= kb { (ka, kb) } else { (kb, ka) }
    };
    let split = caps.min(tris.len());
    let mut flat = tris[..split].to_vec();
    let mut sides = tris[split..].to_vec();
    let mut cut_at: HashMap<EdgeKey, [f64; 3]> = HashMap::new();

    for &(p0, p1, inside) in cuts {
        let d_vec = p1.minus(p0);
        let n_raw = Point::new(-d_vec.y, d_vec.x);
        let nd = if inside.minus(p0).dot(n_raw) < 0.0 {
            n_raw.scaled(-1.0)
        } else {
            n_raw
        };
        let signed = |q: [f64; 3]| (q[0] - p0.x) * nd.x + (q[1] - p0.y) * nd.y;
        let mut rim: BTreeMap<(i64, i64, i64), [f64; 3]> = BTreeMap::new();
        let grid = |q: [f64; 3]| {
            (
                (q[0] * 1e6).round() as i64,
                (q[1] * 1e6).round() as i64,
                (q[2] * 1e6).round() as i64,
            )
        };
        let mut clip_tri = |t: [[f64; 3]; 3]| -> Vec<[[f64; 3]; 3]> {
            let mut poly = Vec::with_capacity(4);
            for i in 0..3 {
                let (cur, next) = (t[i], t[(i + 1) % 3]);
                let (dc, dn) = (signed(cur), signed(next));
                if dc >= -EPS {
                    poly.push(cur);
                }
                if (dc > EPS && dn < -EPS) || (dc < -EPS && dn > EPS) {
                    let pt = *cut_at.entry(edge_key(cur, next)).or_insert_with(|| {
                        let f = dc / (dc - dn);
                        [
                            cur[0] + (next[0] - cur[0]) * f,
                            cur[1] + (next[1] - cur[1]) * f,
                            cur[2] + (next[2] - cur[2]) * f,
                        ]
                    });
                    poly.push(pt);
                }
            }
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                if signed(a).abs() <= EPS && signed(b).abs() <= EPS {
                    rim.entry(grid(a)).or_insert(a);
                    rim.entry(grid(b)).or_insert(b);
                }
            }
            (1..poly.len().saturating_sub(1))
                .map(|i| [poly[0], poly[i], poly[i + 1]])
                .collect()
        };
        for mesh in [&mut flat, &mut sides] {
            let old = std::mem::take(mesh);
            for t in old {
                mesh.extend(clip_tri(t));
            }
        }
        if rim.len() < 3 {
            continue;
        }
        let inv = 1.0 / rim.len() as f64;
        let mid = rim.values().fold([0.0; 3], |s, p| {
            [s[0] + p[0] * inv, s[1] + p[1] * inv, s[2] + p[2] * inv]
        });
        let along = d_vec.normalized().unwrap_or(Point::new(1.0, 0.0));
        let mut ring: Vec<[f64; 3]> = rim.into_values().collect();
        ring.sort_by(|a, b| {
            let angle = |q: &[f64; 3]| {
                let s = (q[0] - mid[0]) * along.x + (q[1] - mid[1]) * along.y;
                (q[2] - mid[2]).atan2(s)
            };
            angle(a).total_cmp(&angle(b))
        });
        let normal = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .fold([0.0; 3], |acc, (a, b)| {
                [
                    acc[0] + (a[1] - b[1]) * (a[2] + b[2]),
                    acc[1] + (a[2] - b[2]) * (a[0] + b[0]),
                    acc[2] + (a[0] - b[0]) * (a[1] + b[1]),
                ]
            });
        if normal[0] * (-nd.x) + normal[1] * (-nd.y) < 0.0 {
            ring.reverse();
        }
        for i in 1..ring.len() - 1 {
            let (b, c) = (ring[i], ring[i + 1]);
            let cr = cross3(
                [b[0] - ring[0][0], b[1] - ring[0][1], b[2] - ring[0][2]],
                [c[0] - ring[0][0], c[1] - ring[0][1], c[2] - ring[0][2]],
            );
            if cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2] > 1e-18 {
                flat.push([ring[0], b, c]);
            }
        }
    }
    let new_caps = flat.len();
    flat.extend(sides);
    (flat, new_caps)
}

impl Project {
    /// Resolves the [`RunType`] used by `run`, checking `self.run_types` before built-in defaults.
    pub fn resolve_run_type(&self, run: &Run) -> RunType {
        if let Some(found) = self
            .run_types
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(&run.type_name) && t.kind == run.kind)
        {
            return found.clone();
        }
        if let Some(found) = self
            .run_types
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(&run.type_name))
        {
            return found.clone();
        }
        default_run_types()
            .into_iter()
            .find(|t| t.name.eq_ignore_ascii_case(&run.type_name) && t.kind == run.kind)
            .or_else(|| default_run_types().into_iter().find(|t| t.kind == run.kind))
            .unwrap_or_else(|| default_run_types()[0].clone())
    }

    pub fn active_floor_z_m(&self) -> f64 {
        self.active_floor().map_or(0.0, |lvl| lvl.elevation_m)
    }

    /// Creates and validates a new [`Run`], returning its assigned ID.
    pub fn add_run(&mut self, mut run: Run) -> Result<u64, String> {
        if run.type_name.trim().is_empty() {
            run.type_name = run.kind.default_type_name().to_owned();
        }
        let ty = self.resolve_run_type(&run);
        let geom = RunGeom::of(self.active_floor_z_m(), &run, &ty);
        RunGeom::check(run.kind.label(), run.kind, &geom)?;
        let id = self.id();
        run.id = id;
        self.runs.push(run);
        self.ensure_all_guids();
        Ok(id)
    }

    pub fn move_run(&mut self, id: u64, delta: Point) {
        if let Some(run) = self.runs.iter_mut().find(|r| r.id == id) {
            run.start = run.start.translated(delta).rounded();
            run.end = run.end.translated(delta).rounded();
        }
    }

    pub fn delete_run(&mut self, id: u64) -> bool {
        let before = self.runs.len();
        self.runs.retain(|r| r.id != id);
        if self.runs.len() < before {
            self.pinned
                .retain(|e| *e != super::element::Element::Run(id));
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_run(
        id: u64,
        kind: RunKind,
        a: (f64, f64),
        b: (f64, f64),
        z0: f64,
        z1: Option<f64>,
    ) -> Run {
        Run {
            id,
            kind,
            type_name: kind.default_type_name().to_owned(),
            start: Point::new(a.0, a.1),
            end: Point::new(b.0, b.1),
            offset_m: z0,
            end_offset_m: z1,
            justify: kind.default_justify(),
            join: true,
            system: String::new(),
            layer_id: None,
            params: BTreeMap::new(),
        }
    }

    #[test]
    fn vertical_riser_and_sloped_pipe_are_accepted_while_vertical_beam_is_rejected() {
        let riser = test_run(1, RunKind::Pipe, (2.0, 2.0), (2.0, 2.0), 0.2, Some(2.8));
        let pipe_ty = default_run_types()
            .into_iter()
            .find(|t| t.kind == RunKind::Pipe)
            .unwrap();
        let g = RunGeom::of(0.0, &riser, &pipe_ty);
        assert!(g.vertical());
        assert!(RunGeom::check("Prumada", RunKind::Pipe, &g).is_ok());
        assert_eq!(g.footprint().len(), CIRCLE_SIDES);

        let sloped_pipe = test_run(2, RunKind::Pipe, (0.0, 0.0), (1.0, 0.0), 1.0, Some(2.5));
        let g_slope = RunGeom::of(0.0, &sloped_pipe, &pipe_ty);
        assert!(g_slope.slope_deg() < 75.0);
        assert!(RunGeom::check("Ramal", RunKind::Pipe, &g_slope).is_ok());

        let vertical_beam = test_run(3, RunKind::Beam, (1.0, 1.0), (1.0, 1.0), 2.8, Some(0.0));
        let beam_ty = default_run_types()
            .into_iter()
            .find(|t| t.kind == RunKind::Beam)
            .unwrap();
        let gb = RunGeom::of(0.0, &vertical_beam, &beam_ty);
        assert!(RunGeom::check("Viga", RunKind::Beam, &gb).is_err());

        let steep_beam = test_run(4, RunKind::Beam, (0.0, 0.0), (1.0, 0.0), 0.0, Some(5.0));
        let gs = RunGeom::of(0.0, &steep_beam, &beam_ty);
        assert!(gs.slope_deg() > MAX_SLOPE_DEG);
        assert!(RunGeom::check("Viga", RunKind::Beam, &gs).is_err());
    }

    #[test]
    fn justify_top_centre_bottom_shift_tracks_slope_and_miters_corner() {
        let mut r1 = test_run(1, RunKind::Beam, (0.0, 0.0), (3.0, 0.0), 2.8, None);
        let r2 = test_run(2, RunKind::Beam, (3.0, 0.0), (3.0, 3.0), 2.8, None);
        let beam_ty = RunType {
            name: "V15x40".into(),
            kind: RunKind::Beam,
            width_m: 0.20,
            depth_m: 0.40,
            round: false,
            material: "Concreto".into(),
            profile: None,
        };
        let g1 = RunGeom::of(0.0, &r1, &beam_ty);
        assert!((g1.z_span().1 - 2.8).abs() < 1e-9);
        assert!((g1.z_span().0 - 2.4).abs() < 1e-9);

        // Corner mitering alters the rectangular outline to > 4 vertices around the corner node.
        let poly = run_outline(0.0, &r1, &beam_ty, &[r1.clone(), r2.clone()], &[], &|_| {
            beam_ty.clone()
        });
        assert!(poly.len() >= 5, "expected mitered corner, got {poly:?}");

        r1.join = false;
        let plain = run_outline(0.0, &r1.clone(), &beam_ty, &[r1, r2], &[], &|_| {
            beam_ty.clone()
        });
        assert_eq!(plain.len(), 4);
    }

    #[test]
    fn round_tube_clip_and_ifc_mapping_work() {
        let pipe_ty = default_run_types()
            .into_iter()
            .find(|t| t.kind == RunKind::Pipe)
            .unwrap();
        let a = test_run(1, RunKind::Pipe, (0.0, 0.0), (2.0, 0.0), 1.5, None);
        let b = test_run(2, RunKind::Pipe, (2.0, 0.0), (2.0, 2.0), 1.5, None);
        let ga = RunGeom::of(0.0, &a, &pipe_ty);
        let cuts = end_cuts(0.0, &a.clone(), &pipe_ty, true, &[a, b], &[], &|_| {
            pipe_ty.clone()
        });
        assert!(!cuts.is_empty());
        let (tris, caps) = ga.tube_triangles();
        let (clipped, new_caps) = clip_tube(tris, caps, &cuts);
        assert!(new_caps >= caps && !clipped.is_empty());

        let (cls, pt) = RunKind::Pipe.ifc_mapping();
        assert_eq!(cls, "IFCPIPESEGMENT");
        assert_eq!(RunKind::from_ifc(cls, Some(pt), None), Some(RunKind::Pipe));
        assert_eq!(
            RunKind::from_ifc(
                "IFCCABLESEGMENT",
                Some(".CONDUCTORSEGMENT."),
                Some(RunKind::DownConductor)
            ),
            Some(RunKind::DownConductor)
        );
    }

    #[test]
    fn profile_pieces_generate_valid_structural_subrects() {
        let prof = RunProfile {
            shape: SectionShapeKind::I,
            name: "IPE 200".into(),
            depth_m: 0.20,
            flange_m: 0.10,
            web_thickness_m: 0.006,
            flange_thickness_m: 0.009,
            turned: false,
        };
        assert_eq!(prof.rect_pieces_m().len(), 3);
        let beam = test_run(1, RunKind::Beam, (0.0, 0.0), (4.0, 0.0), 2.8, None);
        let ty = RunType {
            name: "IPE 200".into(),
            kind: RunKind::Beam,
            width_m: 0.10,
            depth_m: 0.20,
            round: false,
            material: "Aço".into(),
            profile: Some(prof.clone()),
        };
        let prisms = RunGeom::of(0.0, &beam, &ty).swept_prisms(&prof);
        assert_eq!(prisms.len(), 3);
    }

    #[test]
    fn legacy_trazof_connectors_and_trazo_projects_deserialize_cleanly() {
        let legacy_trazof = r#"{
            "name": "Luminária antiga",
            "category": "lighting",
            "connectors": [
                { "name": "Força", "kind": "electrical", "at": ["0", "0", "0"], "direction": [0.0, 0.0, 1.0] }
            ]
        }"#;
        let parsed = crate::domain::families::Family::from_trazof(legacy_trazof).unwrap();
        assert_eq!(
            parsed.connectors[0].kind,
            crate::domain::families::ConnectorKind::Power
        );

        let mut base = Project::default();
        base.add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0));
        let mut legacy_json = serde_json::to_value(&base).unwrap();
        if let Some(obj) = legacy_json.as_object_mut() {
            obj.remove("runs");
            obj.remove("run_types");
        }
        let reloaded: Project = serde_json::from_value(legacy_json).unwrap();
        assert!(reloaded.runs.is_empty());
        assert_eq!(reloaded.walls.len(), 1);
    }

    #[test]
    fn runs_render_in_section_rings_3d_scene_bvh_and_floors() {
        use crate::domain::families::project::FaceHost;
        use crate::domain::section_engine::{SectionPrimKind, SectionWork};
        use crate::domain::view3d::{DisciplineFilter3D, Scene3D};
        use crate::domain::views::SectionLine;

        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Banheiro")
            .unwrap();
        let pid = project
            .add_run(test_run(
                0,
                RunKind::Pipe,
                (0.5, 2.0),
                (4.5, 2.0),
                1.2,
                Some(1.8),
            ))
            .unwrap();
        let _riser = project
            .add_run(test_run(
                0,
                RunKind::Conduit,
                (1.0, 1.0),
                (1.0, 1.0),
                0.2,
                Some(2.6),
            ))
            .unwrap();
        let light_id = project
            .place_family_on_face(
                "Luminária pendente",
                "",
                FaceHost::Ceiling,
                Point::new(2.5, 2.0),
                Vec::new(),
            )
            .unwrap();
        let inst = project
            .family_instances
            .iter()
            .find(|i| i.id == light_id)
            .cloned()
            .unwrap();
        let world_conns = project.instance_connectors(&inst).unwrap();
        assert_eq!(world_conns.len(), 1);
        assert!(world_conns[0].z_m.is_some());
        assert_eq!(world_conns[0].placed.load_va, Some(18.0));

        // 1. Cut section crosses the pipe at x = 2.5 -> renders a circular CutFill ring.
        let sec_view = SectionLine {
            id: 1,
            label: "AA".into(),
            target_sheet: None,
            start: Point::new(2.5, 0.0),
            end: Point::new(2.5, 4.0),
            look_left: true,
            far_clip_m: None,
            crop: None,
            show_hidden_lines: true,
            annotations: Vec::new(),
        };
        let sec = SectionWork::build_section(&project, &sec_view, None).unwrap();
        let pipe_rings: Vec<_> = sec
            .primitives
            .iter()
            .filter(|p| {
                p.element == Some(crate::domain::element::Element::Run(pid))
                    && p.kind == SectionPrimKind::CutFill
            })
            .collect();
        assert_eq!(pipe_rings.len(), 1);
        assert_eq!(pipe_rings[0].points.len(), CIRCLE_SIDES);

        // 2. 3D scene builds fragments for both Plumbing and Electrical runs + families.
        let scene_plumb = Scene3D::build(&project, DisciplineFilter3D::Plumbing);
        assert!(scene_plumb.stats.opaque_triangles > 0);
        assert!(
            scene_plumb
                .fragments
                .values()
                .any(|f| f.element == Some(crate::domain::element::Element::Run(pid)))
        );

        // 3. Switching floors preserves runs and their GUIDs.
        let orig_guid = project.guids.elements[&pid];
        let floor1 = project.ensure_default_floor();
        let _floor2 = project.add_floor("Superior", true, false);
        assert!(project.runs.is_empty());
        project.switch_floor(floor1).unwrap();
        assert_eq!(project.runs.len(), 2);
        assert_eq!(project.guids.elements[&pid], orig_guid);
    }
}
