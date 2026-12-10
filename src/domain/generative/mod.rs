//! Constraint-driven Generative Design & Layout Explorer (Phase 6.2).
//!
//! Produces multiple ranked architectural floor-plan + structural-grid options
//! from lot boundaries, setbacks, room adjacency briefs, daylight/ventilation
//! targets, and structural span limits — validated exclusively by Trazo's
//! deterministic domain checks (`verdict`, `areas`, `comfort` daylight ratios,
//! and `cost_estimate`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    geometry::Point,
    model::{OpeningKind, Project},
    verdict::safety_summary,
};

/// Functional zoning for automatic grouping and adjacency layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomZone {
    #[default]
    Social,
    Private,
    Service,
}

/// One room requirement in the generative architectural program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomBrief {
    pub name: String,
    pub target_area_m2: f64,
    pub min_width_m: f64,
    #[serde(default = "default_true")]
    pub needs_window: bool,
    #[serde(default)]
    pub zone: RoomZone,
}

fn default_true() -> bool {
    true
}

/// Desired proximity / adjacency between two rooms in the brief.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdjacencyRule {
    pub room_a: String,
    pub room_b: String,
    /// Positive weight prefers shared walls / shorter center-to-center distance.
    #[serde(default = "default_weight")]
    pub weight: f64,
}

fn default_weight() -> f64 {
    1.0
}

/// Complete constraint specification for generative layout exploration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GenerativeBrief {
    pub lot_width_m: f64,
    pub lot_depth_m: f64,
    pub front_setback_m: f64,
    pub rear_setback_m: f64,
    pub side_setback_m: f64,
    /// Maximum allowable structural bay span (metres).
    pub max_span_m: f64,
    /// Target minimum window-to-floor ratio for daylighting (e.g. 0.167 = 1/6).
    pub min_daylight_ratio: f64,
    /// Deterministic PRNG seed for reproducible candidate exploration.
    pub seed: u64,
    /// Number of candidate options to synthesize and rank (2..=8).
    pub option_count: usize,
    pub rooms: Vec<RoomBrief>,
    pub adjacencies: Vec<AdjacencyRule>,
}

impl Default for GenerativeBrief {
    fn default() -> Self {
        Self::default_residential()
    }
}

impl GenerativeBrief {
    /// Typical Brazilian 2-bedroom residence on a 10 × 20 m lot with setbacks & adjacencies.
    pub fn default_residential() -> Self {
        Self {
            lot_width_m: 10.0,
            lot_depth_m: 20.0,
            front_setback_m: 4.0,
            rear_setback_m: 2.0,
            side_setback_m: 1.5,
            max_span_m: 4.5,
            min_daylight_ratio: 1.0 / 6.0,
            seed: 42,
            option_count: 4,
            rooms: vec![
                RoomBrief {
                    name: "Sala".to_owned(),
                    target_area_m2: 16.0,
                    min_width_m: 3.2,
                    needs_window: true,
                    zone: RoomZone::Social,
                },
                RoomBrief {
                    name: "Cozinha".to_owned(),
                    target_area_m2: 10.0,
                    min_width_m: 2.6,
                    needs_window: true,
                    zone: RoomZone::Service,
                },
                RoomBrief {
                    name: "Área de Serviço".to_owned(),
                    target_area_m2: 5.0,
                    min_width_m: 1.8,
                    needs_window: true,
                    zone: RoomZone::Service,
                },
                RoomBrief {
                    name: "Suíte".to_owned(),
                    target_area_m2: 13.0,
                    min_width_m: 3.0,
                    needs_window: true,
                    zone: RoomZone::Private,
                },
                RoomBrief {
                    name: "Banheiro".to_owned(),
                    target_area_m2: 4.5,
                    min_width_m: 1.5,
                    needs_window: true,
                    zone: RoomZone::Private,
                },
                RoomBrief {
                    name: "Quarto".to_owned(),
                    target_area_m2: 11.0,
                    min_width_m: 2.8,
                    needs_window: true,
                    zone: RoomZone::Private,
                },
            ],
            adjacencies: vec![
                AdjacencyRule {
                    room_a: "Sala".to_owned(),
                    room_b: "Cozinha".to_owned(),
                    weight: 1.5,
                },
                AdjacencyRule {
                    room_a: "Cozinha".to_owned(),
                    room_b: "Área de Serviço".to_owned(),
                    weight: 1.3,
                },
                AdjacencyRule {
                    room_a: "Suíte".to_owned(),
                    room_b: "Banheiro".to_owned(),
                    weight: 1.4,
                },
                AdjacencyRule {
                    room_a: "Quarto".to_owned(),
                    room_b: "Banheiro".to_owned(),
                    weight: 1.0,
                },
            ],
        }
    }
}

/// Deterministic multi-objective score breakdown for one synthesized option.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GenerativeMetrics {
    pub overall_score: f64,
    pub built_area_m2: f64,
    pub usable_area_m2: f64,
    pub occupancy_pct: f64,
    pub max_span_m: f64,
    pub span_ok: bool,
    pub setbacks_ok: bool,
    pub daylight_score_pct: f64,
    pub adjacency_score_pct: f64,
    pub estimated_cost_brl: f64,
    pub cost_per_m2_brl: f64,
    pub safety_green: usize,
    pub safety_yellow: usize,
    pub safety_red: usize,
}

/// One ranked candidate layout + structural grid produced by the generative explorer.
#[derive(Clone, Debug)]
pub struct GenerativeOption {
    pub rank: usize,
    pub seed_used: u64,
    pub strategy_label: String,
    pub metrics: GenerativeMetrics,
    pub summary: String,
    pub project: Project,
}

/// What the explorer produced for one brief.
#[derive(Clone, Debug, Default)]
pub struct GenerativeRun {
    /// The options, best first.
    pub options: Vec<GenerativeOption>,
    /// Strategies and options left out, each with the reason.
    pub left_out: Vec<String>,
}

/// Minimal deterministic SplitMix64 PRNG (zero external dependencies).
struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }
}

fn snap_grid(v: f64) -> f64 {
    (v * 20.0).round() / 20.0
}

/// The shallowest band of rooms the explorer lays out, metres. A maximum
/// span below it leaves no strategy able to place a room.
pub const MIN_BAND_DEPTH_M: f64 = 2.6;
/// The longest structural span the explorer proposes, metres.
pub const MAX_SPAN_LIMIT_M: f64 = 6.5;
/// The narrowest wing of the linear social × private layout, metres.
const MIN_WING_WIDTH_M: f64 = 2.8;

/// Refuses a brief that no strategy can lay out, before any geometry is
/// built, with what to change.
fn check_brief(brief: &GenerativeBrief) -> Result<(), String> {
    let numbers = [
        ("largura do lote", brief.lot_width_m),
        ("profundidade do lote", brief.lot_depth_m),
        ("recuo frontal", brief.front_setback_m),
        ("recuo de fundos", brief.rear_setback_m),
        ("recuo lateral", brief.side_setback_m),
        ("vão máximo", brief.max_span_m),
        ("iluminação mínima", brief.min_daylight_ratio),
    ];
    if let Some((name, _)) = numbers.iter().find(|(_, value)| !value.is_finite()) {
        return Err(format!("O valor de {name} não é um número válido."));
    }
    let setbacks = [
        ("recuo frontal", brief.front_setback_m),
        ("recuo de fundos", brief.rear_setback_m),
        ("recuo lateral", brief.side_setback_m),
    ];
    if let Some((name, _)) = setbacks.iter().find(|(_, value)| *value < 0.0) {
        return Err(format!("O {name} não pode ser negativo."));
    }
    let envelope = Envelope::of(brief);
    if envelope.width() <= 0.0 || envelope.depth() <= 0.0 {
        return Err(super::decimal::decimal_commas(&format!(
            "Os recuos não deixam área edificável no lote de {:.2} × {:.2} m: sobram {:.2} × {:.2} m. Reduza os recuos ou aumente o lote.",
            brief.lot_width_m,
            brief.lot_depth_m,
            envelope.width().max(0.0),
            envelope.depth().max(0.0)
        )));
    }
    if brief.max_span_m < MIN_BAND_DEPTH_M {
        return Err(super::decimal::decimal_commas(&format!(
            "O vão máximo de {:.2} m é menor que a faixa de cômodos mais estreita que o gerador monta ({MIN_BAND_DEPTH_M:.2} m). Aumente o vão máximo para pelo menos {MIN_BAND_DEPTH_M:.2} m.",
            brief.max_span_m
        )));
    }
    Ok(())
}

/// The buildable area: the lot less its front, rear and side setbacks.
#[derive(Clone, Copy, Debug)]
struct Envelope {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Envelope {
    /// Rooms are snapped to a 5 cm grid, so an edge may land this far out.
    const TOLERANCE_M: f64 = 0.05;

    fn of(brief: &GenerativeBrief) -> Self {
        Self {
            x0: brief.side_setback_m,
            y0: brief.front_setback_m,
            x1: brief.lot_width_m - brief.side_setback_m,
            y1: brief.lot_depth_m - brief.rear_setback_m,
        }
    }

    fn width(self) -> f64 {
        self.x1 - self.x0
    }

    fn depth(self) -> f64 {
        self.y1 - self.y0
    }

    fn holds(self, rect: &PlacedRect) -> bool {
        let t = Self::TOLERANCE_M;
        rect.x0.min(rect.x1) >= self.x0 - t
            && rect.x0.max(rect.x1) <= self.x1 + t
            && rect.y0.min(rect.y1) >= self.y0 - t
            && rect.y0.max(rect.y1) <= self.y1 + t
    }
}

#[derive(Clone, Debug)]
struct PlacedRect {
    brief: RoomBrief,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl PlacedRect {
    fn center(&self) -> Point {
        Point::new((self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5)
    }

    fn width(&self) -> f64 {
        (self.x1 - self.x0).abs()
    }

    fn depth(&self) -> f64 {
        (self.y1 - self.y0).abs()
    }
}

#[derive(Clone, Copy, Debug)]
enum LayoutStrategy {
    CompactDoubleBand,
    CourtyardLShape,
    LinearSplitWing,
    MirroredCompact,
}

impl LayoutStrategy {
    fn for_index(idx: usize) -> Self {
        match idx % 4 {
            0 => Self::CompactDoubleBand,
            1 => Self::CourtyardLShape,
            2 => Self::LinearSplitWing,
            _ => Self::MirroredCompact,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::CompactDoubleBand => "Compacta em 2 faixas",
            Self::CourtyardLShape => "Planta em L (pátio iluminado)",
            Self::LinearSplitWing => "Ala social × íntima linear",
            Self::MirroredCompact => "Compacta espelhada (eixo otimizado)",
        }
    }
}

/// The requested rooms a layout lacks, by name, once for each one missing.
fn missing_rooms(requested: &[RoomBrief], placed: &[PlacedRect]) -> Vec<String> {
    let mut placed_names: Vec<&str> = placed.iter().map(|r| r.brief.name.as_str()).collect();
    requested
        .iter()
        .filter_map(
            |room| match placed_names.iter().position(|name| *name == room.name) {
                Some(found) => {
                    placed_names.swap_remove(found);
                    None
                }
                None => Some(room.name.clone()),
            },
        )
        .collect()
}

/// Packs rooms into two or three structural bays strictly inside the
/// buildable envelope, or says why `strategy` cannot lay out the brief.
fn synthesize_rects(
    brief: &GenerativeBrief,
    strategy: LayoutStrategy,
    rng: &mut SplitMix64,
) -> Result<Vec<PlacedRect>, String> {
    // The real buildable area: a brief that does not fit is left out below,
    // never laid out over the setbacks.
    let envelope = Envelope::of(brief);
    let (bx0, by0, by1) = (envelope.x0, envelope.y0, envelope.y1);

    let env_w = envelope.width();
    let env_d = envelope.depth();
    let max_span = brief.max_span_m.clamp(MIN_BAND_DEPTH_M, MAX_SPAN_LIMIT_M);

    // Order rooms by zone so social+service stay near front and private at rear.
    let mut front_zone: Vec<RoomBrief> = brief
        .rooms
        .iter()
        .filter(|r| matches!(r.zone, RoomZone::Social | RoomZone::Service))
        .cloned()
        .collect();
    let mut rear_zone: Vec<RoomBrief> = brief
        .rooms
        .iter()
        .filter(|r| matches!(r.zone, RoomZone::Private))
        .cloned()
        .collect();
    if front_zone.is_empty() || rear_zone.is_empty() {
        let half = (brief.rooms.len() / 2).max(1);
        front_zone = brief.rooms[..half.min(brief.rooms.len())].to_vec();
        rear_zone = brief.rooms[half.min(brief.rooms.len())..].to_vec();
    }

    if matches!(strategy, LayoutStrategy::MirroredCompact) {
        front_zone.reverse();
        rear_zone.reverse();
    }

    let jitter = 0.90 + 0.20 * rng.unit_f64();
    let pack_band = |rooms: &[RoomBrief],
                     x_start: f64,
                     band_w: f64,
                     y_start: f64,
                     max_d: f64|
     -> (Vec<PlacedRect>, f64) {
        if rooms.is_empty() {
            return (Vec::new(), y_start);
        }
        let total_area: f64 = rooms.iter().map(|r| r.target_area_m2.max(3.5)).sum();
        let raw_depth = (total_area / band_w.max(3.0)) * jitter;
        // The upper bound never drops below the lower one: `clamp` panics then.
        let deepest = max_d.min(max_span).max(MIN_BAND_DEPTH_M);
        let band_d = snap_grid(raw_depth.clamp(MIN_BAND_DEPTH_M, deepest)).max(MIN_BAND_DEPTH_M);

        let weight_sum: f64 = rooms
            .iter()
            .map(|r| (r.target_area_m2 / band_d).max(r.min_width_m.max(1.4)))
            .sum();
        let mut cursor_x = snap_grid(x_start);
        let mut placed = Vec::with_capacity(rooms.len());
        let x_end_target = snap_grid(x_start + band_w);

        for (idx, r) in rooms.iter().enumerate() {
            let desired_w = (r.target_area_m2 / band_d).max(r.min_width_m.max(1.4));
            let frac = desired_w / weight_sum.max(1e-6);
            let w = if idx + 1 == rooms.len() {
                (x_end_target - cursor_x).max(1.4)
            } else {
                snap_grid((band_w * frac).clamp(1.4, max_span))
            };
            let next_x = if idx + 1 == rooms.len() {
                x_end_target
            } else {
                (cursor_x + w).min(x_end_target - 1.4 * (rooms.len() - 1 - idx) as f64)
            };
            let x1 = snap_grid(next_x.max(cursor_x + 1.4));
            placed.push(PlacedRect {
                brief: r.clone(),
                x0: cursor_x,
                y0: snap_grid(y_start),
                x1,
                y1: snap_grid(y_start + band_d),
            });
            cursor_x = x1;
        }
        (placed, snap_grid(y_start + band_d))
    };

    let mut all = Vec::new();
    match strategy {
        LayoutStrategy::CompactDoubleBand | LayoutStrategy::MirroredCompact => {
            let band_w = snap_grid(env_w.min(max_span * 2.0));
            let (mut b1, y_mid) = pack_band(&front_zone, bx0, band_w, by0, env_d * 0.52);
            let (mut b2, _) = pack_band(&rear_zone, bx0, band_w, y_mid, (by1 - y_mid).max(2.6));
            all.append(&mut b1);
            all.append(&mut b2);
        }
        LayoutStrategy::CourtyardLShape => {
            // Front band full buildable width; rear band narrower (72%) creating an open side courtyard!
            let front_w = snap_grid(env_w);
            let rear_w = snap_grid((env_w * 0.72).max(4.0).min(env_w));
            let rear_x = if rng.unit_f64() > 0.5 {
                bx0
            } else {
                snap_grid(bx0 + env_w - rear_w)
            };
            let (mut b1, y_mid) = pack_band(&front_zone, bx0, front_w, by0, env_d * 0.48);
            let (mut b2, _) = pack_band(&rear_zone, rear_x, rear_w, y_mid, (by1 - y_mid).max(2.6));
            all.append(&mut b1);
            all.append(&mut b2);
        }
        LayoutStrategy::LinearSplitWing => {
            // Each wing is one span wide: below the narrowest wing the
            // clamps below would cross, which panics.
            if max_span < MIN_WING_WIDTH_M {
                return Err(super::decimal::decimal_commas(&format!(
                    "{}: cada ala precisa de pelo menos {MIN_WING_WIDTH_M:.2} m de largura e o vão máximo é {max_span:.2} m.",
                    strategy.label()
                )));
            }
            // Two vertical side-by-side wings (left = social/service, right = private).
            let split_w = snap_grid(
                (env_w * (0.46 + 0.08 * rng.unit_f64())).clamp(MIN_WING_WIDTH_M, max_span),
            );
            let right_w = snap_grid((env_w - split_w).clamp(MIN_WING_WIDTH_M, max_span));
            let mut y_left = snap_grid(by0);
            for r in &front_zone {
                let d = snap_grid((r.target_area_m2 / split_w).clamp(2.0, max_span));
                if y_left + d <= by1 + 0.05 {
                    all.push(PlacedRect {
                        brief: r.clone(),
                        x0: snap_grid(bx0),
                        y0: y_left,
                        x1: snap_grid(bx0 + split_w),
                        y1: snap_grid(y_left + d),
                    });
                    y_left = snap_grid(y_left + d);
                }
            }
            let mut y_right = snap_grid(by0);
            for r in &rear_zone {
                let d = snap_grid((r.target_area_m2 / right_w).clamp(1.8, max_span));
                if y_right + d <= by1 + 0.05 {
                    all.push(PlacedRect {
                        brief: r.clone(),
                        x0: snap_grid(bx0 + split_w),
                        y0: y_right,
                        x1: snap_grid(bx0 + split_w + right_w),
                        y1: snap_grid(y_right + d),
                    });
                    y_right = snap_grid(y_right + d);
                }
            }
        }
    }
    // A layout that drops a requested room is not an option for the brief.
    let missing = missing_rooms(&brief.rooms, &all);
    if !missing.is_empty() {
        return Err(format!(
            "{}: faltariam {}, que não couberam na área edificável.",
            strategy.label(),
            missing.join(", ")
        ));
    }
    if let Some(outside) = all.iter().find(|rect| !envelope.holds(rect)) {
        return Err(super::decimal::decimal_commas(&format!(
            "{}: {} não cabe na área edificável de {:.2} × {:.2} m (lote menos recuos).",
            strategy.label(),
            outside.brief.name,
            env_w,
            env_d
        )));
    }
    Ok(all)
}

/// Builds a real Trazo `Project` (terrain, rooms, walls, windows/doors, structural
/// axes, and structural frame) from synthesized rectangles, then evaluates it with
/// Trazo's deterministic checks. An option with a room that cannot be created
/// is discarded with the reason: it would be scored for a room it lacks.
fn build_and_score_option(
    brief: &GenerativeBrief,
    strategy: LayoutStrategy,
    seed_used: u64,
    rects: &[PlacedRect],
) -> Result<GenerativeOption, String> {
    let mut project = Project::default();
    project.name = format!("Opção Generativa · {}", strategy.label());
    project.wall_height = 2.80;
    project.set_terrain(
        Point::new(0.0, 0.0),
        Point::new(brief.lot_width_m, brief.lot_depth_m),
    );

    let mut room_centers: BTreeMap<String, Point> = BTreeMap::new();
    let mut xs: Vec<f64> = Vec::new();
    let mut ys: Vec<f64> = Vec::new();

    for r in rects {
        let min = Point::new(r.x0.min(r.x1), r.y0.min(r.y1));
        let max = Point::new(r.x0.max(r.x1), r.y0.max(r.y1));
        let created = if r.width() < 0.5 || r.depth() < 0.5 {
            Err("um dos lados tem menos de 0,50 m.".to_owned())
        } else {
            let corners = [min, Point::new(max.x, min.y), max, Point::new(min.x, max.y)];
            project
                .add_polygon_room(&corners, &r.brief.name)
                .map(|_| ())
        };
        if let Err(reason) = created {
            return Err(format!(
                "{} (semente {seed_used}) descartada: o cômodo {} não pôde ser criado: {reason}",
                strategy.label(),
                r.brief.name
            ));
        }
        room_centers.insert(r.brief.name.to_lowercase(), r.center());
        xs.push(r.x0);
        xs.push(r.x1);
        ys.push(r.y0);
        ys.push(r.y1);
    }

    // Place exterior windows on perimeter walls (sized for daylight ratio) and doors on shared/front walls.
    let mut wall_room_counts: BTreeMap<u64, usize> = BTreeMap::new();
    for room in &project.rooms {
        for &wid in &room.wall_ids {
            *wall_room_counts.entry(wid).or_insert(0) += 1;
        }
    }
    let mut entrance_placed = false;
    let wall_snapshot: Vec<(u64, f64, usize)> = project
        .walls
        .iter()
        .map(|w| {
            (
                w.id,
                w.length(),
                wall_room_counts.get(&w.id).copied().unwrap_or(0),
            )
        })
        .collect();
    for (wid, len, rcount) in wall_snapshot {
        if len < 1.20 {
            continue;
        }
        if rcount == 1 {
            if !entrance_placed && len >= 2.0 {
                let _ = project.add_opening(wid, OpeningKind::Door, 0.35);
                entrance_placed = true;
                if len >= 3.2 {
                    let _ = project.add_opening(wid, OpeningKind::Window, 0.72);
                }
            } else {
                let _ = project.add_opening(wid, OpeningKind::Window, 0.50);
            }
        } else if rcount >= 2 && len >= 1.50 {
            let _ = project.add_opening(wid, OpeningKind::Door, 0.50);
        }
    }

    // Generate persistent structural grid axes aligned to room bay lines.
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < 0.25);
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.25);
    if let (Some(&min_x), Some(&max_x), Some(&min_y), Some(&max_y)) =
        (xs.first(), xs.last(), ys.first(), ys.last())
    {
        for (i, &x) in xs.iter().enumerate() {
            let _ = project.add_structural_axis(
                &(i + 1).to_string(),
                Point::new(x, (min_y - 0.8).max(0.0)),
                Point::new(x, (max_y + 0.8).min(brief.lot_depth_m)),
            );
        }
        for (i, &y) in ys.iter().enumerate() {
            let lbl = super::structural_grid::letter_label(i);
            let _ = project.add_structural_axis(
                &lbl,
                Point::new((min_x - 0.8).max(0.0), y),
                Point::new((max_x + 0.8).min(brief.lot_width_m), y),
            );
        }
    }

    // Run Trazo's real deterministic structural generator & safety / cost / area engines!
    project.generate_structure();
    let safety = safety_summary(&project);
    let areas = project.area_summary();
    let cost = project.cost_estimate();

    // Check setbacks & structural bay spans.
    let envelope = Envelope::of(brief);
    let setbacks_ok = rects.iter().all(|r| envelope.holds(r));
    let max_span_m = rects
        .iter()
        .map(|r| r.width().min(r.depth()))
        .fold(0.0_f64, f64::max)
        .max(
            xs.windows(2)
                .map(|w| w[1] - w[0])
                .chain(ys.windows(2).map(|w| w[1] - w[0]))
                .fold(0.0_f64, f64::max),
        );
    let span_ok = max_span_m <= brief.max_span_m + 0.10;

    // Evaluate daylighting compliance across rooms that require windows.
    let mut daylight_needed = 0usize;
    let mut daylight_satisfied = 0usize;
    for room in &project.rooms {
        let floor_a = project.room_area(room).unwrap_or(0.0).max(1.0);
        let win_area: f64 = project
            .openings
            .iter()
            .filter(|o| o.kind == OpeningKind::Window && room.wall_ids.contains(&o.wall_id))
            .map(|o| o.width() * o.height().unwrap_or(1.1))
            .sum();
        daylight_needed += 1;
        if win_area / floor_a >= brief.min_daylight_ratio * 0.65 || win_area >= 1.0 {
            daylight_satisfied += 1;
        }
    }
    let daylight_score_pct = if daylight_needed == 0 {
        100.0
    } else {
        100.0 * daylight_satisfied as f64 / daylight_needed as f64
    };

    // Evaluate room adjacency satisfaction from brief rules.
    let mut adj_num = 0.0;
    let mut adj_den = 0.0;
    for rule in &brief.adjacencies {
        let w = rule.weight.abs().max(0.1);
        adj_den += w;
        if let (Some(&pa), Some(&pb)) = (
            room_centers.get(&rule.room_a.to_lowercase()),
            room_centers.get(&rule.room_b.to_lowercase()),
        ) {
            let d = pa.distance(pb);
            let sat = (1.0 - (d - 3.0).max(0.0) / 7.0).clamp(0.0, 1.0);
            adj_num += w * sat;
        }
    }
    let adjacency_score_pct = if adj_den > 0.0 {
        100.0 * adj_num / adj_den
    } else {
        100.0
    };

    let lot_area = (brief.lot_width_m * brief.lot_depth_m).max(1.0);
    let occupancy_pct = (areas.projection / lot_area * 100.0).clamp(0.0, 100.0);

    // Multi-objective score (0..100): safety + setbacks + span + daylight + adjacency + cost efficiency.
    let safety_score = if safety.red == 0 {
        if safety.yellow == 0 { 30.0 } else { 24.0 }
    } else {
        (14.0 - (safety.red as f64 * 4.0)).max(0.0)
    };
    let setback_score = if setbacks_ok { 15.0 } else { 4.0 };
    let span_score = if span_ok { 15.0 } else { 6.0 };
    let daylight_pts = 0.20 * daylight_score_pct;
    let adj_pts = 0.10 * adjacency_score_pct;
    let cost_eff = (10.0 * (3500.0 / cost.cost_per_m2_brl.max(1500.0)).min(1.0)).clamp(0.0, 10.0);
    let overall_score =
        (safety_score + setback_score + span_score + daylight_pts + adj_pts + cost_eff)
            .clamp(0.0, 100.0);

    let summary = format!(
        "{} · Nota {:.0}/100 · {:.1} m² · Vão máx. {:.2} m · Ilum. {:.0}% · {}",
        strategy.label(),
        overall_score,
        areas.constructed,
        max_span_m,
        daylight_score_pct,
        project.construction.cost.format_money(cost.grand_total_brl),
    );

    Ok(GenerativeOption {
        rank: 0,
        seed_used,
        strategy_label: strategy.label().to_owned(),
        metrics: GenerativeMetrics {
            overall_score,
            built_area_m2: areas.constructed,
            usable_area_m2: areas.usable,
            occupancy_pct,
            max_span_m,
            span_ok,
            setbacks_ok,
            daylight_score_pct,
            adjacency_score_pct,
            estimated_cost_brl: cost.grand_total_brl,
            cost_per_m2_brl: cost.cost_per_m2_brl,
            safety_green: safety.green,
            safety_yellow: safety.yellow,
            safety_red: safety.red,
        },
        summary,
        project,
    })
}

/// Synthesizes and ranks `brief.option_count` candidate floor plans +
/// structural grids, saying which strategies were left out and why, or why
/// the brief cannot be laid out at all.
pub fn generate_options(brief: &GenerativeBrief) -> Result<GenerativeRun, String> {
    check_brief(brief)?;
    let count = brief.option_count.clamp(2, 8);
    let mut options = Vec::with_capacity(count);
    let mut left_out: Vec<String> = Vec::new();
    for idx in 0..count {
        let seed_used = brief.seed.wrapping_add((idx as u64).wrapping_mul(131));
        let mut rng = SplitMix64(seed_used);
        let strategy = LayoutStrategy::for_index(idx);
        match synthesize_rects(brief, strategy, &mut rng) {
            Ok(rects) => match build_and_score_option(brief, strategy, seed_used, &rects) {
                Ok(option) => options.push(option),
                Err(reason) => left_out.push(reason),
            },
            Err(reason) => {
                if !left_out.contains(&reason) {
                    left_out.push(reason);
                }
            }
        }
    }
    if options.is_empty() {
        return Err(left_out.join(" "));
    }
    options.sort_by(|a, b| {
        b.metrics
            .overall_score
            .total_cmp(&a.metrics.overall_score)
            .then_with(|| {
                a.metrics
                    .estimated_cost_brl
                    .total_cmp(&b.metrics.estimated_cost_brl)
            })
    });
    for (idx, opt) in options.iter_mut().enumerate() {
        opt.rank = idx + 1;
    }
    Ok(GenerativeRun { options, left_out })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generative_explorer_produces_ranked_deterministic_options_with_structure_and_axes() {
        let brief = GenerativeBrief::default_residential();
        let run = generate_options(&brief).expect("the default brief fits");
        assert!(run.left_out.is_empty(), "{:?}", run.left_out);
        let options = run.options;
        assert_eq!(options.len(), 4);
        assert_eq!(options[0].rank, 1);
        assert!(options[0].metrics.overall_score >= options[1].metrics.overall_score);

        for opt in &options {
            assert!(opt.project.rooms.len() >= 4, "{}", opt.strategy_label);
            assert!(!opt.project.walls.is_empty());
            assert!(!opt.project.structural_axes.is_empty());
            assert!(!opt.project.structure.beams.is_empty());
            assert!(opt.metrics.built_area_m2 > 20.0);
            assert!(opt.metrics.estimated_cost_brl > 5_000.0);
            assert!(
                opt.metrics.setbacks_ok,
                "setbacks violated in {}",
                opt.strategy_label
            );
        }

        // Deterministic reproducibility for identical seed.
        let repeat = generate_options(&brief)
            .expect("the default brief fits")
            .options;
        assert_eq!(options[0].strategy_label, repeat[0].strategy_label);
        assert!((options[0].metrics.overall_score - repeat[0].metrics.overall_score).abs() < 1e-9);
    }

    #[test]
    fn a_span_below_the_narrowest_band_is_refused_instead_of_panicking() {
        let mut brief = GenerativeBrief::default_residential();
        // 2.5 m is the lower end of the explorer's span field; the band
        // packer used to call `clamp(2.6, 2.5)` and close Trazo.
        for span in [2.5, 2.59] {
            brief.max_span_m = span;
            let refusal = generate_options(&brief).expect_err("no strategy fits the span");
            assert!(refusal.contains("vão máximo"), "{refusal}");
            assert!(refusal.contains("2,60 m"), "{refusal}");
        }
        brief.max_span_m = f64::NAN;
        assert!(generate_options(&brief).is_err());
    }

    #[test]
    fn the_linear_layout_is_left_out_when_its_wings_do_not_fit_the_span() {
        let mut brief = GenerativeBrief::default_residential();
        // Each wing needs 2.8 m; the layout used to call clamp(2.8, 2.7).
        brief.max_span_m = 2.7;
        let run = generate_options(&brief).expect("the band layouts still fit");
        let linear = LayoutStrategy::LinearSplitWing.label();
        assert!(!run.options.is_empty());
        assert!(run.options.iter().all(|o| o.strategy_label != linear));
        assert_eq!(run.left_out.len(), 1, "{:?}", run.left_out);
        assert!(run.left_out[0].starts_with(linear), "{}", run.left_out[0]);
        assert!(run.left_out[0].contains("2,80 m"), "{}", run.left_out[0]);
    }

    #[test]
    fn options_stay_inside_the_lot_less_its_setbacks() {
        let mut brief = GenerativeBrief::default_residential();
        // 6 m less two 1.5 m setbacks leaves 3 m: the explorer used to widen
        // it to 4 m and lay rooms over the side setback.
        brief.lot_width_m = 6.0;
        brief.side_setback_m = 1.5;
        let refusal = generate_options(&brief).expect_err("six rooms do not fit 3 m");
        assert!(refusal.contains("área edificável de 3,00 ×"), "{refusal}");

        // Whatever is offered for a tighter lot lies inside its envelope.
        brief.lot_width_m = 9.0;
        brief.lot_depth_m = 16.0;
        let envelope = Envelope::of(&brief);
        if let Ok(run) = generate_options(&brief) {
            for option in &run.options {
                for room in &option.project.rooms {
                    let outline = option.project.room_polygon(room).expect("a closed room");
                    for p in outline {
                        assert!(
                            p.x >= envelope.x0 - 0.05
                                && p.x <= envelope.x1 + 0.05
                                && p.y >= envelope.y0 - 0.05
                                && p.y <= envelope.y1 + 0.05,
                            "{} of {} at ({}, {})",
                            room.name,
                            option.strategy_label,
                            p.x,
                            p.y
                        );
                    }
                }
            }
        }

        // Setbacks that leave nothing are refused before any layout.
        brief.side_setback_m = 4.5;
        let refusal = generate_options(&brief).expect_err("no buildable area");
        assert!(refusal.contains("não deixam área edificável"), "{refusal}");
        brief.side_setback_m = -1.0;
        assert!(generate_options(&brief).is_err());
    }

    #[test]
    fn an_option_whose_room_cannot_be_created_is_discarded_not_scored() {
        let brief = GenerativeBrief::default_residential();
        let room = |name: &str, x0: f64, y0: f64, x1: f64, y1: f64| PlacedRect {
            brief: RoomBrief {
                name: name.to_owned(),
                target_area_m2: 10.0,
                min_width_m: 2.0,
                needs_window: true,
                zone: RoomZone::Social,
            },
            x0,
            y0,
            x1,
            y1,
        };
        let fine = [room("Sala", 1.5, 4.0, 5.5, 8.0)];
        assert!(
            build_and_score_option(&brief, LayoutStrategy::CompactDoubleBand, 7, &fine).is_ok()
        );
        // A 30 cm deep room cannot be created; its centre used to feed the
        // adjacency score and its edges the structural axes all the same.
        let broken = [
            room("Sala", 1.5, 4.0, 5.5, 8.0),
            room("Cozinha", 5.5, 4.0, 8.5, 4.3),
        ];
        let reason = build_and_score_option(&brief, LayoutStrategy::CompactDoubleBand, 7, &broken)
            .expect_err("Cozinha cannot be created");
        assert!(reason.contains("Cozinha"), "{reason}");
        assert!(reason.contains("descartada"), "{reason}");
    }

    #[test]
    fn a_layout_that_drops_a_requested_room_is_left_out() {
        let mut brief = GenerativeBrief::default_residential();
        brief.lot_depth_m = 12.0;
        brief.front_setback_m = 2.0;
        brief.rear_setback_m = 1.0;
        for name in ["Quarto 2", "Quarto 3"] {
            brief.rooms.push(RoomBrief {
                name: name.to_owned(),
                target_area_m2: 12.0,
                min_width_m: 2.8,
                needs_window: true,
                zone: RoomZone::Private,
            });
        }
        // The linear layout stacks the private wing in 9 m of depth and
        // used to skip the bedrooms that did not fit.
        let reason = synthesize_rects(&brief, LayoutStrategy::LinearSplitWing, &mut SplitMix64(1))
            .expect_err("the private wing is deeper than the lot");
        assert!(reason.contains("faltariam"), "{reason}");
        assert!(reason.contains("Quarto 3"), "{reason}");

        // Every option offered has every requested room.
        if let Ok(run) = generate_options(&brief) {
            for option in &run.options {
                assert_eq!(
                    option.project.rooms.len(),
                    brief.rooms.len(),
                    "{}",
                    option.strategy_label
                );
            }
        }
    }
}
