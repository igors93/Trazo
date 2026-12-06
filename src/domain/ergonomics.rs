//! Architectural circulation, interference and furniture functional clearance
//! verification (ABNT NBR 9050 & residential ergonomics).

use super::{
    fixtures::{Fixture, FixtureKind},
    geometry::{Point, distance_to_segment, line_intersection},
    model::{OpeningKind, Project},
    openings::DoorType,
};

/// Whether `kind` stands on the floor where people walk. Electrical points
/// sit on walls and ceilings, footings and pile caps are buried and the water
/// tank is up in the roof, so none of them narrows a passage or collides
/// with furniture.
fn occupies_floor(kind: FixtureKind) -> bool {
    !kind.is_electrical()
        && !matches!(
            kind,
            FixtureKind::Footing | FixtureKind::PileCap | FixtureKind::WaterTank
        )
}

/// Columns and timber posts are built into the walls they carry.
fn sits_in_walls(kind: FixtureKind) -> bool {
    matches!(kind, FixtureKind::Column | FixtureKind::TimberPost)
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

fn rect_overlap_area(a_min: Point, a_max: Point, b_min: Point, b_max: Point) -> f64 {
    let ox = (a_max.x.min(b_max.x) - a_min.x.max(b_min.x)).max(0.0);
    let oy = (a_max.y.min(b_max.y) - a_min.y.max(b_min.y)).max(0.0);
    ox * oy
}

fn rect_overlap_center(a_min: Point, a_max: Point, b_min: Point, b_max: Point) -> Point {
    Point::new(
        (a_min.x.max(b_min.x) + a_max.x.min(b_max.x)) * 0.5,
        (a_min.y.max(b_min.y) + a_max.y.min(b_max.y)) * 0.5,
    )
}

/// Minimum Euclidean gap between two axis-aligned rectangles (0 if touching/overlapping).
fn rect_gap(a_min: Point, a_max: Point, b_min: Point, b_max: Point) -> f64 {
    let dx = (b_min.x - a_max.x).max(a_min.x - b_max.x).max(0.0);
    let dy = (b_min.y - a_max.y).max(a_min.y - b_max.y).max(0.0);
    dx.hypot(dy)
}

/// Computes the axis-aligned functional clearance rectangle directly in front
/// of `fixture` (in local coordinates: `y` from `+depth/2` to `+depth/2 + clearance`).
pub fn fixture_clearance_zone(fixture: Fixture) -> ClearanceZone {
    let clearance = fixture.kind.front_clearance_m();
    let hw = fixture.width * 0.5;
    let hd = fixture.depth * 0.5;
    let corners = [
        fixture.to_world(Point::new(-hw, hd)),
        fixture.to_world(Point::new(hw, hd)),
        fixture.to_world(Point::new(hw, hd + clearance)),
        fixture.to_world(Point::new(-hw, hd + clearance)),
    ];
    let min = Point::new(
        corners.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
        corners.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
    );
    let max = Point::new(
        corners
            .iter()
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max),
        corners
            .iter()
            .map(|p| p.y)
            .fold(f64::NEG_INFINITY, f64::max),
    );
    ClearanceZone {
        fixture_id: fixture.id,
        label: format!("Área de uso ({:.0} cm)", clearance * 100.0),
        min,
        max,
        depth_m: clearance,
    }
}

/// Checks if a segment `s1 -> s2` intrudes into the interior of AABB `(min, max)`
/// expanded by `pad` (used to detect walls cutting through a fixture or its usage zone).
fn segment_intrudes_rect(
    s1: Point,
    s2: Point,
    min: Point,
    max: Point,
    margin: f64,
) -> Option<Point> {
    let inner_min = Point::new(min.x + margin, min.y + margin);
    let inner_max = Point::new(max.x - margin, max.y - margin);
    if inner_min.x >= inner_max.x || inner_min.y >= inner_max.y {
        return None;
    }
    let samples = 12;
    for i in 0..=samples {
        let t = i as f64 / samples as f64;
        let p = s1.lerp(s2, t);
        if p.x > inner_min.x && p.x < inner_max.x && p.y > inner_min.y && p.y < inner_max.y {
            return Some(p);
        }
    }
    None
}

/// Runs circulation, collision, door-swing and furniture-clearance checks on the active floor.
pub fn analyze_ergonomics(project: &Project, min_passage_m: f64) -> ErgonomicsReport {
    let min_passage = min_passage_m.clamp(0.45, 1.50);
    let floor: Vec<Fixture> = project
        .fixtures
        .iter()
        .copied()
        .filter(|f| occupies_floor(f.kind))
        .collect();
    let mut clearance_zones = Vec::with_capacity(floor.len());
    let mut issues = Vec::new();

    // The distribution board and 19" telecom rack need free access in front.
    for &fixture in project.fixtures.iter().filter(|f| {
        occupies_floor(f.kind) || matches!(f.kind, FixtureKind::Panel | FixtureKind::TelecomRack)
    }) {
        clearance_zones.push(fixture_clearance_zone(fixture));
    }

    // 1. Fixture-to-fixture physical collisions & narrow passages.
    for i in 0..floor.len() {
        let f1 = floor[i];
        let (a_min, a_max) = f1.bounds();
        for f2 in floor.iter().skip(i + 1) {
            let (b_min, b_max) = f2.bounds();
            let overlap = rect_overlap_area(a_min, a_max, b_min, b_max);
            if overlap > 0.004 {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Error,
                    kind: ErgonomicsIssueKind::FixtureCollision,
                    location: rect_overlap_center(a_min, a_max, b_min, b_max),
                    message: format!(
                        "Interferência física entre {} e {}.",
                        f1.kind.label(),
                        f2.kind.label()
                    ),
                });
                continue;
            }
            // Check narrow circulation gap between nearby non-adjacent furniture (> 5 cm, < min_passage).
            let gap = rect_gap(a_min, a_max, b_min, b_max);
            let x_faces = a_min.x.max(b_min.x) < a_max.x.min(b_max.x) - 0.10;
            let y_faces = a_min.y.max(b_min.y) < a_max.y.min(b_max.y) - 0.10;
            if (x_faces || y_faces)
                && gap > 0.08
                && gap < min_passage - 0.01
                && !side_by_side(f1, *f2)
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

    // 2. Fixture-to-wall intrusion (allowing flush placement against wall faces).
    for &fixture in floor.iter().filter(|f| !sits_in_walls(f.kind)) {
        let (f_min, f_max) = fixture.bounds();
        for wall in &project.walls {
            let half_t = wall.thickness() * 0.5;
            // Margin accounts for wall thickness + 3 cm snapping tolerance.
            if let Some(hit) = segment_intrudes_rect(wall.start, wall.end, f_min, f_max, 0.04)
                && distance_to_segment(fixture.center, wall.start, wall.end)
                    < fixture.width.min(fixture.depth) * 0.5 + half_t - 0.04
            {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Error,
                    kind: ErgonomicsIssueKind::WallCollision,
                    location: hit,
                    message: format!("{} invade uma parede.", fixture.kind.label()),
                });
                break;
            }
        }
    }

    // 3. Furniture functional clearance zone blocked by another fixture or opposing wall.
    for zone in &clearance_zones {
        let Some(owner) = project.fixtures.iter().find(|f| f.id == zone.fixture_id) else {
            continue;
        };
        for other in &floor {
            if other.id == zone.fixture_id
                || wall_between(project, owner.center, other.center, None)
            {
                continue;
            }
            let (o_min, o_max) = other.bounds();
            let overlap = rect_overlap_area(zone.min, zone.max, o_min, o_max);
            if overlap > 0.02 {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Warning,
                    kind: ErgonomicsIssueKind::ClearanceBlocked,
                    location: rect_overlap_center(zone.min, zone.max, o_min, o_max),
                    message: format!(
                        "Área de uso de {} ({:.0} cm) obstruída por {}.",
                        owner.kind.label(),
                        zone.depth_m * 100.0,
                        other.kind.label()
                    ),
                });
            }
        }
        for wall in &project.walls {
            if let Some(hit) = segment_intrudes_rect(wall.start, wall.end, zone.min, zone.max, 0.08)
            {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Warning,
                    kind: ErgonomicsIssueKind::ClearanceBlocked,
                    location: hit,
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

    // 4. Door swing obstruction by furniture.
    for opening in &project.openings {
        if opening.kind != OpeningKind::Door {
            continue;
        }
        let door_type = opening.effective_door_type();
        if matches!(door_type, DoorType::Sliding | DoorType::PocketSliding) {
            continue;
        }
        let Some(wall) = project.walls.iter().find(|w| w.id == opening.wall_id) else {
            continue;
        };
        let Some(dir) = wall.end.minus(wall.start).normalized() else {
            continue;
        };
        let normal = Point::new(-dir.y, dir.x);
        let side = if opening.flip_side {
            Point::new(-normal.x, -normal.y)
        } else {
            normal
        };
        let center = wall.start.lerp(wall.end, opening.t);
        let half_w = opening.width() * 0.5;
        let reach = match door_type {
            DoorType::DoubleSwing => half_w,
            DoorType::Pivot => opening.width() * 0.80,
            DoorType::Bifold => opening.width() * 0.35,
            _ => opening.width(),
        };
        let p0 = center.translated(dir.scaled(-half_w));
        let p1 = center.translated(dir.scaled(half_w));
        let p2 = p1.translated(side.scaled(reach));
        let p3 = p0.translated(side.scaled(reach));
        let sweep_min = Point::new(
            p0.x.min(p1.x).min(p2.x).min(p3.x),
            p0.y.min(p1.y).min(p2.y).min(p3.y),
        );
        let sweep_max = Point::new(
            p0.x.max(p1.x).max(p2.x).max(p3.x),
            p0.y.max(p1.y).max(p2.y).max(p3.y),
        );
        let swing_middle = center.translated(side.scaled(reach * 0.5));
        for fixture in &floor {
            let (f_min, f_max) = fixture.bounds();
            if rect_overlap_area(sweep_min, sweep_max, f_min, f_max) > 0.02
                && !wall_between(project, swing_middle, fixture.center, Some(wall.id))
            {
                issues.push(ErgonomicsIssue {
                    severity: IssueSeverity::Error,
                    kind: ErgonomicsIssueKind::DoorSwingObstruction,
                    location: rect_overlap_center(sweep_min, sweep_max, f_min, f_max),
                    message: format!(
                        "{} bloqueia o raio de abertura da porta ({}).",
                        fixture.kind.label(),
                        door_type.short_label()
                    ),
                });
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
        // Place a second overlapping armchair right on top of the sofa.
        project
            .add_fixture(FixtureKind::Armchair, Point::new(2.6, 0.60), 0.85, 0.85, 0)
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
