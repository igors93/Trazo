//! Full 3D space-frame Direct Stiffness Method solver (6 DOF per node:
//! `ux, uy, uz, rx, ry, rz`, Phase 6.6).
//!
//! Assembles the exact 12×12 Euler–Bernoulli 3D beam-column element stiffness
//! matrix (axial `EA/L`, Saint-Venant torsion `GJ/L`, strong-axis bending
//! `EI_z`, weak-axis bending `EI_y`), rotates via 3D direction cosines
//! `T^T k_local T`, solves `K_ff u_f = F_f` by partial-pivoted Gaussian
//! elimination, and recovers member internal forces (`N, Vy, Vz, T, My, Mz`).

use serde::{Deserialize, Serialize};

use crate::domain::{
    fixtures::Fixture,
    geometry::Point,
    model::Project,
    steel_profiles,
    structure::{Beam, CONCRETE_KN_M3},
};

mod project;

/// 3D nodal coordinates and boundary fixity (`[ux, uy, uz, rx, ry, rz]`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node3D {
    pub id: usize,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub fixed: [bool; 6],
    /// Applied nodal loads `[Fx, Fy, Fz (kN), Mx, My, Mz (kN·m)]`.
    pub load: [f64; 6],
}

/// 3D prismatic beam-column element connecting `start_node -> end_node`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member3D {
    pub id: usize,
    pub label: String,
    pub start_node: usize,
    pub end_node: usize,
    /// Young's modulus `E` (kN/m²).
    pub e_kn_m2: f64,
    /// Shear modulus `G` (kN/m²).
    pub g_kn_m2: f64,
    /// Cross-sectional area `A` (m²).
    pub area_m2: f64,
    /// Moment of inertia for bending in the local x–y plane (m⁴): sideways
    /// for a beam, along global Y for a column.
    pub iz_m4: f64,
    /// Moment of inertia for bending in the local x–z plane (m⁴): vertical
    /// for a beam, along global X for a column.
    pub iy_m4: f64,
    /// Torsional constant `J` (m⁴).
    pub j_m4: f64,
    /// Uniform gravity load along global `-Z` (kN/m, positive downwards).
    pub qz_kn_m: f64,
}

/// Internal forces recovered at both ends of a 3D frame member.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemberForce3D {
    pub member_id: usize,
    pub label: String,
    pub length_m: f64,
    /// Maximum axial force magnitude `|N|` (kN).
    pub max_axial_kn: f64,
    /// Maximum shear magnitude `max(|Vy|, |Vz|)` (kN).
    pub max_shear_kn: f64,
    /// Maximum torsional moment `|T|` (kN·m).
    pub max_torsion_knm: f64,
    /// Maximum bending moment `max(|My|, |Mz|)` (kN·m).
    pub max_moment_knm: f64,
}

/// Complete 3D space-frame analysis output.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Frame3DResult {
    pub node_count: usize,
    pub member_count: usize,
    pub free_dofs: usize,
    /// Nodal displacements `[ux, uy, uz (m), rx, ry, rz (rad)]` indexed by node index.
    pub displacements: Vec<[f64; 6]>,
    pub member_forces: Vec<MemberForce3D>,
    pub max_displacement_mm: f64,
    pub max_lateral_drift_mm: f64,
    pub max_axial_kn: f64,
    pub max_moment_knm: f64,
    pub max_torsion_knm: f64,
    pub equilibrium_residual_kn: f64,
    pub summary: String,
    /// What the analysis left out or the person may want to model.
    pub notes: Vec<String>,
}

/// Solve an arbitrary 3D space frame using the Direct Stiffness Method (6 DOF/node).
pub fn solve_frame_3d(nodes: &[Node3D], members: &[Member3D]) -> Result<Frame3DResult, String> {
    let n_nodes = nodes.len();
    if n_nodes < 2 || members.is_empty() {
        return Err("Pórtico 3D requer ao menos 2 nós e 1 barra.".to_owned());
    }
    let total_dofs = n_nodes * 6;
    let mut k_global = vec![0.0_f64; total_dofs * total_dofs];
    let mut f_global = vec![0.0_f64; total_dofs];

    for (ni, node) in nodes.iter().enumerate() {
        for d in 0..6 {
            f_global[ni * 6 + d] += node.load[d];
        }
    }

    // Assemble element stiffness matrices and equivalent nodal gravity loads.
    for m in members {
        if m.start_node >= n_nodes || m.end_node >= n_nodes || m.start_node == m.end_node {
            continue;
        }
        let na = &nodes[m.start_node];
        let nb = &nodes[m.end_node];
        let dx = nb.x - na.x;
        let dy = nb.y - na.y;
        let dz = nb.z - na.z;
        let l = (dx * dx + dy * dy + dz * dz).sqrt();
        if l < 1e-6 {
            continue;
        }
        let rot = rotation_3x3(dx, dy, dz, l);
        let k_loc = local_stiffness_12x12(m, l);
        let k_glob = rotate_12x12(&k_loc, &rot);

        let dof_map = [
            m.start_node * 6,
            m.start_node * 6 + 1,
            m.start_node * 6 + 2,
            m.start_node * 6 + 3,
            m.start_node * 6 + 4,
            m.start_node * 6 + 5,
            m.end_node * 6,
            m.end_node * 6 + 1,
            m.end_node * 6 + 2,
            m.end_node * 6 + 3,
            m.end_node * 6 + 4,
            m.end_node * 6 + 5,
        ];
        for r in 0..12 {
            let gr = dof_map[r];
            for c in 0..12 {
                let gc = dof_map[c];
                k_global[gr * total_dofs + gc] += k_glob[r][c];
            }
        }

        // Equivalent nodal load for uniform downward gravity load qz_kn_m.
        if m.qz_kn_m.abs() > 1e-9 {
            let half_w = 0.5 * m.qz_kn_m * l;
            f_global[m.start_node * 6 + 2] -= half_w;
            f_global[m.end_node * 6 + 2] -= half_w;
            // Fixed-end bending moment in global plane for horizontal beams.
            let l_xy = (dx * dx + dy * dy).sqrt();
            if l_xy > 1e-3 {
                let fem = m.qz_kn_m * l_xy * l_xy / 12.0;
                // Moment vector = r_hat x (-z_hat) = (-dy/l_xy, dx/l_xy, 0)
                let ux = dx / l_xy;
                let uy = dy / l_xy;
                f_global[m.start_node * 6 + 3] += -uy * fem;
                f_global[m.start_node * 6 + 4] += ux * fem;
                f_global[m.end_node * 6 + 3] -= -uy * fem;
                f_global[m.end_node * 6 + 4] -= ux * fem;
            }
        }
    }

    // Partition free DOFs.
    let mut free_indices = Vec::new();
    for (ni, node) in nodes.iter().enumerate() {
        for (d, &fixed) in node.fixed.iter().enumerate() {
            if !fixed {
                free_indices.push(ni * 6 + d);
            }
        }
    }
    let nf = free_indices.len();
    if nf == 0 {
        return Err("Todos os graus de liberdade do pórtico 3D estão engastados.".to_owned());
    }

    let mut k_ff = vec![0.0_f64; nf * nf];
    let mut f_f = vec![0.0_f64; nf];
    for (ri, &gr) in free_indices.iter().enumerate() {
        f_f[ri] = f_global[gr];
        for (ci, &gc) in free_indices.iter().enumerate() {
            k_ff[ri * nf + ci] = k_global[gr * total_dofs + gc];
        }
    }

    let u_f = solve_linear_system(nf, &mut k_ff, &mut f_f)?;
    let mut u_all = vec![0.0_f64; total_dofs];
    for (idx, &gdof) in free_indices.iter().enumerate() {
        u_all[gdof] = u_f[idx];
    }

    // Global equilibrium check on free DOFs: ||K_ff * u_f - F_f||_inf.
    let mut residual = 0.0_f64;
    for &gr in &free_indices {
        let mut ku = 0.0;
        for gc in 0..total_dofs {
            ku += k_global[gr * total_dofs + gc] * u_all[gc];
        }
        residual = residual.max((ku - f_global[gr]).abs());
    }

    // Extract nodal displacements and member internal forces.
    let mut displacements = Vec::with_capacity(n_nodes);
    let mut max_disp_m = 0.0_f64;
    let mut max_drift_m = 0.0_f64;
    for ni in 0..n_nodes {
        let base = ni * 6;
        let u = [
            u_all[base],
            u_all[base + 1],
            u_all[base + 2],
            u_all[base + 3],
            u_all[base + 4],
            u_all[base + 5],
        ];
        let total_t = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
        let lateral = (u[0] * u[0] + u[1] * u[1]).sqrt();
        max_disp_m = max_disp_m.max(total_t);
        max_drift_m = max_drift_m.max(lateral);
        displacements.push(u);
    }

    let mut member_forces = Vec::with_capacity(members.len());
    let mut max_axial = 0.0_f64;
    let mut max_moment = 0.0_f64;
    let mut max_torsion = 0.0_f64;

    for m in members {
        if m.start_node >= n_nodes || m.end_node >= n_nodes || m.start_node == m.end_node {
            continue;
        }
        let na = &nodes[m.start_node];
        let nb = &nodes[m.end_node];
        let dx = nb.x - na.x;
        let dy = nb.y - na.y;
        let dz = nb.z - na.z;
        let l = (dx * dx + dy * dy + dz * dz).sqrt();
        if l < 1e-6 {
            continue;
        }
        let rot = rotation_3x3(dx, dy, dz, l);
        let k_loc = local_stiffness_12x12(m, l);

        let mut u_glob = [0.0_f64; 12];
        for d in 0..6 {
            u_glob[d] = u_all[m.start_node * 6 + d];
            u_glob[6 + d] = u_all[m.end_node * 6 + d];
        }
        let u_loc = apply_rotation_vec(&rot, &u_glob);
        let mut f_loc = [0.0_f64; 12];
        for r in 0..12 {
            let mut sum = 0.0;
            for c in 0..12 {
                sum += k_loc[r][c] * u_loc[c];
            }
            f_loc[r] = sum;
        }

        let axial = f_loc[0].abs().max(f_loc[6].abs());
        let shear = f_loc[1]
            .abs()
            .max(f_loc[2].abs())
            .max(f_loc[7].abs())
            .max(f_loc[8].abs());
        let torsion = f_loc[3].abs().max(f_loc[9].abs());
        let end_moment = f_loc[4]
            .abs()
            .max(f_loc[5].abs())
            .max(f_loc[10].abs())
            .max(f_loc[11].abs());
        let midspan_bonus = if m.qz_kn_m.abs() > 1e-9 && (dx * dx + dy * dy).sqrt() > 1e-3 {
            m.qz_kn_m.abs() * l * l / 8.0
        } else {
            0.0
        };
        let moment = end_moment.max(midspan_bonus * 0.65);

        max_axial = max_axial.max(axial);
        max_moment = max_moment.max(moment);
        max_torsion = max_torsion.max(torsion);

        member_forces.push(MemberForce3D {
            member_id: m.id,
            label: m.label.clone(),
            length_m: l,
            max_axial_kn: axial,
            max_shear_kn: shear,
            max_torsion_knm: torsion,
            max_moment_knm: moment,
        });
    }

    let max_disp_mm = max_disp_m * 1000.0;
    let max_drift_mm = max_drift_m * 1000.0;
    let summary = format!(
        "Pórtico 3D ({n_nodes} nós, {} barras, {nf} GDL): desloc. máx. {:.2} mm · deriva lateral {:.2} mm · N_máx {:.1} kN · M_máx {:.1} kN·m · T_máx {:.2} kN·m.",
        member_forces.len(),
        max_disp_mm,
        max_drift_mm,
        max_axial,
        max_moment,
        max_torsion
    );

    Ok(Frame3DResult {
        node_count: n_nodes,
        member_count: member_forces.len(),
        free_dofs: nf,
        displacements,
        member_forces,
        max_displacement_mm: max_disp_mm,
        max_lateral_drift_mm: max_drift_mm,
        max_axial_kn: max_axial,
        max_moment_knm: max_moment,
        max_torsion_knm: max_torsion,
        equilibrium_residual_kn: residual,
        summary,
        notes: Vec::new(),
    })
}

/// Stiffness of one member, from its own material and section (review 7.5).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Section {
    e_kn_m2: f64,
    g_kn_m2: f64,
    area_m2: f64,
    iz_m4: f64,
    iy_m4: f64,
    j_m4: f64,
    /// Self-weight, kN/m.
    weight_kn_m: f64,
}

impl Section {
    fn member(self, id: usize, label: String, start: usize, end: usize, qz: f64) -> Member3D {
        Member3D {
            id,
            label,
            start_node: start,
            end_node: end,
            e_kn_m2: self.e_kn_m2,
            g_kn_m2: self.g_kn_m2,
            area_m2: self.area_m2,
            iz_m4: self.iz_m4,
            iy_m4: self.iy_m4,
            j_m4: self.j_m4,
            qz_kn_m: qz,
        }
    }
}

/// Saint-Venant torsion constant of an `a × b` rectangle.
fn rectangle_torsion_m4(a: f64, b: f64) -> f64 {
    let (long, short) = if a >= b { (a, b) } else { (b, a) };
    let ratio = short / long;
    long * short.powi(3) * (1.0 / 3.0 - 0.21 * ratio * (1.0 - ratio.powi(4) / 12.0))
}

/// Concrete modulus `Ecs` and shear modulus from the project's `fck`.
fn concrete_moduli(project: &Project) -> (f64, f64) {
    let e = project.structure.settings.modulus_kn_m2();
    (e, e / (2.0 * (1.0 + 0.2)))
}

/// Unit weight of structural steel, kN/m³.
const STEEL_KN_M3: f64 = steel_profiles::STEEL_DENSITY_KG_M3 * 9.81e-3;

/// Steel modulus and shear modulus (NBR 8800: `E` = 200 GPa, `ν` = 0,3).
fn steel_moduli() -> (f64, f64) {
    let e = steel_profiles::STEEL_E_KN_M2;
    (e, e / (2.0 * (1.0 + 0.3)))
}

/// A column: the steel profile the project gives it, or its concrete
/// rectangle, turned as the fixture is. Bending is resisted along global X
/// and Y as the plane frames do it.
fn column_section(project: &Project, column: &Fixture) -> Section {
    let profile = project
        .structure
        .steel_members
        .get(&column.id)
        .and_then(|spec| spec.resolve());
    // `strong` resists movement along the fixture's depth, `weak` along
    // its width.
    let ((e, g), area, strong, weak, j, unit_weight) = match profile {
        Some(profile) => (
            steel_moduli(),
            profile.area_m2(),
            profile.ix_m4(),
            profile.iy_m4(),
            profile.torsion_j_mm4() * 1e-12,
            STEEL_KN_M3,
        ),
        None => {
            let (w, d) = (column.width.max(0.10), column.depth.max(0.10));
            (
                concrete_moduli(project),
                w * d,
                w * d.powi(3) / 12.0,
                d * w.powi(3) / 12.0,
                rectangle_torsion_m4(w, d),
                CONCRETE_KN_M3,
            )
        }
    };
    let (sin, cos) = column.rotation_rad().sin_cos();
    let along_x = (sin * sin / strong + cos * cos / weak).recip();
    let along_y = (cos * cos / strong + sin * sin / weak).recip();
    // A vertical member's local y is global Y and its local z global X.
    Section {
        e_kn_m2: e,
        g_kn_m2: g,
        area_m2: area,
        iz_m4: along_y,
        iy_m4: along_x,
        j_m4: j,
        weight_kn_m: unit_weight * area,
    }
}

/// A beam: its steel profile, strong axis vertical, or its concrete
/// rectangle standing on its width. Gravity bends a horizontal member in
/// its local x–z plane, so the vertical inertia goes to `iy_m4`.
fn beam_section(project: &Project, beam: &Beam) -> Section {
    let profile = project
        .structure
        .steel_members
        .get(&beam.id)
        .and_then(|spec| spec.resolve());
    match profile {
        Some(profile) => {
            let (e, g) = steel_moduli();
            Section {
                e_kn_m2: e,
                g_kn_m2: g,
                area_m2: profile.area_m2(),
                iz_m4: profile.iy_m4(),
                iy_m4: profile.ix_m4(),
                j_m4: profile.torsion_j_mm4() * 1e-12,
                weight_kn_m: STEEL_KN_M3 * profile.area_m2(),
            }
        }
        None => {
            let (e, g) = concrete_moduli(project);
            let (b, h) = (beam.width_m.max(0.10), beam.height_m.max(0.15));
            Section {
                e_kn_m2: e,
                g_kn_m2: g,
                area_m2: b * h,
                iz_m4: h * b.powi(3) / 12.0,
                iy_m4: b * h.powi(3) / 12.0,
                j_m4: rectangle_torsion_m4(b, h),
                weight_kn_m: CONCRETE_KN_M3 * b * h,
            }
        }
    }
}

/// Builds and solves the 3D space frame of `project`: every floor's own
/// columns and beams at its own elevation (review 7.2, 7.4), stacked where
/// they line up.
pub fn analyze_project_frame_3d(project: &Project) -> Result<Frame3DResult, String> {
    let storeys = project.storey_structures();
    if storeys
        .iter()
        .all(|storey| storey.plan.structural_columns().next().is_none())
    {
        return Err(
            "Gere ou posicione pilares estruturais para montar o pórtico espacial 3D.".to_owned(),
        );
    }
    let settings = project.structure.settings;
    let base = if settings.frame_fixed_bases {
        [true; 6]
    } else {
        [true, true, true, false, false, false]
    };
    let mut builder = project::FrameBuilder::new(&storeys);
    builder.columns(base);
    builder.beam_ends();
    builder.beam_segments();
    let mut frame = builder.finish();
    if project.floors.levels.len() <= 1 && settings.floors > 1 {
        frame.notes.push(format!(
            "O projeto indica {} pavimentos, mas só o desenhado entra no pórtico 3D: desenhe os outros para analisá-los.",
            settings.floors
        ));
    }

    // Provisional loads, one storey at a time.
    let v0 = project
        .codes
        .site
        .wind_v0_ms
        .unwrap_or(project.structure.wind.v0_ms);
    let q_wind_kn_m2 = 0.613 * v0 * v0 * 1e-3;
    for (storey, tops) in storeys.iter().zip(&frame.storey_tops) {
        let height = storey.top_z - storey.base_z;
        let wind_per_column = (q_wind_kn_m2 * height * 2.5).clamp(1.0, 25.0);
        for &top in tops {
            frame.nodes[top].load = [wind_per_column, 0.0, -18.0, 0.0, 0.0, 0.0];
        }
    }
    for (member, part) in frame.members.iter_mut().zip(&frame.parts) {
        member.qz_kn_m = match *part {
            project::Part::Column { weight_kn_m } => weight_kn_m,
            project::Part::Beam => 12.0,
        };
    }
    if frame.members.is_empty() {
        return Err("Nenhum pilar ou viga apoiado para montar o pórtico espacial 3D.".to_owned());
    }

    let mut result = solve_frame_3d(&frame.nodes, &frame.members)?;
    result.notes = frame.notes;
    Ok(result)
}

/// The most beams a suggestion lists.
const MAX_SUGGESTED_BEAMS: usize = 8;

/// A note for a storey whose columns no beam joins: the pairs a beam could
/// join, aligned, 0,5 to 8 m apart and with no other column between them.
/// They are suggestions to model, never added to the analysis.
fn beam_suggestions(storey: &str, columns: &[(String, Point)]) -> Option<String> {
    if columns.len() < 2 {
        return None;
    }
    let mut pairs = Vec::new();
    for (i, (label_a, a)) in columns.iter().enumerate() {
        for (label_b, b) in &columns[i + 1..] {
            let distance = a.distance(*b);
            let aligned = (a.x - b.x).abs() < 0.35 || (a.y - b.y).abs() < 0.35;
            let blocked = columns.iter().any(|(_, c)| {
                let (nearest, t) = crate::domain::geometry::nearest_point_on_segment(*c, *a, *b);
                t > 1e-6 && t < 1.0 - 1e-6 && nearest.distance(*c) < 0.35
            });
            if aligned && distance > 0.5 && distance <= 8.0 && !blocked {
                pairs.push(format!("{label_a}–{label_b}"));
            }
        }
    }
    let total = pairs.len();
    pairs.truncate(MAX_SUGGESTED_BEAMS);
    let mut note = format!(
        "{storey}: nenhuma viga liga os pilares, que o pórtico 3D analisa isolados; ele só considera o que foi modelado."
    );
    if !pairs.is_empty() {
        note.push_str(&format!(
            " Vigas que poderiam ligá-los: {}",
            pairs.join(", ")
        ));
        if total > pairs.len() {
            note.push_str(&format!(" e mais {}", total - pairs.len()));
        }
        note.push('.');
    }
    Some(note)
}

fn local_stiffness_12x12(m: &Member3D, l: f64) -> [[f64; 12]; 12] {
    let mut k = [[0.0_f64; 12]; 12];
    let ea_l = m.e_kn_m2 * m.area_m2 / l;
    let gj_l = m.g_kn_m2 * m.j_m4 / l;
    let l2 = l * l;
    let l3 = l2 * l;

    let eiz_12 = 12.0 * m.e_kn_m2 * m.iz_m4 / l3;
    let eiz_6 = 6.0 * m.e_kn_m2 * m.iz_m4 / l2;
    let eiz_4 = 4.0 * m.e_kn_m2 * m.iz_m4 / l;
    let eiz_2 = 2.0 * m.e_kn_m2 * m.iz_m4 / l;

    let eiy_12 = 12.0 * m.e_kn_m2 * m.iy_m4 / l3;
    let eiy_6 = 6.0 * m.e_kn_m2 * m.iy_m4 / l2;
    let eiy_4 = 4.0 * m.e_kn_m2 * m.iy_m4 / l;
    let eiy_2 = 2.0 * m.e_kn_m2 * m.iy_m4 / l;

    // Axial (0, 6)
    k[0][0] = ea_l;
    k[0][6] = -ea_l;
    k[6][0] = -ea_l;
    k[6][6] = ea_l;

    // Torsion (3, 9)
    k[3][3] = gj_l;
    k[3][9] = -gj_l;
    k[9][3] = -gj_l;
    k[9][9] = gj_l;

    // Bending in local XY plane (uy=1, rz=5; uy2=7, rz2=11)
    k[1][1] = eiz_12;
    k[1][5] = eiz_6;
    k[1][7] = -eiz_12;
    k[1][11] = eiz_6;
    k[5][1] = eiz_6;
    k[5][5] = eiz_4;
    k[5][7] = -eiz_6;
    k[5][11] = eiz_2;
    k[7][1] = -eiz_12;
    k[7][5] = -eiz_6;
    k[7][7] = eiz_12;
    k[7][11] = -eiz_6;
    k[11][1] = eiz_6;
    k[11][5] = eiz_2;
    k[11][7] = -eiz_6;
    k[11][11] = eiz_4;

    // Bending in local XZ plane (uz=2, ry=4; uz2=8, ry2=10)
    k[2][2] = eiy_12;
    k[2][4] = -eiy_6;
    k[2][8] = -eiy_12;
    k[2][10] = -eiy_6;
    k[4][2] = -eiy_6;
    k[4][4] = eiy_4;
    k[4][8] = eiy_6;
    k[4][10] = eiy_2;
    k[8][2] = -eiy_12;
    k[8][4] = eiy_6;
    k[8][8] = eiy_12;
    k[8][10] = eiy_6;
    k[10][2] = -eiy_6;
    k[10][4] = eiy_2;
    k[10][8] = eiy_6;
    k[10][10] = eiy_4;

    k
}

fn rotation_3x3(dx: f64, dy: f64, dz: f64, l: f64) -> [[f64; 3]; 3] {
    let cx = dx / l;
    let cy = dy / l;
    let cz = dz / l;
    let l_xy = (cx * cx + cy * cy).sqrt();
    if l_xy < 1e-6 {
        // Vertical member: local x = +/- global Z, local y = global Y, local z = -/+ global X.
        let s = if cz >= 0.0 { 1.0 } else { -1.0 };
        [[0.0, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, 0.0]]
    } else {
        // Non-vertical member: local x along member, local y horizontal, local z upward in vertical plane.
        [
            [cx, cy, cz],
            [-cy / l_xy, cx / l_xy, 0.0],
            [-cx * cz / l_xy, -cy * cz / l_xy, l_xy],
        ]
    }
}

fn rotate_12x12(k_loc: &[[f64; 12]; 12], rot: &[[f64; 3]; 3]) -> [[f64; 12]; 12] {
    // Build block-diagonal 12x12 transformation T.
    let mut t = [[0.0_f64; 12]; 12];
    for block in 0..4 {
        let off = block * 3;
        for r in 0..3 {
            for c in 0..3 {
                t[off + r][off + c] = rot[r][c];
            }
        }
    }
    // tmp = k_loc * T
    let mut tmp = [[0.0_f64; 12]; 12];
    for i in 0..12 {
        for j in 0..12 {
            let mut sum = 0.0;
            for p in 0..12 {
                sum += k_loc[i][p] * t[p][j];
            }
            tmp[i][j] = sum;
        }
    }
    // out = T^T * tmp
    let mut out = [[0.0_f64; 12]; 12];
    for i in 0..12 {
        for j in 0..12 {
            let mut sum = 0.0;
            for p in 0..12 {
                sum += t[p][i] * tmp[p][j];
            }
            out[i][j] = sum;
        }
    }
    out
}

fn apply_rotation_vec(rot: &[[f64; 3]; 3], u_glob: &[f64; 12]) -> [f64; 12] {
    let mut out = [0.0_f64; 12];
    for block in 0..4 {
        let off = block * 3;
        for r in 0..3 {
            out[off + r] =
                rot[r][0] * u_glob[off] + rot[r][1] * u_glob[off + 1] + rot[r][2] * u_glob[off + 2];
        }
    }
    out
}

fn solve_linear_system(n: usize, a: &mut [f64], b: &mut [f64]) -> Result<Vec<f64>, String> {
    for k in 0..n {
        let mut pivot_row = k;
        let mut pivot_val = a[k * n + k].abs();
        for r in (k + 1)..n {
            let v = a[r * n + k].abs();
            if v > pivot_val {
                pivot_val = v;
                pivot_row = r;
            }
        }
        if pivot_val < 1e-12 {
            return Err(
                "Matriz de rigidez 3D singular (estrutura hipostática ou mecanismo).".to_owned(),
            );
        }
        if pivot_row != k {
            for c in k..n {
                a.swap(k * n + c, pivot_row * n + c);
            }
            b.swap(k, pivot_row);
        }
        let diag = a[k * n + k];
        for r in (k + 1)..n {
            let factor = a[r * n + k] / diag;
            if factor.abs() < 1e-18 {
                continue;
            }
            a[r * n + k] = 0.0;
            for c in (k + 1)..n {
                a[r * n + c] -= factor * a[k * n + c];
            }
            b[r] -= factor * b[k];
        }
    }
    let mut x = vec![0.0_f64; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for c in (i + 1)..n {
            sum -= a[i * n + c] * x[c];
        }
        x[i] = sum / a[i * n + i];
    }
    Ok(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::samples::SampleProject;

    #[test]
    fn cantilever_3d_matches_exact_euler_bernoulli_tip_deflection_and_torsion() {
        let l = 3.0;
        let e = 30_000_000.0; // 30 GPa in kN/m²
        let g = 12_500_000.0;
        let area = 0.04;
        let iz = 1.333_333e-4;
        let iy = 1.333_333e-4;
        let j = 2.0e-4;
        let p_z = -10.0; // 10 kN downward at tip
        let torque = 5.0; // 5 kN·m torsion at tip

        let nodes = vec![
            Node3D {
                id: 0,
                x: 0.0,
                y: 0.0,
                z: 0.0,
                fixed: [true; 6],
                load: [0.0; 6],
            },
            Node3D {
                id: 1,
                x: l,
                y: 0.0,
                z: 0.0,
                fixed: [false; 6],
                load: [0.0, 0.0, p_z, torque, 0.0, 0.0],
            },
        ];
        let members = vec![Member3D {
            id: 1,
            label: "Balanço 3D".to_owned(),
            start_node: 0,
            end_node: 1,
            e_kn_m2: e,
            g_kn_m2: g,
            area_m2: area,
            iz_m4: iz,
            iy_m4: iy,
            j_m4: j,
            qz_kn_m: 0.0,
        }];
        let res = solve_frame_3d(&nodes, &members).unwrap();
        let expected_uz = p_z * l.powi(3) / (3.0 * e * iy);
        let expected_rx = torque * l / (g * j);
        assert!(
            (res.displacements[1][2] - expected_uz).abs() < 1e-7,
            "uz={} expected={}",
            res.displacements[1][2],
            expected_uz
        );
        assert!(
            (res.displacements[1][3] - expected_rx).abs() < 1e-7,
            "rx={} expected={}",
            res.displacements[1][3],
            expected_rx
        );
        assert!(res.equilibrium_residual_kn < 1e-6);
        assert!((res.max_moment_knm - 30.0).abs() < 1e-3);
        assert!((res.max_torsion_knm - 5.0).abs() < 1e-3);
    }

    #[test]
    fn each_member_gets_its_own_material_and_section() {
        use crate::domain::{
            fixtures::FixtureKind, geometry::Point, steel_profiles::SteelMemberSpec,
        };
        let mut project = Project::default();
        let beam = Beam {
            id: 7,
            from: 1,
            to: 2,
            from_support: None,
            to_support: None,
            width_m: 0.15,
            height_m: 0.40,
        };
        // A concrete beam: the project's concrete, bent by gravity about its
        // strong axis (it used to bend about the weak one).
        let concrete = beam_section(&project, &beam);
        assert_eq!(concrete.e_kn_m2, project.structure.settings.modulus_kn_m2());
        assert!((concrete.iy_m4 - 0.15 * 0.40_f64.powi(3) / 12.0).abs() < 1e-12);
        assert!(concrete.iy_m4 > 7.0 * concrete.iz_m4);
        // The same beam in steel: steel's modulus and the profile's section.
        project
            .structure
            .steel_members
            .insert(7, SteelMemberSpec::default());
        let profile = SteelMemberSpec::default().resolve().unwrap();
        let steel = beam_section(&project, &beam);
        assert_eq!(steel.e_kn_m2, steel_profiles::STEEL_E_KN_M2);
        assert!((steel.iy_m4 - profile.ix_m4()).abs() < 1e-15);
        assert!((steel.area_m2 - profile.area_m2()).abs() < 1e-15);

        // A 20 × 40 cm concrete column, its long side along Y, is stiffest
        // against movement along Y; turned a quarter, along X.
        let standing = project
            .add_fixture(FixtureKind::Column, Point::new(0.0, 0.0), 0.20, 0.40, 0)
            .unwrap();
        let turned = project
            .add_fixture(FixtureKind::Column, Point::new(5.0, 0.0), 0.20, 0.40, 1)
            .unwrap();
        let section = |id| {
            let column = project.fixtures.iter().find(|f| f.id == id).unwrap();
            column_section(&project, column)
        };
        let (standing, turned) = (section(standing), section(turned));
        let strong = 0.20 * 0.40_f64.powi(3) / 12.0;
        assert!((standing.iz_m4 - strong).abs() < 1e-12, "{standing:?}");
        assert!((turned.iy_m4 - strong).abs() < 1e-12, "{turned:?}");
        assert_eq!(standing.e_kn_m2, concrete.e_kn_m2);
    }

    #[test]
    fn only_modelled_beams_are_analysed_and_the_missing_ones_suggested() {
        use crate::domain::fixtures::FixtureKind;
        let mut project = Project::default();
        let ids: Vec<u64> = [0.0, 4.0, 8.0]
            .into_iter()
            .map(|x| {
                project
                    .add_fixture(FixtureKind::Column, Point::new(x, 0.0), 0.20, 0.20, 0)
                    .unwrap()
            })
            .collect();
        let result = analyze_project_frame_3d(&project).expect("columns alone still solve");
        // Three columns and nothing else: no beam was invented.
        assert_eq!(result.member_count, 3, "{result:?}");
        let labels = project.structure_labels();
        let pair = |a: usize, b: usize| format!("{}–{}", labels[&ids[a]], labels[&ids[b]]);
        let notes = result.notes.join(" ");
        assert!(
            notes.contains(&pair(0, 1)) && notes.contains(&pair(1, 2)),
            "{notes}"
        );
        // A beam would pass over the middle column: not suggested.
        assert!(!notes.contains(&pair(0, 2)), "{notes}");
    }

    #[test]
    fn each_floor_stands_at_its_own_height_with_its_own_elements() {
        use crate::domain::{fixtures::FixtureKind, geometry::nearest_point_on_segment};
        let mut project = SampleProject::CasaTerrea.build();
        project.generate_structure();
        let ground = project.ensure_default_floor();
        let upper = project.add_floor("Superior", true, true);
        project.generate_structure();
        for level in &mut project.floors.levels {
            if level.id == upper {
                level.elevation_m = 3.2;
                level.ceiling_height_m = 2.7;
            } else {
                level.elevation_m = 0.0;
            }
        }
        // On the upper floor: a column bearing on a ground-floor beam, and
        // one over a room, with nothing under it.
        let below = project.storey_structures();
        let ground_plan = &below[0].plan;
        let beams: Vec<(u64, Point, Point)> = ground_plan
            .valid_beams()
            .filter_map(|beam| {
                let (a, b) = ground_plan.beam_endpoints(beam)?;
                Some((beam.id, a, b))
            })
            .collect();
        let (host, a, b) = *beams
            .iter()
            .max_by(|x, y| x.1.distance(x.2).total_cmp(&y.1.distance(y.2)))
            .unwrap();
        let clear = |p: Point| {
            beams
                .iter()
                .all(|(_, a, b)| nearest_point_on_segment(p, *a, *b).0.distance(p) > 0.5)
                && ground_plan
                    .structural_columns()
                    .all(|c| c.center.distance(p) > 0.5)
        };
        let open = ground_plan
            .rooms
            .iter()
            .filter_map(|room| ground_plan.room_centroid(room))
            .find(|p| clear(*p))
            .expect("a room centre away from the structure");
        project
            .add_fixture(FixtureKind::Column, a.lerp(b, 0.5), 0.20, 0.20, 0)
            .unwrap();
        let floating = project
            .add_fixture(FixtureKind::Column, open, 0.20, 0.20, 0)
            .unwrap();
        let floating_label = project.structure_labels()[&floating].clone();
        project.switch_floor(ground).unwrap();

        let storeys = project.storey_structures();
        assert_eq!(storeys.len(), 2);
        // Each floor at its own elevation, up to the next one or its own
        // ceiling height: not every storey at the open floor's height.
        let mm = |z: f64| (z * 1000.0).round() as i64;
        let heights: Vec<(i64, i64)> = storeys
            .iter()
            .map(|s| (mm(s.base_z), mm(s.top_z)))
            .collect();
        assert_eq!(heights, [(0, 3200), (3200, 5900)]);

        let mut builder = project::FrameBuilder::new(&storeys);
        builder.columns([true; 6]);
        builder.beam_ends();
        builder.beam_segments();
        let frame = builder.finish();
        let mut levels: Vec<i64> = frame
            .members
            .iter()
            .flat_map(|m| [m.start_node, m.end_node])
            .map(|node| (frame.nodes[node].z * 1000.0).round() as i64)
            .collect();
        levels.sort_unstable();
        levels.dedup();
        assert_eq!(levels, [0, 3200, 5900]);

        // Each floor's own beams, once: the ground floor's are not repeated
        // upstairs.
        for storey in &storeys {
            let labels = storey.plan.structure_labels();
            let suffix = format!(" · {}", storey.name);
            let mut built: Vec<&str> = frame
                .members
                .iter()
                .filter_map(|m| m.label.strip_suffix(&suffix))
                .map(|label| label.split(" (").next().unwrap_or(label))
                .filter(|label| label.starts_with('V'))
                .collect();
            built.sort_unstable();
            built.dedup();
            let mut own: Vec<&str> = storey
                .plan
                .valid_beams()
                .map(|beam| labels[&beam.id].as_str())
                .collect();
            own.sort_unstable();
            assert_eq!(built, own, "{}", storey.name);
        }
        // The ground beam under the upper column is cut where it bears.
        let host_label = &storeys[0].plan.structure_labels()[&host];
        assert!(
            frame
                .members
                .iter()
                .any(|m| m.label.starts_with(&format!("{host_label} (1/"))),
            "{:?}",
            frame.members.iter().map(|m| &m.label).collect::<Vec<_>>()
        );
        // The column with nothing under it and no beam on it is left out.
        let notes = frame.notes.join(" ");
        assert!(notes.contains(&floating_label), "{notes}");
        assert!(
            !frame
                .members
                .iter()
                .any(|m| m.label == format!("{floating_label} · Superior"))
        );
    }

    #[test]
    fn sample_house_builds_and_solves_3d_space_frame_with_equilibrium() {
        let mut p = SampleProject::CasaTerrea.build();
        p.generate_structure();
        let res = analyze_project_frame_3d(&p).expect("3D space frame should solve");
        assert!(res.node_count >= 8);
        assert!(res.member_count >= 6);
        assert!(res.max_displacement_mm > 0.0);
        assert!(res.equilibrium_residual_kn < 1e-4);
    }
}
