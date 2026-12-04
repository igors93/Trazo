//! Exact concrete volume, formwork area, and steel-to-concrete ratio (`kg/m³`) deductions.
//!
//! Eliminates double counting at beam-column, beam-slab, and column-slab intersections as
//! well as subtracting shaft cutouts from slabs, while excluding structural steel members and
//! framed timber/LSF floors automatically.

use serde::{Deserialize, Serialize};

use crate::domain::fixtures::Fixture;
use crate::domain::geometry::{Point, line_intersection, polygon_area};
use crate::domain::model::Project;
use crate::domain::structure::StructureReport;

use super::model3d::RebarBar3D;
use super::{ReinforcementReport, bar_mass_kg_m};

const TOL: f64 = 1e-4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructuralElementTakeoff {
    pub host_id: u64,
    pub label: String,
    pub category: String,
    pub gross_concrete_m3: f64,
    pub deduction_m3: f64,
    pub net_concrete_m3: f64,
    pub gross_formwork_m2: f64,
    pub formwork_deduction_m2: f64,
    pub net_formwork_m2: f64,
    pub rebar_kg: f64,
    pub steel_ratio_kg_m3: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StructuralTakeoff {
    pub elements: Vec<StructuralElementTakeoff>,
    pub total_gross_concrete_m3: f64,
    pub total_net_concrete_m3: f64,
    pub total_gross_formwork_m2: f64,
    pub total_net_formwork_m2: f64,
    pub total_rebar_kg: f64,
    pub steel_ratio_kg_m3: Option<f64>,
}

fn point_in_poly(p: Point, ring: &[Point]) -> bool {
    let mut inside = false;
    let n = ring.len();
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        if ((a.y > p.y) != (b.y > p.y)) && (p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x) {
            inside = !inside;
        }
    }
    inside
}

fn rect_ring(center: Point, w: f64, d: f64, angle_rad: f64) -> Vec<Point> {
    let hw = w * 0.5;
    let hd = d * 0.5;
    let (s, c) = angle_rad.sin_cos();
    let rot = |lx: f64, ly: f64| Point::new(center.x + lx * c - ly * s, center.y + lx * s + ly * c);
    vec![rot(-hw, -hd), rot(hw, -hd), rot(hw, hd), rot(-hw, hd)]
}

fn beam_ring(a: Point, b: Point, width: f64) -> Vec<Point> {
    let Some(u) = b.minus(a).normalized() else {
        return Vec::new();
    };
    let n = Point::new(-u.y, u.x).scaled(width * 0.5);
    vec![a.minus(n), b.minus(n), b.translated(n), a.translated(n)]
}

/// Parametric intervals `[t0, t1]` along segment `a..=b` that lie *outside* every convex ring in `obstacles`.
fn segment_outside_rings(a: Point, b: Point, obstacles: &[&Vec<Point>]) -> Vec<(f64, f64)> {
    let mut cuts = vec![0.0_f64, 1.0_f64];
    for ring in obstacles {
        if ring.len() < 3 {
            continue;
        }
        for i in 0..ring.len() {
            let p0 = ring[i];
            let p1 = ring[(i + 1) % ring.len()];
            if let Some((_, t, u)) = line_intersection(a, b, p0, p1)
                && (0.0..=1.0).contains(&t)
                && (0.0..=1.0).contains(&u)
            {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
    cuts.windows(2)
        .filter_map(|w| {
            if w[1] - w[0] <= 1e-6 {
                return None;
            }
            let tm = 0.5 * (w[0] + w[1]);
            let mid = Point::new(a.x + (b.x - a.x) * tm, a.y + (b.y - a.y) * tm);
            if obstacles.iter().any(|ring| point_in_poly(mid, ring)) {
                None
            } else {
                Some((w[0], w[1]))
            }
        })
        .collect()
}

/// Stretches `(t0, t1)` along `a..=b` that lie *inside* `poly`.
fn segment_inside_poly(a: Point, b: Point, poly: &[Point]) -> Vec<(f64, f64)> {
    if poly.len() < 3 {
        return Vec::new();
    }
    let mut cuts = vec![0.0_f64, 1.0_f64];
    for i in 0..poly.len() {
        let p0 = poly[i];
        let p1 = poly[(i + 1) % poly.len()];
        if let Some((_, t, u)) = line_intersection(a, b, p0, p1)
            && (0.0..=1.0).contains(&t)
            && (0.0..=1.0).contains(&u)
        {
            cuts.push(t);
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
    cuts.windows(2)
        .filter_map(|w| {
            if w[1] - w[0] <= 1e-6 {
                return None;
            }
            let tm = 0.5 * (w[0] + w[1]);
            let mid = Point::new(a.x + (b.x - a.x) * tm, a.y + (b.y - a.y) * tm);
            point_in_poly(mid, poly).then_some((w[0], w[1]))
        })
        .collect()
}

/// Computes net concrete volumes (m³), deducted formwork areas (m²), rebar mass (kg),
/// and steel consumption ratio (`kg/m³`) across all concrete elements in the project.
pub fn compute_structural_takeoff(
    project: &Project,
    structure: &StructureReport,
    reinf: &ReinforcementReport,
    bars3d: &[RebarBar3D],
) -> StructuralTakeoff {
    let mut out = StructuralTakeoff::default();
    let storey_h = project.wall_height.max(2.0);
    let labels = project.structure_labels();

    // Map rebar weights by host_id (prefer actual 3D bars if non-empty, fallback to reinf report).
    let mut host_rebar_kg: std::collections::HashMap<u64, f64> = std::collections::HashMap::new();
    for bar in bars3d {
        let mass = bar.total_length_m() * bar_mass_kg_m(bar.diameter_mm);
        *host_rebar_kg.entry(bar.host_id).or_default() += mass;
    }

    // Build Concrete Index: RC columns (excluding steel) & RC slabs (excluding framed floors).
    let rc_columns: Vec<(&Fixture, Vec<Point>)> = project
        .structural_columns()
        .filter(|c| !project.structure.steel_members.contains_key(&c.id))
        .map(|c| (c, rect_ring(c.center, c.width, c.depth, c.rotation_rad())))
        .collect();
    let rc_col_rings: Vec<&Vec<Point>> = rc_columns.iter().map(|(_, r)| r).collect();

    struct ConcreteSlabGeom {
        slab_id: u64,
        poly: Vec<Point>,
        top_z: f64,
        bot_z: f64,
        thickness: f64,
    }
    let mut rc_slabs = Vec::new();
    for slab in &project.structure.slabs {
        if project.structure.slab_framing.contains_key(&slab.id) {
            continue;
        }
        let Some(room) = project.rooms.iter().find(|r| r.id == slab.room_id) else {
            continue;
        };
        let Some(poly) = project.room_polygon(room) else {
            continue;
        };
        if poly.len() < 3 {
            continue;
        }
        rc_slabs.push(ConcreteSlabGeom {
            slab_id: slab.id,
            poly,
            top_z: storey_h,
            bot_z: storey_h - slab.thickness_m,
            thickness: slab.thickness_m,
        });
    }

    let mut rc_beam_footprints: Vec<(u64, Vec<Point>, f64)> = Vec::new();

    // 1. Concrete Columns (height less slabs resting over column head).
    for (col, _ring) in &rc_columns {
        let h_gross = project.column_height(col);
        let top_z = h_gross;
        let held: f64 = rc_slabs
            .iter()
            .filter(|s| point_in_poly(col.center, &s.poly))
            .map(|s| {
                let overlap = (top_z.min(s.top_z) - 0.0_f64.max(s.bot_z)).max(0.0);
                overlap
            })
            .fold(0.0, f64::max)
            .min(h_gross);
        let h_net = (h_gross - held).max(0.0);
        let area = col.width * col.depth;
        let perim = 2.0 * (col.width + col.depth);
        let v_gross = area * h_gross;
        let v_net = area * h_net;
        let f_gross = perim * h_gross;
        let f_net = perim * h_net;
        let rebar = host_rebar_kg.get(&col.id).copied().unwrap_or_else(|| {
            reinf
                .columns
                .iter()
                .find(|c| c.column_id == col.id)
                .map_or(0.0, |c| c.mass_kg)
        });
        out.elements.push(StructuralElementTakeoff {
            host_id: col.id,
            label: labels
                .get(&col.id)
                .cloned()
                .unwrap_or_else(|| format!("P{}", col.id)),
            category: "Pilar CA".to_owned(),
            gross_concrete_m3: v_gross,
            deduction_m3: (v_gross - v_net).max(0.0),
            net_concrete_m3: v_net,
            gross_formwork_m2: f_gross,
            formwork_deduction_m2: (f_gross - f_net).max(0.0),
            net_formwork_m2: f_net,
            rebar_kg: rebar,
            steel_ratio_kg_m3: (v_net > 1e-6).then_some(rebar / v_net),
        });
    }

    // 2. Concrete Beams (clear span face-to-face of RC columns, minus RC slab overlap on beam sides).
    for beam in project.valid_beams() {
        if project.structure.steel_members.contains_key(&beam.id) {
            continue;
        }
        let Some((a, b)) = project.beam_endpoints(beam) else {
            continue;
        };
        let Some(dir) = b.minus(a).normalized() else {
            continue;
        };
        let full_len = a.distance(b);
        if full_len < 0.05 {
            continue;
        }
        let parts = segment_outside_rings(a, b, &rc_col_rings);
        let clear_len: f64 = parts.iter().map(|&(t0, t1)| (t1 - t0) * full_len).sum();

        let b_top = storey_h;
        let b_bot = storey_h - beam.height_m;
        let perp = Point::new(-dir.y, dir.x).scaled(beam.width_m * 0.5);

        let mut slab_vol_ded = 0.0;
        let mut slab_form_ded = 0.0;
        for &(t0, t1) in &parts {
            let p0 = Point::new(a.x + (b.x - a.x) * t0, a.y + (b.y - a.y) * t0);
            let p1 = Point::new(a.x + (b.x - a.x) * t1, a.y + (b.y - a.y) * t1);
            let stretch_len = p0.distance(p1);
            if stretch_len <= TOL {
                continue;
            }
            for side_sign in [-1.0, 1.0] {
                let sa = p0.translated(perp.scaled(side_sign));
                let sb = p1.translated(perp.scaled(side_sign));
                for slab in &rc_slabs {
                    if slab.bot_z >= b_top - TOL || slab.top_z <= b_bot + TOL {
                        continue;
                    }
                    let overlap_h = (b_top.min(slab.top_z) - b_bot.max(slab.bot_z)).max(0.0);
                    for &(st0, st1) in &segment_inside_poly(sa, sb, &slab.poly) {
                        let cov_len = (st1 - st0) * stretch_len;
                        slab_form_ded += overlap_h * cov_len;
                        slab_vol_ded += beam.width_m * 0.5 * overlap_h * cov_len;
                    }
                }
            }
        }

        let area = beam.width_m * beam.height_m;
        let gross_v = area * full_len;
        let net_v = (area * clear_len - slab_vol_ded).max(0.0);
        let gross_f = (beam.width_m + 2.0 * beam.height_m) * full_len;
        let net_f = ((beam.width_m + 2.0 * beam.height_m) * clear_len - slab_form_ded).max(0.0);

        rc_beam_footprints.push((beam.id, beam_ring(a, b, beam.width_m), beam.width_m));
        let rebar = host_rebar_kg.get(&beam.id).copied().unwrap_or_else(|| {
            reinf
                .beams
                .iter()
                .find(|r| r.beam_id == beam.id)
                .map_or(0.0, |r| r.mass_kg)
        });
        out.elements.push(StructuralElementTakeoff {
            host_id: beam.id,
            label: labels
                .get(&beam.id)
                .cloned()
                .unwrap_or_else(|| format!("V{}", beam.id)),
            category: "Viga CA".to_owned(),
            gross_concrete_m3: gross_v,
            deduction_m3: (gross_v - net_v).max(0.0),
            net_concrete_m3: net_v,
            gross_formwork_m2: gross_f,
            formwork_deduction_m2: (gross_f - net_f).max(0.0),
            net_formwork_m2: net_f,
            rebar_kg: rebar,
            steel_ratio_kg_m3: (net_v > 1e-6).then_some(rebar / net_v),
        });
    }

    // 3. Concrete Slabs (net area less shaft openings; soffit less supporting RC beams/columns).
    for sgeom in &rc_slabs {
        let Some(slab_res) = structure.slabs.iter().find(|s| s.id == sgeom.slab_id) else {
            continue;
        };
        let gross_area = polygon_area(&sgeom.poly).abs();
        let mut shaft_area = 0.0;
        for shaft in &project.shafts {
            if shaft.outline.len() < 3 {
                continue;
            }
            let n = shaft.outline.len() as f64;
            let cx = shaft.outline.iter().map(|p| p.x).sum::<f64>() / n;
            let cy = shaft.outline.iter().map(|p| p.y).sum::<f64>() / n;
            if point_in_poly(Point::new(cx, cy), &sgeom.poly) {
                shaft_area += polygon_area(&shaft.outline).abs();
            }
        }
        let net_area = (gross_area - shaft_area).max(0.0);
        let gross_v = gross_area * sgeom.thickness;
        let net_v = net_area * sgeom.thickness;

        // Deduct soffit covered by RC beam intersections & RC columns inside slab.
        let mut beam_soffit_ded = 0.0;
        for beam in project.valid_beams() {
            if project.structure.steel_members.contains_key(&beam.id) {
                continue;
            }
            if let Some((ba, bb)) = project.beam_endpoints(beam) {
                let inside_len: f64 = segment_inside_poly(ba, bb, &sgeom.poly)
                    .iter()
                    .map(|&(t0, t1)| (t1 - t0) * ba.distance(bb))
                    .sum();
                beam_soffit_ded += inside_len * beam.width_m;
            }
        }
        let col_soffit_ded: f64 = rc_columns
            .iter()
            .filter(|(c, _)| point_in_poly(c.center, &sgeom.poly))
            .map(|(c, _)| c.width * c.depth)
            .sum();

        let free_perim: f64 = sgeom
            .poly
            .iter()
            .zip(sgeom.poly.iter().cycle().skip(1))
            .map(|(&pa, &pb)| {
                let beam_obstacles: Vec<&Vec<Point>> =
                    rc_beam_footprints.iter().map(|(_, r, _)| r).collect();
                segment_outside_rings(pa, pb, &beam_obstacles)
                    .iter()
                    .map(|&(t0, t1)| (t1 - t0) * pa.distance(pb))
                    .sum::<f64>()
            })
            .sum();

        let gross_f = gross_area
            + sgeom
                .poly
                .iter()
                .zip(sgeom.poly.iter().cycle().skip(1))
                .map(|(a, b)| a.distance(*b) * sgeom.thickness)
                .sum::<f64>();
        let net_f = ((net_area - beam_soffit_ded - col_soffit_ded).max(0.0)
            + free_perim * sgeom.thickness)
            .max(0.0);
        let rebar = host_rebar_kg
            .get(&sgeom.slab_id)
            .copied()
            .unwrap_or_else(|| {
                reinf
                    .slabs
                    .iter()
                    .find(|r| r.slab_id == sgeom.slab_id)
                    .map_or(0.0, |r| r.mass_kg)
            });
        out.elements.push(StructuralElementTakeoff {
            host_id: sgeom.slab_id,
            label: format!("{} ({})", slab_res.label, slab_res.room),
            category: "Laje CA".to_owned(),
            gross_concrete_m3: gross_v,
            deduction_m3: (gross_v - net_v).max(0.0),
            net_concrete_m3: net_v,
            gross_formwork_m2: gross_f,
            formwork_deduction_m2: (gross_f - net_f).max(0.0),
            net_formwork_m2: net_f,
            rebar_kg: rebar,
            steel_ratio_kg_m3: (net_v > 1e-6).then_some(rebar / net_v),
        });
    }

    // 4. Footings (concrete volume & vertical side perimeter formwork only — cast on blinding).
    for footing in &structure.footings {
        let vol = footing.width_m * footing.depth_m * footing.height_m;
        let forms = 2.0 * (footing.width_m + footing.depth_m) * footing.height_m;
        let rebar = host_rebar_kg.get(&footing.id).copied().unwrap_or_else(|| {
            reinf
                .footings
                .iter()
                .find(|f| f.footing_id == footing.id)
                .map_or(0.0, |f| f.mass_kg)
        });
        out.elements.push(StructuralElementTakeoff {
            host_id: footing.id,
            label: footing.label.clone(),
            category: "Sapata".to_owned(),
            gross_concrete_m3: vol,
            deduction_m3: 0.0,
            net_concrete_m3: vol,
            gross_formwork_m2: forms,
            formwork_deduction_m2: 0.0,
            net_formwork_m2: forms,
            rebar_kg: rebar,
            steel_ratio_kg_m3: (vol > 1e-6).then_some(rebar / vol),
        });
    }

    for elem in &out.elements {
        out.total_gross_concrete_m3 += elem.gross_concrete_m3;
        out.total_net_concrete_m3 += elem.net_concrete_m3;
        out.total_gross_formwork_m2 += elem.gross_formwork_m2;
        out.total_net_formwork_m2 += elem.net_formwork_m2;
        out.total_rebar_kg += elem.rebar_kg;
    }
    out.steel_ratio_kg_m3 = (out.total_net_concrete_m3 > 1e-6)
        .then_some(out.total_rebar_kg / out.total_net_concrete_m3);

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::framing::FramingSpec;
    use crate::domain::reinforcement::build_reinforcement_report;
    use crate::domain::reinforcement::model3d::build_rebar_3d;
    use crate::domain::steel_profiles::SteelMemberSpec;

    #[test]
    fn deductions_subtract_beam_column_and_slab_overlaps_and_skip_steel() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project.generate_structure();

        let struct_rep = project.structure_report();
        let reinf_rep = build_reinforcement_report(&project, &struct_rep);
        let bars3d = build_rebar_3d(&project, &struct_rep, &reinf_rep);
        let takeoff = compute_structural_takeoff(&project, &struct_rep, &reinf_rep, &bars3d);

        assert!(takeoff.total_gross_concrete_m3 > takeoff.total_net_concrete_m3);
        assert!(takeoff.total_gross_formwork_m2 > takeoff.total_net_formwork_m2);
        let ratio = takeoff.steel_ratio_kg_m3.expect("steel ratio kg/m3");
        assert!(ratio > 10.0 && ratio < 400.0, "realistic kg/m³: {ratio:.1}");

        // Convert every beam to Steel + Slab to Wood Frame -> concrete beams/slabs drop cleanly.
        let beam_ids: Vec<u64> = project.structure.beams.iter().map(|b| b.id).collect();
        for bid in beam_ids {
            project
                .set_steel_member(bid, Some(SteelMemberSpec::default()))
                .unwrap();
        }
        project
            .set_slab_framing(project.rooms[0].id, Some(FramingSpec::wood_floor_2x8()))
            .unwrap();
        let struct_rep2 = project.structure_report();
        let reinf_rep2 = build_reinforcement_report(&project, &struct_rep2);
        let bars3d_2 = build_rebar_3d(&project, &struct_rep2, &reinf_rep2);
        let takeoff2 = compute_structural_takeoff(&project, &struct_rep2, &reinf_rep2, &bars3d_2);
        assert!(
            !takeoff2
                .elements
                .iter()
                .any(|e| e.category == "Viga CA" || e.category == "Laje CA")
        );
    }
}
