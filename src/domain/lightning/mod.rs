//! Lightning Protection System (SPDA) design and risk assessment following
//! ABNT NBR 5419:2015 Parts 1–4 (`ROADMAP T-41`, Phase 6.6):
//! - Part 2: Equivalent collection area `A_d`, annual direct flashes `N_d`,
//!   loss-of-human-life risk `R1` vs tolerable risk `RT = 1e-5`.
//! - Part 3: Protection class (Nível I–IV), Rolling-Sphere radius `R`
//!   (20 / 30 / 45 / 60 m), Franklin mast coverage radius, Faraday mesh
//!   spacing, down-conductor perimeter spacing, and grounding ring length.
//! - Part 4: Surge Protection Device (DPS / SPD) coordination guidance.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::domain::{codes::KeraunicLevel, model::Project, verdict::Light};

/// SPDA protection class per ABNT NBR 5419-1 / 5419-3 Table 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpdaClass {
    NoneRequired,
    ClassIV,
    ClassIII,
    ClassII,
    ClassI,
}

impl SpdaClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::NoneRequired => "Dispensado (R1 ≤ RT)",
            Self::ClassIV => "Classe IV (Nível IV — R = 60 m)",
            Self::ClassIII => "Classe III (Nível III — R = 45 m)",
            Self::ClassII => "Classe II (Nível II — R = 30 m)",
            Self::ClassI => "Classe I (Nível I — R = 20 m)",
        }
    }

    /// Rolling-sphere radius `R` in metres (NBR 5419-3 Table 2).
    pub fn rolling_sphere_radius_m(self) -> Option<f64> {
        match self {
            Self::NoneRequired => None,
            Self::ClassI => Some(20.0),
            Self::ClassII => Some(30.0),
            Self::ClassIII => Some(45.0),
            Self::ClassIV => Some(60.0),
        }
    }

    /// Faraday mesh maximum cell size `(m × m)` (NBR 5419-3 Table 2).
    pub fn mesh_size_m(self) -> Option<f64> {
        match self {
            Self::NoneRequired => None,
            Self::ClassI => Some(5.0),
            Self::ClassII => Some(10.0),
            Self::ClassIII => Some(15.0),
            Self::ClassIV => Some(20.0),
        }
    }

    /// Typical spacing between perimeter down-conductors in metres (NBR 5419-3 Table 4).
    pub fn down_conductor_spacing_m(self) -> Option<f64> {
        match self {
            Self::NoneRequired => None,
            Self::ClassI => Some(10.0),
            Self::ClassII => Some(10.0),
            Self::ClassIII => Some(15.0),
            Self::ClassIV => Some(20.0),
        }
    }

    /// Probability `P_B` reduction factor of a direct flash causing physical damage.
    pub fn pb_factor(self) -> f64 {
        match self {
            Self::NoneRequired => 1.0,
            Self::ClassIV => 0.2,
            Self::ClassIII => 0.1,
            Self::ClassII => 0.05,
            Self::ClassI => 0.02,
        }
    }
}

/// Complete NBR 5419 SPDA risk & protection report for a project.
#[derive(Clone, Debug, PartialEq)]
pub struct SpdaReport {
    pub length_m: f64,
    pub width_m: f64,
    pub height_m: f64,
    pub perimeter_m: f64,
    pub flash_density_ng: f64,
    pub location_factor_cd: f64,
    pub collection_area_ad_m2: f64,
    pub annual_strikes_nd: f64,
    pub risk_r1_unprotected: f64,
    pub risk_r1_protected: f64,
    pub tolerable_risk_rt: f64,
    pub recommended_class: SpdaClass,
    pub rolling_sphere_radius_m: Option<f64>,
    pub faraday_mesh_m: Option<f64>,
    pub mast_height_above_roof_m: f64,
    pub mast_protection_radius_m: f64,
    pub down_conductors_min: usize,
    pub down_conductor_spacing_m: Option<f64>,
    pub grounding_ring_length_m: f64,
    pub dps_recommendation: String,
    pub light: Light,
    pub summary: String,
}

/// Computes the horizontal protection radius `r_p` of a Franklin mast of total
/// height `h` above ground protecting a roof plane at height `h0` under
/// rolling-sphere radius `R` (NBR 5419-3).
pub fn rolling_sphere_protection_radius(
    mast_top_m: f64,
    protected_plane_m: f64,
    sphere_r_m: f64,
) -> f64 {
    if sphere_r_m <= 0.0 || mast_top_m <= protected_plane_m {
        return 0.0;
    }
    let h = mast_top_m.min(sphere_r_m);
    let h0 = protected_plane_m.min(sphere_r_m);
    let r_top = (h * (2.0 * sphere_r_m - h)).max(0.0).sqrt();
    let r_base = (h0 * (2.0 * sphere_r_m - h0)).max(0.0).sqrt();
    (r_top - r_base).max(0.0)
}

/// Evaluates NBR 5419 SPDA risk and sizing directly from `project` geometry and
/// its site climate keraunic level (`SiteClimate::thunderstorms`).
pub fn analyze_spda(project: &Project) -> SpdaReport {
    // 1. Building envelope (L, W, H) across walls and storeys.
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for w in &project.walls {
        min_x = min_x.min(w.start.x).min(w.end.x);
        max_x = max_x.max(w.start.x).max(w.end.x);
        min_y = min_y.min(w.start.y).min(w.end.y);
        max_y = max_y.max(w.start.y).max(w.end.y);
    }
    let (length_m, width_m) = if min_x.is_finite() && max_x > min_x && max_y > min_y {
        let a = max_x - min_x;
        let b = max_y - min_y;
        (a.max(b), a.min(b))
    } else {
        (10.0, 8.0)
    };

    let storey_height_m: f64 = if project.floors.levels.is_empty() {
        project.wall_height.max(2.8)
    } else {
        project
            .floors
            .levels
            .iter()
            .map(|l| l.elevation_m + l.ceiling_height_m)
            .fold(project.wall_height.max(2.8), f64::max)
    };
    let roof_extra_m = if !project.structure.roofs.is_empty() {
        1.5
    } else {
        0.5
    };
    let height_m = storey_height_m + roof_extra_m;
    let perimeter_m = 2.0 * (length_m + width_m);

    // 2. Ground flash density Ng (flashes/km²/year) from SiteClimate keraunic level.
    let flash_density_ng = match project
        .codes
        .site
        .thunderstorms
        .unwrap_or(KeraunicLevel::Aq3)
    {
        KeraunicLevel::Aq1 => 2.0,
        KeraunicLevel::Aq2 => 5.0,
        KeraunicLevel::Aq3 => 10.0,
    };
    // Urban / suburban location factor Cd (NBR 5419-2 Table A.1: 0.5 surrounded, 1.0 isolated).
    let location_factor_cd = if height_m >= 12.0 { 1.0 } else { 0.5 };

    // 3. Equivalent collection area Ad (NBR 5419-2 Eq. A.2).
    let three_h = 3.0 * height_m;
    let collection_area_ad_m2 =
        length_m * width_m + 2.0 * three_h * (length_m + width_m) + PI * three_h * three_h;
    let annual_strikes_nd = flash_density_ng * collection_area_ad_m2 * location_factor_cd * 1e-6;

    // 4. Risk of loss of human life R1 (NBR 5419-2 simplified residential/building baseline):
    //    R1_unprotected = Nd * (P_A * L_A + P_B * L_B), with typical touch/fire loss factors.
    let loss_factor = if height_m >= 12.0 { 1.2e-2 } else { 4.0e-3 };
    let risk_r1_unprotected = annual_strikes_nd * loss_factor;
    let tolerable_risk_rt = 1.0e-5;

    // Choose lowest SPDA class whose P_B brings R1 <= RT (mandatory Class III+ for H >= 15 m).
    let recommended_class = if risk_r1_unprotected <= tolerable_risk_rt && height_m < 15.0 {
        SpdaClass::NoneRequired
    } else if risk_r1_unprotected * SpdaClass::ClassIV.pb_factor() <= tolerable_risk_rt
        && height_m < 15.0
    {
        SpdaClass::ClassIV
    } else if risk_r1_unprotected * SpdaClass::ClassIII.pb_factor() <= tolerable_risk_rt {
        SpdaClass::ClassIII
    } else if risk_r1_unprotected * SpdaClass::ClassII.pb_factor() <= tolerable_risk_rt {
        SpdaClass::ClassII
    } else {
        SpdaClass::ClassI
    };

    let risk_r1_protected = risk_r1_unprotected * recommended_class.pb_factor();
    let rolling_sphere_radius_m = recommended_class.rolling_sphere_radius_m();
    let faraday_mesh_m = recommended_class.mesh_size_m();
    let down_conductor_spacing_m = recommended_class.down_conductor_spacing_m();
    let down_conductors_min = match down_conductor_spacing_m {
        Some(sp) => ((perimeter_m / sp).ceil() as usize).max(2),
        None => 0,
    };
    let mast_height_above_roof_m = 3.0;
    // Protection radius on the roof plane for a Franklin mast rising `mast_height_above_roof_m`
    // above the roof reference plane (NBR 5419-3 Section 5.2.2).
    let mast_protection_radius_m = rolling_sphere_radius_m
        .map(|r| rolling_sphere_protection_radius(mast_height_above_roof_m, 0.0, r))
        .unwrap_or(0.0);
    // Grounding ring buried 1 m outside building perimeter.
    let grounding_ring_length_m = if recommended_class == SpdaClass::NoneRequired {
        0.0
    } else {
        2.0 * ((length_m + 2.0) + (width_m + 2.0))
    };

    let dps_recommendation = match recommended_class {
        SpdaClass::NoneRequired => {
            "DPS Classe II no quadro geral (NBR 5410 / NBR 5419-4) recomendado para proteção de eletrônicos.".to_owned()
        }
        SpdaClass::ClassIV | SpdaClass::ClassIII => {
            "DPS Classe I+II na entrada (I_imp ≥ 12,5 kA/polo) + equipotencialização (BEP) obrigatórios.".to_owned()
        }
        SpdaClass::ClassII | SpdaClass::ClassI => {
            "DPS Classe I coordenado na entrada (I_imp ≥ 25 kA/polo) + Classe II nos quadros parciais + BEP.".to_owned()
        }
    };

    let light = if recommended_class == SpdaClass::NoneRequired {
        Light::Green
    } else if risk_r1_protected <= tolerable_risk_rt {
        Light::Yellow
    } else {
        Light::Red
    };

    let summary = format!(
        "NBR 5419: {:.1}×{:.1} m (H={:.1} m) · Ng={:.0} raios/km²·ano · Ad={:.0} m² · Nd={:.4}/ano · R1={:.2e} (RT=1,0e-5) → {}.",
        length_m,
        width_m,
        height_m,
        flash_density_ng,
        collection_area_ad_m2,
        annual_strikes_nd,
        risk_r1_unprotected,
        recommended_class.label()
    );

    SpdaReport {
        length_m,
        width_m,
        height_m,
        perimeter_m,
        flash_density_ng,
        location_factor_cd,
        collection_area_ad_m2,
        annual_strikes_nd,
        risk_r1_unprotected,
        risk_r1_protected,
        tolerable_risk_rt,
        recommended_class,
        rolling_sphere_radius_m,
        faraday_mesh_m,
        mast_height_above_roof_m,
        mast_protection_radius_m,
        down_conductors_min,
        down_conductor_spacing_m,
        grounding_ring_length_m,
        dps_recommendation,
        light,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::samples::SampleProject;

    #[test]
    fn spda_nbr_5419_computes_risk_rolling_sphere_and_scales_with_building_height() {
        let low = SampleProject::CasaTerrea.build();
        let rep_low = analyze_spda(&low);
        assert!(rep_low.collection_area_ad_m2 > 100.0);
        assert!(rep_low.annual_strikes_nd > 0.0);

        let mut tall = SampleProject::Sobrado.build();
        tall.codes.site.thunderstorms = Some(KeraunicLevel::Aq3);
        // Simulate a 6-storey tower (H ~ 18 m).
        for level in &mut tall.floors.levels {
            level.elevation_m += 12.0;
        }
        let rep_tall = analyze_spda(&tall);
        assert!(rep_tall.height_m > 15.0);
        assert!(rep_tall.collection_area_ad_m2 > rep_low.collection_area_ad_m2);
        assert_ne!(rep_tall.recommended_class, SpdaClass::NoneRequired);
        assert!(rep_tall.down_conductors_min >= 2);
        assert!(rep_tall.mast_protection_radius_m > 1.0);
        assert!(rep_tall.grounding_ring_length_m > rep_tall.perimeter_m);

        // Rolling-sphere formula sanity: 10 m mast above ground with R = 45 m.
        let rp = rolling_sphere_protection_radius(10.0, 0.0, 45.0);
        assert!((rp - (10.0_f64 * 80.0).sqrt()).abs() < 1e-6);
    }
}
