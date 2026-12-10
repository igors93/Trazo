//! Full 3D space-frame Direct Stiffness Method solver (6 DOF per node:
//! `ux, uy, uz, rx, ry, rz`, Phase 6.6).
//!
//! Assembles the exact 12×12 Euler–Bernoulli 3D beam-column element stiffness
//! matrix (axial `EA/L`, Saint-Venant torsion `GJ/L`, strong-axis bending
//! `EI_z`, weak-axis bending `EI_y`), rotates via 3D direction cosines
//! `T^T k_local T`, solves `K_ff u_f = F_f` by partial-pivoted Gaussian
//! elimination, and recovers member internal forces (`N, Vy, Vz, T, My, Mz`).

use serde::{Deserialize, Serialize};

use crate::domain::model::Project;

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
    /// Strong-axis moment of inertia `I_z` (m⁴).
    pub iz_m4: f64,
    /// Weak-axis moment of inertia `I_y` (m⁴).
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
    })
}

/// Automatically builds and solves a 3D structural space frame from `project`
/// columns, beams, storey elevations, concrete modulus, gravity loads, and lateral wind.
pub fn analyze_project_frame_3d(project: &Project) -> Result<Frame3DResult, String> {
    let report = project.cached_structure_report();
    if report.columns.is_empty() {
        return Err(
            "Gere ou posicione pilares estruturais para montar o pórtico espacial 3D.".to_owned(),
        );
    }

    // Concrete secant modulus Ecs ≈ 0.85 * 5600 * sqrt(fck) MPa -> kN/m².
    let fck_mpa = project.structure.settings.fck_mpa.max(20.0);
    let e_kn_m2 = 0.85 * 5600.0 * fck_mpa.sqrt() * 1000.0;
    let g_kn_m2 = e_kn_m2 / (2.0 * (1.0 + 0.2));

    let storey_h = project
        .active_floor()
        .map(|f| f.ceiling_height_m)
        .unwrap_or(project.wall_height)
        .max(2.6);
    let n_storeys = project.floors.levels.len().max(1);

    // Resolve XY coordinates of each structural column from its fixture.
    let col_coords: Vec<(u64, crate::domain::geometry::Point, f64, f64)> = report
        .columns
        .iter()
        .filter_map(|col| {
            let fix = project.fixtures.iter().find(|f| f.id == col.id)?;
            Some((col.id, fix.center, col.width_m, col.depth_m))
        })
        .collect();
    if col_coords.is_empty() {
        return Err(
            "Nenhum pilar com posição válida encontrado para montar o pórtico espacial 3D."
                .to_owned(),
        );
    }

    // Build vertical grid of nodes for each column across all storeys.
    let mut nodes: Vec<Node3D> = Vec::new();
    let mut members: Vec<Member3D> = Vec::new();
    let mut col_nodes: Vec<Vec<usize>> = Vec::with_capacity(col_coords.len());
    let mut col_id_to_idx: std::collections::HashMap<u64, usize> =
        std::collections::HashMap::with_capacity(col_coords.len());

    // Lateral wind nodal force per top column proportional to V0^2.
    let v0 = project
        .codes
        .site
        .wind_v0_ms
        .unwrap_or(project.structure.wind.v0_ms);
    let q_wind_kn_m2 = 0.613 * v0 * v0 * 1e-3;
    let wind_per_col_kn = (q_wind_kn_m2 * storey_h * 2.5).clamp(1.0, 25.0);

    for (ci, &(col_id, pos, w_m, d_m)) in col_coords.iter().enumerate() {
        col_id_to_idx.insert(col_id, ci);
        let mut stack = Vec::with_capacity(n_storeys + 1);
        for level in 0..=n_storeys {
            let id = nodes.len();
            let z = level as f64 * storey_h;
            let fixed = if level == 0 { [true; 6] } else { [false; 6] };
            let fx = if level > 0 { wind_per_col_kn } else { 0.0 };
            let fz = if level > 0 { -18.0 } else { 0.0 };
            nodes.push(Node3D {
                id,
                x: pos.x,
                y: pos.y,
                z,
                fixed,
                load: [fx, 0.0, fz, 0.0, 0.0, 0.0],
            });
            stack.push(id);
        }

        let bx = w_m.max(0.19);
        let by = d_m.max(0.19);
        let area = bx * by;
        let iz = bx * by.powi(3) / 12.0;
        let iy = by * bx.powi(3) / 12.0;
        let j = (iz + iy) * 0.28;

        for level in 0..n_storeys {
            members.push(Member3D {
                id: members.len() + 1,
                label: format!("P{}-L{}", ci + 1, level + 1),
                start_node: stack[level],
                end_node: stack[level + 1],
                e_kn_m2,
                g_kn_m2,
                area_m2: area,
                iz_m4: iz,
                iy_m4: iy,
                j_m4: j,
                qz_kn_m: 0.0,
            });
        }
        col_nodes.push(stack);
    }

    // Connect columns with beams on each upper storey via explicit `beam.from`/`beam.to` IDs.
    let mut connected_pairs = std::collections::HashSet::new();
    for beam in &project.structure.beams {
        if let (Some(&ia), Some(&ib)) = (col_id_to_idx.get(&beam.from), col_id_to_idx.get(&beam.to))
            && ia != ib
        {
            let pair = (ia.min(ib), ia.max(ib));
            if connected_pairs.insert(pair) {
                let b = beam.width_m.max(0.15);
                let h = beam.height_m.max(0.35);
                let area = b * h;
                let iz = b * h.powi(3) / 12.0;
                let iy = h * b.powi(3) / 12.0;
                let j = 0.22 * b.powi(3) * h;
                for (level, (&start_node, &end_node)) in
                    col_nodes[ia].iter().zip(&col_nodes[ib]).enumerate().skip(1)
                {
                    members.push(Member3D {
                        id: members.len() + 1,
                        label: format!("V{}-L{}", beam.id, level),
                        start_node,
                        end_node,
                        e_kn_m2,
                        g_kn_m2,
                        area_m2: area,
                        iz_m4: iz,
                        iy_m4: iy,
                        j_m4: j,
                        qz_kn_m: 12.0,
                    });
                }
            }
        }
    }

    // Fallback: if no explicit beams snapped to columns, connect adjacent columns along grid lines.
    if connected_pairs.is_empty() && col_coords.len() >= 2 {
        let b = 0.15_f64;
        let h = 0.40_f64;
        let area = b * h;
        let iz = b * h.powi(3) / 12.0;
        let iy = h * b.powi(3) / 12.0;
        let j = 0.22 * b.powi(3) * h;
        for i in 0..col_coords.len() {
            for j_idx in (i + 1)..col_coords.len() {
                let ca = col_coords[i].1;
                let cb = col_coords[j_idx].1;
                let d = ca.distance(cb);
                let aligned = (ca.x - cb.x).abs() < 0.35 || (ca.y - cb.y).abs() < 0.35;
                if aligned && d > 0.5 && d <= 8.0 {
                    for (level, (&start_node, &end_node)) in col_nodes[i]
                        .iter()
                        .zip(&col_nodes[j_idx])
                        .enumerate()
                        .skip(1)
                    {
                        members.push(Member3D {
                            id: members.len() + 1,
                            label: format!("V{}_{}-L{}", i + 1, j_idx + 1, level),
                            start_node,
                            end_node,
                            e_kn_m2,
                            g_kn_m2,
                            area_m2: area,
                            iz_m4: iz,
                            iy_m4: iy,
                            j_m4: j,
                            qz_kn_m: 10.0,
                        });
                    }
                }
            }
        }
    }

    solve_frame_3d(&nodes, &members)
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
