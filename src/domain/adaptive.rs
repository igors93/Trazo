//! Adaptive components (T-28): a family driven by numbered points the
//! person places. Its nodes form a DAG — each built from earlier ones (a
//! placed point, a point between two, a point on a Bézier, an offset in the
//! component's own frame) — and its forms (panels, members, curved members)
//! hang on the nodes. The component's frame comes from the placed points by
//! Horn's quaternion method (the rotation that best carries the template
//! points onto them), so offsets keep their orientation in any position;
//! panels take their normal by Newell's method, so warped four-point panels
//! still get a clean plane. Brises, curved pergolas, façade panels, special
//! trusses and free roofs come out of the same few pieces, measured for the
//! schedule.

use serde::{Deserialize, Serialize};

use super::{
    families::{csg::P3, formula, mesh},
    geometry::Point,
    model::Project,
    roof::{MarkStyle, PlanMark},
};

/// A node of the DAG; indices point at earlier nodes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "no", rename_all = "snake_case")]
pub enum AdaptiveNode {
    /// Placed point `index` (0-based).
    Placed { index: usize },
    /// Between nodes `a` and `b` at `t` (formula, 0..1).
    Lerp { a: usize, b: usize, t: String },
    /// On the Bézier through `control` nodes at `t`.
    Bezier { control: Vec<usize>, t: String },
    /// `from` moved by (dx, dy, dz) mm in the component's frame.
    Offset { from: usize, d: [String; 3] },
}

/// A form hung on nodes; sections and thickness in mm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "forma", rename_all = "snake_case")]
pub enum AdaptiveForm {
    /// A panel over 3 or more nodes, `thickness` thick along its normal.
    Patch {
        corners: Vec<usize>,
        thickness: String,
    },
    /// A straight member from node to node, `width` × `height`.
    Member {
        from: usize,
        to: usize,
        width: String,
        height: String,
    },
    /// A member along the Bézier through `control`.
    CurvedMember {
        control: Vec<usize>,
        width: String,
        height: String,
    },
}

/// An adaptive family.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdaptiveFamily {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Where the placed points sit in the template, mm (the frame's origin).
    pub template: Vec<P3>,
    #[serde(default)]
    pub parameters: Vec<(String, f64)>,
    pub nodes: Vec<AdaptiveNode>,
    pub forms: Vec<AdaptiveForm>,
    /// Nodes repeated `count` times: `Repeat` builds the nodes and forms
    /// once per step with `i` (0..count-1) and `n` in the formulas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeat>,
}

/// A repeated block of nodes and forms (truss bays, brise blades).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Repeat {
    pub count: String,
    pub nodes: Vec<AdaptiveNode>,
    pub forms: Vec<AdaptiveForm>,
}

/// A placed adaptive component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdaptiveInstance {
    pub id: u64,
    pub family: String,
    /// Placed points, metres (plan x, y and height z).
    pub points: Vec<P3>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<(String, f64)>,
}

/// What a placed component is made of.
#[derive(Clone, Debug, Default)]
pub struct AdaptiveResult {
    pub triangles: Vec<[P3; 3]>,
    /// Plan lines (member axes, panel outlines), metres.
    pub lines: Vec<(P3, P3)>,
    pub panels: usize,
    pub panel_area_m2: f64,
    pub members: usize,
    pub member_length_m: f64,
    pub volume_m3: f64,
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: P3, b: P3) -> P3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: P3, s: f64) -> P3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn length(a: P3) -> f64 {
    dot(a, a).sqrt()
}

/// Newell's normal of a polygon (its area vector, twice the area long).
pub fn newell(points: &[P3]) -> P3 {
    let mut n = [0.0; 3];
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

#[allow(clippy::needless_range_loop)]
/// Rotation (row-major 3×3) that best carries `from` onto `to` around their
/// centroids: Horn's closed form with unit quaternions (the eigenvector of
/// the largest eigenvalue of his 4×4 matrix, by Jacobi rotations).
pub fn horn_rotation(from: &[P3], to: &[P3]) -> [[f64; 3]; 3] {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    if from.len() != to.len() || from.len() < 2 {
        return identity;
    }
    let n = from.len() as f64;
    let ca = scale(from.iter().fold([0.0; 3], |s, p| add(s, *p)), 1.0 / n);
    let cb = scale(to.iter().fold([0.0; 3], |s, p| add(s, *p)), 1.0 / n);
    let mut m = [[0.0; 3]; 3];
    for (a, b) in from.iter().zip(to) {
        let (a, b) = (sub(*a, ca), sub(*b, cb));
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += a[i] * b[j];
            }
        }
    }
    let (sxx, sxy, sxz) = (m[0][0], m[0][1], m[0][2]);
    let (syx, syy, syz) = (m[1][0], m[1][1], m[1][2]);
    let (szx, szy, szz) = (m[2][0], m[2][1], m[2][2]);
    let mut k = [
        [sxx + syy + szz, syz - szy, szx - sxz, sxy - syx],
        [syz - szy, sxx - syy - szz, sxy + syx, szx + sxz],
        [szx - sxz, sxy + syx, -sxx + syy - szz, syz + szy],
        [sxy - syx, szx + sxz, syz + szy, -sxx - syy + szz],
    ];
    // Jacobi eigenvalues of the symmetric 4×4.
    let mut v = [[0.0; 4]; 4];
    for (i, row) in v.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    for _ in 0..64 {
        let (mut p, mut q, mut big) = (0, 1, 0.0);
        for i in 0..4 {
            for j in (i + 1)..4 {
                if k[i][j].abs() > big {
                    big = k[i][j].abs();
                    p = i;
                    q = j;
                }
            }
        }
        if big < 1e-14 {
            break;
        }
        let theta = (k[q][q] - k[p][p]) / (2.0 * k[p][q]);
        let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
        let t = if theta == 0.0 { 1.0 } else { t };
        let c = 1.0 / (t * t + 1.0).sqrt();
        let s = t * c;
        for r in 0..4 {
            let (kp, kq) = (k[r][p], k[r][q]);
            k[r][p] = c * kp - s * kq;
            k[r][q] = s * kp + c * kq;
        }
        for r in 0..4 {
            let (kp, kq) = (k[p][r], k[q][r]);
            k[p][r] = c * kp - s * kq;
            k[q][r] = s * kp + c * kq;
        }
        for row in &mut v {
            let (vp, vq) = (row[p], row[q]);
            row[p] = c * vp - s * vq;
            row[q] = s * vp + c * vq;
        }
    }
    let best = (0..4)
        .max_by(|a, b| k[*a][*a].total_cmp(&k[*b][*b]))
        .unwrap_or(0);
    let (w, x, y, z) = (v[0][best], v[1][best], v[2][best], v[3][best]);
    let norm = (w * w + x * x + y * y + z * z).sqrt().max(1e-12);
    let (w, x, y, z) = (w / norm, x / norm, y / norm, z / norm);
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

fn rotate(r: &[[f64; 3]; 3], p: P3) -> P3 {
    [dot(r[0], p), dot(r[1], p), dot(r[2], p)]
}

fn bezier(control: &[P3], t: f64) -> P3 {
    let mut pts = control.to_vec();
    while pts.len() > 1 {
        pts = pts
            .windows(2)
            .map(|w| add(w[0], scale(sub(w[1], w[0]), t)))
            .collect();
    }
    pts.first().copied().unwrap_or([0.0; 3])
}

/// A rectangular member along `path` (metres), `w` × `h` metres.
fn member(path: &[P3], w: f64, h: f64) -> Vec<[P3; 3]> {
    let section = [
        [-w / 2.0, -h / 2.0],
        [w / 2.0, -h / 2.0],
        [w / 2.0, h / 2.0],
        [-w / 2.0, h / 2.0],
    ];
    mesh::sweep(path, &section, &section)
}

impl AdaptiveFamily {
    /// Works the component out on `points` (metres) with `values`.
    pub fn evaluate(
        &self,
        points: &[P3],
        values: &[(String, f64)],
    ) -> Result<AdaptiveResult, String> {
        if points.len() != self.template.len() {
            return Err(format!(
                "{} pede {} pontos.",
                self.name,
                self.template.len()
            ));
        }
        let lookup = |name: &str, extra: &[(&str, f64)]| -> Result<f64, String> {
            if let Some((_, v)) = extra.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
                return Ok(*v);
            }
            values
                .iter()
                .chain(self.parameters.iter())
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| *v)
                .ok_or(format!("'{name}' não existe no componente."))
        };
        let template_m: Vec<P3> = self.template.iter().map(|p| scale(*p, 0.001)).collect();
        let rotation = horn_rotation(&template_m, points);
        let mut nodes: Vec<P3> = Vec::new();
        let mut result = AdaptiveResult::default();
        let build = |list: &[AdaptiveNode],
                     forms: &[AdaptiveForm],
                     extra: &[(&str, f64)],
                     nodes: &mut Vec<P3>,
                     result: &mut AdaptiveResult|
         -> Result<(), String> {
            let eval = |text: &str| formula::evaluate(text, &|n| lookup(n, extra));
            let at = |nodes: &Vec<P3>, i: usize| -> Result<P3, String> {
                // Local indices reach back into the shared nodes first.
                nodes
                    .get(i)
                    .copied()
                    .ok_or(format!("Nó {i} não existe (o grafo só olha para trás)."))
            };
            for node in list {
                let p = match node {
                    AdaptiveNode::Placed { index } => {
                        *points.get(*index).ok_or("Ponto colocado inexistente.")?
                    }
                    AdaptiveNode::Lerp { a, b, t } => {
                        let (pa, pb) = (at(nodes, *a)?, at(nodes, *b)?);
                        add(pa, scale(sub(pb, pa), eval(t)?))
                    }
                    AdaptiveNode::Bezier { control, t } => {
                        let ctrl = control
                            .iter()
                            .map(|c| at(nodes, *c))
                            .collect::<Result<Vec<_>, _>>()?;
                        bezier(&ctrl, eval(t)?)
                    }
                    AdaptiveNode::Offset { from, d } => {
                        let local = [
                            eval(&d[0])? / 1000.0,
                            eval(&d[1])? / 1000.0,
                            eval(&d[2])? / 1000.0,
                        ];
                        add(at(nodes, *from)?, rotate(&rotation, local))
                    }
                };
                nodes.push(p);
            }
            for form in forms {
                match form {
                    AdaptiveForm::Patch { corners, thickness } => {
                        let pts = corners
                            .iter()
                            .map(|c| at(nodes, *c))
                            .collect::<Result<Vec<_>, _>>()?;
                        if pts.len() < 3 {
                            return Err("Um painel precisa de 3 ou mais nós.".to_owned());
                        }
                        let n = newell(&pts);
                        let area = length(n) / 2.0;
                        let unit = scale(n, 1.0 / length(n).max(1e-12));
                        let t = eval(thickness)? / 1000.0;
                        // Project on the Newell plane for a flat, clean panel.
                        let c = scale(
                            pts.iter().fold([0.0; 3], |s, p| add(s, *p)),
                            1.0 / pts.len() as f64,
                        );
                        let flat: Vec<P3> = pts
                            .iter()
                            .map(|p| sub(*p, scale(unit, dot(sub(*p, c), unit))))
                            .collect();
                        let u = {
                            let e = sub(flat[1], flat[0]);
                            scale(e, 1.0 / length(e).max(1e-12))
                        };
                        let v = [
                            unit[1] * u[2] - unit[2] * u[1],
                            unit[2] * u[0] - unit[0] * u[2],
                            unit[0] * u[1] - unit[1] * u[0],
                        ];
                        let profile: Vec<[f64; 2]> = flat
                            .iter()
                            .map(|p| [dot(sub(*p, c), u), dot(sub(*p, c), v)])
                            .collect();
                        let ring = |offset: f64| {
                            profile
                                .iter()
                                .map(|q| {
                                    add(
                                        add(c, scale(unit, offset)),
                                        add(scale(u, q[0]), scale(v, q[1])),
                                    )
                                })
                                .collect::<Vec<_>>()
                        };
                        result.triangles.extend(mesh::loft(
                            &[ring(-t / 2.0), ring(t / 2.0)],
                            Some((&profile, &profile)),
                        ));
                        for i in 0..flat.len() {
                            result.lines.push((flat[i], flat[(i + 1) % flat.len()]));
                        }
                        result.panels += 1;
                        result.panel_area_m2 += area;
                        result.volume_m3 += area * t;
                    }
                    AdaptiveForm::Member {
                        from,
                        to,
                        width,
                        height,
                    } => {
                        let (a, b) = (at(nodes, *from)?, at(nodes, *to)?);
                        let (w, h) = (eval(width)? / 1000.0, eval(height)? / 1000.0);
                        let len = length(sub(b, a));
                        if len > 1e-6 {
                            result.triangles.extend(member(&[a, b], w, h));
                            result.lines.push((a, b));
                            result.members += 1;
                            result.member_length_m += len;
                            result.volume_m3 += len * w * h;
                        }
                    }
                    AdaptiveForm::CurvedMember {
                        control,
                        width,
                        height,
                    } => {
                        let ctrl = control
                            .iter()
                            .map(|c| at(nodes, *c))
                            .collect::<Result<Vec<_>, _>>()?;
                        let path: Vec<P3> =
                            (0..=24).map(|k| bezier(&ctrl, k as f64 / 24.0)).collect();
                        let (w, h) = (eval(width)? / 1000.0, eval(height)? / 1000.0);
                        let len: f64 = path.windows(2).map(|s| length(sub(s[1], s[0]))).sum();
                        result.triangles.extend(member(&path, w, h));
                        for s in path.windows(2) {
                            result.lines.push((s[0], s[1]));
                        }
                        result.members += 1;
                        result.member_length_m += len;
                        result.volume_m3 += len * w * h;
                    }
                }
            }
            Ok(())
        };
        build(&self.nodes, &self.forms, &[], &mut nodes, &mut result)?;
        if let Some(repeat) = &self.repeat {
            let count = formula::evaluate(&repeat.count, &|n| lookup(n, &[]))?
                .round()
                .clamp(0.0, 500.0) as usize;
            let shared = nodes.len();
            for i in 0..count {
                // Each step sees the shared nodes, then its own.
                nodes.truncate(shared);
                build(
                    &repeat.nodes,
                    &repeat.forms,
                    &[("i", i as f64), ("n", count as f64)],
                    &mut nodes,
                    &mut result,
                )?;
            }
        }
        Ok(result)
    }
}

fn s(t: &str) -> String {
    t.to_owned()
}

/// Built-in adaptive families.
pub fn catalogue() -> Vec<AdaptiveFamily> {
    let (w, h) = (s("Seção"), s("Seção"));
    vec![
        AdaptiveFamily {
            name: s("Painel de fachada 4 pontos"),
            description: s(
                "Painel plano pelos 4 pontos (plano médio de Newell) com montantes nas bordas.",
            ),
            template: vec![
                [0.0, 0.0, 0.0],
                [1000.0, 0.0, 0.0],
                [1000.0, 0.0, 1000.0],
                [0.0, 0.0, 1000.0],
            ],
            parameters: vec![(s("Espessura"), 6.0), (s("Montante"), 50.0)],
            nodes: (0..4).map(|index| AdaptiveNode::Placed { index }).collect(),
            forms: {
                let mut forms = vec![AdaptiveForm::Patch {
                    corners: vec![0, 1, 2, 3],
                    thickness: s("Espessura"),
                }];
                for i in 0..4 {
                    forms.push(AdaptiveForm::Member {
                        from: i,
                        to: (i + 1) % 4,
                        width: s("Montante"),
                        height: s("Montante"),
                    });
                }
                forms
            },
            repeat: None,
        },
        AdaptiveFamily {
            name: s("Treliça plana 4 pontos"),
            description: s(
                "Banzo inferior de 1 a 2, banzo superior de 4 a 3, montantes e diagonais em N por módulo.",
            ),
            template: vec![
                [0.0, 0.0, 0.0],
                [6000.0, 0.0, 0.0],
                [6000.0, 0.0, 800.0],
                [0.0, 0.0, 800.0],
            ],
            parameters: vec![(s("Módulos"), 6.0), (s("Seção"), 60.0)],
            nodes: (0..4).map(|index| AdaptiveNode::Placed { index }).collect(),
            forms: vec![
                AdaptiveForm::Member {
                    from: 0,
                    to: 1,
                    width: w.clone(),
                    height: h.clone(),
                },
                AdaptiveForm::Member {
                    from: 3,
                    to: 2,
                    width: w.clone(),
                    height: h.clone(),
                },
                AdaptiveForm::Member {
                    from: 0,
                    to: 3,
                    width: w.clone(),
                    height: h.clone(),
                },
            ],
            repeat: Some(Repeat {
                count: s("Módulos"),
                nodes: vec![
                    AdaptiveNode::Lerp {
                        a: 0,
                        b: 1,
                        t: s("(i + 1) / n"),
                    },
                    AdaptiveNode::Lerp {
                        a: 3,
                        b: 2,
                        t: s("(i + 1) / n"),
                    },
                    AdaptiveNode::Lerp {
                        a: 3,
                        b: 2,
                        t: s("i / n"),
                    },
                ],
                forms: vec![
                    AdaptiveForm::Member {
                        from: 4,
                        to: 5,
                        width: w.clone(),
                        height: h.clone(),
                    },
                    AdaptiveForm::Member {
                        from: 6,
                        to: 4,
                        width: w.clone(),
                        height: h.clone(),
                    },
                ],
            }),
        },
        AdaptiveFamily {
            name: s("Brise entre 4 pontos"),
            description: s(
                "Lâminas entre o trilho de 1 a 2 e o de 4 a 3, giradas no próprio eixo pelo ângulo.",
            ),
            template: vec![
                [0.0, 0.0, 0.0],
                [3000.0, 0.0, 0.0],
                [3000.0, 0.0, 2000.0],
                [0.0, 0.0, 2000.0],
            ],
            parameters: vec![
                (s("Lâminas"), 12.0),
                (s("Largura da lâmina"), 150.0),
                (s("Espessura"), 20.0),
                (s("Ângulo"), 45.0),
            ],
            nodes: (0..4).map(|index| AdaptiveNode::Placed { index }).collect(),
            forms: Vec::new(),
            repeat: Some(Repeat {
                count: s("Lâminas"),
                nodes: vec![
                    AdaptiveNode::Lerp {
                        a: 0,
                        b: 3,
                        t: s("(i + 0.5) / n"),
                    },
                    AdaptiveNode::Lerp {
                        a: 1,
                        b: 2,
                        t: s("(i + 0.5) / n"),
                    },
                    AdaptiveNode::Offset {
                        from: 4,
                        d: [
                            s("0"),
                            s("[Largura da lâmina] * cos(Ângulo)"),
                            s("[Largura da lâmina] * sin(Ângulo)"),
                        ],
                    },
                    AdaptiveNode::Offset {
                        from: 5,
                        d: [
                            s("0"),
                            s("[Largura da lâmina] * cos(Ângulo)"),
                            s("[Largura da lâmina] * sin(Ângulo)"),
                        ],
                    },
                ],
                forms: vec![AdaptiveForm::Patch {
                    corners: vec![4, 5, 7, 6],
                    thickness: s("Espessura"),
                }],
            }),
        },
        AdaptiveFamily {
            name: s("Viga curva de pergolado 3 pontos"),
            description: s("Viga em curva de Bézier: apoio, ponto de controle e apoio."),
            template: vec![[0.0, 0.0, 0.0], [2500.0, 0.0, 600.0], [5000.0, 0.0, 0.0]],
            parameters: vec![(s("Largura"), 60.0), (s("Altura"), 160.0)],
            nodes: (0..3).map(|index| AdaptiveNode::Placed { index }).collect(),
            forms: vec![AdaptiveForm::CurvedMember {
                control: vec![0, 1, 2],
                width: s("Largura"),
                height: s("Altura"),
            }],
            repeat: None,
        },
    ]
}

impl Project {
    /// The adaptive family called `name`.
    pub fn adaptive_family(&self, name: &str) -> Option<AdaptiveFamily> {
        self.adaptive_families
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
            .cloned()
            .or_else(|| {
                catalogue()
                    .into_iter()
                    .find(|f| f.name.eq_ignore_ascii_case(name))
            })
    }

    /// Places `family` on `points` (metres), returning the instance id.
    pub fn place_adaptive(
        &mut self,
        family: &str,
        points: Vec<P3>,
        values: Vec<(String, f64)>,
    ) -> Result<u64, String> {
        let def = self
            .adaptive_family(family)
            .ok_or_else(|| format!("Componente '{family}' não encontrado."))?;
        if points.iter().flatten().any(|v| !v.is_finite()) {
            return Err("Pontos inválidos.".to_owned());
        }
        def.evaluate(&points, &values)?;
        let id = self.id();
        self.adaptive_instances.push(AdaptiveInstance {
            id,
            family: def.name,
            points,
            values,
        });
        Ok(id)
    }

    /// Works instance `id` out.
    pub fn adaptive_result(&self, id: u64) -> Result<AdaptiveResult, String> {
        let inst = self
            .adaptive_instances
            .iter()
            .find(|i| i.id == id)
            .ok_or("Componente adaptativo não encontrado.")?;
        let def = self
            .adaptive_family(&inst.family)
            .ok_or("Família do componente não encontrada.")?;
        def.evaluate(&inst.points, &inst.values)
    }

    /// Plan lines of every adaptive component.
    pub fn adaptive_marks(&self) -> Vec<PlanMark> {
        let mut out = Vec::new();
        for inst in &self.adaptive_instances {
            if let Ok(result) = self.adaptive_result(inst.id) {
                for (a, b) in result.lines {
                    out.push(PlanMark {
                        a: Point::new(a[0], a[1]),
                        b: Point::new(b[0], b[1]),
                        style: MarkStyle::Rake,
                    });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family(name: &str) -> AdaptiveFamily {
        catalogue().into_iter().find(|f| f.name == name).unwrap()
    }

    #[test]
    fn horn_recovers_a_rotation() {
        let from = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        // 90° about z: x → y, y → -x.
        let to: Vec<P3> = from.iter().map(|p| [-p[1] + 5.0, p[0], p[2]]).collect();
        let r = horn_rotation(&from, &to);
        let x = rotate(&r, [1.0, 0.0, 0.0]);
        assert!(
            (x[0]).abs() < 1e-9 && (x[1] - 1.0).abs() < 1e-9 && x[2].abs() < 1e-9,
            "{x:?}"
        );
        assert!(
            (length(newell(&[
                [0.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [2.0, 3.0, 0.0],
                [0.0, 3.0, 0.0]
            ])) / 2.0
                - 6.0)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn a_panel_on_four_clicks_is_clean_and_measured() {
        let panel = family("Painel de fachada 4 pontos");
        let points = vec![
            [0.0, 0.0, 0.0],
            [1.5, 0.0, 0.0],
            [1.5, 0.0, 3.0],
            [0.0, 0.0, 3.0],
        ];
        let r = panel.evaluate(&points, &[]).unwrap();
        assert_eq!(r.panels, 1);
        assert!((r.panel_area_m2 - 4.5).abs() < 1e-9);
        assert_eq!(r.members, 4);
        assert!((r.member_length_m - 9.0).abs() < 1e-9);
        let v = crate::domain::families::csg::volume(&r.triangles);
        assert!(v > 0.0);
        // A warped panel still gets one flat plane.
        let warped = vec![
            [0.0, 0.0, 0.0],
            [1.5, 0.0, 0.0],
            [1.5, 0.1, 3.0],
            [0.0, -0.1, 3.0],
        ];
        assert!(panel.evaluate(&warped, &[]).is_ok());
        assert!(panel.evaluate(&points[..3], &[]).is_err());
    }

    #[test]
    fn truss_and_brise_repeat_their_bays() {
        let truss = family("Treliça plana 4 pontos");
        let points = vec![
            [0.0, 0.0, 0.0],
            [6.0, 0.0, 0.0],
            [6.0, 0.0, 0.8],
            [0.0, 0.0, 0.8],
        ];
        let r = truss.evaluate(&points, &[]).unwrap();
        assert_eq!(r.members, 3 + 2 * 6);
        let r8 = truss.evaluate(&points, &[(s("Módulos"), 8.0)]).unwrap();
        assert_eq!(r8.members, 3 + 2 * 8);
        let brise = family("Brise entre 4 pontos");
        let points = vec![
            [0.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [3.0, 0.0, 2.0],
            [0.0, 0.0, 2.0],
        ];
        let r = brise.evaluate(&points, &[]).unwrap();
        assert_eq!(r.panels, 12);
        assert!(
            (r.panel_area_m2 - 12.0 * 3.0 * 0.15).abs() < 1e-6,
            "{}",
            r.panel_area_m2
        );
        let arch = family("Viga curva de pergolado 3 pontos");
        let r = arch
            .evaluate(&[[0.0, 0.0, 2.5], [2.5, 0.0, 3.1], [5.0, 0.0, 2.5]], &[])
            .unwrap();
        assert!(
            r.member_length_m > 5.0 && r.member_length_m < 5.5,
            "{}",
            r.member_length_m
        );
    }
}
