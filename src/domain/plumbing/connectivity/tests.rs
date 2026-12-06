use super::*;
use crate::domain::fixtures::FixtureKind;
use crate::domain::plumbing::equipment::{PlumbingEquipment, SystemClass};
use crate::domain::runs::Justify;

/// A bathroom and a kitchen on a 10 × 20 m lot (as the plumbing tests).
fn house() -> Project {
    let mut project = Project::default();
    project.set_terrain(Point::new(0.0, 0.0), Point::new(10.0, 20.0));
    project
        .add_room(Point::new(2.0, 6.0), Point::new(4.5, 8.5), "Banheiro")
        .unwrap();
    project
        .add_room(Point::new(4.5, 6.0), Point::new(8.0, 9.0), "Cozinha")
        .unwrap();
    for (kind, at) in [
        (FixtureKind::Toilet, Point::new(2.5, 6.5)),
        (FixtureKind::Washbasin, Point::new(3.4, 6.4)),
        (FixtureKind::Shower, Point::new(4.0, 8.0)),
        (FixtureKind::KitchenSink, Point::new(6.0, 6.4)),
    ] {
        let (w, d) = kind.default_size();
        project.add_fixture(kind, at, w, d, 0).unwrap();
    }
    project
}

fn pipe(
    project: &mut Project,
    system: &str,
    dn: f64,
    a: (f64, f64, f64),
    b: (f64, f64, f64),
) -> u64 {
    let mut params = BTreeMap::new();
    params.insert("dn_mm".to_owned(), serde_json::json!(dn));
    project
        .add_run(Run {
            id: 0,
            kind: RunKind::Pipe,
            type_name: String::new(),
            start: Point::new(a.0, a.1),
            end: Point::new(b.0, b.1),
            offset_m: a.2,
            end_offset_m: Some(b.2),
            justify: Justify::Centre,
            join: true,
            system: system.to_owned(),
            layer_id: None,
            params,
        })
        .unwrap()
}

fn equipment(
    project: &mut Project,
    kind: EquipmentKind,
    at: (f64, f64),
    z: f64,
    volume: Option<f64>,
) -> u64 {
    project
        .add_plumbing_equipment(PlumbingEquipment {
            id: 0,
            kind,
            at: Point::new(at.0, at.1),
            z_m: z,
            system: kind.default_system(),
            dn_mm: None,
            volume_l: volume,
            height_m: None,
            flow_l_s: None,
            head_m: None,
            label: String::new(),
        })
        .unwrap()
}

#[test]
fn a_fed_network_with_turns_gets_its_elbows_and_reports_its_open_end() {
    let mut project = Project::default();
    equipment(
        &mut project,
        EquipmentKind::UpperTank,
        (0.0, 0.0),
        3.0,
        Some(1000.0),
    );
    pipe(
        &mut project,
        "Água fria",
        25.0,
        (0.0, 0.0, 3.0),
        (4.0, 0.0, 3.0),
    );
    pipe(
        &mut project,
        "Água fria",
        25.0,
        (4.0, 0.0, 3.0),
        (4.0, 3.0, 3.0),
    );
    pipe(
        &mut project,
        "Água fria",
        25.0,
        (4.0, 3.0, 3.0),
        (4.0, 3.0, 1.0),
    );
    let a = network_analysis(&project);
    assert!(!a.preview);
    assert_eq!(a.components.len(), 1);
    assert!(a.components[0].has_source);
    let elbows = a
        .fittings
        .iter()
        .filter(|f| f.kind == FittingKind::Elbow90)
        .count();
    assert_eq!(elbows, 2, "{:?}", a.fittings);
    assert_eq!(a.count(IssueKind::OpenEnd), 1);
    assert_eq!(a.count(IssueKind::NoSource), 0);
    let open = a
        .issues
        .iter()
        .find(|i| i.kind == IssueKind::OpenEnd)
        .unwrap();
    assert_eq!(open.severity, TopologySeverity::Error);
    assert!((a.total_length_m - 9.0).abs() < 1e-9);
}

#[test]
fn a_pipe_ending_on_another_is_joined_by_a_tee_and_flagged() {
    let mut project = Project::default();
    equipment(
        &mut project,
        EquipmentKind::UpperTank,
        (0.0, 0.0),
        3.0,
        Some(1000.0),
    );
    let host = pipe(
        &mut project,
        "Água fria",
        32.0,
        (0.0, 0.0, 3.0),
        (6.0, 0.0, 3.0),
    );
    let branch = pipe(
        &mut project,
        "Água fria",
        25.0,
        (2.0, 0.0, 3.0),
        (2.0, 2.0, 3.0),
    );
    let a = network_analysis(&project);
    assert_eq!(a.components.len(), 1, "the branch joins the host's network");
    let join = a
        .issues
        .iter()
        .find(|i| i.kind == IssueKind::MidRunJoin)
        .unwrap();
    assert_eq!(join.run_id, Some(branch));
    assert!(join.message.contains(&format!("#{host}")));
    let tee = a
        .fittings
        .iter()
        .find(|f| f.kind == FittingKind::Tee)
        .unwrap();
    assert_eq!((tee.dn_mm, tee.branch_dn_mm), (32.0, Some(25.0)));
}

#[test]
fn sewage_touching_drinking_water_is_a_cross_connection() {
    let mut project = Project::default();
    equipment(
        &mut project,
        EquipmentKind::UpperTank,
        (0.0, 0.0),
        3.0,
        Some(1000.0),
    );
    pipe(
        &mut project,
        "Água fria",
        25.0,
        (0.0, 0.0, 3.0),
        (3.0, 0.0, 3.0),
    );
    pipe(
        &mut project,
        "Esgoto",
        100.0,
        (3.0, 0.0, 3.0),
        (6.0, 0.0, 2.9),
    );
    let a = network_analysis(&project);
    let cross = a
        .issues
        .iter()
        .find(|i| i.kind == IssueKind::CrossConnection)
        .unwrap();
    assert_eq!(cross.severity, TopologySeverity::Error);
    assert_eq!(a.components.len(), 2, "the systems stay apart");
}

#[test]
fn sewage_never_shrinks_downstream_and_never_runs_uphill_or_flat() {
    let mut project = Project::default();
    equipment(
        &mut project,
        EquipmentKind::InspectionBox,
        (10.0, 0.0),
        -0.40,
        None,
    );
    pipe(
        &mut project,
        "Esgoto",
        100.0,
        (0.0, 0.0, -0.20),
        (5.0, 0.0, -0.30),
    );
    pipe(
        &mut project,
        "Esgoto",
        75.0,
        (5.0, 0.0, -0.30),
        (10.0, 0.0, -0.40),
    );
    let a = network_analysis(&project);
    assert!(a.components[0].has_outfall);
    let reduction = a
        .issues
        .iter()
        .find(|i| i.kind == IssueKind::DownstreamReduction)
        .unwrap();
    assert!(reduction.message.contains("DN 100") && reduction.message.contains("DN 75"));
    assert_eq!(a.count(IssueKind::LowSlope), 0, "2 % on both");

    // Drawn towards the box but rising: uphill.
    let mut uphill = Project::default();
    equipment(
        &mut uphill,
        EquipmentKind::InspectionBox,
        (5.0, 0.0),
        -0.40,
        None,
    );
    pipe(
        &mut uphill,
        "Esgoto",
        100.0,
        (0.0, 0.0, -0.60),
        (5.0, 0.0, -0.40),
    );
    let a = network_analysis(&uphill);
    assert_eq!(a.count(IssueKind::ReverseSlope), 1);

    // DN 100 at 0,5 %: less than the 1 % of NBR 8160.
    let mut flat = Project::default();
    equipment(
        &mut flat,
        EquipmentKind::InspectionBox,
        (10.0, 0.0),
        -0.40,
        None,
    );
    pipe(
        &mut flat,
        "Esgoto",
        100.0,
        (0.0, 0.0, -0.35),
        (10.0, 0.0, -0.40),
    );
    let a = network_analysis(&flat);
    let low = a
        .issues
        .iter()
        .find(|i| i.kind == IssueKind::LowSlope)
        .unwrap();
    assert_eq!(low.severity, TopologySeverity::Error);
    assert!(low.message.contains("NBR 8160"));
}

#[test]
fn a_water_line_with_nothing_feeding_it_and_a_crowded_node_are_red() {
    let mut project = Project::default();
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0)] {
        pipe(
            &mut project,
            "Água fria",
            25.0,
            (0.0, 0.0, 1.0),
            (dx, dy, 1.0),
        );
    }
    let a = network_analysis(&project);
    assert_eq!(a.count(IssueKind::NoSource), 1);
    assert_eq!(a.count(IssueKind::CrowdedNode), 1);
    assert_eq!(a.count(IssueKind::OpenEnd), 5);
    assert!(a.errors() >= 7);
}

#[test]
fn forchheimer_power_and_motor_follow_their_formulas() {
    // Q = 1 L/s pumping 6 h a day: D = 1,3·√0,001·(6/24)^¼ = 29,07 mm.
    let d = forchheimer_diameter_m(0.001, 6.0);
    assert!((d * 1000.0 - 29.07).abs() < 0.01, "{d}");
    // 1 L/s at 20 m with η = 50 %: 0,392 kW → 0,64 cv with 20 % → 0,75 cv.
    let p = pump_power_kw(1.0, 20.0, 0.5);
    assert!((p - 0.3923).abs() < 1e-3, "{p}");
    assert_eq!(motor_for(p), Some(0.75));
}

#[test]
fn a_supply_pump_lifts_from_the_cistern_and_asks_for_its_valves() {
    let mut project = Project::default();
    let lower = equipment(
        &mut project,
        EquipmentKind::LowerTank,
        (0.0, 0.0),
        -1.5,
        Some(3000.0),
    );
    let upper = equipment(
        &mut project,
        EquipmentKind::UpperTank,
        (1.0, 4.0),
        3.2,
        Some(1000.0),
    );
    let pump = project
        .add_plumbing_equipment(PlumbingEquipment {
            id: 0,
            kind: EquipmentKind::SupplyPump,
            at: Point::new(1.0, 0.0),
            z_m: 0.2,
            system: SystemClass::Cold,
            dn_mm: None,
            volume_l: None,
            height_m: None,
            flow_l_s: Some(0.5),
            head_m: Some(12.0),
            label: "B1".to_owned(),
        })
        .unwrap();
    pipe(
        &mut project,
        "Água fria",
        32.0,
        (0.0, 0.0, -1.0),
        (1.0, 0.0, 0.2),
    );
    pipe(
        &mut project,
        "Água fria",
        25.0,
        (1.0, 0.0, 0.2),
        (1.0, 4.0, 0.2),
    );
    pipe(
        &mut project,
        "Água fria",
        25.0,
        (1.0, 4.0, 0.2),
        (1.0, 4.0, 3.2),
    );
    let a = network_analysis(&project);
    let check = a.pumps.iter().find(|p| p.equipment_id == pump).unwrap();
    // Top of the 1 000 L upper tank (1 m tall) over the cistern's bottom.
    let top = 3.2 + 1.0;
    assert!((check.static_head_m - (top + 1.5)).abs() < 1e-9);
    assert!(check.friction_m > 0.0);
    assert!(check.total_head_m > check.static_head_m);
    assert!(check.motor_cv.is_some());
    assert_eq!(check.pipe_dn_mm, Some(32.0));
    // The catalogue head (12 m) covers the 5,7 m + losses.
    assert!(check.utilisation.unwrap() < 1.0);
    for kind in [
        IssueKind::PumpWithoutCheckValve,
        IssueKind::PumpWithoutGateValve,
        IssueKind::PumpWithoutReserve,
        IssueKind::TankWithoutValve,
    ] {
        assert!(a.count(kind) >= 1, "{kind:?}");
    }
    assert_eq!(a.count(IssueKind::LowerTankWithoutPump), 0);
    assert_eq!(a.count(IssueKind::PumpFromMains), 0);
    let reservoir = a.reservoir.as_ref().unwrap();
    assert!((reservoir.provided_l - 4000.0).abs() < 1e-9);
    assert!(reservoir.has_supply_pump);

    // With its valves the pump and the tanks are complete.
    let cv = equipment(
        &mut project,
        EquipmentKind::CheckValve,
        (1.0, 1.0),
        0.2,
        None,
    );
    let gv = equipment(
        &mut project,
        EquipmentKind::GateValve,
        (1.0, 2.0),
        0.2,
        None,
    );
    equipment(
        &mut project,
        EquipmentKind::GateValve,
        (0.5, 0.0),
        -0.4,
        None,
    );
    equipment(
        &mut project,
        EquipmentKind::GateValve,
        (1.0, 4.0),
        3.0,
        None,
    );
    let a = network_analysis(&project);
    let check = a.pumps.iter().find(|p| p.equipment_id == pump).unwrap();
    assert!(check.has_check_valve && check.has_gate_valve);
    assert_eq!(a.count(IssueKind::PumpWithoutCheckValve), 0);
    assert_eq!(a.count(IssueKind::TankWithoutValve), 0);
    assert!(a.components[0].equipment.contains(&cv));
    assert!(a.components[0].equipment.contains(&gv));
    assert!(a.components[0].equipment.contains(&lower));
    assert!(a.components[0].equipment.contains(&upper));

    // A catalogue that falls short is red.
    project
        .edit_plumbing_equipment(
            pump,
            crate::domain::plumbing::equipment::EquipmentEdit {
                head_m: Some(Some(3.0)),
                ..Default::default()
            },
        )
        .unwrap();
    let a = network_analysis(&project);
    assert_eq!(a.count(IssueKind::PumpUndersized), 1);
}

#[test]
fn a_cistern_without_a_pump_or_a_tank_too_small_is_red() {
    let mut project = house();
    let reserve = cold_water(&project).unwrap().reserve_l;
    equipment(
        &mut project,
        EquipmentKind::LowerTank,
        (0.0, 0.0),
        -1.5,
        Some(100.0),
    );
    let a = network_analysis(&project);
    assert_eq!(a.count(IssueKind::LowerTankWithoutPump), 1);
    let r = a.reservoir.as_ref().unwrap();
    assert!((r.drinking_required_l - reserve).abs() < 1e-9);
    assert!(r.utilisation > 1.0);
    assert_eq!(a.count(IssueKind::ReservoirShort), 1);
}

#[test]
fn trazos_own_network_is_connected_from_source_to_every_point() {
    let mut project = house();
    project.plumbing.heater = crate::domain::plumbing::Heater::Gas;
    project.plumbing.heater_at = Some(Point::new(7.5, 8.5));
    project.plumbing.fire_enabled = true;
    project.plumbing.fire_occupation_col = Some(2);
    let a = network_analysis(&project);
    assert!(a.preview);
    let blocking: Vec<&NetworkIssue> = a
        .issues
        .iter()
        .filter(|i| {
            matches!(
                i.kind,
                IssueKind::OpenEnd
                    | IssueKind::NoSource
                    | IssueKind::NoOutfall
                    | IssueKind::CrossConnection
                    | IssueKind::ReverseSlope
                    | IssueKind::LowSlope
                    | IssueKind::DownstreamReduction
                    | IssueKind::MidRunJoin
            )
        })
        .collect();
    assert!(blocking.is_empty(), "{blocking:#?}");
    for system in [
        SystemClass::Cold,
        SystemClass::Hot,
        SystemClass::Sewage,
        SystemClass::Fire,
    ] {
        assert!(
            a.components.iter().any(|c| c.system == system),
            "{system:?} network"
        );
    }
    assert!(!a.fittings.is_empty());
    // Baking the network keeps it connected.
    crate::domain::plumbing::topology::sync_plumbing_runs(&mut project);
    let baked = network_analysis(&project);
    assert!(!baked.preview);
    assert_eq!(baked.pipes.len(), a.pipes.len());
    assert_eq!(baked.count(IssueKind::OpenEnd), 0);
}

#[test]
fn findings_and_fittings_draw_on_the_plan() {
    let mut project = Project::default();
    equipment(
        &mut project,
        EquipmentKind::UpperTank,
        (0.0, 0.0),
        3.0,
        Some(1000.0),
    );
    pipe(
        &mut project,
        "Água fria",
        32.0,
        (0.0, 0.0, 3.0),
        (6.0, 0.0, 3.0),
    );
    pipe(
        &mut project,
        "Água fria",
        25.0,
        (2.0, 0.0, 3.0),
        (2.0, 2.0, 3.0),
    );
    let a = network_analysis(&project);
    let (fittings, issues) = network_marks(&a);
    assert!(!fittings.is_empty());
    assert!(!issues.is_empty());
}

#[test]
fn hostile_runs_do_not_break_the_analysis() {
    let mut project = Project::default();
    // A pipe kilometres long and a degenerate one.
    pipe(
        &mut project,
        "Esgoto",
        100.0,
        (-5000.0, 0.0, 0.0),
        (5000.0, 0.0, -1.0),
    );
    project.runs.push(Run {
        id: 99_999,
        kind: RunKind::Pipe,
        type_name: String::new(),
        start: Point::new(1.0, 1.0),
        end: Point::new(1.0, 1.0),
        offset_m: 0.0,
        end_offset_m: None,
        justify: Justify::Centre,
        join: true,
        system: String::new(),
        layer_id: None,
        params: BTreeMap::new(),
    });
    let a = network_analysis(&project);
    assert_eq!(a.pipes.len(), 1);
}

#[test]
fn the_sample_projects_networks_have_no_false_alarms() {
    use crate::domain::samples::SampleProject;
    for sample in SampleProject::ALL {
        let project = sample.load_embedded();
        let a = network_analysis(&project);
        let report: Vec<String> = a
            .issues
            .iter()
            .map(|i| format!("{:?} {:?}: {}", i.severity, i.kind, i.message))
            .collect();
        println!(
            "{}: {} pipes, {} networks, {} fittings, issues: {report:#?}",
            sample.file_name(),
            a.pipes.len(),
            a.components.len(),
            a.fittings.len()
        );
        assert!(
            !a.issues.iter().any(|i| matches!(
                i.kind,
                IssueKind::OpenEnd
                    | IssueKind::NoSource
                    | IssueKind::NoOutfall
                    | IssueKind::CrossConnection
                    | IssueKind::ReverseSlope
                    | IssueKind::LowSlope
                    | IssueKind::DownstreamReduction
            )),
            "{}: {report:#?}",
            sample.file_name()
        );
    }
}
