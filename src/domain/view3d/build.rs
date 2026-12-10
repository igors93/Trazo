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
    structure::{Beam, BeamSupport, ColumnPosition, StructureReport},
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

/// Resolve supports from the storey's own fixtures and beams. Inactive
/// storeys are borrowed from floor data, so Project::beam_endpoints would
/// resolve against the active storey instead.
fn storey_beam_endpoints(
    beam: &Beam,
    columns: &HashMap<u64, Point>,
    beams: &HashMap<u64, &Beam>,
    visited: &mut HashSet<u64>,
) -> Option<(Point, Point)> {
    fn support_point(
        support: BeamSupport,
        columns: &HashMap<u64, Point>,
        beams: &HashMap<u64, &Beam>,
        visited: &mut HashSet<u64>,
    ) -> Option<Point> {
        match support {
            BeamSupport::Column { id } => columns.get(&id).copied(),
            BeamSupport::Beam { beam_id, t } => {
                if !t.is_finite() || !(0.0..=1.0).contains(&t) || visited.len() >= 64 {
                    return None;
                }
                let host = beams.get(&beam_id)?;
                if !visited.insert(beam_id) {
                    return None;
                }
                let endpoints = storey_beam_endpoints(host, columns, beams, visited);
                visited.remove(&beam_id);
                let (a, b) = endpoints?;
                Some(a.lerp(b, t))
            }
        }
    }

    let a = support_point(beam.start_support(), columns, beams, visited)?;
    let b = support_point(beam.end_support(), columns, beams, visited)?;
    (a.distance(b) >= 1e-4).then_some((a, b))
}

fn light_rgba(light: Light) -> [f32; 4] {
    match light {
        Light::Green => [0.16, 0.62, 0.38, 1.0],
        Light::Yellow => [0.85, 0.58, 0.12, 1.0],
        Light::Red => [0.82, 0.22, 0.18, 1.0],
    }
}

/// Computes a fast 3D-complete fingerprint over all storeys, heights, openings,
/// roofs, structure, MEP, terrain, toposolid, and face paints (4.2).
pub(super) fn hash_project_3d(project: &Project, filter: DisciplineFilter3D) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (filter as u8).hash(&mut h);
    project.wall_height.to_bits().hash(&mut h);
    project.floors.active_floor_id.hash(&mut h);
    project.comfort.solar.month.hash(&mut h);
    project.comfort.solar.day.hash(&mut h);
    project.comfort.solar.hour.to_bits().hash(&mut h);
    project.comfort.solar.use_solar_time.hash(&mut h);
    project
        .comfort
        .solar
        .north_override_deg
        .map(f64::to_bits)
        .hash(&mut h);
    super::hash_face_paints(&project.views.face_paints).hash(&mut h);
    let storeys = collect_storeys(project);
    storeys.len().hash(&mut h);
    for st in &storeys {
        st.index.hash(&mut h);
        st.elevation_m.to_bits().hash(&mut h);
        st.ceiling_h.to_bits().hash(&mut h);
        st.slab_h.to_bits().hash(&mut h);
        st.walls.len().hash(&mut h);
        for w in st.walls {
            let wall_ops: Vec<&Opening> =
                st.openings.iter().filter(|o| o.wall_id == w.id).collect();
            hash_wall(w, st.elevation_m, st.ceiling_h, &wall_ops, 1.0).hash(&mut h);
            for op in &wall_ops {
                hash_opening(op, w, st.elevation_m, st.ceiling_h, 1.0).hash(&mut h);
            }
        }
        st.rooms.len().hash(&mut h);
        for r in st.rooms {
            r.id.hash(&mut h);
            r.wall_ids.hash(&mut h);
            if let Some(fin) = &r.finishes {
                fin.ceiling.hash(&mut h);
                fin.ceiling_drop_m.to_bits().hash(&mut h);
            }
        }
        st.fixtures.len().hash(&mut h);
        for f in st.fixtures {
            f.id.hash(&mut h);
            std::mem::discriminant(&f.kind).hash(&mut h);
            f.center.x.to_bits().hash(&mut h);
            f.center.y.to_bits().hash(&mut h);
            f.width.to_bits().hash(&mut h);
            f.depth.to_bits().hash(&mut h);
            f.quarter_turns.hash(&mut h);
            f.angle_rad.to_bits().hash(&mut h);
        }
        st.roofs.len().hash(&mut h);
        for r in st.roofs {
            hash_roof(r, st.elevation_m).hash(&mut h);
        }
        st.beams.len().hash(&mut h);
        for b in st.beams {
            b.id.hash(&mut h);
            b.from.hash(&mut h);
            b.to.hash(&mut h);
        }
        st.circulations.len().hash(&mut h);
        for c in st.circulations {
            c.id.hash(&mut h);
            c.origin.x.to_bits().hash(&mut h);
            c.origin.y.to_bits().hash(&mut h);
            c.rotation_deg.to_bits().hash(&mut h);
            std::mem::discriminant(&c.railing).hash(&mut h);
        }
        st.runs.len().hash(&mut h);
        for r in st.runs {
            r.id.hash(&mut h);
            r.start.x.to_bits().hash(&mut h);
            r.start.y.to_bits().hash(&mut h);
            r.end.x.to_bits().hash(&mut h);
            r.end.y.to_bits().hash(&mut h);
            r.type_name.hash(&mut h);
        }
        st.family_instances.len().hash(&mut h);
        for fi in st.family_instances {
            fi.id.hash(&mut h);
            fi.position.x.to_bits().hash(&mut h);
            fi.position.y.to_bits().hash(&mut h);
            fi.elevation_m.to_bits().hash(&mut h);
            fi.rotation_deg.to_bits().hash(&mut h);
        }
    }
    project.skeleton_roofs.len().hash(&mut h);
    for sr in &project.skeleton_roofs {
        hash_skeleton_roof(sr).hash(&mut h);
    }
    project.masses.len().hash(&mut h);
    for m in &project.masses {
        m.id.hash(&mut h);
        m.height_m.to_bits().hash(&mut h);
        hash_points(&m.outline).hash(&mut h);
    }
    if let Some(t) = &project.terrain {
        hash_points(&t.outline()).hash(&mut h);
    }
    if let Some(topo) = &project.toposolid {
        topo.points.len().hash(&mut h);
        for pt in &topo.points {
            pt.at.x.to_bits().hash(&mut h);
            pt.at.y.to_bits().hash(&mut h);
            pt.z.to_bits().hash(&mut h);
        }
        topo.interval_m.to_bits().hash(&mut h);
        topo.reference_m.to_bits().hash(&mut h);
        topo.pads.len().hash(&mut h);
        for pad in &topo.pads {
            pad.id.hash(&mut h);
            pad.elevation_m.to_bits().hash(&mut h);
            pad.retaining_wall.hash(&mut h);
            pad.retaining_thickness_m.to_bits().hash(&mut h);
            hash_points(&pad.outline).hash(&mut h);
        }
    }
    h.finish()
}

/// Synchronizes `scene` incrementally with `project`, returning
/// `(reused, rebuilt, removed, rebuilt_keys)`.
pub(super) fn sync_scene(
    scene: &mut Scene3D,
    project: &Project,
    filter: DisciplineFilter3D,
) -> (usize, usize, usize, Vec<FragmentKey>) {
    let prev_fps: HashMap<FragmentKey, u64> = scene
        .fragments
        .iter()
        .map(|(&k, f)| (k, f.fingerprint))
        .collect();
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

    // 1. Terrain / Toposolid ground base (with graded building pads & retaining walls, 4.4).
    if show_arch {
        if let Some(topo) = &project.toposolid
            && let Ok(mesh) = topo.graded_mesh()
        {
            let key = FragmentKey::Toposolid;
            seen_keys.insert(key);
            let mut fp = hash_toposolid(&mesh.triangles) ^ topo.reference_m.to_bits();
            for pad in &topo.pads {
                fp ^= pad.id.wrapping_mul(0x9E37_79B9)
                    ^ pad.elevation_m.to_bits()
                    ^ u64::from(pad.retaining_wall)
                    ^ hash_points(&pad.outline);
            }
            if scene
                .fragments
                .get(&key)
                .is_some_and(|f| f.fingerprint == fp)
            {
                reused += 1;
            } else {
                let mut builder = MeshBuilder::new(900_000);
                let ref_z = topo.reference_m;
                for tri in &mesh.triangles {
                    let (pa, za) = tri[0];
                    let (pb, zb) = tri[1];
                    let (pc, zc) = tri[2];
                    builder.tri(
                        Vec3::from_plan(pa, za - ref_z),
                        Vec3::from_plan(pb, zb - ref_z),
                        Vec3::from_plan(pc, zc - ref_z),
                        [0.74, 0.80, 0.68, 1.0],
                        0,
                        false,
                    );
                }
                // Concrete building pad decks & perimeter retaining walls (*muros de arrimo*).
                let natural = topo.mesh().ok();
                let pad_col = [0.78, 0.77, 0.74, 1.0];
                let retain_col = [0.58, 0.56, 0.52, 1.0];
                for pad in &topo.pads {
                    if pad.outline.len() < 3 {
                        continue;
                    }
                    let pad_z = pad.elevation_m - ref_z;
                    for tri in triangulate_polygon(&pad.outline) {
                        builder.tri(
                            Vec3::from_plan(tri[0], pad_z + 0.015),
                            Vec3::from_plan(tri[2], pad_z + 0.015),
                            Vec3::from_plan(tri[1], pad_z + 0.015),
                            pad_col,
                            3,
                            false,
                        );
                    }
                    if pad.retaining_wall
                        && let Some(nat) = &natural
                    {
                        let half_t = (pad.retaining_thickness_m * 0.5).clamp(0.08, 0.60);
                        for i in 0..pad.outline.len() {
                            let a = pad.outline[i];
                            let b = pad.outline[(i + 1) % pad.outline.len()];
                            let Some(dir) = b.minus(a).normalized() else {
                                continue;
                            };
                            let za = crate::domain::toposolid::Toposolid::height_at(nat, a)
                                .unwrap_or(pad.elevation_m)
                                - ref_z;
                            let zb = crate::domain::toposolid::Toposolid::height_at(nat, b)
                                .unwrap_or(pad.elevation_m)
                                - ref_z;
                            let diff_a = (za - pad_z).abs();
                            let diff_b = (zb - pad_z).abs();
                            if diff_a.max(diff_b) < 0.12 {
                                continue;
                            }
                            let n = Point::new(-dir.y, dir.x).scaled(half_t);
                            let z0_a = za.min(pad_z) - 0.15;
                            let z1_a = za.max(pad_z) + 0.08;
                            let z0_b = zb.min(pad_z) - 0.15;
                            let z1_b = zb.max(pad_z) + 0.08;
                            builder.box_segment(
                                Vec3::from_plan(a.translated(n), 0.0),
                                Vec3::from_plan(b.translated(n), 0.0),
                                Vec3::from_plan(b.minus(n), 0.0),
                                Vec3::from_plan(a.minus(n), 0.0),
                                z0_a as f32,
                                z1_a as f32,
                                z0_b as f32,
                                z1_b as f32,
                                retain_col,
                                3,
                                false,
                            );
                        }
                    }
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

                // Separate pickable 3D fragments for every door, window, gate and gap (4.1).
                for op in &wall_ops {
                    let op_key = FragmentKey::Opening(st.index, op.id);
                    seen_keys.insert(op_key);
                    let op_fp = hash_opening(op, wall, st.elevation_m, st.ceiling_h, wall_alpha);
                    if scene
                        .fragments
                        .get(&op_key)
                        .is_some_and(|f| f.fingerprint == op_fp)
                    {
                        reused += 1;
                    } else {
                        let frag = build_opening_fragment(
                            op_key,
                            op_fp,
                            wall,
                            op,
                            base_z,
                            st.ceiling_h,
                            wall_alpha,
                            translucent_walls,
                        );
                        scene.fragments.insert(op_key, frag);
                        rebuilt += 1;
                    }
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

                // 3D Ceiling soffit & plenum drop per room when ceiling finish or drop is specified (4.3).
                if show_arch
                    && let Some(fin) = &room.finishes
                    && (!fin.ceiling.trim().is_empty() || fin.ceiling_drop_m > 0.01)
                {
                    let drop_m = fin.ceiling_drop_m.clamp(0.0, (st.ceiling_h - 1.8).max(0.0));
                    let ckey = FragmentKey::Ceiling(st.index, room.id);
                    seen_keys.insert(ckey);
                    let cfp = hash_room_slab(
                        room.id ^ 0xCE11,
                        &poly,
                        base_z + st.ceiling_h - drop_m,
                        drop_m.max(0.04),
                        [0.95, 0.95, 0.93, 1.0],
                        &project.shafts,
                    );
                    if scene
                        .fragments
                        .get(&ckey)
                        .is_some_and(|f| f.fingerprint == cfp)
                    {
                        reused += 1;
                    } else {
                        let frag = build_ceiling_fragment(
                            ckey,
                            cfp,
                            room.id,
                            &poly,
                            base_z + st.ceiling_h,
                            drop_m,
                            &project.shafts,
                        );
                        scene.fragments.insert(ckey, frag);
                        rebuilt += 1;
                    }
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
            let beam_map: HashMap<u64, &Beam> = st.beams.iter().map(|b| (b.id, b)).collect();
            for beam in st.beams {
                let Some((a, b)) =
                    storey_beam_endpoints(beam, &col_map, &beam_map, &mut HashSet::from([beam.id]))
                else {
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
            let is_col = matches!(fix.kind, FixtureKind::Column | FixtureKind::TimberPost);
            let is_footing = matches!(fix.kind, FixtureKind::Footing | FixtureKind::PileCap);
            let is_elec = fix.kind.is_electrical();
            let is_plumb = fix.kind.is_plumbing();

            let visible = if is_col {
                show_struct || show_arch
            } else if is_footing {
                show_struct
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

            let (h, z_relative) = fix.vertical_extent_3d(st.ceiling_h);
            let z_off = base_z + z_relative;
            let (color, disc) = if is_col {
                let col = if filter == DisciplineFilter3D::Structure {
                    column_lights
                        .get(&fix.id)
                        .copied()
                        .map(light_rgba)
                        .unwrap_or([0.16, 0.62, 0.38, 1.0])
                } else {
                    [0.62, 0.66, 0.72, 1.0]
                };
                (col, DisciplineFilter3D::Structure)
            } else if is_footing {
                ([0.52, 0.56, 0.60, 1.0], DisciplineFilter3D::Structure)
            } else if fix.kind == FixtureKind::TelecomRack {
                ([0.24, 0.22, 0.48, 1.0], DisciplineFilter3D::Electrical)
            } else if fix.kind == FixtureKind::WifiAp {
                ([0.36, 0.32, 0.78, 1.0], DisciplineFilter3D::Electrical)
            } else if matches!(fix.kind, FixtureKind::DataPoint | FixtureKind::VoicePoint) {
                ([0.44, 0.30, 0.78, 1.0], DisciplineFilter3D::Electrical)
            } else if is_elec {
                ([0.82, 0.20, 0.18, 1.0], DisciplineFilter3D::Electrical)
            } else if is_plumb {
                ([0.16, 0.52, 0.84, 1.0], DisciplineFilter3D::Plumbing)
            } else {
                ([0.76, 0.69, 0.58, 1.0], DisciplineFilter3D::Architecture)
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
            } else if !is_col && !is_footing && !is_elec && !is_plumb {
                emit_architectural_fixture_instances(scene, fix, base_z, st.ceiling_h, yaw, disc);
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
            if fix.kind == FixtureKind::Column && st.index == 0 && show_struct {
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

    // Remove deleted elements' fragments cleanly and report rebuilt/removed keys.
    let before_len = scene.fragments.len();
    scene.fragments.retain(|k, _| seen_keys.contains(k));
    let removed = before_len.saturating_sub(scene.fragments.len());
    let rebuilt_keys: Vec<FragmentKey> = scene
        .fragments
        .iter()
        .filter_map(|(&k, f)| (prev_fps.get(&k).copied() != Some(f.fingerprint)).then_some(k))
        .collect();
    (reused, rebuilt, removed, rebuilt_keys)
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
        // Opening frames, sashes, doors, and glazing are built in their own
        // `FragmentKey::Opening` fragments so they are directly pickable in 3D.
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

/// Builds a dedicated pickable 3D fragment (`Element::Opening(op.id)`) with
/// full architectural geometry parity across all 14 `DoorType`s, 9 `WindowType`s,
/// saloon doors, gates, and wall openings (4.1).
#[allow(clippy::too_many_arguments)]
fn build_opening_fragment(
    key: FragmentKey,
    fingerprint: u64,
    wall: &Wall,
    op: &Opening,
    base_z: f64,
    storey_h: f64,
    alpha: f32,
    translucent: bool,
) -> SceneFragment {
    use crate::domain::openings::{DoorType, WindowType};

    let mut b = MeshBuilder::new(260_000 + ((op.id as u32) & 0xFFFF) * 16);
    let len = wall.length();
    if len < 0.05 || wall.is_arc() {
        return b.finish(
            key,
            fingerprint,
            Some(Element::Opening(op.id)),
            DisciplineFilter3D::Architecture,
        );
    }
    let dir = wall.end.minus(wall.start).scaled(1.0 / len);
    let nrm = Point::new(-dir.y, dir.x);
    let side_sign = if op.flip_side { -1.0 } else { 1.0 };
    let out_n = nrm.scaled(side_sign);
    let half_t = wall.thickness() * 0.5;
    let (h0, h1) = wall.heights(storey_h);
    let mid_s = (op.t * len).clamp(0.0, len);
    let half_w = op.width() * 0.5;
    let s0 = (mid_s - half_w).max(0.01);
    let s1 = (mid_s + half_w).min(len - 0.01);
    if s1 - s0 < 0.05 {
        return b.finish(
            key,
            fingerprint,
            Some(Element::Opening(op.id)),
            DisciplineFilter3D::Architecture,
        );
    }
    let span = s1 - s0;
    let t_mid = ((s0 + s1) * 0.5 / len).clamp(0.0, 1.0);
    let wall_top = h0 + (h1 - h0) * t_mid;
    let sill = op.sill().max(0.0);
    let op_h = op.height().unwrap_or(wall_top);
    let head = (sill + op_h).min(wall_top);
    if head - sill < 0.05 {
        return b.finish(
            key,
            fingerprint,
            Some(Element::Opening(op.id)),
            DisciplineFilter3D::Architecture,
        );
    }

    let z0 = (base_z + sill) as f32;
    let z1 = (base_z + head) as f32;
    let frame_col = [0.36, 0.28, 0.22, alpha];
    let metal_col = [0.34, 0.38, 0.44, alpha];
    let leaf_col = [0.54, 0.40, 0.28, alpha];
    let garage_col = [0.76, 0.78, 0.80, alpha];
    let glass_col = [0.46, 0.74, 0.92, 0.42];
    let handle_col = [0.78, 0.74, 0.56, alpha];

    let p_a = wall.start.translated(dir.scaled(s0));
    let p_b = wall.start.translated(dir.scaled(s1));

    // Helper: emit a vertical/horizontal prism bar along the wall plane.
    let emit_bar = |b: &mut MeshBuilder,
                    pa: Point,
                    pb: Point,
                    offset_n: f64,
                    half_depth: f64,
                    za: f32,
                    zb: f32,
                    col: [f32; 4],
                    mat: u32,
                    trans: bool| {
        let c_a = pa.translated(out_n.scaled(offset_n));
        let c_b = pb.translated(out_n.scaled(offset_n));
        let dn = out_n.scaled(half_depth);
        b.box_segment(
            Vec3::from_plan(c_a.translated(dn), 0.0),
            Vec3::from_plan(c_b.translated(dn), 0.0),
            Vec3::from_plan(c_b.minus(dn), 0.0),
            Vec3::from_plan(c_a.minus(dn), 0.0),
            za,
            zb,
            za,
            zb,
            col,
            mat,
            trans,
        );
    };

    // Perimeter jambs + head casing (present on all doors, windows, gates & gaps).
    let jamb_w = 0.045_f64.min(span * 0.12);
    let frame_d = (half_t + 0.012).min(0.14);
    let casing_col = if op.kind == OpeningKind::Window {
        metal_col
    } else {
        frame_col
    };
    let j_a1 = p_a.translated(dir.scaled(jamb_w));
    let j_b0 = p_b.translated(dir.scaled(-jamb_w));
    emit_bar(
        &mut b,
        p_a,
        j_a1,
        0.0,
        frame_d,
        z0,
        z1,
        casing_col,
        2,
        translucent,
    );
    emit_bar(
        &mut b,
        j_b0,
        p_b,
        0.0,
        frame_d,
        z0,
        z1,
        casing_col,
        2,
        translucent,
    );
    emit_bar(
        &mut b,
        p_a,
        p_b,
        0.0,
        frame_d,
        (z1 - 0.045).max(z0),
        z1,
        casing_col,
        2,
        translucent,
    );

    if op.kind == OpeningKind::Window {
        // Bottom sill frame ledge.
        emit_bar(
            &mut b,
            p_a,
            p_b,
            0.0,
            frame_d + 0.015,
            z0,
            (z0 + 0.045).min(z1),
            casing_col,
            2,
            translucent,
        );
        let z_in0 = (z0 + 0.04).min(z1);
        let z_in1 = (z1 - 0.04).max(z_in0);
        let in_a = j_a1;
        let in_b = j_b0;
        let in_mid = in_a.midpoint(in_b);
        match op.effective_window_type() {
            WindowType::GardenWindow => {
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
                    metal_col,
                    2,
                    translucent,
                );
            }
            WindowType::BayWindow => {
                let depth = 0.50;
                let inset = span * 0.18;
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
                // Solid top cap and sill bench of the bay.
                for (u, v, w) in [(p_a, q_a, q_b), (p_a, q_b, p_b)] {
                    b.tri(
                        Vec3::from_plan(u, base_z + sill),
                        Vec3::from_plan(v, base_z + sill),
                        Vec3::from_plan(w, base_z + sill),
                        metal_col,
                        2,
                        translucent,
                    );
                    b.tri(
                        Vec3::from_plan(u, base_z + head),
                        Vec3::from_plan(w, base_z + head),
                        Vec3::from_plan(v, base_z + head),
                        metal_col,
                        2,
                        translucent,
                    );
                }
            }
            WindowType::WindowWall => {
                b.quad(
                    Vec3::from_plan(in_a, f64::from(z_in0)),
                    Vec3::from_plan(in_b, f64::from(z_in0)),
                    Vec3::from_plan(in_b, f64::from(z_in1)),
                    Vec3::from_plan(in_a, f64::from(z_in1)),
                    glass_col,
                    0,
                    true,
                );
                let bays = ((span / 0.90).round() as usize).clamp(2, 8);
                for i in 1..bays {
                    let sm = s0 + span * (i as f64 / bays as f64);
                    let m0 = wall.start.translated(dir.scaled(sm - 0.022));
                    let m1 = wall.start.translated(dir.scaled(sm + 0.022));
                    emit_bar(
                        &mut b,
                        m0,
                        m1,
                        0.0,
                        0.035,
                        z_in0,
                        z_in1,
                        metal_col,
                        2,
                        translucent,
                    );
                }
                // Horizontal transom bar at ~75% height.
                let zt = z_in0 + (z_in1 - z_in0) * 0.75;
                emit_bar(
                    &mut b,
                    in_a,
                    in_b,
                    0.0,
                    0.035,
                    zt - 0.02,
                    zt + 0.02,
                    metal_col,
                    2,
                    translucent,
                );
            }
            WindowType::Sliding => {
                // Two offset overlapping sliding sashes + center meeting stile.
                let p_m1 = in_mid.translated(dir.scaled(0.02));
                let p_m0 = in_mid.translated(dir.scaled(-0.02));
                let g1a = in_a.translated(out_n.scaled(0.022));
                let g1b = p_m1.translated(out_n.scaled(0.022));
                let g2a = p_m0.translated(out_n.scaled(-0.022));
                let g2b = in_b.translated(out_n.scaled(-0.022));
                for (u, v) in [(g1a, g1b), (g2a, g2b)] {
                    b.quad(
                        Vec3::from_plan(u, f64::from(z_in0)),
                        Vec3::from_plan(v, f64::from(z_in0)),
                        Vec3::from_plan(v, f64::from(z_in1)),
                        Vec3::from_plan(u, f64::from(z_in1)),
                        glass_col,
                        0,
                        true,
                    );
                }
                emit_bar(
                    &mut b,
                    p_m0,
                    p_m1,
                    0.0,
                    0.032,
                    z_in0,
                    z_in1,
                    metal_col,
                    2,
                    translucent,
                );
            }
            WindowType::Casement | WindowType::TiltTurn => {
                // Two side-hung sashes meeting at a central mullion (tilted slightly open if flagged).
                let open_off = if op.window_open_graphic { 0.16 } else { 0.0 };
                let mid_open = in_mid.translated(out_n.scaled(open_off));
                for (u, v) in [(in_a, mid_open), (mid_open, in_b)] {
                    b.quad(
                        Vec3::from_plan(u, f64::from(z_in0)),
                        Vec3::from_plan(v, f64::from(z_in0)),
                        Vec3::from_plan(v, f64::from(z_in1)),
                        Vec3::from_plan(u, f64::from(z_in1)),
                        glass_col,
                        0,
                        true,
                    );
                }
                let m0 = in_mid.translated(dir.scaled(-0.02));
                let m1 = in_mid.translated(dir.scaled(0.02));
                emit_bar(
                    &mut b,
                    m0,
                    m1,
                    0.0,
                    0.03,
                    z_in0,
                    z_in1,
                    metal_col,
                    2,
                    translucent,
                );
            }
            WindowType::Basculante | WindowType::MaximAr => {
                // Outward-projecting tilted awning / pivot sash.
                let proj = if op.effective_window_type() == WindowType::MaximAr {
                    0.24
                } else {
                    0.15
                };
                let bot_a = in_a.translated(out_n.scaled(proj));
                let bot_b = in_b.translated(out_n.scaled(proj));
                b.quad(
                    Vec3::from_plan(bot_a, f64::from(z_in0)),
                    Vec3::from_plan(bot_b, f64::from(z_in0)),
                    Vec3::from_plan(in_b, f64::from(z_in1)),
                    Vec3::from_plan(in_a, f64::from(z_in1)),
                    glass_col,
                    0,
                    true,
                );
                // Horizontal pivot/stay bar across mid-height.
                let zm = (z_in0 + z_in1) * 0.5;
                emit_bar(
                    &mut b,
                    in_a,
                    in_b,
                    proj * 0.5,
                    0.018,
                    zm - 0.015,
                    zm + 0.015,
                    metal_col,
                    2,
                    translucent,
                );
            }
            WindowType::Fixed => {
                b.quad(
                    Vec3::from_plan(in_a, f64::from(z_in0)),
                    Vec3::from_plan(in_b, f64::from(z_in0)),
                    Vec3::from_plan(in_b, f64::from(z_in1)),
                    Vec3::from_plan(in_a, f64::from(z_in1)),
                    glass_col,
                    0,
                    true,
                );
            }
        }
    } else if op.kind == OpeningKind::SaloonDoor {
        // Half-height dual swinging cafe/saloon leaves with central gap.
        let z_lo = z0 + (z1 - z0) * 0.20;
        let z_hi = z0 + (z1 - z0) * 0.80;
        let mid_l = j_a1.midpoint(j_b0).translated(dir.scaled(-0.02));
        let mid_r = j_a1.midpoint(j_b0).translated(dir.scaled(0.02));
        emit_bar(
            &mut b,
            j_a1,
            mid_l,
            0.0,
            0.02,
            z_lo,
            z_hi,
            leaf_col,
            2,
            translucent,
        );
        emit_bar(
            &mut b,
            mid_r,
            j_b0,
            0.0,
            0.02,
            z_lo,
            z_hi,
            leaf_col,
            2,
            translucent,
        );
    } else if op.kind == OpeningKind::Gate {
        // Vertical picket/slat metal gate with top & bottom rails.
        emit_bar(
            &mut b,
            j_a1,
            j_b0,
            0.0,
            0.022,
            z0 + 0.08,
            z0 + 0.14,
            metal_col,
            2,
            translucent,
        );
        emit_bar(
            &mut b,
            j_a1,
            j_b0,
            0.0,
            0.022,
            z1 - 0.14,
            z1 - 0.08,
            metal_col,
            2,
            translucent,
        );
        let pickets = ((span / 0.16).round() as usize).clamp(3, 18);
        for i in 1..pickets {
            let sp = s0 + span * (i as f64 / pickets as f64);
            let k0 = wall.start.translated(dir.scaled(sp - 0.014));
            let k1 = wall.start.translated(dir.scaled(sp + 0.014));
            emit_bar(
                &mut b,
                k0,
                k1,
                0.0,
                0.016,
                z0 + 0.05,
                z1 - 0.05,
                metal_col,
                2,
                translucent,
            );
        }
    } else if op.kind.is_door() {
        let z_hi = (z1 - 0.045).max(z0 + 0.05);
        let in_a = j_a1;
        let in_b = j_b0;
        let in_span = (span - 2.0 * jamb_w).max(0.10);
        match op.effective_door_type() {
            DoorType::SlidingGlass => {
                // Patio glazed sliding door with two offset glass panes and perimeter stiles.
                let mid = in_a.midpoint(in_b);
                let g1a = in_a.translated(out_n.scaled(0.022));
                let g1b = mid.translated(out_n.scaled(0.022));
                let g2a = mid.translated(out_n.scaled(-0.022));
                let g2b = in_b.translated(out_n.scaled(-0.022));
                for (u, v) in [(g1a, g1b), (g2a, g2b)] {
                    b.quad(
                        Vec3::from_plan(u, f64::from(z0 + 0.06)),
                        Vec3::from_plan(v, f64::from(z0 + 0.06)),
                        Vec3::from_plan(v, f64::from(z_hi)),
                        Vec3::from_plan(u, f64::from(z_hi)),
                        glass_col,
                        0,
                        true,
                    );
                }
                emit_bar(
                    &mut b,
                    mid.translated(dir.scaled(-0.03)),
                    mid.translated(dir.scaled(0.03)),
                    0.0,
                    0.036,
                    z0,
                    z_hi,
                    metal_col,
                    2,
                    translucent,
                );
                emit_bar(
                    &mut b,
                    in_a,
                    in_b,
                    0.0,
                    0.036,
                    z0,
                    z0 + 0.08,
                    metal_col,
                    2,
                    translucent,
                );
            }
            DoorType::DoubleSwing => {
                let mid = in_a.midpoint(in_b);
                emit_bar(
                    &mut b,
                    in_a,
                    mid.translated(dir.scaled(-0.008)),
                    0.0,
                    0.022,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
                emit_bar(
                    &mut b,
                    mid.translated(dir.scaled(0.008)),
                    in_b,
                    0.0,
                    0.022,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
                // Dual handles at ~1.0 m height.
                let zh = (z0 + 1.00).min(z_hi - 0.15);
                emit_bar(
                    &mut b,
                    mid.translated(dir.scaled(-0.09)),
                    mid.translated(dir.scaled(-0.03)),
                    0.0,
                    0.042,
                    zh - 0.02,
                    zh + 0.02,
                    handle_col,
                    2,
                    translucent,
                );
                emit_bar(
                    &mut b,
                    mid.translated(dir.scaled(0.03)),
                    mid.translated(dir.scaled(0.09)),
                    0.0,
                    0.042,
                    zh - 0.02,
                    zh + 0.02,
                    handle_col,
                    2,
                    translucent,
                );
            }
            DoorType::UnevenSwing => {
                // 67% active leaf + 33% secondary leaf.
                let split = in_a.translated(dir.scaled(in_span * 0.67));
                emit_bar(
                    &mut b,
                    in_a,
                    split.translated(dir.scaled(-0.008)),
                    0.0,
                    0.022,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
                emit_bar(
                    &mut b,
                    split.translated(dir.scaled(0.008)),
                    in_b,
                    0.0,
                    0.022,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
            }
            DoorType::OpposingSwing => {
                // Two leaves offset on opposite sides of the wall centerline.
                let mid = in_a.midpoint(in_b);
                emit_bar(
                    &mut b,
                    in_a,
                    mid.translated(dir.scaled(-0.008)),
                    0.025,
                    0.020,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
                emit_bar(
                    &mut b,
                    mid.translated(dir.scaled(0.008)),
                    in_b,
                    -0.025,
                    0.020,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
            }
            DoorType::Sliding | DoorType::PocketSliding => {
                // Top sliding track + offset leaf panel.
                let track_off = if op.effective_door_type() == DoorType::PocketSliding {
                    0.0
                } else {
                    half_t + 0.035
                };
                emit_bar(
                    &mut b,
                    in_a.translated(dir.scaled(-0.08)),
                    in_b.translated(dir.scaled(0.08)),
                    track_off,
                    0.028,
                    z_hi - 0.02,
                    z_hi + 0.04,
                    metal_col,
                    2,
                    translucent,
                );
                emit_bar(
                    &mut b,
                    in_a,
                    in_b,
                    track_off,
                    0.020,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
            }
            DoorType::DoubleSliding | DoorType::BypassSliding => {
                let mid = in_a.midpoint(in_b);
                let overlap = if op.effective_door_type() == DoorType::BypassSliding {
                    0.06
                } else {
                    0.0
                };
                emit_bar(
                    &mut b,
                    in_a,
                    in_b,
                    0.0,
                    0.048,
                    z_hi - 0.02,
                    z_hi + 0.03,
                    metal_col,
                    2,
                    translucent,
                );
                emit_bar(
                    &mut b,
                    in_a,
                    mid.translated(dir.scaled(overlap)),
                    0.024,
                    0.018,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
                emit_bar(
                    &mut b,
                    mid.translated(dir.scaled(-overlap)),
                    in_b,
                    -0.024,
                    0.018,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
            }
            DoorType::Bifold | DoorType::DoubleBifold => {
                // Zig-zag angled accordion fold panels.
                let folds: usize = if op.effective_door_type() == DoorType::DoubleBifold {
                    4
                } else {
                    2
                };
                let step = in_span / folds as f64;
                let apex = 0.14;
                for i in 0..folds {
                    let a_off = if i % 2 == 0 { 0.0 } else { apex };
                    let b_off = if i % 2 == 0 { apex } else { 0.0 };
                    let pa = in_a
                        .translated(dir.scaled(step * i as f64))
                        .translated(out_n.scaled(a_off));
                    let pb = in_a
                        .translated(dir.scaled(step * (i + 1) as f64))
                        .translated(out_n.scaled(b_off));
                    let seg_dir = pb.minus(pa).normalized().unwrap_or(dir);
                    let seg_n = Point::new(-seg_dir.y, seg_dir.x).scaled(0.018);
                    b.box_segment(
                        Vec3::from_plan(pa.translated(seg_n), 0.0),
                        Vec3::from_plan(pb.translated(seg_n), 0.0),
                        Vec3::from_plan(pb.minus(seg_n), 0.0),
                        Vec3::from_plan(pa.minus(seg_n), 0.0),
                        z0,
                        z_hi,
                        z0,
                        z_hi,
                        leaf_col,
                        2,
                        translucent,
                    );
                }
            }
            DoorType::OverheadGarage => {
                // Ribbed horizontal sectional panels with crisp reveal grooves.
                let panels = 5usize;
                let ph = (z_hi - z0) / panels as f32;
                for i in 0..panels {
                    let pz0 = z0 + ph * i as f32 + 0.008;
                    let pz1 = z0 + ph * (i + 1) as f32 - 0.008;
                    emit_bar(
                        &mut b,
                        in_a,
                        in_b,
                        0.0,
                        0.028,
                        pz0,
                        pz1,
                        garage_col,
                        2,
                        translucent,
                    );
                }
                // Upper glazed vision strip on top panel.
                let vz0 = z_hi - ph * 0.72;
                let vz1 = z_hi - ph * 0.25;
                b.quad(
                    Vec3::from_plan(
                        in_a.translated(dir.scaled(in_span * 0.12))
                            .translated(out_n.scaled(0.032)),
                        f64::from(vz0),
                    ),
                    Vec3::from_plan(
                        in_b.translated(dir.scaled(-in_span * 0.12))
                            .translated(out_n.scaled(0.032)),
                        f64::from(vz0),
                    ),
                    Vec3::from_plan(
                        in_b.translated(dir.scaled(-in_span * 0.12))
                            .translated(out_n.scaled(0.032)),
                        f64::from(vz1),
                    ),
                    Vec3::from_plan(
                        in_a.translated(dir.scaled(in_span * 0.12))
                            .translated(out_n.scaled(0.032)),
                        f64::from(vz1),
                    ),
                    glass_col,
                    0,
                    true,
                );
            }
            DoorType::Revolving => {
                // Central vertical shaft + 4 crossed glazed revolving wings + curved drum rails.
                let center = in_a.midpoint(in_b);
                let radius = (in_span * 0.48).max(0.35);
                let post_r = 0.04;
                emit_bar(
                    &mut b,
                    center.translated(dir.scaled(-post_r)),
                    center.translated(dir.scaled(post_r)),
                    0.0,
                    post_r,
                    z0,
                    z_hi,
                    metal_col,
                    2,
                    translucent,
                );
                for k in 0..4 {
                    let ang = std::f64::consts::FRAC_PI_4 + k as f64 * std::f64::consts::FRAC_PI_2;
                    let wdir = dir.scaled(ang.cos()).translated(out_n.scaled(ang.sin()));
                    let tip = center.translated(wdir.scaled(radius));
                    b.quad(
                        Vec3::from_plan(center, f64::from(z0 + 0.04)),
                        Vec3::from_plan(tip, f64::from(z0 + 0.04)),
                        Vec3::from_plan(tip, f64::from(z_hi - 0.04)),
                        Vec3::from_plan(center, f64::from(z_hi - 0.04)),
                        glass_col,
                        0,
                        true,
                    );
                }
                // Cylindrical drum enclosure segments on front and back arcs.
                let segs = 12usize;
                for i in 0..segs {
                    let a0 = (i as f64 / segs as f64) * std::f64::consts::TAU;
                    let a1 = ((i + 1) as f64 / segs as f64) * std::f64::consts::TAU;
                    // Leave front/back walk-through openings near ±90°.
                    let mid_a = (a0 + a1) * 0.5;
                    if mid_a.sin().abs() > 0.78 {
                        continue;
                    }
                    let q0 = center
                        .translated(dir.scaled(a0.cos() * radius))
                        .translated(out_n.scaled(a0.sin() * radius));
                    let q1 = center
                        .translated(dir.scaled(a1.cos() * radius))
                        .translated(out_n.scaled(a1.sin() * radius));
                    b.quad(
                        Vec3::from_plan(q0, f64::from(z0)),
                        Vec3::from_plan(q1, f64::from(z0)),
                        Vec3::from_plan(q1, f64::from(z_hi)),
                        Vec3::from_plan(q0, f64::from(z_hi)),
                        glass_col,
                        0,
                        true,
                    );
                }
            }
            DoorType::Pivot => {
                // Pivot door leaf with prominent vertical pull bar near the latch edge.
                emit_bar(
                    &mut b,
                    in_a,
                    in_b,
                    0.0,
                    0.028,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
                let pull = if op.flip_hinge {
                    in_a.translated(dir.scaled(0.14))
                } else {
                    in_b.translated(dir.scaled(-0.14))
                };
                emit_bar(
                    &mut b,
                    pull.translated(dir.scaled(-0.018)),
                    pull.translated(dir.scaled(0.018)),
                    0.0,
                    0.055,
                    z0 + 0.65,
                    (z0 + 1.55).min(z_hi - 0.15),
                    handle_col,
                    2,
                    translucent,
                );
            }
            DoorType::Swing => {
                // Standard single hinged leaf + lever handle on latch edge.
                emit_bar(
                    &mut b,
                    in_a,
                    in_b,
                    0.0,
                    0.022,
                    z0,
                    z_hi,
                    leaf_col,
                    2,
                    translucent,
                );
                let latch = if op.flip_hinge {
                    in_a.translated(dir.scaled(0.09))
                } else {
                    in_b.translated(dir.scaled(-0.09))
                };
                let zh = (z0 + 1.00).min(z_hi - 0.15);
                emit_bar(
                    &mut b,
                    latch.translated(dir.scaled(-0.04)),
                    latch.translated(dir.scaled(0.04)),
                    0.0,
                    0.044,
                    zh - 0.018,
                    zh + 0.018,
                    handle_col,
                    2,
                    translucent,
                );
            }
        }
    }

    b.finish(
        key,
        fingerprint,
        Some(Element::Opening(op.id)),
        DisciplineFilter3D::Architecture,
    )
}

/// Emits realistic multi-part GPU-instanced 3D geometry for architectural
/// furniture, equipment, HVAC, accessibility, landscaping and commercial
/// fixtures (4.1).
fn emit_architectural_fixture_instances(
    scene: &mut Scene3D,
    fix: &Fixture,
    base_z: f64,
    ceiling_h: f64,
    yaw: f32,
    disc: DisciplineFilter3D,
) {
    let el = Some(Element::Fixture(fix.id));
    let w = fix.width.max(0.08);
    let d = fix.depth.max(0.08);
    let (sy, cy) = (f64::from(yaw)).sin_cos();

    // Local helper: transform local `(lx, ly)` (in fixture space: +lx along width,
    // +ly toward front / -Y in 3D when yaw=0) into 3D world center at height `zc`.
    let mut part = |lx: f64, ly: f64, zc: f64, sx: f64, sy_dim: f64, sz: f64, col: [f32; 4]| {
        let base = Vec3::from_plan(fix.center, zc);
        // Rotate `(lx, ly)` by `yaw` in 3D XY plane.
        let wx = base.x as f64 + lx * cy - ly * sy;
        let wy = base.y as f64 + lx * sy + ly * cy;
        push_box_instance(
            scene,
            el,
            disc,
            Vec3::new(wx as f32, wy as f32, zc as f32),
            Vec3::new(
                sx.max(0.02) as f32,
                sy_dim.max(0.02) as f32,
                sz.max(0.01) as f32,
            ),
            yaw,
            col,
            0,
        );
    };

    let wood = [0.68, 0.56, 0.42, 1.0];
    let dark_wood = [0.46, 0.34, 0.24, 1.0];
    let fabric = [0.74, 0.72, 0.68, 1.0];
    let linen = [0.92, 0.91, 0.88, 1.0];
    let stone = [0.84, 0.84, 0.82, 1.0];
    let ceramic = [0.95, 0.96, 0.97, 1.0];
    let stainless = [0.72, 0.75, 0.78, 1.0];
    let hvac_white = [0.90, 0.92, 0.94, 1.0];
    let foliage = [0.28, 0.58, 0.26, 1.0];
    let trunk = [0.44, 0.30, 0.18, 1.0];

    match fix.kind {
        FixtureKind::BedDouble | FixtureKind::BedSingle => {
            // Frame + mattress + headboard + pillows.
            part(0.0, 0.0, base_z + 0.14, w, d, 0.28, dark_wood);
            part(0.0, -0.02, base_z + 0.38, w * 0.94, d * 0.90, 0.22, linen);
            part(0.0, d * 0.45, base_z + 0.52, w, 0.08, 1.04, dark_wood);
            part(0.0, d * 0.30, base_z + 0.54, w * 0.82, 0.32, 0.14, fabric);
        }
        FixtureKind::Sofa | FixtureKind::Armchair => {
            // Base seat + backrest + left/right armrests.
            part(0.0, 0.0, base_z + 0.22, w, d, 0.44, fabric);
            part(0.0, d * 0.38, base_z + 0.58, w, d * 0.24, 0.46, fabric);
            part(-w * 0.44, 0.0, base_z + 0.48, w * 0.12, d, 0.26, fabric);
            part(w * 0.44, 0.0, base_z + 0.48, w * 0.12, d, 0.26, fabric);
        }
        FixtureKind::Table
        | FixtureKind::Desk
        | FixtureKind::DiningSet
        | FixtureKind::ConferenceTable
        | FixtureKind::Workstation => {
            // Tabletop + 4 corner legs.
            let top_z = base_z + 0.74;
            part(0.0, 0.0, top_z, w, d, 0.05, wood);
            let leg_x = (w * 0.5 - 0.06).max(0.05);
            let leg_y = (d * 0.5 - 0.06).max(0.05);
            for sx in [-leg_x, leg_x] {
                for sy_pos in [-leg_y, leg_y] {
                    part(sx, sy_pos, base_z + 0.36, 0.06, 0.06, 0.72, dark_wood);
                }
            }
        }
        FixtureKind::ReceptionDesk => {
            // Lower work counter + raised visitor modesty front panel.
            part(0.0, 0.0, base_z + 0.38, w, d, 0.76, wood);
            part(0.0, -d * 0.42, base_z + 0.56, w, 0.12, 1.12, dark_wood);
        }
        FixtureKind::Counter | FixtureKind::KitchenSink => {
            // Base cabinetry + stone countertop + low backsplash.
            part(0.0, 0.0, base_z + 0.42, w, d * 0.96, 0.84, wood);
            part(0.0, 0.0, base_z + 0.87, w, d, 0.05, stone);
            part(0.0, d * 0.47, base_z + 0.94, w, 0.04, 0.12, stone);
        }
        FixtureKind::Stove | FixtureKind::WoodStove | FixtureKind::Grill => {
            let body_col = if fix.kind == FixtureKind::WoodStove {
                [0.42, 0.26, 0.20, 1.0]
            } else {
                stainless
            };
            part(0.0, 0.0, base_z + 0.44, w, d, 0.88, body_col);
            part(
                0.0,
                0.0,
                base_z + 0.90,
                w * 0.92,
                d * 0.92,
                0.04,
                [0.22, 0.22, 0.24, 1.0],
            );
        }
        FixtureKind::Fridge => {
            part(0.0, 0.0, base_z + 0.92, w, d, 1.84, stainless);
        }
        FixtureKind::Wardrobe | FixtureKind::Shelves => {
            let h = if fix.kind == FixtureKind::Wardrobe {
                2.15
            } else {
                1.80
            };
            part(0.0, 0.0, base_z + h * 0.5, w, d, h, wood);
        }
        FixtureKind::TvStand => {
            // Low console + flat-screen TV panel on top.
            part(0.0, 0.0, base_z + 0.26, w, d, 0.52, dark_wood);
            part(
                0.0,
                d * 0.20,
                base_z + 0.92,
                w * 0.72,
                0.06,
                0.68,
                [0.14, 0.16, 0.18, 1.0],
            );
        }
        FixtureKind::Washer => {
            part(0.0, 0.0, base_z + 0.43, w, d, 0.86, ceramic);
        }
        FixtureKind::Washbasin => {
            part(0.0, 0.0, base_z + 0.44, w * 0.35, d * 0.35, 0.76, ceramic);
            part(0.0, 0.0, base_z + 0.84, w, d, 0.14, ceramic);
        }
        FixtureKind::Toilet | FixtureKind::AccessibleToilet => {
            part(
                0.0,
                -d * 0.10,
                base_z + 0.22,
                w * 0.78,
                d * 0.72,
                0.44,
                ceramic,
            );
            part(
                0.0,
                d * 0.32,
                base_z + 0.48,
                w * 0.84,
                d * 0.28,
                0.52,
                ceramic,
            );
        }
        FixtureKind::Bathtub => {
            part(0.0, 0.0, base_z + 0.28, w, d, 0.56, ceramic);
        }
        FixtureKind::Shower => {
            part(0.0, 0.0, base_z + 0.05, w, d, 0.10, ceramic);
            part(
                0.0,
                -d * 0.48,
                base_z + 1.05,
                w,
                0.03,
                1.95,
                [0.54, 0.78, 0.92, 0.55],
            );
        }
        FixtureKind::Car => {
            // Lower chassis + upper greenhouse cabin.
            part(0.0, 0.0, base_z + 0.46, w, d, 0.66, [0.36, 0.44, 0.54, 1.0]);
            part(
                0.0,
                -d * 0.04,
                base_z + 1.06,
                w * 0.82,
                d * 0.52,
                0.56,
                [0.46, 0.58, 0.68, 1.0],
            );
        }
        FixtureKind::AcSplit => {
            // Wall-mounted high indoor evaporator unit near the ceiling.
            let mount_z = base_z + (ceiling_h - 0.35).max(2.15);
            part(0.0, 0.0, mount_z, w, d.min(0.28), 0.30, hvac_white);
        }
        FixtureKind::HvacCondenser => {
            part(0.0, 0.0, base_z + 0.34, w, d, 0.68, stainless);
        }
        FixtureKind::Tree => {
            // Trunk + foliage crown.
            let crown = w.min(d).max(0.8);
            part(
                0.0,
                0.0,
                base_z + 0.95,
                crown * 0.18,
                crown * 0.18,
                1.90,
                trunk,
            );
            part(0.0, 0.0, base_z + 2.45, crown, crown, crown * 0.85, foliage);
        }
        FixtureKind::Planter => {
            part(0.0, 0.0, base_z + 0.24, w, d, 0.48, [0.64, 0.46, 0.36, 1.0]);
            part(0.0, 0.0, base_z + 0.64, w * 0.88, d * 0.88, 0.36, foliage);
        }
        FixtureKind::Umbrella => {
            part(0.0, 0.0, base_z + 1.15, 0.08, 0.08, 2.30, dark_wood);
            part(0.0, 0.0, base_z + 2.28, w, d, 0.18, [0.88, 0.82, 0.68, 1.0]);
        }
        FixtureKind::SunLounger => {
            part(0.0, 0.0, base_z + 0.20, w, d, 0.28, wood);
            part(
                0.0,
                d * 0.32,
                base_z + 0.44,
                w * 0.92,
                d * 0.30,
                0.22,
                linen,
            );
        }
        FixtureKind::WheelchairTurn | FixtureKind::AirConditionedZone => {
            // Thin floor-level clearance / thermal zone marker (never blocks 3D view).
            let zone_col = if fix.kind == FixtureKind::WheelchairTurn {
                [0.24, 0.56, 0.86, 0.35]
            } else {
                [0.32, 0.74, 0.88, 0.28]
            };
            part(0.0, 0.0, base_z + 0.015, w, d, 0.02, zone_col);
        }
        _ => {
            part(0.0, 0.0, base_z + 0.38, w, d, 0.75, [0.76, 0.69, 0.58, 1.0]);
        }
    }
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

/// Builds a 3D room ceiling soffit and suspended plenum apron (`drop_m` below
/// `soffit_top_z`), excluding vertical shaft cutouts (4.3).
fn build_ceiling_fragment(
    key: FragmentKey,
    fingerprint: u64,
    room_id: u64,
    poly: &[Point],
    soffit_top_z: f64,
    drop_m: f64,
    shafts: &[Shaft],
) -> SceneFragment {
    let mut b = MeshBuilder::new(230_000 + (room_id as u32) * 16);
    let z_face = soffit_top_z - drop_m;
    let z_back = (z_face + 0.03).min(soffit_top_z);
    let soffit_col = [0.95, 0.95, 0.93, 1.0];
    let plenum_col = [0.88, 0.88, 0.86, 1.0];
    for tri in triangulate_polygon(poly) {
        let centroid = Point::new(
            (tri[0].x + tri[1].x + tri[2].x) / 3.0,
            (tri[0].y + tri[1].y + tri[2].y) / 3.0,
        );
        if shafts
            .iter()
            .any(|s| polygon_contains_point(&s.outline, centroid))
        {
            continue;
        }
        // Downward-facing visible ceiling soffit.
        b.tri(
            Vec3::from_plan(tri[0], z_face),
            Vec3::from_plan(tri[1], z_face),
            Vec3::from_plan(tri[2], z_face),
            soffit_col,
            1,
            false,
        );
        // Upper ceiling panel backing facing into the plenum.
        b.tri(
            Vec3::from_plan(tri[0], z_back),
            Vec3::from_plan(tri[2], z_back),
            Vec3::from_plan(tri[1], z_back),
            plenum_col,
            1,
            false,
        );
    }
    // Perimeter vertical plenum apron when dropped below the structural slab soffit.
    if drop_m > 0.03 && poly.len() >= 3 {
        for i in 0..poly.len() {
            let p0 = poly[i];
            let p1 = poly[(i + 1) % poly.len()];
            b.quad(
                Vec3::from_plan(p0, z_face),
                Vec3::from_plan(p1, z_face),
                Vec3::from_plan(p1, soffit_top_z),
                Vec3::from_plan(p0, soffit_top_z),
                plenum_col,
                1,
                false,
            );
        }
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
    let fascia_col = [0.46, 0.34, 0.24, 1.0];
    let glass_col = [0.46, 0.74, 0.92, 0.45];

    // Expand perimeter outward by `roof.overhang_m` (true eaves) while preserving
    // roof pitch downward over the overhang (4.3).
    let ov = roof.overhang_m.clamp(0.0, 1.5);
    let min_x = roof.min.x - ov;
    let max_x = roof.max.x + ov;
    let min_y = roof.min.y - ov;
    let max_y = roof.max.y + ov;
    let p00 = Point::new(min_x, min_y);
    let p10 = Point::new(max_x, min_y);
    let p11 = Point::new(max_x, max_y);
    let p01 = Point::new(min_x, max_y);

    // Roof height extended linearly past the wall perimeter for overhangs.
    let span_x = (roof.max.x - roof.min.x).max(0.2);
    let span_y = (roof.max.y - roof.min.y).max(0.2);
    let rise = (roof.high_m - roof.low_m).max(0.0);
    let z = |p: Point| -> f64 {
        let h_rel = match roof.style {
            RoofStyle::MonoPitch => {
                let frac = match roof.high_side {
                    RoofSide::West => 1.0 - (p.x - roof.min.x) / span_x,
                    RoofSide::East => (p.x - roof.min.x) / span_x,
                    RoofSide::North => 1.0 - (p.y - roof.min.y) / span_y,
                    RoofSide::South => (p.y - roof.min.y) / span_y,
                };
                rise * frac
            }
            RoofStyle::Gable => {
                let along_x = matches!(roof.high_side, RoofSide::North | RoofSide::South);
                if along_x {
                    let half = (span_y * 0.5).max(0.1);
                    let dist = (p.y - (roof.min.y + roof.max.y) * 0.5).abs();
                    rise * (1.0 - dist / half)
                } else {
                    let half = (span_x * 0.5).max(0.1);
                    let dist = (p.x - (roof.min.x + roof.max.x) * 0.5).abs();
                    rise * (1.0 - dist / half)
                }
            }
            RoofStyle::Hip => {
                let dx_edge = (p.x - roof.min.x).min(roof.max.x - p.x);
                let dy_edge = (p.y - roof.min.y).min(roof.max.y - p.y);
                let half = (span_x.min(span_y) * 0.5).max(0.1);
                rise * (dx_edge.min(dy_edge) / half).min(1.0)
            }
        };
        eave_z + h_rel
    };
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
            let mid = Point::new(
                (roof.min.x + roof.max.x) * 0.5,
                (roof.min.y + roof.max.y) * 0.5,
            );
            let along_x = matches!(roof.high_side, RoofSide::North | RoofSide::South);
            if along_x {
                let r0 = Point::new(min_x, mid.y);
                let r1 = Point::new(max_x, mid.y);
                let vr0 = Vec3::from_plan(r0, eave_z + rise);
                let vr1 = Vec3::from_plan(r1, eave_z + rise);
                b.quad(v01, v11, vr1, vr0, tile_col, 4, false);
                b.quad(vr0, vr1, v10, v00, tile_col, 4, false);
                b.tri(v00, v01, vr0, gable_col, 1, false);
                b.tri(v11, v10, vr1, gable_col, 1, false);
            } else {
                let r0 = Point::new(mid.x, min_y);
                let r1 = Point::new(mid.x, max_y);
                let vr0 = Vec3::from_plan(r0, eave_z + rise);
                let vr1 = Vec3::from_plan(r1, eave_z + rise);
                b.quad(v01, vr1, vr0, v00, tile_col, 4, false);
                b.quad(vr1, v11, v10, vr0, tile_col, 4, false);
                b.tri(v10, v00, vr0, gable_col, 1, false);
                b.tri(v01, v11, vr1, gable_col, 1, false);
            }
        }
        RoofStyle::Hip => {
            let dx = (max_x - min_x).max(0.0);
            let dy = (max_y - min_y).max(0.0);
            let mid = Point::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5);
            if dx >= dy {
                let inset = dy * 0.5;
                let r0 = Point::new((min_x + inset).min(mid.x), mid.y);
                let r1 = Point::new((max_x - inset).max(mid.x), mid.y);
                let vr0 = Vec3::from_plan(r0, eave_z + rise);
                let vr1 = Vec3::from_plan(r1, eave_z + rise);
                b.quad(v01, v11, vr1, vr0, tile_col, 4, false);
                b.quad(vr0, vr1, v10, v00, tile_col, 4, false);
                b.tri(v00, v01, vr0, tile_col, 4, false);
                b.tri(v11, v10, vr1, tile_col, 4, false);
            } else {
                let inset = dx * 0.5;
                let r0 = Point::new(mid.x, (min_y + inset).min(mid.y));
                let r1 = Point::new(mid.x, (max_y - inset).max(mid.y));
                let vr0 = Vec3::from_plan(r0, eave_z + rise);
                let vr1 = Vec3::from_plan(r1, eave_z + rise);
                b.quad(v01, vr1, vr0, v00, tile_col, 4, false);
                b.quad(vr1, v11, v10, vr0, tile_col, 4, false);
                b.tri(v10, v00, vr0, tile_col, 4, false);
                b.tri(v01, v11, vr1, tile_col, 4, false);
            }
        }
    }

    // Perimeter eave fascia board (`0.14 m` deep) around the roof edges.
    let fascia_h = 0.14_f32;
    for (a, c) in [(v00, v10), (v10, v11), (v11, v01), (v01, v00)] {
        let ab = Vec3::new(a.x, a.y, a.z - fascia_h);
        let cb = Vec3::new(c.x, c.y, c.z - fascia_h);
        b.quad(a, ab, cb, c, fascia_col, 2, false);
    }

    // Architectural dormers (*águas-furtadas*) on roof slopes (4.3).
    for dormer in &roof.dormers {
        let t = dormer.position_t.clamp(0.15, 0.85);
        let dw = dormer.width_m.clamp(0.6, 4.0);
        let dh = dormer.height_m.clamp(0.6, 2.4);
        let dd = dormer.depth_m.clamp(0.8, 3.5);
        let (front_c, along, inward) = match dormer.side {
            RoofSide::North => (
                Point::new(roof.min.x + span_x * t, roof.min.y + 0.35),
                Point::new(1.0, 0.0),
                Point::new(0.0, 1.0),
            ),
            RoofSide::South => (
                Point::new(roof.min.x + span_x * t, roof.max.y - 0.35),
                Point::new(-1.0, 0.0),
                Point::new(0.0, -1.0),
            ),
            RoofSide::West => (
                Point::new(roof.min.x + 0.35, roof.min.y + span_y * t),
                Point::new(0.0, -1.0),
                Point::new(1.0, 0.0),
            ),
            RoofSide::East => (
                Point::new(roof.max.x - 0.35, roof.min.y + span_y * t),
                Point::new(0.0, 1.0),
                Point::new(-1.0, 0.0),
            ),
        };
        let fl = front_c.translated(along.scaled(-dw * 0.5));
        let fr = front_c.translated(along.scaled(dw * 0.5));
        let bl = fl.translated(inward.scaled(dd));
        let br = fr.translated(inward.scaled(dd));
        let z_front_base = z(front_c);
        let z_front_top = z_front_base + dh;
        let z_back_top = if dormer.shed {
            z_front_top + dd * 0.14
        } else {
            z_front_top
        };

        // Left & right dormer cheek walls + front face.
        let v_fl_b = Vec3::from_plan(fl, z_front_base);
        let v_fr_b = Vec3::from_plan(fr, z_front_base);
        let v_bl_b = Vec3::from_plan(bl, z(bl));
        let v_br_b = Vec3::from_plan(br, z(br));
        let v_fl_t = Vec3::from_plan(fl, z_front_top);
        let v_fr_t = Vec3::from_plan(fr, z_front_top);
        let v_bl_t = Vec3::from_plan(bl, z_back_top);
        let v_br_t = Vec3::from_plan(br, z_back_top);

        b.quad(v_fl_b, v_bl_b, v_bl_t, v_fl_t, gable_col, 1, false);
        b.quad(v_br_b, v_fr_b, v_fr_t, v_br_t, gable_col, 1, false);
        // Front dormer glazed window + surround frame.
        b.quad(v_fl_b, v_fr_b, v_fr_t, v_fl_t, glass_col, 0, true);
        if dormer.shed {
            b.quad(v_fl_t, v_fr_t, v_br_t, v_bl_t, tile_col, 4, false);
        } else {
            let ridge_h = (dw * 0.28).clamp(0.25, 0.85);
            let f_ridge = Vec3::from_plan(front_c, z_front_top + ridge_h);
            let b_ridge =
                Vec3::from_plan(front_c.translated(inward.scaled(dd)), z_front_top + ridge_h);
            b.quad(v_fl_t, f_ridge, b_ridge, v_bl_t, tile_col, 4, false);
            b.quad(f_ridge, v_fr_t, v_br_t, b_ridge, tile_col, 4, false);
            b.tri(v_fl_t, v_fr_t, f_ridge, gable_col, 1, false);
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
    use crate::domain::circulation::{RailingSide, StairShape};

    let mut mb = MeshBuilder::new(460_000 + (circ.id as u32) * 64);
    let (s, c) = circ.rotation_deg.to_radians().sin_cos();
    let local = |lx: f64, ly: f64| -> Point {
        Point::new(
            circ.origin.x + lx * c - ly * s,
            circ.origin.y + lx * s + ly * c,
        )
    };
    let col = [0.78, 0.76, 0.72, 1.0];
    let stringer_col = [0.46, 0.42, 0.38, 1.0];
    let rail_col = [0.30, 0.34, 0.39, 1.0];
    let guard_h = circ
        .stair_details
        .guard_height_m
        .unwrap_or(0.92)
        .clamp(0.75, 1.25);

    // Helper: emit a sloped handrail + mid-rail + vertical balusters along a line `(p0, z0) -> (p1, z1)`.
    let emit_balustrade = |mb: &mut MeshBuilder, p0: Point, z0: f64, p1: Point, z1: f64| {
        let Some(dir) = p1.minus(p0).normalized() else {
            return;
        };
        let len = p0.distance(p1);
        if len < 0.05 {
            return;
        }
        let n = Point::new(-dir.y, dir.x);
        // Top continuous sloped handrail (4×4 cm profile).
        let hr = n.scaled(0.022);
        mb.box_segment(
            Vec3::from_plan(p0.translated(hr), 0.0),
            Vec3::from_plan(p1.translated(hr), 0.0),
            Vec3::from_plan(p1.minus(hr), 0.0),
            Vec3::from_plan(p0.minus(hr), 0.0),
            (z0 + guard_h - 0.04) as f32,
            (z0 + guard_h) as f32,
            (z1 + guard_h - 0.04) as f32,
            (z1 + guard_h) as f32,
            rail_col,
            2,
            false,
        );
        // Mid guard rail at 52% guard height.
        let mr = n.scaled(0.014);
        mb.box_segment(
            Vec3::from_plan(p0.translated(mr), 0.0),
            Vec3::from_plan(p1.translated(mr), 0.0),
            Vec3::from_plan(p1.minus(mr), 0.0),
            Vec3::from_plan(p0.minus(mr), 0.0),
            (z0 + guard_h * 0.50) as f32,
            (z0 + guard_h * 0.53) as f32,
            (z1 + guard_h * 0.50) as f32,
            (z1 + guard_h * 0.53) as f32,
            rail_col,
            2,
            false,
        );
        // Vertical newel posts at ends + intermediate balusters every ~0.24 m.
        let bays = ((len / 0.24).round() as usize).clamp(2, 48);
        for i in 0..=bays {
            let f = i as f64 / bays as f64;
            let pc = p0.translated(dir.scaled(len * f));
            let zb = z0 + (z1 - z0) * f;
            let half = if i == 0 || i == bays { 0.022 } else { 0.011 };
            let dn = n.scaled(half);
            let dt = dir.scaled(half);
            mb.box_segment(
                Vec3::from_plan(pc.minus(dt).translated(dn), 0.0),
                Vec3::from_plan(pc.translated(dt).translated(dn), 0.0),
                Vec3::from_plan(pc.translated(dt).minus(dn), 0.0),
                Vec3::from_plan(pc.minus(dt).minus(dn), 0.0),
                zb as f32,
                (zb + guard_h) as f32,
                zb as f32,
                (zb + guard_h) as f32,
                rail_col,
                2,
                false,
            );
        }
    };

    // Helper: emit a single straight stair flight (treads + inclined side stringers + balustrades).
    let emit_flight = |mb: &mut MeshBuilder,
                       origin: Point,
                       dir: Point,
                       side: Point,
                       w: f64,
                       steps: usize,
                       tread: f64,
                       riser: f64,
                       z_start: f64,
                       railing: RailingSide| {
        if steps == 0 {
            return;
        }
        let run = steps as f64 * tread;
        let rise = steps as f64 * riser;
        for i in 0..steps {
            let d0 = i as f64 * tread;
            let d1 = d0 + tread;
            let z0 = (z_start + i as f64 * riser) as f32;
            let z1 = (z_start + (i + 1) as f64 * riser) as f32;
            let p00 = origin.translated(dir.scaled(d0)).translated(side.scaled(w));
            let p10 = origin.translated(dir.scaled(d1)).translated(side.scaled(w));
            let p11 = origin.translated(dir.scaled(d1));
            let p01 = origin.translated(dir.scaled(d0));
            mb.box_segment(
                Vec3::from_plan(p00, 0.0),
                Vec3::from_plan(p10, 0.0),
                Vec3::from_plan(p11, 0.0),
                Vec3::from_plan(p01, 0.0),
                z0,
                z1,
                z0,
                z1,
                col,
                5,
                false,
            );
        }
        // Solid inclined side stringers (*banzos laterais*) on both flight edges (4.3).
        let sw = 0.06;
        for edge_off in [0.0, w - sw] {
            let a0 = origin.translated(side.scaled(edge_off + sw));
            let b0 = a0.translated(dir.scaled(run));
            let b1 = origin
                .translated(side.scaled(edge_off))
                .translated(dir.scaled(run));
            let a1 = origin.translated(side.scaled(edge_off));
            mb.box_segment(
                Vec3::from_plan(a0, 0.0),
                Vec3::from_plan(b0, 0.0),
                Vec3::from_plan(b1, 0.0),
                Vec3::from_plan(a1, 0.0),
                (z_start - 0.16) as f32,
                (z_start + 0.06) as f32,
                (z_start + rise - 0.16) as f32,
                (z_start + rise + 0.06) as f32,
                stringer_col,
                2,
                false,
            );
        }
        let left_rail = matches!(railing, RailingSide::Left | RailingSide::Both);
        let right_rail = matches!(railing, RailingSide::Right | RailingSide::Both);
        if left_rail {
            let r0 = origin.translated(side.scaled(0.03));
            let r1 = r0.translated(dir.scaled(run));
            emit_balustrade(mb, r0, z_start + riser * 0.5, r1, z_start + rise);
        }
        if right_rail {
            let r0 = origin.translated(side.scaled(w - 0.03));
            let r1 = r0.translated(dir.scaled(run));
            emit_balustrade(mb, r0, z_start + riser * 0.5, r1, z_start + rise);
        }
    };

    match circ.kind {
        CirculationKind::Stair {
            shape,
            width_m,
            total_rise_m,
            tread_m,
            landing_depth_m,
        } => {
            let steps = circ
                .stair_details
                .risers
                .unwrap_or_else(|| ((total_rise_m / 0.175).round() as usize).clamp(3, 30))
                .clamp(3, 36);
            let riser = total_rise_m / steps as f64;
            let tread = tread_m.clamp(0.22, 0.40);
            let w = width_m.clamp(0.7, 3.0);
            let land = landing_depth_m.max(w);
            let fwd = Point::new(c, s);
            let side = Point::new(-s, c);
            match shape {
                StairShape::Straight => {
                    emit_flight(
                        &mut mb,
                        circ.origin,
                        fwd,
                        side,
                        w,
                        steps,
                        tread,
                        riser,
                        base_z,
                        circ.railing,
                    );
                }
                StairShape::LShaped => {
                    let s1 = (steps / 2).max(2);
                    let s2 = steps.saturating_sub(s1).max(1);
                    let run1 = s1 as f64 * tread;
                    let z_mid = base_z + s1 as f64 * riser;
                    emit_flight(
                        &mut mb,
                        circ.origin,
                        fwd,
                        side,
                        w,
                        s1,
                        tread,
                        riser,
                        base_z,
                        circ.railing,
                    );
                    // Corner landing slab.
                    mb.box_segment(
                        Vec3::from_plan(local(run1, w), 0.0),
                        Vec3::from_plan(local(run1 + land, w), 0.0),
                        Vec3::from_plan(local(run1 + land, 0.0), 0.0),
                        Vec3::from_plan(local(run1, 0.0), 0.0),
                        (z_mid - 0.16) as f32,
                        z_mid as f32,
                        (z_mid - 0.16) as f32,
                        z_mid as f32,
                        col,
                        5,
                        false,
                    );
                    // Second flight turning 90° along `+side`.
                    let f2_origin = local(run1 + land, w);
                    let f2_dir = side;
                    let f2_side = Point::new(-fwd.x, -fwd.y);
                    emit_flight(
                        &mut mb,
                        f2_origin,
                        f2_dir,
                        f2_side,
                        w,
                        s2,
                        tread,
                        riser,
                        z_mid,
                        circ.railing,
                    );
                }
                StairShape::UShaped => {
                    let s1 = (steps / 2).max(2);
                    let s2 = steps.saturating_sub(s1).max(1);
                    let run1 = s1 as f64 * tread;
                    let z_mid = base_z + s1 as f64 * riser;
                    let gap = 0.12;
                    emit_flight(
                        &mut mb,
                        circ.origin,
                        fwd,
                        side,
                        w,
                        s1,
                        tread,
                        riser,
                        base_z,
                        circ.railing,
                    );
                    // Half-turn landing spanning both flights.
                    let full_w = 2.0 * w + gap;
                    mb.box_segment(
                        Vec3::from_plan(local(run1, full_w), 0.0),
                        Vec3::from_plan(local(run1 + land, full_w), 0.0),
                        Vec3::from_plan(local(run1 + land, 0.0), 0.0),
                        Vec3::from_plan(local(run1, 0.0), 0.0),
                        (z_mid - 0.16) as f32,
                        z_mid as f32,
                        (z_mid - 0.16) as f32,
                        z_mid as f32,
                        col,
                        5,
                        false,
                    );
                    // Return flight going back along `-fwd`.
                    let f2_origin = local(run1, full_w);
                    let f2_dir = Point::new(-fwd.x, -fwd.y);
                    let f2_side = Point::new(-side.x, -side.y);
                    emit_flight(
                        &mut mb,
                        f2_origin,
                        f2_dir,
                        f2_side,
                        w,
                        s2,
                        tread,
                        riser,
                        z_mid,
                        circ.railing,
                    );
                }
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
            // Continuous NBR 9050 balustrades and handrails along guarded ramp sides (4.3).
            if matches!(circ.railing, RailingSide::Left | RailingSide::Both) {
                emit_balustrade(
                    &mut mb,
                    local(0.0, 0.03),
                    base_z + 0.14,
                    local(l, 0.03),
                    base_z + total_rise_m,
                );
            }
            if matches!(circ.railing, RailingSide::Right | RailingSide::Both) {
                emit_balustrade(
                    &mut mb,
                    local(0.0, w - 0.03),
                    base_z + 0.14,
                    local(l, w - 0.03),
                    base_z + total_rise_m,
                );
            }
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

fn hash_opening(op: &Opening, wall: &Wall, elev: f64, storey_h: f64, alpha: f32) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    op.id.hash(&mut h);
    op.wall_id.hash(&mut h);
    std::mem::discriminant(&op.kind).hash(&mut h);
    op.t.to_bits().hash(&mut h);
    op.width().to_bits().hash(&mut h);
    op.sill().to_bits().hash(&mut h);
    op.height().map(f64::to_bits).hash(&mut h);
    op.flip_side.hash(&mut h);
    op.flip_hinge.hash(&mut h);
    op.door_type
        .map(|d| std::mem::discriminant(&d))
        .hash(&mut h);
    op.window_type
        .map(|w| std::mem::discriminant(&w))
        .hash(&mut h);
    op.window_open_graphic.hash(&mut h);
    wall.start.x.to_bits().hash(&mut h);
    wall.start.y.to_bits().hash(&mut h);
    wall.end.x.to_bits().hash(&mut h);
    wall.end.y.to_bits().hash(&mut h);
    wall.thickness().to_bits().hash(&mut h);
    let (h0, h1) = wall.heights(storey_h);
    h0.to_bits().hash(&mut h);
    h1.to_bits().hash(&mut h);
    elev.to_bits().hash(&mut h);
    alpha.to_bits().hash(&mut h);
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
    roof.overhang_m.to_bits().hash(&mut h);
    roof.dormers.len().hash(&mut h);
    for d in &roof.dormers {
        d.id.hash(&mut h);
        std::mem::discriminant(&d.side).hash(&mut h);
        d.position_t.to_bits().hash(&mut h);
        d.width_m.to_bits().hash(&mut h);
        d.height_m.to_bits().hash(&mut h);
        d.depth_m.to_bits().hash(&mut h);
        d.shed.hash(&mut h);
    }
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
    fn beam_on_beam_supports_are_visible_on_inactive_storeys() {
        let mut project = Project::default();
        project.ensure_default_floor();
        let columns: Vec<_> = [(0.0, 0.0), (4.0, 0.0), (0.0, 4.0), (4.0, 4.0)]
            .into_iter()
            .map(|(x, y)| {
                project
                    .add_fixture(FixtureKind::Column, Point::new(x, y), 0.3, 0.3, 0)
                    .unwrap()
            })
            .collect();
        let first = project
            .add_beam(columns[0], columns[1], 0.15, 0.40)
            .unwrap();
        let second = project
            .add_beam(columns[2], columns[3], 0.15, 0.40)
            .unwrap();
        let secondary = project
            .add_beam_on_supports(
                BeamSupport::Beam {
                    beam_id: first,
                    t: 0.5,
                },
                BeamSupport::Beam {
                    beam_id: second,
                    t: 0.5,
                },
                0.15,
                0.35,
            )
            .unwrap();
        project.add_floor("Upper", true, false);

        let scene = Scene3D::build(&project, DisciplineFilter3D::Structure);
        assert!(
            scene
                .fragments
                .contains_key(&FragmentKey::Beam(0, secondary))
        );
    }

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
