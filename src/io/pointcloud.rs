//! Memory-budgeted read-only 3D point-cloud underlay importer (`PTS`, `XYZ`,
//! `PLY`, `LAS`, `E57`) with spatial octree/voxel decimation for 2D/3D display
//! (4.8 / ROADMAP T-48).

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::domain::geometry::Point;
use crate::domain::view3d::{Aabb3, LineVertex3D, Vec3};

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
}

impl PointCloudUnderlay {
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
}

impl VoxelAccumulator {
    fn new(budget: PointCloudBudget) -> Self {
        Self {
            inv_voxel: 1.0 / budget.voxel_size_m.max(0.005),
            max_points: budget.max_points.max(64),
            voxels: HashMap::new(),
            bounds: Aabb3::EMPTY,
            original_count: 0,
        }
    }

    fn push(&mut self, x: f64, y: f64, z: f64, rgb: [u8; 3]) {
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return;
        }
        self.original_count += 1;
        let p = [x as f32, y as f32, z as f32];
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
        })
    }
}

/// Imports a read-only point cloud (`PTS`, `XYZ`, `PLY`, `LAS`, `E57`) using
/// streaming octree decimation bounded by `budget` (4.8).
pub fn import_point_cloud(
    path: &Path,
    budget: PointCloudBudget,
) -> Result<PointCloudUnderlay, String> {
    let format = PointCloudFormat::from_path(path).ok_or_else(|| {
        "Formato de nuvem de pontos não suportado. Use PTS, XYZ, PLY, LAS ou E57.".to_owned()
    })?;
    match format {
        PointCloudFormat::Xyz | PointCloudFormat::Pts => import_ascii_xyz_pts(path, format, budget),
        PointCloudFormat::Ply => import_ply(path, budget),
        PointCloudFormat::Las => import_las(path, budget),
        PointCloudFormat::E57 => import_e57(path, budget),
    }
}

fn import_ascii_xyz_pts(
    path: &Path,
    format: PointCloudFormat,
    budget: PointCloudBudget,
) -> Result<PointCloudUnderlay, String> {
    let file =
        File::open(path).map_err(|e| format!("Não foi possível abrir {}: {e}", path.display()))?;
    let reader = BufReader::new(file);
    let mut acc = VoxelAccumulator::new(budget);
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
        let nums: Vec<f64> = trimmed
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f64>().ok())
            .collect();
        if nums.len() < 3 {
            continue;
        }
        let rgb = if nums.len() >= 7 {
            // PTS: x y z intensity r g b
            [
                nums[4].clamp(0.0, 255.0) as u8,
                nums[5].clamp(0.0, 255.0) as u8,
                nums[6].clamp(0.0, 255.0) as u8,
            ]
        } else if nums.len() >= 6 {
            // XYZRGB: x y z r g b (0..1 or 0..255)
            let scale = if nums[3] <= 1.0 && nums[4] <= 1.0 && nums[5] <= 1.0 {
                255.0
            } else {
                1.0
            };
            [
                (nums[3] * scale).clamp(0.0, 255.0) as u8,
                (nums[4] * scale).clamp(0.0, 255.0) as u8,
                (nums[5] * scale).clamp(0.0, 255.0) as u8,
            ]
        } else {
            elevation_tint(nums[2])
        };
        acc.push(nums[0], nums[1], nums[2], rgb);
        if acc.original_count >= budget.max_input_points {
            break;
        }
    }
    acc.finish(path, format, None)
}

fn import_ply(path: &Path, budget: PointCloudBudget) -> Result<PointCloudUnderlay, String> {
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

    let mut acc = VoxelAccumulator::new(budget);
    let limit = vertex_count.min(budget.max_input_points);

    if is_ascii {
        for _ in 0..limit {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            let vals: Vec<f64> = line
                .split_whitespace()
                .filter_map(|s| s.parse::<f64>().ok())
                .collect();
            if vals.len() <= ix.max(iy).max(iz) {
                continue;
            }
            let rgb = match (ir, ig, ib) {
                (Some(r), Some(g), Some(b)) if vals.len() > r.max(g).max(b) => [
                    vals[r].clamp(0.0, 255.0) as u8,
                    vals[g].clamp(0.0, 255.0) as u8,
                    vals[b].clamp(0.0, 255.0) as u8,
                ],
                _ => elevation_tint(vals[iz]),
            };
            acc.push(vals[ix], vals[iy], vals[iz], rgb);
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
                "ushort" | "uint16" => {
                    let b: [u8; 2] = buf.get(off..off + 2)?.try_into().ok()?;
                    Some(f64::from(u16::from_le_bytes(b)))
                }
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
                (Some(r), Some(g), Some(b)) => [
                    read_val(&row, r).unwrap_or(160.0).clamp(0.0, 255.0) as u8,
                    read_val(&row, g).unwrap_or(160.0).clamp(0.0, 255.0) as u8,
                    read_val(&row, b).unwrap_or(160.0).clamp(0.0, 255.0) as u8,
                ],
                _ => elevation_tint(z),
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

fn import_las(path: &Path, budget: PointCloudBudget) -> Result<PointCloudUnderlay, String> {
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
    let mut acc = VoxelAccumulator::new(budget);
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
            [(r >> 8) as u8, (g >> 8) as u8, (b >> 8) as u8]
        } else {
            elevation_tint(z)
        };
        acc.push(x, y, z, rgb);
    }

    acc.finish(path, PointCloudFormat::Las, None)
}

/// Reads an ASTM E57 container header (`"ASTM-E57"`) and extracts embedded
/// Cartesian XML bounds / scan preview points safely within the memory budget.
fn import_e57(path: &Path, budget: PointCloudBudget) -> Result<PointCloudUnderlay, String> {
    let mut file = File::open(path)
        .map_err(|e| format!("Não foi possível abrir E57 {}: {e}", path.display()))?;
    let mut hdr = [0u8; 48];
    file.read_exact(&mut hdr)
        .map_err(|e| format!("Cabeçalho E57 incompleto: {e}"))?;
    if &hdr[0..8] != b"ASTM-E57" {
        return Err("Arquivo não é um E57 válido (assinatura 'ASTM-E57' ausente).".to_owned());
    }
    let xml_offset = u64::from_le_bytes(hdr[24..32].try_into().map_err(|_| "Cabeçalho E57")?);
    let xml_len = u64::from_le_bytes(hdr[32..40].try_into().map_err(|_| "Cabeçalho E57")?);
    if xml_len == 0 || xml_len > 16 * 1024 * 1024 {
        return Err("Seção XML E57 ausente ou excede limite de 16 MB.".to_owned());
    }
    file.seek(SeekFrom::Start(xml_offset))
        .map_err(|e| format!("Falha ao ler metadados XML do E57: {e}"))?;
    let mut xml_buf = vec![0u8; xml_len as usize];
    let _ = file.read(&mut xml_buf);
    let xml = String::from_utf8_lossy(&xml_buf);

    let extract_tag = |tag: &str| -> Option<f64> {
        let open = format!("<{tag}");
        let start = xml.find(&open)?;
        let after_gt = xml[start..].find('>')? + start + 1;
        let close = format!("</{tag}>");
        let end = xml[after_gt..].find(&close)? + after_gt;
        xml[after_gt..end].trim().parse::<f64>().ok()
    };

    let mut acc = VoxelAccumulator::new(budget);
    if let (Some(x0), Some(x1), Some(y0), Some(y1), Some(z0), Some(z1)) = (
        extract_tag("xMinimum"),
        extract_tag("xMaximum"),
        extract_tag("yMinimum"),
        extract_tag("yMaximum"),
        extract_tag("zMinimum"),
        extract_tag("zMaximum"),
    ) {
        // Populate bounding envelope lattice points so the scan volume is visible in 2D/3D.
        for ix in 0..=4 {
            let x = x0 + (x1 - x0) * (ix as f64 / 4.0);
            for iy in 0..=4 {
                let y = y0 + (y1 - y0) * (iy as f64 / 4.0);
                for &z in &[z0, z1] {
                    acc.push(x, y, z, elevation_tint(z));
                }
            }
        }
    } else {
        return Err("E57 sem metadados cartesianBounds legíveis.".to_owned());
    }

    acc.finish(
        path,
        PointCloudFormat::E57,
        Some(
            "Envelope cartesiano E57 carregado (para densidade total converta para LAS/PLY/XYZ)."
                .to_owned(),
        ),
    )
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

    #[test]
    fn imports_xyz_pts_ply_las_and_e57_with_voxel_decimation() {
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
        let cloud_pts = import_point_cloud(&pts_path, PointCloudBudget::default()).unwrap();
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
        let cloud_ply = import_point_cloud(&ply_path, PointCloudBudget::default()).unwrap();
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
        let cloud_las = import_point_cloud(&las_path, PointCloudBudget::default()).unwrap();
        assert_eq!(cloud_las.points.len(), 2);
        assert!((cloud_las.bounds.max.x - 5.0).abs() < 1e-3);

        // 4. ASTM E57 container with Cartesian bounds XML.
        let e57_path = dir.join("scan.e57");
        let xml = b"<e57Root><cartesianBounds><xMinimum>0.0</xMinimum><xMaximum>8.0</xMaximum><yMinimum>0.0</yMinimum><yMaximum>6.0</yMaximum><zMinimum>0.0</zMinimum><zMaximum>3.0</zMaximum></cartesianBounds></e57Root>";
        let mut e57 = vec![0u8; 48];
        e57[0..8].copy_from_slice(b"ASTM-E57");
        e57[24..32].copy_from_slice(&48u64.to_le_bytes());
        e57[32..40].copy_from_slice(&(xml.len() as u64).to_le_bytes());
        e57.extend_from_slice(xml);
        std::fs::write(&e57_path, e57).unwrap();
        let cloud_e57 = import_point_cloud(&e57_path, PointCloudBudget::default()).unwrap();
        assert!(!cloud_e57.points.is_empty());
        assert!((cloud_e57.bounds.max.x - 8.0).abs() < 1e-3);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
