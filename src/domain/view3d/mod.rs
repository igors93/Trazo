//! Native headless 3D scene engine for Trazo (T-33, T-34).
//!
//! Coordinates use right-handed architectural Z-up metres:
//! - Plan `x` → 3D `+X` (East)
//! - Plan `y` → 3D `-Y` (so plan Top `-Y` is 3D `+Y` North)
//! - Elevation `z` → 3D `+Z` (Up)

pub mod build;
pub mod bvh;
pub mod caps;
pub mod lighting;
pub mod raster;
pub mod raytrace;
pub mod textures;

use std::collections::HashMap;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

use super::element::Element;
use super::geometry::Point;
use super::model::Project;

pub use bvh::{Bvh3D, PickHit3D};
pub use raster::RasterOptions;

/// 3D vector (`f32` for GPU/CPU parity).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const Y: Self = Self {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    pub const Z: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// Converts a 2D plan point `(x, y)` + elevation `z` into 3D Z-up coordinates.
    #[inline]
    pub fn from_plan(p: Point, z: f64) -> Self {
        Self::new(p.x as f32, -(p.y as f32), z as f32)
    }

    #[inline]
    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    #[inline]
    pub fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    #[inline]
    pub fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    #[inline]
    pub fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    #[inline]
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[inline]
    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    #[inline]
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    #[inline]
    pub fn normalized(self) -> Self {
        let len = self.length();
        if len > 1e-6 {
            self.scale(1.0 / len)
        } else {
            Self::Z
        }
    }

    #[inline]
    pub fn min(self, o: Self) -> Self {
        Self::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    #[inline]
    pub fn max(self, o: Self) -> Self {
        Self::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
}

/// Column-major 4×4 matrix matching WGSL `mat4x4<f32>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4 {
    pub cols: [[f32; 4]; 4],
}

impl Mat4 {
    pub fn mul(self, rhs: Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for (c, out_col) in out.iter_mut().enumerate() {
            for (r, cell) in out_col.iter_mut().enumerate() {
                *cell = self.cols[0][r] * rhs.cols[c][0]
                    + self.cols[1][r] * rhs.cols[c][1]
                    + self.cols[2][r] * rhs.cols[c][2]
                    + self.cols[3][r] * rhs.cols[c][3];
            }
        }
        Self { cols: out }
    }

    pub fn mul_vec4(self, v: [f32; 4]) -> [f32; 4] {
        [
            self.cols[0][0] * v[0]
                + self.cols[1][0] * v[1]
                + self.cols[2][0] * v[2]
                + self.cols[3][0] * v[3],
            self.cols[0][1] * v[0]
                + self.cols[1][1] * v[1]
                + self.cols[2][1] * v[2]
                + self.cols[3][1] * v[3],
            self.cols[0][2] * v[0]
                + self.cols[1][2] * v[1]
                + self.cols[2][2] * v[2]
                + self.cols[3][2] * v[3],
            self.cols[0][3] * v[0]
                + self.cols[1][3] * v[1]
                + self.cols[2][3] * v[2]
                + self.cols[3][3] * v[3],
        ]
    }

    pub fn transform_point(self, p: Vec3) -> Vec3 {
        let v = self.mul_vec4([p.x, p.y, p.z, 1.0]);
        Vec3::new(v[0], v[1], v[2])
    }

    pub fn from_box_transform(center: Vec3, size: Vec3, yaw_rad: f32) -> Self {
        let (s, c) = yaw_rad.sin_cos();
        Self {
            cols: [
                [c * size.x, s * size.x, 0.0, 0.0],
                [-s * size.y, c * size.y, 0.0, 0.0],
                [0.0, 0.0, size.z, 0.0],
                [center.x, center.y, center.z, 1.0],
            ],
        }
    }

    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = target.sub(eye).normalized();
        let s = f.cross(up).normalized();
        let u = s.cross(f);
        Self {
            cols: [
                [s.x, u.x, -f.x, 0.0],
                [s.y, u.y, -f.y, 0.0],
                [s.z, u.z, -f.z, 0.0],
                [-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0],
            ],
        }
    }

    /// Right-handed perspective projection mapping Z to `[0, 1]` (WGPU clip space).
    pub fn perspective(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Self {
        let f = 1.0 / (fov_y_rad * 0.5).tan().max(1e-4);
        let nf = 1.0 / (near - far);
        Self {
            cols: [
                [f / aspect.max(1e-4), 0.0, 0.0, 0.0],
                [0.0, f, 0.0, 0.0],
                [0.0, 0.0, far * nf, -1.0],
                [0.0, 0.0, near * far * nf, 0.0],
            ],
        }
    }

    /// Right-handed orthographic projection mapping Z to `[0, 1]` (WGPU clip space).
    pub fn orthographic(half_w: f32, half_h: f32, near: f32, far: f32) -> Self {
        let rw = 1.0 / half_w.max(1e-4);
        let rh = 1.0 / half_h.max(1e-4);
        let nf = 1.0 / (near - far);
        Self {
            cols: [
                [rw, 0.0, 0.0, 0.0],
                [0.0, rh, 0.0, 0.0],
                [0.0, 0.0, nf, 0.0],
                [0.0, 0.0, near * nf, 1.0],
            ],
        }
    }
}

/// Axis-aligned 3D bounding box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aabb3 {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for Aabb3 {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Aabb3 {
    pub const EMPTY: Self = Self {
        min: Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY),
        max: Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY),
    };

    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self {
            min: min.min(max),
            max: min.max(max),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.min.x <= self.max.x && self.min.y <= self.max.y && self.min.z <= self.max.z
    }

    pub fn expand_point(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    pub fn expand_aabb(&mut self, other: Self) {
        if other.is_valid() {
            self.min = self.min.min(other.min);
            self.max = self.max.max(other.max);
        }
    }

    pub fn center(&self) -> Vec3 {
        self.min.add(self.max).scale(0.5)
    }

    pub fn size(&self) -> Vec3 {
        self.max.sub(self.min)
    }

    pub fn radius(&self) -> f32 {
        self.size().length() * 0.5
    }
}

/// 3D ray for BVH picking.
#[derive(Clone, Copy, Debug)]
pub struct Ray3 {
    pub origin: Vec3,
    pub dir: Vec3,
}

impl Ray3 {
    /// Intersects this ray with an infinite plane defined by `(plane_origin, plane_normal)`.
    /// Returns `None` when the ray is nearly parallel to the plane or hits behind the origin.
    pub fn intersect_plane(&self, plane_origin: Vec3, plane_normal: Vec3) -> Option<Vec3> {
        let denom = self.dir.dot(plane_normal);
        if denom.abs() < 1e-5 {
            return None;
        }
        let t = plane_origin.sub(self.origin).dot(plane_normal) / denom;
        if t < 0.0 || !t.is_finite() {
            return None;
        }
        Some(self.origin.add(self.dir.scale(t)))
    }
}

/// 6-plane view frustum extracted from a view-projection matrix for culling.
#[derive(Clone, Copy, Debug)]
pub struct Frustum3D {
    /// Planes `[a, b, c, d]` where `ax + by + cz + d >= 0` is inside.
    planes: [[f32; 4]; 6],
}

impl Frustum3D {
    pub fn from_view_proj(vp: Mat4) -> Self {
        let row =
            |r: usize| -> [f32; 4] { [vp.cols[0][r], vp.cols[1][r], vp.cols[2][r], vp.cols[3][r]] };
        let r0 = row(0);
        let r1 = row(1);
        let r2 = row(2);
        let r3 = row(3);
        let add = |a: [f32; 4], b: [f32; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
        let sub = |a: [f32; 4], b: [f32; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
        let normalize = |p: [f32; 4]| {
            let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-6);
            [p[0] / len, p[1] / len, p[2] / len, p[3] / len]
        };
        Self {
            planes: [
                normalize(add(r3, r0)), // Left
                normalize(sub(r3, r0)), // Right
                normalize(add(r3, r1)), // Bottom
                normalize(sub(r3, r1)), // Top
                normalize(r2),          // Near (WGPU z >= 0)
                normalize(sub(r3, r2)), // Far (WGPU z <= w)
            ],
        }
    }

    pub fn intersects_aabb(&self, aabb: Aabb3) -> bool {
        if !aabb.is_valid() {
            return false;
        }
        for p in &self.planes {
            let px = if p[0] >= 0.0 { aabb.max.x } else { aabb.min.x };
            let py = if p[1] >= 0.0 { aabb.max.y } else { aabb.min.y };
            let pz = if p[2] >= 0.0 { aabb.max.z } else { aabb.min.z };
            if p[0] * px + p[1] * py + p[2] * pz + p[3] < 0.0 {
                return false;
            }
        }
        true
    }
}

/// Camera projection mode.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Projection3D {
    Axonometric,
    Perspective {
        /// Vertical field of view in degrees (`20..=95`).
        fov_deg: f32,
        /// Equivalent 35mm focal length in mm (e.g. `35.0`).
        focal_length_mm: f32,
    },
}

impl Default for Projection3D {
    fn default() -> Self {
        Self::from_focal_mm(35.0)
    }
}

impl Projection3D {
    /// Perspective projection derived from 35 mm full-frame focal length (mm).
    pub fn from_focal_mm(focal_length_mm: f32) -> Self {
        let f = focal_length_mm.clamp(14.0, 150.0);
        // 35 mm full-frame vertical sensor height = 24 mm.
        let fov_deg = (2.0 * (12.0 / f).atan().to_degrees()).clamp(15.0, 95.0);
        Self::Perspective {
            fov_deg,
            focal_length_mm: f,
        }
    }
}

/// 3D camera supporting both Axonometric and Perspective views.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera3D {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub projection: Projection3D,
    /// Half vertical world span in metres when in `Axonometric` mode.
    pub ortho_half_height: f32,
    pub near: f32,
    pub far: f32,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self {
            eye: Vec3::new(14.0, -14.0, 11.0),
            target: Vec3::new(4.0, -3.0, 1.5),
            up: Vec3::Z,
            projection: Projection3D::default(),
            ortho_half_height: 9.0,
            near: 0.1,
            far: 400.0,
        }
    }
}

impl Camera3D {
    pub fn fit_bounds(bounds: Aabb3, projection: Projection3D) -> Self {
        if !bounds.is_valid() {
            return Self {
                projection,
                ..Default::default()
            };
        }
        let center = bounds.center();
        let radius = bounds.radius().max(3.0);
        let dist = match projection {
            Projection3D::Perspective { fov_deg, .. } => {
                let half_fov = (fov_deg.clamp(15.0, 100.0).to_radians() * 0.5)
                    .sin()
                    .max(0.15);
                (radius / half_fov) * 1.15
            }
            Projection3D::Axonometric => radius * 2.35,
        };
        let dir = Vec3::new(0.62, -0.62, 0.48).normalized();
        Self {
            eye: center.add(dir.scale(dist)),
            target: center,
            up: Vec3::Z,
            projection,
            ortho_half_height: (radius * 1.25).max(3.0),
            near: (dist * 0.01).clamp(0.05, 0.5),
            far: (dist * 12.0).max(200.0),
        }
    }

    pub fn view_matrix(&self) -> Mat4 {
        let up = self.safe_up();
        Mat4::look_at(self.eye, self.target, up)
    }

    pub fn proj_matrix(&self, aspect: f32) -> Mat4 {
        let aspect = aspect.max(0.1);
        match self.projection {
            Projection3D::Axonometric => {
                let hh = self.ortho_half_height.max(0.5);
                Mat4::orthographic(hh * aspect, hh, -self.far * 0.5, self.far)
            }
            Projection3D::Perspective { fov_deg, .. } => Mat4::perspective(
                fov_deg.clamp(15.0, 100.0).to_radians(),
                aspect,
                self.near,
                self.far,
            ),
        }
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.proj_matrix(aspect).mul(self.view_matrix())
    }

    pub fn frustum(&self, aspect: f32) -> Frustum3D {
        Frustum3D::from_view_proj(self.view_proj(aspect))
    }

    fn safe_up(&self) -> Vec3 {
        let fwd = self.target.sub(self.eye).normalized();
        if fwd.cross(self.up).length() < 1e-3 {
            Vec3::Y
        } else {
            self.up
        }
    }

    /// Orthonormal camera basis `(forward, right, up)`, handling `+Z`/`-Z`
    /// top and bottom views cleanly without gimbal-lock degeneracy.
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let fwd = self.target.sub(self.eye).normalized();
        let right = fwd.cross(self.safe_up()).normalized();
        let up = right.cross(fwd).normalized();
        (fwd, right, up)
    }

    /// Generates a world-space picking ray for normalized device coordinates
    /// `ndc_x in [-1, 1]` (left→right), `ndc_y in [-1, 1]` (bottom→top).
    pub fn ray_for_ndc(&self, ndc_x: f32, ndc_y: f32, aspect: f32) -> Ray3 {
        let aspect = aspect.max(0.1);
        let (fwd, right, up) = self.basis();
        match self.projection {
            Projection3D::Axonometric => {
                let hh = self.ortho_half_height.max(0.5);
                let hw = hh * aspect;
                // Match `Mat4::orthographic(..., -self.far * 0.5, self.far)` so
                // visible orthographic geometry behind `self.eye` is pickable.
                let origin = self
                    .eye
                    .sub(fwd.scale(self.far * 0.5))
                    .add(right.scale(ndc_x * hw))
                    .add(up.scale(ndc_y * hh));
                Ray3 { origin, dir: fwd }
            }
            Projection3D::Perspective { fov_deg, .. } => {
                let tan_half = (fov_deg.clamp(15.0, 100.0).to_radians() * 0.5).tan();
                let dir = fwd
                    .add(right.scale(ndc_x * tan_half * aspect))
                    .add(up.scale(ndc_y * tan_half))
                    .normalized();
                Ray3 {
                    origin: self.eye,
                    dir,
                }
            }
        }
    }

    /// Projects a world-space point into normalized device coordinates
    /// `(ndc_x in [-1, 1], ndc_y in [-1, 1], depth in [0, 1])`. Returns `None`
    /// when the point is behind the camera or degenerate.
    pub fn project_to_ndc(&self, world: Vec3, aspect: f32) -> Option<Vec3> {
        let clip = self
            .view_proj(aspect)
            .mul_vec4([world.x, world.y, world.z, 1.0]);
        if clip[3].abs() < 1e-5 || clip[3] < 0.0 {
            return None;
        }
        let inv_w = 1.0 / clip[3];
        let ndc = Vec3::new(clip[0] * inv_w, clip[1] * inv_w, clip[2] * inv_w);
        if !(ndc.x.is_finite() && ndc.y.is_finite() && ndc.z.is_finite()) {
            return None;
        }
        Some(ndc)
    }
}

/// 3D discipline filter allowing isolated inspection of architecture, structure
/// (with Trazo safety traffic-light colors!), electrical or plumbing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisciplineFilter3D {
    #[default]
    All,
    Architecture,
    Structure,
    Electrical,
    Plumbing,
}

impl DisciplineFilter3D {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Architecture,
        Self::Structure,
        Self::Electrical,
        Self::Plumbing,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Modelo Completo",
            Self::Architecture => "Só Arquitetura",
            Self::Structure => "Só Estrutura (Semáforo)",
            Self::Electrical => "Só Elétrica",
            Self::Plumbing => "Só Hidráulica",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "todos" | "all" | "completo" => Some(Self::All),
            "arquitetura" | "architecture" | "arq" => Some(Self::Architecture),
            "estrutura" | "structure" | "est" => Some(Self::Structure),
            "eletrica" | "elétrica" | "electrical" | "ele" => Some(Self::Electrical),
            "hidraulica" | "hidráulica" | "hidro" | "plumbing" => Some(Self::Plumbing),
            _ => None,
        }
    }
}

/// Visual rendering style (expanded with full controls in T-34).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualStyle3D {
    #[default]
    Shaded,
    HiddenLine,
    Wireframe,
    ConsistentColors,
}

impl VisualStyle3D {
    pub const ALL: [Self; 4] = [
        Self::Shaded,
        Self::HiddenLine,
        Self::Wireframe,
        Self::ConsistentColors,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Shaded => "Sombreado",
            Self::HiddenLine => "Linha Oculta",
            Self::Wireframe => "Aramado",
            Self::ConsistentColors => "Cores Consistentes",
        }
    }
}

/// 6-face axis-aligned 3D Section Box (expanded with interactive faces & caps in T-34).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectionBox3D {
    pub enabled: bool,
    pub min: Vec3,
    pub max: Vec3,
    pub sync_with_plan: bool,
}

impl Default for SectionBox3D {
    fn default() -> Self {
        Self {
            enabled: false,
            min: Vec3::new(-2.0, -14.0, -1.0),
            max: Vec3::new(14.0, 2.0, 7.0),
            sync_with_plan: false,
        }
    }
}

impl SectionBox3D {
    pub fn from_bounds(bounds: Aabb3) -> Self {
        let pad = Vec3::new(0.4, 0.4, 0.3);
        Self {
            enabled: false,
            min: bounds.min.sub(pad),
            max: bounds.max.add(pad),
            sync_with_plan: false,
        }
    }

    pub fn contains_point(&self, p: Vec3) -> bool {
        if !self.enabled {
            return true;
        }
        p.x >= self.min.x
            && p.x <= self.max.x
            && p.y >= self.min.y
            && p.y <= self.max.y
            && p.z >= self.min.z
            && p.z <= self.max.z
    }
}

/// Active 3D work plane rendered in Pass 5 (selectable via Triad Alt+Click in T-35).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum WorkPlaneAxis {
    XY,
    XZ,
    YZ,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkPlane3D {
    pub axis: WorkPlaneAxis,
    pub offset_m: f32,
    pub visible: bool,
    pub spacing_m: f32,
}

impl Default for WorkPlane3D {
    fn default() -> Self {
        Self {
            axis: WorkPlaneAxis::XY,
            offset_m: 0.0,
            visible: true,
            spacing_m: 1.0,
        }
    }
}

/// Vertex layout shared by CPU rasterizer and `wgpu` 5-pass pipeline.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex3D {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    /// Planar face identifier driving crease edge detection in Pass 3.
    pub plane_id: u32,
    /// Procedural/image material slot (0 = flat color).
    pub material_id: u32,
}

/// GPU instance transform + color for repeated 3D boxes (columns, mullions, fixtures, runs).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Instance3D {
    pub col0: [f32; 4],
    pub col1: [f32; 4],
    pub col2: [f32; 4],
    pub col3: [f32; 4],
    pub color: [f32; 4],
    pub plane_id_offset: u32,
    pub material_id: u32,
    pub _pad: [u32; 2],
}

/// Metadata paired 1:1 with `Scene3D::instances` for BVH picking and culling.
#[derive(Clone, Copy, Debug)]
pub struct InstanceMeta3D {
    pub element: Option<Element>,
    pub bounds: Aabb3,
}

/// Line vertex for Pass 4 (level lines, axes, wireframe) and Pass 5 (work plane).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct LineVertex3D {
    pub pos: [f32; 3],
    pub color: [f32; 4],
}

/// Key identifying an incrementally updatable geometry fragment inside [`Scene3D`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FragmentKey {
    Wall(usize, u64),
    Opening(usize, u64),
    RoomSlab(usize, u64),
    Ceiling(usize, u64),
    Roof(usize, u64),
    SkeletonRoof(u64),
    Beam(usize, u64),
    Framing,
    Rebars,
    PlumbingNetwork,
    Stair(usize, u64),
    CurtainGlass(usize, u64),
    Run(usize, u64),
    Family(usize, u64),
    Mass(u64),
    Toposolid,
    Terrain,
}

/// Base `plane_id` offset assigned to instanced 3D objects (columns, fixtures,
/// curtain mullions, conduits). Shared between mesh construction, BVH picking,
/// and per-face paint matching.
pub const INSTANCE_PLANE_ID_BASE: u32 = 1_000_000;
/// Number of `plane_id` slots reserved per 3D instance.
pub const INSTANCE_PLANE_ID_STRIDE: u32 = 8;

/// Computes a stable content hash over `paints` (keys, texture kinds, RGBA,
/// tile sizes, and custom image payloads) for incremental 3D cache invalidation.
pub fn hash_face_paints(paints: &[textures::FacePaint]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    paints.len().hash(&mut h);
    for p in paints {
        p.key.element_key.hash(&mut h);
        p.key.plane_id.hash(&mut h);
        p.material.texture.hash(&mut h);
        for c in p.material.base_rgba {
            c.to_bits().hash(&mut h);
        }
        p.material.tile_size_m.to_bits().hash(&mut h);
        p.material.image_base64.hash(&mut h);
    }
    h.finish()
}

fn hash_instances(instances: &[Instance3D], meta: &[InstanceMeta3D]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    instances.len().hash(&mut h);
    for (inst, m) in instances.iter().zip(meta) {
        m.element.hash(&mut h);
        for v in inst
            .col0
            .iter()
            .chain(&inst.col1)
            .chain(&inst.col2)
            .chain(&inst.col3)
            .chain(&inst.color)
        {
            v.to_bits().hash(&mut h);
        }
        inst.material_id.hash(&mut h);
    }
    h.finish()
}

/// Cached per-element mesh fragment supporting incremental scene updates.
#[derive(Clone, Debug)]
pub struct SceneFragment {
    pub fingerprint: u64,
    pub element: Option<Element>,
    pub bounds: Aabb3,
    pub opaque_verts: Vec<Vertex3D>,
    pub opaque_indices: Vec<u32>,
    pub translucent_verts: Vec<Vertex3D>,
    pub translucent_indices: Vec<u32>,
    pub(crate) painted: bool,
}

/// Telemetry for the built 3D scene.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneStats3D {
    pub fragments: usize,
    pub reused_fragments: usize,
    pub rebuilt_fragments: usize,
    pub opaque_triangles: usize,
    pub translucent_triangles: usize,
    pub instances: usize,
    pub build_ms: f64,
}

/// Headless 3D scene built from a Trazo [`Project`].
#[derive(Clone, Debug, Default)]
pub struct Scene3D {
    pub filter: DisciplineFilter3D,
    pub fragments: HashMap<FragmentKey, SceneFragment>,
    pub instances: Vec<Instance3D>,
    pub instance_meta: Vec<InstanceMeta3D>,
    pub level_lines: Vec<LineVertex3D>,
    pub bounds: Aabb3,
    pub bvh: Bvh3D,
    pub stats: SceneStats3D,
    /// Physical sun/sky + interior luminaire environment synced from `comfort/solar` & `electrical/lighting` (4.5).
    pub lighting: lighting::LightingEnv3D,
    pub revision: u64,
    /// Per-fragment monotonic revision bumped only when that specific fragment
    /// is re-tessellated (4.2 incremental dirty-element sync).
    pub fragment_revisions: HashMap<FragmentKey, crate::domain::storage::Revision>,
    paint_fp: u64,
    instances_fp: u64,
}

impl Scene3D {
    /// Builds a fresh 3D scene from `project` under `filter`.
    pub fn build(project: &Project, filter: DisciplineFilter3D) -> Self {
        let mut scene = Self {
            filter,
            bounds: Aabb3::EMPTY,
            ..Default::default()
        };
        scene.update_incremental(project, filter);
        scene
    }

    /// Computes a fast 3D-complete fingerprint covering all storeys, heights,
    /// opening typologies/sills, roofs, structure, MEP, terrain, and face paints.
    pub fn project_fingerprint(project: &Project, filter: DisciplineFilter3D) -> u64 {
        build::hash_project_3d(project, filter)
    }

    /// Returns the live 3D bounding box of `element` across fragments and instances.
    pub fn element_bounds(&self, element: Element) -> Option<Aabb3> {
        let mut aabb = Aabb3::EMPTY;
        for frag in self.fragments.values() {
            if frag.element == Some(element) {
                aabb.expand_aabb(frag.bounds);
            }
        }
        for meta in &self.instance_meta {
            if meta.element == Some(element) {
                aabb.expand_aabb(meta.bounds);
            }
        }
        aabb.is_valid().then_some(aabb)
    }

    /// Incrementally synchronizes `self` with `project`: unchanged fragments are
    /// reused verbatim while only edited/added/removed elements are re-meshed.
    pub fn update_incremental(&mut self, project: &Project, filter: DisciplineFilter3D) {
        let t0 = Instant::now();
        let filter_changed = self.filter != filter;
        self.filter = filter;
        if filter_changed {
            self.fragments.clear();
            self.fragment_revisions.clear();
        }
        let next_paint_fp = hash_face_paints(&project.views.face_paints);
        let paint_changed = self.paint_fp != next_paint_fp;
        if paint_changed {
            // Evict only previously painted fragments so unpainting, undoing, or
            // replacing a material cleanly restores base vertex colors.
            self.fragments.retain(|_, frag| !frag.painted);
            self.paint_fp = next_paint_fp;
        }
        let (reused, rebuilt, removed, rebuilt_keys) = build::sync_scene(self, project, filter);
        for key in rebuilt_keys {
            self.fragment_revisions
                .insert(key, crate::domain::storage::Revision::fresh());
        }
        self.fragment_revisions
            .retain(|k, _| self.fragments.contains_key(k));

        self.apply_face_paints(&project.views.face_paints);
        let next_instances_fp = hash_instances(&self.instances, &self.instance_meta);
        let instances_changed = self.instances_fp != next_instances_fp;
        self.instances_fp = next_instances_fp;

        let geometry_changed = self.revision == 0
            || filter_changed
            || paint_changed
            || rebuilt > 0
            || removed > 0
            || instances_changed;
        if geometry_changed {
            self.recompute_bounds_and_bvh();
            self.revision = self.revision.wrapping_add(1);
        }
        // Sync physical sun/sky + interior luminaires while preserving user exposure & toggle.
        let prev_lights_on = self.lighting.interior_lights_on;
        let prev_exposure = self.lighting.exposure;
        let mut next_lighting = lighting::LightingEnv3D::from_project(project);
        next_lighting.interior_lights_on = prev_lights_on;
        next_lighting.exposure = prev_exposure;
        self.lighting = next_lighting;
        self.stats.fragments = self.fragments.len();
        self.stats.reused_fragments = reused;
        self.stats.rebuilt_fragments = rebuilt;
        self.stats.opaque_triangles = self
            .fragments
            .values()
            .map(|f| f.opaque_indices.len() / 3)
            .sum::<usize>()
            + self.instances.len() * 12;
        self.stats.translucent_triangles = self
            .fragments
            .values()
            .map(|f| f.translucent_indices.len() / 3)
            .sum();
        self.stats.instances = self.instances.len();
        self.stats.build_ms = t0.elapsed().as_secs_f64() * 1000.0;
    }

    /// Filters and highlights 3D fragments & instances by 4D construction
    /// schedule week (`Phase 6.5`): hides stages starting after `active_week`
    /// and highlights stages actively under construction in warm amber.
    pub fn apply_4d_week_filter(&mut self, project: &Project, active_week: f64) {
        use crate::domain::construction::{
            schedule::{build_construction_schedule, stage_for_element, stage_week_window},
            shopping::ConstructionStage,
        };
        let sched = build_construction_schedule(project);
        let stage_for_key = |key: FragmentKey| -> ConstructionStage {
            match key {
                FragmentKey::Terrain | FragmentKey::Toposolid | FragmentKey::Mass(_) => {
                    ConstructionStage::SiteAndSettingOut
                }
                FragmentKey::RoomSlab(0, _) => ConstructionStage::Foundations,
                FragmentKey::RoomSlab(_, _)
                | FragmentKey::Beam(..)
                | FragmentKey::Framing
                | FragmentKey::Rebars
                | FragmentKey::Stair(..) => ConstructionStage::Structure,
                FragmentKey::Wall(..) | FragmentKey::CurtainGlass(..) => ConstructionStage::Masonry,
                FragmentKey::Roof(..) | FragmentKey::SkeletonRoof(..) => ConstructionStage::Roof,
                FragmentKey::PlumbingNetwork | FragmentKey::Run(..) => {
                    ConstructionStage::Installations
                }
                FragmentKey::Opening(..) | FragmentKey::Ceiling(..) | FragmentKey::Family(..) => {
                    ConstructionStage::Finishes
                }
            }
        };

        let in_progress_tint = [0.95_f32, 0.64, 0.14, 1.0];
        self.fragments.retain(|&key, frag| {
            let stage = stage_for_key(key);
            let (start_w, end_w) = stage_week_window(&sched, stage);
            if active_week + 1e-4 < start_w {
                return false;
            }
            if active_week < end_w {
                for v in &mut frag.opaque_verts {
                    v.color = in_progress_tint;
                }
            }
            true
        });

        let mut kept_instances = Vec::with_capacity(self.instances.len());
        let mut kept_meta = Vec::with_capacity(self.instance_meta.len());
        for (mut inst, meta) in self
            .instances
            .drain(..)
            .zip(self.instance_meta.drain(..))
        {
            let stage = if let Some(el) = meta.element {
                stage_for_element(el)
            } else if meta.bounds.min.z < 0.0 {
                ConstructionStage::Foundations
            } else {
                ConstructionStage::Structure
            };
            let (start_w, end_w) = stage_week_window(&sched, stage);
            if active_week + 1e-4 < start_w {
                continue;
            }
            if active_week < end_w {
                inst.color = in_progress_tint;
            }
            kept_instances.push(inst);
            kept_meta.push(meta);
        }
        self.instances = kept_instances;
        self.instance_meta = kept_meta;

        self.recompute_bounds_and_bvh();
        self.revision = self.revision.wrapping_add(1);
        self.stats.fragments = self.fragments.len();
        self.stats.instances = self.instances.len();
        self.stats.opaque_triangles = self
            .fragments
            .values()
            .map(|f| f.opaque_indices.len() / 3)
            .sum::<usize>()
            + self.instances.len() * 12;
        self.stats.translucent_triangles = self
            .fragments
            .values()
            .map(|f| f.translucent_indices.len() / 3)
            .sum();
    }

    fn recompute_bounds_and_bvh(&mut self) {
        let mut bounds = Aabb3::EMPTY;
        for frag in self.fragments.values() {
            bounds.expand_aabb(frag.bounds);
        }
        for meta in &self.instance_meta {
            bounds.expand_aabb(meta.bounds);
        }
        if !bounds.is_valid() {
            bounds = Aabb3::new(Vec3::new(0.0, -6.0, 0.0), Vec3::new(8.0, 0.0, 3.0));
        }
        self.bounds = bounds;
        self.bvh = Bvh3D::build(&self.fragments, &self.instance_meta);
    }

    /// Ray-picks the nearest 3D element using the BVH.
    pub fn pick_ray(&self, ray: Ray3, section_box: Option<SectionBox3D>) -> Option<PickHit3D> {
        self.bvh
            .pick_ray(ray, &self.fragments, &self.instance_meta, section_box)
    }

    /// Applies per-face `Paint` (`PT`, T-34) material/color/texture overrides to matching vertices.
    pub fn apply_face_paints(&mut self, paints: &[textures::FacePaint]) {
        if paints.is_empty() {
            return;
        }
        let map: HashMap<
            (&str, u32),
            (
                &textures::MaterialPaintSpec,
                Option<textures::DecodedTexture>,
            ),
        > = paints
            .iter()
            .map(|p| {
                (
                    (p.key.element_key.as_str(), p.key.plane_id),
                    (
                        &p.material,
                        textures::DecodedTexture::from_spec(&p.material),
                    ),
                )
            })
            .collect();
        for frag in self.fragments.values_mut() {
            let Some(el) = frag.element else {
                continue;
            };
            let el_key = textures::element_paint_key(el);
            for v in &mut frag.opaque_verts {
                if let Some((mat, decoded)) = map.get(&(el_key.as_str(), v.plane_id)) {
                    v.color = match decoded {
                        Some(tex) => tex.sample(v.uv[0], v.uv[1]),
                        None => mat.base_rgba,
                    };
                    v.material_id = mat.texture.gpu_material_id();
                    frag.painted = true;
                }
            }
        }
        for (inst, meta) in self.instances.iter_mut().zip(&self.instance_meta) {
            let Some(el) = meta.element else {
                continue;
            };
            let el_key = textures::element_paint_key(el);
            if let Some(mat) = paints
                .iter()
                .find(|p| {
                    p.key.element_key == el_key
                        && p.key.plane_id >= inst.plane_id_offset
                        && p.key.plane_id < inst.plane_id_offset + INSTANCE_PLANE_ID_STRIDE
                })
                .map(|p| &p.material)
            {
                inst.color = mat.base_rgba;
                inst.material_id = mat.texture.gpu_material_id();
            }
        }
    }

    /// Generates Pass 5 work-plane grid line vertices inside the scene envelope.
    pub fn work_plane_lines(&self, wp: WorkPlane3D) -> Vec<LineVertex3D> {
        if !wp.visible {
            return Vec::new();
        }
        let step = wp.spacing_m.clamp(0.25, 10.0);
        let pad = 2.0f32;
        let b = self.bounds;
        let mut lines = Vec::new();
        let minor = [0.65, 0.74, 0.85, 0.55];
        let major = [0.22, 0.45, 0.78, 0.80];

        match wp.axis {
            WorkPlaneAxis::XY => {
                let x0 = ((b.min.x - pad) / step).floor() as i32;
                let x1 = ((b.max.x + pad) / step).ceil() as i32;
                let y0 = ((b.min.y - pad) / step).floor() as i32;
                let y1 = ((b.max.y + pad) / step).ceil() as i32;
                let z = wp.offset_m;
                for ix in x0..=x1.min(x0 + 80) {
                    let x = ix as f32 * step;
                    let col = if ix % 5 == 0 { major } else { minor };
                    lines.push(LineVertex3D {
                        pos: [x, y0 as f32 * step, z],
                        color: col,
                    });
                    lines.push(LineVertex3D {
                        pos: [x, y1 as f32 * step, z],
                        color: col,
                    });
                }
                for iy in y0..=y1.min(y0 + 80) {
                    let y = iy as f32 * step;
                    let col = if iy % 5 == 0 { major } else { minor };
                    lines.push(LineVertex3D {
                        pos: [x0 as f32 * step, y, z],
                        color: col,
                    });
                    lines.push(LineVertex3D {
                        pos: [x1 as f32 * step, y, z],
                        color: col,
                    });
                }
            }
            WorkPlaneAxis::XZ => {
                let x0 = ((b.min.x - pad) / step).floor() as i32;
                let x1 = ((b.max.x + pad) / step).ceil() as i32;
                let z0 = ((b.min.z - 0.5) / step).floor() as i32;
                let z1 = ((b.max.z + pad) / step).ceil() as i32;
                let y = wp.offset_m;
                for ix in x0..=x1.min(x0 + 80) {
                    let x = ix as f32 * step;
                    let col = if ix % 5 == 0 { major } else { minor };
                    lines.push(LineVertex3D {
                        pos: [x, y, z0 as f32 * step],
                        color: col,
                    });
                    lines.push(LineVertex3D {
                        pos: [x, y, z1 as f32 * step],
                        color: col,
                    });
                }
                for iz in z0..=z1.min(z0 + 40) {
                    let z = iz as f32 * step;
                    let col = if iz % 5 == 0 { major } else { minor };
                    lines.push(LineVertex3D {
                        pos: [x0 as f32 * step, y, z],
                        color: col,
                    });
                    lines.push(LineVertex3D {
                        pos: [x1 as f32 * step, y, z],
                        color: col,
                    });
                }
            }
            WorkPlaneAxis::YZ => {
                let y0 = ((b.min.y - pad) / step).floor() as i32;
                let y1 = ((b.max.y + pad) / step).ceil() as i32;
                let z0 = ((b.min.z - 0.5) / step).floor() as i32;
                let z1 = ((b.max.z + pad) / step).ceil() as i32;
                let x = wp.offset_m;
                for iy in y0..=y1.min(y0 + 80) {
                    let y = iy as f32 * step;
                    let col = if iy % 5 == 0 { major } else { minor };
                    lines.push(LineVertex3D {
                        pos: [x, y, z0 as f32 * step],
                        color: col,
                    });
                    lines.push(LineVertex3D {
                        pos: [x, y, z1 as f32 * step],
                        color: col,
                    });
                }
                for iz in z0..=z1.min(z0 + 40) {
                    let z = iz as f32 * step;
                    let col = if iz % 5 == 0 { major } else { minor };
                    lines.push(LineVertex3D {
                        pos: [x, y0 as f32 * step, z],
                        color: col,
                    });
                    lines.push(LineVertex3D {
                        pos: [x, y1 as f32 * step, z],
                        color: col,
                    });
                }
            }
        }
        lines
    }
}

#[cfg(test)]
mod face_paint_tests {
    use super::*;
    use crate::domain::{fixtures::FixtureKind, geometry::Point};

    #[test]
    fn unpainting_restores_base_colors_and_instance_picking_matches_face_paint() {
        let mut project = Project::default();
        let wall_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let col_id = project
            .add_fixture(FixtureKind::Column, Point::new(2.0, 2.0), 0.30, 0.30, 0)
            .unwrap();

        let mut scene = Scene3D::build(&project, DisciplineFilter3D::All);
        let wall_key = FragmentKey::Wall(0, wall_id);
        let orig_v = scene.fragments[&wall_key].opaque_verts[0];
        let plane_id = orig_v.plane_id;

        // Paint the wall blue, then verify vertex color changed.
        let blue = textures::MaterialPaintSpec {
            name: "Azul".to_owned(),
            texture: textures::TextureKind::Flat,
            base_rgba: [0.1, 0.2, 0.9, 1.0],
            tile_size_m: 1.0,
            image_base64: None,
            pbr: textures::PbrProperties::default(),
        };
        let red = textures::MaterialPaintSpec {
            name: "Vermelho".to_owned(),
            texture: textures::TextureKind::Flat,
            base_rgba: [0.9, 0.1, 0.1, 1.0],
            tile_size_m: 1.0,
            image_base64: None,
            pbr: textures::PbrProperties::default(),
        };
        project.views.face_paints.push(textures::FacePaint {
            key: textures::FacePaintKey {
                element_key: textures::element_paint_key(Element::Wall(wall_id)),
                plane_id,
            },
            material: blue.clone(),
        });
        let fp_blue = hash_face_paints(&project.views.face_paints);
        scene.update_incremental(&project, DisciplineFilter3D::All);
        assert_eq!(
            scene.fragments[&wall_key].opaque_verts[0].color,
            blue.base_rgba
        );

        // Replacing paint with same vec len changes hash and updates color.
        project.views.face_paints[0].material = red.clone();
        let fp_red = hash_face_paints(&project.views.face_paints);
        assert_ne!(fp_blue, fp_red);
        scene.update_incremental(&project, DisciplineFilter3D::All);
        assert_eq!(
            scene.fragments[&wall_key].opaque_verts[0].color,
            red.base_rgba
        );

        // Clearing paint (unpaint / undo) must restore the exact original color.
        project.views.face_paints.clear();
        scene.update_incremental(&project, DisciplineFilter3D::All);
        assert_eq!(
            scene.fragments[&wall_key].opaque_verts[0].color,
            orig_v.color
        );

        // Picking the instanced column returns a plane_id accepted by apply_face_paints.
        let col_pos = Vec3::from_plan(Point::new(2.0, 2.0), 1.0);
        let ray = Ray3 {
            origin: Vec3::new(2.0, col_pos.y - 3.0, 1.0),
            dir: Vec3::new(0.0, 1.0, 0.0),
        };
        let hit = scene.pick_ray(ray, None).expect("column should be hit");
        assert_eq!(hit.element, Some(Element::Fixture(col_id)));
        project.views.face_paints.push(textures::FacePaint {
            key: textures::FacePaintKey {
                element_key: textures::element_paint_key(Element::Fixture(col_id)),
                plane_id: hit.plane_id,
            },
            material: blue.clone(),
        });
        scene.update_incremental(&project, DisciplineFilter3D::All);
        let col_idx = scene
            .instance_meta
            .iter()
            .position(|m| m.element == Some(Element::Fixture(col_id)))
            .unwrap();
        assert_eq!(scene.instances[col_idx].color, blue.base_rgba);
    }

    #[test]
    fn openings_have_pickable_3d_parity_and_fixtures_emit_multipart_geometry() {
        use crate::domain::fixtures::FixtureKind;
        use crate::domain::model::OpeningKind;
        use crate::domain::openings::{DoorType, WindowType};

        // Ray-plane intersection and camera NDC projection round-trip.
        let cam = Camera3D::default();
        let target_ndc = cam.project_to_ndc(cam.target, 1.5).unwrap();
        assert!(target_ndc.x.abs() < 1e-3 && target_ndc.y.abs() < 1e-3);
        let ray = Ray3 {
            origin: Vec3::new(1.0, 2.0, 5.0),
            dir: Vec3::new(0.0, 0.0, -1.0),
        };
        let hit_p = ray
            .intersect_plane(Vec3::new(0.0, 0.0, 1.5), Vec3::Z)
            .unwrap();
        assert!((hit_p.z - 1.5).abs() < 1e-5 && (hit_p.x - 1.0).abs() < 1e-5);

        // Verify all 14 DoorTypes and 9 WindowTypes generate non-empty FragmentKey::Opening fragments.
        for door_type in DoorType::ALL {
            let mut p = Project::default();
            let w = p
                .add_wall(Point::new(0.0, 0.0), Point::new(6.0, 0.0))
                .unwrap();
            let op_id = p
                .add_opening_sized(w, OpeningKind::Door, 0.5, Some(1.6))
                .unwrap();
            p.openings[0].door_type = Some(door_type);
            let scene = Scene3D::build(&p, DisciplineFilter3D::All);
            let frag = scene
                .fragments
                .get(&FragmentKey::Opening(0, op_id))
                .expect("door should emit its own opening fragment");
            assert_eq!(frag.element, Some(Element::Opening(op_id)));
            assert!(
                !frag.opaque_indices.is_empty() || !frag.translucent_indices.is_empty(),
                "DoorType::{door_type:?} must emit 3D geometry"
            );
        }
        for win_type in WindowType::ALL {
            let mut p = Project::default();
            let w = p
                .add_wall(Point::new(0.0, 0.0), Point::new(6.0, 0.0))
                .unwrap();
            let op_id = p
                .add_opening_sized(w, OpeningKind::Window, 0.5, Some(1.6))
                .unwrap();
            p.openings[0].window_type = Some(win_type);
            let scene = Scene3D::build(&p, DisciplineFilter3D::All);
            let frag = scene
                .fragments
                .get(&FragmentKey::Opening(0, op_id))
                .expect("window should emit its own opening fragment");
            assert_eq!(frag.element, Some(Element::Opening(op_id)));
            assert!(
                !frag.opaque_indices.is_empty() || !frag.translucent_indices.is_empty(),
                "WindowType::{win_type:?} must emit 3D geometry"
            );
        }

        // Verify expanded architectural fixtures produce multi-part 3D instances.
        let mut p = Project::default();
        let bed = p
            .add_fixture(FixtureKind::BedDouble, Point::new(2.0, 2.0), 1.6, 2.0, 0)
            .unwrap();
        let sofa = p
            .add_fixture(FixtureKind::Sofa, Point::new(5.0, 2.0), 2.1, 0.9, 0)
            .unwrap();
        let ac = p
            .add_fixture(FixtureKind::AcSplit, Point::new(2.0, 5.0), 0.9, 0.25, 0)
            .unwrap();
        let tree = p
            .add_fixture(FixtureKind::Tree, Point::new(8.0, 5.0), 2.0, 2.0, 0)
            .unwrap();
        let scene = Scene3D::build(&p, DisciplineFilter3D::All);
        let count_for = |id: u64| {
            scene
                .instance_meta
                .iter()
                .filter(|m| m.element == Some(Element::Fixture(id)))
                .count()
        };
        assert!(
            count_for(bed) >= 4,
            "BedDouble should have multi-part 3D mesh"
        );
        assert!(count_for(sofa) >= 4, "Sofa should have multi-part 3D mesh");
        assert!(count_for(tree) >= 2, "Tree should have trunk + canopy");
        let ac_idx = scene
            .instance_meta
            .iter()
            .position(|m| m.element == Some(Element::Fixture(ac)))
            .unwrap();
        assert!(
            scene.instances[ac_idx].col3[2] > 2.0,
            "AcSplit should mount high near ceiling"
        );
    }

    #[test]
    fn incremental_dirty_rebuild_reuses_unchanged_revisions_and_tracks_3d_fingerprint() {
        let mut p = Project::default();
        let mut wall_ids = Vec::new();
        for i in 0..6 {
            let y = i as f64 * 2.0;
            let id = p.add_wall(Point::new(0.0, y), Point::new(4.0, y)).unwrap();
            wall_ids.push(id);
        }

        let mut scene = Scene3D::build(&p, DisciplineFilter3D::Architecture);
        assert_eq!(scene.stats.rebuilt_fragments, 6);
        let rev0 = scene.revision;
        let wall0_rev = scene.fragment_revisions[&FragmentKey::Wall(0, wall_ids[0])];
        let wall1_rev = scene.fragment_revisions[&FragmentKey::Wall(0, wall_ids[1])];

        // No-op sync keeps revision and skips redundant rebuilds.
        scene.update_incremental(&p, DisciplineFilter3D::Architecture);
        assert_eq!(scene.stats.rebuilt_fragments, 0);
        assert_eq!(scene.stats.reused_fragments, 6);
        assert_eq!(scene.revision, rev0);

        // 3D-only height edit changes project_fingerprint and rebuilds ONLY wall 0.
        let fp_before = Scene3D::project_fingerprint(&p, DisciplineFilter3D::Architecture);
        p.walls[0].height_m = Some(3.8);
        let fp_after = Scene3D::project_fingerprint(&p, DisciplineFilter3D::Architecture);
        assert_ne!(fp_before, fp_after);

        scene.update_incremental(&p, DisciplineFilter3D::Architecture);
        assert_eq!(scene.stats.rebuilt_fragments, 1);
        assert_eq!(scene.stats.reused_fragments, 5);
        assert_ne!(scene.revision, rev0);
        assert_ne!(
            scene.fragment_revisions[&FragmentKey::Wall(0, wall_ids[0])],
            wall0_rev
        );
        assert_eq!(
            scene.fragment_revisions[&FragmentKey::Wall(0, wall_ids[1])],
            wall1_rev
        );

        let wb = scene.element_bounds(Element::Wall(wall_ids[0])).unwrap();
        assert!((wb.max.z - 3.8).abs() < 0.05);
    }

    #[test]
    fn roof_overhangs_dormers_ceiling_plenums_and_stair_stringers_railings_build_in_3d() {
        use crate::domain::circulation::{
            CirculationElement, CirculationKind, RailingSide, StairShape,
        };
        use crate::domain::finishes::RoomFinishPreset;
        use crate::domain::roof::{Roof, RoofDormer, RoofSide, RoofStyle};

        let mut p = Project::default();
        // Room with suspended drywall ceiling finish (`ceiling_drop_m = 0.20`).
        let room_id = p
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        let (fin, _) = RoomFinishPreset::SocialPorcelanato.build();
        p.set_room_finishes(room_id, Some(fin)).unwrap();

        // Gable roof with 0.60 m eave overhang and 1 dormer.
        let mut roof = Roof::new(
            Point::new(0.0, 0.0),
            Point::new(5.0, 4.0),
            RoofSide::North,
            4.2,
            2.8,
        );
        roof.id = 77;
        roof.style = RoofStyle::Gable;
        roof.overhang_m = 0.60;
        let scene_no_dormer = {
            let mut p2 = p.clone();
            p2.structure.roofs.push(roof.clone());
            Scene3D::build(&p2, DisciplineFilter3D::Architecture)
        };
        let rf_base = &scene_no_dormer.fragments[&FragmentKey::Roof(0, 77)];
        assert!(
            rf_base.bounds.min.x < -0.5 && rf_base.bounds.max.x > 5.5,
            "roof overhang should extend 3D bounds past walls"
        );
        assert!(
            scene_no_dormer
                .fragments
                .contains_key(&FragmentKey::Ceiling(0, room_id)),
            "room with ceiling finish should emit 3D ceiling soffit & plenum fragment"
        );

        roof.dormers
            .push(RoofDormer::default_on(1, RoofSide::South));
        p.structure.roofs.push(roof);

        // U-shaped stair with guardrails on both sides.
        let mut stair = CirculationElement {
            id: 88,
            name: "Escada".to_owned(),
            origin: Point::new(1.0, 1.0),
            rotation_deg: 0.0,
            railing: RailingSide::Both,
            kind: CirculationKind::Stair {
                shape: StairShape::UShaped,
                width_m: 1.0,
                total_rise_m: 2.8,
                tread_m: 0.28,
                landing_depth_m: 1.0,
            },
            stair_details: Default::default(),
            extras: Default::default(),
        };
        p.circulations.push(stair.clone());
        let scene_full = Scene3D::build(&p, DisciplineFilter3D::Architecture);
        let rf_dormer = &scene_full.fragments[&FragmentKey::Roof(0, 77)];
        assert!(
            rf_dormer.translucent_indices.len() > rf_base.translucent_indices.len(),
            "dormer should add front window glazing to roof fragment"
        );
        let st_railed = &scene_full.fragments[&FragmentKey::Stair(0, 88)];
        assert!(
            st_railed.bounds.max.z > 3.5,
            "stair with handrail should reach top_rise + guard_height (~3.72 m)"
        );

        // Comparing against RailingSide::None confirms balusters + handrails were generated.
        stair.railing = RailingSide::None;
        p.circulations[0] = stair;
        let scene_unrailed = Scene3D::build(&p, DisciplineFilter3D::Architecture);
        let st_unrailed = &scene_unrailed.fragments[&FragmentKey::Stair(0, 88)];
        assert!(st_railed.opaque_indices.len() > st_unrailed.opaque_indices.len());
    }

    #[test]
    fn timeline_4d_week_filter_reveals_elements_progressively() {
        let mut p = crate::domain::samples::SampleProject::CasaTerrea.build();
        p.generate_structure();
        let sched = p.construction_schedule();

        let mut early = Scene3D::build(&p, DisciplineFilter3D::All);
        let total_frags = early.fragments.len();
        early.apply_4d_week_filter(&p, 0.0);
        assert!(
            early.fragments.len() < total_frags,
            "week 0 must hide later stages (masonry/roof/finishes)"
        );

        let mut finished = Scene3D::build(&p, DisciplineFilter3D::All);
        finished.apply_4d_week_filter(&p, f64::from(sched.total_weeks + 2));
        assert_eq!(
            finished.fragments.len(),
            total_frags,
            "after final week every fragment must be visible"
        );
    }
}
