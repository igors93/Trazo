use serde::{Deserialize, Serialize};

use super::{
    ELASTIC_MODULUS_CAP, GAMMA_A1, MAX_COMPRESSION_SLENDERNESS, MIN_COLUMN_BUCKLING_FACTOR, PI,
    RESIDUAL_STRESS_RATIO, STEEL_E_MPA, SectionProfile, Shape, SteelGrade, bending_limits,
    nominal_moment,
};

/// Concurrent design actions for one combination. Compression is positive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteelColumnDemand {
    pub combination: String,
    pub nsd_kn: f64,
    pub mx_sd_knm: f64,
    pub my_sd_knm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnBucklingMode {
    FlexuralX,
    FlexuralY,
    Torsional,
    FlexuralTorsional,
}

impl ColumnBucklingMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::FlexuralX => "flambagem por flexão em x",
            Self::FlexuralY => "flambagem por flexão em y",
            Self::Torsional => "flambagem por torção",
            Self::FlexuralTorsional => "flambagem por flexo-torção",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SteelColumnCheck {
    pub column_id: u64,
    pub label: String,
    pub profile_name: String,
    pub grade_label: String,
    pub height_m: f64,
    pub mass_kg_m: f64,
    pub nsd_kn: f64,
    pub ncrd_kn: f64,
    pub ne_kn: f64,
    pub gross_area_mm2: f64,
    pub effective_area_mm2: f64,
    pub buckling_mode: Option<ColumnBucklingMode>,
    pub slenderness: f64,
    pub lambda0: f64,
    pub chi: f64,
    pub axial_ratio: f64,
    pub slenderness_ratio: f64,
    pub mx_sd_knm: f64,
    pub my_sd_knm: f64,
    pub mx_rd_knm: f64,
    pub my_rd_knm: f64,
    pub governing_combination: Option<String>,
    pub governing_nsd_kn: f64,
    pub interaction_ratio: f64,
    pub out_of_scope: Option<String>,
}

impl SteelColumnCheck {
    pub fn ok(&self) -> bool {
        self.out_of_scope.is_none()
            && self.axial_ratio <= 1.0 + 1e-9
            && self.slenderness_ratio <= 1.0 + 1e-9
            && self.interaction_ratio <= 1.0 + 1e-9
    }

    fn flag(&mut self, reason: String) {
        if let Some(previous) = &mut self.out_of_scope {
            previous.push(' ');
            previous.push_str(&reason);
        } else {
            self.out_of_scope = Some(reason);
        }
    }
}

/// NBR 8800:2024 §5.3.4.2 and Tables 4–5. Returns the ineffective plate area.
fn local_area_loss(b: f64, t: f64, lambda_lim: f64, chi: f64, c1: f64, c2: f64) -> f64 {
    let slenderness = b / t * chi.sqrt();
    if slenderness <= lambda_lim {
        return 0.0;
    }
    let stress_root = c2 * lambda_lim / slenderness;
    let effective_fraction = ((1.0 - c1 * stress_root) * stress_root).clamp(0.0, 1.0);
    b * t * (1.0 - effective_fraction)
}

fn effective_area(profile: &SectionProfile, fy: f64, chi: f64) -> Result<f64, String> {
    let SectionProfile {
        width_mm: b,
        depth_mm: d,
        flange_mm: tf,
        web_mm: tw,
        thickness_mm: t,
        radius_mm: r,
        ..
    } = *profile;
    let root = (STEEL_E_MPA / fy).sqrt();
    let ag = profile.area_mm2();
    let loss = match profile.shape {
        Shape::I | Shape::U => {
            let h = d - 2.0 * (tf + r);
            let web_loss = local_area_loss(h, tw, 1.49 * root, chi, 0.18, 1.31);
            let (outstand, count) = if profile.shape == Shape::I {
                (b / 2.0, 4.0)
            } else {
                (b, 2.0)
            };
            // When the profile geometry provides no root fillets, use the more
            // restrictive flange limit of a welded section of the same dimensions.
            let flange_lim = if r > 0.0 {
                0.56 * root
            } else {
                let kc = (4.0 / (h / tw).sqrt()).clamp(0.35, 0.76);
                0.64 * kc.sqrt() * root
            };
            web_loss + count * local_area_loss(outstand, tf, flange_lim, chi, 0.22, 1.49)
        }
        Shape::T => {
            let flange_lim = if r > 0.0 { 0.56 } else { 0.37 } * root;
            2.0 * local_area_loss(b / 2.0, tf, flange_lim, chi, 0.22, 1.49)
                + local_area_loss(d, tw, 0.75 * root, chi, 0.22, 1.49)
        }
        Shape::Rhs if t > 0.0 => {
            // §5.1.2.2.3(d) gives the approximation when flats are unavailable.
            let limit = 1.40 * root;
            2.0 * (local_area_loss((b - 4.0 * t).max(0.0), t, limit, chi, 0.20, 1.38)
                + local_area_loss((d - 4.0 * t).max(0.0), t, limit, chi, 0.20, 1.38))
        }
        Shape::Chs if t > 0.0 => {
            let diameter_ratio = d / t;
            let material_ratio = STEEL_E_MPA / fy;
            if diameter_ratio > 0.45 * material_ratio {
                return Err("Tubo circular com D/t acima do limite do item 5.3.4.3.".into());
            }
            if diameter_ratio > 0.11 * material_ratio {
                return Ok(ag * (0.038 * material_ratio / diameter_ratio + 2.0 / 3.0));
            }
            0.0
        }
        _ => return Err("Geometria insuficiente para calcular a área efetiva.".into()),
    };
    Ok(ag - loss)
}

/// Smaller coupled eigenvalue, rationalized to avoid cancellation when one load is very large.
fn flexural_torsional_load(flexural: f64, torsional: f64, offset_ratio_sq: f64) -> f64 {
    let sum = flexural + torsional;
    let discriminant =
        (flexural - torsional).powi(2) + 4.0 * flexural * torsional * offset_ratio_sq;
    (2.0 * flexural * torsional) / (sum + discriminant.sqrt())
}

fn elastic_buckling(profile: &SectionProfile, length_mm: f64) -> (f64, ColumnBucklingMode) {
    use ColumnBucklingMode::*;
    let (ix, iy) = (profile.ix_mm4(), profile.iy_mm4());
    let euler = PI.powi(2) * STEEL_E_MPA / length_mm.powi(2);
    let (nex, ney) = (euler * ix, euler * iy);
    let (x_offset, y_offset) = match profile.shape {
        Shape::U => {
            // Thin-walled channel, with the web midline as origin. The centre
            // of shear is outside the web on the side opposite the flanges.
            let b = profile.width_mm - profile.web_mm / 2.0;
            let h = profile.depth_mm - profile.flange_mm;
            let flange = profile.flange_mm;
            let flange_area = b * flange;
            let web_area = h * profile.web_mm;
            let centroid = flange_area * b / (2.0 * flange_area + web_area);
            let shear_centre = 3.0 * flange_area * b / (6.0 * flange_area + web_area);
            (centroid + shear_centre, 0.0)
        }
        Shape::T => {
            // The centre of shear of the thin-walled T is at the plate midline intersection.
            let stem = profile.depth_mm - profile.flange_mm;
            let first_moment = stem * profile.web_mm * (profile.flange_mm + stem) / 2.0;
            let plate_area = stem * profile.web_mm + profile.width_mm * profile.flange_mm;
            (0.0, first_moment / plate_area)
        }
        _ => (0.0, 0.0),
    };
    let r0_sq = (ix + iy) / profile.area_mm2() + x_offset.powi(2) + y_offset.powi(2);
    let nez = (euler * profile.warping_cw_mm6() + 77_000.0 * profile.torsion_j_mm4()) / r0_sq;
    let least = |first: (f64, ColumnBucklingMode), second: (f64, ColumnBucklingMode)| {
        if first.0 <= second.0 { first } else { second }
    };
    let critical = if x_offset != 0.0 {
        least(
            (ney, FlexuralY),
            (
                flexural_torsional_load(nex, nez, x_offset.powi(2) / r0_sq),
                FlexuralTorsional,
            ),
        )
    } else if y_offset != 0.0 {
        least(
            (nex, FlexuralX),
            (
                flexural_torsional_load(ney, nez, y_offset.powi(2) / r0_sq),
                FlexuralTorsional,
            ),
        )
    } else {
        least(least((nex, FlexuralX), (ney, FlexuralY)), (nez, Torsional))
    };
    (critical.0 * 1e-3, critical.1)
}

/// Weak-axis plastic modulus of an I or a channel, from the equal-area line
/// through its web/flanges. The coordinates here are independent of profile turning.
fn open_weak_axis_moduli(profile: &SectionProfile, web_height: f64) -> (f64, f64) {
    let (b, tw, tf) = (profile.width_mm, profile.web_mm, profile.flange_mm);
    let flange_area = 2.0 * b * tf;
    let web_area = web_height * tw;
    let total = flange_area + web_area;
    let web_left = if profile.shape == Shape::I {
        (b - tw) / 2.0
    } else {
        0.0
    };
    let flange_centre = b / 2.0;
    let web_centre = web_left + tw / 2.0;
    let centroid = (flange_area * flange_centre + web_area * web_centre) / total;
    let inertia = flange_area * (b.powi(2) / 12.0 + (flange_centre - centroid).powi(2))
        + web_area * (tw.powi(2) / 12.0 + (web_centre - centroid).powi(2));
    let plastic_axis = if profile.shape == Shape::I {
        flange_centre
    } else if total / 2.0 < (2.0 * tf + web_height) * tw {
        total / (2.0 * (2.0 * tf + web_height))
    } else {
        (total / 2.0 - web_area) / (2.0 * tf)
    };
    let plastic = |left: f64, width: f64, height: f64| {
        let a = plastic_axis - left;
        let inside = a.clamp(0.0, width);
        height * (0.5 * (inside.powi(2) + (width - inside).powi(2)) + width * (a - inside).abs())
    };
    let z = plastic(0.0, b, 2.0 * tf) + plastic(web_left, tw, web_height);
    (inertia / centroid.max(b - centroid), z)
}

fn open_weak_axis_moment(profile: &SectionProfile, fy: f64) -> f64 {
    let e = STEEL_E_MPA;
    let root = (e / fy).sqrt();
    let h = profile.depth_mm - 2.0 * profile.flange_mm;
    let b = if profile.shape == Shape::I {
        profile.width_mm / 2.0
    } else {
        profile.width_mm
    };
    let (wy, zy) = open_weak_axis_moduli(profile, h);
    let lambda = b / profile.flange_mm;
    let mr = (1.0 - RESIDUAL_STRESS_RATIO) * fy * wy;
    let mpl = fy * zy;
    let (flange, _) = nominal_moment(
        lambda,
        0.38 * root,
        0.83 * (e / ((1.0 - RESIDUAL_STRESS_RATIO) * fy)).sqrt(),
        mpl,
        mr,
        0.69 * e * wy / lambda.powi(2),
        1.0,
    );
    // For the channel check both possible compression edges conservatively.
    let web = if profile.shape == Shape::U {
        let flat = h - 2.0 * profile.radius_mm;
        let lost = local_area_loss(flat, profile.web_mm, 1.49 * root, 1.0, 0.18, 1.31);
        fy * open_weak_axis_moduli(profile, h - lost / profile.web_mm).0
    } else {
        mpl
    };
    flange.min(web).min(ELASTIC_MODULUS_CAP * fy * wy)
}

fn bending_resistance(
    profile: &SectionProfile,
    fy: f64,
    length_mm: f64,
    about_y: bool,
) -> Result<f64, String> {
    if about_y && matches!(profile.shape, Shape::I | Shape::U) {
        return Ok(open_weak_axis_moment(profile, fy) * 1e-6 / GAMMA_A1);
    }
    let mut rotated;
    let section = if about_y && profile.shape == Shape::Rhs {
        rotated = profile.clone();
        std::mem::swap(&mut rotated.width_mm, &mut rotated.depth_mm);
        &rotated
    } else {
        profile
    };
    let limits = bending_limits(section, fy, length_mm)?;
    let ceiling = fy * section.zx_mm3().min(ELASTIC_MODULUS_CAP * section.wx_mm3());
    Ok(limits
        .limits
        .iter()
        .fold(ceiling, |moment, &(_, limit)| moment.min(limit))
        * 1e-6
        / GAMMA_A1)
}

fn interaction(axial: f64, bending: f64) -> f64 {
    if axial >= 0.2 {
        axial + (8.0 / 9.0) * bending
    } else {
        axial / 2.0 + bending
    }
}

/// Checks a prismatic column for NBR 8800:2024 §§5.3 and 5.5.1. The model
/// currently supplies a common effective length factor for the three buckling
/// modes. Bending resistance takes the entire height without intermediate bracing.
/// The caller supplies compatible design actions for each combination and flags
/// provisional actions explicitly.
#[allow(clippy::too_many_arguments)]
pub fn check_steel_column_with_demands(
    column_id: u64,
    label: &str,
    profile: &SectionProfile,
    grade: SteelGrade,
    height_m: f64,
    buckling_k: f64,
    demands: &[SteelColumnDemand],
    demand_limitation: Option<String>,
) -> SteelColumnCheck {
    let mut check = SteelColumnCheck {
        column_id,
        label: label.into(),
        profile_name: profile.name.clone(),
        grade_label: grade.label().into(),
        height_m,
        mass_kg_m: 0.0,
        nsd_kn: 0.0,
        ncrd_kn: 0.0,
        ne_kn: 0.0,
        gross_area_mm2: 0.0,
        effective_area_mm2: 0.0,
        buckling_mode: None,
        slenderness: 0.0,
        lambda0: 0.0,
        chi: 0.0,
        axial_ratio: 0.0,
        slenderness_ratio: 0.0,
        mx_sd_knm: 0.0,
        my_sd_knm: 0.0,
        mx_rd_knm: 0.0,
        my_rd_knm: 0.0,
        governing_combination: None,
        governing_nsd_kn: 0.0,
        interaction_ratio: 0.0,
        out_of_scope: None,
    };
    if let Err(reason) = profile.validate() {
        check.flag(reason);
        return check;
    }
    check.mass_kg_m = profile.mass_kg_m();
    check.gross_area_mm2 = profile.area_mm2();
    if profile.is_cold_formed() {
        check.flag(format!(
            "{} é perfil formado a frio de chapa. O dimensionamento do pilar deve seguir a ABNT NBR 14762.",
            profile.name
        ));
        return check;
    }
    if profile.shape == Shape::L {
        check.flag("Pilar de cantoneira simples exige verificação da ligação, excentricidade e eixos principais conforme §5.3.5.4.".into());
        return check;
    }
    let effective_length = 1000.0 * height_m * buckling_k;
    if !height_m.is_finite()
        || height_m <= 0.0
        || !effective_length.is_finite()
        || buckling_k < MIN_COLUMN_BUCKLING_FACTOR
    {
        check.flag(
            "Informe altura positiva e fator de comprimento de flambagem K de pelo menos 0,50."
                .into(),
        );
        return check;
    }
    let fy = grade.fy_mpa();
    let ag = check.gross_area_mm2;
    let (ne, mode) = elastic_buckling(profile, effective_length);
    let slenderness = effective_length / (profile.r_min_m() * 1000.0);
    if !ne.is_finite() || ne <= 0.0 || !slenderness.is_finite() || ag <= 0.0 {
        check.flag("Propriedades da seção insuficientes para a flambagem global.".into());
        return check;
    }
    let lambda0 = (ag * fy * 1e-3 / ne).sqrt();
    let chi = if lambda0 <= 1.5 {
        0.658_f64.powf(lambda0.powi(2))
    } else {
        0.877 / lambda0.powi(2)
    };
    check.ne_kn = ne;
    check.buckling_mode = Some(mode);
    check.slenderness = slenderness;
    check.slenderness_ratio = slenderness / MAX_COMPRESSION_SLENDERNESS;
    check.lambda0 = lambda0;
    check.chi = chi;
    let aef = match effective_area(profile, fy, chi) {
        Ok(area) if area.is_finite() && area > 0.0 => area,
        Ok(_) => {
            check.flag("A área efetiva da seção é inválida.".into());
            return check;
        }
        Err(reason) => {
            check.flag(reason);
            return check;
        }
    };
    check.effective_area_mm2 = aef;
    check.ncrd_kn = chi * aef * fy * 1e-3 / GAMMA_A1;

    if let Some(limitation) = demand_limitation {
        check.flag(limitation);
    }
    if demands.is_empty()
        || demands.iter().any(|case| {
            case.combination.trim().is_empty()
                || ![case.nsd_kn, case.mx_sd_knm, case.my_sd_knm]
                    .into_iter()
                    .all(f64::is_finite)
        })
    {
        check.flag(
            "Informe combinações de cálculo com força axial e momentos válidos nos dois eixos."
                .into(),
        );
        return check;
    }
    check.nsd_kn = demands.iter().map(|case| case.nsd_kn).fold(0.0, f64::max);
    check.axial_ratio = check.nsd_kn / check.ncrd_kn;
    if demands.iter().any(|case| case.nsd_kn < 0.0) {
        check.flag("Combinação com tração exige verificar a área líquida efetiva e a ligação antes de aprovar o pilar.".into());
    }
    for about_y in [false, true] {
        if !demands.iter().any(|case| {
            (if about_y {
                case.my_sd_knm
            } else {
                case.mx_sd_knm
            })
            .abs()
                > 1e-9
        }) {
            continue;
        }
        let axis = if about_y { "y" } else { "x" };
        match bending_resistance(profile, fy, 1000.0 * height_m, about_y) {
            Ok(value) if value.is_finite() && value > 0.0 => {
                if about_y {
                    check.my_rd_knm = value;
                } else {
                    check.mx_rd_knm = value;
                }
            }
            Ok(_) => check.flag(format!("Resistência à flexão no eixo {axis} inválida.")),
            Err(reason) => check.flag(format!("Flexão no eixo {axis}: {reason}")),
        }
    }
    let moment_ratio = |moment: f64, capacity: f64| {
        if moment.abs() <= 1e-9 {
            0.0
        } else if capacity > 0.0 {
            moment.abs() / capacity
        } else {
            f64::INFINITY
        }
    };
    for case in demands.iter().filter(|case| case.nsd_kn >= 0.0) {
        let bending = moment_ratio(case.mx_sd_knm, check.mx_rd_knm)
            + moment_ratio(case.my_sd_knm, check.my_rd_knm);
        let ratio = interaction(case.nsd_kn / check.ncrd_kn, bending);
        if check.governing_combination.is_none() || ratio > check.interaction_ratio {
            check.governing_combination = Some(case.combination.clone());
            check.governing_nsd_kn = case.nsd_kn;
            check.interaction_ratio = ratio;
            check.mx_sd_knm = case.mx_sd_knm;
            check.my_sd_knm = case.my_sd_knm;
        }
    }
    check
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::steel_profiles::catalog;

    fn demand(combination: &str, n: f64, mx: f64, my: f64) -> SteelColumnDemand {
        SteelColumnDemand {
            combination: combination.into(),
            nsd_kn: n,
            mx_sd_knm: mx,
            my_sd_knm: my,
        }
    }

    fn check(
        profile: &SectionProfile,
        height: f64,
        cases: &[SteelColumnDemand],
    ) -> SteelColumnCheck {
        check_steel_column_with_demands(
            1,
            "P1",
            profile,
            SteelGrade::A572Gr50,
            height,
            1.0,
            cases,
            None,
        )
    }

    #[test]
    fn rejects_folded_sheet_column_and_missing_cases() {
        for name in ["Ue 140x40x12x1.25", "U 90x30x0.95"] {
            let profile = catalog::lookup(name).expect("cold-formed section");
            let result = check(&profile, 2.8, &[demand("ELU", 10.0, 0.0, 0.0)]);
            assert!(!result.ok());
            assert!(
                result
                    .out_of_scope
                    .is_some_and(|reason| reason.contains("NBR 14762"))
            );
        }
        let profile = catalog::lookup("HP 200x53.0").expect("rolled column");
        let result = check(&profile, 3.0, &[]);
        assert!(!result.ok());
        assert!(result.ncrd_kn > 0.0);
    }

    #[test]
    fn applies_the_governing_combination_on_both_axes() {
        let profile = catalog::lookup("HP 200x53.0").expect("rolled column");
        let reference = check(&profile, 3.0, &[demand("ELU", 1.0, 1.0, 1.0)]);
        assert!(reference.ok());
        let mx = reference.mx_rd_knm * 0.50;
        let my = reference.my_rd_knm * 0.50;
        let n = reference.ncrd_kn * 0.30;
        let result = check(
            &profile,
            3.0,
            &[
                demand("G+Q", n, mx, my),
                demand("G", reference.ncrd_kn * 0.80, 0.0, 0.0),
            ],
        );
        assert!(!result.ok());
        assert_eq!(result.governing_combination.as_deref(), Some("G+Q"));
        assert!((result.interaction_ratio - (0.30 + 8.0 / 9.0)).abs() < 1e-9);
        assert!((result.axial_ratio - 0.80).abs() < 1e-9);
        let low_axial = check(&profile, 3.0, &[demand("Vento", n / 3.0, mx, my / 2.0)]);
        assert!((low_axial.interaction_ratio - 0.80).abs() < 1e-9);
    }

    #[test]
    fn calculates_torsional_and_flexural_torsional_buckling() {
        let rolled_i = catalog::lookup("W 310x38.7").expect("rolled I section");
        // A thin short section with a wide web develops a small torsional
        // force compared with the Euler loads when warping is weak.
        let rolled_u = catalog::lookup("U 152x12.2").expect("rolled channel");
        let (ne, mode) = elastic_buckling(&rolled_u, 500.0);
        let ne_y = PI.powi(2) * STEEL_E_MPA * rolled_u.iy_mm4() / 500.0_f64.powi(2) * 1e-3;
        assert_eq!(mode, ColumnBucklingMode::FlexuralTorsional);
        assert!(ne < ne_y);
        // A very short T has zero thin-wall warping and its coupled mode
        // approaches the Saint-Venant load; the symmetric I has positive Cw.
        let tee = SectionProfile {
            shape: Shape::T,
            ..rolled_i
        };
        let (tee_ne, tee_mode) = elastic_buckling(&tee, 200.0);
        assert_eq!(tee_mode, ColumnBucklingMode::FlexuralTorsional);
        assert!(tee_ne > 0.0);
        let circular = catalog::lookup("CHS 114.3x4.5").expect("circular tube");
        let (ne_z, tube_mode) = elastic_buckling(&circular, 100.0);
        assert_eq!(tube_mode, ColumnBucklingMode::Torsional);
        let expected = 77_000.0 * circular.area_mm2() * 1e-3;
        assert!((ne_z - expected).abs() < 1e-9);
    }

    #[test]
    fn reduces_the_area_of_slender_plates_and_tubes() {
        let profile = SectionProfile {
            width_mm: 340.0,
            depth_mm: 600.0,
            web_mm: 5.0,
            flange_mm: 8.0,
            radius_mm: 0.0,
            ..catalog::lookup("W 310x38.7").expect("base I section")
        };
        let result = check(&profile, 1.5, &[demand("ELU", 100.0, 0.0, 0.0)]);
        assert!(result.ok());
        assert!(result.effective_area_mm2 < 0.70 * result.gross_area_mm2);
        assert!(
            (result.ncrd_kn - result.chi * result.effective_area_mm2 * 0.345 / GAMMA_A1).abs()
                < 1e-9
        );

        let mut tube = SectionProfile {
            width_mm: 300.0,
            depth_mm: 300.0,
            thickness_mm: 3.0,
            ..catalog::lookup("CHS 114.3x4.5").expect("base circular tube")
        };
        let result = check(&tube, 1.0, &[demand("ELU", 100.0, 0.0, 0.0)]);
        let ratio = 0.038 * STEEL_E_MPA / (345.0 * 100.0) + 2.0 / 3.0;
        assert!((result.effective_area_mm2 / result.gross_area_mm2 - ratio).abs() < 1e-9);
        tube.thickness_mm = 1.0;
        assert!(!check(&tube, 1.0, &[demand("ELU", 100.0, 0.0, 0.0)]).ok());
    }
}
