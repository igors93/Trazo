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
    BackgroundFill,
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

/// 8×8 px tile occlusion buffer storing minimum opaque depth per screen tile.
pub struct TileOccluder {
    tiles_x: usize,
    tiles_y: usize,
    u_min: f64,
    z_min: f64,
    px_per_m: f64,
    /// Minimum depth (`f64::INFINITY` = open) covering every pixel of the tile.
    depths: Vec<f64>,
}

impl TileOccluder {
    pub fn new(u_min: f64, u_max: f64, z_min: f64, z_max: f64, px_per_m: f64) -> Self {
        let px_per_m = px_per_m.clamp(8.0, 200.0);
        let w_px = ((u_max - u_min).max(0.5) * px_per_m).ceil() as usize;
        let h_px = ((z_max - z_min).max(0.5) * px_per_m).ceil() as usize;
        let tiles_x = w_px.div_ceil(OCCLUSION_TILE_PX).clamp(1, 512);
        let tiles_y = h_px.div_ceil(OCCLUSION_TILE_PX).clamp(1, 512);
        Self {
            tiles_x,
            tiles_y,
            u_min,
            z_min,
            px_per_m,
            depths: vec![f64::INFINITY; tiles_x * tiles_y],
        }
    }

    /// Returns the inclusive-exclusive tile index bounds `[x0..x1, y0..y1]` of
    /// every 8×8 px tile whose centre lies inside `(u0..u1, z0..z1)`.
    fn covered_tiles(
        &self,
        u0: f64,
        u1: f64,
        z0: f64,
        z1: f64,
    ) -> Option<(usize, usize, usize, usize)> {
        let tile_m = OCCLUSION_TILE_PX as f64 / self.px_per_m;
        let eps = 1e-6;
        let tx0 = ((u0.min(u1) - self.u_min) / tile_m - 0.5 - eps).ceil() as isize;
        let tx1 = ((u0.max(u1) - self.u_min) / tile_m - 0.5 + eps).floor() as isize + 1;
        let ty0 = ((z0.min(z1) - self.z_min) / tile_m - 0.5 - eps).ceil() as isize;
        let ty1 = ((z0.max(z1) - self.z_min) / tile_m - 0.5 + eps).floor() as isize + 1;
        if tx1 <= tx0
            || ty1 <= ty0
            || tx1 <= 0
            || ty1 <= 0
            || tx0 >= self.tiles_x as isize
            || ty0 >= self.tiles_y as isize
        {
            return None;
        }
        let x0 = tx0.clamp(0, (self.tiles_x - 1) as isize) as usize;
        let x1 = tx1.clamp(x0 as isize + 1, self.tiles_x as isize) as usize;
        let y0 = ty0.clamp(0, (self.tiles_y - 1) as isize) as usize;
        let y1 = ty1.clamp(y0 as isize + 1, self.tiles_y as isize) as usize;
        Some((x0, x1, y0, y1))
    }

    /// Returns `true` when every 8×8 px tile covered by `(u0..u1, z0..z1)`
    /// already has an opaque occluder strictly closer than `depth_m - 0.02`.
    pub fn is_occluded(&self, u0: f64, u1: f64, z0: f64, z1: f64, depth_m: f64) -> bool {
        let Some((x0, x1, y0, y1)) = self.covered_tiles(u0, u1, z0, z1) else {
            return false;
        };
        let threshold = depth_m - 0.02;
        for ty in y0..y1 {
            let row = ty * self.tiles_x;
            for tx in x0..x1 {
                if self.depths[row + tx] >= threshold {
                    return false;
                }
            }
        }
        true
    }

    /// Stamps an opaque solid rectangle `(u0..u1, z0..z1)` at `depth_m` into
    /// every 8×8 px tile whose centre lies within it.
    pub fn stamp_solid(&mut self, u0: f64, u1: f64, z0: f64, z1: f64, depth_m: f64) {
        let Some((x0, x1, y0, y1)) = self.covered_tiles(u0, u1, z0, z1) else {
            return;
        };
        for ty in y0..y1 {
            let row = ty * self.tiles_x;
            for tx in x0..x1 {
                if depth_m < self.depths[row + tx] {
                    self.depths[row + tx] = depth_m;
                }
            }
        }
    }
}

struct StoreySnapshot<'a> {
    name: String,
    elevation_m: f64,
    ceiling_h: f64,
    slab_h: f64,
    walls: &'a [Wall],
    openings: &'a [Opening],
    roofs: &'a [Roof],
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
                ceiling_h: lvl.ceiling_height_m.max(0.5),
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
        let span_m = dir.length().max(0.5);
        let u_dir = Point::new(dir.x / span_m, dir.y / span_m);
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
        let (min, max) = project
            .content_bounds()
            .or_else(|| project.bounds())
            .unwrap_or((Point::new(0.0, 0.0), Point::new(8.0, 6.0)));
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
                if !frame.is_elevation
                    && let Some((_, t_sec, t_wall)) =
                        line_intersection(frame.origin, frame.end, wall.start, wall.end)
                    && (0.0..=1.0).contains(&t_sec)
                    && (-0.01..=1.01).contains(&t_wall)
                {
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
                    continue;
                }

                // Volume culling against viewing half-plane and far_clip_m.
                let min_depth = a_n.min(b_n);
                let max_depth = a_n.max(b_n);
                if max_depth < -0.05 {
                    stats.culled_by_volume += 1;
                    continue;
                }
                if let Some(far) = frame.far_clip_m
                    && min_depth > far
                {
                    stats.culled_by_volume += 1;
                    continue;
                }

                let pu0 = a_u.clamp(u_min, u_max);
                let pu1 = b_u.clamp(u_min, u_max);
                if (pu1 - pu0).abs() < 0.03 {
                    continue;
                }
                floor_min_u = floor_min_u.min(pu0.min(pu1));
                floor_max_u = floor_max_u.max(pu0.max(pu1));
                let avg_depth = ((a_n.max(0.0) + b_n.max(0.0)) * 0.5).max(0.02);

                let mut op_prims = Vec::new();
                let wall_dir = wall.end.minus(wall.start).normalized();
                let cos_proj = wall_dir.map(|d| d.dot(frame.u_dir).abs()).unwrap_or(1.0);
                for op in st.openings.iter().filter(|o| o.wall_id == wall.id) {
                    let op_pt = wall.start.lerp(wall.end, op.t);
                    let op_n = op_pt.minus(frame.origin).dot(frame.look_dir);
                    if op_n < -0.05 || frame.far_clip_m.is_some_and(|f| op_n > f) {
                        continue;
                    }
                    let op_u = op_pt.minus(frame.origin).dot(frame.u_dir);
                    let half_w = op.width() * cos_proj * 0.5;
                    if half_w < 0.04 {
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
                        points: vec![
                            [op_u - half_w, sill],
                            [op_u + half_w, sill],
                            [op_u + half_w, top_z],
                            [op_u - half_w, top_z],
                        ],
                        closed: true,
                        fill_rgba: Some([255, 255, 255, 235]),
                        stroke_rgba: Some(stroke),
                        tint_rgba: None,
                        stroke_px: 1.4,
                        dashed: false,
                        label: Some(format!("{} {:.2}m", op.kind.label(), op.width())),
                    });
                }

                candidates.push(SolidCandidate {
                    depth_m: avg_depth,
                    u0: pu0.min(pu1),
                    u1: pu0.max(pu1),
                    z0: base_z,
                    z1: base_z + h_start.max(h_end),
                    is_cut: false,
                    prim: SectionPrimitive {
                        element: Some(Element::Wall(wall.id)),
                        kind: SectionPrimKind::BackgroundFill,
                        depth_m: avg_depth,
                        points: vec![
                            [pu0, base_z],
                            [pu1, base_z],
                            [pu1, base_z + h_end],
                            [pu0, base_z + h_start],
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
                let mut r_depth = f64::INFINITY;
                for c in corners {
                    let rel = c.minus(frame.origin);
                    r_u0 = r_u0.min(rel.dot(frame.u_dir));
                    r_u1 = r_u1.max(rel.dot(frame.u_dir));
                    r_depth = r_depth.min(rel.dot(frame.look_dir));
                }
                if r_u1 < u_min || r_u0 > u_max || frame.far_clip_m.is_some_and(|f| r_depth > f) {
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
                    depth_m: r_depth.max(0.0),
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
        }

        if cancelled() {
            return None;
        }

        // Front-to-back sort for 8×8 px tile occlusion culling.
        candidates.sort_by(|a, b| {
            a.depth_m
                .total_cmp(&b.depth_m)
                .then_with(|| b.is_cut.cmp(&a.is_cut))
        });

        let mut occluder = TileOccluder::new(u_min, u_max, z_min, z_max, 60.0);
        let mut visible_back: Vec<SectionPrimitive> = Vec::new();
        let mut hidden_edges: Vec<SectionPrimitive> = Vec::new();
        let mut cut_prims: Vec<SectionPrimitive> = Vec::new();

        for cand in candidates {
            if cancelled() {
                return None;
            }
            if cand.is_cut {
                occluder.stamp_solid(cand.u0, cand.u1, cand.z0, cand.z1, cand.depth_m);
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
            occluder.stamp_solid(cand.u0, cand.u1, cand.z0, cand.z1, cand.depth_m);
            visible_back.push(cand.prim);
            for op in cand.openings {
                visible_back.push(op);
            }
        }

        // Paint order: back-to-front (hidden edges -> far background -> near background -> roofs -> slabs -> cut poché -> terrain -> levels -> annotations).
        visible_back.sort_by(|a, b| b.depth_m.total_cmp(&a.depth_m));

        let mut primitives: Vec<SectionPrimitive> = Vec::new();
        primitives.extend(hidden_edges);
        primitives.extend(visible_back);
        primitives.extend(roof_prims);

        // Floor & ceiling slabs.
        for (su0, su1, top_z, slab_h) in cut_extents {
            primitives.push(SectionPrimitive {
                element: None,
                kind: SectionPrimKind::SlabFill,
                depth_m: 0.0,
                points: vec![
                    [su0, top_z - slab_h],
                    [su1, top_z - slab_h],
                    [su1, top_z],
                    [su0, top_z],
                ],
                closed: true,
                fill_rgba: Some([203, 213, 225, 255]),
                stroke_rgba: Some([29, 40, 54, 255]),
                tint_rgba: None,
                stroke_px: 1.5,
                dashed: false,
                label: None,
            });
        }

        primitives.extend(cut_prims);

        // Surveyed terrain cut profile (T-29).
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

        // Multi-storey level guide lines.
        for lvl in &levels {
            primitives.push(SectionPrimitive {
                element: None,
                kind: SectionPrimKind::LevelGuide,
                depth_m: 0.0,
                points: vec![
                    [u_min - 0.4, lvl.elevation_m],
                    [u_max + 0.4, lvl.elevation_m],
                ],
                closed: false,
                fill_rgba: None,
                stroke_rgba: Some([100, 116, 139, 140]),
                tint_rgba: None,
                stroke_px: 0.9,
                dashed: true,
                label: Some(format!(
                    "{} {}",
                    lvl.floor_name,
                    format_elevation(lvl.elevation_m)
                )),
            });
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
            let fill = prim
                .effective_fill()
                .map(rgba_hex)
                .unwrap_or_else(|| "none".to_owned());
            let stroke = prim
                .effective_stroke()
                .map(rgba_hex)
                .unwrap_or_else(|| "none".to_owned());
            let dash = if prim.dashed {
                " stroke-dasharray=\"5 3\""
            } else {
                ""
            };
            if prim.closed {
                let _ = writeln!(
                    svg,
                    "<polygon points=\"{}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{:.2}\"{dash}/>",
                    pts.join(" "),
                    prim.stroke_px
                );
            } else {
                let _ = writeln!(
                    svg,
                    "<polyline points=\"{}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{:.2}\"{dash}/>",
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
                    "<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"10.5\" fill=\"#334155\">{lbl}</text>",
                    sx(last[0]) + 4.0,
                    sy(last[1]) + 3.5
                );
            }
        }

        let sheet_ref = self
            .target_sheet
            .as_deref()
            .map(|s| format!(" · Ref. {s}"))
            .unwrap_or_default();
        let _ = writeln!(
            svg,
            "<text x=\"{margin:.1}\" y=\"32\" font-family=\"sans-serif\" font-size=\"16\" font-weight=\"700\" fill=\"#182230\">{} — {}{sheet_ref}</text>\n</svg>",
            self.title, project.name
        );
        svg
    }
}

impl Project {
    /// Edits an opening directly from a section or elevation view (T-32):
    /// shifts its horizontal position along its host wall projected onto `u_dir`,
    /// and/or updates its sill and height.
    pub fn edit_opening_in_section(
        &mut self,
        opening_id: u64,
        delta_u_m: f64,
        new_sill_m: Option<f64>,
        new_height_m: Option<f64>,
        section_u_dir: Point,
    ) -> Result<(), String> {
        let op_idx = self
            .openings
            .iter()
            .position(|o| o.id == opening_id)
            .ok_or("Abertura não encontrada no pavimento ativo.")?;
        let wall_id = self.openings[op_idx].wall_id;
        let wall = self
            .walls
            .iter()
            .find(|w| w.id == wall_id)
            .cloned()
            .ok_or("Parede hospedeira da abertura não encontrada.")?;

        if delta_u_m.is_finite() && delta_u_m.abs() > 1e-4 {
            let len = wall.length().max(0.2);
            if let Some(w_dir) = wall.end.minus(wall.start).normalized() {
                let proj = w_dir.dot(section_u_dir);
                if proj.abs() > 0.15 {
                    let delta_along = delta_u_m / proj;
                    let half_t = (self.openings[op_idx].width() * 0.5 / len).clamp(0.02, 0.45);
                    let next_t =
                        (self.openings[op_idx].t + delta_along / len).clamp(half_t, 1.0 - half_t);
                    self.openings[op_idx].t = next_t;
                }
            }
        }
        if let Some(sill) = new_sill_m {
            if !sill.is_finite() || !(0.0..=2.5).contains(&sill) {
                return Err("Peitoril deve ficar entre 0,00 m e 2,50 m.".to_owned());
            }
            self.openings[op_idx].sill = Some(sill);
        }
        if let Some(h) = new_height_m {
            if !h.is_finite() || !(0.30..=4.0).contains(&h) {
                return Err("Altura da abertura deve ficar entre 0,30 m e 4,00 m.".to_owned());
            }
            self.openings[op_idx].height = Some(h);
        }
        Ok(())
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
}
