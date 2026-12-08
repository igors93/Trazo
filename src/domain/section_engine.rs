//! Scalable multi-storey architectural section & elevation engine (`SectionWork`, T-32).
//!
//! Produces a shareable [`SectionWork`] intermediate representation used across
//! interactive section/elevation views, sheet exports and background workers:
//! - Multi-storey extraction (walls, openings, slabs, roofs, surveyed terrain)
//! - Volume culling (`far_clip_m`, horizontal span and vertical crop box)
//! - 8×8 px tile-based occlusion culling (`TileOccluder`) masking hidden lines
//!   behind nearer walls and floor slabs
//! - In-place `Retint` for hover/selection without rebuilding geometry
//! - Basic in-section editing (adjusting openings, adding vertical dimensions
//!   and detail lines directly in section space)

use std::fmt::Write as _;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::{
    element::Element,
    geometry::{Point, line_intersection},
    model::{Opening, OpeningKind, Project, Wall},
    notes::format_elevation,
    roof::Roof,
    views::{ElevationSide, ElevationView, SectionLine},
};

/// Tile size in pixels for the 2D depth occlusion culler (8×8 px per T-32).
pub const OCCLUSION_TILE_PX: usize = 8;

/// Optional crop rectangle in section coordinates `(u_m, z_m)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectionCrop {
    pub u_min_m: f64,
    pub u_max_m: f64,
    pub z_min_m: f64,
    pub z_max_m: f64,
}

impl SectionCrop {
    pub fn contains_span(&self, u0: f64, u1: f64, z0: f64, z1: f64) -> bool {
        let u_lo = u0.min(u1);
        let u_hi = u0.max(u1);
        let z_lo = z0.min(z1);
        let z_hi = z0.max(z1);
        u_hi >= self.u_min_m && u_lo <= self.u_max_m && z_hi >= self.z_min_m && z_lo <= self.z_max_m
    }
}

/// 2D annotation authored directly inside a section or elevation view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SectionAnnotation {
    DetailLine {
        id: u64,
        u1: f64,
        z1: f64,
        u2: f64,
        z2: f64,
        #[serde(default = "default_detail_color")]
        color: [u8; 3],
    },
    LevelDimension {
        id: u64,
        u: f64,
        z_start: f64,
        z_end: f64,
        #[serde(default)]
        label: String,
    },
}

fn default_detail_color() -> [u8; 3] {
    [33, 107, 214]
}

/// Visual role of a projected primitive inside [`SectionWork`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionPrimKind {
    CutFill,
    CutHatch,
    BackgroundFill,
    ElevationShadow,
    HiddenEdge,
    OpeningFrame,
    SlabFill,
    RoofFill,
    TerrainCut,
    LevelGuide,
    Annotation,
}

/// One projected vector primitive in section coordinates `(u_m, z_m)`.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionPrimitive {
    pub element: Option<Element>,
    pub kind: SectionPrimKind,
    /// Perpendicular distance behind the cut/elevation plane (`0.0` = on cut plane).
    pub depth_m: f64,
    /// Polyline or closed polygon vertices `[u_m, z_m]`.
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
    pub fill_rgba: Option<[u8; 4]>,
    pub stroke_rgba: Option<[u8; 4]>,
    /// Optional in-place hover/selection tint applied by [`SectionWork::retint`].
    pub tint_rgba: Option<[u8; 4]>,
    pub stroke_px: f32,
    pub dashed: bool,
    pub label: Option<String>,
}

impl SectionPrimitive {
    pub fn effective_stroke(&self) -> Option<[u8; 4]> {
        self.tint_rgba.or(self.stroke_rgba)
    }

    pub fn effective_fill(&self) -> Option<[u8; 4]> {
        match (self.fill_rgba, self.tint_rgba) {
            (Some([r, g, b, a]), Some([tr, tg, tb, _])) => Some([
                ((u16::from(r) * 45 + u16::from(tr) * 55) / 100) as u8,
                ((u16::from(g) * 45 + u16::from(tg) * 55) / 100) as u8,
                ((u16::from(b) * 45 + u16::from(tb) * 55) / 100) as u8,
                a,
            ]),
            (fill, _) => fill,
        }
    }

    fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        let first = *self.points.first()?;
        let (mut u0, mut u1, mut z0, mut z1) = (first[0], first[0], first[1], first[1]);
        for p in &self.points[1..] {
            u0 = u0.min(p[0]);
            u1 = u1.max(p[0]);
            z0 = z0.min(p[1]);
            z1 = z1.max(p[1]);
        }
        Some((u0, u1, z0, z1))
    }
}

/// Level line marker for each storey in the section/elevation.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionLevelMark {
    pub floor_name: String,
    pub elevation_m: f64,
    pub top_m: f64,
}

/// Target view identity for [`SectionWork`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionTarget {
    Section(u64),
    Elevation(u64),
}

/// Telemetry collected during section generation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SectionStats {
    pub storeys_processed: usize,
    pub culled_by_volume: usize,
    pub culled_by_occlusion: usize,
    pub hidden_edges: usize,
    pub primitives_total: usize,
    pub build_ms: f64,
}

/// Shareable, occlusion-culled section/elevation drawing work (`Arc<SectionWork>`).
#[derive(Clone, Debug)]
pub struct SectionWork {
    pub title: String,
    pub target_sheet: Option<String>,
    pub u_dir: Point,
    pub u_min_m: f64,
    pub u_max_m: f64,
    pub z_min_m: f64,
    pub z_max_m: f64,
    pub far_clip_m: Option<f64>,
    pub show_hidden_lines: bool,
    pub levels: Vec<SectionLevelMark>,
    pub primitives: Vec<SectionPrimitive>,
    pub stats: SectionStats,
}

/// Column-based tile occlusion buffer storing exact vertical opaque spans
/// `(z0, z1, depth_m)` for each horizontal tile column.
///
/// Conservative horizontally (`stamp_solid` only stamps fully-covered columns;
/// `is_occluded` checks every overlapped column and returns `false` if any part
/// falls outside the grid) and exact vertically (handles equal-height walls on
/// the same storey without tile-quantization misses or false occlusions).
pub struct TileOccluder {
    tiles_x: usize,
    u_min: f64,
    tile_u_m: f64,
    /// Per-column list of `(z0, z1, depth_m)` spans completely covering the column in `u`.
    columns: Vec<Vec<(f64, f64, f64)>>,
}

impl TileOccluder {
    pub fn new(u_min: f64, u_max: f64, _z_min: f64, _z_max: f64, px_per_m: f64) -> Self {
        let px_per_m = px_per_m.clamp(8.0, 200.0);
        let u_span = (u_max - u_min).max(0.5);
        let w_px = (u_span * px_per_m).ceil() as usize;
        let tiles_x = w_px.div_ceil(OCCLUSION_TILE_PX).clamp(1, 512);
        // Scale tile width to cover the entire `[u_min, u_max]` domain even when
        // `tiles_x` hits the 512-column cap on large sites (> 68 m wide).
        let tile_u_m = (u_span / tiles_x as f64).max(OCCLUSION_TILE_PX as f64 / px_per_m);
        Self {
            tiles_x,
            u_min,
            tile_u_m,
            columns: vec![Vec::new(); tiles_x],
        }
    }

    /// Inclusive-exclusive column range strictly covered in full by `[u0, u1]`.
    fn inner_columns(&self, u0: f64, u1: f64) -> Option<(usize, usize)> {
        let eps = 1e-6;
        let lo = u0.min(u1);
        let hi = u0.max(u1);
        let tx0 = ((lo - self.u_min) / self.tile_u_m - eps).ceil() as isize;
        let tx1 = ((hi - self.u_min) / self.tile_u_m + eps).floor() as isize;
        if tx1 <= tx0 || tx1 <= 0 || tx0 >= self.tiles_x as isize {
            return None;
        }
        let x0 = tx0.clamp(0, self.tiles_x as isize) as usize;
        let x1 = tx1.clamp(0, self.tiles_x as isize) as usize;
        (x1 > x0).then_some((x0, x1))
    }

    /// Inclusive-exclusive column range overlapped by `[u0, u1]`.
    /// Returns `None` if empty or if any portion extends outside the grid.
    fn outer_columns(&self, u0: f64, u1: f64) -> Option<(usize, usize)> {
        let eps = 1e-6;
        let lo = u0.min(u1);
        let hi = u0.max(u1);
        if hi <= lo + eps {
            return None;
        }
        let tx0 = ((lo - self.u_min) / self.tile_u_m + eps).floor() as isize;
        let tx1 = ((hi - self.u_min) / self.tile_u_m - eps).ceil() as isize;
        if tx0 < 0 || tx1 > self.tiles_x as isize || tx1 <= tx0 {
            return None;
        }
        Some((tx0 as usize, tx1 as usize))
    }

    /// Returns `true` when every overlapped column in `(u0..u1)` is completely
    /// covered across `[z0, z1]` by opaque occluders strictly closer than `depth_m - 0.02`.
    pub fn is_occluded(&self, u0: f64, u1: f64, z0: f64, z1: f64, depth_m: f64) -> bool {
        let zlo = z0.min(z1);
        let zhi = z0.max(z1);
        if zhi <= zlo + 1e-6 {
            return false;
        }
        let Some((x0, x1)) = self.outer_columns(u0, u1) else {
            return false;
        };
        let threshold = depth_m - 0.02;
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for column in &self.columns[x0..x1] {
            spans.clear();
            for &(sz0, sz1, sdepth) in column {
                if sdepth < threshold && sz1 > zlo && sz0 < zhi {
                    spans.push((sz0, sz1));
                }
            }
            if spans.is_empty() {
                return false;
            }
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut covered = zlo;
            for &(a, b) in &spans {
                if a > covered + 1e-4 {
                    return false;
                }
                covered = covered.max(b);
                if covered >= zhi - 1e-4 {
                    break;
                }
            }
            if covered < zhi - 1e-4 {
                return false;
            }
        }
        true
    }

    /// Stamps an opaque solid rectangle `(u0..u1, z0..z1)` at `depth_m` into
    /// every column completely covered by `[u0, u1]`.
    pub fn stamp_solid(&mut self, u0: f64, u1: f64, z0: f64, z1: f64, depth_m: f64) {
        let zlo = z0.min(z1);
        let zhi = z0.max(z1);
        if zhi <= zlo + 1e-6 {
            return;
        }
        let Some((x0, x1)) = self.inner_columns(u0, u1) else {
            return;
        };
        for column in &mut self.columns[x0..x1] {
            column.push((zlo, zhi, depth_m));
        }
    }
}

/// Clips a parametric segment interval `[t0, t1]` so `v0 + (v1 - v0) * t` stays
/// inside `[lo, hi]`. Returns `false` if the clipped interval is empty.
fn clip_param_interval(t0: &mut f64, t1: &mut f64, v0: f64, v1: f64, lo: f64, hi: f64) -> bool {
    let dv = v1 - v0;
    if dv.abs() < 1e-12 {
        return v0 >= lo - 1e-9 && v0 <= hi + 1e-9;
    }
    let mut a = (lo - v0) / dv;
    let mut b = (hi - v0) / dv;
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    *t0 = t0.max(a);
    *t1 = t1.min(b);
    *t0 <= *t1 + 1e-9
}

fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

struct StoreySnapshot<'a> {
    name: String,
    elevation_m: f64,
    ceiling_h: f64,
    slab_h: f64,
    walls: &'a [Wall],
    openings: &'a [Opening],
    roofs: &'a [Roof],
    runs: &'a [super::runs::Run],
}

fn collect_storeys(project: &Project) -> Vec<StoreySnapshot<'_>> {
    if project.floors.levels.is_empty() {
        return vec![StoreySnapshot {
            name: "Térreo".to_owned(),
            elevation_m: 0.0,
            ceiling_h: project.wall_height.max(0.5),
            slab_h: 0.15,
            walls: &project.walls,
            openings: &project.openings,
            roofs: &project.structure.roofs,
            runs: &project.runs,
        }];
    }
    let active_id = project.floors.active_floor_id;
    let mut list: Vec<StoreySnapshot<'_>> = project
        .floors
        .levels
        .iter()
        .map(|lvl| {
            let is_active = Some(lvl.id) == active_id;
            StoreySnapshot {
                name: lvl.name.clone(),
                elevation_m: lvl.elevation_m,
                ceiling_h: if is_active {
                    project.wall_height.max(0.5)
                } else {
                    lvl.ceiling_height_m.max(0.5)
                },
                slab_h: lvl.slab_thickness_m.clamp(0.05, 0.60),
                walls: if is_active {
                    &project.walls
                } else {
                    &lvl.data.walls
                },
                openings: if is_active {
                    &project.openings
                } else {
                    &lvl.data.openings
                },
                roofs: if is_active {
                    &project.structure.roofs
                } else {
                    &lvl.data.roofs
                },
                runs: if is_active {
                    &project.runs
                } else {
                    &lvl.data.runs
                },
            }
        })
        .collect();
    list.sort_by(|a, b| a.elevation_m.total_cmp(&b.elevation_m));
    list
}

/// Builder inputs for a section or elevation plane.
struct PlaneFrame<'a> {
    title: String,
    target_sheet: Option<String>,
    origin: Point,
    end: Point,
    u_dir: Point,
    look_dir: Point,
    span_m: f64,
    is_elevation: bool,
    far_clip_m: Option<f64>,
    crop: Option<SectionCrop>,
    show_hidden_lines: bool,
    annotations: &'a [SectionAnnotation],
}

impl SectionWork {
    /// Builds a complete multi-storey, occlusion-culled [`SectionWork`] for `section`.
    pub fn build_section(
        project: &Project,
        section: &SectionLine,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Option<Self> {
        let dir = section.end.minus(section.start);
        let raw_len = dir.length();
        let span_m = raw_len.max(0.5);
        let u_dir = if raw_len > 1e-6 {
            Point::new(dir.x / raw_len, dir.y / raw_len)
        } else {
            Point::new(1.0, 0.0)
        };
        let look_dir = if section.look_left {
            Point::new(-u_dir.y, u_dir.x)
        } else {
            Point::new(u_dir.y, -u_dir.x)
        };
        Self::build_frame(
            project,
            PlaneFrame {
                title: format!("Corte {}", section.label),
                target_sheet: section.target_sheet.clone(),
                origin: section.start,
                end: section.end,
                u_dir,
                look_dir,
                span_m,
                is_elevation: false,
                far_clip_m: section.far_clip_m,
                crop: section.crop,
                show_hidden_lines: section.show_hidden_lines,
                annotations: &section.annotations,
            },
            cancel,
        )
    }

    /// Builds a complete multi-storey, occlusion-culled [`SectionWork`] for `elevation`.
    pub fn build_elevation(
        project: &Project,
        elevation: &ElevationView,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Option<Self> {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        if let Some((bmin, bmax)) = project.content_bounds().or_else(|| project.bounds()) {
            min_x = min_x.min(bmin.x);
            min_y = min_y.min(bmin.y);
            max_x = max_x.max(bmax.x);
            max_y = max_y.max(bmax.y);
        }
        for st in collect_storeys(project) {
            for w in st.walls {
                for p in [w.start, w.end] {
                    min_x = min_x.min(p.x);
                    min_y = min_y.min(p.y);
                    max_x = max_x.max(p.x);
                    max_y = max_y.max(p.y);
                }
            }
            for r in st.roofs {
                min_x = min_x.min(r.min.x);
                min_y = min_y.min(r.min.y);
                max_x = max_x.max(r.max.x);
                max_y = max_y.max(r.max.y);
            }
        }
        let (min, max) = if min_x.is_finite() && max_x.is_finite() {
            (Point::new(min_x, min_y), Point::new(max_x, max_y))
        } else {
            (Point::new(0.0, 0.0), Point::new(8.0, 6.0))
        };
        let pad = 1.0;
        let (origin, end, u_dir, look_dir) = match elevation.side {
            ElevationSide::South => (
                Point::new(min.x - pad, max.y + pad),
                Point::new(max.x + pad, max.y + pad),
                Point::new(1.0, 0.0),
                Point::new(0.0, -1.0),
            ),
            ElevationSide::North => (
                Point::new(max.x + pad, min.y - pad),
                Point::new(min.x - pad, min.y - pad),
                Point::new(-1.0, 0.0),
                Point::new(0.0, 1.0),
            ),
            ElevationSide::East => (
                Point::new(max.x + pad, max.y + pad),
                Point::new(max.x + pad, min.y - pad),
                Point::new(0.0, -1.0),
                Point::new(-1.0, 0.0),
            ),
            ElevationSide::West => (
                Point::new(min.x - pad, min.y - pad),
                Point::new(min.x - pad, max.y + pad),
                Point::new(0.0, 1.0),
                Point::new(1.0, 0.0),
            ),
        };
        let span_m = origin.distance(end).max(1.0);
        Self::build_frame(
            project,
            PlaneFrame {
                title: elevation.label.clone(),
                target_sheet: elevation.target_sheet.clone(),
                origin,
                end,
                u_dir,
                look_dir,
                span_m,
                is_elevation: true,
                far_clip_m: elevation.far_clip_m,
                crop: elevation.crop,
                show_hidden_lines: elevation.show_hidden_lines,
                annotations: &elevation.annotations,
            },
            cancel,
        )
    }

    fn build_frame(
        project: &Project,
        frame: PlaneFrame<'_>,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Option<Self> {
        let t0 = Instant::now();
        let cancelled = || cancel.is_some_and(|f| f());
        if cancelled() {
            return None;
        }

        let storeys = collect_storeys(project);
        let mut levels = Vec::with_capacity(storeys.len());
        let mut z_min = -0.35_f64;
        let mut z_max = 3.2_f64;

        for st in &storeys {
            let max_wall_h = st
                .walls
                .iter()
                .flat_map(|w| {
                    let (a, b) = w.heights(st.ceiling_h);
                    [a, b]
                })
                .fold(st.ceiling_h, f64::max);
            let top = st.elevation_m + max_wall_h;
            z_min = z_min.min(st.elevation_m - st.slab_h - 0.15);
            z_max = z_max.max(top + 1.2);
            levels.push(SectionLevelMark {
                floor_name: st.name.clone(),
                elevation_m: st.elevation_m,
                top_m: top,
            });
        }

        let (u_min, u_max, z_min, mut z_max) = match frame.crop {
            Some(c) => (
                c.u_min_m.min(c.u_max_m),
                c.u_min_m.max(c.u_max_m),
                c.z_min_m.min(c.z_max_m),
                c.z_min_m.max(c.z_max_m),
            ),
            None => (0.0, frame.span_m, z_min, z_max),
        };

        let mut stats = SectionStats {
            storeys_processed: storeys.len(),
            ..Default::default()
        };

        // Raw candidates sorted front-to-back before tile occlusion culling.
        struct SolidCandidate {
            depth_m: f64,
            u0: f64,
            u1: f64,
            z0: f64,
            z1: f64,
            /// Conservative rectangular top elevation stamped into the occluder
            /// (`min(h0, h1)` for sloped walls so geometry above the lower end is never culled).
            stamp_z1: f64,
            has_openings: bool,
            is_cut: bool,
            prim: SectionPrimitive,
            openings: Vec<SectionPrimitive>,
        }

        let mut candidates: Vec<SolidCandidate> = Vec::new();
        let mut cut_extents: Vec<(f64, f64, f64, f64)> = Vec::new(); // (u0, u1, elev, slab_h)
        let mut roof_prims: Vec<SectionPrimitive> = Vec::new();

        for st in &storeys {
            if cancelled() {
                return None;
            }
            let base_z = st.elevation_m;
            let mut floor_min_u = f64::INFINITY;
            let mut floor_max_u = f64::NEG_INFINITY;

            for wall in st.walls {
                let a_rel = wall.start.minus(frame.origin);
                let b_rel = wall.end.minus(frame.origin);
                let a_u = a_rel.dot(frame.u_dir);
                let b_u = b_rel.dot(frame.u_dir);
                let a_n = a_rel.dot(frame.look_dir);
                let b_n = b_rel.dot(frame.look_dir);

                let (h_start, h_end) = wall.heights(st.ceiling_h);
                let w_z0 = base_z;
                let w_z1 = base_z + h_start.max(h_end);

                // Volume culling: completely outside horizontal span or vertical crop.
                let w_u0 = a_u.min(b_u);
                let w_u1 = a_u.max(b_u);
                if w_u1 < u_min - 0.1 || w_u0 > u_max + 0.1 || w_z1 < z_min || w_z0 > z_max {
                    stats.culled_by_volume += 1;
                    continue;
                }
                if let Some(crop) = frame.crop
                    && !crop.contains_span(w_u0, w_u1, w_z0, w_z1)
                {
                    stats.culled_by_volume += 1;
                    continue;
                }

                // Check direct intersection with the section cut plane (not in elevation mode).
                let mut was_cut = false;
                if !frame.is_elevation
                    && let Some((_, t_sec, t_wall)) =
                        line_intersection(frame.origin, frame.end, wall.start, wall.end)
                    && (0.0..=1.0).contains(&t_sec)
                    && (-0.01..=1.01).contains(&t_wall)
                {
                    was_cut = true;
                    let pos = t_sec * frame.span_m;
                    let half = wall.thickness() * 0.5;
                    let h = wall
                        .profile_top_at(t_wall * wall.true_length())
                        .unwrap_or_else(|| {
                            wall.height_at(st.ceiling_h, wall.start.lerp(wall.end, t_wall))
                        });
                    let cu0 = (pos - half).clamp(u_min, u_max);
                    let cu1 = (pos + half).clamp(u_min, u_max);
                    floor_min_u = floor_min_u.min(cu0);
                    floor_max_u = floor_max_u.max(cu1);
                    candidates.push(SolidCandidate {
                        depth_m: 0.0,
                        u0: cu0,
                        u1: cu1,
                        z0: base_z,
                        z1: base_z + h,
                        stamp_z1: base_z + h,
                        has_openings: false,
                        is_cut: true,
                        prim: SectionPrimitive {
                            element: Some(Element::Wall(wall.id)),
                            kind: SectionPrimKind::CutFill,
                            depth_m: 0.0,
                            points: vec![
                                [cu0, base_z],
                                [cu1, base_z],
                                [cu1, base_z + h],
                                [cu0, base_z + h],
                            ],
                            closed: true,
                            fill_rgba: Some([29, 40, 54, 255]),
                            stroke_rgba: Some([15, 23, 42, 255]),
                            tint_rgba: None,
                            stroke_px: 1.8,
                            dashed: false,
                            label: None,
                        },
                        openings: Vec::new(),
                    });
                }

                // Volume culling against viewing half-plane and far_clip_m.
                let min_depth = a_n.min(b_n);
                let max_depth = a_n.max(b_n);
                if max_depth < -0.05 {
                    if !was_cut {
                        stats.culled_by_volume += 1;
                    }
                    continue;
                }
                if let Some(far) = frame.far_clip_m
                    && min_depth > far
                {
                    if !was_cut {
                        stats.culled_by_volume += 1;
                    }
                    continue;
                }

                // Parametric clipping of the wall segment against n ∈ [n_lo, far]
                // and u ∈ [u_min, u_max] so endpoints and sloped heights stay exact.
                let mut t0 = 0.0_f64;
                let mut t1 = 1.0_f64;
                let n_lo = if was_cut || min_depth < -0.05 {
                    0.0
                } else {
                    -0.05
                };
                let n_hi = frame.far_clip_m.unwrap_or(f64::INFINITY);
                if !clip_param_interval(&mut t0, &mut t1, a_n, b_n, n_lo, n_hi)
                    || !clip_param_interval(&mut t0, &mut t1, a_u, b_u, u_min, u_max)
                {
                    if !was_cut {
                        stats.culled_by_volume += 1;
                    }
                    continue;
                }

                let pu0 = a_u + (b_u - a_u) * t0;
                let pu1 = a_u + (b_u - a_u) * t1;
                if (pu1 - pu0).abs() < 0.03 {
                    continue;
                }
                let n0 = a_n + (b_n - a_n) * t0;
                let n1 = a_n + (b_n - a_n) * t1;
                let h0 = h_start + (h_end - h_start) * t0;
                let h1 = h_start + (h_end - h_start) * t1;

                floor_min_u = floor_min_u.min(pu0.min(pu1));
                floor_max_u = floor_max_u.max(pu0.max(pu1));
                let avg_depth = ((n0.max(0.0) + n1.max(0.0)) * 0.5).max(0.02);

                let mut op_prims = Vec::new();
                let wall_dir = wall.end.minus(wall.start).normalized();
                let cos_proj = wall_dir.map(|d| d.dot(frame.u_dir).abs()).unwrap_or(1.0);
                for op in st.openings.iter().filter(|o| o.wall_id == wall.id) {
                    if op.t < t0 - 1e-3 || op.t > t1 + 1e-3 {
                        continue;
                    }
                    let op_pt = wall.start.lerp(wall.end, op.t);
                    let op_n = op_pt.minus(frame.origin).dot(frame.look_dir);
                    if op_n < -0.05 || frame.far_clip_m.is_some_and(|f| op_n > f) {
                        continue;
                    }
                    let op_u = op_pt.minus(frame.origin).dot(frame.u_dir);
                    let half_w = op.width() * cos_proj * 0.5;
                    let ou0 = (op_u - half_w).clamp(u_min, u_max);
                    let ou1 = (op_u + half_w).clamp(u_min, u_max);
                    if ou1 - ou0 < 0.04 {
                        continue;
                    }
                    let sill = base_z + op.sill();
                    let top_wall = wall.height_over(st.ceiling_h, op);
                    let op_h = op.height().unwrap_or(top_wall);
                    let top_z = base_z + (op.sill() + op_h).min(top_wall);
                    let stroke = match op.kind {
                        OpeningKind::Window => [40, 120, 210, 255],
                        _ => [29, 40, 54, 255],
                    };
                    op_prims.push(SectionPrimitive {
                        element: Some(Element::Opening(op.id)),
                        kind: SectionPrimKind::OpeningFrame,
                        depth_m: op_n.max(0.01),
                        points: vec![[ou0, sill], [ou1, sill], [ou1, top_z], [ou0, top_z]],
                        closed: true,
                        fill_rgba: Some([255, 255, 255, 235]),
                        stroke_rgba: Some(stroke),
                        tint_rgba: None,
                        stroke_px: 1.4,
                        dashed: false,
                        label: Some(format!("{} {:.2}m", op.kind.label(), op.width())),
                    });
                }

                let has_openings = !op_prims.is_empty();
                candidates.push(SolidCandidate {
                    depth_m: avg_depth,
                    u0: pu0.min(pu1),
                    u1: pu0.max(pu1),
                    z0: base_z,
                    z1: base_z + h0.max(h1),
                    stamp_z1: base_z + h0.min(h1),
                    has_openings,
                    is_cut: false,
                    prim: SectionPrimitive {
                        element: Some(Element::Wall(wall.id)),
                        kind: SectionPrimKind::BackgroundFill,
                        depth_m: avg_depth,
                        points: vec![
                            [pu0, base_z],
                            [pu1, base_z],
                            [pu1, base_z + h1],
                            [pu0, base_z + h0],
                        ],
                        closed: true,
                        fill_rgba: Some([246, 250, 254, 255]),
                        stroke_rgba: Some([120, 140, 165, 255]),
                        tint_rgba: None,
                        stroke_px: 1.0,
                        dashed: false,
                        label: None,
                    },
                    openings: op_prims,
                });
            }

            if floor_min_u.is_finite() && floor_max_u > floor_min_u {
                cut_extents.push((
                    (floor_min_u - 0.15).clamp(u_min, u_max),
                    (floor_max_u + 0.15).clamp(u_min, u_max),
                    base_z,
                    st.slab_h,
                ));
                // Top ceiling slab for the top storey as well.
                cut_extents.push((
                    (floor_min_u - 0.15).clamp(u_min, u_max),
                    (floor_max_u + 0.15).clamp(u_min, u_max),
                    base_z + st.ceiling_h + st.slab_h,
                    st.slab_h,
                ));
            }

            // Project modelled roofs on this storey.
            for roof in st.roofs {
                let corners = [
                    roof.min,
                    Point::new(roof.max.x, roof.min.y),
                    roof.max,
                    Point::new(roof.min.x, roof.max.y),
                ];
                let mut r_u0 = f64::INFINITY;
                let mut r_u1 = f64::NEG_INFINITY;
                let mut r_min_depth = f64::INFINITY;
                let mut r_max_depth = f64::NEG_INFINITY;
                for c in corners {
                    let rel = c.minus(frame.origin);
                    r_u0 = r_u0.min(rel.dot(frame.u_dir));
                    r_u1 = r_u1.max(rel.dot(frame.u_dir));
                    let d = rel.dot(frame.look_dir);
                    r_min_depth = r_min_depth.min(d);
                    r_max_depth = r_max_depth.max(d);
                }
                if r_u1 < u_min
                    || r_u0 > u_max
                    || r_max_depth < -0.05
                    || frame.far_clip_m.is_some_and(|f| r_min_depth > f)
                {
                    stats.culled_by_volume += 1;
                    continue;
                }
                let eave_z = base_z + st.ceiling_h + st.slab_h;
                let ridge_z = eave_z + (roof.high_m - roof.low_m).abs().max(0.25);
                z_max = z_max.max(ridge_z + 0.6);
                let ru0 = r_u0.clamp(u_min, u_max);
                let ru1 = r_u1.clamp(u_min, u_max);
                let mid_u = (ru0 + ru1) * 0.5;
                roof_prims.push(SectionPrimitive {
                    element: None,
                    kind: SectionPrimKind::RoofFill,
                    depth_m: r_min_depth.max(0.0),
                    points: vec![[ru0, eave_z], [mid_u, ridge_z], [ru1, eave_z]],
                    closed: true,
                    fill_rgba: Some([222, 168, 128, 180]),
                    stroke_rgba: Some([120, 68, 38, 255]),
                    tint_rgba: None,
                    stroke_px: 1.5,
                    dashed: false,
                    label: Some(roof.style.label().to_owned()),
                });
            }

            // Slice & project linear 3D runs (`st.runs`): round runs intersected by cut plane render as rings.
            for run in st.runs {
                let ty = project.resolve_run_type(run);
                let geom = super::runs::RunGeom::of(base_z, run, &ty);
                let pa = geom.start_plan().minus(frame.origin);
                let pb = geom.end_plan().minus(frame.origin);
                let (au, an, az) = (pa.dot(frame.u_dir), pa.dot(frame.look_dir), geom.a[2]);
                let (bu, bn, bz) = (pb.dot(frame.u_dir), pb.dot(frame.look_dir), geom.b[2]);
                let min_n = an.min(bn);
                let max_n = an.max(bn);
                let (z_lo, z_hi) = geom.z_span();
                let ru0 = au.min(bu) - geom.width_m * 0.5;
                let ru1 = au.max(bu) + geom.width_m * 0.5;
                if ru1 < u_min - 0.1 || ru0 > u_max + 0.1 || z_hi < z_min || z_lo > z_max {
                    continue;
                }
                if max_n < -geom.width_m * 0.5 || frame.far_clip_m.is_some_and(|f| min_n > f) {
                    continue;
                }
                let [r, g, b] = run.kind.default_color_rgb();
                let cuts_plane = min_n <= geom.width_m * 0.5 && max_n >= -geom.width_m * 0.5;
                if cuts_plane && !frame.is_elevation {
                    let parallel_on_cut =
                        (bn - an).abs() <= super::runs::TOL_M && an.abs() <= geom.width_m * 0.5;
                    if parallel_on_cut {
                        let hh = geom.half().max(ty.depth_m * 0.5);
                        candidates.push(SolidCandidate {
                            depth_m: 0.0,
                            u0: au.min(bu),
                            u1: au.max(bu),
                            z0: z_lo,
                            z1: z_hi,
                            stamp_z1: z_hi,
                            has_openings: false,
                            is_cut: true,
                            prim: SectionPrimitive {
                                element: Some(Element::Run(run.id)),
                                kind: SectionPrimKind::CutFill,
                                depth_m: 0.0,
                                points: vec![
                                    [au, az - hh],
                                    [bu, bz - hh],
                                    [bu, bz + hh],
                                    [au, az + hh],
                                ],
                                closed: true,
                                fill_rgba: Some([r, g, b, 190]),
                                stroke_rgba: Some([r, g, b, 255]),
                                tint_rgba: None,
                                stroke_px: 1.8,
                                dashed: false,
                                label: (!run.system.is_empty()).then(|| run.system.clone()),
                            },
                            openings: Vec::new(),
                        });
                    } else {
                        let t = if (bn - an).abs() <= 1e-9 {
                            0.5
                        } else {
                            (-an / (bn - an)).clamp(0.0, 1.0)
                        };
                        let uc = au + (bu - au) * t;
                        let zc = az + (bz - az) * t;
                        let hw = (ty.width_m * 0.5).max(0.015);
                        let hh = (ty.depth_m * 0.5).max(0.015);
                        let pts: Vec<[f64; 2]> = if ty.round {
                            (0..super::runs::CIRCLE_SIDES)
                                .map(|i| {
                                    let ang = std::f64::consts::TAU * i as f64
                                        / super::runs::CIRCLE_SIDES as f64;
                                    [uc + hw * ang.cos(), zc + hw * ang.sin()]
                                })
                                .collect()
                        } else {
                            vec![
                                [uc - hw, zc - hh],
                                [uc + hw, zc - hh],
                                [uc + hw, zc + hh],
                                [uc - hw, zc + hh],
                            ]
                        };
                        candidates.push(SolidCandidate {
                            depth_m: 0.0,
                            u0: uc - hw,
                            u1: uc + hw,
                            z0: zc - hh,
                            z1: zc + hh,
                            stamp_z1: zc + hh,
                            has_openings: false,
                            is_cut: true,
                            prim: SectionPrimitive {
                                element: Some(Element::Run(run.id)),
                                kind: SectionPrimKind::CutFill,
                                depth_m: 0.0,
                                points: pts,
                                closed: true,
                                fill_rgba: Some(if ty.round {
                                    [255, 255, 255, 235]
                                } else {
                                    [r, g, b, 210]
                                }),
                                stroke_rgba: Some([r, g, b, 255]),
                                tint_rgba: None,
                                stroke_px: 1.9,
                                dashed: false,
                                label: Some(run.kind.label().to_owned()),
                            },
                            openings: Vec::new(),
                        });
                    }
                } else {
                    let avg_n = ((an.max(0.0) + bn.max(0.0)) * 0.5).max(0.02);
                    let hh = if geom.vertical() {
                        0.0
                    } else {
                        geom.half().max(ty.depth_m * 0.5)
                    };
                    let hw = if geom.vertical() {
                        ty.width_m * 0.5
                    } else {
                        0.0
                    };
                    let pts = if geom.vertical() {
                        vec![
                            [au - hw, az.min(bz)],
                            [au + hw, az.min(bz)],
                            [au + hw, az.max(bz)],
                            [au - hw, az.max(bz)],
                        ]
                    } else {
                        vec![[au, az - hh], [bu, bz - hh], [bu, bz + hh], [au, az + hh]]
                    };
                    candidates.push(SolidCandidate {
                        depth_m: avg_n,
                        u0: ru0.clamp(u_min, u_max),
                        u1: ru1.clamp(u_min, u_max),
                        z0: z_lo,
                        z1: z_hi,
                        stamp_z1: z_hi,
                        has_openings: false,
                        is_cut: false,
                        prim: SectionPrimitive {
                            element: Some(Element::Run(run.id)),
                            kind: SectionPrimKind::BackgroundFill,
                            depth_m: avg_n,
                            points: pts,
                            closed: true,
                            fill_rgba: Some([r, g, b, 110]),
                            stroke_rgba: Some([r, g, b, 220]),
                            tint_rgba: None,
                            stroke_px: 1.2,
                            dashed: false,
                            label: None,
                        },
                        openings: Vec::new(),
                    });
                }
            }
        }

        if cancelled() {
            return None;
        }

        // Front-to-back sort for tile occlusion culling.
        candidates.sort_by(|a, b| {
            a.depth_m
                .total_cmp(&b.depth_m)
                .then_with(|| b.is_cut.cmp(&a.is_cut))
        });

        let mut occluder = TileOccluder::new(u_min, u_max, z_min, z_max, 60.0);
        // Keep each wall paired with its own openings so back-to-front depth sorting
        // never paints an oblique host wall on top of its own doors/windows.
        let mut visible_groups: Vec<(f64, SectionPrimitive, Vec<SectionPrimitive>)> = Vec::new();
        let mut hidden_edges: Vec<SectionPrimitive> = Vec::new();
        let mut cut_prims: Vec<SectionPrimitive> = Vec::new();

        for cand in candidates {
            if cancelled() {
                return None;
            }
            if cand.is_cut {
                occluder.stamp_solid(cand.u0, cand.u1, cand.z0, cand.stamp_z1, cand.depth_m);
                cut_prims.push(cand.prim);
                continue;
            }
            if occluder.is_occluded(cand.u0, cand.u1, cand.z0, cand.z1, cand.depth_m) {
                stats.culled_by_occlusion += 1;
                if frame.show_hidden_lines {
                    let mut hidden = cand.prim;
                    hidden.kind = SectionPrimKind::HiddenEdge;
                    hidden.fill_rgba = None;
                    hidden.stroke_rgba = Some([148, 163, 184, 170]);
                    hidden.stroke_px = 0.85;
                    hidden.dashed = true;
                    hidden_edges.push(hidden);
                    stats.hidden_edges += 1;
                }
                continue;
            }
            // Walls containing doors/windows are perforated and must not occlude
            // geometry visible behind their openings.
            if !cand.has_openings {
                occluder.stamp_solid(cand.u0, cand.u1, cand.z0, cand.stamp_z1, cand.depth_m);
            }
            visible_groups.push((cand.depth_m, cand.prim, cand.openings));
        }

        // Paint order: back-to-front (hidden edges -> far background -> near background -> roofs -> slabs -> cut poché -> terrain -> levels -> annotations).
        visible_groups.sort_by(|a, b| b.0.total_cmp(&a.0));

        let mut primitives: Vec<SectionPrimitive> = Vec::new();
        primitives.extend(hidden_edges);
        for (_, wall_prim, openings) in visible_groups {
            primitives.push(wall_prim);
            primitives.extend(openings);
        }
        primitives.extend(roof_prims);

        // Floor & ceiling slabs + ABNT concrete cross-hatch (4.6).
        for (su0, su1, top_z, slab_h) in cut_extents {
            let z_bot = top_z - slab_h;
            primitives.push(SectionPrimitive {
                element: None,
                kind: SectionPrimKind::SlabFill,
                depth_m: 0.0,
                points: vec![[su0, z_bot], [su1, z_bot], [su1, top_z], [su0, top_z]],
                closed: true,
                fill_rgba: Some([203, 213, 225, 255]),
                stroke_rgba: Some([29, 40, 54, 255]),
                tint_rgba: None,
                stroke_px: 1.5,
                dashed: false,
                label: None,
            });
            emit_rect_hatch(
                &mut primitives,
                su0,
                su1,
                z_bot,
                top_z,
                0.22,
                true,
                [100, 116, 139, 155],
            );
        }

        // Cast shadows on elevations from `comfort/solar.rs` (4.6).
        if frame.is_elevation {
            let solar = crate::domain::comfort::solar::solar_study_report(project);
            let alt_deg = solar.position.altitude_deg;
            if alt_deg > 3.0 {
                let shadow_drop_factor = alt_deg.to_radians().tan().clamp(0.18, 2.2);
                // Horizontal shift of shadow along elevation `u_dir` (opposite sun_dir_plan).
                let sun_u =
                    solar.sun_dir_plan.x * frame.u_dir.x + solar.sun_dir_plan.y * frame.u_dir.y;
                let shift_sign = if sun_u >= 0.0 { -1.0 } else { 1.0 };
                let shadow_rgba = [30, 41, 59, 58];
                let mut shadow_prims: Vec<SectionPrimitive> = Vec::new();
                // Eave overhang cast shadow beneath each roof primitive.
                for p in &primitives {
                    if p.kind == SectionPrimKind::RoofFill
                        && let Some((ru0, ru1, rz0, _)) = p.bounds()
                    {
                        let drop = (0.55 * shadow_drop_factor).clamp(0.18, 0.95);
                        let su_shift = shift_sign * drop * 0.28;
                        shadow_prims.push(SectionPrimitive {
                            element: None,
                            kind: SectionPrimKind::ElevationShadow,
                            depth_m: (p.depth_m - 0.005).max(0.0),
                            points: vec![
                                [ru0, rz0],
                                [ru1, rz0],
                                [ru1 + su_shift, (rz0 - drop).max(z_min)],
                                [ru0 + su_shift, (rz0 - drop).max(z_min)],
                            ],
                            closed: true,
                            fill_rgba: Some(shadow_rgba),
                            stroke_rgba: None,
                            tint_rgba: None,
                            stroke_px: 0.0,
                            dashed: false,
                            label: None,
                        });
                    } else if p.kind == SectionPrimKind::OpeningFrame
                        && let Some((ou0, ou1, oz0, oz1)) = p.bounds()
                    {
                        // Recessed reveal shadow along lintel + sun-facing jamb.
                        let recess = (0.14 * shadow_drop_factor).clamp(0.06, 0.24);
                        let jamb_w = (recess * 0.65).min((ou1 - ou0) * 0.35);
                        let top_h = recess.min((oz1 - oz0) * 0.35);
                        shadow_prims.push(SectionPrimitive {
                            element: None,
                            kind: SectionPrimKind::ElevationShadow,
                            depth_m: (p.depth_m - 0.004).max(0.0),
                            points: vec![
                                [ou0, oz1],
                                [ou1, oz1],
                                [ou1, oz1 - top_h],
                                [ou0, oz1 - top_h],
                            ],
                            closed: true,
                            fill_rgba: Some([30, 41, 59, 72]),
                            stroke_rgba: None,
                            tint_rgba: None,
                            stroke_px: 0.0,
                            dashed: false,
                            label: None,
                        });
                        let (j0, j1) = if shift_sign > 0.0 {
                            (ou0, ou0 + jamb_w)
                        } else {
                            (ou1 - jamb_w, ou1)
                        };
                        shadow_prims.push(SectionPrimitive {
                            element: None,
                            kind: SectionPrimKind::ElevationShadow,
                            depth_m: (p.depth_m - 0.004).max(0.0),
                            points: vec![[j0, oz0], [j1, oz0], [j1, oz1], [j0, oz1]],
                            closed: true,
                            fill_rgba: Some([30, 41, 59, 64]),
                            stroke_rgba: None,
                            tint_rgba: None,
                            stroke_px: 0.0,
                            dashed: false,
                            label: None,
                        });
                    }
                }
                primitives.extend(shadow_prims);
            }
        }

        // Emit ABNT cut-material hatches (masonry 45° / insulation cross-hatch) inside cut walls (4.6).
        let mut wall_hatches: Vec<SectionPrimitive> = Vec::new();
        for cp in &cut_prims {
            if cp.kind == SectionPrimKind::CutFill
                && let Some(Element::Wall(wid)) = cp.element
                && let Some((wu0, wu1, wz0, wz1)) = cp.bounds()
            {
                let has_insulation = project
                    .walls
                    .iter()
                    .find(|w| w.id == wid)
                    .and_then(|w| w.assembly.as_ref())
                    .is_some_and(|a| {
                        a.layers.iter().any(|l| {
                            let n = l.name.to_lowercase();
                            n.contains("isol") || n.contains("lã") || n.contains("eps")
                        })
                    });
                emit_rect_hatch(
                    &mut wall_hatches,
                    wu0,
                    wu1,
                    wz0,
                    wz1,
                    0.18,
                    has_insulation,
                    [71, 85, 105, 165],
                );
            }
        }
        primitives.extend(cut_prims);
        primitives.extend(wall_hatches);

        // Surveyed terrain cut profile (T-29) + ABNT earth cut hatch (4.6).
        let profile = project.terrain_profile(frame.origin, frame.end);
        if profile.len() >= 2 {
            let mut pts: Vec<[f64; 2]> = profile.iter().map(|&(d, z)| [d, z]).collect();
            let last_u = pts.last().map_or(u_max, |p| p[0]);
            let first_u = pts.first().map_or(u_min, |p| p[0]);
            let mut fill_pts = pts.clone();
            fill_pts.push([last_u, z_min]);
            fill_pts.push([first_u, z_min]);
            primitives.push(SectionPrimitive {
                element: None,
                kind: SectionPrimKind::TerrainCut,
                depth_m: 0.0,
                points: fill_pts,
                closed: true,
                fill_rgba: Some([239, 231, 216, 150]),
                stroke_rgba: None,
                tint_rgba: None,
                stroke_px: 0.0,
                dashed: false,
                label: None,
            });
            // Alternating earth-hatch diagonal triplets beneath the terrain cut line.
            let mut u_cursor = first_u + 0.35;
            let mut flip = false;
            while u_cursor + 0.35 < last_u {
                if let Some(gz) = profile.windows(2).find_map(|w| {
                    let (d0, z0) = w[0];
                    let (d1, z1) = w[1];
                    (u_cursor >= d0 && u_cursor <= d1 && (d1 - d0).abs() > 1e-6)
                        .then(|| z0 + (z1 - z0) * ((u_cursor - d0) / (d1 - d0)))
                }) {
                    let dz = (gz - z_min).min(0.45);
                    if dz > 0.08 {
                        for k in 0..3 {
                            let du = k as f64 * 0.08;
                            let (ua, za, ub, zb) = if flip {
                                (u_cursor + du, gz - 0.04, u_cursor + du - dz * 0.65, gz - dz)
                            } else {
                                (u_cursor + du, gz - 0.04, u_cursor + du + dz * 0.65, gz - dz)
                            };
                            primitives.push(SectionPrimitive {
                                element: None,
                                kind: SectionPrimKind::CutHatch,
                                depth_m: 0.0,
                                points: vec![[ua, za], [ub, zb]],
                                closed: false,
                                fill_rgba: None,
                                stroke_rgba: Some([120, 96, 68, 150]),
                                tint_rgba: None,
                                stroke_px: 0.75,
                                dashed: false,
                                label: None,
                            });
                        }
                    }
                }
                u_cursor += 0.70;
                flip = !flip;
            }
            primitives.push(SectionPrimitive {
                element: None,
                kind: SectionPrimKind::TerrainCut,
                depth_m: 0.0,
                points: std::mem::take(&mut pts),
                closed: false,
                fill_rgba: None,
                stroke_rgba: Some([92, 72, 48, 255]),
                tint_rgba: None,
                stroke_px: 1.6,
                dashed: false,
                label: None,
            });
        }

        // Multi-storey level datum lines, ABNT datum triangles & automatic vertical dimension chain (4.6).
        let mut datum_levels: Vec<(String, f64)> = levels
            .iter()
            .map(|l| (l.floor_name.clone(), l.elevation_m))
            .collect();
        if let Some(top_lvl) = levels.last()
            && top_lvl.top_m > top_lvl.elevation_m + 0.2
        {
            datum_levels.push(("Cobertura".to_owned(), top_lvl.top_m));
        }
        for (name, elev) in &datum_levels {
            let right_u = u_max + 0.45;
            primitives.push(SectionPrimitive {
                element: None,
                kind: SectionPrimKind::LevelGuide,
                depth_m: 0.0,
                points: vec![[u_min - 0.45, *elev], [right_u, *elev]],
                closed: false,
                fill_rgba: None,
                stroke_rgba: Some([100, 116, 139, 155]),
                tint_rgba: None,
                stroke_px: 0.9,
                dashed: true,
                label: Some(format!("{name} {}", format_elevation(*elev))),
            });
            // ABNT triangular elevation datum head at right end.
            primitives.push(SectionPrimitive {
                element: None,
                kind: SectionPrimKind::LevelGuide,
                depth_m: 0.0,
                points: vec![
                    [right_u - 0.16, *elev + 0.14],
                    [right_u - 0.02, *elev],
                    [right_u - 0.16, *elev],
                ],
                closed: true,
                fill_rgba: Some([71, 85, 105, 220]),
                stroke_rgba: Some([51, 65, 85, 255]),
                tint_rgba: None,
                stroke_px: 0.8,
                dashed: false,
                label: None,
            });
        }
        // Automatic vertical floor-to-floor dimension chain along the left margin.
        if datum_levels.len() >= 2 {
            let dim_u = u_min - 0.65;
            for pair in datum_levels.windows(2) {
                let z0 = pair[0].1;
                let z1 = pair[1].1;
                let dz = (z1 - z0).abs();
                if dz < 0.05 {
                    continue;
                }
                primitives.push(SectionPrimitive {
                    element: None,
                    kind: SectionPrimKind::Annotation,
                    depth_m: 0.0,
                    points: vec![[dim_u, z0], [dim_u, z1]],
                    closed: false,
                    fill_rgba: None,
                    stroke_rgba: Some([51, 65, 85, 220]),
                    tint_rgba: None,
                    stroke_px: 0.95,
                    dashed: false,
                    label: Some(format!("{dz:.2} m").replace('.', ",")),
                });
                // Architectural 45° tick marks at each datum intersection.
                for zt in [z0, z1] {
                    primitives.push(SectionPrimitive {
                        element: None,
                        kind: SectionPrimKind::Annotation,
                        depth_m: 0.0,
                        points: vec![[dim_u - 0.07, zt - 0.07], [dim_u + 0.07, zt + 0.07]],
                        closed: false,
                        fill_rgba: None,
                        stroke_rgba: Some([51, 65, 85, 235]),
                        tint_rgba: None,
                        stroke_px: 1.1,
                        dashed: false,
                        label: None,
                    });
                }
            }
            if datum_levels.len() >= 3 {
                let z_first = datum_levels[0].1;
                let z_last = datum_levels[datum_levels.len() - 1].1;
                let total_u = u_min - 1.10;
                primitives.push(SectionPrimitive {
                    element: None,
                    kind: SectionPrimKind::Annotation,
                    depth_m: 0.0,
                    points: vec![[total_u, z_first], [total_u, z_last]],
                    closed: false,
                    fill_rgba: None,
                    stroke_rgba: Some([33, 107, 214, 220]),
                    tint_rgba: None,
                    stroke_px: 1.0,
                    dashed: false,
                    label: Some(format!("{:.2} m", (z_last - z_first).abs()).replace('.', ",")),
                });
            }
        }

        // User-authored in-section detail lines and vertical dimensions.
        for ann in frame.annotations {
            match ann {
                SectionAnnotation::DetailLine {
                    u1,
                    z1,
                    u2,
                    z2,
                    color,
                    ..
                } => {
                    primitives.push(SectionPrimitive {
                        element: None,
                        kind: SectionPrimKind::Annotation,
                        depth_m: 0.0,
                        points: vec![[*u1, *z1], [*u2, *z2]],
                        closed: false,
                        fill_rgba: None,
                        stroke_rgba: Some([color[0], color[1], color[2], 255]),
                        tint_rgba: None,
                        stroke_px: 1.6,
                        dashed: false,
                        label: None,
                    });
                }
                SectionAnnotation::LevelDimension {
                    u,
                    z_start,
                    z_end,
                    label,
                    ..
                } => {
                    let dist = (z_end - z_start).abs();
                    let text = if label.is_empty() {
                        format!("{:.2} m", dist).replace('.', ",")
                    } else {
                        label.clone()
                    };
                    primitives.push(SectionPrimitive {
                        element: None,
                        kind: SectionPrimKind::Annotation,
                        depth_m: 0.0,
                        points: vec![[*u, *z_start], [*u, *z_end]],
                        closed: false,
                        fill_rgba: None,
                        stroke_rgba: Some([33, 107, 214, 255]),
                        tint_rgba: None,
                        stroke_px: 1.2,
                        dashed: false,
                        label: Some(text),
                    });
                }
            }
        }

        stats.primitives_total = primitives.len();
        stats.build_ms = t0.elapsed().as_secs_f64() * 1000.0;

        Some(Self {
            title: frame.title,
            target_sheet: frame.target_sheet,
            u_dir: frame.u_dir,
            u_min_m: u_min,
            u_max_m: u_max,
            z_min_m: z_min,
            z_max_m: z_max,
            far_clip_m: frame.far_clip_m,
            show_hidden_lines: frame.show_hidden_lines,
            levels,
            primitives,
            stats,
        })
    }

    /// In-place retint for hover and selection without rebuilding geometry (T-32).
    /// Returns how many primitives changed tint state.
    pub fn retint(&mut self, hovered: Option<Element>, selected: &[Element]) -> usize {
        const HOVER_RGBA: [u8; 4] = [91, 156, 232, 255];
        const SELECT_RGBA: [u8; 4] = [33, 107, 214, 255];

        let mut changed = 0usize;
        for prim in &mut self.primitives {
            let next = match prim.element {
                Some(el) if selected.contains(&el) => Some(SELECT_RGBA),
                Some(el) if hovered == Some(el) => Some(HOVER_RGBA),
                _ => None,
            };
            if prim.tint_rgba != next {
                prim.tint_rgba = next;
                changed += 1;
            }
        }
        changed
    }

    /// Picks the closest interactive element (preferring openings over walls) at `(u_m, z_m)`.
    pub fn pick(&self, u_m: f64, z_m: f64, tol_m: f64) -> Option<Element> {
        // Openings first (highest priority for in-section editing).
        for prim in self.primitives.iter().rev() {
            if let Some(el @ Element::Opening(_)) = prim.element
                && let Some((u0, u1, z0, z1)) = prim.bounds()
                && u_m >= u0 - tol_m
                && u_m <= u1 + tol_m
                && z_m >= z0 - tol_m
                && z_m <= z1 + tol_m
            {
                return Some(el);
            }
        }
        for prim in self.primitives.iter().rev() {
            if let Some(el) = prim.element
                && let Some((u0, u1, z0, z1)) = prim.bounds()
                && u_m >= u0 - tol_m
                && u_m <= u1 + tol_m
                && z_m >= z0 - tol_m
                && z_m <= z1 + tol_m
            {
                return Some(el);
            }
        }
        None
    }

    /// Exports this [`SectionWork`] directly to technical SVG (for sheets & PDF).
    pub fn to_svg(&self, project: &Project) -> String {
        let px_per_m = 90.0;
        let margin = 65.0;
        let u_span = (self.u_max_m - self.u_min_m).max(1.0);
        let z_span = (self.z_max_m - self.z_min_m).max(2.0);
        let svg_w = (u_span * px_per_m + margin * 2.0).max(520.0);
        let svg_h = (z_span * px_per_m + margin * 2.0).max(380.0);
        let sx = |u: f64| margin + (u - self.u_min_m) * px_per_m;
        let sy = |z: f64| svg_h - margin - (z - self.z_min_m) * px_per_m;

        let rgba_hex = |[r, g, b, _]: [u8; 4]| format!("#{r:02x}{g:02x}{b:02x}");
        let mut svg = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{svg_w:.0}\" height=\"{svg_h:.0}\" viewBox=\"0 0 {svg_w:.0} {svg_h:.0}\">\n\
             <rect width=\"{svg_w:.0}\" height=\"{svg_h:.0}\" fill=\"#ffffff\"/>\n"
        );

        for prim in &self.primitives {
            if prim.points.len() < 2 {
                continue;
            }
            let pts: Vec<String> = prim
                .points
                .iter()
                .map(|p| format!("{:.1},{:.1}", sx(p[0]), sy(p[1])))
                .collect();
            // Always export base technical colors (never interactive UI hover/selection tint).
            let (fill, fill_opacity) = match prim.fill_rgba {
                Some(c) if c[3] < 255 => (
                    rgba_hex(c),
                    format!(" fill-opacity=\"{:.2}\"", f64::from(c[3]) / 255.0),
                ),
                Some(c) => (rgba_hex(c), String::new()),
                None => ("none".to_owned(), String::new()),
            };
            let (stroke, stroke_opacity) = match prim.stroke_rgba {
                Some(c) if c[3] < 255 => (
                    rgba_hex(c),
                    format!(" stroke-opacity=\"{:.2}\"", f64::from(c[3]) / 255.0),
                ),
                Some(c) => (rgba_hex(c), String::new()),
                None => ("none".to_owned(), String::new()),
            };
            let dash = if prim.dashed {
                " stroke-dasharray=\"5 3\""
            } else {
                ""
            };
            if prim.closed {
                let _ = writeln!(
                    svg,
                    "<polygon points=\"{}\" fill=\"{fill}\"{fill_opacity} stroke=\"{stroke}\"{stroke_opacity} stroke-width=\"{:.2}\"{dash}/>",
                    pts.join(" "),
                    prim.stroke_px
                );
            } else {
                let _ = writeln!(
                    svg,
                    "<polyline points=\"{}\" fill=\"none\" stroke=\"{stroke}\"{stroke_opacity} stroke-width=\"{:.2}\"{dash}/>",
                    pts.join(" "),
                    prim.stroke_px
                );
            }
            if prim.kind == SectionPrimKind::LevelGuide
                && let Some(lbl) = &prim.label
                && let Some(last) = prim.points.last()
            {
                let _ = writeln!(
                    svg,
                    "<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"10.5\" fill=\"#334155\">{}</text>",
                    sx(last[0]) + 4.0,
                    sy(last[1]) + 3.5,
                    escape_xml(lbl)
                );
            }
        }

        let sheet_ref = self
            .target_sheet
            .as_deref()
            .map(|s| format!(" · Ref. {}", escape_xml(s)))
            .unwrap_or_default();
        let _ = writeln!(
            svg,
            "<text x=\"{margin:.1}\" y=\"32\" font-family=\"sans-serif\" font-size=\"16\" font-weight=\"700\" fill=\"#182230\">{} — {}{sheet_ref}</text>\n</svg>",
            escape_xml(&self.title),
            escape_xml(&project.name)
        );
        svg
    }
}

impl Project {
    /// Edits an opening directly from a section or elevation view (T-32):
    /// shifts its horizontal position along its host wall projected onto `u_dir`,
    /// and/or updates its sill and height across both active and inactive storeys.
    pub fn edit_opening_in_section(
        &mut self,
        opening_id: u64,
        delta_u_m: f64,
        new_sill_m: Option<f64>,
        new_height_m: Option<f64>,
        section_u_dir: Point,
    ) -> Result<(), String> {
        if let Some(sill) = new_sill_m
            && (!sill.is_finite() || !(0.0..=2.5).contains(&sill))
        {
            return Err("Peitoril deve ficar entre 0,00 m e 2,50 m.".to_owned());
        }
        if let Some(h) = new_height_m
            && (!h.is_finite() || !(0.30..=4.0).contains(&h))
        {
            return Err("Altura da abertura deve ficar entre 0,30 m e 4,00 m.".to_owned());
        }

        let apply_edit = |openings: &mut [Opening], walls: &[Wall]| -> Result<bool, String> {
            let Some(op_idx) = openings.iter().position(|o| o.id == opening_id) else {
                return Ok(false);
            };
            let wall_id = openings[op_idx].wall_id;
            let wall = walls
                .iter()
                .find(|w| w.id == wall_id)
                .ok_or("Parede hospedeira da abertura não encontrada.")?;

            if delta_u_m.is_finite() && delta_u_m.abs() > 1e-4 {
                let len = wall.length().max(0.2);
                if let Some(w_dir) = wall.end.minus(wall.start).normalized() {
                    let proj = w_dir.dot(section_u_dir);
                    if proj.abs() > 0.15 {
                        let delta_along = delta_u_m / proj;
                        let half_t = (openings[op_idx].width() * 0.5 / len).clamp(0.02, 0.45);
                        let next_t =
                            (openings[op_idx].t + delta_along / len).clamp(half_t, 1.0 - half_t);
                        openings[op_idx].t = next_t;
                    }
                }
            }
            if let Some(sill) = new_sill_m {
                openings[op_idx].sill = Some(sill);
            }
            if let Some(h) = new_height_m {
                openings[op_idx].height = Some(h);
            }
            Ok(true)
        };

        if apply_edit(&mut self.openings, &self.walls)? {
            return Ok(());
        }
        let active_id = self.floors.active_floor_id;
        for lvl in &mut self.floors.levels {
            if Some(lvl.id) == active_id {
                continue;
            }
            if apply_edit(&mut lvl.data.openings, &lvl.data.walls)? {
                return Ok(());
            }
        }
        Err("Abertura não encontrada no projeto.".to_owned())
    }

    /// Two-way editing of a wall's top height directly inside a section or elevation view (4.6).
    pub fn edit_wall_height_in_section(
        &mut self,
        wall_id: u64,
        new_height_m: f64,
    ) -> Result<(), String> {
        if !new_height_m.is_finite() || !(0.40..=12.0).contains(&new_height_m) {
            return Err("Altura da parede deve ficar entre 0,40 m e 12,00 m.".to_owned());
        }
        if let Some(wall) = self.walls.iter_mut().find(|w| w.id == wall_id) {
            wall.height_m = Some(new_height_m);
            if wall.height_end_m.is_some() {
                wall.height_end_m = Some(new_height_m);
            }
            return Ok(());
        }
        let active_id = self.floors.active_floor_id;
        for lvl in &mut self.floors.levels {
            if Some(lvl.id) == active_id {
                continue;
            }
            if let Some(wall) = lvl.data.walls.iter_mut().find(|w| w.id == wall_id) {
                wall.height_m = Some(new_height_m);
                if wall.height_end_m.is_some() {
                    wall.height_end_m = Some(new_height_m);
                }
                return Ok(());
            }
        }
        Err(format!("Parede #{wall_id} não encontrada no projeto."))
    }

    /// Adds a 2D detail line directly inside a section or elevation view (T-32).
    pub fn add_section_detail_line(
        &mut self,
        target: SectionTarget,
        u1: f64,
        z1: f64,
        u2: f64,
        z2: f64,
    ) -> Result<u64, String> {
        if ![u1, z1, u2, z2].iter().all(|v| v.is_finite()) {
            return Err("Coordenadas inválidas para linha de detalhe.".to_owned());
        }
        let annotations = self.section_annotations_mut(target)?;
        let next_id = annotations
            .iter()
            .map(|a| match a {
                SectionAnnotation::DetailLine { id, .. }
                | SectionAnnotation::LevelDimension { id, .. } => *id,
            })
            .max()
            .unwrap_or(0)
            + 1;
        annotations.push(SectionAnnotation::DetailLine {
            id: next_id,
            u1,
            z1,
            u2,
            z2,
            color: default_detail_color(),
        });
        Ok(next_id)
    }

    /// Adds a vertical elevation dimension inside a section or elevation view (T-32).
    pub fn add_section_level_dim(
        &mut self,
        target: SectionTarget,
        u: f64,
        z_start: f64,
        z_end: f64,
        label: String,
    ) -> Result<u64, String> {
        if ![u, z_start, z_end].iter().all(|v| v.is_finite()) {
            return Err("Coordenadas inválidas para cota de corte.".to_owned());
        }
        let annotations = self.section_annotations_mut(target)?;
        let next_id = annotations
            .iter()
            .map(|a| match a {
                SectionAnnotation::DetailLine { id, .. }
                | SectionAnnotation::LevelDimension { id, .. } => *id,
            })
            .max()
            .unwrap_or(0)
            + 1;
        annotations.push(SectionAnnotation::LevelDimension {
            id: next_id,
            u,
            z_start,
            z_end,
            label,
        });
        Ok(next_id)
    }

    fn section_annotations_mut(
        &mut self,
        target: SectionTarget,
    ) -> Result<&mut Vec<SectionAnnotation>, String> {
        match target {
            SectionTarget::Section(id) => self
                .views
                .sections
                .iter_mut()
                .find(|s| s.id == id)
                .map(|s| &mut s.annotations)
                .ok_or_else(|| format!("Corte {id} não encontrado.")),
            SectionTarget::Elevation(id) => self
                .views
                .elevations
                .iter_mut()
                .find(|e| e.id == id)
                .map(|e| &mut e.annotations)
                .ok_or_else(|| format!("Fachada {id} não encontrada.")),
        }
    }
}

/// Emits clipped 45° diagonal (or cross-hatched) cut-material lines inside a
/// section rectangle `[u0, u1] × [z0, z1]` (4.6).
#[allow(clippy::too_many_arguments)]
fn emit_rect_hatch(
    out: &mut Vec<SectionPrimitive>,
    u0: f64,
    u1: f64,
    z0: f64,
    z1: f64,
    spacing: f64,
    cross: bool,
    stroke: [u8; 4],
) {
    let lo_u = u0.min(u1);
    let hi_u = u0.max(u1);
    let lo_z = z0.min(z1);
    let hi_z = z0.max(z1);
    let w = hi_u - lo_u;
    let h = hi_z - lo_z;
    if w < 0.03 || h < 0.03 {
        return;
    }
    let step = spacing.max(0.06);
    // +45° lines: z - u = c  =>  c in [lo_z - hi_u, hi_z - lo_u]
    let mut emit_dir = |sign: f64| {
        let mut count = 0usize;
        let c_min = if sign > 0.0 { lo_z - hi_u } else { lo_z + lo_u };
        let c_max = if sign > 0.0 { hi_z - lo_u } else { hi_z + hi_u };
        let mut c = (c_min / step).ceil() * step;
        while c < c_max && count < 64 {
            let mut pts: Vec<[f64; 2]> = Vec::with_capacity(2);
            // Intersect with u = lo_u and u = hi_u.
            for &u in &[lo_u, hi_u] {
                let z = if sign > 0.0 { u + c } else { c - u };
                if z >= lo_z - 1e-6 && z <= hi_z + 1e-6 {
                    pts.push([u, z.clamp(lo_z, hi_z)]);
                }
            }
            // Intersect with z = lo_z and z = hi_z.
            for &z in &[lo_z, hi_z] {
                let u = if sign > 0.0 { z - c } else { c - z };
                if u > lo_u + 1e-6 && u < hi_u - 1e-6 {
                    pts.push([u.clamp(lo_u, hi_u), z]);
                }
            }
            if pts.len() >= 2 && (pts[0][0] - pts[1][0]).hypot(pts[0][1] - pts[1][1]) > 0.02 {
                out.push(SectionPrimitive {
                    element: None,
                    kind: SectionPrimKind::CutHatch,
                    depth_m: 0.0,
                    points: vec![pts[0], pts[1]],
                    closed: false,
                    fill_rgba: None,
                    stroke_rgba: Some(stroke),
                    tint_rgba: None,
                    stroke_px: 0.65,
                    dashed: false,
                    label: None,
                });
                count += 1;
            }
            c += step;
        }
    };
    emit_dir(1.0);
    if cross {
        emit_dir(-1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_occluder_culls_far_wall_behind_near_wall_and_emits_hidden_line() {
        let mut project = Project::default();
        // Near solid wall at y = 2.0 spanning x = 0..6
        let _near = project.add_wall(Point::new(0.0, 2.0), Point::new(6.0, 2.0));
        // Far wall at y = 5.0 spanning x = 1..5 (completely hidden behind near wall when looking +Y from y=0)
        let _far = project.add_wall(Point::new(1.0, 5.0), Point::new(5.0, 5.0));

        let sec_id = project
            .add_section_line(
                "AA",
                Point::new(0.0, 0.0),
                Point::new(6.0, 0.0),
                false, // look_left=false for +X line looks toward +Y (into y=2 and y=5)
                None,
            )
            .unwrap();
        // Wait: for u=(1,0), look_left=true -> (-u.y, u.x) = (0, 1) (+Y)!
        project.views.sections[0].look_left = true;
        project.views.sections[0].show_hidden_lines = true;

        let sec = project
            .views
            .sections
            .iter()
            .find(|s| s.id == sec_id)
            .unwrap();
        let work = SectionWork::build_section(&project, sec, None).unwrap();
        assert!(work.stats.culled_by_occlusion >= 1);
        assert!(work.stats.hidden_edges >= 1);
        assert!(
            work.primitives
                .iter()
                .any(|p| p.kind == SectionPrimKind::HiddenEdge && p.dashed)
        );
    }

    #[test]
    fn far_clip_and_crop_cull_distant_elements_and_multi_storey_renders_fast() {
        let mut project = crate::bench::build_stress_project();
        let sec_id = project.add_default_section(true).unwrap();
        let sec = project
            .views
            .sections
            .iter_mut()
            .find(|s| s.id == sec_id)
            .unwrap();
        sec.far_clip_m = Some(6.0);
        let sec_clone = sec.clone();

        let work = SectionWork::build_section(&project, &sec_clone, None).unwrap();
        assert_eq!(work.stats.storeys_processed, 3);
        assert!(work.stats.culled_by_volume > 0);
        assert!(
            work.stats.build_ms < 200.0,
            "build took {:.1} ms",
            work.stats.build_ms
        );
        assert_eq!(work.levels.len(), 3);
    }

    #[test]
    fn retint_and_in_section_opening_editing_work_cleanly() {
        let mut project = Project::default();
        let wall_id = project
            .add_wall(Point::new(0.0, 3.0), Point::new(6.0, 3.0))
            .unwrap();
        let op_id = project
            .add_opening(wall_id, OpeningKind::Window, 0.5)
            .unwrap();
        let sec_id = project
            .add_section_line("AA", Point::new(0.0, 0.0), Point::new(6.0, 0.0), true, None)
            .unwrap();
        let sec = project
            .views
            .sections
            .iter()
            .find(|s| s.id == sec_id)
            .unwrap()
            .clone();
        let mut work = SectionWork::build_section(&project, &sec, None).unwrap();

        // Pick opening in section space and retint in-place.
        let picked = work.pick(3.0, 1.5, 0.5);
        assert_eq!(picked, Some(Element::Opening(op_id)));
        assert!(work.retint(Some(Element::Opening(op_id)), &[]) >= 1);
        assert!(work.retint(None, &[]) >= 1);

        // Edit opening sill, height and horizontal offset from the section view.
        let old_t = project.openings[0].t;
        project
            .edit_opening_in_section(op_id, 0.6, Some(1.10), Some(1.30), work.u_dir)
            .unwrap();
        assert!(project.openings[0].t > old_t);
        assert_eq!(project.openings[0].sill, Some(1.10));
        assert_eq!(project.openings[0].height, Some(1.30));

        // Add detail line & vertical dimension in section.
        let l_id = project
            .add_section_detail_line(SectionTarget::Section(sec_id), 1.0, 0.0, 2.0, 2.0)
            .unwrap();
        let d_id = project
            .add_section_level_dim(SectionTarget::Section(sec_id), 0.5, 0.0, 2.8, String::new())
            .unwrap();
        assert!(l_id >= 1 && d_id > l_id);
        let svg = work.to_svg(&project);
        assert!(svg.contains("<svg") && svg.contains("Corte AA"));
    }

    #[test]
    fn occlusion_culling_handles_wide_sites_openings_oblique_walls_roofs_and_svg_escaping() {
        // 1. Wide-site TileOccluder covers > 68 m and never falsely culls out-of-bounds queries.
        let mut occ = TileOccluder::new(0.0, 120.0, 0.0, 4.0, 60.0);
        occ.stamp_solid(80.0, 110.0, 0.0, 2.8, 2.0);
        assert!(occ.is_occluded(85.0, 105.0, 0.0, 2.8, 5.0));
        assert!(!occ.is_occluded(108.0, 115.0, 0.0, 2.8, 5.0));
        assert!(!occ.is_occluded(118.0, 125.0, 0.0, 2.8, 5.0));

        // 2. Near wall WITH a window must NOT occlude a far wall behind it.
        let mut project = Project::default();
        project.name = "Casa A & B <Rev 1>".to_owned();
        let near_id = project
            .add_wall(Point::new(0.0, 2.0), Point::new(6.0, 2.0))
            .unwrap();
        let _win = project
            .add_opening(near_id, OpeningKind::Window, 0.5)
            .unwrap();
        let far_id = project
            .add_wall(Point::new(1.0, 5.0), Point::new(5.0, 5.0))
            .unwrap();
        // 3. Oblique wall with an opening on its farther half (t = 0.8 -> depth > avg_depth).
        let ob_id = project
            .add_wall(Point::new(0.5, 1.0), Point::new(5.5, 4.0))
            .unwrap();
        let ob_op = project.add_opening(ob_id, OpeningKind::Door, 0.8).unwrap();
        // 4. Oblique wall crossing the cut plane y = 0 from y = -1 to y = 2.
        let cut_ob_id = project
            .add_wall(Point::new(1.0, -1.0), Point::new(3.0, 2.0))
            .unwrap();
        // 5. Roof completely behind the cut plane (y = -5..-2 when looking +Y).
        let mut behind_roof = Roof::new(
            Point::new(0.0, -5.0),
            Point::new(6.0, -2.0),
            crate::domain::roof::RoofSide::North,
            3.8,
            2.8,
        );
        behind_roof.id = 1;
        project.structure.roofs.push(behind_roof);

        let sec_id = project
            .add_section_line(
                "A&B",
                Point::new(0.0, 0.0),
                Point::new(6.0, 0.0),
                true,
                None,
            )
            .unwrap();
        let sec = project
            .views
            .sections
            .iter()
            .find(|s| s.id == sec_id)
            .unwrap()
            .clone();
        let mut work = SectionWork::build_section(&project, &sec, None).unwrap();

        // Far wall behind windowed near wall remains visible.
        assert!(
            work.primitives
                .iter()
                .any(|p| p.element == Some(Element::Wall(far_id))
                    && p.kind == SectionPrimKind::BackgroundFill)
        );
        // Opening on oblique wall's far half paints AFTER its host wall.
        let host_pos = work
            .primitives
            .iter()
            .position(|p| p.element == Some(Element::Wall(ob_id)))
            .expect("oblique host wall present");
        let op_pos = work
            .primitives
            .iter()
            .position(|p| p.element == Some(Element::Opening(ob_op)))
            .expect("oblique wall opening present");
        assert!(op_pos > host_pos, "opening must paint after host wall");

        // Oblique cut wall produces both CutFill and behind-plane BackgroundFill.
        assert!(
            work.primitives
                .iter()
                .any(|p| p.element == Some(Element::Wall(cut_ob_id))
                    && p.kind == SectionPrimKind::CutFill)
        );
        assert!(
            work.primitives
                .iter()
                .any(|p| p.element == Some(Element::Wall(cut_ob_id))
                    && p.kind == SectionPrimKind::BackgroundFill)
        );

        // Roof behind cut plane was culled.
        assert!(
            !work
                .primitives
                .iter()
                .any(|p| p.kind == SectionPrimKind::RoofFill)
        );

        // SVG escapes XML entities, emits opacity for translucent primitives, and ignores hover tint.
        work.retint(Some(Element::Wall(far_id)), &[Element::Wall(near_id)]);
        let svg = work.to_svg(&project);
        assert!(svg.contains("Casa A &amp; B &lt;Rev 1&gt;"));
        assert!(svg.contains("Corte A&amp;B"));
        assert!(svg.contains("stroke-opacity="));
        assert!(
            !svg.contains("#216bd6") && !svg.contains("#5b9ce8"),
            "SVG export must not bake interactive hover/selection blue tint"
        );

        // Short section line (< 0.5 m) keeps unit-length u_dir.
        let mut short_sec = sec;
        short_sec.end = Point::new(0.2, 0.0);
        let short_work = SectionWork::build_section(&project, &short_sec, None).unwrap();
        assert!((short_work.u_dir.length() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn sections_emit_cut_hatches_and_datum_chains_and_elevations_cast_shadows() {
        let mut project = Project::default();
        let w1 = project
            .add_wall(Point::new(0.0, 0.0), Point::new(6.0, 0.0))
            .unwrap();
        project
            .add_wall(Point::new(6.0, 0.0), Point::new(6.0, 4.0))
            .unwrap();
        project
            .add_wall(Point::new(6.0, 4.0), Point::new(0.0, 4.0))
            .unwrap();
        project
            .add_wall(Point::new(0.0, 4.0), Point::new(0.0, 0.0))
            .unwrap();
        project
            .add_opening_sized(w1, OpeningKind::Window, 0.5, Some(1.4))
            .unwrap();
        let mut roof = Roof::new(
            Point::new(0.0, 0.0),
            Point::new(6.0, 4.0),
            crate::domain::roof::RoofSide::North,
            4.2,
            2.8,
        );
        roof.id = 5;
        project.structure.roofs.push(roof);

        let sec = SectionLine {
            id: 1,
            label: "Corte AA".to_owned(),
            start: Point::new(-1.0, 2.0),
            end: Point::new(7.0, 2.0),
            look_left: false,
            far_clip_m: None,
            crop: None,
            show_hidden_lines: true,
            annotations: Vec::new(),
            target_sheet: None,
        };
        let work = SectionWork::build_section(&project, &sec, None).unwrap();
        assert!(
            work.primitives
                .iter()
                .any(|p| p.kind == SectionPrimKind::CutHatch),
            "cut walls and slabs should emit ABNT cut hatches"
        );
        assert!(
            work.primitives
                .iter()
                .any(|p| p.kind == SectionPrimKind::Annotation
                    && p.label.as_deref().is_some_and(|l| l.contains("2,80"))),
            "section should auto-emit vertical storey dimension chain"
        );

        // Elevation view casts sun shadows beneath roof eave and inside window recess.
        project.comfort.solar.hour = 11.0;
        let elev = ElevationView {
            id: 2,
            label: "Fachada Norte".to_owned(),
            side: ElevationSide::North,
            far_clip_m: None,
            crop: None,
            show_hidden_lines: false,
            annotations: Vec::new(),
            target_sheet: None,
        };
        let elev_work = SectionWork::build_elevation(&project, &elev, None).unwrap();
        assert!(
            elev_work
                .primitives
                .iter()
                .any(|p| p.kind == SectionPrimKind::ElevationShadow),
            "elevation should project cast sun shadows"
        );

        // Two-way wall height edit updates model cleanly.
        project.edit_wall_height_in_section(w1, 3.6).unwrap();
        assert_eq!(project.walls[0].height_m, Some(3.6));
    }
}
