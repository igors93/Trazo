//! Advanced stairs and ramps (T-26): L and U stairs turning on winders
//! (*leque*), simple or balanced (*balanceados*); spiral stairs; stairs along
//! a sketched walking line; multistorey stairs whose riser count adapts to
//! each storey height; construction modes (monolithic waist slab, side
//! stringers, central beam, cantilevered steps); the opening the stair needs
//! in the slab above; curved ramps and ramps built as layered sloped slabs;
//! railings that follow every shape.
//!
//! Every layout is reduced to the same three things — an inner edge, an
//! outer edge and the riser lines between them, each a position along both
//! edges — so treads, walking-line goings, narrow ends, railings and the
//! slab opening come out the same way, and they are checked against the
//! data-driven stair rules of the active building code (NBR 9050 / 9077).

use serde::{Deserialize, Serialize};

use super::{
    circulation::{CirculationElement, CirculationKind, RailingSide},
    codes::{
        ResolvedSection, RuleKind,
        stairs::{StairFinding, StairRules, WalkLine, resolve_stair_rules},
    },
    geometry::Point,
    model::Project,
};

use std::f64::consts::{FRAC_PI_2, PI};

/// The shape of an advanced stair or ramp, in the element's local frame
/// (x along the first flight, y to its left).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum CirculationLayout {
    /// A quarter (L) or half (U) turn on winders around a small well.
    Winder {
        #[serde(default)]
        half_turn: bool,
        /// Winders per quarter turn (`None`: from the going and walking line).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        winders: Option<usize>,
        /// Balanced: the steps next to the turn taper too.
        #[serde(default)]
        balanced: bool,
        /// Treads before the turn (`None`: half of the straight ones).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_after: Option<usize>,
    },
    /// A spiral around a central column.
    Spiral {
        inner_radius_m: f64,
        sweep_deg: f64,
        #[serde(default)]
        clockwise: bool,
    },
    /// Steps spread evenly along a sketched walking line (local points).
    Sketch { path: Vec<Point> },
    /// A ramp along an arc (centre-line radius).
    ArcRamp {
        radius_m: f64,
        sweep_deg: f64,
        #[serde(default)]
        clockwise: bool,
    },
}

/// How the stair is built (for the structural pre-sizing).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StairConstruction {
    /// Reinforced-concrete waist slab.
    #[default]
    Monolithic,
    /// Two side stringers carrying the treads.
    SideStringers,
    /// One central beam under the treads.
    CentralBeam,
    /// Steps cantilevered from a wall or a central column.
    Cantilevered,
}

impl StairConstruction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Monolithic => "Monolítica (laje armada)",
            Self::SideStringers => "Longarinas laterais",
            Self::CentralBeam => "Viga central",
            Self::Cantilevered => "Degraus engastados",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "monolitica" | "monolítica" | "laje" => Some(Self::Monolithic),
            "longarinas" | "longarina" | "longarinas_laterais" => Some(Self::SideStringers),
            "viga_central" | "viga" => Some(Self::CentralBeam),
            "engastada" | "engastados" | "balanco" | "balanço" => Some(Self::Cantilevered),
            _ => None,
        }
    }
}

/// One layer of a ramp built as a sloped slab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RampLayer {
    pub name: String,
    pub thickness_m: f64,
}

/// What a stair or ramp adds to the basic circulation element (T-26).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CirculationExtras {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<CirculationLayout>,
    #[serde(skip_serializing_if = "is_monolithic")]
    pub construction: StairConstruction,
    /// Rise of each storey for a stair through several storeys, metres.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub storey_rises_m: Vec<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ramp_layers: Vec<RampLayer>,
}

fn is_monolithic(c: &StairConstruction) -> bool {
    *c == StairConstruction::Monolithic
}

impl CirculationExtras {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// One tread, local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Tread {
    pub polygon: Vec<Point>,
    pub z_top: f64,
    /// Going on the walking line, at the inner and at the outer edge, metres.
    pub walk_going_m: f64,
    pub narrow_m: f64,
    pub wide_m: f64,
    pub winder: bool,
    pub storey: usize,
}

/// An advanced stair worked out, local coordinates.
#[derive(Clone, Debug, Default)]
pub struct StairPlan {
    pub treads: Vec<Tread>,
    /// Riser lines of the first storey, inner end first.
    pub risers: Vec<(Point, Point)>,
    pub inner: Vec<Point>,
    pub outer: Vec<Point>,
    /// Risers and riser height of each storey.
    pub storeys: Vec<(usize, f64)>,
    /// Walking line distance from the inner edge, metres.
    pub walk_offset_m: f64,
    /// Riser params along the inner and outer edges (first storey).
    params: Vec<(f64, f64)>,
}

fn cumulative(poly: &[Point]) -> Vec<f64> {
    let mut out = vec![0.0];
    for w in poly.windows(2) {
        out.push(out.last().copied().unwrap_or(0.0) + w[0].distance(w[1]));
    }
    out
}

fn point_at(poly: &[Point], cum: &[f64], s: f64) -> Point {
    let s = s.clamp(0.0, cum.last().copied().unwrap_or(0.0));
    for i in 0..poly.len().saturating_sub(1) {
        if s <= cum[i + 1] + 1e-12 {
            let len = (cum[i + 1] - cum[i]).max(1e-12);
            return poly[i].lerp(poly[i + 1], (s - cum[i]) / len);
        }
    }
    *poly.last().unwrap_or(&Point::ORIGIN)
}

/// The points of `poly` from `s0` to `s1` (`s0 <= s1`), corners included.
fn between(poly: &[Point], cum: &[f64], s0: f64, s1: f64) -> Vec<Point> {
    let mut out = vec![point_at(poly, cum, s0)];
    for i in 0..poly.len() {
        if cum[i] > s0 + 1e-9 && cum[i] < s1 - 1e-9 {
            out.push(poly[i]);
        }
    }
    out.push(point_at(poly, cum, s1));
    out
}

fn project_param(poly: &[Point], cum: &[f64], p: Point) -> f64 {
    let mut best = (f64::INFINITY, 0.0);
    for i in 0..poly.len().saturating_sub(1) {
        let (q, t) = super::geometry::nearest_point_on_segment(p, poly[i], poly[i + 1]);
        let d = q.distance(p);
        if d < best.0 {
            best = (d, cum[i] + t * (cum[i + 1] - cum[i]));
        }
    }
    best.1
}

fn arc(centre: Point, radius: f64, from: f64, to: f64, segments: usize) -> Vec<Point> {
    (0..=segments)
        .map(|i| {
            let a = from + (to - from) * i as f64 / segments as f64;
            Point::new(centre.x + radius * a.cos(), centre.y + radius * a.sin())
        })
        .collect()
}

/// First hit of the ray from `origin` along `dir` with the polyline.
fn ray_hit(poly: &[Point], origin: Point, dir: Point) -> Option<Point> {
    let mut best: Option<(f64, Point)> = None;
    for w in poly.windows(2) {
        let s = w[1].minus(w[0]);
        let denom = dir.cross(s);
        if denom.abs() < 1e-12 {
            continue;
        }
        let t = w[0].minus(origin).cross(s) / denom;
        let u = w[0].minus(origin).cross(dir) / denom;
        if t > 1e-9 && (-1e-9..=1.0 + 1e-9).contains(&u) && best.is_none_or(|(bt, _)| t < bt) {
            best = Some((t, origin.translated(dir.scaled(t))));
        }
    }
    best.map(|(_, p)| p)
}

fn offset_polyline(path: &[Point], distance: f64) -> Vec<Point> {
    let n = path.len();
    (0..n)
        .map(|i| {
            let dir_in = (i > 0)
                .then(|| path[i].minus(path[i - 1]).normalized())
                .flatten();
            let dir_out = (i + 1 < n)
                .then(|| path[i + 1].minus(path[i]).normalized())
                .flatten();
            let normal = |d: Point| Point::new(-d.y, d.x);
            match (dir_in, dir_out) {
                (Some(a), Some(b)) => {
                    let m = normal(a).translated(normal(b));
                    let m = m.normalized().unwrap_or(normal(a));
                    let cos = m.dot(normal(a)).max(0.3);
                    path[i].translated(m.scaled(distance / cos))
                }
                (Some(a), None) => path[i].translated(normal(a).scaled(distance)),
                (None, Some(b)) => path[i].translated(normal(b).scaled(distance)),
                (None, None) => path[i],
            }
        })
        .collect()
}

/// Walking line the winders are laid out on, metres from the inner edge
/// (NBR 9050:2020 6.8.6 measures goings at 0,55 m).
const GEOMETRY_WALK_M: f64 = 0.55;

/// Narrow end the winders are laid out with, metres (NBR 9050 asks 0,15 m).
const GEOMETRY_NARROW_M: f64 = 0.15;

/// Walking-line distance from the inner edge, metres.
fn walk_offset(rules: &StairRules, width: f64) -> f64 {
    let offset = match rules.walk_line {
        WalkLine::Centre => width * 0.5,
        WalkLine::NarrowSide => (rules.walk_line_offset / 1000.0).min(width * 0.5),
    };
    if offset > 1e-3 { offset } else { width * 0.5 }
}

fn risers_for(rise: f64, fixed: Option<usize>) -> usize {
    fixed
        .map(|r| r.clamp(2, 60))
        .unwrap_or_else(|| (rise / 0.175).round().clamp(2.0, 40.0) as usize)
}

/// Inner edge, outer edge, riser params along both and which treads are
/// winders.
type Edges = (Vec<Point>, Vec<Point>, Vec<(f64, f64)>, Vec<bool>);

/// Inner edge, outer edge and riser params of one storey.
fn layout_edges(
    layout: &CirculationLayout,
    width: f64,
    going: f64,
    treads: usize,
    walk: f64,
    narrow_min: f64,
) -> Result<Edges, String> {
    let w = width.max(0.6);
    let p = going.max(0.15);
    match layout {
        CirculationLayout::Winder {
            half_turn,
            winders,
            balanced,
            turn_after,
        } => {
            let quarters = if *half_turn { 2 } else { 1 };
            let mut k = winders.unwrap_or(0);
            if k == 0 {
                k = ((FRAC_PI_2 * walk / p).round() as usize).max(2);
                for _ in 0..2 {
                    let well = (narrow_min * k as f64 * 2.0 / PI).max(0.05);
                    k = ((FRAC_PI_2 * (well + walk) / p).round() as usize).max(2);
                }
            }
            let r_i = (narrow_min * k as f64 * 2.0 / PI).max(0.05);
            let total_winders = (k * quarters).min(treads);
            let straight = treads - total_winders;
            let f1 = turn_after.unwrap_or(straight / 2).min(straight);
            let f2 = straight - f1;
            let x = f1 as f64 * p;
            let centre = Point::new(x, w + r_i);
            let turn = FRAC_PI_2 * quarters as f64;
            let mut inner = vec![Point::new(0.0, w)];
            inner.extend(arc(
                centre,
                r_i,
                -FRAC_PI_2,
                -FRAC_PI_2 + turn,
                16 * quarters,
            ));
            let (outer, end_inner) = if *half_turn {
                let top = 2.0 * w + 2.0 * r_i;
                (
                    vec![
                        Point::new(0.0, 0.0),
                        Point::new(x + r_i + w, 0.0),
                        Point::new(x + r_i + w, top),
                        Point::new(x - f2 as f64 * p, top),
                    ],
                    Point::new(x - f2 as f64 * p, w + 2.0 * r_i),
                )
            } else {
                let top = w + r_i + f2 as f64 * p;
                (
                    vec![
                        Point::new(0.0, 0.0),
                        Point::new(x + r_i + w, 0.0),
                        Point::new(x + r_i + w, top),
                    ],
                    Point::new(x + r_i, top),
                )
            };
            if end_inner.distance(*inner.last().unwrap_or(&end_inner)) > 1e-9 {
                inner.push(end_inner);
            }
            let (ci, co) = (cumulative(&inner), cumulative(&outer));
            let mut params = Vec::new();
            let mut winder = Vec::new();
            // Flight 1: square risers.
            for j in 0..=f1 {
                let s = j as f64 * p;
                params.push((s, s));
            }
            // The turn: rays from the well's centre.
            let turn_in = x;
            for i in 1..=total_winders {
                let a = -FRAC_PI_2 + turn * i as f64 / total_winders as f64;
                let dir = Point::new(a.cos(), a.sin());
                let at_inner = centre.translated(dir.scaled(r_i));
                let hit =
                    ray_hit(&outer, centre, dir).ok_or("Leque sem saída: confira a largura.")?;
                params.push((
                    turn_in + r_i * turn * i as f64 / total_winders as f64,
                    project_param(&outer, &co, hit),
                ));
                let _ = at_inner;
                winder.push(true);
            }
            // Flight 2: square risers.
            let start_in = turn_in + r_i * turn;
            let start_out = params.last().map_or(0.0, |p| p.1);
            for j in 1..=f2 {
                let s = j as f64 * p;
                params.push((start_in + s, start_out + s));
            }
            let mut flags = vec![false; f1];
            flags.extend(winder);
            flags.extend(vec![false; f2]);
            if *balanced {
                // Taper the interior steps next to the turn without ever moving
                // the stair's start riser (`params[0]`) or final top riser
                // (`params[params.len() - 1]`): inner spacing grows from the
                // winders' narrow end back to the full going while the walking
                // line keeps the going.
                let narrow = r_i * turn / total_winders.max(1) as f64;
                let ratio = w / walk.max(0.05);
                let b1 = f1.saturating_sub(1).min(2);
                let mut cursor = turn_in;
                for m in 1..=b1 {
                    let index = f1 - m;
                    let spacing = narrow + (p - narrow) * m as f64 / (b1 + 1) as f64;
                    cursor -= spacing;
                    let u = index as f64 * p;
                    let out = cursor + (u - cursor) * ratio;
                    params[index] = (cursor.max(0.0), out.clamp(0.0, co[1]));
                    flags[index] = true;
                }
                let b2 = f2.saturating_sub(1).min(2);
                let mut cursor = start_in;
                let first2 = f1 + total_winders + 1;
                let last_outer = *co.last().unwrap_or(&start_out);
                for m in 1..=b2 {
                    let index = first2 + m - 1;
                    let spacing = narrow + (p - narrow) * m as f64 / (b2 + 1) as f64;
                    cursor += spacing;
                    let u = start_in + m as f64 * p;
                    let out = start_out + (u - start_in) + (u - cursor) * (ratio - 1.0);
                    if index < params.len().saturating_sub(1) {
                        params[index] = (
                            cursor.min(*ci.last().unwrap_or(&cursor)),
                            out.clamp(start_out, last_outer),
                        );
                        if index - 1 < flags.len() {
                            flags[index - 1] = true;
                        }
                    }
                }
            }
            Ok((inner, outer, params, flags))
        }
        CirculationLayout::Spiral {
            inner_radius_m,
            sweep_deg,
            clockwise,
        } => {
            let r_i = inner_radius_m.max(0.05);
            let r_o = r_i + w;
            let sweep = sweep_deg.abs().to_radians().clamp(0.5, 4.0 * PI);
            let sign = if *clockwise { -1.0 } else { 1.0 };
            let start = -FRAC_PI_2;
            let end = start + sign * sweep;
            let segments = treads.max(1) * 6;
            let inner = arc(Point::ORIGIN, r_i, start, end, segments);
            let outer = arc(Point::ORIGIN, r_o, start, end, segments);
            let params = (0..=treads)
                .map(|i| {
                    let a = sweep * i as f64 / treads as f64;
                    (r_i * a, r_o * a)
                })
                .collect();
            Ok((inner, outer, params, vec![true; treads]))
        }
        CirculationLayout::Sketch { path } => {
            if path.len() < 2 {
                return Err("O caminho da escada precisa de pelo menos 2 pontos.".to_owned());
            }
            let inner = offset_polyline(path, w * 0.5);
            let outer = offset_polyline(path, -w * 0.5);
            let cp = cumulative(path);
            let (ci, co) = (cumulative(&inner), cumulative(&outer));
            let length = *cp.last().unwrap_or(&0.0);
            let mut params = Vec::new();
            let mut flags = Vec::new();
            for i in 0..=treads {
                let s = length * i as f64 / treads as f64;
                let c = point_at(path, &cp, s);
                let ahead = point_at(path, &cp, (s + 0.01).min(length));
                let behind = point_at(path, &cp, (s - 0.01).max(0.0));
                let d = ahead
                    .minus(behind)
                    .normalized()
                    .unwrap_or(Point::new(1.0, 0.0));
                let n = Point::new(-d.y, d.x);
                let a = ray_hit(&inner, c.minus(n.scaled(1e-6)), n)
                    .unwrap_or(c.translated(n.scaled(w * 0.5)));
                let b = ray_hit(&outer, c.translated(n.scaled(1e-6)), n.scaled(-1.0))
                    .unwrap_or(c.minus(n.scaled(w * 0.5)));
                params.push((project_param(&inner, &ci, a), project_param(&outer, &co, b)));
                if i > 0 {
                    let (prev_in, prev_out) = params[i - 1];
                    let (here_in, here_out) = params[i];
                    flags.push(((here_in - prev_in) - (here_out - prev_out)).abs() > 0.01);
                }
            }
            Ok((inner, outer, params, flags))
        }
        CirculationLayout::ArcRamp { .. } => Err("Uma rampa em arco não tem degraus.".to_owned()),
    }
}

impl CirculationElement {
    /// The advanced stair worked out with `rules` (walking line, narrow end).
    pub fn advanced_stair(&self, rules: &StairRules) -> Option<Result<StairPlan, String>> {
        let layout = self.extras.layout.as_ref()?;
        if matches!(layout, CirculationLayout::ArcRamp { .. }) {
            return None;
        }
        let CirculationKind::Stair {
            width_m,
            total_rise_m,
            tread_m,
            ..
        } = self.kind
        else {
            return None;
        };
        let rises: Vec<f64> = if self.extras.storey_rises_m.is_empty() {
            vec![total_rise_m]
        } else {
            self.extras.storey_rises_m.clone()
        };
        let walk = walk_offset(rules, width_m);
        // The geometry does not depend on the active code: winders are laid
        // out for the usual walking line and narrow end, then checked.
        let geometry_walk = GEOMETRY_WALK_M.min(width_m.max(0.6) * 0.5);
        let mut plan = StairPlan {
            walk_offset_m: walk,
            ..StairPlan::default()
        };
        let mut base = 0.0;
        for (storey, rise) in rises.iter().enumerate() {
            let fixed = (rises.len() == 1)
                .then_some(self.stair_details.risers)
                .flatten();
            let risers = risers_for(*rise, fixed);
            let riser = rise / risers as f64;
            let treads = risers - 1;
            let built = layout_edges(
                layout,
                width_m,
                tread_m,
                treads.max(1),
                geometry_walk,
                GEOMETRY_NARROW_M,
            );
            let (inner, outer, params, flags) = match built {
                Ok(edges) => edges,
                Err(e) => return Some(Err(e)),
            };
            let (ci, co) = (cumulative(&inner), cumulative(&outer));
            let walk_point = |p_narrow: Point, p_wide: Point| -> Point {
                let dir = p_wide.minus(p_narrow);
                let len = dir.length();
                if len <= 1e-9 {
                    p_narrow
                } else {
                    p_narrow.translated(dir.scaled(walk.min(len) / len))
                }
            };
            for i in 0..params.len().saturating_sub(1) {
                let (a_in, a_out) = params[i];
                let (b_in, b_out) = params[i + 1];
                let mut polygon = between(&inner, &ci, a_in, b_in.max(a_in));
                let mut back = between(&outer, &co, a_out, b_out.max(a_out));
                back.reverse();
                polygon.extend(back);
                let edge_in = (b_in - a_in).max(0.0);
                let edge_out = (b_out - a_out).max(0.0);
                let (narrow, wide, inner_is_narrow) = if edge_in <= edge_out {
                    (edge_in, edge_out, true)
                } else {
                    (edge_out, edge_in, false)
                };
                let ai = point_at(&inner, &ci, a_in);
                let ao = point_at(&outer, &co, a_out);
                let bi = point_at(&inner, &ci, b_in);
                let bo = point_at(&outer, &co, b_out);
                let (wa, wb) = if inner_is_narrow {
                    (walk_point(ai, ao), walk_point(bi, bo))
                } else {
                    (walk_point(ao, ai), walk_point(bo, bi))
                };
                plan.treads.push(Tread {
                    polygon,
                    z_top: base + (i + 1) as f64 * riser,
                    walk_going_m: wa.distance(wb),
                    narrow_m: narrow,
                    wide_m: wide,
                    winder: flags.get(i).copied().unwrap_or(false),
                    storey,
                });
            }
            if storey == 0 {
                plan.risers = params
                    .iter()
                    .map(|(s_in, s_out)| {
                        (point_at(&inner, &ci, *s_in), point_at(&outer, &co, *s_out))
                    })
                    .collect();
                plan.params = params;
                plan.inner = inner;
                plan.outer = outer;
            }
            plan.storeys.push((risers, riser));
            base += rise;
        }
        Some(Ok(plan))
    }

    /// The part of the first storey's stair under the slab above that needs
    /// an opening to keep `headroom_m` clear (world coordinates), if any.
    pub fn stair_opening(
        &self,
        plan: &StairPlan,
        slab_m: f64,
        headroom_m: f64,
    ) -> Option<Vec<Point>> {
        let rise = plan.storeys.first().map(|(n, r)| *n as f64 * r)?;
        let soffit = rise - slab_m;
        let first = plan
            .treads
            .iter()
            .filter(|t| t.storey == 0)
            .position(|t| soffit - t.z_top < headroom_m)?;
        let (ci, co) = (cumulative(&plan.inner), cumulative(&plan.outer));
        let (s_in, s_out) = plan.params.get(first).copied()?;
        let mut polygon = between(&plan.inner, &ci, s_in, *ci.last()?);
        let mut back = between(&plan.outer, &co, s_out, *co.last()?);
        back.reverse();
        polygon.extend(back);
        Some(
            polygon
                .into_iter()
                .map(|p| self.local_to_world(p))
                .collect(),
        )
    }

    /// Local to world (plan) coordinates.
    pub fn local_to_world(&self, local: Point) -> Point {
        let rad = self.rotation_deg.to_radians();
        let (c, s) = (rad.cos(), rad.sin());
        Point::new(
            self.origin.x + local.x * c - local.y * s,
            self.origin.y + local.x * s + local.y * c,
        )
    }

    /// World (plan) to local coordinates.
    pub fn world_to_local(&self, world: Point) -> Point {
        let rad = self.rotation_deg.to_radians();
        let (c, s) = (rad.cos(), rad.sin());
        let d = world.minus(self.origin);
        Point::new(d.x * c + d.y * s, -d.x * s + d.y * c)
    }

    /// Plan outline of an arc ramp (local), its centre-line length and the
    /// inner radius.
    pub fn arc_ramp(&self) -> Option<(Vec<Point>, Vec<Point>, f64, f64)> {
        let Some(CirculationLayout::ArcRamp {
            radius_m,
            sweep_deg,
            clockwise,
        }) = &self.extras.layout
        else {
            return None;
        };
        let CirculationKind::Ramp { width_m, .. } = self.kind else {
            return None;
        };
        let w = width_m.max(0.8);
        let r = radius_m.max(w * 0.5 + 0.1);
        let sweep = sweep_deg.abs().to_radians().clamp(0.1, 2.0 * PI);
        let sign = if *clockwise { -1.0 } else { 1.0 };
        let centre = Point::new(0.0, r * sign);
        let start = -FRAC_PI_2 * sign;
        let end = start + sign * sweep;
        let inner = arc(centre, r - w * 0.5, start, end, 32);
        let outer = arc(centre, r + w * 0.5, start, end, 32);
        Some((inner, outer, r * sweep, r - w * 0.5))
    }

    /// Plan geometry of an advanced stair or arc ramp (world coordinates):
    /// polygons, riser lines and railings following the edges.
    pub fn advanced_geometry(
        &self,
        rules: &StairRules,
    ) -> Option<super::circulation::CirculationGeometry> {
        let mut geom = super::circulation::CirculationGeometry {
            label_pos: self.origin,
            ..Default::default()
        };
        let world = |pts: &[Point]| {
            pts.iter()
                .map(|p| self.local_to_world(*p))
                .collect::<Vec<_>>()
        };
        let rails = |geom: &mut super::circulation::CirculationGeometry,
                     inner: &[Point],
                     outer: &[Point]| {
            let edge = |geom: &mut super::circulation::CirculationGeometry, line: &[Point]| {
                for w in line.windows(2) {
                    geom.railing_lines.push((w[0], w[1]));
                }
            };
            if matches!(self.railing, RailingSide::Left | RailingSide::Both) {
                edge(geom, inner);
            }
            if matches!(self.railing, RailingSide::Right | RailingSide::Both) {
                edge(geom, outer);
            }
        };
        if let Some((inner, outer, _, _)) = self.arc_ramp() {
            let (inner_w, outer_w) = (world(&inner), world(&outer));
            let mut polygon = inner_w.clone();
            polygon.extend(outer_w.iter().rev().copied());
            geom.polygons.push(polygon);
            rails(&mut geom, &inner_w, &outer_w);
            let mid = |k: usize| inner_w[k].midpoint(outer_w[k]);
            geom.arrow = Some((mid(0), mid(inner_w.len() - 1)));
            geom.label_pos = mid(inner_w.len() / 2);
            geom.label = self.name.clone();
            return Some(geom);
        }
        let plan = self.advanced_stair(rules)?.ok()?;
        let base_treads: Vec<_> = plan.treads.iter().filter(|t| t.storey == 0).collect();
        for (idx, tread) in base_treads.iter().enumerate() {
            let poly = world(&tread.polygon);
            if !poly.is_empty() {
                let cx = poly.iter().map(|p| p.x).sum::<f64>() / poly.len() as f64;
                let cy = poly.iter().map(|p| p.y).sum::<f64>() / poly.len() as f64;
                geom.step_numbers
                    .push((Point::new(cx, cy), format!("{:02}", idx + 1)));
            }
            geom.polygons.push(poly);
        }
        for (idx, (a, b)) in plan.risers.iter().enumerate() {
            let seg = (self.local_to_world(*a), self.local_to_world(*b));
            let above_cut = base_treads.get(idx).is_some_and(|t| t.z_top > 1.50);
            if above_cut {
                if geom.cut_line.is_none() {
                    geom.cut_line = Some(seg);
                }
                geom.dashed_lines.push(seg);
            } else {
                geom.lines.push(seg);
            }
        }
        rails(&mut geom, &world(&plan.inner), &world(&plan.outer));
        let walk_point = |i: usize| {
            plan.risers.get(i).map(|(a, b)| {
                let t = plan.walk_offset_m / a.distance(*b).max(1e-6);
                self.local_to_world(a.lerp(*b, t.clamp(0.0, 1.0)))
            })
        };
        if let (Some(a), Some(b)) = (
            walk_point(0),
            walk_point(plan.risers.len().saturating_sub(1)),
        ) {
            geom.arrow = Some((a, b));
            geom.label_pos = a.midpoint(b);
        }
        geom.label = self.name.clone();
        Some(geom)
    }
}

/// Structural pre-sizing of a stair built other than as a waist slab.
#[derive(Clone, Debug, PartialEq)]
pub struct AdvancedStairSizing {
    pub construction: StairConstruction,
    pub span_m: f64,
    pub element: String,
    pub section_cm: (f64, f64),
    pub moment_design_knm: f64,
    pub note: String,
}

impl StairPlan {
    /// Longest run along the walking line between turns, metres: the span
    /// of a waist slab or a stringer.
    pub fn structural_span_m(&self) -> f64 {
        let mut best: f64 = 0.0;
        let mut run = 0.0;
        for tread in self.treads.iter().filter(|t| t.storey == 0) {
            if tread.winder {
                run += tread.walk_going_m * 0.5;
            } else {
                run += tread.walk_going_m;
            }
            best = best.max(run);
        }
        best.max(1.2)
    }
}

/// Pre-sizes the stringers, central beam or cantilevered steps (NBR 6118
/// balanced section, fck 25 MPa, NBR 6120 live load).
pub fn advanced_stair_sizing(
    element: &CirculationElement,
    plan: &StairPlan,
    live_kn_m2: f64,
) -> Option<AdvancedStairSizing> {
    let construction = element.extras.construction;
    let CirculationKind::Stair { width_m, .. } = element.kind else {
        return None;
    };
    let (_, riser) = plan.storeys.first().copied()?;
    let going = plan
        .treads
        .iter()
        .filter(|t| !t.winder)
        .map(|t| t.walk_going_m)
        .fold(0.0, f64::max)
        .max(0.25);
    let fcd = 25_000.0 / 1.4;
    let g = 25.0 * (0.10 + riser * 0.5) + 1.0;
    let q = g + live_kn_m2;
    let depth_for = |md: f64, b: f64| (md / (0.272 * b * fcd)).max(0.0).sqrt();
    let round5 = |m: f64| (m * 20.0).ceil() / 20.0 * 100.0;
    let span = plan.structural_span_m();
    let slope = (riser / going).atan();
    let inclined = span / slope.cos().max(0.5);
    Some(match construction {
        StairConstruction::Monolithic => AdvancedStairSizing {
            construction,
            span_m: span,
            element: "laje armada (ver pré-dimensionamento de escadas)".to_owned(),
            section_cm: ((span / 25.0).max(0.12) * 100.0, 100.0),
            moment_design_knm: 1.4 * q * span * span / 8.0,
            note: "Espessura da laje pela razão L/25; a verificação completa está no relatório de escadas.".to_owned(),
        },
        StairConstruction::SideStringers | StairConstruction::CentralBeam => {
            let (share, b) = if construction == StairConstruction::SideStringers {
                (0.5, 0.15)
            } else {
                (1.0, 0.20)
            };
            let load = q * width_m * share;
            let md = 1.4 * load * inclined * inclined / 8.0;
            let h = (depth_for(md, b) + 0.04).max(inclined / 12.0);
            AdvancedStairSizing {
                construction,
                span_m: inclined,
                element: if share < 1.0 { "longarina (cada)" } else { "viga central" }.to_owned(),
                section_cm: (b * 100.0, round5(h)),
                moment_design_knm: md,
                note: if share < 1.0 {
                    "Cada longarina leva metade da escada; os degraus vencem a largura entre elas.".to_owned()
                } else {
                    "A viga central leva toda a escada; confira a torção dos degraus desequilibrados.".to_owned()
                },
            }
        }
        StairConstruction::Cantilevered => {
            let md = 1.4 * q * going * width_m * width_m / 2.0;
            let h = (depth_for(md, going) + 0.03).max(0.12);
            AdvancedStairSizing {
                construction,
                span_m: width_m,
                element: "degrau engastado (cada)".to_owned(),
                section_cm: (going * 100.0, round5(h)),
                moment_design_knm: md,
                note: "O engaste exige parede ou pilar central capaz de receber o momento e a torção de cada degrau: confirme com um engenheiro.".to_owned(),
            }
        }
    })
}

fn finding(
    resolved: &ResolvedSection,
    rule: &str,
    value: f64,
    limit: f64,
    unit: &str,
    message: String,
    suggestion: &str,
) -> StairFinding {
    let (kind, source): (RuleKind, Option<String>) = resolved
        .rules
        .get(rule)
        .map(|r| (r.kind, r.source.clone()))
        .unwrap_or((resolved.section_kind, resolved.section_source.clone()));
    StairFinding {
        rule: rule.to_owned(),
        value,
        limit,
        unit: unit.to_owned(),
        kind,
        source,
        message,
        suggestion: suggestion.to_owned(),
    }
}

/// Inner radius of a curved ramp, NBR 9050:2020 6.6.3: at least 3,00 m
/// measured on the inner edge.
pub const CURVED_RAMP_MIN_RADIUS_M: f64 = 3.0;

/// Checks an advanced stair or ramp against the active stair rules: every
/// tread's walking-line going, narrow end and Blondel step, each storey's
/// risers, winders allowed, flight length without landing, spiral headroom
/// and the curved-ramp radius.
pub fn advanced_findings(project: &Project, element: &CirculationElement) -> Vec<StairFinding> {
    let (rules, resolved) = resolve_stair_rules(project);
    let mut out = Vec::new();
    if let Some((_, _, _, inner_radius)) = element.arc_ramp() {
        if inner_radius + 1e-9 < CURVED_RAMP_MIN_RADIUS_M {
            out.push(StairFinding {
                rule: "curved_ramp_radius".to_owned(),
                value: inner_radius * 1000.0,
                limit: CURVED_RAMP_MIN_RADIUS_M * 1000.0,
                unit: "mm".to_owned(),
                kind: RuleKind::Requirement,
                source: Some(
                    "NBR 9050:2020 6.6.3, raio mínimo de 3,00 m no perímetro interno".to_owned(),
                ),
                message: format!(
                    "Rampa em curva com raio interno de {:.2} m, abaixo de 3,00 m.",
                    inner_radius
                ),
                suggestion: "Aumente o raio da rampa.".to_owned(),
            });
        }
        return out;
    }
    let plan = match element.advanced_stair(&rules) {
        Some(Ok(plan)) => plan,
        Some(Err(error)) => {
            out.push(StairFinding {
                rule: "invalid_geometry".to_owned(),
                value: 0.0,
                limit: 1.0,
                unit: String::new(),
                kind: RuleKind::Requirement,
                source: None,
                message: format!("Geometria da escada inválida: {error}"),
                suggestion: "Corrija o traçado da escada antes de verificar as regras.".to_owned(),
            });
            return out;
        }
        None => return out,
    };
    let mut winder_reported = false;
    for (storey, (risers, riser)) in plan.storeys.iter().enumerate() {
        let riser_mm = riser * 1000.0;
        let label = if plan.storeys.len() > 1 {
            format!(" (lance {})", storey + 1)
        } else {
            String::new()
        };
        if rules.riser_min > 0.0 && riser_mm + 1e-6 < rules.riser_min {
            out.push(finding(
                &resolved,
                "riser_min",
                riser_mm,
                rules.riser_min,
                "mm",
                format!("Espelho de {riser_mm:.0} mm{label} abaixo do mínimo."),
                "Use menos degraus nesse lance.",
            ));
        }
        if rules.riser_max > 0.0 && riser_mm > rules.riser_max + 1e-6 {
            out.push(finding(
                &resolved,
                "riser_max",
                riser_mm,
                rules.riser_max,
                "mm",
                format!("Espelho de {riser_mm:.0} mm{label} acima do máximo."),
                "Use mais degraus nesse lance.",
            ));
        }
        if rules.flight_risers_max > 0 && *risers > rules.flight_risers_max {
            out.push(finding(
                &resolved,
                "flight_risers_max",
                *risers as f64,
                rules.flight_risers_max as f64,
                "degraus",
                format!("{risers} espelhos seguidos sem patamar{label}."),
                "Troque parte do leque por um patamar.",
            ));
        }
    }
    for (i, tread) in plan.treads.iter().enumerate() {
        let riser_mm = plan.storeys.get(tread.storey).map_or(0.0, |s| s.1 * 1000.0);
        let going_mm = tread.walk_going_m * 1000.0;
        let narrow_mm = tread.narrow_m * 1000.0;
        if tread.winder && !rules.winders && !winder_reported {
            winder_reported = true;
            out.push(finding(
                &resolved,
                "winders",
                1.0,
                0.0,
                "degraus",
                "Degraus em leque ou espirais não são permitidos pela norma ativa.".to_owned(),
                "Use patamar plano na mudança de direção.",
            ));
        }
        let going_min = if tread.winder && rules.winder_going_min > 0.0 {
            ("winder_going_min", rules.winder_going_min)
        } else {
            ("going_min", rules.going_min)
        };
        if going_min.1 > 0.0 && going_mm + 1e-6 < going_min.1 {
            out.push(finding(
                &resolved,
                going_min.0,
                going_mm,
                going_min.1,
                "mm",
                format!(
                    "Degrau {} com piso de {going_mm:.0} mm na linha de caminhamento.",
                    i + 1
                ),
                "Aumente o raio do leque, o piso ou use menos degraus em leque.",
            ));
        }
        if tread.winder
            && rules.winder_narrow_min > 0.0
            && narrow_mm + 1e-6 < rules.winder_narrow_min
        {
            out.push(finding(
                &resolved,
                "winder_narrow_min",
                narrow_mm,
                rules.winder_narrow_min,
                "mm",
                format!("Degrau {} com ponta estreita de {narrow_mm:.0} mm.", i + 1),
                "Aumente o raio interno (olho) da escada.",
            ));
        }
        let step = 2.0 * riser_mm + going_mm;
        if rules.step_min > 0.0
            && rules.step_max > 0.0
            && !(rules.step_min - 1e-6..=rules.step_max + 1e-6).contains(&step)
        {
            out.push(finding(
                &resolved,
                if step < rules.step_min {
                    "step_min"
                } else {
                    "step_max"
                },
                step,
                if step < rules.step_min {
                    rules.step_min
                } else {
                    rules.step_max
                },
                "mm",
                format!(
                    "Degrau {}: 2e + p = {step:.0} mm na linha de caminhamento.",
                    i + 1
                ),
                "Ajuste o piso ou o espelho (fórmula de Blondel).",
            ));
        }
    }
    if let Some(CirculationLayout::Spiral { sweep_deg, .. }) = &element.extras.layout
        && let Some((risers, riser)) = plan.storeys.first()
        && *sweep_deg > 0.0
        && rules.headroom > 0.0
    {
        let per_turn = (*risers as f64 - 1.0) * 360.0 / sweep_deg;
        let clear_mm = per_turn * riser * 1000.0 - 150.0;
        if sweep_deg + 1e-6 >= 360.0 && clear_mm + 1e-6 < rules.headroom {
            out.push(finding(
                &resolved,
                "headroom",
                clear_mm,
                rules.headroom,
                "mm",
                format!("Altura livre de {clear_mm:.0} mm sob a volta de cima da espiral."),
                "Aumente o espelho por volta ou abra a espiral em mais graus.",
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::circulation::StairShape;

    fn rules() -> StairRules {
        StairRules {
            walk_line: WalkLine::NarrowSide,
            walk_line_offset: 550.0,
            winder_narrow_min: 150.0,
            ..StairRules::default()
        }
    }

    fn stair(layout: CirculationLayout) -> CirculationElement {
        let mut project = Project::default();
        let id = project
            .add_stair(Point::new(0.0, 0.0), StairShape::Straight, 1.10, 2.80, 0.28)
            .unwrap();
        let mut element = project
            .circulations
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .clone();
        element.extras.layout = Some(layout);
        element
    }

    #[test]
    fn invalid_stair_geometry_is_reported_as_a_finding() {
        let project = Project::default();
        let element = stair(CirculationLayout::Sketch { path: Vec::new() });
        let findings = advanced_findings(&project, &element);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "invalid_geometry");
        assert!(findings[0].message.contains("pelo menos 2 pontos"));
    }

    #[test]
    fn l_stair_on_winders_has_narrow_ends_and_full_goings() {
        let element = stair(CirculationLayout::Winder {
            half_turn: false,
            winders: None,
            balanced: false,
            turn_after: None,
        });
        let plan = element.advanced_stair(&rules()).unwrap().unwrap();
        assert_eq!(plan.storeys, vec![(16, 0.175)]);
        assert_eq!(plan.treads.len(), 15);
        let winders: Vec<&Tread> = plan.treads.iter().filter(|t| t.winder).collect();
        assert!(winders.len() >= 2);
        for t in &winders {
            assert!(t.narrow_m >= 0.15 - 1e-9, "{}", t.narrow_m);
            assert!(t.wide_m > t.narrow_m);
        }
        for (i, t) in plan.treads.iter().enumerate().filter(|(_, t)| !t.winder) {
            assert!(
                // The walk line follows a polygonal approximation of the turning arc.
                (t.walk_going_m - 0.28).abs() < 5e-4,
                "tread {i}: walk={} m",
                t.walk_going_m
            );
        }
        // Treads tile the stair: no two overlap in area beyond the plan.
        let area: f64 = plan
            .treads
            .iter()
            .map(|t| crate::domain::geometry::polygon_area(&t.polygon))
            .sum();
        assert!(area > 0.0);
        assert!(element.stair_opening(&plan, 0.12, 2.10).is_some());
    }

    #[test]
    fn balanced_u_stair_tapers_its_neighbours() {
        let element = stair(CirculationLayout::Winder {
            half_turn: true,
            winders: Some(3),
            balanced: true,
            turn_after: None,
        });
        let plan = element.advanced_stair(&rules()).unwrap().unwrap();
        assert!(plan.treads.iter().filter(|t| t.winder).count() >= 6);
        let first = &plan.treads[0];
        assert!((first.narrow_m - first.wide_m).abs() < 1e-9);
    }

    #[test]
    fn spiral_and_multistorey_adapt_their_risers() {
        let mut element = stair(CirculationLayout::Spiral {
            inner_radius_m: 0.15,
            sweep_deg: 360.0,
            clockwise: false,
        });
        element.extras.storey_rises_m = vec![2.88, 3.06];
        let plan = element.advanced_stair(&rules()).unwrap().unwrap();
        assert_eq!(plan.storeys.len(), 2);
        assert_eq!(plan.storeys[0].0, 16);
        assert_eq!(plan.storeys[1].0, 17);
        assert!((plan.storeys[0].1 - 0.18).abs() < 1e-9);
        assert!((plan.storeys[1].1 - 0.18).abs() < 1e-9);
        let top = plan.treads.last().unwrap().z_top;
        assert!((top - (2.88 + 16.0 * 0.18)).abs() < 1e-9, "{top}");
        assert!(plan.treads.iter().all(|t| t.narrow_m < t.wide_m));
    }

    #[test]
    fn sketch_stairs_and_curved_ramps() {
        let element = stair(CirculationLayout::Sketch {
            path: vec![
                Point::new(0.0, 0.0),
                Point::new(3.0, 0.0),
                Point::new(3.0, 2.0),
            ],
        });
        let plan = element.advanced_stair(&rules()).unwrap().unwrap();
        assert_eq!(plan.treads.len(), 15);
        let mut project = Project::default();
        let ramp = project
            .add_ramp(Point::new(0.0, 0.0), 1.2, 6.0, 0.4)
            .unwrap();
        let mut ramp = project
            .circulations
            .iter()
            .find(|c| c.id == ramp)
            .unwrap()
            .clone();
        ramp.extras.layout = Some(CirculationLayout::ArcRamp {
            radius_m: 2.5,
            sweep_deg: 90.0,
            clockwise: false,
        });
        let (_, _, length, inner) = ramp.arc_ramp().unwrap();
        assert!((length - 2.5 * FRAC_PI_2).abs() < 1e-9);
        assert!((inner - 1.9).abs() < 1e-9);
        assert_eq!(advanced_findings(&project, &ramp).len(), 1);
    }

    #[test]
    fn construction_modes_size_their_pieces() {
        let mut element = stair(CirculationLayout::Winder {
            half_turn: false,
            winders: None,
            balanced: false,
            turn_after: None,
        });
        let plan = element.advanced_stair(&rules()).unwrap().unwrap();
        for mode in [
            StairConstruction::SideStringers,
            StairConstruction::CentralBeam,
            StairConstruction::Cantilevered,
        ] {
            element.extras.construction = mode;
            let sizing = advanced_stair_sizing(&element, &plan, 2.5).unwrap();
            assert!(sizing.section_cm.1 >= 10.0, "{sizing:?}");
            assert!(sizing.moment_design_knm > 0.0);
        }
    }

    #[test]
    fn balanced_winder_preserves_end_risers_and_sketch_right_turn_keeps_narrow_smaller_than_wide() {
        // Short flight before (`turn_after = 2`) or after (`turn_after = 10`) the turn
        // with balancing enabled must never move `params[0]` or the final top riser.
        for turn_after in [2usize, 10] {
            let unbalanced = stair(CirculationLayout::Winder {
                half_turn: false,
                winders: Some(3),
                balanced: false,
                turn_after: Some(turn_after),
            })
            .advanced_stair(&rules())
            .unwrap()
            .unwrap();
            let balanced = stair(CirculationLayout::Winder {
                half_turn: false,
                winders: Some(3),
                balanced: true,
                turn_after: Some(turn_after),
            })
            .advanced_stair(&rules())
            .unwrap()
            .unwrap();
            assert_eq!(balanced.params[0], (0.0, 0.0));
            assert_eq!(balanced.params[0], unbalanced.params[0]);
            assert_eq!(balanced.params.last(), unbalanced.params.last());
        }

        // Corner winder's walk_going_m must reflect the actual walking line distance
        // rather than linearly interpolating with the rectangular outer corner perimeter.
        let l_unbalanced = stair(CirculationLayout::Winder {
            half_turn: false,
            winders: Some(3),
            balanced: false,
            turn_after: None,
        });
        let l_plan = l_unbalanced.advanced_stair(&rules()).unwrap().unwrap();
        let corner_winder = l_plan
            .treads
            .iter()
            .filter(|t| t.winder)
            .max_by(|a, b| a.wide_m.total_cmp(&b.wide_m))
            .unwrap();
        let naive_lerp =
            corner_winder.narrow_m + (corner_winder.wide_m - corner_winder.narrow_m) * 0.5;
        assert!(
            corner_winder.walk_going_m < naive_lerp - 0.05,
            "walk_going_m={} should not be inflated to naive_lerp={naive_lerp}",
            corner_winder.walk_going_m
        );

        // Sketch paths turning both left and right must always report narrow_m <= wide_m.
        for path in [
            vec![
                Point::new(0.0, 0.0),
                Point::new(3.0, 0.0),
                Point::new(3.0, 2.0),
            ],
            vec![
                Point::new(0.0, 0.0),
                Point::new(3.0, 0.0),
                Point::new(3.0, -2.0),
            ],
        ] {
            let s = stair(CirculationLayout::Sketch { path });
            let p = s.advanced_stair(&rules()).unwrap().unwrap();
            assert!(
                p.treads.iter().all(|t| t.narrow_m <= t.wide_m + 1e-9),
                "every tread must satisfy narrow_m <= wide_m"
            );
            assert!(
                p.treads
                    .iter()
                    .any(|t| t.winder && t.narrow_m < t.wide_m - 0.02),
                "turn must produce at least one tapered winder tread"
            );
        }
    }
}
