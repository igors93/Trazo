//! Published beam reference cases from the AISC Steel Construction Manual,
//! Table 3-23, and the Branson equivalent inertia formula from NBR 6118.

use trazo_engineering::beam_solver::{
    continuous_beam, continuous_beam_with_point_loads, effective_beam_stiffness, span_deflection,
    span_deflection_with_point_loads,
};

/// `value` within `tolerance` (relative) of `expected`.
fn close(value: f64, expected: f64, tolerance: f64) -> bool {
    (value - expected).abs() <= tolerance * expected.abs().max(1e-12)
}

/// Shear at the left end of a span with uniform load `w`, from its end
/// moments (sagging positive).
fn left_shear(length: f64, w: f64, left: f64, right: f64) -> f64 {
    w * length / 2.0 + (right - left) / length
}

/// Largest sagging moment of a span with uniform load and end moments.
fn span_moment(length: f64, w: f64, left: f64, right: f64) -> f64 {
    let v = left_shear(length, w, left, right);
    let x = (v / w).clamp(0.0, length);
    left + v * x - w * x * x / 2.0
}

#[test]
fn aisc_case_1_simple_beam_uniform_load() {
    // M = wL²/8 at mid-span, Δ = 5wL⁴/384EI.
    let (w, l, ei) = (12.0, 5.0, 25_000.0);
    let ends = continuous_beam(&[(l, w, ei)]);
    assert!(ends[0].0.abs() < 1e-9 && ends[0].1.abs() < 1e-9);
    assert!(close(span_moment(l, w, 0.0, 0.0), w * l * l / 8.0, 1e-9));
    let deflection = span_deflection(l, w, 0.0, 0.0, ei);
    assert!(
        close(deflection, 5.0 * w * l.powi(4) / (384.0 * ei), 1e-3),
        "{deflection}"
    );
}

#[test]
fn aisc_case_7_simple_beam_central_point_load() {
    // M = PL/4 at the load, Δ = PL³/48EI.
    let (p, l, ei) = (30.0, 4.0, 18_000.0);
    let deflection = span_deflection_with_point_loads(l, 0.0, &[(l / 2.0, p)], 0.0, 0.0, ei);
    assert!(
        close(deflection, p * l.powi(3) / (48.0 * ei), 1e-3),
        "{deflection}"
    );
}

#[test]
fn aisc_case_29_two_equal_spans_uniform_load() {
    // M_B = −wL²/8; R_A = 3wL/8, R_B = 10wL/8; M+ = 9wL²/128;
    // Δmax = wL⁴/185EI at 0.4215L.
    let (w, l, ei) = (10.0, 4.0, 20_000.0);
    let ends = continuous_beam(&[(l, w, ei), (l, w, ei)]);
    let m_b = ends[0].1;
    assert!(close(m_b, -w * l * l / 8.0, 1e-9));
    assert!(close(ends[1].0, m_b, 1e-9));
    let r_a = left_shear(l, w, 0.0, m_b);
    let r_b = (w * l - r_a) * 2.0;
    assert!(close(r_a, 3.0 * w * l / 8.0, 1e-9));
    assert!(close(r_b, 10.0 * w * l / 8.0, 1e-9));
    assert!(close(
        span_moment(l, w, 0.0, m_b),
        9.0 * w * l * l / 128.0,
        1e-9
    ));
    let deflection = span_deflection(l, w, 0.0, m_b, ei);
    assert!(
        close(deflection, w * l.powi(4) / (185.0 * ei), 5e-3),
        "{deflection}"
    );
}

#[test]
fn three_equal_spans_uniform_load_coefficients() {
    // M_B = M_C = −0.100wL²; R = 0.400, 1.100, 1.100, 0.400 wL;
    // M+ = 0.080wL² in the end spans and 0.025wL² in the middle one.
    let (w, l, ei) = (8.0, 3.5, 15_000.0);
    let ends = continuous_beam(&[(l, w, ei), (l, w, ei), (l, w, ei)]);
    let m_b = ends[0].1;
    assert!(close(m_b, -0.100 * w * l * l, 1e-9));
    assert!(close(ends[2].0, -0.100 * w * l * l, 1e-9));
    let r_a = left_shear(l, w, 0.0, m_b);
    let r_b = (w * l - r_a) + left_shear(l, w, ends[1].0, ends[1].1);
    assert!(close(r_a, 0.400 * w * l, 1e-9));
    assert!(close(r_b, 1.100 * w * l, 1e-9));
    assert!(close(span_moment(l, w, 0.0, m_b), 0.080 * w * l * l, 1e-9));
    assert!(close(
        span_moment(l, w, ends[1].0, ends[1].1),
        0.025 * w * l * l,
        1e-9
    ));
}

#[test]
fn aisc_case_31_two_equal_spans_central_point_loads() {
    // A point load P at the centre of each span: M_B = −3PL/16,
    // R_A = 5P/16, R_B = 11P/8.
    let (p, l, ei) = (20.0, 5.0, 30_000.0);
    let loads = vec![vec![(l / 2.0, p)], vec![(l / 2.0, p)]];
    let ends = continuous_beam_with_point_loads(&[(l, 0.0, ei), (l, 0.0, ei)], &loads);
    let m_b = ends[0].1;
    assert!(close(m_b, -3.0 * p * l / 16.0, 1e-9));
    let r_a = p / 2.0 + m_b / l;
    assert!(close(r_a, 5.0 * p / 16.0, 1e-9));
    assert!(close(2.0 * (p - r_a), 11.0 * p / 8.0, 1e-9));
}

#[test]
fn branson_inertia_follows_nbr_6118_17_3_2_1_1() {
    // I_eq = (Mr/Ma)³·Ic + [1 − (Mr/Ma)³]·I_II ≤ Ic, with
    // Mr = α·fct·Ic/yt, α = 1.5, fct = 0.3·fck^(2/3) MPa.
    let (b, h, fck): (f64, f64, f64) = (0.14, 0.40, 25.0);
    let e = 0.85 * 5600.0 * fck.sqrt() * 1000.0;
    let ic = b * h.powi(3) / 12.0;
    let m_r = 1.5 * 0.3 * fck.powf(2.0 / 3.0) * 1000.0 * ic / (h / 2.0);
    let below = effective_beam_stiffness(b, h, fck, e, m_r * 0.8, m_r * 0.8);
    assert!(close(below.m_r_knm, m_r, 1e-9));
    assert!(close(below.i_eq_m4, ic, 1e-12), "uncracked below Mr");
    let ma = 2.0 * m_r;
    let above = effective_beam_stiffness(b, h, fck, e, ma, ma);
    let r3 = (m_r / ma).powi(3);
    let expected = r3 * ic + (1.0 - r3) * above.i_cracked_m4;
    assert!(close(above.i_eq_m4, expected, 1e-9));
    assert!(above.i_cracked_m4 < above.i_eq_m4 && above.i_eq_m4 < ic);
}
