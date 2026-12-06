//! T-40: power trays and the grouping factor, 3D circuits, edited boards and
//! the connections between equipment.

use std::collections::BTreeMap;

use super::boards::{
    BoardConfig, CircuitEdit, ElectricalDesign, ElectricalLink, LinkKind, RcdGroup,
    board_schedules, link_issues, motor_va, required_reserves,
};
use super::trays::{TrayArrangement, grouping_factor, is_power_tray, power_tray_checks};
use crate::domain::distribution::Supply;
use crate::domain::fixtures::FixtureKind;
use crate::domain::geometry::Point;
use crate::domain::model::Project;
use crate::domain::runs::{Justify, Run, RunKind};

/// A living room with a board and five outlets on five circuits.
fn five_circuits() -> (Project, u64, Vec<u64>) {
    let mut project = Project::default();
    project.set_terrain(Point::new(-1.0, -1.0), Point::new(20.0, 20.0));
    project
        .add_room(Point::new(0.0, 0.0), Point::new(10.0, 4.0), "Sala")
        .unwrap();
    let (w, d) = FixtureKind::Panel.default_size();
    let panel = project
        .add_fixture(FixtureKind::Panel, Point::new(0.5, 0.1), w, d, 0)
        .unwrap();
    let mut outlets = Vec::new();
    for i in 0..5u32 {
        let (w, d) = FixtureKind::OutletLow.default_size();
        let id = project
            .add_fixture(
                FixtureKind::OutletLow,
                Point::new(2.0 + f64::from(i) * 1.5, 3.9),
                w,
                d,
                0,
            )
            .unwrap();
        // 1 500 VA at 127 V = 11,8 A: a 16 A breaker on 2,5 mm².
        project
            .update_electrical(id, Some(Some(i + 1)), Some(1500.0), None)
            .unwrap();
        outlets.push(id);
    }
    (project, panel, outlets)
}

fn tray(project: &mut Project, system: &str, circuits: Option<&[u32]>) -> u64 {
    let mut params = BTreeMap::new();
    if let Some(list) = circuits {
        params.insert("circuitos".to_owned(), serde_json::json!(list));
    }
    project
        .add_run(Run {
            id: 0,
            kind: RunKind::CableTray,
            type_name: String::new(),
            start: Point::new(0.5, 2.0),
            end: Point::new(9.5, 2.0),
            offset_m: 2.6,
            end_offset_m: None,
            justify: Justify::Centre,
            join: true,
            system: system.to_owned(),
            layer_id: None,
            params,
        })
        .unwrap()
}

#[test]
fn nbr_5410_tabela_42_and_tabela_59() {
    assert_eq!(grouping_factor(1, TrayArrangement::Bunched), 1.0);
    assert_eq!(grouping_factor(2, TrayArrangement::Bunched), 0.80);
    assert_eq!(grouping_factor(5, TrayArrangement::Bunched), 0.60);
    assert_eq!(grouping_factor(9, TrayArrangement::Bunched), 0.50);
    assert_eq!(grouping_factor(10, TrayArrangement::Bunched), 0.45);
    assert_eq!(grouping_factor(16, TrayArrangement::Bunched), 0.41);
    assert_eq!(grouping_factor(30, TrayArrangement::Bunched), 0.38);
    assert_eq!(
        grouping_factor(3, TrayArrangement::SingleLayerPerforated),
        0.82
    );
    assert_eq!(
        grouping_factor(20, TrayArrangement::SingleLayerPerforated),
        0.72
    );
    assert_eq!(grouping_factor(4, TrayArrangement::SingleLayerSolid), 0.75);
    assert_eq!(required_reserves(4), 2);
    assert_eq!(required_reserves(12), 3);
    assert_eq!(required_reserves(30), 4);
    assert_eq!(required_reserves(40), 6);
}

#[test]
fn circuits_run_in_3d_from_the_board_through_their_conduits() {
    let (mut project, panel, outlets) = five_circuits();
    project.generate_conduits().unwrap();
    let paths = project.circuit_paths_3d();
    assert_eq!(paths.len(), 5);
    let tree = project.conduit_tree();
    for path in &paths {
        assert_eq!(path.board_id, panel);
        let route = &path.routes[0];
        assert!(route.along_conduits);
        assert!(outlets.contains(&route.device_id));
        // Starts at the board's height and ends at the outlet's.
        assert!((route.points[0][2] - 1.5).abs() < 1e-9);
        assert!((route.points.last().unwrap()[2] - 0.3).abs() < 1e-9);
        // The 3D route is at least the load schedule's cable length.
        let device = project
            .fixtures
            .iter()
            .find(|f| f.id == route.device_id)
            .unwrap();
        let schedule_length = project.cable_length(&tree, device).unwrap();
        assert!(
            route.length_m + 1e-6 >= schedule_length - 0.5,
            "{} vs {schedule_length}",
            route.length_m
        );
    }
}

#[test]
fn a_power_tray_groups_its_circuits_and_the_schedule_raises_the_wires() {
    let (mut project, _, _) = five_circuits();
    let before = project.load_schedule();
    assert!(before.circuits.iter().all(|r| r.wire_mm2 == Some(2.5)));
    let id = tray(&mut project, "Elétrica (força)", Some(&[1, 2, 3, 4, 5]));
    assert!(is_power_tray(
        project.runs.iter().find(|r| r.id == id).unwrap()
    ));
    let schedule = project.load_schedule();
    // Five circuits bunched: 0,60 × 24 A = 14,4 A < 16 A → 4 mm² (19,2 A).
    for row in &schedule.circuits {
        assert_eq!(row.grouping_factor, Some(0.60));
        assert_eq!(row.wire_mm2, Some(4.0), "circuit {}", row.number);
        assert!(row.wire_by_grouping);
    }
    let checks = power_tray_checks(&project, &schedule);
    assert_eq!(checks.len(), 1);
    let check = &checks[0];
    assert_eq!(check.circuits, vec![1, 2, 3, 4, 5]);
    assert_eq!(check.conductors, 15, "phase, neutral and earth of each");
    assert!(check.fill_percent > 0.0 && check.fill_percent < check.fill_limit_percent);
    assert!(check.unprotected.is_empty());
    assert_eq!(check.raised.len(), 5);
}

#[test]
fn trays_find_their_circuits_along_the_3d_routes_and_data_trays_stay_out() {
    let (mut project, panel, outlets) = five_circuits();
    // The conduit reaches the first outlet and runs along the wall to the others.
    let mut previous = panel;
    for &outlet in &outlets {
        project
            .add_conduit(
                previous,
                outlet,
                crate::domain::conduits::ConduitRun::Ceiling,
            )
            .unwrap();
        previous = outlet;
    }
    // A tray along the ceiling run of the outlets (y = 3,9 m), at the slab.
    let mut params = BTreeMap::new();
    params.insert("arranjo".to_owned(), serde_json::json!("camada_perfurada"));
    project
        .add_run(Run {
            id: 0,
            kind: RunKind::CableTray,
            type_name: String::new(),
            start: Point::new(0.0, 3.9),
            end: Point::new(10.0, 3.9),
            offset_m: project.ceiling_run_z_m(),
            end_offset_m: None,
            justify: Justify::Centre,
            join: true,
            system: "Elétrica".to_owned(),
            layer_id: None,
            params,
        })
        .unwrap();
    let trays = project.power_tray_circuits();
    assert_eq!(trays.len(), 1);
    assert!(!trays[0].assigned);
    // Circuit 1 only crosses the slab to the first outlet; 2 to 5 run along the tray.
    assert_eq!(trays[0].circuits, vec![2, 3, 4, 5], "{:?}", trays[0]);
    assert_eq!(trays[0].factor, 0.77);
    assert_eq!(trays[0].arrangement, TrayArrangement::SingleLayerPerforated);
    // A tray of the data network is no power tray.
    let data = tray(&mut project, "Telecom", None);
    assert!(!is_power_tray(
        project.runs.iter().find(|r| r.id == data).unwrap()
    ));
    assert_eq!(project.power_tray_circuits().len(), 1);
}

#[test]
fn an_edited_board_applies_breakers_phases_and_its_checks() {
    let (mut project, panel, _) = five_circuits();
    project.electrical.supply = Supply::Two;
    // A 25 A breaker takes a 4 mm² wire; circuit 2 pinned to phase B.
    project
        .edit_circuit(CircuitEdit {
            number: 1,
            description: "Tomadas da sala".to_owned(),
            breaker_a: Some(25.0),
            curve: None,
            phases: None,
        })
        .unwrap();
    project
        .edit_circuit(CircuitEdit {
            number: 2,
            phases: Some(vec![1]),
            ..CircuitEdit::default()
        })
        .unwrap();
    // A 10 A breaker on 11,8 A trips.
    project
        .edit_circuit(CircuitEdit {
            number: 3,
            breaker_a: Some(10.0),
            ..CircuitEdit::default()
        })
        .unwrap();
    assert!(
        project
            .edit_circuit(CircuitEdit {
                number: 4,
                breaker_a: Some(17.0),
                ..CircuitEdit::default()
            })
            .is_err(),
        "17 A is no commercial breaker"
    );
    let schedule = project.load_schedule();
    let c1 = schedule.circuits.iter().find(|r| r.number == 1).unwrap();
    assert_eq!((c1.breaker_a, c1.wire_mm2), (Some(25.0), Some(4.0)));
    assert!(c1.breaker_by_board);
    assert_eq!(c1.description.as_deref(), Some("Tomadas da sala"));
    let c2 = schedule.circuits.iter().find(|r| r.number == 2).unwrap();
    assert_eq!(c2.phases, vec![1]);
    // A board too small and without reserves.
    project
        .configure_board(BoardConfig {
            panel_id: panel,
            name: "QDG Sala".to_owned(),
            modules: Some(6),
            reserves: Some(0),
            dps: true,
            rcd_groups: Vec::new(),
        })
        .unwrap();
    let boards = board_schedules(&project, &project.load_schedule());
    assert_eq!(boards.len(), 1);
    let board = &boards[0];
    assert_eq!(board.label, "QDG Sala");
    assert_eq!(board.rows.len(), 5);
    assert_eq!(board.reserves_required, 2);
    let messages: Vec<&str> = board.issues.iter().map(|i| i.message.as_str()).collect();
    assert!(
        messages.iter().any(|m| m.contains("Tabela 59")),
        "{messages:?}"
    );
    assert!(
        messages.iter().any(|m| m.contains("módulos DIN")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("Circuito 3") && m.contains("desarmar"))
    );
    assert!(board.recommended_modules.unwrap() >= board.modules_used);
    // Something that is not a board is refused.
    let outlet = project
        .fixtures
        .iter()
        .find(|f| f.kind == FixtureKind::OutletLow)
        .unwrap()
        .id;
    assert!(
        project
            .configure_board(BoardConfig {
                panel_id: outlet,
                ..BoardConfig::default()
            })
            .is_err()
    );
}

#[test]
fn residual_current_groups_must_cover_wet_circuits_at_30_ma() {
    let mut project = Project::default();
    project.set_terrain(Point::new(-1.0, -1.0), Point::new(20.0, 20.0));
    project
        .add_room(Point::new(0.0, 0.0), Point::new(3.0, 3.0), "Banheiro")
        .unwrap();
    let (w, d) = FixtureKind::Panel.default_size();
    let panel = project
        .add_fixture(FixtureKind::Panel, Point::new(5.0, 5.0), w, d, 0)
        .unwrap();
    let (w, d) = FixtureKind::OutletMid.default_size();
    let outlet = project
        .add_fixture(FixtureKind::OutletMid, Point::new(1.0, 0.1), w, d, 0)
        .unwrap();
    project
        .update_electrical(outlet, Some(Some(1)), Some(600.0), None)
        .unwrap();
    let mut config = BoardConfig {
        panel_id: panel,
        dps: true,
        rcd_groups: vec![RcdGroup {
            name: "DR1".to_owned(),
            rating_a: 40.0,
            sensitivity_ma: 300.0,
            poles: 2,
            circuits: vec![9],
        }],
        ..BoardConfig::default()
    };
    project.configure_board(config.clone()).unwrap();
    let issues = &board_schedules(&project, &project.load_schedule())[0].issues;
    assert!(
        issues
            .iter()
            .any(|i| i.error && i.message.contains("Circuito 1") && i.message.contains("DR"))
    );
    config.rcd_groups[0].circuits = vec![1];
    project.configure_board(config.clone()).unwrap();
    let issues = &board_schedules(&project, &project.load_schedule())[0].issues;
    assert!(
        issues
            .iter()
            .any(|i| i.error && i.message.contains("300 mA"))
    );
    config.rcd_groups[0].sensitivity_ma = 30.0;
    project.configure_board(config).unwrap();
    let issues = &board_schedules(&project, &project.load_schedule())[0].issues;
    assert!(!issues.iter().any(|i| i.error), "{issues:?}");
}

#[test]
fn a_pump_supplied_by_a_circuit_loads_it_with_its_motor() {
    use crate::domain::plumbing::equipment::{EquipmentKind, PlumbingEquipment, SystemClass};
    let (mut project, panel, _) = five_circuits();
    let pump = project
        .add_plumbing_equipment(PlumbingEquipment {
            id: 0,
            kind: EquipmentKind::SupplyPump,
            at: Point::new(9.0, 1.0),
            z_m: 0.2,
            system: SystemClass::Cold,
            dn_mm: None,
            volume_l: None,
            height_m: None,
            flow_l_s: Some(0.5),
            head_m: None,
            label: "B1".to_owned(),
        })
        .unwrap();
    // Without a circuit, the pump is flagged.
    let schedule = project.load_schedule();
    assert!(
        link_issues(&project, &schedule)
            .iter()
            .any(|i| i.message.contains("B1"))
    );
    let link = project
        .add_electrical_link(ElectricalLink {
            id: 0,
            kind: LinkKind::Supply,
            from: panel,
            to: pump,
            circuit: Some(9),
            power_va: Some(900.0),
            label: String::new(),
        })
        .unwrap();
    let schedule = project.load_schedule();
    let c9 = schedule.circuits.iter().find(|r| r.number == 9).unwrap();
    assert_eq!(c9.kind, super::CircuitKind::SpecificOutlet);
    assert!((c9.power_va - 900.0).abs() < 1e-9);
    assert_eq!(c9.equipment, vec!["B1".to_owned()]);
    assert!(link_issues(&project, &schedule).is_empty());
    // A feeder must join two boards; links to missing elements are refused.
    assert!(
        project
            .add_electrical_link(ElectricalLink {
                id: 0,
                kind: LinkKind::Feeder,
                from: panel,
                to: pump,
                circuit: None,
                power_va: None,
                label: String::new(),
            })
            .is_err()
    );
    assert!(
        project
            .add_electrical_link(ElectricalLink {
                id: 0,
                kind: LinkKind::Control,
                from: panel,
                to: 999_999,
                circuit: None,
                power_va: None,
                label: String::new(),
            })
            .is_err()
    );
    assert!(project.remove_electrical_link(link));
    assert!((motor_va(1.0) - 1149.2).abs() < 0.1);
}

#[test]
fn the_electrical_design_survives_a_save_round_trip() {
    let (mut project, panel, _) = five_circuits();
    project
        .configure_board(BoardConfig {
            panel_id: panel,
            name: "QDG".to_owned(),
            modules: Some(24),
            reserves: Some(3),
            dps: true,
            rcd_groups: Vec::new(),
        })
        .unwrap();
    project
        .edit_circuit(CircuitEdit {
            number: 1,
            description: "Sala".to_owned(),
            ..CircuitEdit::default()
        })
        .unwrap();
    let text = serde_json::to_string(&project).unwrap();
    let back: Project = serde_json::from_str(&text).unwrap();
    assert_eq!(back.electrical_design, project.electrical_design);
    let old: ElectricalDesign = serde_json::from_str("{}").unwrap();
    assert!(old.is_default());
}
