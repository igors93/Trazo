//! Validation suite for structural engineering methods in the Trazo domain.
//!
//! Each test reproduces a published result and compares it with the closed
//! form or with coefficients to the precision they are published with. The
//! method behind each one is in `docs/engineering.md`.

use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::structure::{check_footing, yield_line_shares};

/// `value` within `tolerance` (relative) of `expected`.
fn close(value: f64, expected: f64, tolerance: f64) -> bool {
    (value - expected).abs() <= tolerance * expected.abs().max(1e-12)
}

#[test]
fn yield_lines_give_the_classic_tributary_areas() {
    let rect = |w: f64, h: f64| {
        vec![
            Point::new(0.0, 0.0),
            Point::new(w, 0.0),
            Point::new(w, h),
            Point::new(0.0, h),
        ]
    };
    let edges = |o: &[Point]| -> Vec<(u64, Point, Point)> {
        (0..4)
            .map(|i| (i as u64 + 1, o[i], o[(i + 1) % 4]))
            .collect()
    };
    // A square slab supported on all four edges: a quarter to each.
    let square = rect(4.0, 4.0);
    let shares = yield_line_shares(&square, &edges(&square));
    for id in 1..=4 {
        assert!(close(shares[&id], 0.25, 1e-6), "{shares:?}");
    }
    // A 6 × 4 m slab: each short edge takes a triangle lx²/4 = 4 m² of the
    // 24 m², each long edge a trapezoid of 8 m².
    let slab = rect(6.0, 4.0);
    let shares = yield_line_shares(&slab, &edges(&slab));
    for (id, expected) in [
        (1, 8.0 / 24.0),
        (2, 4.0 / 24.0),
        (3, 8.0 / 24.0),
        (4, 4.0 / 24.0),
    ] {
        assert!(close(shares[&id], expected, 1e-6), "{id}: {shares:?}");
    }
}

#[test]
fn eccentric_footing_pressure_follows_the_middle_third_rule() {
    // σmax = N/A·(1 + 6e/B) while e ≤ B/6; overturning FS = B/(2e).
    let (n, b, e) = (200.0, 1.5, 0.15);
    let check = check_footing(n, b, b, 0.4, 0.2, 0.2, e, 0.0, 25.0);
    let soil = 1.05 * n;
    assert!(!check.outside_middle_third);
    assert!(close(
        check.max_pressure_kpa,
        soil / (b * b) * (1.0 + 6.0 * e / b),
        1e-9
    ));
    assert!(close(check.overturning_fs, b / (2.0 * e), 1e-9));
    // Beyond B/6 the base partly lifts and the pressure rises sharply.
    let far = check_footing(n, b, b, 0.4, 0.2, 0.2, 0.4, 0.0, 25.0);
    assert!(far.outside_middle_third && far.max_pressure_kpa > check.max_pressure_kpa);
}

#[test]
fn punching_at_the_column_face_follows_nbr_6118_19_5_3_1() {
    // τ_Sd = F_Sd/(u0·d) ≤ τ_Rd2 = 0.27·αv2·fcd, αv2 = 1 − fck/250.
    let (n, fck, h) = (400.0, 25.0, 0.30);
    let (cw, cd) = (0.20, 0.20);
    let d = h - 0.05;
    let check = check_footing(n, 0.45, 0.45, h, cw, cd, 0.0, 0.0, fck);
    let tau_sd0 = 1.4 * n / (2.0 * (cw + cd) * d);
    let tau_rd2 = 0.27 * (1.0 - fck / 250.0) * fck / 1.4 * 1000.0;
    // The footing barely wider than its column: the d/2 contour falls
    // outside it, so the face check governs.
    assert!(
        close(check.punching_ratio, tau_sd0 / tau_rd2, 1e-9),
        "{check:?}"
    );
}

/// A two-room house with a generated structure.
fn house() -> Project {
    let mut project = Project::default();
    project.set_terrain(Point::new(-2.0, -2.0), Point::new(30.0, 30.0));
    project
        .add_room(Point::new(0.0, 0.0), Point::new(4.0, 4.0), "Sala")
        .unwrap();
    project
        .add_room(Point::new(4.0, 0.0), Point::new(7.0, 4.0), "Cozinha")
        .unwrap();
    project.generate_structure();
    project
}

#[test]
fn loads_are_conserved_from_the_slabs_to_the_columns() {
    // One floor: the column loads add up to the slabs, the beams and the
    // columns' own weight, nothing lost and nothing counted twice.
    let project = house();
    let report = project.structure_report();
    let slabs: f64 = project
        .structure
        .slabs
        .iter()
        .map(|slab| {
            let room = project.rooms.iter().find(|r| r.id == slab.room_id).unwrap();
            let result = report.slabs.iter().find(|r| r.id == slab.id).unwrap();
            result.load_kn_m2 * project.room_area(room).unwrap()
        })
        .sum();
    let beams: f64 = report
        .beams
        .iter()
        .flat_map(|line| &line.spans)
        .map(|s| 25.0 * s.width_m * s.height_m * s.length_m)
        .sum();
    let own: f64 = project
        .structural_columns()
        .map(|c| 25.0 * c.width * c.depth * project.column_height(c))
        .sum();
    let columns: f64 = report.columns.iter().map(|c| c.load_kn).sum();
    assert!(
        close(columns, slabs + beams + own, 0.005),
        "{columns} vs {}",
        slabs + beams + own
    );
}

#[test]
fn loads_are_conserved_across_floors() {
    // With masonry weight left out (so each floor's beams carry the same
    // loads alone or in the stack), each ground column carries exactly its
    // own floor's load plus the column standing on it.
    let mut project = house();
    project.structure.settings.masonry_kn_m3 = 0.0;
    let single = project.structure_report();
    let ground = project.ensure_default_floor();
    project.add_floor("Superior", true, true);
    project.generate_structure();
    let upper_alone: f64 = project
        .structure_report()
        .columns
        .iter()
        .map(|c| c.load_kn)
        .sum();
    project.switch_floor(ground).unwrap();
    let stacked = project.structure_report();
    assert!(stacked.misaligned_columns.is_empty());
    for column in &stacked.columns {
        let alone = single.columns.iter().find(|c| c.id == column.id).unwrap();
        assert!(
            close(column.load_kn - column.upper_load_kn, alone.load_kn, 1e-9),
            "{}",
            column.label
        );
    }
    let carried: f64 = stacked.columns.iter().map(|c| c.upper_load_kn).sum();
    assert!(
        close(carried, upper_alone, 1e-6),
        "{carried} vs {upper_alone}"
    );
}
