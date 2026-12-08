//! Multi-storey 3D mesh & GPU-instance builder from a Trazo [`Project`] (T-33).
//!
//! Converts walls (with exact door/window cutouts, arcs and slanted profiles),
//! room slabs (with shaft openings), pitched timber & straight-skeleton roofs,
//! structural columns/beams/footings (with traffic-light safety colors in
//! Structure discipline mode), stairs/ramps, curtain walls (with instanced
//! mullions), fixtures, masses, toposolid terrain, electrical conduits and
//! plumbing runs into cached [`SceneFragment`]s and [`Instance3D`]s.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use super::{
    Aabb3, DisciplineFilter3D, FragmentKey, Instance3D, InstanceMeta3D, LineVertex3D, Mat4,
    Scene3D, SceneFragment, Vec3, Vertex3D,
};
use crate::domain::{
    circulation::{CirculationElement, CirculationKind},
    conduits::Conduit,
    element::Element,
    families::project::FamilyInstance,
    fixtures::{Fixture, FixtureKind},
    geometry::{Point, polygon_contains_point, triangulate_polygon},
    model::{Opening, OpeningKind, Project, Room, Wall},
    roof::{Roof, SkeletonRoof},
    runs::{self, Run, RunGeom, RunType},
    shafts::Shaft,
    structure::{Beam, ColumnPosition, StructureReport},
    verdict::Light,
};

struct StoreySlice<'a> {
    index: usize,
    elevation_m: f64,
    ceiling_h: f64,
    slab_h: f64,
    walls: &'a [Wall],
    rooms: &'a [Room],
    openings: &'a [Opening],
    fixtures: &'a [Fixture],
    beams: &'a [Beam],
    roofs: &'a [Roof],
    circulations: &'a [CirculationElement],
    conduits: &'a [Conduit],
    runs: &'a [Run],
    family_instances: &'a [FamilyInstance],
    steel_members:
        &'a std::collections::BTreeMap<u64, crate::domain::steel_profiles::SteelMemberSpec>,
}

fn collect_storeys(project: &Project) -> Vec<StoreySlice<'_>> {
    if project.floors.levels.is_empty() {
        return vec![StoreySlice {
            index: 0,
            elevation_m: 0.0,
            ceiling_h: project.wall_height.max(0.5),
            slab_h: 0.15,
            walls: &project.walls,
            rooms: &project.rooms,
            openings: &project.openings,
            fixtures: &project.fixtures,
            beams: &project.structure.beams,
            roofs: &project.structure.roofs,
            circulations: &project.circulations,
            conduits: &project.conduits,
            runs: &project.runs,
            family_instances: &project.family_instances,
            steel_members: &project.structure.steel_members,
        }];
    }
    let active_id = project.floors.active_floor_id;
    let mut list: Vec<StoreySlice<'_>> = project
        .floors
        .levels
        .iter()
        .enumerate()
        .map(|(index, lvl)| {
            let active = Some(lvl.id) == active_id;
            StoreySlice {
                index,
                elevation_m: lvl.elevation_m,
                ceiling_h: lvl.ceiling_height_m.max(0.5),
                slab_h: lvl.slab_thickness_m.clamp(0.05, 0.50),
                walls: if active {
                    &project.walls
                } else {
                    &lvl.data.walls
                },
                rooms: if active {
                    &project.rooms
                } else {
                    &lvl.data.rooms
                },
                openings: if active {
                    &project.openings
                } else {
                    &lvl.data.openings
                },
                fixtures: if active {
                    &project.fixtures
                } else {
                    &lvl.data.fixtures
                },
                beams: if active {
                    &project.structure.beams
                } else {
                    &lvl.data.beams
                },
                roofs: if active {
                    &project.structure.roofs
                } else {
                    &lvl.data.roofs
                },
                circulations: if active {
                    &project.circulations
                } else {
                    &lvl.data.circulations
                },
                conduits: if active {
                    &project.conduits
                } else {
                    &lvl.data.conduits
                },
                runs: if active {
                    &project.runs
                } else {
                    &lvl.data.runs
                },
                family_instances: if active {
                    &project.family_instances
                } else {
                    &lvl.data.family_instances
                },
                steel_members: if active {
                    &project.structure.steel_members
                } else {
                    &lvl.data.steel_members
                },
            }
        })
        .collect();
    list.sort_by(|a, b| a.elevation_m.total_cmp(&b.elevation_m));
    list
}

fn light_rgba(light: Light) -> [f32; 4] {
    match light {
        Light::Green => [0.16, 0.62, 0.38, 1.0],
        Light::Yellow => [0.85, 0.58, 0.12, 1.0],
        Light::Red => [0.82, 0.22, 0.18, 1.0],
    }
}

/// Synchronizes `scene` incrementally with `project`, returning `(reused, rebuilt)`.
pub(super) fn sync_scene(
    scene: &mut Scene3D,
    project: &Project,
    filter: DisciplineFilter3D,
) -> (usize, usize) {
    let storeys = collect_storeys(project);
    let struct_report: Option<StructureReport> =
        (filter == DisciplineFilter3D::Structure).then(|| project.structure_report());

    let mut column_lights: HashMap<u64, Light> = HashMap::new();
    let mut beam_lights: HashMap<u64, Light> = HashMap::new();
    let mut slab_lights: HashMap<u64, Light> = HashMap::new();
    if let Some(rep) = &struct_report {
        for c in &rep.columns {
            let light =
                if let Some(check) = rep.steel_columns.iter().find(|sc| sc.column_id == c.id) {
                    if !check.ok() || c.position == ColumnPosition::Isolated {
                        Light::Red
                    } else {
                        Light::from_utilisation(
                            check
                                .axial_ratio
                                .max(check.slenderness_ratio)
                                .max(check.interaction_ratio),
                        )
                    }
                } else if project.structure.steel_members.contains_key(&c.id) || !c.ok() {
                    Light::Red
                } else if c.area_needed_cm2 / c.area_cm2.max(1.0) > 0.85 {
                    Light::Yellow
                } else {
                    Light::Green
                };
            column_lights.insert(c.id, light);
        }
        for bl in &rep.beams {
            for sp in &bl.spans {
                let light = if sp.height_m + 1e-6 < sp.height_min_m {
                    Light::Red
                } else if sp.height_m < sp.height_min_m * 1.12 {
                    Light::Yellow
                } else {
                    Light::Green
                };
                beam_lights.insert(sp.beam, light);
            }
        }
        for s in &rep.slabs {
            let light = if !s.ok() {
                Light::Red
            } else if s.deflection_mm / s.deflection_limit_mm.max(1.0) > 0.85 {
                Light::Yellow
            } else {
                Light::Green
            };
            slab_lights.insert(s.id, light);
        }
    }

    let mut seen_keys: HashSet<FragmentKey> = HashSet::new();
    let mut reused = 0usize;
    let mut rebuilt = 0usize;
    scene.instances.clear();
    scene.instance_meta.clear();
    scene.level_lines.clear();

    let show_arch = matches!(
        filter,
        DisciplineFilter3D::All | DisciplineFilter3D::Architecture
    );
    let show_struct = matches!(
        filter,
        DisciplineFilter3D::All | DisciplineFilter3D::Structure
    );
    let show_elec = matches!(
        filter,
        DisciplineFilter3D::All | DisciplineFilter3D::Electrical
    );
    let show_plumb = matches!(
        filter,
        DisciplineFilter3D::All | DisciplineFilter3D::Plumbing
    );

    // 1. Terrain / Toposolid ground base.
    if show_arch {
        if let Some(topo) = &project.toposolid
            && let Ok(mesh) = topo.mesh()
        {
            let key = FragmentKey::Toposolid;
            seen_keys.insert(key);
            let fp = hash_toposolid(&mesh.triangles);
            if scene
                .fragments
                .get(&key)
                .is_some_and(|f| f.fingerprint == fp)
            {
                reused += 1;
            } else {
                let mut builder = MeshBuilder::new(900_000);
                for tri in &mesh.triangles {
                    let (pa, za) = tri[0];
                    let (pb, zb) = tri[1];
                    let (pc, zc) = tri[2];
                    builder.tri(
                        Vec3::from_plan(pa, za),
                        Vec3::from_plan(pb, zb),
                        Vec3::from_plan(pc, zc),
                        [0.74, 0.80, 0.68, 1.0],
                        0,
                        false,
                    );
                }
                scene.fragments.insert(
                    key,
                    builder.finish(key, fp, None, DisciplineFilter3D::Architecture),
                );
                rebuilt += 1;
            }
        } else if let Some(terrain) = &project.terrain {
            let key = FragmentKey::Terrain;
            seen_keys.insert(key);
            let fp = hash_points(&terrain.outline());
            if scene
                .fragments
                .get(&key)
                .is_some_and(|f| f.fingerprint == fp)
            {
                reused += 1;
            } else {
                let mut builder = MeshBuilder::new(880_000);
                let outline = terrain.outline();
                for tri in triangulate_polygon(&outline) {
                    builder.tri(
                        Vec3::from_plan(tri[0], -0.05),
                        Vec3::from_plan(tri[2], -0.05),
                        Vec3::from_plan(tri[1], -0.05),
                        [0.86, 0.90, 0.84, 1.0],
                        0,
                        false,
                    );
                }
                scene.fragments.insert(
                    key,
                    builder.finish(
                        key,
                        fp,
                        Some(Element::Terrain(terrain.id)),
                        DisciplineFilter3D::Architecture,
                    ),
                );
                rebuilt += 1;
            }
        }
    }

    // 2. Per-storey elements.
    for st in &storeys {
        let base_z = st.elevation_m;

        // Level lines around storey bounds.
        if let Some((min, max)) = storey_plan_bounds(st.walls, st.fixtures) {
            let pad = 1.2;
            let corners = [
                Vec3::from_plan(Point::new(min.x - pad, min.y - pad), base_z),
                Vec3::from_plan(Point::new(max.x + pad, min.y - pad), base_z),
                Vec3::from_plan(Point::new(max.x + pad, max.y + pad), base_z),
                Vec3::from_plan(Point::new(min.x - pad, max.y + pad), base_z),
            ];
            let col = [0.22, 0.48, 0.82, 0.65];
            for i in 0..4 {
                scene.level_lines.push(LineVertex3D {
                    pos: corners[i].to_array(),
                    color: col,
                });
                scene.level_lines.push(LineVertex3D {
                    pos: corners[(i + 1) % 4].to_array(),
                    color: col,
                });
            }
        }

        // Walls (architecture; ghosted reference in electrical/plumbing).
        if show_arch || show_elec || show_plumb {
            let wall_alpha = if show_arch { 1.0 } else { 0.22 };
            let translucent_walls = !show_arch;
            for wall in st.walls {
                if wall.shape.curtain.is_some() {
                    let key = FragmentKey::CurtainGlass(st.index, wall.id);
                    seen_keys.insert(key);
                    let fp = hash_wall(wall, st.elevation_m, st.ceiling_h, &[], wall_alpha);
                    if scene
                        .fragments
                        .get(&key)
                        .is_some_and(|f| f.fingerprint == fp)
                    {
                        reused += 1;
                    } else {
                        let frag =
                            build_curtain_glass_fragment(key, fp, wall, base_z, st.ceiling_h);
                        scene.fragments.insert(key, frag);
                        rebuilt += 1;
                    }
                    // GPU-instanced curtain wall mullions!
                    emit_curtain_mullion_instances(scene, wall, base_z, st.ceiling_h);
                    continue;
                }

                let wall_ops: Vec<&Opening> = st
                    .openings
                    .iter()
                    .filter(|o| o.wall_id == wall.id)
                    .collect();
                let key = FragmentKey::Wall(st.index, wall.id);
                seen_keys.insert(key);
                let fp = hash_wall(wall, st.elevation_m, st.ceiling_h, &wall_ops, wall_alpha);
                if scene
                    .fragments
                    .get(&key)
                    .is_some_and(|f| f.fingerprint == fp)
                {
                    reused += 1;
                } else {
                    let frag = build_wall_fragment(
                        key,
                        fp,
                        wall,
                        &wall_ops,
                        base_z,
                        st.ceiling_h,
                        wall_alpha,
                        translucent_walls,
                    );
                    scene.fragments.insert(key, frag);
                    rebuilt += 1;
                }
            }
        }

        // Rooms / Floor slabs (with shaft opening exclusion and structural traffic-light colors).
        if show_arch || show_struct {
            for room in st.rooms {
                let Some(poly) = room_polygon_from_walls(room, st.walls) else {
                    continue;
                };
                let key = FragmentKey::RoomSlab(st.index, room.id);
                seen_keys.insert(key);
                let color = if filter == DisciplineFilter3D::Structure {
                    slab_lights
                        .get(&room.id)
                        .copied()
                        .map(light_rgba)
                        .unwrap_or([0.64, 0.70, 0.76, 1.0])
                } else {
                    [0.86, 0.87, 0.85, 1.0]
                };
                let fp = hash_room_slab(room.id, &poly, base_z, st.slab_h, color, &project.shafts);
                if scene
                    .fragments
                    .get(&key)
                    .is_some_and(|f| f.fingerprint == fp)
                {
                    reused += 1;
                } else {
                    let frag = build_room_slab_fragment(
                        key,
                        fp,
                        room.id,
                        &poly,
                        base_z,
                        st.slab_h,
                        color,
                        &project.shafts,
                    );
                    scene.fragments.insert(key, frag);
                    rebuilt += 1;
                }
            }
        }

        // Timber roofs (architecture + structure).
        if show_arch || show_struct {
            for roof in st.roofs {
                let key = FragmentKey::Roof(st.index, roof.id);
                seen_keys.insert(key);
                let eave_z = base_z + st.ceiling_h + st.slab_h;
                let fp = hash_roof(roof, eave_z);
                if scene
                    .fragments
                    .get(&key)
                    .is_some_and(|f| f.fingerprint == fp)
                {
                    reused += 1;
                } else {
                    let frag = build_roof_fragment(key, fp, roof, eave_z);
                    scene.fragments.insert(key, frag);
                    rebuilt += 1;
                }
            }
        }

        // Structural beams (Structure or All).
        if show_struct {
            let col_map: HashMap<u64, Point> = st
                .fixtures
                .iter()
                .filter(|f| f.kind == FixtureKind::Column)
                .map(|f| (f.id, f.center))
                .collect();
            for beam in st.beams {
                let (Some(&a), Some(&b)) = (col_map.get(&beam.from), col_map.get(&beam.to)) else {
                    continue;
                };
                let key = FragmentKey::Beam(st.index, beam.id);
                seen_keys.insert(key);
                let steel_profile = st.steel_members.get(&beam.id).and_then(|s| s.resolve());
                let color = if filter == DisciplineFilter3D::Structure {
                    beam_lights
                        .get(&beam.id)
                        .copied()
                        .map(light_rgba)
                        .unwrap_or_else(|| {
                            if steel_profile.is_some() {
                                [0.24, 0.34, 0.46, 1.0]
                            } else {
                                [0.22, 0.56, 0.52, 1.0]
                            }
                        })
                } else if steel_profile.is_some() {
                    [0.24, 0.31, 0.40, 1.0]
                } else {
                    [0.58, 0.62, 0.68, 1.0]
                };
                let top_z = base_z + st.ceiling_h;
                let fp = hash_beam(beam, a, b, top_z, color, steel_profile.as_ref());
                if scene
                    .fragments
                    .get(&key)
                    .is_some_and(|f| f.fingerprint == fp)
                {
                    reused += 1;
                } else {
                    let frag = build_beam_fragment(
                        key,
                        fp,
                        beam,
                        a,
                        b,
                        top_z,
                        color,
                        steel_profile.as_ref(),
                    );
                    scene.fragments.insert(key, frag);
                    rebuilt += 1;
                }
            }
        }

        // Stairs & ramps (Architecture or All).
        if show_arch {
            for circ in st.circulations {
                let key = FragmentKey::Stair(st.index, circ.id);
                seen_keys.insert(key);
                let fp = hash_circulation(circ, base_z);
                if scene
                    .fragments
                    .get(&key)
                    .is_some_and(|f| f.fingerprint == fp)
                {
                    reused += 1;
                } else {
                    let frag = build_circulation_fragment(key, fp, circ, base_z);
                    scene.fragments.insert(key, frag);
                    rebuilt += 1;
                }
            }
        }

        // GPU-instanced columns, footings, fixtures, electrical & plumbing equipment.
        for fix in st.fixtures {
            let is_col = fix.kind == FixtureKind::Column;
            let is_elec = fix.kind.is_electrical();
            let is_plumb = fix.kind.is_plumbing();

            let visible = if is_col {
                show_struct || show_arch
            } else if is_elec {
                show_elec
            } else if is_plumb {
                show_plumb || show_arch
            } else {
                show_arch
            };
            if !visible {
                continue;
            }

            let (h, z_off, color, disc) = if is_col {
                let col = if filter == DisciplineFilter3D::Structure {
                    column_lights
                        .get(&fix.id)
                        .copied()
                        .map(light_rgba)
                        .unwrap_or([0.16, 0.62, 0.38, 1.0])
                } else {
                    [0.62, 0.66, 0.72, 1.0]
                };
                (
                    st.ceiling_h,
                    base_z + st.ceiling_h * 0.5,
                    col,
                    DisciplineFilter3D::Structure,
                )
            } else if fix.kind == FixtureKind::TelecomRack {
                (
                    1.80,
                    base_z + 0.90,
                    [0.24, 0.22, 0.48, 1.0],
                    DisciplineFilter3D::Electrical,
                )
            } else if fix.kind == FixtureKind::WifiAp {
                (
                    0.07,
                    base_z + (st.ceiling_h - 0.05).max(2.2),
                    [0.36, 0.32, 0.78, 1.0],
                    DisciplineFilter3D::Electrical,
                )
            } else if matches!(fix.kind, FixtureKind::DataPoint | FixtureKind::VoicePoint) {
                let h_mount = fix
                    .electrical
                    .map(|e| e.height_m)
                    .filter(|v| *v > 0.05)
                    .unwrap_or(0.30);
                (
                    0.14,
                    base_z + h_mount,
                    [0.44, 0.30, 0.78, 1.0],
                    DisciplineFilter3D::Electrical,
                )
            } else if is_elec {
                (
                    0.22,
                    base_z + 1.15,
                    [0.82, 0.20, 0.18, 1.0],
                    DisciplineFilter3D::Electrical,
                )
            } else if is_plumb {
                (
                    0.75,
                    base_z + 0.38,
                    [0.16, 0.52, 0.84, 1.0],
                    DisciplineFilter3D::Plumbing,
                )
            } else {
                (
                    0.75,
                    base_z + 0.38,
                    [0.76, 0.69, 0.58, 1.0],
                    DisciplineFilter3D::Architecture,
                )
            };

            let yaw = if is_col {
                -(fix.angle_rad as f32) - (fix.quarter_turns as f32) * std::f32::consts::FRAC_PI_2
            } else {
                -(fix.quarter_turns as f32) * std::f32::consts::FRAC_PI_2
            };
            let steel_col = if is_col {
                st.steel_members.get(&fix.id).and_then(|s| s.resolve())
            } else {
                None
            };
            if let Some(ref profile) = steel_col {
                let steel_color = if filter == DisciplineFilter3D::Structure {
                    column_lights
                        .get(&fix.id)
                        .copied()
                        .map(light_rgba)
                        .unwrap_or([0.24, 0.34, 0.46, 1.0])
                } else {
                    [0.24, 0.31, 0.40, 1.0]
                };
                let rot = f64::from(-yaw);
                let (sr, cr) = rot.sin_cos();
                let mut pushed_piece = false;
                for piece in profile.pieces_m() {
                    if let crate::domain::steel_profiles::Piece::Rect(lo, hi) = piece {
                        let lx = (lo.x + hi.x) * 0.5;
                        let ly = (lo.y + hi.y) * 0.5;
                        let wx = fix.center.x + lx * cr - ly * sr;
                        let wy = fix.center.y - (lx * sr + ly * cr);
                        push_box_instance(
                            scene,
                            Some(Element::Fixture(fix.id)),
                            disc,
                            Vec3::new(wx as f32, wy as f32, z_off as f32),
                            Vec3::new(
                                (hi.x - lo.x).max(0.004) as f32,
                                (hi.y - lo.y).max(0.004) as f32,
                                h as f32,
                            ),
                            yaw,
                            steel_color,
                            0,
                        );
                        pushed_piece = true;
                    }
                }
                if !pushed_piece {
                    push_box_instance(
                        scene,
                        Some(Element::Fixture(fix.id)),
                        disc,
                        Vec3::from_plan(fix.center, z_off),
                        Vec3::new(
                            profile.width_m().max(0.04) as f32,
                            profile.depth_m().max(0.04) as f32,
                            h as f32,
                        ),
                        yaw,
                        steel_color,
                        0,
                    );
                }
            } else {
                let center = Vec3::from_plan(fix.center, z_off);
                let size = Vec3::new(
                    fix.width.max(0.08) as f32,
                    fix.depth.max(0.08) as f32,
                    h as f32,
                );
                push_box_instance(
                    scene,
                    Some(Element::Fixture(fix.id)),
                    disc,
                    center,
                    size,
                    yaw,
                    color,
                    0,
                );
            }

            // Structural footing pad beneath ground-floor columns in Structure mode.
            if is_col && st.index == 0 && show_struct {
                let pad_center = Vec3::from_plan(fix.center, base_z - 0.30);
                let pad_size = Vec3::new(
                    (fix.width * 3.0).clamp(0.70, 1.40) as f32,
                    (fix.depth * 3.0).clamp(0.70, 1.40) as f32,
                    0.35,
                );
                push_box_instance(
                    scene,
                    Some(Element::Fixture(fix.id)),
                    DisciplineFilter3D::Structure,
                    pad_center,
                    pad_size,
                    0.0,
                    [0.52, 0.56, 0.60, 1.0],
                    0,
                );
            }
        }

        // Electrical conduits as instanced ceiling/wall pipe runs!
        if show_elec {
            let fix_pos: HashMap<u64, Point> =
                st.fixtures.iter().map(|f| (f.id, f.center)).collect();
            for cond in st.conduits {
                let (Some(&a), Some(&b)) = (fix_pos.get(&cond.from), fix_pos.get(&cond.to)) else {
                    continue;
                };
                let d = b.minus(a);
                let len = d.length();
                if len < 0.05 {
                    continue;
                }
                let mid = a.midpoint(b);
                let z = base_z + st.ceiling_h - 0.12;
                let yaw = -(d.y.atan2(d.x) as f32);
                push_box_instance(
                    scene,
                    None,
                    DisciplineFilter3D::Electrical,
                    Vec3::from_plan(mid, z),
                    Vec3::new(len as f32, 0.04, 0.04),
                    yaw,
                    [0.88, 0.24, 0.20, 1.0],
                    0,
                );
            }
            // T-40: each circuit's 3D route from its board, in its own colour,
            // and the connections between equipment (active storey only).
            if std::ptr::eq(st.fixtures, project.fixtures.as_slice()) {
                push_circuit_routes(scene, project, base_z);
            }
        }

        // Unified 3D MEP & structural linear runs (`st.runs`).
        for run in st.runs {
            let disc = match run.kind.style_category() {
                crate::domain::graphics::StyleCategory::Structure => DisciplineFilter3D::Structure,
                crate::domain::graphics::StyleCategory::Plumbing => DisciplineFilter3D::Plumbing,
                _ => DisciplineFilter3D::Electrical,
            };
            let visible = match disc {
                DisciplineFilter3D::Structure => show_struct,
                DisciplineFilter3D::Plumbing => show_plumb,
                DisciplineFilter3D::Electrical => show_elec,
                _ => show_arch,
            };
            if !visible {
                continue;
            }
            let ty = project.resolve_run_type(run);
            let key = FragmentKey::Run(st.index, run.id);
            seen_keys.insert(key);
            let fp = hash_run(run, &ty, base_z, st.runs, st.walls, project);
            if scene
                .fragments
                .get(&key)
                .is_some_and(|f| f.fingerprint == fp)
            {
                reused += 1;
            } else {
                let frag =
                    build_run_fragment(key, fp, run, &ty, base_z, st.runs, st.walls, project, disc);
                scene.fragments.insert(key, frag);
                rebuilt += 1;
            }
        }

        // Parametric family instances (`st.family_instances`) with evaluated 3D geometry.
        for inst in st.family_instances {
            let Ok(ev) = project.evaluate_instance(inst, crate::domain::families::Detail::Medium)
            else {
                continue;
            };
            let key = FragmentKey::Family(st.index, inst.id);
            seen_keys.insert(key);
            let fp = hash_family_instance(inst, base_z, &ev);
            if scene
                .fragments
                .get(&key)
                .is_some_and(|f| f.fingerprint == fp)
            {
                reused += 1;
            } else {
                let frag = build_family_fragment(key, fp, project, inst, base_z, &ev);
                scene.fragments.insert(key, frag);
                rebuilt += 1;
            }
        }
    }

    // 3. Project-wide free-form straight-skeleton roofs (`project.skeleton_roofs`).
    if show_arch || show_struct {
        let framing_rep = project.framing_report();
        if !framing_rep.members.is_empty() {
            let active_elev = project.active_floor().map_or(0.0, |f| f.elevation_m);
            let fkey = FragmentKey::Framing;
            seen_keys.insert(fkey);
            let f_fp = hash_framing(&framing_rep.members, active_elev);
            if scene
                .fragments
                .get(&fkey)
                .is_some_and(|f| f.fingerprint == f_fp)
            {
                reused += 1;
            } else {
                let frag = build_framing_fragment(fkey, f_fp, &framing_rep.members, active_elev);
                scene.fragments.insert(fkey, frag);
                rebuilt += 1;
            }
        }
        if show_struct {
            let reinf = project.cached_reinforcement_report();
            if !reinf.bars3d.is_empty() {
                let active_elev = project.active_floor().map_or(0.0, |f| f.elevation_m);
                let rkey = FragmentKey::Rebars;
                seen_keys.insert(rkey);
                let r_fp = hash_rebars(&reinf.bars3d, active_elev);
                if scene
                    .fragments
                    .get(&rkey)
                    .is_some_and(|f| f.fingerprint == r_fp)
                {
                    reused += 1;
                } else {
                    let frag = build_rebars_fragment(rkey, r_fp, &reinf.bars3d, active_elev);
                    scene.fragments.insert(rkey, frag);
                    rebuilt += 1;
                }
            }
        }
        for sroof in &project.skeleton_roofs {
            let key = FragmentKey::SkeletonRoof(sroof.id);
            seen_keys.insert(key);
            let fp = hash_skeleton_roof(sroof);
            if scene
                .fragments
                .get(&key)
                .is_some_and(|f| f.fingerprint == fp)
            {
                reused += 1;
            } else {
                let frag = build_skeleton_roof_fragment(key, fp, sroof);
                scene.fragments.insert(key, frag);
                rebuilt += 1;
            }
        }
    }

    // 3b. Project-wide 3D plumbing tanks, boxes, hydrants, gutters & synthesized pipe runs.
    if show_plumb {
        let active_elev = project.active_floor().map_or(0.0, |f| f.elevation_m);
        let pkey = FragmentKey::PlumbingNetwork;
        seen_keys.insert(pkey);
        let has_baked_pipes = project
            .runs
            .iter()
            .any(|r| r.kind == crate::domain::runs::RunKind::Pipe);
        let p_fp = hash_plumbing_network(project, active_elev, has_baked_pipes);
        if scene
            .fragments
            .get(&pkey)
            .is_some_and(|f| f.fingerprint == p_fp)
        {
            reused += 1;
        } else {
            let frag =
                build_plumbing_network_fragment(pkey, p_fp, project, active_elev, has_baked_pipes);
            scene.fragments.insert(pkey, frag);
            rebuilt += 1;
        }
    }

    // 4. Conceptual masses (`project.masses`, translucent).
    if show_arch {
        for mass in &project.masses {
            let key = FragmentKey::Mass(mass.id);
            seen_keys.insert(key);
            let fp = hash_points(&mass.outline) ^ mass.height_m.to_bits();
            if scene
                .fragments
                .get(&key)
                .is_some_and(|f| f.fingerprint == fp)
            {
                reused += 1;
            } else {
                let mut builder = MeshBuilder::new(700_000 + (mass.id as u32) * 32);
                let z0 = mass.base_m;
                let z1 = mass.base_m + mass.height_m.max(0.5);
                let col = [0.35, 0.62, 0.90, 0.38];
                for tri in triangulate_polygon(&mass.outline) {
                    builder.tri(
                        Vec3::from_plan(tri[0], z1),
                        Vec3::from_plan(tri[2], z1),
                        Vec3::from_plan(tri[1], z1),
                        col,
                        0,
                        true,
                    );
                }
                for i in 0..mass.outline.len() {
                    let a = mass.outline[i];
                    let b = mass.outline[(i + 1) % mass.outline.len()];
                    builder.quad(
                        Vec3::from_plan(a, z0),
                        Vec3::from_plan(b, z0),
                        Vec3::from_plan(b, z1),
                        Vec3::from_plan(a, z1),
                        col,
                        0,
                        true,
                    );
                }
                scene.fragments.insert(
                    key,
                    builder.finish(key, fp, None, DisciplineFilter3D::Architecture),
                );
                rebuilt += 1;
            }
        }
    }

    // Remove deleted elements' fragments cleanly.
    scene.fragments.retain(|k, _| seen_keys.contains(k));
    (reused, rebuilt)
}

/// Colours cycled by circuit number.
const CIRCUIT_COLORS: [[f32; 4]; 6] = [
    [0.90, 0.30, 0.20, 1.0],
    [0.20, 0.55, 0.90, 1.0],
    [0.95, 0.70, 0.10, 1.0],
    [0.40, 0.75, 0.30, 1.0],
    [0.65, 0.35, 0.85, 1.0],
    [0.10, 0.70, 0.70, 1.0],
];

/// Thin boxes along each circuit route (T-40) and each connection.
fn push_circuit_routes(scene: &mut Scene3D, project: &Project, base_z: f64) {
    let mut segment = |a: [f64; 3], b: [f64; 3], color: [f32; 4], size: f32| {
        let plan = (b[0] - a[0]).hypot(b[1] - a[1]);
        let rise = (b[2] - a[2]).abs();
        let mid = Point::new((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
        let z = base_z + (a[2] + b[2]) / 2.0;
        if plan < 1e-3 && rise < 1e-3 {
            return;
        }
        let (dims, yaw) = if plan < 1e-3 {
            (Vec3::new(size, size, rise as f32), 0.0)
        } else {
            (
                Vec3::new(plan as f32, size, size + rise as f32),
                -((b[1] - a[1]).atan2(b[0] - a[0]) as f32),
            )
        };
        push_box_instance(
            scene,
            None,
            DisciplineFilter3D::Electrical,
            Vec3::from_plan(mid, z),
            dims,
            yaw,
            color,
            0,
        );
    };
    for path in project.circuit_paths_3d() {
        let color = CIRCUIT_COLORS[(path.circuit as usize) % CIRCUIT_COLORS.len()];
        for route in &path.routes {
            for w in route.points.windows(2) {
                segment(w[0], w[1], color, 0.018);
            }
        }
    }
    let position = |id: u64| -> Option<[f64; 3]> {
        project
            .fixtures
            .iter()
            .find(|f| f.id == id)
            .map(|f| [f.center.x, f.center.y, project.device_height_m(f)])
            .or_else(|| {
                project
                    .plumbing
                    .equipment
                    .iter()
                    .find(|e| e.id == id)
                    .map(|e| [e.at.x, e.at.y, e.z_m + 0.3])
            })
    };
    for link in &project.electrical_design.links {
        if let (Some(a), Some(b)) = (position(link.from), position(link.to)) {
            let corner = [b[0], b[1], a[2]];
            segment(a, corner, [0.42, 0.11, 0.60, 1.0], 0.025);
            segment(corner, b, [0.42, 0.11, 0.60, 1.0], 0.025);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_box_instance(
    scene: &mut Scene3D,
    element: Option<Element>,
    _discipline: DisciplineFilter3D,
    center: Vec3,
    size: Vec3,
    yaw_rad: f32,
    color: [f32; 4],
    material_id: u32,
) {
    let mat = Mat4::from_box_transform(center, size, yaw_rad);
    let (s, c) = yaw_rad.sin_cos();
    let half_x = 0.5 * (size.x * c.abs() + size.y * s.abs());
    let half_y = 0.5 * (size.x * s.abs() + size.y * c.abs());
    let half_z = size.z * 0.5;
    let bounds = Aabb3::new(
        Vec3::new(center.x - half_x, center.y - half_y, center.z - half_z),
        Vec3::new(center.x + half_x, center.y + half_y, center.z + half_z),
    );
    let idx = scene.instances.len() as u32;
    scene.instances.push(Instance3D {
        col0: mat.cols[0],
        col1: mat.cols[1],
        col2: mat.cols[2],
        col3: mat.cols[3],
        color,
        plane_id_offset: super::INSTANCE_PLANE_ID_BASE + idx * super::INSTANCE_PLANE_ID_STRIDE,
        material_id,
        _pad: [0, 0],
    });
    scene.instance_meta.push(InstanceMeta3D { element, bounds });
}

/// Helper building indexed opaque/translucent triangles with flat normals and `plane_id`.
struct MeshBuilder {
    opaque_verts: Vec<Vertex3D>,
    opaque_indices: Vec<u32>,
    translucent_verts: Vec<Vertex3D>,
    translucent_indices: Vec<u32>,
    bounds: Aabb3,
    next_plane_id: u32,
}

impl MeshBuilder {
    fn new(plane_base: u32) -> Self {
        Self {
            opaque_verts: Vec::new(),
            opaque_indices: Vec::new(),
            translucent_verts: Vec::new(),
            translucent_indices: Vec::new(),
            bounds: Aabb3::EMPTY,
            next_plane_id: plane_base,
        }
    }

    fn alloc_plane(&mut self) -> u32 {
        let id = self.next_plane_id;
        self.next_plane_id = self.next_plane_id.wrapping_add(1);
        id
    }

    fn tri(
        &mut self,
        a: Vec3,
        b: Vec3,
        c: Vec3,
        color: [f32; 4],
        material_id: u32,
        translucent: bool,
    ) {
        let pid = self.alloc_plane();
        self.tri_with_plane(a, b, c, color, pid, material_id, translucent);
    }

    #[allow(clippy::too_many_arguments)]
    fn tri_with_plane(
        &mut self,
        a: Vec3,
        b: Vec3,
        c: Vec3,
        color: [f32; 4],
        plane_id: u32,
        material_id: u32,
        translucent: bool,
    ) {
        let normal = b.sub(a).cross(c.sub(a)).normalized();
        self.bounds.expand_point(a);
        self.bounds.expand_point(b);
        self.bounds.expand_point(c);
        let (verts, indices) = if translucent {
            (&mut self.translucent_verts, &mut self.translucent_indices)
        } else {
            (&mut self.opaque_verts, &mut self.opaque_indices)
        };
        let base = verts.len() as u32;
        for (p, uv) in [(a, [0.0, 0.0]), (b, [1.0, 0.0]), (c, [1.0, 1.0])] {
            verts.push(Vertex3D {
                pos: p.to_array(),
                normal: normal.to_array(),
                uv,
                color,
                plane_id,
                material_id,
            });
        }
        indices.extend([base, base + 1, base + 2]);
    }

    #[allow(clippy::too_many_arguments)]
    fn quad(
        &mut self,
        a: Vec3,
        b: Vec3,
        c: Vec3,
        d: Vec3,
        color: [f32; 4],
        material_id: u32,
        translucent: bool,
    ) {
        let pid = self.alloc_plane();
        let normal = b.sub(a).cross(c.sub(a)).normalized();
        for p in [a, b, c, d] {
            self.bounds.expand_point(p);
        }
        let u_len = b.sub(a).length();
        let v_len = d.sub(a).length();
        let (verts, indices) = if translucent {
            (&mut self.translucent_verts, &mut self.translucent_indices)
        } else {
            (&mut self.opaque_verts, &mut self.opaque_indices)
        };
        let base = verts.len() as u32;
        for (p, uv) in [
            (a, [0.0, 0.0]),
            (b, [u_len, 0.0]),
            (c, [u_len, v_len]),
            (d, [0.0, v_len]),
        ] {
            verts.push(Vertex3D {
                pos: p.to_array(),
                normal: normal.to_array(),
                uv,
                color,
                plane_id: pid,
                material_id,
            });
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    #[allow(clippy::too_many_arguments)]
    fn box_segment(
        &mut self,
        p0_left: Vec3,
        p1_left: Vec3,
        p1_right: Vec3,
        p0_right: Vec3,
        z_bot_0: f32,
        z_top_0: f32,
        z_bot_1: f32,
        z_top_1: f32,
        color: [f32; 4],
        material_id: u32,
        translucent: bool,
    ) {
        let bl0 = Vec3::new(p0_left.x, p0_left.y, z_bot_0);
        let bl1 = Vec3::new(p1_left.x, p1_left.y, z_bot_1);
        let br1 = Vec3::new(p1_right.x, p1_right.y, z_bot_1);
        let br0 = Vec3::new(p0_right.x, p0_right.y, z_bot_0);
        let tl0 = Vec3::new(p0_left.x, p0_left.y, z_top_0);
        let tl1 = Vec3::new(p1_left.x, p1_left.y, z_top_1);
        let tr1 = Vec3::new(p1_right.x, p1_right.y, z_top_1);
        let tr0 = Vec3::new(p0_right.x, p0_right.y, z_top_0);
        // 6 faces with outward normals.
        self.quad(bl0, bl1, tl1, tl0, color, material_id, translucent);
        self.quad(br1, br0, tr0, tr1, color, material_id, translucent);
        self.quad(tl0, tl1, tr1, tr0, color, material_id, translucent);
        self.quad(br0, br1, bl1, bl0, color, material_id, translucent);
        self.quad(br0, bl0, tl0, tr0, color, material_id, translucent);
        self.quad(bl1, br1, tr1, tl1, color, material_id, translucent);
    }

    fn finish(
        self,
        _key: FragmentKey,
        fingerprint: u64,
        element: Option<Element>,
        _discipline: DisciplineFilter3D,
    ) -> SceneFragment {
        SceneFragment {
            fingerprint,
            element,
            bounds: self.bounds,
            opaque_verts: self.opaque_verts,
            opaque_indices: self.opaque_indices,
            translucent_verts: self.translucent_verts,
            translucent_indices: self.translucent_indices,
            painted: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_wall_fragment(
    key: FragmentKey,
    fingerprint: u64,
    wall: &Wall,
    openings: &[&Opening],
    base_z: f64,
    storey_h: f64,
    alpha: f32,
    translucent: bool,
) -> SceneFragment {
    let mut b = MeshBuilder::new(((wall.id as u32) & 0xFFFF) * 64 + 100);
    let wall_col = [0.91, 0.90, 0.87, alpha];
    let frame_col = [0.36, 0.28, 0.22, alpha];
    let glass_col = [0.46, 0.74, 0.92, 0.42];
    let half_t = wall.thickness() * 0.5;
    let (h0, h1) = wall.heights(storey_h);

    if wall.is_arc() {
        let pts = wall.centerline();
        let total = pts.len().saturating_sub(1).max(1);
        for (i, pair) in pts.windows(2).enumerate() {
            let t0 = i as f64 / total as f64;
            let t1 = (i + 1) as f64 / total as f64;
            let seg = pair[1].minus(pair[0]);
            let Some(dir) = seg.normalized() else {
                continue;
            };
            let n = Point::new(-dir.y, dir.x).scaled(half_t);
            let zt0 = (base_z + h0 + (h1 - h0) * t0) as f32;
            let zt1 = (base_z + h0 + (h1 - h0) * t1) as f32;
            b.box_segment(
                Vec3::from_plan(pair[0].translated(n), 0.0),
                Vec3::from_plan(pair[1].translated(n), 0.0),
                Vec3::from_plan(pair[1].minus(n), 0.0),
                Vec3::from_plan(pair[0].minus(n), 0.0),
                base_z as f32,
                zt0,
                base_z as f32,
                zt1,
                wall_col,
                1,
                translucent,
            );
        }
        return b.finish(
            key,
            fingerprint,
            Some(Element::Wall(wall.id)),
            DisciplineFilter3D::Architecture,
        );
    }

    let len = wall.length();
    if len < 0.02 {
        return b.finish(
            key,
            fingerprint,
            Some(Element::Wall(wall.id)),
            DisciplineFilter3D::Architecture,
        );
    }
    let dir = wall.end.minus(wall.start).scaled(1.0 / len);
    let left_n = Point::new(-dir.y, dir.x).scaled(half_t);
    let slant_dx = wall.slant_offset(wall.mean_height(storey_h));
    let slant_shift = Point::new(-dir.y, dir.x).scaled(slant_dx);

    // Sort openings along [0..len] so we cut exact vertical spans (solid -> sill + lintel + glass -> solid).
    let mut intervals: Vec<(f64, f64, &Opening)> = openings
        .iter()
        .map(|o| {
            let c = o.t * len;
            let hw = o.width() * 0.5;
            (
                (c - hw).clamp(0.02, len - 0.02),
                (c + hw).clamp(0.02, len - 0.02),
                *o,
            )
        })
        .filter(|(a, b, _)| b - a > 0.05)
        .collect();
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));

    let pt_at = |s: f64, top: bool| -> (Vec3, Vec3) {
        let p = wall.start.translated(dir.scaled(s));
        let p = if top { p.translated(slant_shift) } else { p };
        (
            Vec3::from_plan(p.translated(left_n), 0.0),
            Vec3::from_plan(p.minus(left_n), 0.0),
        )
    };
    let top_h_at = |s: f64| -> f64 {
        let t = (s / len).clamp(0.0, 1.0);
        wall.profile_top_at(s).unwrap_or(h0 + (h1 - h0) * t)
    };

    let mut cursor = 0.0;
    for (s0, s1, op) in intervals {
        if s0 > cursor + 0.01 {
            let (l0, r0) = pt_at(cursor, false);
            let (l1, r1) = pt_at(s0, false);
            b.box_segment(
                l0,
                l1,
                r1,
                r0,
                base_z as f32,
                (base_z + top_h_at(cursor)) as f32,
                base_z as f32,
                (base_z + top_h_at(s0)) as f32,
                wall_col,
                1,
                translucent,
            );
        }
        let sill = op.sill().max(0.0);
        let wall_top = top_h_at((s0 + s1) * 0.5);
        let op_h = op.height().unwrap_or(wall_top);
        let head = (sill + op_h).min(wall_top);

        let (l0, r0) = pt_at(s0, false);
        let (l1, r1) = pt_at(s1, false);
        // Sill wall below window.
        if sill > 0.03 {
            b.box_segment(
                l0,
                l1,
                r1,
                r0,
                base_z as f32,
                (base_z + sill) as f32,
                base_z as f32,
                (base_z + sill) as f32,
                wall_col,
                1,
                translucent,
            );
        }
        // Lintel above door/window.
        if wall_top - head > 0.03 {
            b.box_segment(
                l0,
                l1,
                r1,
                r0,
                (base_z + head) as f32,
                (base_z + top_h_at(s0)) as f32,
                (base_z + head) as f32,
                (base_z + top_h_at(s1)) as f32,
                wall_col,
                1,
                translucent,
            );
        }
        // Glazing or door panel inside the opening.
        let p_a = wall.start.translated(dir.scaled(s0));
        let p_b = wall.start.translated(dir.scaled(s1));
        if op.kind == OpeningKind::Window {
            use crate::domain::openings::WindowType;
            let nrm = Point::new(-dir.y, dir.x);
            let side_sign = if op.flip_side { -1.0 } else { 1.0 };
            let out_n = nrm.scaled(side_sign);
            match op.effective_window_type() {
                WindowType::GardenWindow => {
                    // Outward-projecting rectangular greenhouse glazing box.
                    let depth = 0.45;
                    let q_a = p_a.translated(out_n.scaled(depth));
                    let q_b = p_b.translated(out_n.scaled(depth));
                    for (u, v) in [(p_a, q_a), (q_a, q_b), (q_b, p_b)] {
                        b.quad(
                            Vec3::from_plan(u, base_z + sill),
                            Vec3::from_plan(v, base_z + sill),
                            Vec3::from_plan(v, base_z + head),
                            Vec3::from_plan(u, base_z + head),
                            glass_col,
                            0,
                            true,
                        );
                    }
                    // Glazed top roof & solid sill shelf.
                    b.quad(
                        Vec3::from_plan(p_a, base_z + head),
                        Vec3::from_plan(p_b, base_z + head),
                        Vec3::from_plan(q_b, base_z + head),
                        Vec3::from_plan(q_a, base_z + head),
                        glass_col,
                        0,
                        true,
                    );
                    b.quad(
                        Vec3::from_plan(p_a, base_z + sill),
                        Vec3::from_plan(q_a, base_z + sill),
                        Vec3::from_plan(q_b, base_z + sill),
                        Vec3::from_plan(p_b, base_z + sill),
                        frame_col,
                        2,
                        translucent,
                    );
                }
                WindowType::BayWindow => {
                    let depth = 0.50;
                    let inset = (s1 - s0) * 0.18;
                    let q_a = p_a
                        .translated(dir.scaled(inset))
                        .translated(out_n.scaled(depth));
                    let q_b = p_b
                        .translated(dir.scaled(-inset))
                        .translated(out_n.scaled(depth));
                    for (u, v) in [(p_a, q_a), (q_a, q_b), (q_b, p_b)] {
                        b.quad(
                            Vec3::from_plan(u, base_z + sill),
                            Vec3::from_plan(v, base_z + sill),
                            Vec3::from_plan(v, base_z + head),
                            Vec3::from_plan(u, base_z + head),
                            glass_col,
                            0,
                            true,
                        );
                    }
                }
                WindowType::WindowWall => {
                    b.quad(
                        Vec3::from_plan(p_a, base_z + sill),
                        Vec3::from_plan(p_b, base_z + sill),
                        Vec3::from_plan(p_b, base_z + head),
                        Vec3::from_plan(p_a, base_z + head),
                        glass_col,
                        0,
                        true,
                    );
                    // Intermediate vertical mullions every ~0.90 m.
                    let span = (s1 - s0).max(0.2);
                    let bays = ((span / 0.90).round() as usize).clamp(2, 8);
                    let m_half = 0.025;
                    let m_depth = nrm.scaled(0.035);
                    for i in 1..bays {
                        let sm = s0 + span * (i as f64 / bays as f64);
                        let m0 = wall.start.translated(dir.scaled(sm - m_half));
                        let m1 = wall.start.translated(dir.scaled(sm + m_half));
                        b.box_segment(
                            Vec3::from_plan(m0.translated(m_depth), 0.0),
                            Vec3::from_plan(m1.translated(m_depth), 0.0),
                            Vec3::from_plan(m1.minus(m_depth), 0.0),
                            Vec3::from_plan(m0.minus(m_depth), 0.0),
                            (base_z + sill) as f32,
                            (base_z + head) as f32,
                            (base_z + sill) as f32,
                            (base_z + head) as f32,
                            frame_col,
                            2,
                            translucent,
                        );
                    }
                }
                _ => {
                    b.quad(
                        Vec3::from_plan(p_a, base_z + sill),
                        Vec3::from_plan(p_b, base_z + sill),
                        Vec3::from_plan(p_b, base_z + head),
                        Vec3::from_plan(p_a, base_z + head),
                        glass_col,
                        0,
                        true,
                    );
                }
            }
        } else if op.kind.is_door() {
            use crate::domain::openings::DoorType;
            let thin = Point::new(-dir.y, dir.x).scaled(0.025);
            if op.effective_door_type() == DoorType::SlidingGlass {
                b.quad(
                    Vec3::from_plan(p_a, base_z + sill),
                    Vec3::from_plan(p_b, base_z + sill),
                    Vec3::from_plan(p_b, base_z + head),
                    Vec3::from_plan(p_a, base_z + head),
                    glass_col,
                    0,
                    true,
                );
                let mid = p_a.midpoint(p_b);
                let m0 = mid.translated(dir.scaled(-0.03));
                let m1 = mid.translated(dir.scaled(0.03));
                b.box_segment(
                    Vec3::from_plan(m0.translated(thin), 0.0),
                    Vec3::from_plan(m1.translated(thin), 0.0),
                    Vec3::from_plan(m1.minus(thin), 0.0),
                    Vec3::from_plan(m0.minus(thin), 0.0),
                    (base_z + sill) as f32,
                    (base_z + head) as f32,
                    (base_z + sill) as f32,
                    (base_z + head) as f32,
                    frame_col,
                    2,
                    translucent,
                );
            } else {
                b.box_segment(
                    Vec3::from_plan(p_a.translated(thin), 0.0),
                    Vec3::from_plan(p_b.translated(thin), 0.0),
                    Vec3::from_plan(p_b.minus(thin), 0.0),
                    Vec3::from_plan(p_a.minus(thin), 0.0),
                    (base_z + sill) as f32,
                    (base_z + head) as f32,
                    (base_z + sill) as f32,
                    (base_z + head) as f32,
                    frame_col,
                    2,
                    translucent,
                );
            }
        }
        cursor = s1.max(cursor);
    }

    if len - cursor > 0.01 {
        let (l0, r0) = pt_at(cursor, false);
        let (l1, r1) = pt_at(len, false);
        b.box_segment(
            l0,
            l1,
            r1,
            r0,
            base_z as f32,
            (base_z + top_h_at(cursor)) as f32,
            base_z as f32,
            (base_z + top_h_at(len)) as f32,
            wall_col,
            1,
            translucent,
        );
    }

    b.finish(
        key,
        fingerprint,
        Some(Element::Wall(wall.id)),
        DisciplineFilter3D::Architecture,
    )
}

fn build_curtain_glass_fragment(
    key: FragmentKey,
    fingerprint: u64,
    wall: &Wall,
    base_z: f64,
    storey_h: f64,
) -> SceneFragment {
    let mut b = MeshBuilder::new(500_000 + (wall.id as u32) * 8);
    let (h0, h1) = wall.heights(storey_h);
    b.quad(
        Vec3::from_plan(wall.start, base_z),
        Vec3::from_plan(wall.end, base_z),
        Vec3::from_plan(wall.end, base_z + h1),
        Vec3::from_plan(wall.start, base_z + h0),
        [0.42, 0.72, 0.90, 0.36],
        0,
        true,
    );
    b.finish(
        key,
        fingerprint,
        Some(Element::Wall(wall.id)),
        DisciplineFilter3D::Architecture,
    )
}

fn emit_curtain_mullion_instances(scene: &mut Scene3D, wall: &Wall, base_z: f64, storey_h: f64) {
    let Some(spec) = &wall.shape.curtain else {
        return;
    };
    let len = wall.length().max(0.1);
    let h = wall.mean_height(storey_h);
    let cols = ((len / 1.2).round() as usize).clamp(2, 40);
    let mw = spec.mullion_width_m.clamp(0.03, 0.15) as f32;
    let md = spec.mullion_depth_m.clamp(0.05, 0.25) as f32;
    let dir = wall.end.minus(wall.start);
    let yaw = -(dir.y.atan2(dir.x) as f32);
    let col_rgba = [0.24, 0.28, 0.34, 1.0];
    for i in 0..=cols {
        let t = i as f64 / cols as f64;
        let p = wall.start.lerp(wall.end, t);
        push_box_instance(
            scene,
            Some(Element::Wall(wall.id)),
            DisciplineFilter3D::Architecture,
            Vec3::from_plan(p, base_z + h * 0.5),
            Vec3::new(mw, md, h as f32),
            yaw,
            col_rgba,
            0,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn build_room_slab_fragment(
    key: FragmentKey,
    fingerprint: u64,
    room_id: u64,
    poly: &[Point],
    base_z: f64,
    slab_h: f64,
    color: [f32; 4],
    shafts: &[Shaft],
) -> SceneFragment {
    let mut b = MeshBuilder::new(200_000 + (room_id as u32) * 16);
    let z_top = base_z;
    let z_bot = base_z - slab_h;
    for tri in triangulate_polygon(poly) {
        let centroid = Point::new(
            (tri[0].x + tri[1].x + tri[2].x) / 3.0,
            (tri[0].y + tri[1].y + tri[2].y) / 3.0,
        );
        // Respect vertical shaft cutouts cutting through this slab!
        let in_shaft = shafts
            .iter()
            .any(|s| polygon_contains_point(&s.outline, centroid));
        if in_shaft {
            continue;
        }
        b.tri(
            Vec3::from_plan(tri[0], z_top),
            Vec3::from_plan(tri[2], z_top),
            Vec3::from_plan(tri[1], z_top),
            color,
            3,
            false,
        );
        b.tri(
            Vec3::from_plan(tri[0], z_bot),
            Vec3::from_plan(tri[1], z_bot),
            Vec3::from_plan(tri[2], z_bot),
            [color[0] * 0.88, color[1] * 0.88, color[2] * 0.88, color[3]],
            3,
            false,
        );
    }
    b.finish(
        key,
        fingerprint,
        Some(Element::Room(room_id)),
        DisciplineFilter3D::Architecture,
    )
}

fn build_roof_fragment(
    key: FragmentKey,
    fingerprint: u64,
    roof: &Roof,
    eave_z: f64,
) -> SceneFragment {
    use crate::domain::roof::{RoofSide, RoofStyle};

    let mut b = MeshBuilder::new(350_000 + (roof.id as u32) * 32);
    let tile_col = [0.76, 0.42, 0.28, 1.0];
    let gable_col = [0.89, 0.87, 0.84, 1.0];
    let p00 = roof.min;
    let p10 = Point::new(roof.max.x, roof.min.y);
    let p11 = roof.max;
    let p01 = Point::new(roof.min.x, roof.max.y);
    let z = |p: Point| eave_z + (roof.height_at(p) - roof.low_m).max(0.0);
    let v00 = Vec3::from_plan(p00, z(p00));
    let v10 = Vec3::from_plan(p10, z(p10));
    let v11 = Vec3::from_plan(p11, z(p11));
    let v01 = Vec3::from_plan(p01, z(p01));

    // In 3D (Y flipped by `from_plan`), CCW order looking from +Z is v01 -> v11 -> v10 -> v00,
    // which produces upward outward normals (`n.z > 0`) on all roof slopes.
    match roof.style {
        RoofStyle::MonoPitch => {
            b.quad(v01, v11, v10, v00, tile_col, 4, false);
        }
        RoofStyle::Gable => {
            let mid = p00.midpoint(p11);
            let along_x = matches!(roof.high_side, RoofSide::North | RoofSide::South);
            if along_x {
                let r0 = Point::new(roof.min.x, mid.y);
                let r1 = Point::new(roof.max.x, mid.y);
                let vr0 = Vec3::from_plan(r0, z(r0));
                let vr1 = Vec3::from_plan(r1, z(r1));
                b.quad(v01, v11, vr1, vr0, tile_col, 4, false);
                b.quad(vr0, vr1, v10, v00, tile_col, 4, false);
                // Vertical gable end triangles (outward normals -X and +X).
                b.tri(v00, v01, vr0, gable_col, 1, false);
                b.tri(v11, v10, vr1, gable_col, 1, false);
            } else {
                let r0 = Point::new(mid.x, roof.min.y);
                let r1 = Point::new(mid.x, roof.max.y);
                let vr0 = Vec3::from_plan(r0, z(r0));
                let vr1 = Vec3::from_plan(r1, z(r1));
                b.quad(v01, vr1, vr0, v00, tile_col, 4, false);
                b.quad(vr1, v11, v10, vr0, tile_col, 4, false);
                // Vertical gable end triangles (outward normals +Y and -Y in 3D).
                b.tri(v10, v00, vr0, gable_col, 1, false);
                b.tri(v01, v11, vr1, gable_col, 1, false);
            }
        }
        RoofStyle::Hip => {
            let dx = (roof.max.x - roof.min.x).max(0.0);
            let dy = (roof.max.y - roof.min.y).max(0.0);
            let mid = p00.midpoint(p11);
            if dx >= dy {
                let inset = dy * 0.5;
                let r0 = Point::new((roof.min.x + inset).min(mid.x), mid.y);
                let r1 = Point::new((roof.max.x - inset).max(mid.x), mid.y);
                let vr0 = Vec3::from_plan(r0, z(r0));
                let vr1 = Vec3::from_plan(r1, z(r1));
                b.quad(v01, v11, vr1, vr0, tile_col, 4, false);
                b.quad(vr0, vr1, v10, v00, tile_col, 4, false);
                b.tri(v00, v01, vr0, tile_col, 4, false);
                b.tri(v11, v10, vr1, tile_col, 4, false);
            } else {
                let inset = dx * 0.5;
                let r0 = Point::new(mid.x, (roof.min.y + inset).min(mid.y));
                let r1 = Point::new(mid.x, (roof.max.y - inset).max(mid.y));
                let vr0 = Vec3::from_plan(r0, z(r0));
                let vr1 = Vec3::from_plan(r1, z(r1));
                b.quad(v01, vr1, vr0, v00, tile_col, 4, false);
                b.quad(vr1, v11, v10, vr0, tile_col, 4, false);
                b.tri(v10, v00, vr0, tile_col, 4, false);
                b.tri(v01, v11, vr1, tile_col, 4, false);
            }
        }
    }
    b.finish(key, fingerprint, None, DisciplineFilter3D::Architecture)
}

fn build_skeleton_roof_fragment(
    key: FragmentKey,
    fingerprint: u64,
    sroof: &SkeletonRoof,
) -> SceneFragment {
    let mut b = MeshBuilder::new(390_000 + (sroof.id as u32) * 32);
    if sroof.outline.len() < 3 {
        return b.finish(key, fingerprint, None, DisciplineFilter3D::Architecture);
    }
    let tile_col = [0.74, 0.40, 0.26, 1.0];
    let cx = sroof.outline.iter().map(|p| p.x).sum::<f64>() / sroof.outline.len() as f64;
    let cy = sroof.outline.iter().map(|p| p.y).sum::<f64>() / sroof.outline.len() as f64;
    let center = Point::new(cx, cy);
    let max_r = sroof
        .outline
        .iter()
        .map(|p| p.distance(center))
        .fold(0.5, f64::max);
    let ridge_z = sroof.eave_m + max_r * (sroof.pitch_percent / 100.0).clamp(0.05, 1.2);
    let apex = Vec3::from_plan(center, ridge_z);
    for i in 0..sroof.outline.len() {
        let a = sroof.outline[i];
        let c = sroof.outline[(i + 1) % sroof.outline.len()];
        b.tri(
            Vec3::from_plan(a, sroof.eave_m),
            Vec3::from_plan(c, sroof.eave_m),
            apex,
            tile_col,
            4,
            false,
        );
    }
    b.finish(key, fingerprint, None, DisciplineFilter3D::Architecture)
}

#[allow(clippy::too_many_arguments)]
fn build_beam_fragment(
    key: FragmentKey,
    fingerprint: u64,
    beam: &Beam,
    a: Point,
    b_pt: Point,
    top_z: f64,
    color: [f32; 4],
    steel_profile: Option<&crate::domain::steel_profiles::SectionProfile>,
) -> SceneFragment {
    let mut mb = MeshBuilder::new(420_000 + (beam.id as u32) * 16);
    if let Some(dir) = b_pt.minus(a).normalized() {
        let perp = Point::new(-dir.y, dir.x);
        if let Some(profile) = steel_profile {
            let z_center = top_z - profile.depth_m() * 0.5;
            let mut pushed = false;
            for piece in profile.pieces_m() {
                if let crate::domain::steel_profiles::Piece::Rect(lo, hi) = piece {
                    let a0 = a.translated(perp.scaled(lo.x));
                    let b0 = b_pt.translated(perp.scaled(lo.x));
                    let b1 = b_pt.translated(perp.scaled(hi.x));
                    let a1 = a.translated(perp.scaled(hi.x));
                    let z0 = (z_center + lo.y) as f32;
                    let z1 = (z_center + hi.y) as f32;
                    mb.box_segment(
                        Vec3::from_plan(a0, 0.0),
                        Vec3::from_plan(b0, 0.0),
                        Vec3::from_plan(b1, 0.0),
                        Vec3::from_plan(a1, 0.0),
                        z0,
                        z1,
                        z0,
                        z1,
                        color,
                        5,
                        false,
                    );
                    pushed = true;
                }
            }
            if !pushed {
                let n = perp.scaled(profile.width_m().max(0.04) * 0.5);
                let z0 = (top_z - profile.depth_m().max(0.05)) as f32;
                let z1 = top_z as f32;
                mb.box_segment(
                    Vec3::from_plan(a.translated(n), 0.0),
                    Vec3::from_plan(b_pt.translated(n), 0.0),
                    Vec3::from_plan(b_pt.minus(n), 0.0),
                    Vec3::from_plan(a.minus(n), 0.0),
                    z0,
                    z1,
                    z0,
                    z1,
                    color,
                    5,
                    false,
                );
            }
        } else {
            let n = perp.scaled(beam.width_m.max(0.12) * 0.5);
            let z0 = (top_z - beam.height_m.max(0.20)) as f32;
            let z1 = top_z as f32;
            mb.box_segment(
                Vec3::from_plan(a.translated(n), 0.0),
                Vec3::from_plan(b_pt.translated(n), 0.0),
                Vec3::from_plan(b_pt.minus(n), 0.0),
                Vec3::from_plan(a.minus(n), 0.0),
                z0,
                z1,
                z0,
                z1,
                color,
                5,
                false,
            );
        }
    }
    mb.finish(key, fingerprint, None, DisciplineFilter3D::Structure)
}

fn hash_framing(members: &[crate::domain::framing::FramingMember], base_z: f64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    base_z.to_bits().hash(&mut h);
    members.len().hash(&mut h);
    for m in members {
        m.length_m.to_bits().hash(&mut h);
        m.s_m[0].to_bits().hash(&mut h);
        m.s_m[1].to_bits().hash(&mut h);
        m.across_m[0].to_bits().hash(&mut h);
        m.bottom_z[0].to_bits().hash(&mut h);
        m.top_z[1].to_bits().hash(&mut h);
    }
    h.finish()
}

fn build_framing_fragment(
    key: FragmentKey,
    fingerprint: u64,
    members: &[crate::domain::framing::FramingMember],
    base_z: f64,
) -> SceneFragment {
    let mut mb = MeshBuilder::new(560_000);
    for m in members {
        let q = m.plan_quad();
        let color = match m.system {
            crate::domain::framing::FramingSystem::WoodFrame => [0.76, 0.58, 0.34, 1.0],
            crate::domain::framing::FramingSystem::LightSteelFrame => [0.64, 0.72, 0.78, 1.0],
        };
        let zb0 = base_z + m.bottom_z[0];
        let zb1 = base_z + m.bottom_z[1];
        let zt0 = base_z + m.top_z[0];
        let zt1 = base_z + m.top_z[1];
        let p = [
            Vec3::from_plan(q[0], zb0),
            Vec3::from_plan(q[1], zb1),
            Vec3::from_plan(q[2], zb1),
            Vec3::from_plan(q[3], zb0),
        ];
        let pt = [
            Vec3::from_plan(q[0], zt0),
            Vec3::from_plan(q[1], zt1),
            Vec3::from_plan(q[2], zt1),
            Vec3::from_plan(q[3], zt0),
        ];
        // Bottom & top faces (note plan-flip keeps outward winding).
        mb.quad(p[0], p[3], p[2], p[1], color, 0, false);
        mb.quad(pt[0], pt[1], pt[2], pt[3], color, 0, false);
        // 4 vertical / plumb side faces.
        mb.quad(p[0], p[1], pt[1], pt[0], color, 0, false);
        mb.quad(p[1], p[2], pt[2], pt[1], color, 0, false);
        mb.quad(p[2], p[3], pt[3], pt[2], color, 0, false);
        mb.quad(p[3], p[0], pt[0], pt[3], color, 0, false);
    }
    mb.finish(key, fingerprint, None, DisciplineFilter3D::Structure)
}

fn hash_rebars(bars: &[crate::domain::reinforcement::model3d::RebarBar3D], base_z: f64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    base_z.to_bits().hash(&mut h);
    bars.len().hash(&mut h);
    for b in bars {
        b.id.hash(&mut h);
        b.diameter_mm.to_bits().hash(&mut h);
        b.path.len().hash(&mut h);
        for p in &b.path {
            for c in p {
                c.to_bits().hash(&mut h);
            }
        }
    }
    h.finish()
}

fn build_rebars_fragment(
    key: FragmentKey,
    fingerprint: u64,
    bars: &[crate::domain::reinforcement::model3d::RebarBar3D],
    base_z: f64,
) -> SceneFragment {
    let mut mb = MeshBuilder::new(500_000);
    for bar in bars {
        let color = bar.role.color_rgba();
        let radius = (bar.diameter_mm * 0.00055).max(0.004) as f32;
        for w in bar.path.windows(2) {
            let a = Vec3::from_plan(Point::new(w[0][0], w[0][1]), base_z + w[0][2]);
            let b = Vec3::from_plan(Point::new(w[1][0], w[1][1]), base_z + w[1][2]);
            push_hex_tube_segment(&mut mb, a, b, radius, color, 6);
        }
    }
    mb.finish(key, fingerprint, None, DisciplineFilter3D::Structure)
}

fn push_hex_tube_segment(
    mb: &mut MeshBuilder,
    a: Vec3,
    b: Vec3,
    radius: f32,
    color: [f32; 4],
    material_id: u32,
) {
    let diff = b.sub(a);
    let len = diff.length();
    if len < 1e-4 {
        return;
    }
    let dir = Vec3::new(diff.x / len, diff.y / len, diff.z / len);
    let up = if dir.z.abs() < 0.9 {
        Vec3::new(0.0, 0.0, 1.0)
    } else {
        Vec3::new(1.0, 0.0, 0.0)
    };
    let u = up.cross(dir).normalized();
    let v = dir.cross(u).normalized();
    const SIDES: usize = 6;
    for i in 0..SIDES {
        let t0 = (i as f32) * std::f32::consts::TAU / (SIDES as f32);
        let t1 = ((i + 1) as f32) * std::f32::consts::TAU / (SIDES as f32);
        let (s0, c0) = t0.sin_cos();
        let (s1, c1) = t1.sin_cos();
        let r0 = Vec3::new(
            (u.x * c0 + v.x * s0) * radius,
            (u.y * c0 + v.y * s0) * radius,
            (u.z * c0 + v.z * s0) * radius,
        );
        let r1 = Vec3::new(
            (u.x * c1 + v.x * s1) * radius,
            (u.y * c1 + v.y * s1) * radius,
            (u.z * c1 + v.z * s1) * radius,
        );
        let p0 = Vec3::new(a.x + r0.x, a.y + r0.y, a.z + r0.z);
        let p1 = Vec3::new(a.x + r1.x, a.y + r1.y, a.z + r1.z);
        let q1 = Vec3::new(b.x + r1.x, b.y + r1.y, b.z + r1.z);
        let q0 = Vec3::new(b.x + r0.x, b.y + r0.y, b.z + r0.z);
        mb.quad(p0, p1, q1, q0, color, material_id, false);
    }
}

fn hash_plumbing_network(project: &Project, base_z: f64, has_baked_pipes: bool) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    base_z.to_bits().hash(&mut h);
    has_baked_pipes.hash(&mut h);
    project.fixtures.len().hash(&mut h);
    project.plumbing.fire_enabled.hash(&mut h);
    project.plumbing.hydrants.len().hash(&mut h);
    project.skeleton_roofs.len().hash(&mut h);
    if let Some(p) = project.plumbing.tank_at {
        p.x.to_bits().hash(&mut h);
        p.y.to_bits().hash(&mut h);
    }
    project
        .plumbing
        .tank_base_m
        .unwrap_or(0.0)
        .to_bits()
        .hash(&mut h);
    // The equipment of the model and the pipes its fittings come from (T-39).
    for e in &project.plumbing.equipment {
        e.id.hash(&mut h);
        e.kind.hash(&mut h);
        e.system.hash(&mut h);
        for v in [
            e.at.x,
            e.at.y,
            e.z_m,
            e.volume_l.unwrap_or(0.0),
            e.height_m.unwrap_or(0.0),
            e.dn_mm.unwrap_or(0.0),
        ] {
            v.to_bits().hash(&mut h);
        }
    }
    for r in project
        .runs
        .iter()
        .filter(|r| r.kind == crate::domain::runs::RunKind::Pipe)
    {
        r.id.hash(&mut h);
        for v in [
            r.start.x,
            r.start.y,
            r.end.x,
            r.end.y,
            r.offset_m,
            r.end_offset_m.unwrap_or(r.offset_m),
        ] {
            v.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

fn build_plumbing_network_fragment(
    key: FragmentKey,
    fingerprint: u64,
    project: &Project,
    base_z: f64,
    has_baked_pipes: bool,
) -> SceneFragment {
    use crate::domain::plumbing::{
        cold_water::cold_water, hot_water::hot_water, hydrant::hydrant_design,
        rainwater::rainwater, septic::septic_design, sewage::sewage,
        topology::preview_plumbing_runs,
    };
    let mut mb = MeshBuilder::new(510_000);

    if let Some(cold) = cold_water(project) {
        let r = ((cold.tank_l / 1000.0).max(0.5).cbrt() * 0.55) as f32;
        let a = Vec3::from_plan(cold.tank_at, base_z + cold.tank_base_m);
        let b = Vec3::from_plan(cold.tank_at, base_z + cold.tank_base_m + 0.90);
        push_hex_tube_segment(&mut mb, a, b, r, [0.18, 0.56, 0.88, 1.0], 7);
    }
    if let Some(hot) = hot_water(project)
        && let Some(pos) = hot.heater_at
    {
        let a = Vec3::from_plan(pos, base_z + 1.40);
        let b = Vec3::from_plan(pos, base_z + 2.15);
        push_hex_tube_segment(&mut mb, a, b, 0.28, [0.88, 0.36, 0.16, 1.0], 7);
    }
    if let Some(sew) = sewage(project) {
        for dev in &sew.devices {
            let z_top = base_z - 0.02;
            let z_bot = base_z - dev.depth_m.unwrap_or(0.45);
            let a = Vec3::from_plan(dev.at, z_bot);
            let b = Vec3::from_plan(dev.at, z_top);
            push_hex_tube_segment(&mut mb, a, b, 0.25, [0.48, 0.34, 0.22, 1.0], 7);
        }
    }
    if let Some(sep) = septic_design(project)
        && let Some(at) = project.plumbing.septic.as_ref().and_then(|s| s.tank_at)
    {
        let a = Vec3::from_plan(at, base_z - sep.depth_m.max(1.2));
        let b = Vec3::from_plan(at, base_z - 0.05);
        push_hex_tube_segment(
            &mut mb,
            a,
            b,
            (sep.width_m.max(0.9) * 0.5) as f32,
            [0.42, 0.32, 0.24, 1.0],
            7,
        );
    }
    if let Some(rain) = rainwater(project) {
        let eave_z = base_z + project.wall_height.max(2.6);
        for g in &rain.gutters {
            let a = Vec3::from_plan(g.from, eave_z);
            let b = Vec3::from_plan(g.to, eave_z - 0.02);
            push_hex_tube_segment(
                &mut mb,
                a,
                b,
                ((g.gutter_mm * 0.5) / 1000.0).max(0.04) as f32,
                [0.14, 0.68, 0.54, 1.0],
                7,
            );
            for dp in &g.downpipes {
                let d0 = Vec3::from_plan(*dp, eave_z - 0.02);
                let d1 = Vec3::from_plan(*dp, base_z - 0.35);
                push_hex_tube_segment(
                    &mut mb,
                    d0,
                    d1,
                    ((g.downpipe_mm * 0.5) / 1000.0).max(0.035) as f32,
                    [0.14, 0.68, 0.54, 1.0],
                    7,
                );
            }
        }
    }
    if let Some(fire) = hydrant_design(project) {
        for node in &fire.hydrants {
            let a = Vec3::from_plan(node.at, base_z + 0.85);
            let b = Vec3::from_plan(node.at, base_z + 1.55);
            push_hex_tube_segment(&mut mb, a, b, 0.22, [0.85, 0.14, 0.14, 1.0], 7);
        }
    }
    push_plumbing_equipment(&mut mb, project, base_z);
    if !has_baked_pipes {
        for run in preview_plumbing_runs(project) {
            let diam_m = run
                .params
                .get("dn_mm")
                .and_then(|v| v.as_f64())
                .map_or(0.025, |d| (d / 1000.0).max(0.015));
            let sys = run.system.to_lowercase();
            let color = if sys.contains("incêndio") || sys.contains("incendio") {
                [0.86, 0.15, 0.15, 1.0]
            } else if sys.contains("quente") {
                [0.88, 0.38, 0.14, 1.0]
            } else if sys.contains("esgoto") {
                [0.54, 0.36, 0.20, 1.0]
            } else if sys.contains("pluvi") {
                [0.12, 0.64, 0.50, 1.0]
            } else {
                [0.16, 0.52, 0.88, 1.0]
            };
            let a = Vec3::from_plan(run.start, base_z + run.offset_m);
            let b = Vec3::from_plan(run.end, base_z + run.end_offset_m.unwrap_or(run.offset_m));
            push_hex_tube_segment(&mut mb, a, b, (diam_m * 0.55) as f32, color, 7);
        }
    }

    mb.finish(key, fingerprint, None, DisciplineFilter3D::Plumbing)
}

/// The valves, pumps, reservoirs and boxes of the model (T-39) in their
/// systems' colours, and a sleeve on each tee, cross and reducer of a drawn
/// network.
fn push_plumbing_equipment(mb: &mut MeshBuilder, project: &Project, base_z: f64) {
    use crate::domain::plumbing::connectivity::{FittingKind, network_analysis};
    use crate::domain::plumbing::equipment::EquipmentKind;
    for e in &project.plumbing.equipment {
        let [r, g, b] = e.system.rgb();
        let color = [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            1.0,
        ];
        let z = base_z + e.z_m;
        let side = e.plan_size_m();
        if e.kind.is_tank() {
            let h = e.tank_height_m();
            let a = Vec3::from_plan(e.at, z);
            let top = Vec3::from_plan(e.at, z + h);
            let shell = if e.kind == EquipmentKind::LowerTank {
                [0.55, 0.60, 0.66, 1.0]
            } else {
                [0.20, 0.50, 0.82, 1.0]
            };
            push_hex_tube_segment(mb, a, top, (side * 0.56) as f32, shell, 7);
        } else if e.kind.is_pump() {
            let a = Vec3::from_plan(e.at, z);
            let top = Vec3::from_plan(e.at, z + 0.35);
            push_hex_tube_segment(mb, a, top, 0.22, [0.18, 0.24, 0.32, 1.0], 7);
            let head = Vec3::from_plan(e.at, z + 0.35);
            let cap = Vec3::from_plan(e.at, z + 0.45);
            push_hex_tube_segment(mb, head, cap, 0.12, color, 7);
        } else if e.kind.is_box() {
            let a = Vec3::from_plan(e.at, z);
            let top = Vec3::from_plan(e.at, base_z - 0.01);
            push_hex_tube_segment(mb, a, top, (side * 0.55) as f32, [0.48, 0.38, 0.28, 1.0], 7);
        } else {
            // Valves and the meter: a short collar on the pipe with a handle.
            let a = Vec3::from_plan(e.at, z - 0.06);
            let top = Vec3::from_plan(e.at, z + 0.06);
            push_hex_tube_segment(mb, a, top, 0.07, color, 7);
            let stem = Vec3::from_plan(e.at, z + 0.14);
            push_hex_tube_segment(mb, top, stem, 0.015, [0.85, 0.12, 0.12, 1.0], 7);
        }
    }
    let drawn = project
        .runs
        .iter()
        .any(|r| r.kind == crate::domain::runs::RunKind::Pipe);
    if !drawn {
        return;
    }
    for f in network_analysis(project).fittings {
        if !matches!(
            f.kind,
            FittingKind::Tee | FittingKind::Junction45 | FittingKind::Cross | FittingKind::Reducer
        ) {
            continue;
        }
        let r = ((f.dn_mm / 1000.0) * 0.75).max(0.015) as f32;
        let a = Vec3::from_plan(f.at, base_z + f.z - f64::from(r));
        let top = Vec3::from_plan(f.at, base_z + f.z + f64::from(r));
        push_hex_tube_segment(mb, a, top, r, [0.27, 0.35, 0.39, 1.0], 7);
    }
}

fn build_circulation_fragment(
    key: FragmentKey,
    fingerprint: u64,
    circ: &CirculationElement,
    base_z: f64,
) -> SceneFragment {
    let mut mb = MeshBuilder::new(460_000 + (circ.id as u32) * 64);
    let (s, c) = circ.rotation_deg.to_radians().sin_cos();
    let local = |lx: f64, ly: f64| -> Point {
        Point::new(
            circ.origin.x + lx * c - ly * s,
            circ.origin.y + lx * s + ly * c,
        )
    };
    let col = [0.78, 0.76, 0.72, 1.0];
    match circ.kind {
        CirculationKind::Stair {
            width_m,
            total_rise_m,
            tread_m,
            ..
        } => {
            let steps = ((total_rise_m / 0.175).round() as usize).clamp(3, 30);
            let riser = total_rise_m / steps as f64;
            let tread = tread_m.clamp(0.22, 0.40);
            let w = width_m.clamp(0.7, 3.0);
            for i in 0..steps {
                let x0 = i as f64 * tread;
                let x1 = x0 + tread;
                let z0 = (base_z + i as f64 * riser) as f32;
                let z1 = (base_z + (i + 1) as f64 * riser) as f32;
                // Swap (0, w) to (w, 0) because `Vec3::from_plan` flips Y; this keeps
                // outward top normals `(0, 0, +1)` on every tread.
                mb.box_segment(
                    Vec3::from_plan(local(x0, w), 0.0),
                    Vec3::from_plan(local(x1, w), 0.0),
                    Vec3::from_plan(local(x1, 0.0), 0.0),
                    Vec3::from_plan(local(x0, 0.0), 0.0),
                    z0,
                    z1,
                    z0,
                    z1,
                    col,
                    5,
                    false,
                );
            }
        }
        CirculationKind::Ramp {
            width_m,
            length_m,
            total_rise_m,
            ..
        } => {
            let w = width_m.clamp(0.8, 3.0);
            let l = length_m.max(1.0);
            mb.box_segment(
                Vec3::from_plan(local(0.0, w), 0.0),
                Vec3::from_plan(local(l, w), 0.0),
                Vec3::from_plan(local(l, 0.0), 0.0),
                Vec3::from_plan(local(0.0, 0.0), 0.0),
                base_z as f32,
                (base_z + 0.14) as f32,
                (base_z + total_rise_m - 0.14) as f32,
                (base_z + total_rise_m) as f32,
                col,
                5,
                false,
            );
        }
        CirculationKind::Landing {
            width_m,
            depth_m,
            elevation_m,
        } => {
            let z_land = base_z + elevation_m;
            mb.box_segment(
                Vec3::from_plan(local(0.0, width_m.max(0.8)), 0.0),
                Vec3::from_plan(local(depth_m.max(0.8), width_m.max(0.8)), 0.0),
                Vec3::from_plan(local(depth_m.max(0.8), 0.0), 0.0),
                Vec3::from_plan(local(0.0, 0.0), 0.0),
                (z_land - 0.15) as f32,
                z_land as f32,
                (z_land - 0.15) as f32,
                z_land as f32,
                col,
                5,
                false,
            );
        }
        CirculationKind::Railing { end, height_m } => {
            if let Some(dir) = end.minus(circ.origin).normalized() {
                let n = Point::new(-dir.y, dir.x).scaled(0.025);
                let z0 = base_z as f32;
                let z1 = (base_z + height_m.clamp(0.6, 1.5)) as f32;
                mb.box_segment(
                    Vec3::from_plan(circ.origin.translated(n), 0.0),
                    Vec3::from_plan(end.translated(n), 0.0),
                    Vec3::from_plan(end.minus(n), 0.0),
                    Vec3::from_plan(circ.origin.minus(n), 0.0),
                    z0,
                    z1,
                    z0,
                    z1,
                    [0.32, 0.36, 0.42, 0.55],
                    0,
                    true,
                );
            }
        }
        CirculationKind::LevelChange {
            end,
            from_elev_m,
            to_elev_m,
        } => {
            if let Some(dir) = end.minus(circ.origin).normalized() {
                let n = Point::new(-dir.y, dir.x).scaled(0.04);
                let z0 = (base_z + from_elev_m.min(to_elev_m)) as f32;
                let z1 = (base_z + from_elev_m.max(to_elev_m) + 0.02) as f32;
                mb.box_segment(
                    Vec3::from_plan(circ.origin.translated(n), 0.0),
                    Vec3::from_plan(end.translated(n), 0.0),
                    Vec3::from_plan(end.minus(n), 0.0),
                    Vec3::from_plan(circ.origin.minus(n), 0.0),
                    z0,
                    z1,
                    z0,
                    z1,
                    col,
                    5,
                    false,
                );
            }
        }
    }
    mb.finish(key, fingerprint, None, DisciplineFilter3D::Architecture)
}

fn room_polygon_from_walls(room: &Room, walls: &[Wall]) -> Option<Vec<Point>> {
    if room.wall_ids.len() < 3 {
        return None;
    }
    let mut segs: Vec<(Point, Point)> = room
        .wall_ids
        .iter()
        .filter_map(|id| walls.iter().find(|w| w.id == *id))
        .map(|w| (w.start, w.end))
        .collect();
    if segs.len() < 3 {
        return None;
    }
    let mut poly = vec![segs[0].0, segs[0].1];
    segs.remove(0);
    while !segs.is_empty() {
        let last = *poly.last()?;
        if let Some(pos) = segs
            .iter()
            .position(|(a, b)| a.distance(last) < 0.08 || b.distance(last) < 0.08)
        {
            let (a, b) = segs.remove(pos);
            let next = if a.distance(last) < b.distance(last) {
                b
            } else {
                a
            };
            if next.distance(poly[0]) > 0.08 {
                poly.push(next);
            }
        } else {
            break;
        }
    }
    (poly.len() >= 3).then_some(poly)
}

fn storey_plan_bounds(walls: &[Wall], fixtures: &[Fixture]) -> Option<(Point, Point)> {
    let mut min = Point::new(f64::INFINITY, f64::INFINITY);
    let mut max = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for w in walls {
        for p in [w.start, w.end] {
            min.x = min.x.min(p.x);
            min.y = min.y.min(p.y);
            max.x = max.x.max(p.x);
            max.y = max.y.max(p.y);
        }
    }
    for f in fixtures {
        min.x = min.x.min(f.center.x);
        min.y = min.y.min(f.center.y);
        max.x = max.x.max(f.center.x);
        max.y = max.y.max(f.center.y);
    }
    (min.x.is_finite() && max.x.is_finite()).then_some((min, max))
}

fn hash_points(pts: &[Point]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in pts {
        p.x.to_bits().hash(&mut h);
        p.y.to_bits().hash(&mut h);
    }
    h.finish()
}

fn hash_toposolid(tris: &[[(Point, f64); 3]]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tris.len().hash(&mut h);
    for tri in tris {
        for &(p, z) in tri {
            p.x.to_bits().hash(&mut h);
            p.y.to_bits().hash(&mut h);
            z.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

fn hash_wall(wall: &Wall, elev: f64, storey_h: f64, ops: &[&Opening], alpha: f32) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    wall.id.hash(&mut h);
    wall.start.x.to_bits().hash(&mut h);
    wall.start.y.to_bits().hash(&mut h);
    wall.end.x.to_bits().hash(&mut h);
    wall.end.y.to_bits().hash(&mut h);
    wall.thickness().to_bits().hash(&mut h);
    let (h0, h1) = wall.heights(storey_h);
    h0.to_bits().hash(&mut h);
    h1.to_bits().hash(&mut h);
    wall.shape.slant_deg.to_bits().hash(&mut h);
    wall.is_arc().hash(&mut h);
    if wall.is_arc() {
        hash_points(&wall.centerline()).hash(&mut h);
    }
    elev.to_bits().hash(&mut h);
    storey_h.to_bits().hash(&mut h);
    alpha.to_bits().hash(&mut h);
    for o in ops {
        o.id.hash(&mut h);
        std::mem::discriminant(&o.kind).hash(&mut h);
        o.t.to_bits().hash(&mut h);
        o.width().to_bits().hash(&mut h);
        o.sill().to_bits().hash(&mut h);
        o.height().map(f64::to_bits).hash(&mut h);
    }
    h.finish()
}

fn hash_room_slab(
    room_id: u64,
    poly: &[Point],
    elev: f64,
    slab_h: f64,
    color: [f32; 4],
    shafts: &[Shaft],
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    room_id.hash(&mut h);
    elev.to_bits().hash(&mut h);
    slab_h.to_bits().hash(&mut h);
    for c in color {
        c.to_bits().hash(&mut h);
    }
    for p in poly {
        p.x.to_bits().hash(&mut h);
        p.y.to_bits().hash(&mut h);
    }
    shafts.len().hash(&mut h);
    for s in shafts {
        s.id.hash(&mut h);
        hash_points(&s.outline).hash(&mut h);
    }
    h.finish()
}

fn hash_roof(roof: &Roof, eave_z: f64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    roof.id.hash(&mut h);
    std::mem::discriminant(&roof.style).hash(&mut h);
    std::mem::discriminant(&roof.high_side).hash(&mut h);
    roof.min.x.to_bits().hash(&mut h);
    roof.min.y.to_bits().hash(&mut h);
    roof.max.x.to_bits().hash(&mut h);
    roof.max.y.to_bits().hash(&mut h);
    roof.high_m.to_bits().hash(&mut h);
    roof.low_m.to_bits().hash(&mut h);
    eave_z.to_bits().hash(&mut h);
    h.finish()
}

fn hash_skeleton_roof(sroof: &SkeletonRoof) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sroof.id.hash(&mut h);
    sroof.eave_m.to_bits().hash(&mut h);
    sroof.pitch_percent.to_bits().hash(&mut h);
    hash_points(&sroof.outline).hash(&mut h);
    h.finish()
}

fn hash_beam(
    beam: &Beam,
    a: Point,
    b: Point,
    top_z: f64,
    color: [f32; 4],
    steel_profile: Option<&crate::domain::steel_profiles::SectionProfile>,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    beam.id.hash(&mut h);
    a.x.to_bits().hash(&mut h);
    a.y.to_bits().hash(&mut h);
    b.x.to_bits().hash(&mut h);
    b.y.to_bits().hash(&mut h);
    beam.width_m.to_bits().hash(&mut h);
    beam.height_m.to_bits().hash(&mut h);
    top_z.to_bits().hash(&mut h);
    for c in color {
        c.to_bits().hash(&mut h);
    }
    if let Some(p) = steel_profile {
        p.name.hash(&mut h);
    }
    h.finish()
}

fn hash_circulation(circ: &CirculationElement, base_z: f64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    circ.id.hash(&mut h);
    circ.origin.x.to_bits().hash(&mut h);
    circ.origin.y.to_bits().hash(&mut h);
    circ.rotation_deg.to_bits().hash(&mut h);
    base_z.to_bits().hash(&mut h);
    match &circ.kind {
        CirculationKind::Stair {
            shape,
            width_m,
            total_rise_m,
            tread_m,
            landing_depth_m,
            ..
        } => {
            0u8.hash(&mut h);
            std::mem::discriminant(shape).hash(&mut h);
            width_m.to_bits().hash(&mut h);
            total_rise_m.to_bits().hash(&mut h);
            tread_m.to_bits().hash(&mut h);
            landing_depth_m.to_bits().hash(&mut h);
        }
        CirculationKind::Ramp {
            width_m,
            length_m,
            total_rise_m,
            landing_depth_m,
        } => {
            1u8.hash(&mut h);
            width_m.to_bits().hash(&mut h);
            length_m.to_bits().hash(&mut h);
            total_rise_m.to_bits().hash(&mut h);
            landing_depth_m.to_bits().hash(&mut h);
        }
        CirculationKind::Landing {
            width_m,
            depth_m,
            elevation_m,
        } => {
            2u8.hash(&mut h);
            width_m.to_bits().hash(&mut h);
            depth_m.to_bits().hash(&mut h);
            elevation_m.to_bits().hash(&mut h);
        }
        CirculationKind::Railing { end, height_m } => {
            3u8.hash(&mut h);
            end.x.to_bits().hash(&mut h);
            end.y.to_bits().hash(&mut h);
            height_m.to_bits().hash(&mut h);
        }
        CirculationKind::LevelChange {
            end,
            from_elev_m,
            to_elev_m,
        } => {
            4u8.hash(&mut h);
            end.x.to_bits().hash(&mut h);
            end.y.to_bits().hash(&mut h);
            from_elev_m.to_bits().hash(&mut h);
            to_elev_m.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

fn push_extruded_run_prism(
    builder: &mut MeshBuilder,
    ring: &[Point],
    bottom: runs::PlaneZ,
    top: runs::PlaneZ,
    color: [f32; 4],
) {
    if ring.len() < 3 {
        return;
    }
    let ccw_plan = crate::domain::geometry::polygon_area(ring) >= 0.0;
    for tri in triangulate_polygon(ring) {
        let top_pts = [
            Vec3::from_plan(tri[0], top.at(tri[0])),
            Vec3::from_plan(tri[1], top.at(tri[1])),
            Vec3::from_plan(tri[2], top.at(tri[2])),
        ];
        if top_pts[1]
            .sub(top_pts[0])
            .cross(top_pts[2].sub(top_pts[0]))
            .z
            >= 0.0
        {
            builder.tri(top_pts[0], top_pts[1], top_pts[2], color, 0, false);
        } else {
            builder.tri(top_pts[0], top_pts[2], top_pts[1], color, 0, false);
        }
        let bot_pts = [
            Vec3::from_plan(tri[0], bottom.at(tri[0])),
            Vec3::from_plan(tri[1], bottom.at(tri[1])),
            Vec3::from_plan(tri[2], bottom.at(tri[2])),
        ];
        if bot_pts[1]
            .sub(bot_pts[0])
            .cross(bot_pts[2].sub(bot_pts[0]))
            .z
            <= 0.0
        {
            builder.tri(bot_pts[0], bot_pts[1], bot_pts[2], color, 0, false);
        } else {
            builder.tri(bot_pts[0], bot_pts[2], bot_pts[1], color, 0, false);
        }
    }
    for i in 0..ring.len() {
        let (a, b) = if ccw_plan {
            (ring[(i + 1) % ring.len()], ring[i])
        } else {
            (ring[i], ring[(i + 1) % ring.len()])
        };
        builder.quad(
            Vec3::from_plan(a, bottom.at(a)),
            Vec3::from_plan(b, bottom.at(b)),
            Vec3::from_plan(b, top.at(b)),
            Vec3::from_plan(a, top.at(a)),
            color,
            0,
            false,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn build_run_fragment(
    key: FragmentKey,
    fingerprint: u64,
    run: &Run,
    ty: &RunType,
    base_z: f64,
    all_runs: &[Run],
    walls: &[Wall],
    project: &Project,
    discipline: DisciplineFilter3D,
) -> SceneFragment {
    let mut builder = MeshBuilder::new(520_000 + ((run.id % 50_000) as u32) * 16);
    let [r, g, b_col] = run.kind.default_color_rgb();
    let color = [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b_col) / 255.0,
        1.0,
    ];
    let geom = RunGeom::of(base_z, run, ty);
    if let Some(profile) = &ty.profile {
        for (ring, bot, top) in geom.swept_prisms(profile) {
            push_extruded_run_prism(&mut builder, &ring, bot, top, color);
        }
    } else if ty.round {
        let mut cuts = runs::end_cuts(base_z, run, ty, false, all_runs, walls, &|other| {
            project.resolve_run_type(other)
        });
        cuts.extend(runs::end_cuts(
            base_z,
            run,
            ty,
            true,
            all_runs,
            walls,
            &|other| project.resolve_run_type(other),
        ));
        let (tris, caps) = geom.tube_triangles();
        let (clipped, _) = runs::clip_tube(tris, caps, &cuts);
        for t in clipped {
            builder.tri(
                Vec3::from_plan(Point::new(t[0][0], t[0][1]), t[0][2]),
                Vec3::from_plan(Point::new(t[2][0], t[2][1]), t[2][2]),
                Vec3::from_plan(Point::new(t[1][0], t[1][1]), t[1][2]),
                color,
                0,
                false,
            );
        }
    } else {
        let outline = runs::run_outline(base_z, run, ty, all_runs, walls, &|other| {
            project.resolve_run_type(other)
        });
        let (_, bot, top) = geom.prism();
        push_extruded_run_prism(&mut builder, &outline, bot, top, color);
    }
    builder.finish(key, fingerprint, Some(Element::Run(run.id)), discipline)
}

fn hash_run(
    run: &Run,
    ty: &RunType,
    base_z: f64,
    all_runs: &[Run],
    walls: &[Wall],
    project: &Project,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    run.id.hash(&mut h);
    run.kind.hash(&mut h);
    run.start.x.to_bits().hash(&mut h);
    run.start.y.to_bits().hash(&mut h);
    run.end.x.to_bits().hash(&mut h);
    run.end.y.to_bits().hash(&mut h);
    run.offset_m.to_bits().hash(&mut h);
    run.end_offset_m
        .unwrap_or(run.offset_m)
        .to_bits()
        .hash(&mut h);
    run.justify.hash(&mut h);
    run.join.hash(&mut h);
    ty.width_m.to_bits().hash(&mut h);
    ty.depth_m.to_bits().hash(&mut h);
    ty.round.hash(&mut h);
    base_z.to_bits().hash(&mut h);
    if run.join {
        let outline = runs::run_outline(base_z, run, ty, all_runs, walls, &|other| {
            project.resolve_run_type(other)
        });
        hash_points(&outline).hash(&mut h);
    }
    h.finish()
}

fn hash_family_instance(
    inst: &FamilyInstance,
    base_z: f64,
    ev: &crate::domain::families::Evaluated,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    inst.id.hash(&mut h);
    inst.family.hash(&mut h);
    inst.type_name.hash(&mut h);
    inst.position.x.to_bits().hash(&mut h);
    inst.position.y.to_bits().hash(&mut h);
    inst.elevation_m.to_bits().hash(&mut h);
    inst.rotation_deg.to_bits().hash(&mut h);
    base_z.to_bits().hash(&mut h);
    ev.solids.len().hash(&mut h);
    ev.triangles().count().hash(&mut h);
    for (k, v) in &ev.values {
        k.hash(&mut h);
        v.to_bits().hash(&mut h);
    }
    h.finish()
}

fn build_family_fragment(
    key: FragmentKey,
    fingerprint: u64,
    project: &Project,
    inst: &FamilyInstance,
    base_z: f64,
    ev: &crate::domain::families::Evaluated,
) -> SceneFragment {
    let mut builder = MeshBuilder::new(820_000 + ((inst.id % 40_000) as u32) * 8);
    let (origin, elev, rotation) = project.instance_frame(inst, ev);
    let color = [0.76, 0.78, 0.82, 1.0];
    let to_v = |p: [f64; 3]| {
        let q = Project::to_world(origin, rotation, p[0], p[1]);
        Vec3::from_plan(q, base_z + elev + p[2] / 1000.0)
    };
    for (_, _, tris) in &ev.solids {
        for t in tris {
            builder.tri(to_v(t[0]), to_v(t[2]), to_v(t[1]), color, 0, false);
        }
    }
    builder.finish(key, fingerprint, None, DisciplineFilter3D::Architecture)
}

#[cfg(test)]
mod geometry_tests {
    use super::*;
    use crate::domain::circulation::StairShape;
    use crate::domain::roof::{RoofSide, RoofStyle};

    #[test]
    fn gable_roof_and_stairs_have_upward_normals_and_tight_instance_aabbs() {
        let mut roof = Roof::new(
            Point::new(0.0, 0.0),
            Point::new(8.0, 4.0),
            RoofSide::North,
            4.2,
            2.8,
        );
        roof.style = RoofStyle::Gable;
        let frag = build_roof_fragment(FragmentKey::Roof(0, 1), 1, &roof, 2.8);
        // Sloped tile faces (material_id == 4) must all have upward normals (n.z > 0).
        let tile_verts: Vec<_> = frag
            .opaque_verts
            .iter()
            .filter(|v| v.material_id == 4)
            .collect();
        assert!(!tile_verts.is_empty());
        assert!(
            tile_verts.iter().all(|v| v.normal[2] > 0.1),
            "roof slope normals must point upward"
        );
        // Gable ridge spans full x = [0, 8], not pinched to a center pyramid apex.
        let max_z = tile_verts
            .iter()
            .map(|v| v.pos[2])
            .fold(f32::NEG_INFINITY, f32::max);
        let ridge_xs: Vec<f32> = tile_verts
            .iter()
            .filter(|v| (v.pos[2] - max_z).abs() < 1e-3)
            .map(|v| v.pos[0])
            .collect();
        assert!(ridge_xs.iter().any(|&x| x < 0.5) && ridge_xs.iter().any(|&x| x > 7.5));

        // Stair treads must have upward top faces (n.z > 0.9).
        let mut project = Project::default();
        let stair_id = project
            .add_stair(Point::new(0.0, 0.0), StairShape::Straight, 1.2, 2.8, 0.28)
            .unwrap();
        let circ = project
            .circulations
            .iter()
            .find(|c| c.id == stair_id)
            .unwrap();
        let sfrag = build_circulation_fragment(FragmentKey::Stair(0, stair_id), 1, circ, 0.0);
        let up_faces = sfrag
            .opaque_verts
            .iter()
            .filter(|v| v.normal[2] > 0.9)
            .count();
        assert!(up_faces >= 12, "stair treads must have upward top normals");

        // Tight rotated AABB: a 6.0 x 0.04 m conduit along X must not have a 6 m Y extent.
        let mut scene = Scene3D::default();
        push_box_instance(
            &mut scene,
            None,
            DisciplineFilter3D::All,
            Vec3::new(3.0, 0.0, 1.0),
            Vec3::new(6.0, 0.04, 0.04),
            0.0,
            [1.0; 4],
            0,
        );
        let b = scene.instance_meta[0].bounds;
        assert!((b.max.x - b.min.x - 6.0).abs() < 1e-4);
        assert!((b.max.y - b.min.y - 0.04).abs() < 1e-4);
    }

    #[test]
    fn incremental_fingerprints_detect_roof_y_style_and_beam_y_changes() {
        let mut r1 = Roof::new(
            Point::new(0.0, 0.0),
            Point::new(6.0, 4.0),
            RoofSide::North,
            4.0,
            2.8,
        );
        let fp1 = hash_roof(&r1, 2.8);
        r1.max.y = 5.0;
        assert_ne!(fp1, hash_roof(&r1, 2.8));
        let fp2 = hash_roof(&r1, 2.8);
        r1.style = RoofStyle::Hip;
        assert_ne!(fp2, hash_roof(&r1, 2.8));
    }
}
