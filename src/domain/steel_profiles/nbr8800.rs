//! Preliminary ABNT NBR 8800 verification for rolled and hollow steel beams and columns.
//!
//! Uses ABNT NBR 8800 partial resistance factor `γa1 = 1.10`, load factor `1.40` (consistent with
//! Trazo's preliminary structural load envelope when full NBR 8681 combinations are not passed
//! explicitly), Annex G bending resistance (lateral-torsional, flange and web local buckling),
//! shear capacity, and §5.3 flexural buckling curve for axial compression.
//!
//! The beam bending check covers what Annex G gives formulas for and the section library can
//! describe: rolled doubly symmetric I/H and rolled channels `U` bent about the major axis (the
//! channel taken as loaded without torsion, as Tabela G.1 requires), and rectangular or circular
//! hollow sections. It takes `Cb = 1,0`, since it sees the peak moment and not the diagram between
//! bracings. Cold-formed sheets (ABNT NBR 14762), angles, tees and slender webs (Annex H) are
//! refused rather than given a resistance.

use std::f64::consts::PI;

use super::{STEEL_E_MPA, SectionProfile, Shape, SteelGrade};

/// Partial resistance factor for yielding/instability in NBR 8800 Table 3 (`γa1`).
pub const GAMMA_A1: f64 = 1.10;
/// Deflection limit `L/350` for steel floor/roof beams under frequent/service loads (NBR 8800 Annex C).
pub const BEAM_DEFLECTION_RATIO: f64 = 350.0;
/// Maximum compression slenderness `KL/r` per NBR 8800 §5.3.4.
pub const MAX_COMPRESSION_SLENDERNESS: f64 = 200.0;
/// Moment gradient factor of the lateral-torsional check: the value NBR 8800 §5.4.2.3 always
/// permits, because the check knows only the peak moment of the span.
pub const LTB_CB: f64 = 1.0;
/// Residual stress of rolled sections, `σr = 0,30·fy` (NBR 8800 Tabela G.1, nota 1).
const RESIDUAL_STRESS_RATIO: f64 = 0.30;
/// Ceiling `MRk ≤ 1,50·W·fy` on any bending resistance (NBR 8800 §5.4.2.2).
const ELASTIC_MODULUS_CAP: f64 = 1.50;

/// Limit state that sets a beam's bending resistance (NBR 8800 Anexo G).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexureMode {
    /// Plastic moment (or the `1,50·W·fy` ceiling): no buckling mode reduces it.
    Yielding,
    /// Lateral-torsional buckling (FLT).
    LateralTorsional,
    /// Local buckling of the compression flange (FLM).
    FlangeLocal,
    /// Local buckling of the web (FLA).
    WebLocal,
    /// Local buckling of a circular tube wall.
    TubeWall,
}

impl FlexureMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Yielding => "plastificação da seção",
            Self::LateralTorsional => "flambagem lateral com torção (FLT)",
            Self::FlangeLocal => "flambagem local da mesa (FLM)",
            Self::WebLocal => "flambagem local da alma (FLA)",
            Self::TubeWall => "flambagem local da parede do tubo",
        }
    }
}

/// Where a slenderness `λ` falls against its limits `λp` and `λr`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BucklingRegime {
    /// `λ ≤ λp`: the plastic moment holds.
    Plastic,
    /// `λp < λ ≤ λr`: straight line from `Mpl` down to `Mr`.
    Inelastic,
    /// `λ > λr`: elastic critical moment `Mcr`.
    Elastic,
}

impl BucklingRegime {
    pub fn label(self) -> &'static str {
        match self {
            Self::Plastic => "sem redução, λ ≤ λp",
            Self::Inelastic => "inelástico, λp < λ ≤ λr",
            Self::Elastic => "elástico, λ > λr",
        }
    }
}

/// Lateral-torsional buckling of a beam (NBR 8800 Anexo G, FLT).
#[derive(Clone, Debug, PartialEq)]
pub struct LtbCheck {
    /// Unbraced length of the compression flange `Lb` (m).
    pub lb_m: f64,
    /// Length `Lp` (m) up to which the plastic moment holds.
    pub lp_m: f64,
    /// Length `Lr` (m) beyond which the buckling is elastic.
    pub lr_m: f64,
    /// Moment gradient factor `Cb`.
    pub cb: f64,
    pub regime: BucklingRegime,
    /// Design resistance to lateral-torsional buckling alone, `MRd,FLT` (kN·m).
    pub mrd_knm: f64,
    /// `Msd / MRd,FLT`.
    pub ratio: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SteelBeamCheck {
    pub beam_id: u64,
    pub label: String,
    pub profile_name: String,
    pub grade_label: String,
    pub length_m: f64,
    pub mass_kg_m: f64,
    /// Design bending moment demand `Msd` (kN·m).
    pub msd_knm: f64,
    /// Design bending resistance `MRd` (kN·m): the least of the Annex G limit states (0 when the
    /// section is refused).
    pub mrd_knm: f64,
    /// Design shear demand `Vsd` (kN).
    pub vsd_kn: f64,
    /// Design shear resistance `VRd` (kN).
    pub vrd_kn: f64,
    /// Service deflection using steel `Es·Ix` (mm).
    pub deflection_mm: f64,
    pub deflection_limit_mm: f64,
    /// Flange and web (or tube wall) slenderness at most `λp`.
    pub compact: bool,
    /// Limit state that sets `MRd`.
    pub governing: FlexureMode,
    /// Lateral-torsional buckling, for the sections where it applies.
    pub ltb: Option<LtbCheck>,
    /// Why the bending check refuses this section, when the method does not cover it.
    pub out_of_scope: Option<String>,
    /// `Msd / MRd` (infinite when the section is refused).
    pub flexure_ratio: f64,
    pub shear_ratio: f64,
    pub deflection_ratio: f64,
}

impl SteelBeamCheck {
    pub fn ok(&self) -> bool {
        self.out_of_scope.is_none()
            && self.flexure_ratio <= 1.0 + 1e-9
            && self.shear_ratio <= 1.0 + 1e-9
            && self.deflection_ratio <= 1.0 + 1e-9
    }

    pub fn max_utilization(&self) -> f64 {
        self.flexure_ratio
            .max(self.shear_ratio)
            .max(self.deflection_ratio)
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
    /// Design axial compression `Nsd` (kN).
    pub nsd_kn: f64,
    /// Design axial buckling resistance `NcRd` (kN, NBR 8800 §5.3).
    pub ncrd_kn: f64,
    /// Slenderness `KL / r_min`.
    pub slenderness: f64,
    /// Non-dimensional slenderness `λ0`.
    pub lambda0: f64,
    /// Buckling reduction factor `χ`.
    pub chi: f64,
    pub axial_ratio: f64,
    pub slenderness_ratio: f64,
}

impl SteelColumnCheck {
    pub fn ok(&self) -> bool {
        self.axial_ratio <= 1.0 + 1e-9 && self.slenderness_ratio <= 1.0 + 1e-9
    }
}

/// One section's bending limit states, before the `1,50·W·fy` ceiling and `γa1`.
struct BendingLimits {
    /// Nominal resistance `MRk` (N·mm) of each buckling limit state that applies.
    limits: Vec<(FlexureMode, f64)>,
    /// Lateral-torsional terms, when that limit state applies.
    ltb: Option<LtbTerms>,
    compact: bool,
}

/// Lateral-torsional terms of Annex G in lengths (mm) and N·mm.
struct LtbTerms {
    lp_mm: f64,
    lr_mm: f64,
    mrk_nmm: f64,
    regime: BucklingRegime,
}

/// Nominal resistance of one limit state (NBR 8800 Anexo G, G.2.1): `Mpl` up to `λp`, a straight
/// line down to `Mr` at `λr` (scaled by `Cb` for FLT), then `Mcr`; never above `Mpl`.
fn nominal_moment(
    lambda: f64,
    lambda_p: f64,
    lambda_r: f64,
    mpl: f64,
    mr: f64,
    mcr: f64,
    cb: f64,
) -> (f64, BucklingRegime) {
    if lambda <= lambda_p {
        (mpl, BucklingRegime::Plastic)
    } else if lambda <= lambda_r {
        let m = cb * (mpl - (mpl - mr) * (lambda - lambda_p) / (lambda_r - lambda_p));
        (m.min(mpl), BucklingRegime::Inelastic)
    } else {
        (mcr.min(mpl), BucklingRegime::Elastic)
    }
}

fn slender_web(profile: &SectionProfile, lambda: f64, lambda_r: f64) -> String {
    format!(
        "{}: alma esbelta (h/tw = {lambda:.0} > λr = {lambda_r:.0}); viga de alma esbelta segue o Anexo H da ABNT NBR 8800, que esta verificação não cobre.",
        profile.name
    )
}

/// Effective elastic modulus `Wef` (mm³) of a rectangular tube whose compression flange keeps
/// only its effective width `bef` (NBR 8800 Anexo F, F.3.2, `ca = 0,38`, `σ = fy`).
fn rhs_effective_modulus_mm3(profile: &SectionProfile, fy: f64, b_flat: f64) -> f64 {
    let t = profile.thickness_mm;
    let root = (STEEL_E_MPA / fy).sqrt();
    let lambda = b_flat / t;
    let bef = if lambda <= 1.40 * root {
        b_flat
    } else {
        (1.92 * t * root * (1.0 - 0.38 / lambda * root)).min(b_flat)
    };
    let (b, h) = (profile.width_mm, profile.depth_mm);
    let web_h = (h - 2.0 * t).max(0.0);
    // (area, centroid height, own inertia) of each wall; the compression flange is on top.
    let top_w = b - (b_flat - bef);
    let walls = [
        (top_w * t, 0.5 * (h - t), top_w * t.powi(3) / 12.0),
        (b * t, -0.5 * (h - t), b * t.powi(3) / 12.0),
        (2.0 * t * web_h, 0.0, 2.0 * t * web_h.powi(3) / 12.0),
    ];
    let area: f64 = walls.iter().map(|w| w.0).sum();
    let y_bar = walls.iter().map(|w| w.0 * w.1).sum::<f64>() / area;
    let inertia: f64 = walls
        .iter()
        .map(|w| w.2 + w.0 * (w.1 - y_bar).powi(2))
        .sum();
    inertia / (0.5 * h + y_bar.abs())
}

/// Annex G limit states of a section bent about its major axis, or why the method refuses it.
fn bending_limits(profile: &SectionProfile, fy: f64, lb_mm: f64) -> Result<BendingLimits, String> {
    let e = STEEL_E_MPA;
    let root = (e / fy).sqrt();
    let w = profile.wx_mm3();
    let mpl = profile.zx_mm3() * fy;
    let sigma_r = RESIDUAL_STRESS_RATIO * fy;
    if profile.is_cold_formed() {
        return Err(format!(
            "{} é perfil formado a frio: a ABNT NBR 8800 não o cobre; dimensione-o pela ABNT NBR 14762.",
            profile.name
        ));
    }
    match profile.shape {
        Shape::I | Shape::U => {
            let (tf, tw) = (profile.flange_mm, profile.web_mm);
            // FLM: half flange of the I, whole flange of the channel (rolled: kc not needed).
            let b = if profile.shape == Shape::I {
                0.5 * profile.width_mm
            } else {
                profile.width_mm
            };
            let lambda_f = b / tf;
            let (flm, flm_regime) = nominal_moment(
                lambda_f,
                0.38 * root,
                0.83 * (e / (fy - sigma_r)).sqrt(),
                mpl,
                (fy - sigma_r) * w,
                0.69 * e * w / lambda_f.powi(2),
                1.0,
            );
            // FLA: clear web of the rolled section, between the root fillets.
            let lambda_w = (profile.depth_mm - 2.0 * (tf + profile.radius_mm)) / tw;
            let lambda_rw = 5.70 * root;
            if lambda_w > lambda_rw {
                return Err(slender_web(profile, lambda_w, lambda_rw));
            }
            let (fla, fla_regime) = nominal_moment(
                lambda_w,
                3.76 * root,
                lambda_rw,
                mpl,
                fy * w,
                f64::INFINITY,
                1.0,
            );
            // FLT.
            let iy = profile.iy_mm4();
            let j = profile.torsion_j_mm4();
            let cw = profile.warping_cw_mm6();
            let ry = profile.ry_mm();
            if !(iy > 0.0 && j > 0.0 && cw > 0.0 && ry > 0.0) {
                return Err(format!(
                    "{}: geometria insuficiente para a flambagem lateral com torção.",
                    profile.name
                ));
            }
            let mr = (fy - sigma_r) * w;
            let beta1 = mr / (e * j);
            let lambda_p = 1.76 * root;
            let lambda_r = 1.38 * (iy * j).sqrt() / (ry * j * beta1)
                * (1.0 + (1.0 + 27.0 * cw * beta1.powi(2) / iy).sqrt()).sqrt();
            let mcr = LTB_CB * PI.powi(2) * e * iy / lb_mm.powi(2)
                * (cw / iy * (1.0 + 0.039 * j * lb_mm.powi(2) / cw)).sqrt();
            let (flt, flt_regime) =
                nominal_moment(lb_mm / ry, lambda_p, lambda_r, mpl, mr, mcr, LTB_CB);
            Ok(BendingLimits {
                limits: vec![
                    (FlexureMode::LateralTorsional, flt),
                    (FlexureMode::FlangeLocal, flm),
                    (FlexureMode::WebLocal, fla),
                ],
                ltb: Some(LtbTerms {
                    lp_mm: lambda_p * ry,
                    lr_mm: lambda_r * ry,
                    mrk_nmm: flt,
                    regime: flt_regime,
                }),
                compact: flm_regime == BucklingRegime::Plastic
                    && fla_regime == BucklingRegime::Plastic,
            })
        }
        Shape::Rhs => {
            let t = profile.thickness_mm;
            // Flat widths taken as the outer dimension less 3t (NBR 8800 Tabela G.1, nota 7).
            let b_flat = profile.width_mm - 3.0 * t;
            let lambda_f = b_flat / t;
            let wef = rhs_effective_modulus_mm3(profile, fy, b_flat);
            let (flm, flm_regime) = nominal_moment(
                lambda_f,
                1.12 * root,
                1.40 * root,
                mpl,
                fy * wef,
                fy * wef.powi(2) / w,
                1.0,
            );
            let lambda_w = (profile.depth_mm - 3.0 * t) / t;
            let lambda_rw = 5.70 * root;
            if lambda_w > lambda_rw {
                return Err(slender_web(profile, lambda_w, lambda_rw));
            }
            let (fla, fla_regime) = nominal_moment(
                lambda_w,
                3.76 * root,
                lambda_rw,
                mpl,
                fy * w,
                f64::INFINITY,
                1.0,
            );
            let mut limits = vec![
                (FlexureMode::FlangeLocal, flm),
                (FlexureMode::WebLocal, fla),
            ];
            // FLT only when bent about the major axis of a tube that is not square.
            let ltb = (profile.depth_mm > profile.width_mm + 1e-6).then(|| {
                let sqrt_ja = (profile.torsion_j_mm4() * profile.area_mm2()).sqrt();
                let ry = profile.ry_mm();
                let mr = (fy - sigma_r) * w;
                let lambda = lb_mm / ry;
                let lambda_p = 0.13 * e * sqrt_ja / mpl;
                let lambda_r = 2.00 * e * sqrt_ja / mr;
                let mcr = 2.00 * LTB_CB * e * sqrt_ja / lambda.max(1e-9);
                let (flt, regime) =
                    nominal_moment(lambda, lambda_p, lambda_r, mpl, mr, mcr, LTB_CB);
                LtbTerms {
                    lp_mm: lambda_p * ry,
                    lr_mm: lambda_r * ry,
                    mrk_nmm: flt,
                    regime,
                }
            });
            if let Some(terms) = &ltb {
                limits.push((FlexureMode::LateralTorsional, terms.mrk_nmm));
            }
            Ok(BendingLimits {
                limits,
                ltb,
                compact: flm_regime == BucklingRegime::Plastic
                    && fla_regime == BucklingRegime::Plastic,
            })
        }
        Shape::Chs => {
            let lambda = profile.width_mm / profile.thickness_mm;
            let (lambda_p, lambda_r, lambda_max) = (0.07 * e / fy, 0.31 * e / fy, 0.45 * e / fy);
            if lambda > lambda_max {
                return Err(format!(
                    "{}: tubo com D/t = {lambda:.0} acima de 0,45·E/fy = {lambda_max:.0}, fora do campo da ABNT NBR 8800.",
                    profile.name
                ));
            }
            let mrk = if lambda <= lambda_p {
                mpl
            } else if lambda <= lambda_r {
                (0.021 * e / lambda + fy) * w
            } else {
                0.33 * e * w / lambda
            };
            Ok(BendingLimits {
                limits: vec![(FlexureMode::TubeWall, mrk.min(mpl))],
                ltb: None,
                compact: lambda <= lambda_p,
            })
        }
        Shape::Ue | Shape::L | Shape::T => Err(format!(
            "{}: vigas de perfil {} não são cobertas por esta verificação da ABNT NBR 8800 (só perfis I/H e U laminados e tubos); escolha outro perfil ou dimensione-a em programa específico.",
            profile.name,
            profile.shape.word()
        )),
    }
}

/// Runs ABNT NBR 8800 preliminary beam check.
#[allow(clippy::too_many_arguments)]
pub fn check_steel_beam(
    beam_id: u64,
    label: &str,
    profile: &SectionProfile,
    grade: SteelGrade,
    length_m: f64,
    msd_knm: f64,
    vsd_kn: f64,
    deflection_mm: f64,
    unbraced_fraction: f64,
) -> SteelBeamCheck {
    let fy = grade.fy_mpa();
    let area_m2 = profile.area_m2();
    let ceiling_nmm = (profile.zx_mm3() * fy).min(ELASTIC_MODULUS_CAP * profile.wx_mm3() * fy);
    let design_knm = |mrk_nmm: f64| (mrk_nmm.min(ceiling_nmm) * 1e-6 / GAMMA_A1).max(1e-6);
    let lb_m = length_m * unbraced_fraction.clamp(0.05, 1.0);

    let (mrd_knm, governing, compact, ltb, out_of_scope) =
        match bending_limits(profile, fy, lb_m * 1000.0) {
            Ok(bending) => {
                let (governing, mrk_nmm) = bending.limits.iter().fold(
                    (FlexureMode::Yielding, ceiling_nmm),
                    |best, &(mode, m)| {
                        if m < best.1 { (mode, m) } else { best }
                    },
                );
                let ltb = bending.ltb.map(|terms| {
                    let mrd = design_knm(terms.mrk_nmm);
                    LtbCheck {
                        lb_m,
                        lp_m: terms.lp_mm * 1e-3,
                        lr_m: terms.lr_mm * 1e-3,
                        cb: LTB_CB,
                        regime: terms.regime,
                        mrd_knm: mrd,
                        ratio: msd_knm.abs() / mrd,
                    }
                });
                (design_knm(mrk_nmm), governing, bending.compact, ltb, None)
            }
            Err(reason) => (0.0, FlexureMode::Yielding, false, None, Some(reason)),
        };
    let flexure_ratio = if out_of_scope.is_some() {
        f64::INFINITY
    } else {
        msd_knm.abs() / mrd_knm
    };

    let aw_m2 = match profile.shape {
        Shape::I | Shape::U | Shape::Ue => {
            let web_t = if profile.web_mm > 0.0 {
                profile.web_mm
            } else {
                profile.thickness_mm
            };
            (profile.depth_mm * web_t) * 1e-6
        }
        Shape::Rhs => (2.0 * profile.depth_mm * profile.thickness_mm) * 1e-6,
        Shape::Chs => area_m2 * 0.50,
        Shape::L | Shape::T => (profile.depth_mm * profile.web_mm.max(profile.thickness_mm)) * 1e-6,
    };
    let vrd_kn = (0.60 * aw_m2 * fy * 1000.0 / GAMMA_A1).max(0.1);
    let deflection_limit_mm = (length_m * 1000.0 / BEAM_DEFLECTION_RATIO).max(1.0);

    SteelBeamCheck {
        beam_id,
        label: label.to_owned(),
        profile_name: profile.name.clone(),
        grade_label: grade.label().to_owned(),
        length_m,
        mass_kg_m: profile.mass_kg_m(),
        msd_knm,
        mrd_knm,
        vsd_kn,
        vrd_kn,
        deflection_mm,
        deflection_limit_mm,
        compact,
        governing,
        ltb,
        out_of_scope,
        flexure_ratio,
        shear_ratio: vsd_kn.abs() / vrd_kn,
        deflection_ratio: deflection_mm.abs() / deflection_limit_mm,
    }
}

/// Runs ABNT NBR 8800 §5.3 axial compression buckling check.
pub fn check_steel_column(
    column_id: u64,
    label: &str,
    profile: &SectionProfile,
    grade: SteelGrade,
    height_m: f64,
    buckling_k: f64,
    nsd_kn: f64,
) -> SteelColumnCheck {
    let fy = grade.fy_mpa();
    let ag_m2 = profile.area_m2();
    let k = buckling_k.clamp(0.5, 2.5);
    let r_min = profile.r_min_m().max(0.002);
    let slenderness = (k * height_m) / r_min;
    let ne_kn = std::f64::consts::PI.powi(2) * (STEEL_E_MPA * 1000.0) * ag_m2
        / slenderness.max(1.0).powi(2);
    let npl_kn = ag_m2 * fy * 1000.0;
    let lambda0 = (npl_kn / ne_kn.max(1e-6)).sqrt();
    let chi = if lambda0 <= 1.5 {
        0.658_f64.powf(lambda0.powi(2))
    } else {
        0.877 / lambda0.powi(2)
    };
    let ncrd_kn = (chi * npl_kn / GAMMA_A1).max(0.1);

    SteelColumnCheck {
        column_id,
        label: label.to_owned(),
        profile_name: profile.name.clone(),
        grade_label: grade.label().to_owned(),
        height_m,
        mass_kg_m: profile.mass_kg_m(),
        nsd_kn,
        ncrd_kn,
        slenderness,
        lambda0,
        chi,
        axial_ratio: nsd_kn.max(0.0) / ncrd_kn,
        slenderness_ratio: slenderness / MAX_COMPRESSION_SLENDERNESS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::steel_profiles::catalog;

    #[test]
    fn catalog_masses_and_geometry_match_standards() {
        for (name, target_kg) in [
            ("IPE 300", 42.2),
            ("HEA 300", 88.3),
            ("HEB 300", 117.0),
            ("HEB 100", 20.4),
            ("W 200x19.3", 19.3),
            ("W 250x25.3", 25.3),
            ("HP 250x62.0", 62.0),
        ] {
            let p = catalog::lookup(name).expect("profile in catalog");
            p.validate().expect("valid profile geometry");
            let mass = p.mass_kg_m();
            assert!(
                (mass - target_kg).abs() / target_kg < 0.035,
                "{name}: calculated {mass:.2} kg/m vs target {target_kg}"
            );
        }
        assert!(catalog::lookup("he 200 a").is_some());
        assert!(catalog::lookup("Ue 140x40x12x1.25").is_some());
        assert!(catalog::lookup("RHS 150x100x4.75").is_some());
        assert!(catalog::lookup("CHS 168.3x6.3").is_some());
        assert!(catalog::lookup("XYZ 999").is_none());
    }

    #[test]
    fn all_catalog_profiles_have_positive_area_and_pieces() {
        for name in catalog::all_names() {
            let p = catalog::lookup(name).expect("catalog lookup");
            p.validate().expect("valid section");
            assert!(p.area_m2() > 0.0, "{name}");
            assert!(p.ix_mm4() > 0.0, "{name}");
            assert!(p.iy_mm4() > 0.0, "{name}");
            assert!(!p.pieces_m().is_empty(), "{name}");
        }
    }

    #[test]
    fn nbr8800_beam_and_column_checks_produce_sensible_capacities() {
        let beam = catalog::lookup("W 250x25.3").expect("beam");
        let res = check_steel_beam(
            1,
            "V1",
            &beam,
            SteelGrade::A572Gr50,
            5.0,
            45.0,
            55.0,
            8.0,
            0.25,
        );
        assert!(res.mrd_knm > 75.0 && res.mrd_knm < 130.0);
        assert!(res.vrd_kn > 150.0);
        assert!(res.ok());
        // Lb = 1,25 m sits between Lp and Lr: independent Annex G value 87,7 kN·m.
        let ltb = res.ltb.as_ref().expect("FLT applies to I sections");
        assert_eq!(ltb.regime, BucklingRegime::Inelastic);
        assert!((res.mrd_knm - 87.66).abs() < 0.5, "MRd {}", res.mrd_knm);

        let col = catalog::lookup("HP 200x53.0").expect("column");
        let cres = check_steel_column(1, "P1", &col, SteelGrade::A572Gr50, 3.0, 1.0, 450.0);
        assert!(cres.ncrd_kn > 1000.0);
        assert!(cres.ok());
    }

    fn unbraced_beam(name: &str, grade: SteelGrade, span_m: f64, msd_knm: f64) -> SteelBeamCheck {
        let profile = catalog::lookup(name).expect("catalog profile");
        check_steel_beam(1, "V", &profile, grade, span_m, msd_knm, 1.0, 1.0, 1.0)
    }

    /// Reference values computed apart from Trazo with the NBR 8800 Anexo G formulas on the same
    /// plate geometry, `Cb = 1`: `MRd,FLT / (Mpl/γa1)` of W 200x19.3 in A572 Gr.50.
    #[test]
    fn lateral_torsional_buckling_follows_annex_g_past_the_old_045_floor() {
        let profile = catalog::lookup("W 200x19.3").expect("beam");
        let mpl_design = profile.zx_mm3() * 345.0 * 1e-6 / GAMMA_A1;
        let mut last = f64::INFINITY;
        for (span, expected, regime) in [
            (0.8, 1.0, BucklingRegime::Plastic),
            (2.0, 0.778, BucklingRegime::Inelastic),
            (3.0, 0.556, BucklingRegime::Elastic),
            (4.0, 0.369, BucklingRegime::Elastic),
            (6.0, 0.220, BucklingRegime::Elastic),
            (10.0, 0.123, BucklingRegime::Elastic),
        ] {
            let res = unbraced_beam("W 200x19.3", SteelGrade::A572Gr50, span, 10.0);
            let ltb = res.ltb.as_ref().expect("FLT applies to I sections");
            let factor = ltb.mrd_knm / mpl_design;
            assert!(
                (factor - expected).abs() < 0.01,
                "Lb = {span} m: factor {factor:.3}, Annex G {expected}"
            );
            assert_eq!(ltb.regime, regime, "Lb = {span} m");
            assert!((ltb.lp_m - 0.913).abs() < 0.01 && (ltb.lr_m - 2.831).abs() < 0.02);
            assert!((ltb.ratio - 10.0 / ltb.mrd_knm).abs() < 1e-9);
            // FLT governs once it reduces anything: the section is compact.
            assert!(res.compact);
            let expected_mode = if regime == BucklingRegime::Plastic {
                FlexureMode::Yielding
            } else {
                FlexureMode::LateralTorsional
            };
            assert_eq!(res.governing, expected_mode, "Lb = {span} m");
            assert!((res.mrd_knm - ltb.mrd_knm).abs() < 1e-9);
            assert!(ltb.mrd_knm <= last);
            last = ltb.mrd_knm;
        }
        // A demand the old 0,45 floor accepted now fails: 20 kN·m on 6 m unbraced.
        let res = unbraced_beam("W 200x19.3", SteelGrade::A572Gr50, 6.0, 20.0);
        assert!(20.0 < 0.45 * mpl_design);
        assert!(!res.ok());
        assert!(res.ltb.as_ref().is_some_and(|l| l.ratio > 1.5));
    }

    #[test]
    fn bracing_the_compression_flange_restores_the_plastic_moment() {
        let profile = catalog::lookup("W 310x38.7").expect("beam");
        let free = check_steel_beam(
            1,
            "V",
            &profile,
            SteelGrade::A572Gr50,
            4.0,
            1.0,
            1.0,
            1.0,
            1.0,
        );
        let ltb = free.ltb.as_ref().expect("FLT");
        assert_eq!(ltb.regime, BucklingRegime::Inelastic);
        let mpl_design = profile.zx_mm3() * 345.0 * 1e-6 / GAMMA_A1;
        assert!((ltb.mrd_knm / mpl_design - 0.700).abs() < 0.01);
        let braced = check_steel_beam(
            1,
            "V",
            &profile,
            SteelGrade::A572Gr50,
            4.0,
            1.0,
            1.0,
            1.0,
            0.25,
        );
        assert_eq!(
            braced.ltb.as_ref().expect("FLT").regime,
            BucklingRegime::Plastic
        );
        assert_eq!(braced.governing, FlexureMode::Yielding);
        assert!((braced.mrd_knm - mpl_design).abs() < 1e-6);
    }

    #[test]
    fn bending_check_refuses_sections_outside_its_method() {
        for (name, grade) in [
            ("Ue 140x40x12x1.25", SteelGrade::Zar230),
            ("U 90x30x0.95", SteelGrade::Zar230),
            ("L 76x6.4", SteelGrade::A36),
        ] {
            let res = unbraced_beam(name, grade, 3.0, 1.0);
            assert!(res.out_of_scope.is_some(), "{name} must be refused");
            assert!(res.flexure_ratio.is_infinite() && !res.ok(), "{name}");
            assert!(res.ltb.is_none(), "{name}");
        }
        assert!(
            unbraced_beam("Ue 140x40x12x1.25", SteelGrade::Zar230, 3.0, 1.0)
                .out_of_scope
                .is_some_and(|why| why.contains("NBR 14762"))
        );

        // A welded-looking I with a slender web belongs to Annex H.
        let slender = SectionProfile {
            shape: Shape::I,
            name: "I 600x3".to_owned(),
            width_mm: 200.0,
            depth_mm: 600.0,
            web_mm: 3.0,
            flange_mm: 12.0,
            thickness_mm: 0.0,
            lip_mm: 0.0,
            radius_mm: 0.0,
            turned: false,
        };
        let res = check_steel_beam(
            1,
            "V",
            &slender,
            SteelGrade::A572Gr50,
            3.0,
            1.0,
            1.0,
            1.0,
            1.0,
        );
        assert!(res.out_of_scope.is_some_and(|why| why.contains("Anexo H")));

        // A rolled channel stays in scope, with lateral-torsional buckling.
        let channel = unbraced_beam("U 152x12.2", SteelGrade::A36, 3.0, 1.0);
        assert!(channel.out_of_scope.is_none());
        assert!(channel.ltb.is_some());
    }

    #[test]
    fn hollow_sections_check_ltb_only_on_rectangular_tubes() {
        let shs = unbraced_beam("SHS 150x150x6.3", SteelGrade::A36, 6.0, 10.0);
        assert!(shs.out_of_scope.is_none() && shs.ltb.is_none());
        assert_eq!(shs.governing, FlexureMode::Yielding);
        assert!(shs.compact && shs.ok());

        let rhs = unbraced_beam("RHS 200x100x6.3", SteelGrade::A36, 3.0, 10.0);
        let ltb = rhs.ltb.as_ref().expect("RHS bent about its major axis");
        assert_eq!(ltb.regime, BucklingRegime::Plastic);
        assert!(ltb.lp_m > 3.0 && ltb.lr_m > ltb.lp_m);

        let chs = unbraced_beam("CHS 168.3x6.3", SteelGrade::A36, 6.0, 10.0);
        assert!(chs.out_of_scope.is_none() && chs.ltb.is_none());
        assert_eq!(chs.governing, FlexureMode::Yielding);
        assert!(chs.compact);
    }
}
