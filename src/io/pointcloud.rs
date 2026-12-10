//! Memory-budgeted read-only 3D point-cloud underlay importer (`PTS`, `XYZ`,
//! `PLY`, `LAS`, `E57`) with spatial octree/voxel decimation for 2D/3D display
//! (4.8 / ROADMAP T-48).

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::domain::geometry::Point;
use crate::domain::georef::GeoSite;
use crate::domain::view3d::{Aabb3, LineVertex3D, Vec3};

mod e57;

/// Supported laser-scan point-cloud file formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointCloudFormat {
    Xyz,
    Pts,
    Ply,
    Las,
    E57,
}

impl PointCloudFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "xyz" | "txt" | "asc" => Some(Self::Xyz),
            "pts" => Some(Self::Pts),
            "ply" => Some(Self::Ply),
            "las" => Some(Self::Las),
            "e57" => Some(Self::E57),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Xyz => "XYZ",
            Self::Pts => "PTS",
            Self::Ply => "PLY",
            Self::Las => "LAS",
            Self::E57 => "E57",
        }
    }
}

/// Memory & voxel-decimation budget guarding against multi-GB LiDAR scans.
#[derive(Clone, Copy, Debug)]
pub struct PointCloudBudget {
    /// Maximum decimated points retained in memory (default `250_000` ≈ 4 MB).
    pub max_points: usize,
    /// Octree voxel cell size in metres used for spatial decimation (default `0.05 m`).
    pub voxel_size_m: f32,
    /// Hard cap on scanned input points before streaming stops (default `10_000_000`).
    pub max_input_points: u64,
}

impl Default for PointCloudBudget {
    fn default() -> Self {
        Self {
            max_points: 250_000,
            voxel_size_m: 0.05,
            max_input_points: 10_000_000,
        }
    }
}

/// Compact 16-byte decimated 3D point in Trazo world coordinates (metres, Z-up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudPoint {
    pub pos: [f32; 3],
    pub color: [u8; 3],
}

/// Read-only decimated point-cloud underlay ready for 2D plan slices & 3D viewport display.
#[derive(Clone, Debug)]
pub struct PointCloudUnderlay {
    pub name: String,
    pub source_path: PathBuf,
    pub format: PointCloudFormat,
    pub points: Vec<CloudPoint>,
    pub original_count: u64,
    pub bounds: Aabb3,
    pub voxel_size_m: f32,
    pub visible: bool,
    pub notes: Option<String>,
    /// How the file's coordinates were placed in Trazo's 3D world.
    pub placement: CloudPlacement,
}

/// How a cloud's own coordinates were placed in Trazo's 3D world.
#[derive(Clone, Debug, PartialEq)]
pub enum CloudPlacement {
    /// Kept as they were: near the project origin.
    AsIs,
    /// Survey coordinates (E, N, level) placed through the project's
    /// georeference site, so the cloud meets the model.
    Georeferenced { site: String },
    /// Far coordinates with no georeference to place them: moved near the
    /// origin by subtracting `origin` while still in double precision.
    Shifted { origin: [f64; 3] },
}

/// Coordinates within this distance of the origin keep about a millimetre
/// in `f32`, so they are kept as they are, metres.
const LOCAL_REACH_M: f64 = 10_000.0;
/// A cloud whose first point lies within this distance of the project's
/// base point is taken as survey coordinates of the site, metres.
const SITE_REACH_M: f64 = 20_000.0;

/// How every point of one cloud is moved before it becomes `f32`.
enum Transform {
    AsIs,
    Site(GeoSite),
    Shift([f64; 3]),
}

impl Transform {
    /// Chosen from the cloud's first point: survey coordinates near the
    /// project's base point go through the georeference, coordinates near
    /// the origin stay, and any others are shifted by a whole-metre origin.
    fn for_first(first: [f64; 3], site: Option<&GeoSite>) -> Self {
        if let Some(site) = site
            && (first[0] - site.base_east).hypot(first[1] - site.base_north) <= SITE_REACH_M
        {
            return Self::Site(site.clone());
        }
        if first.iter().all(|v| v.abs() <= LOCAL_REACH_M) {
            Self::AsIs
        } else {
            Self::Shift(first.map(f64::floor))
        }
    }

    /// The point in Trazo's 3D world (Z-up, plan `y` flipped), still `f64`.
    fn apply(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        match self {
            Self::AsIs => [x, y, z],
            Self::Site(site) => {
                let plan = site.to_internal(x, y);
                [plan.x, -plan.y, z - site.base_level]
            }
            Self::Shift([ox, oy, oz]) => [x - ox, y - oy, z - oz],
        }
    }

    fn placement(&self) -> CloudPlacement {
        match self {
            Self::AsIs => CloudPlacement::AsIs,
            Self::Site(site) => CloudPlacement::Georeferenced {
                site: site.name.clone(),
            },
            Self::Shift(origin) => CloudPlacement::Shifted { origin: *origin },
        }
    }
}

impl PointCloudUnderlay {
    /// A sentence on where the cloud was placed, when it was moved.
    pub fn placement_note(&self) -> Option<String> {
        match &self.placement {
            CloudPlacement::AsIs => None,
            CloudPlacement::Georeferenced { site } => Some(format!(
                "Posicionada pelo georreferenciamento do local {site}."
            )),
            CloudPlacement::Shifted { origin } => {
                Some(crate::domain::decimal::decimal_commas(&format!(
                    "Coordenadas distantes da origem: a nuvem foi trazida para perto dela subtraindo E {:.0}, N {:.0}, cota {:.0}; georreferencie o projeto para alinhá-la ao modelo.",
                    origin[0], origin[1], origin[2]
                )))
            }
        }
    }

    /// Extracts a horizontal 2D plan slice (`z_min..=z_max`) for snapping/tracing in 2D.
    #[allow(dead_code)]
    pub fn slice_2d(&self, z_min: f32, z_max: f32) -> Vec<(Point, [u8; 3])> {
        self.points
            .iter()
            .filter(|pt| pt.pos[2] >= z_min && pt.pos[2] <= z_max)
            .map(|pt| {
                (
                    Point::new(f64::from(pt.pos[0]), -f64::from(pt.pos[1])),
                    pt.color,
                )
            })
            .collect()
    }

    /// Converts decimated points into crisp 3D cross-tick vertices for GPU/CPU line rendering.
    pub fn to_3d_line_ticks(
        &self,
        max_display_points: usize,
        tick_half_m: f32,
    ) -> Vec<LineVertex3D> {
        if !self.visible || self.points.is_empty() {
            return Vec::new();
        }
        let step = (self.points.len() / max_display_points.max(1)).max(1);
        let mut out = Vec::with_capacity((self.points.len() / step + 1) * 4);
        let h = tick_half_m.clamp(0.01, 0.25);
        for pt in self.points.iter().step_by(step) {
            let col = [
                f32::from(pt.color[0]) / 255.0,
                f32::from(pt.color[1]) / 255.0,
                f32::from(pt.color[2]) / 255.0,
                0.88,
            ];
            let [x, y, z] = pt.pos;
            out.push(LineVertex3D {
                pos: [x - h, y, z],
                color: col,
            });
            out.push(LineVertex3D {
                pos: [x + h, y, z],
                color: col,
            });
            out.push(LineVertex3D {
                pos: [x, y, z - h],
                color: col,
            });
            out.push(LineVertex3D {
                pos: [x, y, z + h],
                color: col,
            });
        }
        out
    }
}

/// Streaming octree voxel-grid accumulator enforcing [`PointCloudBudget`].
struct VoxelAccumulator {
    inv_voxel: f32,
    max_points: usize,
    voxels: HashMap<(i32, i32, i32), CloudPoint>,
    bounds: Aabb3,
    original_count: u64,
    site: Option<GeoSite>,
    transform: Option<Transform>,
}

impl VoxelAccumulator {
    fn new(budget: PointCloudBudget, site: Option<&GeoSite>) -> Self {
        Self {
            inv_voxel: 1.0 / budget.voxel_size_m.max(0.005),
            max_points: budget.max_points.max(64),
            voxels: HashMap::new(),
            bounds: Aabb3::EMPTY,
            original_count: 0,
            site: site.cloned(),
            transform: None,
        }
    }

    /// Adds one point; without a colour of its own it takes the height
    /// tint of its placed level, not of the file's (a survey at 810 m would
    /// saturate it).
    fn push(&mut self, x: f64, y: f64, z: f64, rgb: Option<[u8; 3]>) {
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return;
        }
        self.original_count += 1;
        // Placed in double precision first: survey coordinates in the
        // millions keep only half a metre in `f32`.
        let site = self.site.as_ref();
        let [wx, wy, wz] = self
            .transform
            .get_or_insert_with(|| Transform::for_first([x, y, z], site))
            .apply([x, y, z]);
        let p = [wx as f32, wy as f32, wz as f32];
        let rgb = rgb.unwrap_or_else(|| elevation_tint(wz));
        self.bounds.expand_point(Vec3::new(p[0], p[1], p[2]));
        let key = (
            (p[0] * self.inv_voxel).floor() as i32,
            (p[1] * self.inv_voxel).floor() as i32,
            (p[2] * self.inv_voxel).floor() as i32,
        );
        if self.voxels.contains_key(&key) {
            return;
        }
        // If voxel table hits budget cap, coarsen octree cell size by 2× in-place.
        if self.voxels.len() >= self.max_points {
            self.coarsen();
        }
        let key2 = (
            (p[0] * self.inv_voxel).floor() as i32,
            (p[1] * self.inv_voxel).floor() as i32,
            (p[2] * self.inv_voxel).floor() as i32,
        );
        self.voxels
            .entry(key2)
            .or_insert(CloudPoint { pos: p, color: rgb });
    }

    fn coarsen(&mut self) {
        self.inv_voxel *= 0.5;
        let old = std::mem::take(&mut self.voxels);
        for (_, pt) in old {
            let k = (
                (pt.pos[0] * self.inv_voxel).floor() as i32,
                (pt.pos[1] * self.inv_voxel).floor() as i32,
                (pt.pos[2] * self.inv_voxel).floor() as i32,
            );
            self.voxels.entry(k).or_insert(pt);
        }
    }

    fn finish(
        self,
        path: &Path,
        format: PointCloudFormat,
        notes: Option<String>,
    ) -> Result<PointCloudUnderlay, String> {
        if self.voxels.is_empty() {
            return Err(format!(
                "Nenhum ponto 3D válido encontrado em {}.",
                path.display()
            ));
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Nuvem de Pontos")
            .to_owned();
        let placement = self
            .transform
            .as_ref()
            .map_or(CloudPlacement::AsIs, Transform::placement);
        Ok(PointCloudUnderlay {
            name,
            source_path: path.to_path_buf(),
            format,
            points: self.voxels.into_values().collect(),
            original_count: self.original_count,
            bounds: self.bounds,
            voxel_size_m: 1.0 / self.inv_voxel,
            visible: true,
            notes,
            placement,
        })
    }
}

/// Imports a read-only point cloud (`PTS`, `XYZ`, `PLY`, `LAS`, `E57`) using
/// streaming octree decimation bounded by `budget` (4.8). Survey
/// coordinates near `site`'s base point are placed through the project's
/// georeference.
pub fn import_point_cloud(
    path: &Path,
    budget: PointCloudBudget,
    site: Option<&GeoSite>,
) -> Result<PointCloudUnderlay, String> {
    let format = PointCloudFormat::from_path(path).ok_or_else(|| {
        "Formato de nuvem de pontos não suportado. Use PTS, XYZ, PLY, LAS ou E57.".to_owned()
    })?;
    let acc = VoxelAccumulator::new(budget, site);
    match format {
        PointCloudFormat::Xyz | PointCloudFormat::Pts => {
            import_ascii_xyz_pts(path, format, budget, acc)
        }
        PointCloudFormat::Ply => import_ply(path, budget, acc),
        PointCloudFormat::Las => import_las(path, budget, acc),
        PointCloudFormat::E57 => import_e57(path, budget, acc),
    }
}

/// The numbers of one XYZ/PTS line by position, or `None` when one does not
/// parse: dropping it would shift every later column. With `;` the fields
/// are separated by `;` and a comma is a decimal comma; with a decimal
/// point a comma separates fields; with neither, a comma between fields
/// separated by spaces is a decimal comma (`812,45 7394,12 10,5`).
fn xyz_fields(line: &str) -> Option<Vec<f64>> {
    let decimal_comma =
        line.contains(';') || (!line.contains('.') && line.split_whitespace().count() >= 3);
    line.split(|c: char| c == ';' || c.is_whitespace() || (c == ',' && !decimal_comma))
        .filter(|token| !token.is_empty())
        .map(|token| {
            if decimal_comma {
                token.replace(',', ".").parse::<f64>().ok()
            } else {
                token.parse::<f64>().ok()
            }
        })
        .collect()
}

fn import_ascii_xyz_pts(
    path: &Path,
    format: PointCloudFormat,
    budget: PointCloudBudget,
    mut acc: VoxelAccumulator,
) -> Result<PointCloudUnderlay, String> {
    let file =
        File::open(path).map_err(|e| format!("Não foi possível abrir {}: {e}", path.display()))?;
    let reader = BufReader::new(file);
    for (line_idx, line) in reader.lines().enumerate() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        // `.pts` files start with a single integer point count on line 0.
        if format == PointCloudFormat::Pts && line_idx == 0 && trimmed.parse::<u64>().is_ok() {
            continue;
        }
        let Some(nums) = xyz_fields(trimmed) else {
            continue;
        };
        if nums.len() < 3 {
            continue;
        }
        let rgb = if nums.len() >= 7 {
            // PTS: x y z intensity r g b
            Some([
                nums[4].clamp(0.0, 255.0) as u8,
                nums[5].clamp(0.0, 255.0) as u8,
                nums[6].clamp(0.0, 255.0) as u8,
            ])
        } else if nums.len() >= 6 {
            // XYZRGB: x y z r g b (0..1 or 0..255)
            let scale = if nums[3] <= 1.0 && nums[4] <= 1.0 && nums[5] <= 1.0 {
                255.0
            } else {
                1.0
            };
            Some([
                (nums[3] * scale).clamp(0.0, 255.0) as u8,
                (nums[4] * scale).clamp(0.0, 255.0) as u8,
                (nums[5] * scale).clamp(0.0, 255.0) as u8,
            ])
        } else {
            None
        };
        acc.push(nums[0], nums[1], nums[2], rgb);
        if acc.original_count >= budget.max_input_points {
            break;
        }
    }
    acc.finish(path, format, None)
}

fn import_ply(
    path: &Path,
    budget: PointCloudBudget,
    mut acc: VoxelAccumulator,
) -> Result<PointCloudUnderlay, String> {
    let file = File::open(path)
        .map_err(|e| format!("Não foi possível abrir PLY {}: {e}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut is_ascii = false;
    let mut is_binary_le = false;
    let mut vertex_count = 0u64;
    let mut in_vertex = false;
    let mut props: Vec<(String, String)> = Vec::new();

    let mut line = String::new();
    let mut header_ok = false;
    for _ in 0..256 {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("Erro ao ler cabeçalho PLY: {e}"))?;
        if n == 0 {
            break;
        }
        let t = line.trim();
        if t == "end_header" {
            header_ok = true;
            break;
        }
        let parts: Vec<&str> = t.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }
        match parts[0] {
            "format" if parts.len() >= 2 => {
                is_ascii = parts[1] == "ascii";
                is_binary_le = parts[1] == "binary_little_endian";
            }
            "element" if parts.len() >= 3 => {
                in_vertex = parts[1] == "vertex";
                if in_vertex {
                    vertex_count = parts[2].parse().unwrap_or(0);
                }
            }
            "property" if in_vertex && parts.len() >= 3 && parts[1] != "list" => {
                props.push((parts[1].to_owned(), parts[2].to_owned()));
            }
            _ => {}
        }
    }
    if !header_ok || vertex_count == 0 {
        return Err("Arquivo PLY inválido ou sem vértices.".to_owned());
    }

    let ix = props
        .iter()
        .position(|(_, n)| n == "x")
        .ok_or("PLY sem propriedade 'x'.")?;
    let iy = props
        .iter()
        .position(|(_, n)| n == "y")
        .ok_or("PLY sem propriedade 'y'.")?;
    let iz = props
        .iter()
        .position(|(_, n)| n == "z")
        .ok_or("PLY sem propriedade 'z'.")?;
    let ir = props.iter().position(|(_, n)| n == "red" || n == "r");
    let ig = props.iter().position(|(_, n)| n == "green" || n == "g");
    let ib = props.iter().position(|(_, n)| n == "blue" || n == "b");

    let limit = vertex_count.min(budget.max_input_points);

    if is_ascii {
        for _ in 0..limit {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            // By position: a token that does not parse must not shift the
            // properties after it.
            let tokens: Vec<&str> = line.split_whitespace().collect();
            let field = |i: usize| tokens.get(i).and_then(|t| t.parse::<f64>().ok());
            let (Some(x), Some(y), Some(z)) = (field(ix), field(iy), field(iz)) else {
                continue;
            };
            let channel = |i: Option<usize>| i.and_then(field).map(|v| v.clamp(0.0, 255.0) as u8);
            let rgb = match (channel(ir), channel(ig), channel(ib)) {
                (Some(r), Some(g), Some(b)) => Some([r, g, b]),
                _ => None,
            };
            acc.push(x, y, z, rgb);
        }
    } else if is_binary_le {
        let prop_size = |ty: &str| -> Option<usize> {
            match ty {
                "char" | "uchar" | "int8" | "uint8" => Some(1),
                "short" | "ushort" | "int16" | "uint16" => Some(2),
                "int" | "uint" | "int32" | "uint32" | "float" | "float32" => Some(4),
                "double" | "float64" => Some(8),
                _ => None,
            }
        };
        let mut offsets = Vec::with_capacity(props.len());
        let mut stride = 0usize;
        for (ty, _) in &props {
            let sz = prop_size(ty).ok_or_else(|| format!("Tipo PLY não suportado: {ty}"))?;
            offsets.push((stride, ty.as_str()));
            stride += sz;
        }
        let read_val = |buf: &[u8], idx: usize| -> Option<f64> {
            let (off, ty) = offsets[idx];
            match ty {
                "float" | "float32" => {
                    let b: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
                    Some(f64::from(f32::from_le_bytes(b)))
                }
                "double" | "float64" => {
                    let b: [u8; 8] = buf.get(off..off + 8)?.try_into().ok()?;
                    Some(f64::from_le_bytes(b))
                }
                "uchar" | "uint8" => Some(f64::from(*buf.get(off)?)),
                "char" | "int8" => Some(f64::from(i8::from_le_bytes([*buf.get(off)?]))),
                "ushort" | "uint16" => {
                    let b: [u8; 2] = buf.get(off..off + 2)?.try_into().ok()?;
                    Some(f64::from(u16::from_le_bytes(b)))
                }
                "short" | "int16" => {
                    let b: [u8; 2] = buf.get(off..off + 2)?.try_into().ok()?;
                    Some(f64::from(i16::from_le_bytes(b)))
                }
                "uint" | "uint32" => {
                    let b: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
                    Some(f64::from(u32::from_le_bytes(b)))
                }
                "int" | "int32" => {
                    let b: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
                    Some(f64::from(i32::from_le_bytes(b)))
                }
                // `prop_size` accepts no other type, so none reaches here.
                _ => None,
            }
        };
        let mut row = vec![0u8; stride];
        for _ in 0..limit {
            if reader.read_exact(&mut row).is_err() {
                break;
            }
            let (Some(x), Some(y), Some(z)) =
                (read_val(&row, ix), read_val(&row, iy), read_val(&row, iz))
            else {
                continue;
            };
            let rgb = match (ir, ig, ib) {
                (Some(r), Some(g), Some(b)) => Some([
                    read_val(&row, r).unwrap_or(160.0).clamp(0.0, 255.0) as u8,
                    read_val(&row, g).unwrap_or(160.0).clamp(0.0, 255.0) as u8,
                    read_val(&row, b).unwrap_or(160.0).clamp(0.0, 255.0) as u8,
                ]),
                _ => None,
            };
            acc.push(x, y, z, rgb);
        }
    } else {
        return Err(
            "Formato PLY big-endian não suportado (use ASCII ou binary_little_endian).".to_owned(),
        );
    }

    acc.finish(path, PointCloudFormat::Ply, None)
}

fn import_las(
    path: &Path,
    budget: PointCloudBudget,
    mut acc: VoxelAccumulator,
) -> Result<PointCloudUnderlay, String> {
    let mut file = File::open(path)
        .map_err(|e| format!("Não foi possível abrir LAS {}: {e}", path.display()))?;
    let mut hdr = [0u8; 227];
    file.read_exact(&mut hdr)
        .map_err(|e| format!("Cabeçalho LAS incompleto: {e}"))?;
    if &hdr[0..4] != b"LASF" {
        return Err("Arquivo não é um LAS válido (assinatura 'LASF' ausente).".to_owned());
    }
    let read_u16 = |o: usize| u16::from_le_bytes([hdr[o], hdr[o + 1]]);
    let read_u32 = |o: usize| u32::from_le_bytes([hdr[o], hdr[o + 1], hdr[o + 2], hdr[o + 3]]);
    let read_f64 = |o: usize| {
        f64::from_le_bytes([
            hdr[o],
            hdr[o + 1],
            hdr[o + 2],
            hdr[o + 3],
            hdr[o + 4],
            hdr[o + 5],
            hdr[o + 6],
            hdr[o + 7],
        ])
    };

    let offset_to_points = u64::from(read_u32(96));
    let point_format = hdr[104] & 0x3F;
    let record_len = usize::from(read_u16(105));
    let legacy_count = u64::from(read_u32(107));
    if record_len < 12 {
        return Err("Tamanho de registro LAS inválido.".to_owned());
    }
    let sx = read_f64(131);
    let sy = read_f64(139);
    let sz = read_f64(147);
    let ox = read_f64(155);
    let oy = read_f64(163);
    let oz = read_f64(171);

    let rgb_offset: Option<usize> = match point_format {
        2 => Some(20),
        3 | 5 => Some(28),
        7 | 8 | 10 => Some(30),
        _ => None,
    };

    file.seek(SeekFrom::Start(offset_to_points))
        .map_err(|e| format!("Falha ao posicionar leitura LAS: {e}"))?;
    let mut reader = BufReader::new(file);
    let mut rec = vec![0u8; record_len];
    let limit = if legacy_count > 0 {
        legacy_count.min(budget.max_input_points)
    } else {
        budget.max_input_points
    };

    for _ in 0..limit {
        if reader.read_exact(&mut rec).is_err() {
            break;
        }
        let xi = i32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
        let yi = i32::from_le_bytes([rec[4], rec[5], rec[6], rec[7]]);
        let zi = i32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]);
        let x = f64::from(xi) * sx + ox;
        let y = f64::from(yi) * sy + oy;
        let z = f64::from(zi) * sz + oz;
        let rgb = if let Some(off) = rgb_offset
            && off + 6 <= record_len
        {
            let r = u16::from_le_bytes([rec[off], rec[off + 1]]);
            let g = u16::from_le_bytes([rec[off + 2], rec[off + 3]]);
            let b = u16::from_le_bytes([rec[off + 4], rec[off + 5]]);
            Some([(r >> 8) as u8, (g >> 8) as u8, (b >> 8) as u8])
        } else {
            None
        };
        acc.push(x, y, z, rgb);
    }

    acc.finish(path, PointCloudFormat::Las, None)
}

/// Reads every scan of an ASTM E57 file: its points, posed and coloured,
/// through the same voxel budget as the other formats.
fn import_e57(
    path: &Path,
    budget: PointCloudBudget,
    mut acc: VoxelAccumulator,
) -> Result<PointCloudUnderlay, String> {
    let summary = e57::read_points(path, |[x, y, z], color| {
        acc.push(x, y, z, color);
        acc.original_count < budget.max_input_points
    })?;
    let notes = (summary.scans > 1).then(|| {
        format!(
            "{} varreduras E57 combinadas, cada uma na sua pose.",
            summary.scans
        )
    });
    acc.finish(path, PointCloudFormat::E57, notes)
}

/// Subtle elevation-based color ramp when a scan does not include RGB channels.
fn elevation_tint(z: f64) -> [u8; 3] {
    let t = ((z / 6.0).clamp(0.0, 1.0)) as f32;
    [
        (60.0 + 150.0 * t) as u8,
        (135.0 + 55.0 * (1.0 - (t - 0.5).abs() * 2.0)) as u8,
        (210.0 - 130.0 * t) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::georef::Crs;

    #[test]
    fn imports_xyz_pts_ply_and_las_with_voxel_decimation() {
        let dir = std::env::temp_dir().join("trazo-pointcloud-test-48");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. PTS with duplicate voxel points -> decimated cleanly.
        let pts_path = dir.join("scan.pts");
        std::fs::write(
            &pts_path,
            "4\n0.0 0.0 0.0 120 255 0 0\n0.01 0.01 0.01 120 255 0 0\n2.0 1.0 1.5 180 0 255 0\n4.0 3.0 2.8 200 0 0 255\n",
        )
        .unwrap();
        let cloud_pts = import_point_cloud(&pts_path, PointCloudBudget::default(), None).unwrap();
        assert_eq!(cloud_pts.original_count, 4);
        assert_eq!(
            cloud_pts.points.len(),
            3,
            "nearby points merge into one voxel"
        );
        assert_eq!(cloud_pts.slice_2d(1.0, 2.0).len(), 1);
        assert_eq!(cloud_pts.to_3d_line_ticks(100, 0.04).len(), 12);

        // 2. ASCII PLY.
        let ply_path = dir.join("scan.ply");
        std::fs::write(
            &ply_path,
            "ply\nformat ascii 1.0\nelement vertex 2\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nend_header\n1.0 2.0 0.5 200 100 50\n3.0 4.0 2.5 50 100 200\n",
        )
        .unwrap();
        let cloud_ply = import_point_cloud(&ply_path, PointCloudBudget::default(), None).unwrap();
        assert_eq!(cloud_ply.points.len(), 2);

        // 3. Binary LAS 1.2 (format 2 with RGB).
        let las_path = dir.join("scan.las");
        let mut las = vec![0u8; 227 + 26 * 2];
        las[0..4].copy_from_slice(b"LASF");
        las[96..100].copy_from_slice(&227u32.to_le_bytes()); // offset
        las[104] = 2; // format 2 (XYZ + RGB)
        las[105..107].copy_from_slice(&26u16.to_le_bytes()); // record len
        las[107..111].copy_from_slice(&2u32.to_le_bytes()); // point count
        for (o, val) in [(131, 0.001f64), (139, 0.001), (147, 0.001)] {
            las[o..o + 8].copy_from_slice(&val.to_le_bytes());
        }
        // Point 0 at (1.0, 2.0, 3.0) m
        las[227..231].copy_from_slice(&1000i32.to_le_bytes());
        las[231..235].copy_from_slice(&2000i32.to_le_bytes());
        las[235..239].copy_from_slice(&3000i32.to_le_bytes());
        // Point 1 at (5.0, 6.0, 1.0) m
        las[253..257].copy_from_slice(&5000i32.to_le_bytes());
        las[257..261].copy_from_slice(&6000i32.to_le_bytes());
        las[261..265].copy_from_slice(&1000i32.to_le_bytes());
        std::fs::write(&las_path, las).unwrap();
        let cloud_las = import_point_cloud(&las_path, PointCloudBudget::default(), None).unwrap();
        assert_eq!(cloud_las.points.len(), 2);
        assert!((cloud_las.bounds.max.x - 5.0).abs() < 1e-3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_ply_reads_every_integer_type_its_header_accepts() {
        let dir = std::env::temp_dir().join("trazo-ply-review-3-2");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Coordinates in millimetres as int32 / int16 / uint32, a signed
        // char and an 8-bit colour: integer coordinates used to be skipped.
        let header = "ply\nformat binary_little_endian 1.0\nelement vertex 2\nproperty int x\nproperty short y\nproperty uint z\nproperty char flag\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nend_header\n";
        let mut bytes = header.as_bytes().to_vec();
        for (x, y, z, flag, rgb) in [
            (-1500i32, 2500i16, 3000u32, -1i8, [10u8, 20, 30]),
            (4000, -200, 0, 5, [200, 100, 50]),
        ] {
            bytes.extend_from_slice(&x.to_le_bytes());
            bytes.extend_from_slice(&y.to_le_bytes());
            bytes.extend_from_slice(&z.to_le_bytes());
            bytes.extend_from_slice(&flag.to_le_bytes());
            bytes.extend_from_slice(&rgb);
        }
        let path = dir.join("integers.ply");
        std::fs::write(&path, bytes).unwrap();
        let cloud = import_point_cloud(&path, PointCloudBudget::default(), None).unwrap();
        assert_eq!(cloud.original_count, 2);
        let mut found: Vec<[f32; 3]> = cloud.points.iter().map(|p| p.pos).collect();
        found.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(found, [[-1500.0, 2500.0, 3000.0], [4000.0, -200.0, 0.0]]);
        assert!(cloud.points.iter().any(|p| p.color == [10, 20, 30]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ascii_columns_keep_their_position_and_decimal_commas() {
        // Each field is read by position: a value that does not parse
        // rejects its line instead of shifting the columns after it.
        assert_eq!(xyz_fields("1.0 2.0 3.0"), Some(vec![1.0, 2.0, 3.0]));
        assert_eq!(
            xyz_fields("812,45 7394,12 10,5"),
            Some(vec![812.45, 7394.12, 10.5])
        );
        assert_eq!(
            xyz_fields("812,55;7394,30;10,7"),
            Some(vec![812.55, 7394.3, 10.7])
        );
        assert_eq!(
            xyz_fields("812.50,7394.20,10.6"),
            Some(vec![812.5, 7394.2, 10.6])
        );
        assert_eq!(xyz_fields("1.0, 2.0, 3.0"), Some(vec![1.0, 2.0, 3.0]));
        assert_eq!(xyz_fields("1,2,3"), Some(vec![1.0, 2.0, 3.0]));
        assert_eq!(xyz_fields("812.60 abc 10.8"), None);

        let dir = std::env::temp_dir().join("trazo-ascii-review-3-3");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xyz = dir.join("survey.xyz");
        std::fs::write(
            &xyz,
            "# levantamento\n812,45 7394,12 10,5\n812.50,7394.20,10.6\n812.60 abc 10.8\n812.65 7394.40 10.9 255 0 0\n",
        )
        .unwrap();
        let cloud = import_point_cloud(&xyz, PointCloudBudget::default(), None).unwrap();
        assert_eq!(cloud.original_count, 3);
        assert!(
            (cloud.bounds.min.x - 812.45).abs() < 1e-3,
            "{:?}",
            cloud.bounds
        );
        assert!(
            (cloud.bounds.max.y - 7394.4).abs() < 1e-3,
            "{:?}",
            cloud.bounds
        );
        assert!(cloud.points.iter().any(|p| p.color == [255, 0, 0]));

        // ASCII PLY: a bad coordinate drops the vertex, a bad colour only
        // its colour; neither moves the other values.
        let ply = dir.join("scan.ply");
        std::fs::write(
            &ply,
            "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nend_header\n1.0 x 0.5 200 100 50\n3.0 4.0 2.5 50 ? 200\n5.0 6.0 1.0 10 20 30\n",
        )
        .unwrap();
        let cloud = import_point_cloud(&ply, PointCloudBudget::default(), None).unwrap();
        assert_eq!(cloud.original_count, 2);
        assert!(
            (cloud.bounds.max.z - 2.5).abs() < 1e-6,
            "{:?}",
            cloud.bounds
        );
        assert!(
            cloud
                .points
                .iter()
                .any(|p| p.pos == [3.0, 4.0, 2.5] && p.color == elevation_tint(2.5))
        );
        assert!(cloud.points.iter().any(|p| p.color == [10, 20, 30]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn survey_coordinates_keep_their_precision_and_meet_the_georeferenced_model() {
        let dir = std::env::temp_dir().join("trazo-cloud-review-3-4");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // UTM coordinates: two points 2 cm apart, where `f32` resolves only
        // 6 cm in easting and 0.5 m in northing.
        let survey = dir.join("survey.xyz");
        std::fs::write(
            &survey,
            "712345.120 7394567.340 810.000\n712345.140 7394567.340 810.000\n712346.000 7394568.000 811.500\n",
        )
        .unwrap();
        let fine = PointCloudBudget {
            voxel_size_m: 0.005,
            ..PointCloudBudget::default()
        };

        // Without a georeference the cloud is brought near the origin,
        // subtracting a whole-metre origin in double precision.
        let cloud = import_point_cloud(&survey, fine, None).unwrap();
        assert_eq!(
            cloud.placement,
            CloudPlacement::Shifted {
                origin: [712_345.0, 7_394_567.0, 810.0]
            }
        );
        assert_eq!(cloud.points.len(), 3, "the 2 cm apart points stay apart");
        let mut xs: Vec<f32> = cloud.points.iter().map(|p| p.pos[0]).collect();
        xs.sort_by(f32::total_cmp);
        assert!(
            (xs[0] - 0.12).abs() < 1e-4 && (xs[1] - 0.14).abs() < 1e-4,
            "{xs:?}"
        );
        assert!(
            cloud
                .placement_note()
                .is_some_and(|n| n.contains("georreferencie"))
        );

        // With the project's georeference the cloud lands on the model:
        // E 712345.12, N 7394567.34 is 0.12 m east and 0.34 m north of the
        // base point at plan (5, 5), so plan (5.12, 4.66), 3D (5.12, -4.66).
        let site = GeoSite {
            name: "Obra".to_owned(),
            crs: Crs::utm_for(-23.55, -46.63),
            base_internal: Point::new(5.0, 5.0),
            base_east: 712_345.0,
            base_north: 7_394_567.0,
            base_level: 810.0,
            grid_rotation_deg: 0.0,
            survey: None,
        };
        let cloud = import_point_cloud(&survey, fine, Some(&site)).unwrap();
        assert_eq!(
            cloud.placement,
            CloudPlacement::Georeferenced {
                site: "Obra".to_owned()
            }
        );
        let near = |p: [f32; 3], q: [f32; 3]| (0..3).all(|k| (p[k] - q[k]).abs() < 1e-4);
        assert!(cloud.points.iter().any(|p| near(p.pos, [5.12, -4.66, 0.0])));
        // E 712346, N 7394568: 1 m east and 1 m north, plan (6, 4).
        assert!(cloud.points.iter().any(|p| near(p.pos, [6.0, -4.0, 1.5])));
        // Without colours, the height tint follows the placed level (0 and
        // 1.5 m), not the survey's 810 m, which saturated it for every point.
        assert!(
            cloud
                .points
                .iter()
                .any(|p| near(p.pos, [5.12, -4.66, 0.0]) && p.color == elevation_tint(0.0))
        );
        assert!(
            cloud
                .points
                .iter()
                .any(|p| near(p.pos, [6.0, -4.0, 1.5]) && p.color == elevation_tint(1.5))
        );
        assert_ne!(elevation_tint(0.0), elevation_tint(810.0));

        // A scan near the origin keeps its coordinates, even with a site.
        let local = dir.join("room.xyz");
        std::fs::write(&local, "1.0 2.0 0.5\n").unwrap();
        let cloud = import_point_cloud(&local, fine, Some(&site)).unwrap();
        assert_eq!(cloud.placement, CloudPlacement::AsIs);
        assert_eq!(cloud.points[0].pos, [1.0, 2.0, 0.5]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Packs `values` `width` bits each, least significant bit first, as
    /// E57's bit-pack codec does.
    fn pack(values: &[u64], width: u32) -> Vec<u8> {
        let mut out = vec![0u8; (values.len() * width as usize).div_ceil(8)];
        for (i, &value) in values.iter().enumerate() {
            for b in 0..width as usize {
                if value >> b & 1 == 1 {
                    let bit = i * width as usize + b;
                    out[bit / 8] |= 1 << (bit % 8);
                }
            }
        }
        out
    }

    /// One scan for [`write_e57`]: its XML (pose and prototype), record
    /// count and one bytestream per prototype field.
    struct TestScan {
        pose: String,
        prototype: String,
        records: u64,
        streams: Vec<Vec<u8>>,
    }

    /// Writes a small but complete E57: header, one compressed-vector
    /// section per scan, the XML, all in 1024-byte pages ending in their
    /// big-endian CRC-32C.
    fn write_e57(path: &Path, scans: &[TestScan]) {
        let phys = |logical: usize| (logical / 1020 * 1024 + logical % 1020) as u64;
        let mut l = vec![0u8; 48];
        let mut offsets = Vec::new();
        for scan in scans {
            let section = l.len();
            l.extend_from_slice(&[0u8; 32]);
            let data = l.len();
            let mut packet = vec![1u8, 0, 0, 0];
            packet.extend_from_slice(&(scan.streams.len() as u16).to_le_bytes());
            for stream in &scan.streams {
                packet.extend_from_slice(&(stream.len() as u16).to_le_bytes());
            }
            for stream in &scan.streams {
                packet.extend_from_slice(stream);
            }
            while packet.len() % 4 != 0 {
                packet.push(0);
            }
            let length_minus_one = (packet.len() - 1) as u16;
            packet[2..4].copy_from_slice(&length_minus_one.to_le_bytes());
            l.extend_from_slice(&packet);
            l[section] = 1;
            l[section + 8..section + 16]
                .copy_from_slice(&((32 + packet.len()) as u64).to_le_bytes());
            l[section + 16..section + 24].copy_from_slice(&phys(data).to_le_bytes());
            offsets.push(phys(section));
        }
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<e57Root type=\"Structure\" xmlns=\"http://www.astm.org/COMMIT/E57/2010-e57-v1.0\"><formatName type=\"String\"><![CDATA[ASTM E57 3D Imaging Data File]]></formatName><data3D type=\"Vector\" allowHeterogeneousChildren=\"1\">",
        );
        for (scan, offset) in scans.iter().zip(&offsets) {
            xml.push_str(&format!(
                "<vectorChild type=\"Structure\">{}<points type=\"CompressedVector\" fileOffset=\"{offset}\" recordCount=\"{}\"><prototype type=\"Structure\">{}</prototype><codecs type=\"Vector\" allowHeterogeneousChildren=\"1\"/></points></vectorChild>",
                scan.pose, scan.records, scan.prototype
            ));
        }
        xml.push_str("</data3D></e57Root>");
        let xml_start = l.len();
        l.extend_from_slice(xml.as_bytes());
        let pages = l.len().div_ceil(1020);
        l[0..8].copy_from_slice(b"ASTM-E57");
        l[8..12].copy_from_slice(&1u32.to_le_bytes());
        l[16..24].copy_from_slice(&((pages * 1024) as u64).to_le_bytes());
        l[24..32].copy_from_slice(&phys(xml_start).to_le_bytes());
        l[32..40].copy_from_slice(&(xml.len() as u64).to_le_bytes());
        l[40..48].copy_from_slice(&1024u64.to_le_bytes());
        let mut file = Vec::with_capacity(pages * 1024);
        for chunk in l.chunks(1020) {
            let mut page = chunk.to_vec();
            page.resize(1020, 0);
            let crc = e57::crc32c(&page);
            file.extend_from_slice(&page);
            file.extend_from_slice(&crc.to_be_bytes());
        }
        std::fs::write(path, file).unwrap();
    }

    fn sample_scans() -> Vec<TestScan> {
        // Scan 1: 500 points, ScaledInteger at 1 mm in 18 bits (records
        // cross page boundaries), 8-bit colours, an invalid point, and a
        // pose turning the scan 90° about Z and moving it by (10, 20, 0).
        let n = 500u64;
        let raw = |metres: f64| ((metres / 0.001).round() as i64 + 100_000) as u64;
        let xs: Vec<u64> = (0..n).map(|i| raw(i as f64 * 0.1 - 25.0)).collect();
        let ys: Vec<u64> = (0..n).map(|_| raw(2.0)).collect();
        let zs: Vec<u64> = (0..n).map(|i| raw((i % 7) as f64 * 0.5)).collect();
        let reds: Vec<u64> = (0..n).map(|i| i % 256).collect();
        let state: Vec<u64> = (0..n).map(|i| if i == 3 { 2 } else { 0 }).collect();
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let scaled = |axis: &str| {
            format!(
                "<cartesian{axis} type=\"ScaledInteger\" minimum=\"-100000\" maximum=\"100000\" scale=\"1e-3\"/>"
            )
        };
        let color = |c: &str| format!("<color{c} type=\"Integer\" minimum=\"0\" maximum=\"255\"/>");
        let first = TestScan {
            pose: format!(
                "<pose type=\"Structure\"><rotation type=\"Structure\"><w type=\"Float\">{half}</w><x type=\"Float\"/><y type=\"Float\"/><z type=\"Float\">{half}</z></rotation><translation type=\"Structure\"><x type=\"Float\">10</x><y type=\"Float\">20</y><z type=\"Float\"/></translation></pose>"
            ),
            prototype: format!(
                "{}{}{}{}{}{}<cartesianInvalidState type=\"Integer\" minimum=\"0\" maximum=\"2\"/>",
                scaled("X"),
                scaled("Y"),
                scaled("Z"),
                color("Red"),
                color("Green"),
                color("Blue")
            ),
            records: n,
            streams: vec![
                pack(&xs, 18),
                pack(&ys, 18),
                pack(&zs, 18),
                pack(&reds, 8),
                pack(&vec![0; n as usize], 8),
                pack(&vec![255; n as usize], 8),
                pack(&state, 2),
            ],
        };
        // Scan 2: two spherical points in double precision, no pose.
        let double = |values: &[f64]| {
            values
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        let second = TestScan {
            pose: String::new(),
            prototype: "<sphericalRange type=\"Float\"/><sphericalAzimuth type=\"Float\"/><sphericalElevation type=\"Float\"/>".to_owned(),
            records: 2,
            streams: vec![
                double(&[2.0, 1.0]),
                double(&[0.0, std::f64::consts::FRAC_PI_2]),
                double(&[0.0, 0.0]),
            ],
        };
        vec![first, second]
    }

    #[test]
    fn e57_points_are_read_from_their_compressed_vectors() {
        let dir = std::env::temp_dir().join("trazo-e57-review-3-1");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scan.e57");
        write_e57(&path, &sample_scans());

        // Every point is read, not a 50-point envelope of the bounds.
        let mut seen = Vec::new();
        let summary = e57::read_points(&path, |p, color| {
            seen.push((p, color));
            true
        })
        .unwrap();
        assert_eq!(summary.scans, 2);
        assert_eq!(summary.records, 502);
        assert_eq!(seen.len(), 501, "the invalid point is skipped");
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-6);
        // Point 0 at (-25, 2, 0) turned 90° about Z and moved: (8, -5, 0).
        assert!(
            seen.iter()
                .any(|(p, c)| near(*p, [8.0, -5.0, 0.0]) && *c == Some([0, 0, 255]))
        );
        // Point 3 is invalid: (-24.7, 2, 1.5) would land at (8, -4.7, 1.5).
        assert!(!seen.iter().any(|(p, _)| near(*p, [8.0, -4.7, 1.5])));
        // Spherical points become (2, 0, 0) and (0, 1, 0), without colour.
        assert!(
            seen.iter()
                .any(|(p, c)| near(*p, [2.0, 0.0, 0.0]) && c.is_none())
        );
        assert!(seen.iter().any(|(p, _)| near(*p, [0.0, 1.0, 0.0])));

        let cloud = import_point_cloud(&path, PointCloudBudget::default(), None).unwrap();
        assert_eq!(cloud.original_count, 501);
        assert!(
            cloud.points.len() > 400,
            "{} points kept",
            cloud.points.len()
        );
        assert!(
            cloud
                .notes
                .as_deref()
                .is_some_and(|n| n.contains("2 varreduras"))
        );

        // A changed byte fails its page's checksum.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[1500] ^= 0x40;
        std::fs::write(&path, bytes).unwrap();
        let refusal = import_point_cloud(&path, PointCloudBudget::default(), None).unwrap_err();
        assert!(refusal.contains("checksum"), "{refusal}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reads reference files from libE57Format's test data when
    /// `TRAZO_E57_SAMPLES` names a folder holding them.
    #[test]
    #[ignore = "needs TRAZO_E57_SAMPLES with libE57Format test files"]
    fn reads_the_libe57format_reference_files() {
        let dir = PathBuf::from(std::env::var_os("TRAZO_E57_SAMPLES").expect("TRAZO_E57_SAMPLES"));
        for (file, records, x_min, x_max) in [
            ("bunnyDouble.e57", 30_571, -0.094_689, 0.061_009),
            ("bunnyInt32.e57", 30_571, -0.094_689, 0.061_009),
            ("ColouredCubeFloat.e57", 7_680, -0.5, 0.5),
            ("ColourRepresentation.e57", 153, -0.5, 0.5),
        ] {
            let (mut count, mut lo, mut hi, mut coloured) = (0u64, f64::MAX, f64::MIN, 0u64);
            e57::read_points(&dir.join(file), |[x, _, _], color| {
                count += 1;
                lo = lo.min(x);
                hi = hi.max(x);
                coloured += u64::from(color.is_some());
                true
            })
            .unwrap_or_else(|e| panic!("{file}: {e}"));
            assert_eq!(count, records, "{file}");
            assert!(
                (lo - x_min).abs() < 1e-5 && (hi - x_max).abs() < 1e-5,
                "{file}: {lo}..{hi}"
            );
            if file.starts_with("Colour") {
                assert_eq!(coloured, records, "{file}");
            }
        }
        assert!(e57::read_points(&dir.join("bad-crc.e57"), |_, _| true).is_err());
        let zero = e57::read_points(&dir.join("ZeroPoints.e57"), |_, _| true).unwrap();
        assert_eq!(zero.records, 0);
    }
}
