use super::{GAMMA_A1, STEEL_E_MPA, SectionProfile, Shape, SteelGrade};

/// Axis of bending associated with the shear being checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShearAxis {
    Major,
    #[allow(
        dead_code,
        reason = "Beam reports currently supply major-axis demand only"
    )]
    Minor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShearMode {
    Yielding,
    InelasticBuckling,
    ElasticBuckling,
}

impl ShearMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Yielding => "plastificação por cisalhamento",
            Self::InelasticBuckling => "flambagem por cisalhamento no regime inelástico",
            Self::ElasticBuckling => "flambagem por cisalhamento no regime elástico",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum ShearModel {
    Plates {
        section: &'static str,
        aw_mm2: f64,
        lambda: f64,
        lambda_p: f64,
        lambda_r: f64,
        kv: f64,
    },
    CircularWall {
        diameter_ratio: f64,
        tau_cr_mpa: f64,
        lv_m: Option<f64>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShearResistance {
    pub vrd_kn: f64,
    pub mode: ShearMode,
    model: ShearModel,
}

impl ShearResistance {
    pub fn detail(&self) -> String {
        match self.model {
            ShearModel::Plates {
                section,
                aw_mm2,
                lambda,
                lambda_p,
                lambda_r,
                kv,
            } => format!(
                "NBR 8800:2024 §{section} · Aw = {aw_mm2:.1} mm² · kv = {kv:.2} · λ = {lambda:.2} · λp = {lambda_p:.2} · λr = {lambda_r:.2}."
            ),
            ShearModel::CircularWall {
                diameter_ratio,
                tau_cr_mpa,
                lv_m,
            } => {
                let lv = lv_m.map_or_else(
                    || "Lv indeterminado, adotada apenas a parcela independente de Lv".to_owned(),
                    |length| format!("Lv = {length:.2} m"),
                );
                format!(
                    "NBR 8800:2024 §5.4.3.6 · D/t = {diameter_ratio:.2} · τcr = {tau_cr_mpa:.2} MPa · {lv}."
                )
            }
        }
    }
}

fn plate_resistance(
    fy_mpa: f64,
    h_mm: f64,
    t_mm: f64,
    aw_mm2: f64,
    kv: f64,
    section: &'static str,
) -> ShearResistance {
    let lambda = h_mm / t_mm;
    let root = (kv * STEEL_E_MPA / fy_mpa).sqrt();
    let lambda_p = 1.10 * root;
    let lambda_r = 1.37 * root;
    let (reduction, mode) = if lambda <= lambda_p {
        (1.0, ShearMode::Yielding)
    } else if lambda <= lambda_r {
        (lambda_p / lambda, ShearMode::InelasticBuckling)
    } else {
        (
            1.24 * (lambda_p / lambda).powi(2),
            ShearMode::ElasticBuckling,
        )
    };
    ShearResistance {
        vrd_kn: reduction * 0.60 * aw_mm2 * fy_mpa / (1000.0 * GAMMA_A1),
        mode,
        model: ShearModel::Plates {
            section,
            aw_mm2,
            lambda,
            lambda_p,
            lambda_r,
            kv,
        },
    }
}

/// NBR 8800:2024 §5.4.3. Uses the geometry of the plates or tube wall.
/// No resistance increase from transverse stiffeners is included. For CHS, a known
/// upper bound on the distance from maximum to zero shear is conservative. When
/// unavailable, only the term independent of that distance contributes to τcr.
pub fn shear_resistance(
    profile: &SectionProfile,
    grade: SteelGrade,
    axis: ShearAxis,
    shear_length_m: Option<f64>,
) -> Result<ShearResistance, String> {
    if profile.is_cold_formed() {
        return Err(format!(
            "{}: perfil formado a frio. O cisalhamento deve ser verificado pela ABNT NBR 14762.",
            profile.name
        ));
    }
    profile.validate()?;
    let d = profile.depth_mm;
    let b = profile.width_mm;
    let tw = profile.web_mm;
    let tf = profile.flange_mm;
    let t = profile.thickness_mm;
    let fy = grade.fy_mpa();
    let resistance = match (profile.shape, axis) {
        (Shape::I | Shape::U, ShearAxis::Major) => {
            let h = d - 2.0 * (tf + profile.radius_mm);
            plate_resistance(fy, h, tw, d * tw, 5.34, "5.4.3.1")
        }
        (Shape::I | Shape::U, ShearAxis::Minor) => {
            let h = if profile.shape == Shape::I {
                b / 2.0
            } else {
                b
            };
            plate_resistance(fy, h, tf, 2.0 * b * tf, 1.2, "5.4.3.5")
        }
        (Shape::Rhs, _) => {
            let extent = if axis == ShearAxis::Major { d } else { b };
            // §5.1.2.2.3(d) approximates the flat when it is not measured.
            let h = extent - 4.0 * t;
            if t <= 0.0 || h <= 0.0 {
                return Err(format!(
                    "{}: altura plana ou espessura da alma do tubo retangular indisponível.",
                    profile.name
                ));
            }
            plate_resistance(fy, h, t, 2.0 * h * t, 5.0, "5.4.3.2")
        }
        (Shape::T, ShearAxis::Major) if d / tw <= 260.0 => {
            plate_resistance(fy, d, tw, d * tw, 1.2, "5.4.3.3")
        }
        (Shape::Chs, _) if t > 0.0 => {
            if shear_length_m.is_some_and(|lv| !lv.is_finite() || lv <= 0.0) {
                return Err(format!(
                    "{}: comprimento Lv de cortante inválido.",
                    profile.name
                ));
            }
            let diameter_ratio = d / t;
            let tau_1 = shear_length_m.map_or(0.0, |lv| {
                1.60 * STEEL_E_MPA / ((lv * 1000.0 / d).sqrt() * diameter_ratio.powf(1.25))
            });
            let tau_2 = 0.78 * STEEL_E_MPA / diameter_ratio.powf(1.5);
            let yielding = 0.60 * fy;
            let tau_cr_mpa = tau_1.max(tau_2).min(yielding);
            ShearResistance {
                vrd_kn: 0.5 * tau_cr_mpa * profile.area_mm2() / (1000.0 * GAMMA_A1),
                mode: if tau_cr_mpa < yielding {
                    ShearMode::ElasticBuckling
                } else {
                    ShearMode::Yielding
                },
                model: ShearModel::CircularWall {
                    diameter_ratio,
                    tau_cr_mpa,
                    lv_m: shear_length_m,
                },
            }
        }
        _ => {
            return Err(format!(
                "{}: combinação de geometria e eixo fora do escopo de cisalhamento do §5.4.3 da ABNT NBR 8800:2024.",
                profile.name
            ));
        }
    };
    if !resistance.vrd_kn.is_finite() || resistance.vrd_kn <= 0.0 {
        return Err(format!(
            "{}: resistência ao cisalhamento inválida.",
            profile.name
        ));
    }
    Ok(resistance)
}
