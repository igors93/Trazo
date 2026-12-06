//! Plan marks for roofs (outline, overhangs, ridge, hip rafters, main beams/trusses and label).

use crate::domain::{conduits::PlanMark, geometry::Point, model::Project};

use super::{Roof, RoofElement, RoofResult, RoofSide, RoofStyle};

impl Project {
    /// The roof outlines, ridges, hip rafters, main beams/trusses and labels drawn on the plan.
    pub fn roof_marks(&self, results: &[RoofResult]) -> Vec<PlanMark> {
        let mut marks = Vec::new();
        for result in results {
            let Some(roof) = self.structure.roofs.iter().find(|r| r.id == result.id) else {
                continue;
            };
            let (a, c) = (roof.min, roof.max);
            let (oa, oc) = eave_corners(roof);
            // Outer eave outline (includes overhang when > 0).
            marks.push(rectangle(oa, oc));
            if roof.overhang_m.clamp(0.0, 1.5) > 0.05 {
                // Inner support perimeter line.
                marks.push(rectangle(a, c));
            }
            marks.extend(ridge_and_hips(roof, oa, oc));
            for pair in result.reactions.chunks(2) {
                if let [high, low] = pair {
                    marks.push(PlanMark::Line {
                        points: vec![high.point, low.point],
                        dashed: true,
                        heavy: false,
                    });
                }
            }
            let detail = if let Some(truss) = &result.truss {
                format!(" · {} tesoura(s)", truss.count)
            } else {
                result
                    .elements
                    .iter()
                    .find(|e| e.element == RoofElement::Beams)
                    .map_or(String::new(), |e| {
                        format!(" · vigas {:.0}×{:.0}", e.section_cm.0, e.section_cm.1)
                    })
            };
            let label_text = match roof.style {
                RoofStyle::MonoPitch => format!(
                    "{} meia-água {:.0} % → {}{}",
                    result.label,
                    result.slope_percent,
                    roof.high_side.opposite().label(),
                    detail
                ),
                RoofStyle::Gable => format!(
                    "{} duas águas {:.0} %{}",
                    result.label, result.slope_percent, detail
                ),
                RoofStyle::Hip => format!(
                    "{} quatro águas {:.0} %{}",
                    result.label, result.slope_percent, detail
                ),
            };
            marks.push(PlanMark::Text {
                anchor: a.lerp(c, 0.5),
                text: label_text,
            });
        }
        marks
    }

    /// The roofs as the architectural plan shows them (NBR 6492): the eave
    /// projection dashed, the ridge and hips, and on each water an arrow
    /// pointing downhill with the slope beside it, plus the tile.
    pub fn roof_projection_marks(&self) -> Vec<PlanMark> {
        let mut marks = Vec::new();
        for roof in &self.structure.roofs {
            let (oa, oc) = eave_corners(roof);
            marks.push(rectangle(oa, oc));
            marks.extend(ridge_and_hips(roof, oa, oc));
            let slope = format!("i = {:.0} %", roof.slope() * 100.0);
            for (tail, head) in downhill_arrows(roof) {
                marks.extend(arrow(tail, head));
                let along = head.minus(tail);
                let length = along.length().max(1e-9);
                let side = Point::new(-along.y / length, along.x / length);
                marks.push(PlanMark::Text {
                    anchor: tail.lerp(head, 0.5).translated(side.scaled(LABEL_GAP_M)),
                    text: slope.clone(),
                });
            }
            let anchor = roof.min.lerp(roof.max, 0.5).translated(off_centre(roof));
            let tile_anchor = match roof.style {
                // Across the arrow from the slope.
                RoofStyle::MonoPitch => {
                    let down = downhill(roof.high_side);
                    anchor.translated(Point::new(down.y, -down.x).scaled(LABEL_GAP_M))
                }
                RoofStyle::Gable | RoofStyle::Hip => anchor,
            };
            marks.push(PlanMark::Text {
                anchor: tile_anchor,
                text: roof.tile.label().to_owned(),
            });
        }
        marks
    }
}

/// Distance between a slope arrow and its label, metres.
const LABEL_GAP_M: f64 = 0.35;

/// The eave corners, with the overhang.
fn eave_corners(roof: &Roof) -> (Point, Point) {
    let oh = roof.overhang_m.clamp(0.0, 1.5);
    (
        Point::new(roof.min.x - oh, roof.min.y - oh),
        Point::new(roof.max.x + oh, roof.max.y + oh),
    )
}

fn rectangle(a: Point, c: Point) -> PlanMark {
    PlanMark::Line {
        points: vec![a, Point::new(c.x, a.y), c, Point::new(a.x, c.y), a],
        dashed: true,
        heavy: false,
    }
}

/// The ridge (*cumeeira*) of gable and hip roofs and the hip rafters
/// (*espigões*) of hip roofs, inside the eave corners `oa`–`oc`.
fn ridge_and_hips(roof: &Roof, oa: Point, oc: Point) -> Vec<PlanMark> {
    let mut marks = Vec::new();
    match roof.style {
        RoofStyle::MonoPitch => {}
        RoofStyle::Gable => {
            let (r0, r1) = if roof.along_x() {
                let my = 0.5 * (oa.y + oc.y);
                (Point::new(oa.x, my), Point::new(oc.x, my))
            } else {
                let mx = 0.5 * (oa.x + oc.x);
                (Point::new(mx, oa.y), Point::new(mx, oc.y))
            };
            marks.push(PlanMark::Line {
                points: vec![r0, r1],
                dashed: false,
                heavy: true,
            });
        }
        RoofStyle::Hip => {
            let w = oc.x - oa.x;
            let h = oc.y - oa.y;
            let inset = 0.5 * w.min(h);
            let (r0, r1) = if w >= h {
                let my = 0.5 * (oa.y + oc.y);
                (Point::new(oa.x + inset, my), Point::new(oc.x - inset, my))
            } else {
                let mx = 0.5 * (oa.x + oc.x);
                (Point::new(mx, oa.y + inset), Point::new(mx, oc.y - inset))
            };
            marks.push(PlanMark::Line {
                points: vec![r0, r1],
                dashed: false,
                heavy: true,
            });
            let corners = [
                (oa, r0),
                (Point::new(oa.x, oc.y), if w >= h { r0 } else { r1 }),
                (Point::new(oc.x, oa.y), if w >= h { r1 } else { r0 }),
                (oc, r1),
            ];
            for (corner, apex) in corners {
                marks.push(PlanMark::Line {
                    points: vec![corner, apex],
                    dashed: false,
                    heavy: false,
                });
            }
        }
    }
    marks
}

/// The unit vector from the high edge towards the low one. Plan `y` grows
/// southwards, so the north edge is the one at `min.y`.
fn downhill(high_side: RoofSide) -> Point {
    match high_side {
        RoofSide::West => Point::new(1.0, 0.0),
        RoofSide::East => Point::new(-1.0, 0.0),
        RoofSide::North => Point::new(0.0, 1.0),
        RoofSide::South => Point::new(0.0, -1.0),
    }
}

/// How far the arrows and the tile sit from the middle of the roof, along
/// the eaves: a fifth of their length, so they clear the name of the room,
/// which the plan writes at its centre.
fn off_centre(roof: &Roof) -> Point {
    let (w, h) = (roof.max.x - roof.min.x, roof.max.y - roof.min.y);
    if roof.along_x() {
        Point::new(-0.2 * w, 0.0)
    } else {
        Point::new(0.0, -0.2 * h)
    }
}

/// One downhill arrow (tail, head) per water, as long as 40 % of the
/// water's run, set [`off_centre`] along the eaves (hip roofs keep theirs
/// on the middle of each side).
fn downhill_arrows(roof: &Roof) -> Vec<(Point, Point)> {
    let (a, c) = (roof.min, roof.max);
    let middle = a.lerp(c, 0.5);
    let center = middle.translated(off_centre(roof));
    let (w, h) = (c.x - a.x, c.y - a.y);
    let centred = |mid: Point, dir: Point, run: f64| {
        let half = 0.2 * run;
        (
            mid.translated(dir.scaled(-half)),
            mid.translated(dir.scaled(half)),
        )
    };
    match roof.style {
        RoofStyle::MonoPitch => vec![centred(center, downhill(roof.high_side), roof.run_m())],
        RoofStyle::Gable => {
            let (dir, run) = if roof.along_x() {
                (Point::new(0.0, 1.0), h)
            } else {
                (Point::new(1.0, 0.0), w)
            };
            // Each water slopes away from the ridge in the middle.
            [dir, dir.scaled(-1.0)]
                .into_iter()
                .map(|d| centred(center.translated(d.scaled(0.25 * run)), d, 0.5 * run))
                .collect()
        }
        RoofStyle::Hip => [
            (Point::new(1.0, 0.0), w),
            (Point::new(-1.0, 0.0), w),
            (Point::new(0.0, 1.0), h),
            (Point::new(0.0, -1.0), h),
        ]
        .into_iter()
        .map(|(d, run)| {
            let reach = 0.5 * w.min(h);
            centred(
                middle.translated(d.scaled(0.5 * run - 0.5 * reach)),
                d,
                reach,
            )
        })
        .collect(),
    }
}

/// An arrow from `tail` to `head`: the shaft and a two-stroke head.
fn arrow(tail: Point, head: Point) -> [PlanMark; 2] {
    let back = tail.minus(head);
    let length = back.length().max(1e-9);
    let size = (0.3 * length).min(0.25);
    let (sin, cos) = 25_f64.to_radians().sin_cos();
    let unit = back.scaled(1.0 / length);
    let barb = |s: f64| {
        head.translated(
            Point::new(unit.x * cos - unit.y * s, unit.x * s + unit.y * cos).scaled(size),
        )
    };
    [
        PlanMark::Line {
            points: vec![tail, head],
            dashed: false,
            heavy: false,
        },
        PlanMark::Line {
            points: vec![barb(sin), head, barb(-sin)],
            dashed: false,
            heavy: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gourmet() -> Project {
        let mut project = Project::default();
        // The gourmet of the reported project: 4,62 × 12,47 m, high on the
        // west wall, low over the pool to the east.
        let mut roof = Roof::new(
            Point::new(0.0, -38.18),
            Point::new(4.62, -25.71),
            RoofSide::West,
            4.40,
            2.80,
        );
        roof.id = 1;
        project.structure.roofs.push(roof);
        project
    }

    fn texts(marks: &[PlanMark]) -> Vec<&str> {
        marks
            .iter()
            .filter_map(|m| match m {
                PlanMark::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_mono_pitch_projection_points_downhill_with_its_slope_and_tile() {
        let marks = gourmet().roof_projection_marks();
        // Dashed eave projection on the roof's rectangle.
        let Some(PlanMark::Line {
            points,
            dashed: true,
            ..
        }) = marks.first()
        else {
            panic!("the eave projection comes first: {marks:?}");
        };
        assert_eq!(points.len(), 5);
        assert!(points.iter().any(|p| p.x == 4.62 && p.y == -25.71));
        // One solid shaft from west to east, the head on the low (east) side.
        let shafts: Vec<&Vec<Point>> = marks
            .iter()
            .filter_map(|m| match m {
                PlanMark::Line {
                    points,
                    dashed: false,
                    ..
                } if points.len() == 2 => Some(points),
                _ => None,
            })
            .collect();
        assert_eq!(shafts.len(), 1, "{marks:?}");
        let (tail, head) = (shafts[0][0], shafts[0][1]);
        assert!(head.x > tail.x && (head.y - tail.y).abs() < 1e-9);
        assert!((head.x - tail.x - 0.4 * 4.62).abs() < 1e-9);
        // Centred across the slope, a fifth of the eaves off the middle so
        // the room name at the centre stays clear.
        assert!((tail.x + head.x - 4.62).abs() < 1e-9);
        let middle_y = 0.5 * (-38.18 - 25.71);
        assert!((tail.y - (middle_y - 0.2 * 12.47)).abs() < 1e-9);
        assert_eq!(texts(&marks), ["i = 35 %", "Telha cerâmica"]);
    }

    #[test]
    fn gable_and_hip_projections_draw_an_arrow_per_water() {
        let mut project = gourmet();
        let shafts = |project: &Project| {
            project
                .roof_projection_marks()
                .iter()
                .filter(|m| {
                    matches!(m, PlanMark::Line { points, dashed: false, heavy: false } if points.len() == 2)
                })
                .count()
        };
        project.structure.roofs[0].style = RoofStyle::Gable;
        assert_eq!(shafts(&project), 2);
        project.structure.roofs[0].style = RoofStyle::Hip;
        assert_eq!(shafts(&project), 4 + 4, "four arrows and four hip rafters");
    }
}
