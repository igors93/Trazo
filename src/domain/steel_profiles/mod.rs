//! Steel structural profiles and ABNT NBR 8800 / NBR 6355 section library.
//!
//! Cross-sections are parameterized in millimetres cleanly (`width_mm`, `depth_mm`,
//! `web_mm`, `flange_mm`, `thickness_mm`, `lip_mm`, `radius_mm`) and converted to
//! SI metres (`m`, `m²`, `m⁴`) for Trazo's structural analysis, 2D DSM frames, and 3D
//! extruded profile meshes.

pub mod catalog;
pub mod nbr8800;

use serde::{Deserialize, Serialize};

use crate::domain::geometry::Point;

/// Structural steel volumetric density (kg/m³, ABNT NBR 8800).
pub const STEEL_DENSITY_KG_M3: f64 = 7850.0;
/// Elastic modulus of structural steel (kN/m² = 200 GPa, ABNT NBR 8800 §4.5.2).
pub const STEEL_E_KN_M2: f64 = 200_000_000.0;
/// Elastic modulus of structural steel (MPa).
pub const STEEL_E_MPA: f64 = 200_000.0;
/// Number of polygonal sides used to approximate circular hollow sections (`Chs`).
const CHS_SIDES: usize = 24;

/// Common structural steel grades in Brazil (ABNT NBR 8800 & NBR 6355).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteelGrade {
    /// ASTM A36 (fy = 250 MPa, fu = 400 MPa) — rolled angles, channels, plates.
    #[default]
    A36,
    /// ASTM A572 Gr. 50 (fy = 345 MPa, fu = 450 MPa) — Gerdau W/HP sections.
    A572Gr50,
    /// ZAR 230 galvanized coil (fy = 230 MPa) — Light Steel Frame NBR 6355.
    Zar230,
    /// ZAR 280 galvanized coil (fy = 280 MPa) — Light Steel Frame NBR 6355.
    Zar280,
    /// ZAR 345 galvanized coil (fy = 345 MPa) — Light Steel Frame NBR 6355.
    Zar345,
}

impl SteelGrade {
    pub const ALL: [Self; 5] = [
        Self::A36,
        Self::A572Gr50,
        Self::Zar230,
        Self::Zar280,
        Self::Zar345,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::A36 => "ASTM A36 (250 MPa)",
            Self::A572Gr50 => "ASTM A572 Gr.50 (345 MPa)",
            Self::Zar230 => "ZAR 230 galvanizado (230 MPa)",
            Self::Zar280 => "ZAR 280 galvanizado (280 MPa)",
            Self::Zar345 => "ZAR 345 galvanizado (345 MPa)",
        }
    }

    pub fn fy_mpa(self) -> f64 {
        match self {
            Self::A36 => 250.0,
            Self::A572Gr50 => 345.0,
            Self::Zar230 => 230.0,
            Self::Zar280 => 280.0,
            Self::Zar345 => 345.0,
        }
    }

    #[allow(dead_code)]
    pub fn fu_mpa(self) -> f64 {
        match self {
            Self::A36 => 400.0,
            Self::A572Gr50 => 450.0,
            Self::Zar230 => 310.0,
            Self::Zar280 => 360.0,
            Self::Zar345 => 430.0,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_lowercase();
        if lower.contains("572") || lower.contains("345") && !lower.contains("zar") {
            Some(Self::A572Gr50)
        } else if lower.contains("230") {
            Some(Self::Zar230)
        } else if lower.contains("280") {
            Some(Self::Zar280)
        } else if lower.contains("zar") && lower.contains("345") {
            Some(Self::Zar345)
        } else if lower.contains("a36") || lower.contains("250") {
            Some(Self::A36)
        } else {
            None
        }
    }
}

/// Family of open or hollow structural cross-sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    I,
    U,
    /// Stiffened cold-formed channel (`Ue`, *U enrijecido*).
    Ue,
    L,
    T,
    Rhs,
    Chs,
}

impl Shape {
    pub fn word(self) -> &'static str {
        match self {
            Self::I => "I/H",
            Self::U => "U",
            Self::Ue => "Ue",
            Self::L => "L",
            Self::T => "T",
            Self::Rhs => "RHS/SHS",
            Self::Chs => "CHS",
        }
    }

    pub fn is_cold_formed(self) -> bool {
        matches!(self, Self::Ue)
    }
}

/// Decomposed rectangular or convex polygon sub-piece of a steel section (local coords in metres,
/// centred on the nominal bounding-box midpoint: `x` = width/across axis, `y` = depth/major axis).
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Rect(Point, Point),
    Convex(Vec<Point>),
}

impl Piece {
    #[allow(dead_code)]
    pub fn ring(&self) -> Vec<Point> {
        match self {
            Self::Rect(lo, hi) => vec![
                Point::new(lo.x, lo.y),
                Point::new(hi.x, lo.y),
                Point::new(hi.x, hi.y),
                Point::new(lo.x, hi.y),
            ],
            Self::Convex(pts) => pts.clone(),
        }
    }
}

/// Parameterized cross-section of a catalogued or custom steel member (dimensions in mm).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectionProfile {
    pub shape: Shape,
    pub name: String,
    pub width_mm: f64,
    pub depth_mm: f64,
    #[serde(default)]
    pub web_mm: f64,
    #[serde(default)]
    pub flange_mm: f64,
    #[serde(default)]
    pub thickness_mm: f64,
    #[serde(default)]
    pub lip_mm: f64,
    #[serde(default)]
    pub radius_mm: f64,
    #[serde(default)]
    pub turned: bool,
}

impl SectionProfile {
    pub fn width_m(&self) -> f64 {
        self.width_mm * 1e-3
    }

    pub fn depth_m(&self) -> f64 {
        self.depth_mm * 1e-3
    }

    fn effective_thickness_mm(&self) -> f64 {
        if self.thickness_mm > 0.0 {
            self.thickness_mm
        } else {
            self.flange_mm.max(self.web_mm)
        }
    }

    /// Validates that plate thicknesses and fillets fit inside the bounding dimensions.
    pub fn validate(&self) -> Result<(), String> {
        for (what, val) in [
            ("largura", self.width_mm),
            ("altura", self.depth_mm),
            ("alma", self.web_mm),
            ("aba/mesa", self.flange_mm),
            ("espessura", self.thickness_mm),
            ("enrijecedor", self.lip_mm),
            ("raio", self.radius_mm),
        ] {
            if !val.is_finite() || val < 0.0 {
                return Err(format!("Perfil {}: {what} inválido ({val}).", self.name));
            }
        }
        if self.width_mm <= 0.0 || self.depth_mm <= 0.0 {
            return Err(format!(
                "Perfil {}: largura e altura devem ser > 0.",
                self.name
            ));
        }
        let r = self.radius_mm;
        match self.shape {
            Shape::I | Shape::U => {
                if self.web_mm <= 0.0 || self.flange_mm <= 0.0 {
                    return Err(format!("Perfil {}: informe alma e mesa.", self.name));
                }
                let web_limit = if self.shape == Shape::I {
                    self.web_mm + 2.0 * r
                } else {
                    self.web_mm + r
                };
                if web_limit >= self.width_mm {
                    return Err(format!("Perfil {}: alma não cabe na largura.", self.name));
                }
                if 2.0 * (self.flange_mm + r) >= self.depth_mm {
                    return Err(format!("Perfil {}: mesas não cabem na altura.", self.name));
                }
            }
            Shape::Ue => {
                let t = self.effective_thickness_mm();
                if t <= 0.0 {
                    return Err(format!(
                        "Perfil {}: espessura da chapa deve ser > 0.",
                        self.name
                    ));
                }
                if 2.0 * t >= self.width_mm || 2.0 * (t + self.lip_mm) >= self.depth_mm {
                    return Err(format!("Perfil {}: dimensões incompatíveis.", self.name));
                }
            }
            Shape::L => {
                let t = self.effective_thickness_mm();
                if t <= 0.0 || t + r >= self.width_mm.min(self.depth_mm) {
                    return Err(format!(
                        "Perfil {}: espessura da cantoneira não cabe.",
                        self.name
                    ));
                }
            }
            Shape::T => {
                if self.web_mm <= 0.0 || self.flange_mm <= 0.0 {
                    return Err(format!("Perfil {}: perfil T exige alma e mesa.", self.name));
                }
                if self.web_mm + 2.0 * r >= self.width_mm || self.flange_mm + r >= self.depth_mm {
                    return Err(format!(
                        "Perfil {}: dimensões do perfil T incompatíveis.",
                        self.name
                    ));
                }
            }
            Shape::Rhs | Shape::Chs => {
                let t = self.effective_thickness_mm();
                if t <= 0.0 || 2.0 * t >= self.width_mm.min(self.depth_mm) {
                    return Err(format!(
                        "Perfil {}: parede espessa demais para tubo.",
                        self.name
                    ));
                }
                if self.shape == Shape::Chs && (self.width_mm - self.depth_mm).abs() > 1e-3 {
                    return Err(format!(
                        "Perfil {}: tubo CHS deve ter diâmetro único.",
                        self.name
                    ));
                }
            }
        }
        Ok(())
    }

    fn turn_mm(&self, x: f64, y: f64) -> (f64, f64) {
        if self.turned { (-x, -y) } else { (x, y) }
    }

    /// Rectangular and convex sub-pieces in **metres** around `(0, 0)` for 3D extrusion.
    pub fn pieces_m(&self) -> Vec<Piece> {
        let hw = self.width_mm * 0.5;
        let hd = self.depth_mm * 0.5;
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| -> Piece {
            let (ax, ay) = self.turn_mm(x0, y0);
            let (bx, by) = self.turn_mm(x1, y1);
            Piece::Rect(
                Point::new(ax.min(bx) * 1e-3, ay.min(by) * 1e-3),
                Point::new(ax.max(bx) * 1e-3, ay.max(by) * 1e-3),
            )
        };
        let t = self.effective_thickness_mm();
        match self.shape {
            Shape::I => {
                let (tw, tf) = (self.web_mm * 0.5, self.flange_mm);
                vec![
                    rect(-hw, -hd, hw, -hd + tf),
                    rect(-tw, -hd + tf, tw, hd - tf),
                    rect(-hw, hd - tf, hw, hd),
                ]
            }
            Shape::U => {
                let (w, f) = (self.web_mm, self.flange_mm);
                vec![
                    rect(-hw, -hd, hw, -hd + f),
                    rect(-hw, -hd + f, -hw + w, hd - f),
                    rect(-hw, hd - f, hw, hd),
                ]
            }
            Shape::Ue => {
                let lip = self.lip_mm.clamp(0.0, (self.depth_mm - 2.0 * t) * 0.45);
                let mut out = vec![
                    rect(-hw, -hd, hw, -hd + t),
                    rect(-hw, -hd + t, -hw + t, hd - t),
                    rect(-hw, hd - t, hw, hd),
                ];
                if lip > 0.5 {
                    out.push(rect(hw - t, -hd + t, hw, -hd + t + lip));
                    out.push(rect(hw - t, hd - t - lip, hw, hd - t));
                }
                out
            }
            Shape::L => {
                vec![rect(-hw, -hd, -hw + t, hd), rect(-hw + t, -hd, hw, -hd + t)]
            }
            Shape::T => {
                let (tw, tf) = (self.web_mm * 0.5, self.flange_mm);
                vec![rect(-hw, hd - tf, hw, hd), rect(-tw, -hd, tw, hd - tf)]
            }
            Shape::Rhs => {
                vec![
                    rect(-hw, -hd, hw, -hd + t),
                    rect(-hw, hd - t, hw, hd),
                    rect(-hw, -hd + t, -hw + t, hd - t),
                    rect(hw - t, -hd + t, hw, hd - t),
                ]
            }
            Shape::Chs => {
                let r_out = hw * 1e-3;
                let r_in = (hw - t).max(0.5) * 1e-3;
                (0..CHS_SIDES)
                    .map(|k| {
                        let a0 = (k as f64) * std::f64::consts::TAU / (CHS_SIDES as f64);
                        let a1 = ((k + 1) % CHS_SIDES) as f64 * std::f64::consts::TAU
                            / (CHS_SIDES as f64);
                        let (s0, c0) = a0.sin_cos();
                        let (s1, c1) = a1.sin_cos();
                        let mut pts = vec![
                            Point::new(r_in * c0, r_in * s0),
                            Point::new(r_out * c0, r_out * s0),
                            Point::new(r_out * c1, r_out * s1),
                            Point::new(r_in * c1, r_in * s1),
                        ];
                        if self.turned {
                            for p in &mut pts {
                                *p = Point::new(-p.x, -p.y);
                            }
                        }
                        Piece::Convex(pts)
                    })
                    .collect()
            }
        }
    }

    /// Exact cross-sectional area, mm² (including root fillets).
    pub fn area_mm2(&self) -> f64 {
        let (b, h, r) = (self.width_mm, self.depth_mm, self.radius_mm);
        let fillet = (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
        let t = self.effective_thickness_mm();
        match self.shape {
            Shape::I => {
                2.0 * b * self.flange_mm + (h - 2.0 * self.flange_mm) * self.web_mm + 4.0 * fillet
            }
            Shape::U => {
                2.0 * b * self.flange_mm + (h - 2.0 * self.flange_mm) * self.web_mm + 2.0 * fillet
            }
            Shape::Ue => t * (h + 2.0 * (b - t) + 2.0 * (self.lip_mm - t).max(0.0)),
            Shape::L => t * (b + h - t) + fillet,
            Shape::T => b * self.flange_mm + (h - self.flange_mm) * self.web_mm + 2.0 * fillet,
            Shape::Rhs => b * h - (b - 2.0 * t).max(0.0) * (h - 2.0 * t).max(0.0),
            Shape::Chs => std::f64::consts::FRAC_PI_4 * (b * b - (b - 2.0 * t).max(0.0).powi(2)),
        }
    }

    /// Cross-sectional area, m².
    pub fn area_m2(&self) -> f64 {
        self.area_mm2() * 1e-6
    }

    /// Unit mass, kg/m.
    pub fn mass_kg_m(&self) -> f64 {
        self.area_m2() * STEEL_DENSITY_KG_M3
    }

    /// Self-weight load, kN/m.
    pub fn weight_kn_m(&self) -> f64 {
        self.mass_kg_m() * 9.80665e-3
    }

    /// Major-axis second moment of area `Ix` (mm⁴, bending in vertical plane along depth `h`),
    /// computed via exact composite parallel-axis theorem around the section centroid.
    pub fn ix_mm4(&self) -> f64 {
        let rects = self.rectangular_plates_mm();
        if rects.is_empty() {
            // CHS
            let d_out = self.width_mm;
            let d_in = (d_out - 2.0 * self.effective_thickness_mm()).max(0.0);
            return std::f64::consts::PI / 64.0 * (d_out.powi(4) - d_in.powi(4));
        }
        let area_sum: f64 = rects.iter().map(|r| r.2 * r.3).sum();
        let y_bar = if area_sum > 1e-9 {
            rects.iter().map(|r| r.2 * r.3 * r.1).sum::<f64>() / area_sum
        } else {
            0.0
        };
        rects
            .iter()
            .map(|&(_cx, cy, w, h)| {
                let a = w * h;
                w * h.powi(3) / 12.0 + a * (cy - y_bar).powi(2)
            })
            .sum()
    }

    /// Minor-axis second moment of area `Iy` (mm⁴), computed via composite parallel-axis theorem.
    pub fn iy_mm4(&self) -> f64 {
        let rects = self.rectangular_plates_mm();
        if rects.is_empty() {
            return self.ix_mm4();
        }
        let area_sum: f64 = rects.iter().map(|r| r.2 * r.3).sum();
        let x_bar = if area_sum > 1e-9 {
            rects.iter().map(|r| r.2 * r.3 * r.0).sum::<f64>() / area_sum
        } else {
            0.0
        };
        rects
            .iter()
            .map(|&(cx, _cy, w, h)| {
                let a = w * h;
                h * w.powi(3) / 12.0 + a * (cx - x_bar).powi(2)
            })
            .sum()
    }

    pub fn ix_m4(&self) -> f64 {
        self.ix_mm4() * 1e-12
    }

    pub fn iy_m4(&self) -> f64 {
        self.iy_mm4() * 1e-12
    }

    /// Elastic section modulus `Wx` (mm³).
    pub fn wx_mm3(&self) -> f64 {
        let rects = self.rectangular_plates_mm();
        if rects.is_empty() {
            return self.ix_mm4() / (self.depth_mm * 0.5).max(1.0);
        }
        let area_sum: f64 = rects.iter().map(|r| r.2 * r.3).sum();
        let y_bar = if area_sum > 1e-9 {
            rects.iter().map(|r| r.2 * r.3 * r.1).sum::<f64>() / area_sum
        } else {
            0.0
        };
        let c_max = rects
            .iter()
            .map(|r| {
                (r.1 + r.3 * 0.5 - y_bar)
                    .abs()
                    .max((r.1 - r.3 * 0.5 - y_bar).abs())
            })
            .fold(self.depth_mm * 0.5, f64::max)
            .max(1.0);
        self.ix_mm4() / c_max
    }

    /// Elastic section modulus `Wy` (mm³).
    #[allow(dead_code)]
    pub fn wy_mm3(&self) -> f64 {
        let rects = self.rectangular_plates_mm();
        if rects.is_empty() {
            return self.iy_mm4() / (self.width_mm * 0.5).max(1.0);
        }
        let area_sum: f64 = rects.iter().map(|r| r.2 * r.3).sum();
        let x_bar = if area_sum > 1e-9 {
            rects.iter().map(|r| r.2 * r.3 * r.0).sum::<f64>() / area_sum
        } else {
            0.0
        };
        let c_max = rects
            .iter()
            .map(|r| {
                (r.0 + r.2 * 0.5 - x_bar)
                    .abs()
                    .max((r.0 - r.2 * 0.5 - x_bar).abs())
            })
            .fold(self.width_mm * 0.5, f64::max)
            .max(1.0);
        self.iy_mm4() / c_max
    }

    /// Plastic section modulus `Zx` around major centroidal axis (mm³).
    pub fn zx_mm3(&self) -> f64 {
        let rects = self.rectangular_plates_mm();
        if rects.is_empty() {
            let ro = self.width_mm * 0.5;
            let ri = (ro - self.effective_thickness_mm()).max(0.0);
            return 4.0 / 3.0 * (ro.powi(3) - ri.powi(3));
        }
        // Bisect equal-area plastic neutral axis across y in [-depth/2, depth/2].
        let total_area: f64 = rects.iter().map(|r| r.2 * r.3).sum();
        let half = total_area * 0.5;
        let area_below = |y_cut: f64| -> f64 {
            rects
                .iter()
                .map(|&(_cx, cy, w, h)| {
                    let y0 = cy - h * 0.5;
                    let y1 = cy + h * 0.5;
                    let fill = (y_cut.min(y1) - y0).max(0.0);
                    w * fill
                })
                .sum()
        };
        let mut lo = -self.depth_mm * 0.5;
        let mut hi = self.depth_mm * 0.5;
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if area_below(mid) < half {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let y_pna = 0.5 * (lo + hi);
        rects
            .iter()
            .map(|&(_cx, cy, w, h)| {
                let y0 = cy - h * 0.5;
                let y1 = cy + h * 0.5;
                if y1 <= y_pna {
                    w * h * (y_pna - cy)
                } else if y0 >= y_pna {
                    w * h * (cy - y_pna)
                } else {
                    let below_h = y_pna - y0;
                    let above_h = y1 - y_pna;
                    w * below_h * (below_h * 0.5) + w * above_h * (above_h * 0.5)
                }
            })
            .sum()
    }

    pub fn rx_mm(&self) -> f64 {
        (self.ix_mm4() / self.area_mm2().max(1e-6)).sqrt()
    }

    pub fn ry_mm(&self) -> f64 {
        (self.iy_mm4() / self.area_mm2().max(1e-6)).sqrt()
    }

    pub fn r_min_m(&self) -> f64 {
        self.rx_mm().min(self.ry_mm()) * 1e-3
    }

    /// Folded thin-sheet sections (ABNT NBR 6355 / NBR 14762): the lipped `Ue` and the plain LSF
    /// `U`, which the catalogue describes by one sheet `thickness_mm` (rolled channels leave it 0).
    pub fn is_cold_formed(&self) -> bool {
        self.shape.is_cold_formed() || (self.shape == Shape::U && self.thickness_mm > 0.0)
    }

    /// Saint-Venant torsion constant `J` (mm⁴) from the thin-walled plates. Root fillets are
    /// ignored, which slightly underestimates `J` and so the lateral-torsional resistance.
    pub fn torsion_j_mm4(&self) -> f64 {
        let (b, h) = (self.width_mm, self.depth_mm);
        let t = self.effective_thickness_mm();
        match self.shape {
            Shape::I => {
                let (tf, tw) = (self.flange_mm, self.web_mm);
                (2.0 * b * tf.powi(3) + (h - tf) * tw.powi(3)) / 3.0
            }
            Shape::U => {
                let (tf, tw) = (self.flange_mm, self.web_mm);
                (2.0 * (b - 0.5 * tw) * tf.powi(3) + (h - tf) * tw.powi(3)) / 3.0
            }
            Shape::Ue => {
                let lip = self.lip_mm.clamp(0.0, (h - 2.0 * t) * 0.45);
                let developed = (h - t) + 2.0 * (b - t) + 2.0 * (lip - 0.5 * t).max(0.0);
                developed * t.powi(3) / 3.0
            }
            Shape::L => (b + h - t) * t.powi(3) / 3.0,
            Shape::T => {
                let (tf, tw) = (self.flange_mm, self.web_mm);
                (b * tf.powi(3) + (h - 0.5 * tf) * tw.powi(3)) / 3.0
            }
            Shape::Rhs => {
                // Bredt: J = 4·Am² / ∮ds/t on the wall centreline.
                let (bm, hm) = ((b - t).max(0.0), (h - t).max(0.0));
                if bm + hm <= 0.0 {
                    0.0
                } else {
                    2.0 * t * (bm * hm).powi(2) / (bm + hm)
                }
            }
            Shape::Chs => 2.0 * self.ix_mm4(),
        }
    }

    /// Warping constant `Cw` (mm⁶) of the doubly symmetric I/H and of the rolled channel `U`
    /// (NBR 8800 Tabela G.1); zero for sections whose warping this library does not model.
    pub fn warping_cw_mm6(&self) -> f64 {
        match self.shape {
            Shape::I => self.iy_mm4() * (self.depth_mm - self.flange_mm).powi(2) / 4.0,
            Shape::U => {
                let (tf, tw) = (self.flange_mm, self.web_mm);
                let b = self.width_mm - 0.5 * tw;
                let h = self.depth_mm - tf;
                let den = 6.0 * b * tf + h * tw;
                if den <= 0.0 {
                    0.0
                } else {
                    tf * b.powi(3) * h.powi(2) / 12.0 * (3.0 * b * tf + 2.0 * h * tw) / den
                }
            }
            Shape::Ue | Shape::L | Shape::T | Shape::Rhs | Shape::Chs => 0.0,
        }
    }

    /// `(cx, cy, width, height)` in mm for non-circular profiles.
    fn rectangular_plates_mm(&self) -> Vec<(f64, f64, f64, f64)> {
        let (b, h) = (self.width_mm, self.depth_mm);
        let t = self.effective_thickness_mm();
        match self.shape {
            Shape::I => {
                let tf = self.flange_mm;
                let tw = self.web_mm;
                let hw = (h - 2.0 * tf).max(0.0);
                vec![
                    (0.0, -0.5 * (h - tf), b, tf),
                    (0.0, 0.5 * (h - tf), b, tf),
                    (0.0, 0.0, tw, hw),
                ]
            }
            Shape::U => {
                let tf = self.flange_mm;
                let tw = self.web_mm;
                let hw = (h - 2.0 * tf).max(0.0);
                vec![
                    (0.0, -0.5 * (h - tf), b, tf),
                    (0.0, 0.5 * (h - tf), b, tf),
                    (-0.5 * (b - tw), 0.0, tw, hw),
                ]
            }
            Shape::Ue => {
                let lip = self.lip_mm.clamp(0.0, (h - 2.0 * t) * 0.45);
                let hw = (h - 2.0 * t).max(0.0);
                let mut v = vec![
                    (0.0, -0.5 * (h - t), b, t),
                    (0.0, 0.5 * (h - t), b, t),
                    (-0.5 * (b - t), 0.0, t, hw),
                ];
                if lip > 0.5 {
                    v.push((0.5 * (b - t), -0.5 * h + t + 0.5 * lip, t, lip));
                    v.push((0.5 * (b - t), 0.5 * h - t - 0.5 * lip, t, lip));
                }
                v
            }
            Shape::L => vec![
                (-0.5 * (b - t), 0.0, t, h),
                (0.5 * t, -0.5 * (h - t), (b - t).max(0.0), t),
            ],
            Shape::T => {
                let tf = self.flange_mm;
                let tw = self.web_mm;
                let hw = (h - tf).max(0.0);
                vec![(0.0, 0.5 * (h - tf), b, tf), (0.0, -0.5 * tf, tw, hw)]
            }
            Shape::Rhs => {
                let hi = (h - 2.0 * t).max(0.0);
                vec![
                    (0.0, -0.5 * (h - t), b, t),
                    (0.0, 0.5 * (h - t), b, t),
                    (-0.5 * (b - t), 0.0, t, hi),
                    (0.5 * (b - t), 0.0, t, hi),
                ]
            }
            Shape::Chs => Vec::new(),
        }
    }
}

/// Assignment of a catalogued or custom steel section to a structural beam or column.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteelMemberSpec {
    pub profile_name: String,
    #[serde(default)]
    pub grade: SteelGrade,
    /// When true, beam ends or column top behave as pinned joints in 2D frame analysis.
    #[serde(default)]
    pub pinned_ends: bool,
    /// Effective length factor `K` along buckling axis (default 1.0 braced, 2.0 sway).
    #[serde(default = "default_k")]
    pub buckling_k: f64,
    /// Design combinations verified by the designer, including second-order effects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified_column_demands: Vec<nbr8800::SteelColumnDemand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_column_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_column_basis: Option<String>,
    /// Unbraced length factor for lateral-torsional buckling (`0..=1`, default `1.0`).
    #[serde(default = "default_k")]
    pub unbraced_fraction: f64,
}

fn default_k() -> f64 {
    1.0
}

impl Default for SteelMemberSpec {
    fn default() -> Self {
        Self {
            profile_name: "W 200x19.3".to_owned(),
            grade: SteelGrade::A572Gr50,
            pinned_ends: false,
            buckling_k: 1.0,
            verified_column_demands: Vec::new(),
            verified_column_note: None,
            verified_column_basis: None,
            unbraced_fraction: 1.0,
        }
    }
}

impl SteelMemberSpec {
    pub fn resolve(&self) -> Option<SectionProfile> {
        catalog::lookup(&self.profile_name)
    }
}
