//! End-to-end tests for Wood Frame / LSF generation, steel profile NBR 8800 checks,
//! 2D DSM integration, rebar bypass, structural cross-checks, takeoff, and 3D meshes.

use crate::domain::framing::{FramingSpec, Role};
use crate::domain::geometry::Point;
use crate::domain::model::{OpeningKind, Project};
use crate::domain::reinforcement::build_reinforcement_report;
use crate::domain::roof::{Roof, RoofSide, RoofStyle, SkeletonRoof};
use crate::domain::shafts::Shaft;
use crate::domain::steel_profiles::{SteelGrade, SteelMemberSpec};
use crate::domain::structure::SlabKind;
use crate::domain::verdict::{Light, Verdict, safety_summary, structure_verdicts};
use crate::domain::view3d::{DisciplineFilter3D, Scene3D};

#[test]
fn wood_and_lsf_wall_floor_and_roof_framing_generate_complete_cut_plan() {
    let mut project = Project::default();
    project
        .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
        .unwrap();
    let wall_ids: Vec<u64> = project.walls.iter().map(|w| w.id).collect();
    for &wid in &wall_ids {
        project
            .set_wall_framing(wid, Some(FramingSpec::wood_2x4()))
            .unwrap();
    }
    // Add door & window on wall 0 and wall 1.
    project
        .add_opening(wall_ids[0], OpeningKind::Door, 0.5)
        .unwrap();
    project
        .add_opening(wall_ids[1], OpeningKind::Window, 0.5)
        .unwrap();

    // Framed slab with shaft hole.
    project.generate_structure();
    project
        .set_slab_framing(project.rooms[0].id, Some(FramingSpec::wood_floor_2x8()))
        .unwrap();
    project.shafts.push(Shaft {
        id: 901,
        name: "Escada/Shaft".to_owned(),
        outline: vec![
            Point::new(1.5, 1.0),
            Point::new(2.5, 1.0),
            Point::new(2.5, 2.0),
            Point::new(1.5, 2.0),
        ],
        from_floor: Some(0),
        to_floor: None,
    });

    // Framed gable roof + L-shape skeleton roof.
    let mut roof = Roof::new(
        Point::new(0.0, 0.0),
        Point::new(4.0, 3.0),
        RoofSide::North,
        3.8,
        2.8,
    );
    roof.style = RoofStyle::Gable;
    roof.framing = Some(FramingSpec::lsf_140());
    project.add_roof(roof).unwrap();

    let mut sroof = SkeletonRoof::new(vec![
        Point::new(5.0, 0.0),
        Point::new(9.0, 0.0),
        Point::new(9.0, 4.0),
        Point::new(7.0, 4.0),
        Point::new(7.0, 2.0),
        Point::new(5.0, 2.0),
    ]);
    sroof.framing = Some(FramingSpec::wood_2x6());
    project.skeleton_roofs.push(sroof);

    let rep = project.framing_report();
    assert!(!rep.members.is_empty());
    assert!(rep.members.iter().any(|m| m.role == Role::Stud));
    assert!(rep.members.iter().any(|m| m.role == Role::BottomPlate));
    assert!(rep.members.iter().any(|m| m.role == Role::TopPlate));
    assert!(rep.members.iter().any(|m| m.role == Role::Header));
    assert!(rep.members.iter().any(|m| m.role == Role::King));
    assert!(rep.members.iter().any(|m| m.role == Role::Jack));
    assert!(rep.members.iter().any(|m| m.role == Role::Sill));
    assert!(rep.members.iter().any(|m| m.role == Role::Joist));
    assert!(rep.members.iter().any(|m| m.role == Role::Trimmer));
    assert!(rep.members.iter().any(|m| m.role == Role::Rim));
    assert!(rep.members.iter().any(|m| m.role == Role::Rafter));
    assert!(rep.members.iter().any(|m| m.role == Role::Ridge));
    assert!(!rep.cut_plan.bars.is_empty());
    assert!(rep.cut_plan.total_stock_length_m >= rep.cut_plan.total_net_length_m);

    // Masonry takeoff skips framed walls while surfacing Framing 1D cut list.
    let takeoff = project.construction_takeoff();
    assert!(
        takeoff.walls.is_empty(),
        "framed walls should not bill ceramic blocks"
    );
    assert!(!takeoff.framing.cut_rows.is_empty());

    // 3D scene builds Framing + Structure without panics.
    let scene = Scene3D::build(&project, DisciplineFilter3D::Structure);
    assert!(
        scene
            .fragments
            .contains_key(&crate::domain::view3d::FragmentKey::Framing)
    );
}

#[test]
fn steel_profiles_drive_report_frame2d_verdicts_and_skip_rebar() {
    let mut project = Project::default();
    project.set_terrain(Point::new(-2.0, -2.0), Point::new(12.0, 12.0));
    project
        .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Atelier")
        .unwrap();
    for wid in project.walls.iter().map(|w| w.id).collect::<Vec<_>>() {
        project
            .set_wall_framing(wid, Some(FramingSpec::lsf_90()))
            .unwrap();
    }
    project.generate_structure();
    project
        .set_slab(project.rooms[0].id, SlabKind::Solid, Some(0.10))
        .unwrap();

    // Assign Gerdau W & HP steel profiles to beams and columns.
    let beam_ids: Vec<u64> = project.structure.beams.iter().map(|b| b.id).collect();
    let col_ids: Vec<u64> = project.structural_columns().map(|c| c.id).collect();
    for bid in &beam_ids {
        project
            .set_steel_member(
                *bid,
                Some(SteelMemberSpec {
                    profile_name: "W 200x19.3".to_owned(),
                    grade: SteelGrade::A572Gr50,
                    pinned_ends: true,
                    ..Default::default()
                }),
            )
            .unwrap();
    }
    for cid in &col_ids {
        project
            .set_steel_member(
                *cid,
                Some(SteelMemberSpec {
                    profile_name: "HP 200x53.0".to_owned(),
                    grade: SteelGrade::A572Gr50,
                    pinned_ends: false,
                    ..Default::default()
                }),
            )
            .unwrap();
    }

    let report = project.structure_report();
    assert_eq!(report.steel_beams.len(), beam_ids.len());
    assert_eq!(report.steel_columns.len(), col_ids.len());
    assert!(report.steel_beams.iter().all(|b| b.ok()));
    assert!(report.steel_columns.iter().all(|c| c.ok()));

    // Steel beams/columns must NOT emit CA-50 rebar schedules.
    let reinf = build_reinforcement_report(&project, &report);
    assert!(reinf.beams.is_empty(), "steel beams must skip CA-50 rebar");
    assert!(
        reinf.columns.is_empty(),
        "steel columns must skip CA-50 rebar"
    );

    // Verdicts switch from NBR 6118 RC checks to NBR 8800 checks (and stay valid, no false red).
    let verdicts: Vec<Verdict> = structure_verdicts(&project, &report);
    assert!(
        verdicts
            .iter()
            .any(|v| { v.checks.iter().any(|c| c.name.contains("NBR 8800")) })
    );
    // The FLT check reports each beam's own Msd / MRd,FLT, not a fixed indicator.
    let flt: Vec<f64> = verdicts
        .iter()
        .flat_map(|v| &v.checks)
        .filter(|c| c.name == "Flambagem lateral (FLT)")
        .map(|c| c.utilisation)
        .collect();
    assert_eq!(flt.len(), report.steel_beams.len());
    for u in &flt {
        assert!(
            report
                .steel_beams
                .iter()
                .any(|b| b.ltb.as_ref().is_some_and(|l| (l.ratio - u).abs() < 1e-12)),
            "FLT utilisation {u} matches no beam's Msd / MRd,FLT"
        );
    }
    let summary = safety_summary(&project);
    assert_eq!(
        summary.red,
        0,
        "well-sized steel frame on LSF building must have 0 red alerts, got: {:?}",
        verdicts
            .iter()
            .filter(|v| v.checks.iter().any(|c| c.light == Light::Red))
            .collect::<Vec<_>>()
    );

    // Quantities count structural steel kg/m.
    let takeoff = project.construction_takeoff();
    assert!(takeoff.steel_profiles_kg > 500.0);
}
