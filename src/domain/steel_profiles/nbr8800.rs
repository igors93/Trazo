//! Preliminary ABNT NBR 8800 verification for rolled, welded and hollow steel beams and columns.
//!
//! Uses ABNT NBR 8800 partial resistance factor `γa1 = 1.10`, load factor `1.40` (consistent with
//! Trazo's preliminary structural load envelope when full NBR 8681 combinations are not passed
//! explicitly), Annex F/G plastic yielding and shear capacity, and §5.3 flexural buckling curve
//! for axial compression.

use super::{STEEL_E_MPA, SectionProfile, Shape, SteelGrade};

/// Partial resistance factor for yielding/instability in NBR 8800 Table 3 (`γa1`).
pub const GAMMA_A1: f64 = 1.10;
/// Deflection limit `L/350` for steel floor/roof beams under frequent/service loads (NBR 8800 Annex C).
pub const BEAM_DEFLECTION_RATIO: f64 = 350.0;
/// Maximum compression slenderness `KL/r` per NBR 8800 §5.3.4.
pub const MAX_COMPRESSION_SLENDERNESS: f64 = 200.0;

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
    /// Design plastic bending resistance `MRd` (kN·m).
    pub mrd_knm: f64,
    /// Design shear demand `Vsd` (kN).
    pub vsd_kn: f64,
    /// Design shear resistance `VRd` (kN).
    pub vrd_kn: f64,
    /// Service deflection using steel `Es·Ix` (mm).
    pub deflection_mm: f64,
    pub deflection_limit_mm: f64,
    pub compact: bool,
    pub ltb_warning: bool,
    pub flexure_ratio: f64,
    pub shear_ratio: f64,
    pub deflection_ratio: f64,
}

impl SteelBeamCheck {
    pub fn ok(&self) -> bool {
        self.flexure_ratio <= 1.0 + 1e-9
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

/// Checks compact flange/web limits per NBR 8800 Annex G/H (simplified rolled I/H/Rhs criteria).
pub fn is_compact_section(profile: &SectionProfile, fy_mpa: f64) -> bool {
    let ratio_e = (STEEL_E_MPA / fy_mpa.max(100.0)).sqrt();
    match profile.shape {
        Shape::I | Shape::T => {
            let bf_half = profile.width_mm * 0.5;
            let tf = profile.flange_mm.max(0.5);
            let lambda_f = bf_half / tf;
            let lambda_pf = 0.38 * ratio_e;
            let hw = (profile.depth_mm - 2.0 * tf).max(1.0);
            let lambda_w = hw / profile.web_mm.max(0.5);
            let lambda_pw = 3.76 * ratio_e;
            lambda_f <= lambda_pf && lambda_w <= lambda_pw
        }
        Shape::Rhs => {
            let t = profile.thickness_mm.max(0.5);
            let slend = (profile.width_mm.max(profile.depth_mm) - 3.0 * t).max(0.0) / t;
            slend <= 1.12 * ratio_e
        }
        Shape::Chs => {
            let d = profile.width_mm;
            let t = profile.thickness_mm.max(0.5);
            (d / t) <= 0.07 * STEEL_E_MPA / fy_mpa.max(100.0)
        }
        Shape::U => (profile.width_mm / profile.flange_mm.max(0.5)) <= 0.38 * ratio_e,
        Shape::Ue | Shape::L => true,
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
    let zx_m3 = profile.zx_mm3() * 1e-9;
    let wx_m3 = profile.wx_mm3() * 1e-9;
    let compact = is_compact_section(profile, fy);
    let mpl_knm = zx_m3 * fy * 1000.0;
    let mn_nom_knm = if compact {
        mpl_knm
    } else {
        (wx_m3 * fy * 1000.0).min(mpl_knm)
    };
    let lb_m = length_m * unbraced_fraction.clamp(0.05, 1.0);
    let lp_m = 1.76 * (profile.ry_mm() * 1e-3) * (STEEL_E_MPA / fy.max(100.0)).sqrt();
    let ltb_warning = !profile.shape.is_hollow() && lb_m > lp_m * 1.05;
    let ltb_factor = if !ltb_warning {
        1.0
    } else {
        (1.0 - 0.35 * ((lb_m - lp_m) / (2.0 * lp_m).max(0.2))).clamp(0.45, 1.0)
    };
    let mrd_knm = (mn_nom_knm * ltb_factor / GAMMA_A1).max(0.1);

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
        ltb_warning,
        flexure_ratio: msd_knm.abs() / mrd_knm,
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

        let col = catalog::lookup("HP 200x53.0").expect("column");
        let cres = check_steel_column(1, "P1", &col, SteelGrade::A572Gr50, 3.0, 1.0, 450.0);
        assert!(cres.ncrd_kn > 1000.0);
        assert!(cres.ok());
    }
}
