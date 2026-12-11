use super::points::{PointKind, plumbing_points};
use super::*;
use crate::domain::fixtures::FixtureKind;
use crate::domain::geometry::Point;
use crate::domain::model::Project;

/// A bathroom and a kitchen on a 10 × 20 m lot.
pub(super) fn house() -> Project {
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
        (FixtureKind::Stove, Point::new(7.3, 6.4)),
    ] {
        let (w, d) = kind.default_size();
        project.add_fixture(kind, at, w, d, 0).unwrap();
    }
    project
}

#[test]
fn every_fixture_gets_its_points_and_the_schedule_adds_them_up() {
    let project = house();
    let points = plumbing_points(&project);
    assert_eq!(points.count(PointKind::Cold), 4);
    assert_eq!(points.count(PointKind::Drain), 4);
    assert_eq!(points.count(PointKind::Gas), 1);
    // Electric showers: no hot water.
    assert_eq!(points.count(PointKind::Hot), 0);
    assert_eq!(points.schedule.len(), 5);
    // Toilet 6 + washbasin 1 + shower 2 + sink 3 drainage units.
    assert!((points.total_uhc - 12.0).abs() < 1e-9);
    let toilet = points
        .points
        .iter()
        .find(|p| p.fixture == FixtureKind::Toilet && p.kind == PointKind::Drain)
        .unwrap();
    assert!((toilet.diameter_mm - 100.0).abs() < 1e-9);
    assert_eq!(toilet.room.as_deref(), Some("Banheiro"));
}

#[test]
fn a_gas_or_solar_heater_brings_hot_water_to_the_taps() {
    let mut project = house();
    project.plumbing.heater = Heater::Solar;
    let points = plumbing_points(&project);
    // Washbasin, shower and sink.
    assert_eq!(points.count(PointKind::Hot), 3);
}

#[test]
fn a_tank_just_over_the_slab_leaves_the_shower_weak_and_says_how_high_to_go() {
    use super::cold_water::cold_water;
    use super::network::Pressure;
    let project = house();
    let cold = cold_water(&project).unwrap();
    // No bedroom: two people, 150 L each, one day.
    assert_eq!(cold.residents, 2);
    assert!((cold.daily_l - 300.0).abs() < 1e-9);
    assert!((cold.tank_l - 310.0).abs() < 1e-9);
    // Walls of 2.80 m and a base of 0.20 m: 0.90 m over the shower head.
    assert!((cold.tank_base_m - 3.0).abs() < 1e-9);
    let shower = cold
        .network
        .outlets
        .iter()
        .find(|o| o.fixture == FixtureKind::Shower)
        .unwrap();
    assert_eq!(shower.state, Pressure::Low);
    assert!(cold.needed_base_m > 3.0);
    let toilet = cold
        .network
        .outlets
        .iter()
        .find(|o| o.fixture == FixtureKind::Toilet)
        .unwrap();
    assert_eq!(toilet.state, Pressure::Good);
    assert!(cold.warnings.iter().any(|w| w.contains("Suba a base")));

    let mut raised = house();
    raised.plumbing.tank_base_m = Some(cold.comfort_base_m + 0.05);
    let cold = cold_water(&raised).unwrap();
    assert!(
        cold.network
            .outlets
            .iter()
            .all(|o| o.state == Pressure::Good)
    );
}

#[test]
fn a_tank_heavier_than_the_structure_expects_is_red() {
    use crate::domain::verdict::{Light, plumbing_verdicts};
    let mut project = house();
    project.plumbing.residents = Some(6);
    project
        .add_fixture(FixtureKind::WaterTank, Point::new(3.0, 7.0), 1.2, 1.2, 0)
        .unwrap();
    let tank = project.fixtures.last_mut().unwrap();
    tank.structural_load_kn = Some(5.0);
    let verdicts = plumbing_verdicts(&project);
    let weight = verdicts
        .iter()
        .find(|v| v.element == "Caixa-d'água")
        .unwrap();
    assert_eq!(weight.light(), Light::Red);
    // Pressure problems are yellow, never red.
    assert!(
        verdicts
            .iter()
            .filter(|v| v.element.starts_with("Água fria"))
            .all(|v| v.light() != Light::Red)
    );
}

#[test]
fn several_tanks_share_the_reserve_by_what_each_checked_load_holds() {
    use super::cold_water::tank_fitting_load_l;
    use crate::domain::verdict::{Light, plumbing_verdicts};
    // A 500 L tank full weighs 5.9 kN; a 1000 L one 10.81 kN.
    assert!((tank_fitting_load_l(6.0) - 500.0).abs() < 1e-9);
    assert!((tank_fitting_load_l(10.0) - 750.0).abs() < 1e-9);
    assert!((tank_fitting_load_l(10.81) - 1000.0).abs() < 1e-9);

    let mut project = house();
    // Eight people, 150 L each, one day: 1200 L of reserve.
    project.plumbing.residents = Some(8);
    for (at, load) in [(Point::new(3.0, 7.0), 6.0), (Point::new(6.0, 7.0), 6.0)] {
        project
            .add_fixture(FixtureKind::WaterTank, at, 1.2, 1.2, 0)
            .unwrap();
        project.fixtures.last_mut().unwrap().structural_load_kn = Some(load);
    }
    let weight = |project: &Project| {
        plumbing_verdicts(project)
            .into_iter()
            .find(|v| v.element == "Caixa-d'água")
            .unwrap()
    };
    // Two 500 L tanks keep 1000 L: short of 1200 L.
    assert_eq!(weight(&project).light(), Light::Red);
    project
        .add_fixture(FixtureKind::WaterTank, Point::new(4.5, 7.0), 1.2, 1.2, 0)
        .unwrap();
    project.fixtures.last_mut().unwrap().structural_load_kn = Some(10.0);
    // 500 + 500 + 750 = 1750 L ≥ 1200 L.
    let shared = weight(&project);
    assert_eq!(shared.light(), Light::Green);
    assert!(shared.checks[0].simple.contains("dividem a reserva"));
}

#[test]
fn t39_colebrook_hot_water_skeleton_roof_storm_2_3_full_hydrant_it22_and_topology() {
    use super::cold_water::cold_water;
    use super::hot_water::hot_water;
    use super::hydrant::{flow_velocity_m_s, hazen_williams_j, hydrant_design};
    use super::rainwater::rainwater;
    use super::sewage::sewage;
    use super::topology::{sync_plumbing_runs, validate_plumbing_runs};
    use crate::domain::roof::skeleton::SkeletonRoof;
    use crate::domain::view3d::{DisciplineFilter3D, FragmentKey, Scene3D};

    let mut project = house();
    project.plumbing.heater = super::Heater::Solar;
    project.plumbing.fire_enabled = true;
    project.plumbing.fire_occupation_col = Some(2);
    project.plumbing.fire_pipe_material = Some("steel-wet".to_owned());
    project
        .add_skeleton_roof(SkeletonRoof::new(vec![
            Point::new(0.0, 0.0),
            Point::new(8.0, 0.0),
            Point::new(8.0, 6.0),
            Point::new(0.0, 6.0),
        ]))
        .unwrap();

    // 1. Cold & Hot water (Colebrook Darcy-Weisbach) + reservoir split.
    let cold = cold_water(&project).unwrap();
    assert!(cold.tank_l >= 250.0);
    assert!(cold.compartments >= 1);
    let hot = hot_water(&project).unwrap();
    assert!(hot.network.is_some());

    // 2. Sewage NBR 8160 Tabela 1, 2, 6, 7.
    let sew = sewage(&project).unwrap();
    assert!(sew.stack_dn >= 50.0);
    assert!(sew.vent_stack_dn >= 40.0);

    // 3. Rainwater from SkeletonRoof + horizontal collector at <= 2/3 full.
    let rain = rainwater(&project).unwrap();
    assert!(!rain.flat_slab);
    assert!(!rain.gutters.is_empty());
    assert!(rain.horizontal_drain_mm >= 75.0);
    assert!(rain.horizontal_fill_ratio <= (2.0 / 3.0) + 1e-6);

    // 4. Fire Hydrants CBPMESP IT-22.
    let fire = hydrant_design(&project).unwrap();
    assert!(fire.reserve_m3 >= 5.0);
    assert!(fire.speed_ok);
    assert!(fire.nozzle_head_ok);
    assert!(hazen_williams_j(200.0, 120.0, 65.0) > 0.0);
    assert!(flow_velocity_m_s(200.0, 65.0) < 5.0);

    // 5. Connected 3D runs + topology validator + 3D view + IT-22 PDF sheet.
    let n_runs = sync_plumbing_runs(&mut project);
    assert!(n_runs > 4);
    let topo = validate_plumbing_runs(&project);
    assert_eq!(topo.slope_violations, 0);
    let scene = Scene3D::build(&project, DisciplineFilter3D::Plumbing);
    assert!(scene.fragments.contains_key(&FragmentKey::PlumbingNetwork));
    let pages = crate::io::construction::plumbing::plumbing_pages(&project);
    assert_eq!(
        pages.len(),
        6,
        "active fire hydrants add the 6th IT-22 sheet"
    );
}

#[test]
fn bedrooms_on_another_floor_count_for_the_residents() {
    let mut project = house();
    project.ensure_default_floor();
    project.add_floor("Superior", true, false);
    for (x, name) in [(1.0, "Quarto 1"), (5.5, "Suíte")] {
        project
            .add_room(Point::new(x, 6.0), Point::new(x + 3.0, 9.0), name)
            .unwrap();
    }
    assert_eq!(cold_water::bedroom_count(&project), 2);
    // Back on the ground floor, with the kitchen and the bathroom, the
    // bedrooms upstairs still size the tanks.
    let ground = project.floors.levels[0].id;
    project.switch_floor(ground).unwrap();
    assert_eq!(cold_water::bedroom_count(&project), 2);
}

#[test]
fn the_hydrant_report_states_the_jets_it_counted_and_checks_those_required() {
    use super::hydrant::hydrant_design;
    let mut project = house();
    project.plumbing.fire_enabled = true;
    project.plumbing.hydrants = vec![Point::new(2.0, 6.0)];
    let verdict = |project: &Project| {
        crate::domain::verdict::plumbing_verdicts(project)
            .into_iter()
            .find(|v| v.element.contains("Hidrantes"))
            .unwrap()
    };

    // One hydrant: the flow is one jet's, and the notes say so; they used
    // to say two whatever was worked out.
    let one = hydrant_design(&project).unwrap();
    assert_eq!((one.jets, one.hydrant_count), (1, 1));
    assert!(one.required_jets >= 2);
    let notes = one.notes.join(" ");
    assert!(
        notes.contains("1 jato") && !notes.contains("2 jatos"),
        "{notes}"
    );
    // ... and a separate check says the rule's jets are missing.
    let jets = |project: &Project| {
        verdict(project)
            .checks
            .into_iter()
            .find(|c| c.name.contains("Jatos"))
            .unwrap()
    };
    assert_eq!(jets(&project).light, crate::domain::verdict::Light::Red);

    // Two hydrants: two jets, and the check passes.
    project.plumbing.hydrants.push(Point::new(8.0, 9.0));
    let two = hydrant_design(&project).unwrap();
    assert_eq!((two.jets, two.hydrant_count), (2, 2));
    assert!(two.notes.join(" ").contains("2 jatos"));
    assert!(two.design_flow_l_min > one.design_flow_l_min);
    assert_ne!(jets(&project).light, crate::domain::verdict::Light::Red);
}

#[test]
fn the_hydrant_pressure_check_weighs_what_reaches_the_nozzles() {
    use super::equipment::{EquipmentKind, PlumbingEquipment, SystemClass};
    use super::hydrant::hydrant_design;
    use crate::domain::verdict::Light;
    let mut project = house();
    project.plumbing.fire_enabled = true;
    project.plumbing.hydrants = vec![Point::new(2.0, 6.0), Point::new(8.0, 9.0)];
    project.plumbing.tank_base_m = Some(3.0);
    let pressure = |project: &Project| {
        crate::domain::verdict::plumbing_verdicts(project)
            .into_iter()
            .find(|v| v.element.contains("Hidrantes"))
            .unwrap()
            .checks
            .into_iter()
            .find(|c| c.name.contains("Pressão"))
            .unwrap()
    };
    let pump = |head: f64, flow: Option<f64>| PlumbingEquipment {
        id: 900,
        kind: EquipmentKind::FirePump,
        at: Point::new(1.0, 1.0),
        z_m: 0.0,
        system: SystemClass::Fire,
        dn_mm: None,
        volume_l: None,
        height_m: None,
        flow_l_s: flow,
        head_m: Some(head),
        label: "BI-1".to_owned(),
    };

    // A reserve 3 m up gives a few mca at the nozzles, far below the
    // minimum: the check used to be green whatever the reserve.
    let gravity = hydrant_design(&project).unwrap();
    assert!(!gravity.pressure_ok);
    assert!(gravity.worst_available_mca < gravity.nozzle_head_mca);
    assert_eq!(pressure(&project).light, Light::Red);
    assert!(
        gravity
            .warnings
            .iter()
            .any(|w| w.contains("requer bomba de incêndio")),
        "{:?}",
        gravity.warnings
    );

    // A fire pump that covers the flow brings every nozzle into the range.
    let head = gravity.nozzle_head_mca + 5.0;
    project.plumbing.equipment = vec![pump(head, None)];
    let pumped = hydrant_design(&project).unwrap();
    assert_eq!(pumped.pump_head_mca, Some(head));
    assert!(pumped.pressure_ok, "{pumped:?}");
    assert_ne!(pressure(&project).light, Light::Red);

    // One whose rated flow falls short does not count.
    project.plumbing.equipment = vec![pump(head, Some(0.1))];
    let short = hydrant_design(&project).unwrap();
    assert_eq!(short.pump_head_mca, None);
    assert!(!short.pressure_ok);

    // Too much pressure at the best nozzle is caught too.
    project.plumbing.equipment = vec![pump(gravity.max_nozzle_head_limit + 20.0, None)];
    let strong = hydrant_design(&project).unwrap();
    assert!(!strong.pressure_ok && strong.best_available_mca > strong.max_nozzle_head_limit);
    assert_eq!(pressure(&project).light, Light::Red);
}
