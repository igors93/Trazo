//! Architectural circulation, interference and furniture functional clearance
//! verification (ABNT NBR 9050 & residential ergonomics).

use std::collections::HashMap;

use super::{
    collision::{
        PlacementLayer, WALL_INTRUSION_TOL, aabb_of, convex_intersection, convex_intersection_area,
        convex_min_distance, door_swing_polygons, fixture_clearance_obb, fixture_layer,
        fixture_pair_overlap, fixture_wall_overlap,
    },
    fixtures::{Fixture, FixtureKind},
    geometry::{Point, line_intersection},
    model::{OpeningKind, Project},
    openings::DoorType,
};

/// Whether `kind` stands on the floor where people walk. Wall/ceiling
/// electrical points, buried footings/pile caps and roof water tanks do not
/// narrow passages or collide with furniture; floor-standing `TelecomRack`
/// does occupy floor space.
fn occupies_floor(kind: FixtureKind) -> bool {
    matches!(
        fixture_layer(kind),
        PlacementLayer::Floor | PlacementLayer::StructuralInWall
    )
}

/// Columns and timber posts are built into the walls they carry.
fn sits_in_walls(kind: FixtureKind) -> bool {
    fixture_layer(kind) == PlacementLayer::StructuralInWall
}

/// Whether a wall other than `skip_wall` stands between `a` and `b`, so they
/// are on opposite sides of it (in different rooms) and nobody walks between
/// them.
fn wall_between(project: &Project, a: Point, b: Point, skip_wall: Option<u64>) -> bool {
    project
        .walls
        .iter()
        .filter(|wall| Some(wall.id) != skip_wall)
        .any(|wall| {
            line_intersection(a, b, wall.start, wall.end)
                .is_some_and(|(_, t, u)| (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u))
        })
}

/// Two pieces facing the same way with their backs on one line, such as a
/// kitchen run or appliances along a wall: the gap between them is a filler,
/// not a passage.
fn side_by_side(a: Fixture, b: Fixture) -> bool {
    let facing = |f: Fixture| f.to_world(Point::new(0.0, 1.0)).minus(f.center);
    let back = |f: Fixture| f.to_world(Point::new(0.0, -f.depth * 0.5));
    let (fa, fb) = (facing(a), facing(b));
    fa.dot(fb) > 0.99 && back(a).minus(back(b)).dot(fa).abs() < 0.05
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueSeverity {
    Error,
    Warning,
}

impl IssueSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "Erro",
            Self::Warning => "Alerta",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErgonomicsIssueKind {
    FixtureCollision,
    WallCollision,
    DoorSwingObstruction,
    ClearanceBlocked,
    NarrowPassage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ErgonomicsIssue {
    pub severity: IssueSeverity,
    pub kind: ErgonomicsIssueKind,
    pub location: Point,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClearanceZone {
    pub fixture_id: u64,
    pub label: String,
    pub min: Point,
    pub max: Point,
    pub depth_m: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErgonomicsReport {
    pub min_passage_m: f64,
    pub clearance_zones: Vec<ClearanceZone>,
    pub issues: Vec<ErgonomicsIssue>,
}

impl ErgonomicsReport {
    pub fn error_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Warning)
            .count()
    }
}

fn poly_center(poly: &[Point], fallback: Point) -> Point {
    if poly.is_empty() {
        return fallback;
    }
    let inv = 1.0 / poly.len() as f64;
    let (mut sx, mut sy) = (0.0, 0.0);
    for &p in poly {
        sx += p.x;
        sy += p.y;
    }
    Point::new(sx * inv, sy * inv)
}

/// Computes the functional clearance zone directly in front of `fixture`
/// (in local coordinates: `y` from `+depth/2` to `+depth/2 + clearance`).
pub fn fixture_clearance_zone(fixture: Fixture) -> ClearanceZone {
    let clearance = fixture.kind.front_clearance_m();
    let corners = fixture_clearance_obb(fixture);
    let (min, max) = aabb_of(&corners).unwrap_or((fixture.center, fixture.center));
    ClearanceZone {
        fixture_id: fixture.id,
        label: format!("Área de uso ({:.0} cm)", clearance * 100.0),
        min,
        max,
        depth_m: clearance,
    }
}

/// Runs circulation, collision, door-swing and furniture-clearance checks on
/// the active floor using exact SAT/OBB convex geometry accelerated by
/// [`crate::domain::spatial::SpatialIndex`].
pub fn analyze_ergonomics(project: &Project, min_passage_m: f64) -> ErgonomicsReport {
    let min_passage = min_passage_m.clamp(0.45, 1.50);
    let spatial = project.cached_spatial_index();

    let mut floor_indices: Vec<usize> = Vec::new();
    let mut floor_pos_by_project_idx: HashMap<usize, usize> = HashMap::new();
    let mut footprints: Vec<Vec<Point>> = Vec::new();
    for (proj_idx, fixture) in project.fixtures.iter().enumerate() {
        if occupies_floor(fixture.kind) {
            let local_idx = floor_indices.len();
            floor_indices.push(proj_idx);
            floor_pos_by_project_idx.insert(proj_idx, local_idx);
            footprints.push(fixture.footprint());
        }
    }

    let mut clearance_zones = Vec::with_capacity(floor_indices.len());
    let mut issues = Vec::new();

    // The distribution board and 19" telecom rack need free access in front.
    for &fixture in project.fixtures.iter().filter(|f| {
        occupies_floor(f.kind) || matches!(f.kind, FixtureKind::Panel | FixtureKind::TelecomRack)
    }) {
        clearance_zones.push(fixture_clearance_zone(fixture));
    }

    // 1. Fixture-to-fixture physical collisions & narrow passages (spatial-indexed).
    let query_pad = min_passage + 0.05;
    for (i, &proj_i) in floor_indices.iter().enumerate() {
        let f1 = project.fixtures[proj_i];
        let (a_min, a_max) = f1.bounds();
        let poly_a = &footprints[i];
        let candidates = spatial.fixture_candidates_in_box(
            Point::new(a_min.x - query_pad, a_min.y - query_pad),
            Point::new(a_max.x + query_pad, a_max.y + query_pad),
        );
        for proj_j in candidates {
            let Some(&j) = floor_pos_by_project_idx.get(&proj_j) else {
                continue;
            };
            if j <= i {
                continue;
            }
            let f2 = project.fixtures[proj_j];
            if let Some((sat, _area)) = fixture_pair_overlap(&f1, &f2, project.wall_height) {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Error,
                    kind: ErgonomicsIssueKind::FixtureCollision,
                    location: sat.contact,
                    message: format!(
                        "Interferência física entre {} e {}.",
                        f1.kind.label(),
                        f2.kind.label()
                    ),
                });
                continue;
            }
            // Check narrow circulation gap between nearby non-adjacent furniture (> 8 cm, < min_passage).
            let poly_b = &footprints[j];
            let gap = convex_min_distance(poly_a, poly_b);
            let (b_min, b_max) = f2.bounds();
            let x_faces = a_min.x.max(b_min.x) < a_max.x.min(b_max.x) - 0.10;
            let y_faces = a_min.y.max(b_min.y) < a_max.y.min(b_max.y) - 0.10;
            if (x_faces || y_faces)
                && gap > 0.08
                && gap < min_passage - 0.01
                && !side_by_side(f1, f2)
                && !wall_between(project, f1.center, f2.center, None)
            {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Warning,
                    kind: ErgonomicsIssueKind::NarrowPassage,
                    location: f1.center.midpoint(f2.center),
                    message: format!(
                        "Passagem estreita ({:.0} cm < {:.0} cm) entre {} e {}.",
                        gap * 100.0,
                        min_passage * 100.0,
                        f1.kind.label(),
                        f2.kind.label()
                    ),
                });
            }
        }
    }

    // 2. Fixture-to-wall intrusion via exact SAT against real wall thickness
    //    (handles straight, diagonal and arc walls without discrete sampling).
    for (i, &proj_i) in floor_indices.iter().enumerate() {
        let fixture = project.fixtures[proj_i];
        if sits_in_walls(fixture.kind) {
            continue;
        }
        let (f_min, f_max) = fixture.bounds();
        let poly = &footprints[i];
        let wall_candidates = spatial.wall_candidates_in_box(
            Point::new(f_min.x - 0.25, f_min.y - 0.25),
            Point::new(f_max.x + 0.25, f_max.y + 0.25),
        );
        for wi in wall_candidates {
            let Some(wall) = project.walls.get(wi) else {
                continue;
            };
            if let Some(sat) = fixture_wall_overlap(poly, wall, WALL_INTRUSION_TOL) {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Error,
                    kind: ErgonomicsIssueKind::WallCollision,
                    location: sat.contact,
                    message: format!("{} invade uma parede.", fixture.kind.label()),
                });
                break;
            }
        }
    }

    // 3. Furniture functional clearance zone blocked by another fixture or opposing wall (exact OBB).
    for zone in &clearance_zones {
        let Some(owner) = project.fixtures.iter().find(|f| f.id == zone.fixture_id) else {
            continue;
        };
        if zone.depth_m <= 0.01 {
            continue;
        }
        let zone_obb = fixture_clearance_obb(*owner);
        let (z_min, z_max) = (zone.min, zone.max);

        for proj_j in spatial.fixture_candidates_in_box(z_min, z_max) {
            let Some(&j) = floor_pos_by_project_idx.get(&proj_j) else {
                continue;
            };
            let other = project.fixtures[proj_j];
            if other.id == zone.fixture_id
                || wall_between(project, owner.center, other.center, None)
            {
                continue;
            }
            let overlap_poly = convex_intersection(&zone_obb, &footprints[j]);
            let overlap = if overlap_poly.len() >= 3 {
                super::geometry::polygon_area(&overlap_poly)
            } else {
                0.0
            };
            if overlap > 0.02 {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Warning,
                    kind: ErgonomicsIssueKind::ClearanceBlocked,
                    location: poly_center(&overlap_poly, owner.center.midpoint(other.center)),
                    message: format!(
                        "Área de uso de {} ({:.0} cm) obstruída por {}.",
                        owner.kind.label(),
                        zone.depth_m * 100.0,
                        other.kind.label()
                    ),
                });
            }
        }
        for wi in spatial.wall_candidates_in_box(
            Point::new(z_min.x - 0.25, z_min.y - 0.25),
            Point::new(z_max.x + 0.25, z_max.y + 0.25),
        ) {
            let Some(wall) = project.walls.get(wi) else {
                continue;
            };
            if let Some(sat) = fixture_wall_overlap(&zone_obb, wall, 0.08) {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Warning,
                    kind: ErgonomicsIssueKind::ClearanceBlocked,
                    location: sat.contact,
                    message: format!(
                        "Área de uso frontal de {} ({:.0} cm) bloqueada por parede.",
                        owner.kind.label(),
                        zone.depth_m * 100.0
                    ),
                });
                break;
            }
        }
    }

    // 4. Door swing obstruction by furniture using exact door sweep arc polygon(s).
    for opening in &project.openings {
        if !matches!(opening.kind, OpeningKind::Door | OpeningKind::SaloonDoor) {
            continue;
        }
        let door_type = if opening.kind == OpeningKind::SaloonDoor {
            DoorType::DoubleSwing
        } else {
            opening.effective_door_type()
        };
        if matches!(door_type, DoorType::Sliding | DoorType::PocketSliding) {
            continue;
        }
        let Some(wall) = project.walls.iter().find(|w| w.id == opening.wall_id) else {
            continue;
        };
        let sweep_polys = door_swing_polygons(wall, opening);
        if sweep_polys.is_empty() {
            continue;
        }
        let mut reported_fixtures: Vec<u64> = Vec::new();
        for sweep_poly in &sweep_polys {
            let Some((s_min, s_max)) = aabb_of(sweep_poly) else {
                continue;
            };
            let swing_middle = poly_center(sweep_poly, wall.point_at(opening.t));
            for proj_j in spatial.fixture_candidates_in_box(s_min, s_max) {
                let Some(&j) = floor_pos_by_project_idx.get(&proj_j) else {
                    continue;
                };
                let fixture = project.fixtures[proj_j];
                if reported_fixtures.contains(&fixture.id) || sits_in_walls(fixture.kind) {
                    continue;
                }
                let area = convex_intersection_area(sweep_poly, &footprints[j]);
                if area > 0.02
                    && !wall_between(project, swing_middle, fixture.center, Some(wall.id))
                {
                    let ix = convex_intersection(sweep_poly, &footprints[j]);
                    reported_fixtures.push(fixture.id);
                    issues.push(ErgonomicsIssue {
                        severity: IssueSeverity::Error,
                        kind: ErgonomicsIssueKind::DoorSwingObstruction,
                        location: poly_center(&ix, fixture.center),
                        message: format!(
                            "{} bloqueia o raio de abertura da porta ({}).",
                            fixture.kind.label(),
                            door_type.short_label()
                        ),
                    });
                }
            }
        }
    }

    ErgonomicsReport {
        min_passage_m: min_passage,
        clearance_zones,
        issues,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixtures::FixtureKind;

    #[test]
    fn clean_room_with_well_spaced_furniture_has_no_issues() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Quarto")
            .unwrap();
        // Bed along top wall, desk far away along bottom wall (> 1.3 m gap).
        project
            .add_fixture(FixtureKind::BedSingle, Point::new(1.0, 1.1), 0.90, 1.95, 0)
            .unwrap();
        project
            .add_fixture(FixtureKind::Desk, Point::new(4.0, 3.5), 1.40, 0.65, 2)
            .unwrap();

        let report = analyze_ergonomics(&project, 0.70);
        assert_eq!(report.clearance_zones.len(), 2);
        assert!(
            report.issues.is_empty(),
            "expected no issues, got: {:?}",
            report.issues
        );
    }

    #[test]
    fn points_on_walls_or_ceilings_and_buried_footings_are_not_furniture() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Quarto")
            .unwrap();
        // Bed against the top wall with a low outlet right behind its headboard.
        project
            .add_fixture(FixtureKind::BedDouble, Point::new(2.5, 1.07), 1.40, 1.90, 0)
            .unwrap();
        let (w, d) = FixtureKind::OutletLow.default_size();
        project
            .add_fixture(FixtureKind::OutletLow, Point::new(2.5, 0.16), w, d, 0)
            .unwrap();
        // Table in the corner with the ceiling light straight above it.
        project
            .add_fixture(FixtureKind::Table, Point::new(4.2, 3.2), 0.90, 0.90, 2)
            .unwrap();
        let (w, d) = FixtureKind::CeilingLight.default_size();
        project
            .add_fixture(FixtureKind::CeilingLight, Point::new(4.2, 3.2), w, d, 0)
            .unwrap();
        // A footing buried under the table and a column built into the left wall.
        project
            .add_fixture(FixtureKind::Footing, Point::new(4.2, 3.2), 0.80, 0.80, 0)
            .unwrap();
        project
            .add_fixture(FixtureKind::Column, Point::new(0.0, 2.0), 0.30, 0.14, 1)
            .unwrap();

        let report = analyze_ergonomics(&project, 0.70);
        assert!(
            report.issues.is_empty(),
            "expected no issues, got: {:?}",
            report.issues
        );
    }

    #[test]
    fn furniture_on_both_sides_of_a_partition_is_not_a_narrow_passage() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 4.0), "Sala")
            .unwrap();
        project
            .add_room(Point::new(4.0, 0.0), Point::new(8.0, 4.0), "Suíte")
            .unwrap();
        let half = project.masonry.thickness() * 0.5;
        // Sofa backing onto the partition from the living room, wardrobe from the suite.
        project
            .add_fixture(
                FixtureKind::Sofa,
                Point::new(4.0 - half - 0.40, 2.0),
                1.80,
                0.80,
                1,
            )
            .unwrap();
        project
            .add_fixture(
                FixtureKind::Wardrobe,
                Point::new(4.0 + half + 0.30, 2.0),
                1.50,
                0.60,
                3,
            )
            .unwrap();

        let report = analyze_ergonomics(&project, 0.80);
        assert!(
            report.issues.is_empty(),
            "expected no issues, got: {:?}",
            report.issues
        );
    }

    #[test]
    fn appliances_in_a_row_along_one_wall_are_not_passages() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 3.0), "Cozinha")
            .unwrap();
        let face = project.masonry.thickness() * 0.5;
        // Fridge, sink and stove against the top wall, 15-20 cm apart.
        project
            .add_fixture(
                FixtureKind::Fridge,
                Point::new(0.60, face + 0.35),
                0.70,
                0.70,
                0,
            )
            .unwrap();
        project
            .add_fixture(
                FixtureKind::KitchenSink,
                Point::new(1.70, face + 0.30),
                1.20,
                0.60,
                0,
            )
            .unwrap();
        project
            .add_fixture(
                FixtureKind::Stove,
                Point::new(2.80, face + 0.30),
                0.60,
                0.60,
                0,
            )
            .unwrap();
        // A bed in the far corner; a wardrobe facing it ~60 cm away is a real passage.
        project
            .add_fixture(
                FixtureKind::BedSingle,
                Point::new(4.30, 1.20),
                0.90,
                1.00,
                0,
            )
            .unwrap();

        let report = analyze_ergonomics(&project, 0.80);
        assert!(
            !report
                .issues
                .iter()
                .any(|i| i.kind == ErgonomicsIssueKind::NarrowPassage),
            "appliances in a row are not passages: {:?}",
            report.issues
        );

        project
            .add_fixture(
                FixtureKind::Wardrobe,
                Point::new(4.30, 3.0 - face - 0.30),
                1.20,
                0.60,
                2,
            )
            .unwrap();
        let report = analyze_ergonomics(&project, 0.80);
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.kind == ErgonomicsIssueKind::NarrowPassage),
            "a bed facing a wardrobe about 60 cm away is still narrow: {:?}",
            report.issues
        );
    }

    #[test]
    fn detects_collision_narrow_passage_clearance_block_and_door_swing_obstruction() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        let top_wall = project
            .walls
            .iter()
            .find(|w| w.start.y.abs() < 1e-4 && w.end.y.abs() < 1e-4)
            .unwrap()
            .id;
        // Door on top wall swinging downwards into room (normal = +Y).
        project
            .add_opening(top_wall, OpeningKind::Door, 0.5)
            .unwrap();
        // Place a sofa right inside the door swing!
        project
            .add_fixture(FixtureKind::Sofa, Point::new(2.5, 0.55), 1.80, 0.80, 0)
            .unwrap();
        // Place a second overlapping armchair right on top of the sofa (unchecked
        // so we can verify ergonomics still flags legacy/imported overlaps).
        project
            .add_fixture_unchecked(FixtureKind::Armchair, Point::new(2.6, 0.60), 0.85, 0.85, 0)
            .unwrap();
        // Place a table facing the sofa with a narrow 35 cm gap (< 70 cm).
        project
            .add_fixture(FixtureKind::Table, Point::new(2.5, 1.80), 1.40, 0.90, 2)
            .unwrap();

        let report = analyze_ergonomics(&project, 0.70);
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.kind == ErgonomicsIssueKind::DoorSwingObstruction)
        );
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.kind == ErgonomicsIssueKind::FixtureCollision)
        );
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.kind == ErgonomicsIssueKind::NarrowPassage)
        );
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.kind == ErgonomicsIssueKind::ClearanceBlocked)
        );
        assert!(report.error_count() >= 2);
        assert!(report.warning_count() >= 2);
    }
}
