//! Canonical bending shape keys (`Shape::key`), deterministic host mark numbering
//! (`N1..Nn`), and BFD 1D reinforcing steel cut planning for 12 m commercial bars vs coils.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use super::bar_mass_kg_m;
use super::model3d::RebarBar3D;

/// A bar to cut: the bar, its length in metres and its mark.
type SizedBar<'a> = (&'a RebarBar3D, f64, String);

/// Minimum point distance threshold (m) when cleaning vertices of a bent bar path.
const VERTEX_EPS_M: f64 = 1e-4;
/// Maximum corners checked for cyclic symmetry on closed hoops.
const MAX_SYMMETRY_CORNERS: usize = 64;

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

fn angle_deg(a: [f64; 3], b: [f64; 3]) -> f64 {
    let la = norm3(a);
    let lb = norm3(b);
    if la < VERTEX_EPS_M || lb < VERTEX_EPS_M {
        return 0.0;
    }
    (dot3(a, b) / (la * lb))
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
}

/// Symmetry-invariant bending description of one reinforcing bar (`legs_mm`, `turns_deg`, `twists_deg`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RebarShape {
    pub closed: bool,
    pub legs_mm: Vec<f64>,
    pub turns_deg: Vec<f64>,
    pub twists_deg: Vec<f64>,
}

impl RebarShape {
    /// Derives canonical bending legs and bend/twist angles from a 3D bar polyline (path in metres).
    pub fn from_path_m(path: &[[f64; 3]]) -> Self {
        let mut pts: Vec<[f64; 3]> = Vec::with_capacity(path.len());
        for &p in path {
            if pts.last().is_none_or(|&q| norm3(sub3(p, q)) > VERTEX_EPS_M) {
                pts.push(p);
            }
        }
        let closed = pts.len() >= 4
            && pts
                .first()
                .zip(pts.last())
                .is_some_and(|(&a, &b)| norm3(sub3(a, b)) <= 2e-3);
        if closed {
            pts.pop();
        }
        let count = if closed {
            pts.len()
        } else {
            pts.len().saturating_sub(1)
        };
        let dirs: Vec<[f64; 3]> = pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .take(count)
            .map(|(&a, &b)| sub3(b, a))
            .collect();
        let legs_mm: Vec<f64> = dirs.iter().map(|&d| norm3(d) * 1000.0).collect();

        let adj_pairs = |slice: &[[f64; 3]]| -> Vec<([f64; 3], [f64; 3])> {
            if closed && !slice.is_empty() {
                slice
                    .iter()
                    .copied()
                    .zip(slice.iter().copied().cycle().skip(1))
                    .take(slice.len())
                    .collect()
            } else {
                slice
                    .windows(2)
                    .filter_map(|w| Some((*w.first()?, *w.get(1)?)))
                    .collect()
            }
        };
        let dir_pairs = adj_pairs(&dirs);
        let turns_deg: Vec<f64> = dir_pairs.iter().map(|&(a, b)| angle_deg(a, b)).collect();
        let normals: Vec<[f64; 3]> = dir_pairs.iter().map(|&(a, b)| cross3(a, b)).collect();
        let twists_deg: Vec<f64> = adj_pairs(&normals)
            .into_iter()
            .map(|(a, b)| angle_deg(a, b))
            .collect();

        Self {
            closed,
            legs_mm,
            turns_deg,
            twists_deg,
        }
    }

    /// Canonical symmetry-invariant integer key (legs rounded to 1 mm, angles to 1°).
    /// An open bar reversed compares smaller; a closed hoop rotates through every corner in both directions.
    pub fn key(&self) -> Vec<i64> {
        let round_i = |x: f64| x.round() as i64;
        let n = self.legs_mm.len();
        let legs: Vec<i64> = self.legs_mm.iter().copied().map(round_i).collect();
        let turns: Vec<i64> = self.turns_deg.iter().copied().map(round_i).collect();
        let twists: Vec<i64> = self.twists_deg.iter().copied().map(round_i).collect();
        let head = [i64::from(self.closed), n as i64];

        if !self.closed {
            let build = |l: &[i64], t: &[i64], w: &[i64]| -> Vec<i64> {
                let mut out = head.to_vec();
                out.extend_from_slice(l);
                out.extend_from_slice(t);
                out.extend_from_slice(w);
                out
            };
            let rev_l: Vec<i64> = legs.iter().copied().rev().collect();
            let rev_t: Vec<i64> = turns.iter().copied().rev().collect();
            let rev_w: Vec<i64> = twists.iter().copied().rev().collect();
            return build(&legs, &turns, &twists).min(build(&rev_l, &rev_t, &rev_w));
        }
        if n == 0 {
            return head.to_vec();
        }
        let at = |v: &[i64], idx: usize| v.get(idx % n).copied().unwrap_or(0);
        let before = |idx: usize| (idx + n.saturating_sub(1)) % n;
        let read = |start: usize, forward: bool| -> Vec<i64> {
            let mut key = head.to_vec();
            for k in 0..n {
                let j = if forward {
                    (start + k) % n
                } else {
                    (start + n - k) % n
                };
                let turn = if forward {
                    at(&turns, j)
                } else {
                    at(&turns, before(j))
                };
                key.extend([at(&legs, j), turn, at(&twists, before(j))]);
            }
            key
        };
        let starts = n.min(MAX_SYMMETRY_CORNERS);
        (0..starts)
            .flat_map(|s| [read(s, true), read(s, false)])
            .min()
            .unwrap_or_else(|| head.to_vec())
    }

    pub fn label_cm(&self) -> String {
        let mut parts: Vec<String> = self
            .legs_mm
            .iter()
            .take(8)
            .map(|l| format!("{:.0}", l / 10.0))
            .collect();
        if self.legs_mm.len() > 8 {
            parts.push("...".to_owned());
        }
        let joined = parts.join(" × ");
        if self.closed {
            format!("estribo {joined} cm")
        } else {
            format!("{joined} cm")
        }
    }
}

/// Canonical bar mark entry grouping identical shapes (`N1`, `N2`, ... within one host element).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RebarMarkEntry {
    pub host_id: u64,
    pub host_label: String,
    /// Position tag within host (`"N1"`, `"N2"`, ...).
    pub mark: String,
    pub grade: String,
    pub diameter_mm: f64,
    pub shape: RebarShape,
    pub count: u32,
    pub unit_length_m: f64,
    pub total_length_m: f64,
    pub mass_kg: f64,
    pub role_label: String,
    pub bar_ids: Vec<u64>,
}

/// Assigns canonical `N1..Nn` marks per structural host ordered by `(role rank, diameter desc, length desc, key)`.
pub fn assign_marks(bars: &[RebarBar3D]) -> (HashMap<u64, String>, Vec<RebarMarkEntry>) {
    let mut by_host: BTreeMap<u64, Vec<&RebarBar3D>> = BTreeMap::new();
    for bar in bars {
        by_host.entry(bar.host_id).or_default().push(bar);
    }

    let mut bar_to_mark = HashMap::new();
    let mut entries = Vec::new();

    for (host_id, host_bars) in by_host {
        let host_label = host_bars
            .first()
            .map_or_else(String::new, |b| b.host_label.clone());
        // Group by `(grade, diameter * 100, canonical shape key)`.
        struct Group<'a> {
            rank: u8,
            role_label: String,
            diam_hundredths: i64,
            total_leg_mm: i64,
            shape: RebarShape,
            grade: String,
            diameter_mm: f64,
            unit_length_m: f64,
            bars: Vec<&'a RebarBar3D>,
        }
        let mut grouped: BTreeMap<(String, i64, Vec<i64>), Group<'_>> = BTreeMap::new();
        for bar in host_bars {
            let shape = RebarShape::from_path_m(&bar.path);
            let skey = shape.key();
            let diam_h = (bar.diameter_mm * 100.0).round() as i64;
            let key = (bar.grade.clone(), diam_h, skey);
            let unit_len = bar.total_length_m();
            let rank = bar.role.rank();
            let entry = grouped.entry(key).or_insert_with(|| Group {
                rank,
                role_label: bar.role.layer_name().to_owned(),
                diam_hundredths: diam_h,
                total_leg_mm: shape.legs_mm.iter().sum::<f64>().round() as i64,
                shape,
                grade: bar.grade.clone(),
                diameter_mm: bar.diameter_mm,
                unit_length_m: unit_len,
                bars: Vec::new(),
            });
            if rank < entry.rank {
                entry.rank = rank;
                entry.role_label = bar.role.layer_name().to_owned();
            }
            entry.bars.push(bar);
        }

        let mut list: Vec<_> = grouped.into_iter().collect();
        list.sort_by(|(ka, ga), (kb, gb)| {
            ga.rank
                .cmp(&gb.rank)
                .then(gb.diam_hundredths.cmp(&ga.diam_hundredths))
                .then(gb.total_leg_mm.cmp(&ga.total_leg_mm))
                .then(ka.cmp(kb))
        });

        for (idx, (_, g)) in list.into_iter().enumerate() {
            let mark = format!("N{}", idx + 1);
            let count = g.bars.len() as u32;
            let total_len = g.unit_length_m * f64::from(count);
            let mass_kg = total_len * bar_mass_kg_m(g.diameter_mm);
            let mut bar_ids = Vec::with_capacity(g.bars.len());
            for b in g.bars {
                bar_to_mark.insert(b.id, mark.clone());
                bar_ids.push(b.id);
            }
            entries.push(RebarMarkEntry {
                host_id,
                host_label: host_label.clone(),
                mark,
                grade: g.grade,
                diameter_mm: g.diameter_mm,
                shape: g.shape,
                count,
                unit_length_m: g.unit_length_m,
                total_length_m: total_len,
                mass_kg,
                role_label: g.role_label,
                bar_ids,
            });
        }
    }

    (bar_to_mark, entries)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutPieceRef {
    pub host_label: String,
    pub mark: String,
    pub length_m: f64,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RebarCutPattern {
    pub repeat_count: usize,
    pub pieces: Vec<CutPieceRef>,
    pub offcut_m: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RebarDiameterCutGroup {
    pub grade: String,
    pub diameter_mm: f64,
    pub supplied_as_coil: bool,
    pub piece_count: usize,
    pub stock_bars_needed: usize,
    pub stock_bar_length_m: f64,
    pub net_length_m: f64,
    pub bought_length_m: f64,
    pub reusable_offcut_m: f64,
    pub waste_m: f64,
    pub net_mass_kg: f64,
    pub waste_mass_kg: f64,
    pub waste_percent: f64,
    pub patterns: Vec<RebarCutPattern>,
    pub too_long_warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RebarCutPlanReport {
    pub stock_bar_length_m: f64,
    pub coil_to_mm: f64,
    pub kerf_mm: f64,
    pub min_offcut_m: f64,
    pub groups: Vec<RebarDiameterCutGroup>,
    pub total_net_kg: f64,
    pub total_bought_kg: f64,
    pub total_waste_kg: f64,
    pub total_stock_bars: usize,
    pub warnings: Vec<String>,
}

fn to_units_001mm(metres: f64) -> i64 {
    (metres.clamp(0.0, 1e6) * 100_000.0).round() as i64
}

fn from_units_m(units: i64) -> f64 {
    units as f64 / 100_000.0
}

/// Runs BFD 1D stock cutting optimization over canonical `RebarBar3D` lengths (`stock_bar_m = 12.0 m`
/// default), separating coiled diameters (`diameter_mm <= coil_to_mm`, e.g., `6.3 mm` CA-60/CA-50
/// stirrup wire), accounting for saw `kerf_mm`, reusable offcuts `>= min_offcut_m`, and warning on
/// any bar segment longer than commercial stock (`too_long`).
pub fn pack_rebar_cut_plan(
    bars: &[RebarBar3D],
    stock_bar_m: f64,
    coil_to_mm: f64,
    kerf_mm: f64,
    min_offcut_m: f64,
) -> RebarCutPlanReport {
    let stock_m = stock_bar_m.clamp(3.0, 24.0);
    let kerf_m = (kerf_mm / 1000.0).clamp(0.0, 0.015);
    let min_keep_m = min_offcut_m.clamp(0.0, stock_m);
    let (bar_to_mark, _) = assign_marks(bars);

    let mut by_size: BTreeMap<(String, i64), Vec<SizedBar<'_>>> = BTreeMap::new();
    for bar in bars {
        let len_m = bar.total_length_m();
        if !len_m.is_finite() || len_m <= 1e-4 {
            continue;
        }
        let diam_h = (bar.diameter_mm * 100.0).round() as i64;
        let mark = bar_to_mark
            .get(&bar.id)
            .cloned()
            .unwrap_or_else(|| "N?".to_owned());
        by_size
            .entry((bar.grade.clone(), diam_h))
            .or_default()
            .push((bar, len_m, mark));
    }

    let mut report = RebarCutPlanReport {
        stock_bar_length_m: stock_m,
        coil_to_mm,
        kerf_mm,
        min_offcut_m: min_keep_m,
        ..Default::default()
    };

    let stock_u = to_units_001mm(stock_m);
    let kerf_u = to_units_001mm(kerf_m);
    let keep_u = to_units_001mm(min_keep_m);

    for ((grade, diam_h), mut list) in by_size {
        let diam_mm = diam_h as f64 / 100.0;
        let mass_per_m = bar_mass_kg_m(diam_mm);
        let is_coil = coil_to_mm > 0.0 && diam_mm <= coil_to_mm + 1e-6;
        let count = list.len();
        let net_m: f64 = list.iter().map(|(_, len, _)| *len).sum();
        let net_kg = net_m * mass_per_m;

        if is_coil {
            report.total_net_kg += net_kg;
            report.total_bought_kg += net_kg;
            report.groups.push(RebarDiameterCutGroup {
                grade,
                diameter_mm: diam_mm,
                supplied_as_coil: true,
                piece_count: count,
                stock_bars_needed: 0,
                stock_bar_length_m: stock_m,
                net_length_m: net_m,
                bought_length_m: net_m,
                reusable_offcut_m: 0.0,
                waste_m: 0.0,
                net_mass_kg: net_kg,
                waste_mass_kg: 0.0,
                waste_percent: 0.0,
                patterns: Vec::new(),
                too_long_warnings: Vec::new(),
            });
            continue;
        }

        // BFD 1D stock cutting over `stock_m` bars.
        list.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.id.cmp(&b.0.id)));
        let (fit, too_long): (Vec<_>, Vec<_>) = list
            .into_iter()
            .partition(|(_, len, _)| to_units_001mm(*len) <= stock_u);

        let mut too_long_warnings = Vec::new();
        for (bar, len, mark) in too_long {
            let msg = format!(
                "{} de {} Ø{diam_mm:.1} mm tem {:.2} m > barra comercial de {:.2} m (detalhar traspasse em obra).",
                mark, bar.host_label, len, stock_m
            );
            too_long_warnings.push(msg.clone());
            report.warnings.push(msg);
        }

        let mut bins: Vec<(i64, Vec<usize>)> = Vec::new();
        let mut free: BTreeSet<(i64, usize)> = BTreeSet::new();
        for (i, (_, len, _)) in fit.iter().enumerate() {
            let cost = to_units_001mm(*len) + kerf_u;
            match free.range((cost, 0)..).next().copied() {
                Some((room, bin_idx)) => {
                    free.remove(&(room, bin_idx));
                    if let Some(bin) = bins.get_mut(bin_idx) {
                        bin.0 = room - cost;
                        bin.1.push(i);
                        free.insert((room - cost, bin_idx));
                    }
                }
                None => {
                    let room = stock_u + kerf_u - cost;
                    free.insert((room, bins.len()));
                    bins.push((room, vec![i]));
                }
            }
        }

        let used_u: i64 = fit.iter().map(|(_, len, _)| to_units_001mm(*len)).sum();
        let reusable_u: i64 = bins
            .iter()
            .map(|b| b.0)
            .filter(|&rem| keep_u > 0 && rem >= keep_u)
            .sum();
        let bought_u = stock_u * (bins.len() as i64);
        let waste_u = (bought_u - used_u - reusable_u).max(0);

        let mut pattern_map: BTreeMap<Vec<(String, String, i64)>, usize> = BTreeMap::new();
        let mut patterns: Vec<RebarCutPattern> = Vec::new();
        for (room, indices) in &bins {
            let mut items: Vec<_> = indices.iter().filter_map(|&idx| fit.get(idx)).collect();
            items.sort_by(|a, b| {
                b.1.total_cmp(&a.1)
                    .then(a.0.host_label.cmp(&b.0.host_label))
                    .then(a.2.cmp(&b.2))
            });
            let sig: Vec<(String, String, i64)> = items
                .iter()
                .map(|(b, len, mark)| {
                    (
                        b.host_label.clone(),
                        mark.clone(),
                        (len * 1000.0).round() as i64,
                    )
                })
                .collect();
            if let Some(&pat_idx) = pattern_map.get(&sig) {
                patterns[pat_idx].repeat_count += 1;
            } else {
                let mut consolidated: Vec<CutPieceRef> = Vec::new();
                for (b, len, mark) in items {
                    let rounded = (len * 100.0).round() / 100.0;
                    if let Some(last) = consolidated.iter_mut().find(|c| {
                        c.host_label == b.host_label
                            && c.mark == *mark
                            && (c.length_m - rounded).abs() < 1e-4
                    }) {
                        last.count += 1;
                    } else {
                        consolidated.push(CutPieceRef {
                            host_label: b.host_label.clone(),
                            mark: mark.clone(),
                            length_m: rounded,
                            count: 1,
                        });
                    }
                }
                pattern_map.insert(sig, patterns.len());
                patterns.push(RebarCutPattern {
                    repeat_count: 1,
                    pieces: consolidated,
                    offcut_m: from_units_m(*room).max(0.0),
                });
            }
        }

        let bought_m = from_units_m(bought_u);
        let waste_m = from_units_m(waste_u);
        let reusable_m = from_units_m(reusable_u);
        let used_m = from_units_m(used_u);
        let group_net_kg = used_m * mass_per_m;
        let bought_kg = bought_m * mass_per_m;
        let waste_kg = waste_m * mass_per_m;
        let waste_pct = if bought_m > 1e-6 {
            (waste_m / bought_m) * 100.0
        } else {
            0.0
        };

        report.total_net_kg += group_net_kg;
        report.total_bought_kg += bought_kg;
        report.total_waste_kg += waste_kg;
        report.total_stock_bars += bins.len();

        report.groups.push(RebarDiameterCutGroup {
            grade,
            diameter_mm: diam_mm,
            supplied_as_coil: false,
            piece_count: count,
            stock_bars_needed: bins.len(),
            stock_bar_length_m: stock_m,
            net_length_m: used_m,
            bought_length_m: bought_m,
            reusable_offcut_m: reusable_m,
            waste_m,
            net_mass_kg: group_net_kg,
            waste_mass_kg: waste_kg,
            waste_percent: waste_pct,
            patterns,
            too_long_warnings,
        });
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::reinforcement::model3d::RebarRole;

    #[test]
    fn shape_key_is_invariant_under_reversal_and_hoop_rotation() {
        let open_fwd = RebarShape::from_path_m(&[
            [0.0, 0.0, 0.15],
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 0.0, 0.10],
        ]);
        let open_rev = RebarShape::from_path_m(&[
            [4.0, 0.0, 0.10],
            [4.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.15],
        ]);
        assert_eq!(open_fwd.key(), open_rev.key());

        let hoop1 = RebarShape::from_path_m(&[
            [0.0, 0.0, 0.0],
            [0.14, 0.0, 0.0],
            [0.14, 0.34, 0.0],
            [0.0, 0.34, 0.0],
            [0.0, 0.0, 0.0],
        ]);
        let hoop2 = RebarShape::from_path_m(&[
            [0.14, 0.34, 0.0],
            [0.14, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 0.34, 0.0],
            [0.14, 0.34, 0.0],
        ]);
        assert!(hoop1.closed);
        assert_eq!(hoop1.key(), hoop2.key());
    }

    #[test]
    fn pack_rebar_cut_plan_separates_coils_from_12m_bars_and_flags_too_long() {
        let make = |id, host, diam, len| RebarBar3D {
            id,
            host_id: 1,
            host_label: host,
            role: if diam < 7.0 {
                RebarRole::Stirrup
            } else {
                RebarRole::Bottom
            },
            grade: "CA-50".to_owned(),
            diameter_mm: diam,
            spacing_m: None,
            path: vec![[0.0, 0.0, 0.0], [len, 0.0, 0.0]],
        };
        let bars = vec![
            make(1, "V1".to_owned(), 12.5, 5.5),
            make(2, "V1".to_owned(), 12.5, 5.5),
            make(3, "V1".to_owned(), 12.5, 0.8),
            make(4, "V1".to_owned(), 6.3, 1.1),
            make(5, "V2".to_owned(), 12.5, 13.5),
        ];
        let plan = pack_rebar_cut_plan(&bars, 12.0, 6.3, 3.0, 0.30);
        let g125 = plan
            .groups
            .iter()
            .find(|g| (g.diameter_mm - 12.5).abs() < 0.1)
            .expect("12.5 group");
        assert!(!g125.supplied_as_coil);
        assert_eq!(g125.stock_bars_needed, 1);
        assert_eq!(g125.too_long_warnings.len(), 1);

        let g63 = plan
            .groups
            .iter()
            .find(|g| (g.diameter_mm - 6.3).abs() < 0.1)
            .expect("6.3 group");
        assert!(g63.supplied_as_coil);
        assert_eq!(g63.stock_bars_needed, 0);
    }
}
