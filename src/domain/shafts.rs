//! Shaft openings (T-25): a vertical void — stair or lift well, duct riser,
//! light well — drawn once and cut out of every slab, floor finish, ceiling,
//! roof and screed it passes through, on every storey of its range, and
//! marked on plan with the ABNT cross.

use serde::{Deserialize, Serialize};

use super::{
    geometry::{Point, polygon_area, polygon_contains_point, polygon_is_simple},
    model::Project,
    roof::{MarkStyle, PlanMark},
};

/// A vertical opening through storeys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shaft {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    pub outline: Vec<Point>,
    /// Lowest storey it cuts (`None`: the lowest of the project).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_floor: Option<u64>,
    /// Highest storey it cuts (`None`: up to the roof).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_floor: Option<u64>,
}

/// One element a shaft cuts.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaftCut {
    pub floor: String,
    pub element: String,
    pub area_m2: f64,
}

fn clip_by_edge(poly: &[Point], a: Point, b: Point) -> Vec<Point> {
    let side = |p: Point| b.minus(a).cross(p.minus(a));
    let mut out = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let (p, q) = (poly[i], poly[(i + 1) % n]);
        let (sp, sq) = (side(p), side(q));
        if sp >= 0.0 {
            out.push(p);
        }
        if (sp >= 0.0) != (sq >= 0.0) {
            out.push(p.lerp(q, sp / (sp - sq)));
        }
    }
    out
}

/// Area of the overlap of two simple polygons, m² (the second is cut into
/// convex triangles, each clipping the first).
pub fn overlap_area(subject: &[Point], other: &[Point]) -> f64 {
    super::geometry::triangulate_polygon(other)
        .iter()
        .map(|tri| {
            let ccw = tri[1].minus(tri[0]).cross(tri[2].minus(tri[0])) >= 0.0;
            let t = if ccw { *tri } else { [tri[0], tri[2], tri[1]] };
            let mut clipped = subject.to_vec();
            for i in 0..3 {
                if clipped.len() < 3 {
                    break;
                }
                clipped = clip_by_edge(&clipped, t[i], t[(i + 1) % 3]);
            }
            polygon_area(&clipped)
        })
        .sum()
}

impl Project {
    /// Adds a shaft, returning its id.
    pub fn add_shaft(&mut self, mut shaft: Shaft) -> Result<u64, String> {
        if shaft.outline.len() < 3
            || polygon_area(&shaft.outline) < 0.01
            || !polygon_is_simple(&shaft.outline)
        {
            return Err("O shaft precisa de um contorno simples com área.".to_owned());
        }
        for floor in [shaft.from_floor, shaft.to_floor].into_iter().flatten() {
            if !self.floors.levels.iter().any(|l| l.id == floor) {
                return Err("Pavimento do shaft não encontrado.".to_owned());
            }
        }
        if let (Some(from), Some(to)) = (shaft.from_floor, shaft.to_floor) {
            let elevation = |id| {
                self.floors
                    .levels
                    .iter()
                    .find(|l| l.id == id)
                    .map(|l| l.elevation_m)
            };
            if elevation(from)
                .zip(elevation(to))
                .is_some_and(|(low, high)| low > high)
            {
                return Err("O pavimento inicial do shaft está acima do final.".to_owned());
            }
        }
        if self.shafts.iter().any(|existing| {
            let same_storey = self.floors.levels.is_empty()
                || self.floors.levels.iter().any(|level| {
                    self.shaft_on_floor(&shaft, Some(level.id))
                        && self.shaft_on_floor(existing, Some(level.id))
                });
            same_storey && overlap_area(&shaft.outline, &existing.outline) > 1e-9
        }) {
            return Err("O shaft se sobrepõe a outro no mesmo pavimento.".to_owned());
        }
        shaft.id = self.id();
        let id = shaft.id;
        self.shafts.push(shaft);
        Ok(id)
    }

    /// Whether `shaft` passes through storey `floor` (`None`: the project
    /// has no storeys).
    pub fn shaft_on_floor(&self, shaft: &Shaft, floor: Option<u64>) -> bool {
        let elevation = |id: u64| {
            self.floors
                .levels
                .iter()
                .find(|l| l.id == id)
                .map(|l| l.elevation_m)
        };
        let Some(here) = floor.and_then(elevation) else {
            return true;
        };
        let low = shaft.from_floor.and_then(elevation).unwrap_or(f64::MIN);
        let high = shaft.to_floor.and_then(elevation).unwrap_or(f64::MAX);
        here >= low - 1e-6 && here <= high + 1e-6
    }

    /// The shafts through the storey being edited.
    pub fn active_shafts(&self) -> Vec<&Shaft> {
        let floor = self.floors.active_floor_id;
        self.shafts
            .iter()
            .filter(|s| self.shaft_on_floor(s, floor))
            .collect()
    }

    /// Area of `outline` the shafts of the storey being edited take, m².
    pub fn shaft_area_inside(&self, outline: &[Point]) -> f64 {
        self.active_shafts()
            .iter()
            .map(|s| overlap_area(outline, &s.outline))
            .sum()
    }

    /// The shafts of the storey being edited lying wholly inside `outline`,
    /// as holes for a triangulation.
    pub fn shaft_holes_inside(&self, outline: &[Point]) -> Vec<Vec<Point>> {
        self.active_shafts()
            .iter()
            .filter(|s| {
                s.outline
                    .iter()
                    .all(|p| polygon_contains_point(outline, *p))
            })
            .map(|s| s.outline.clone())
            .collect()
    }

    /// Everything shaft `id` cuts on every storey it passes: floors and
    /// ceilings of rooms (slabs), free-form roofs and slabs with falls.
    pub fn shaft_cuts(&self, id: u64) -> Result<Vec<ShaftCut>, String> {
        let shaft = self
            .shafts
            .iter()
            .find(|s| s.id == id)
            .ok_or("Shaft não encontrado.")?;
        let mut cuts = Vec::new();
        let mut storeys: Vec<(String, Option<u64>)> = self
            .floors
            .levels
            .iter()
            .map(|l| (l.name.clone(), Some(l.id)))
            .collect();
        if storeys.is_empty() {
            storeys.push(("Térreo".to_owned(), None));
        }
        for (name, floor) in storeys {
            if !self.shaft_on_floor(shaft, floor) {
                continue;
            }
            let active = floor.is_none() || floor == self.floors.active_floor_id;
            let plan = if active {
                None
            } else {
                let level = self.floors.levels.iter().find(|l| Some(l.id) == floor);
                level.map(|l| {
                    let mut storey = Project::default();
                    storey.walls = l.data.walls.clone();
                    storey.rooms = l.data.rooms.clone();
                    storey.room_separators = l.data.room_separators.clone();
                    storey
                })
            };
            let source = plan.as_ref().unwrap_or(self);
            for room in &source.rooms {
                let Some(polygon) = source.room_polygon(room) else {
                    continue;
                };
                let area = overlap_area(&polygon, &shaft.outline);
                if area > 1e-4 {
                    cuts.push(ShaftCut {
                        floor: name.clone(),
                        element: format!("laje, piso e forro de {}", room.display_name()),
                        area_m2: area,
                    });
                }
            }
            if active {
                for roof in &self.skeleton_roofs {
                    let area = overlap_area(&roof.outline, &shaft.outline);
                    if area > 1e-4 {
                        cuts.push(ShaftCut {
                            floor: name.clone(),
                            element: format!("telhado {}", roof.id),
                            area_m2: area,
                        });
                    }
                }
                for falls in &self.slab_falls {
                    let area = overlap_area(&falls.outline, &shaft.outline);
                    if area > 1e-4 {
                        cuts.push(ShaftCut {
                            floor: name.clone(),
                            element: format!("caimentos {}", falls.id),
                            area_m2: area,
                        });
                    }
                }
            }
        }
        Ok(cuts)
    }

    /// Outline and ABNT cross of the shafts on the storey being edited.
    pub fn shaft_marks(&self) -> Vec<PlanMark> {
        let mut out = Vec::new();
        for shaft in self.active_shafts() {
            let ring = &shaft.outline;
            let n = ring.len();
            for i in 0..n {
                out.push(PlanMark {
                    a: ring[i],
                    b: ring[(i + 1) % n],
                    style: MarkStyle::Eave,
                });
            }
            // The cross joins opposite corners of the bounding box, clipped
            // to the shaft for odd shapes.
            let (mut lo, mut hi) = (ring[0], ring[0]);
            for p in ring {
                lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            for (a, b) in [(lo, hi), (Point::new(lo.x, hi.y), Point::new(hi.x, lo.y))] {
                let steps = 24;
                for k in 0..steps {
                    let (p, q) = (
                        a.lerp(b, k as f64 / steps as f64),
                        a.lerp(b, (k + 1) as f64 / steps as f64),
                    );
                    if polygon_contains_point(ring, p.midpoint(q)) {
                        out.push(PlanMark {
                            a: p,
                            b: q,
                            style: MarkStyle::Hip,
                        });
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, size: f64) -> Vec<Point> {
        vec![
            Point::new(x, y),
            Point::new(x + size, y),
            Point::new(x + size, y + size),
            Point::new(x, y + size),
        ]
    }

    #[test]
    fn overlap_of_squares() {
        assert!((overlap_area(&square(0.0, 0.0, 4.0), &square(3.0, 3.0, 2.0)) - 1.0).abs() < 1e-9);
        assert!(overlap_area(&square(0.0, 0.0, 1.0), &square(3.0, 3.0, 1.0)) < 1e-12);
    }

    #[test]
    fn overlapping_shafts_on_the_same_storey_are_rejected() {
        let mut project = Project::default();
        project
            .add_shaft(Shaft {
                id: 0,
                name: "Primeiro".to_owned(),
                outline: square(0.0, 0.0, 2.0),
                from_floor: None,
                to_floor: None,
            })
            .unwrap();
        let second = project.add_shaft(Shaft {
            id: 0,
            name: "Segundo".to_owned(),
            outline: square(1.0, 1.0, 2.0),
            from_floor: None,
            to_floor: None,
        });
        assert!(second.unwrap_err().contains("sobrepõe"));
        assert_eq!(project.shafts.len(), 1);
        assert!((project.shaft_area_inside(&square(0.0, 0.0, 4.0)) - 4.0).abs() < 1e-9);
    }

    #[test]
    fn shaft_rejects_reversed_floor_elevations() {
        let mut project = Project::default();
        let ground = project.ensure_default_floor();
        let upper = project.add_floor("Superior", true, false);
        let result = project.add_shaft(Shaft {
            id: 0,
            name: "Invertido".to_owned(),
            outline: square(0.0, 0.0, 2.0),
            from_floor: Some(upper),
            to_floor: Some(ground),
        });
        assert!(result.unwrap_err().contains("acima do final"));
        assert!(project.shafts.is_empty());
    }

    #[test]
    fn a_lift_shaft_cuts_every_storey_of_its_range() {
        let mut project = Project::default();
        project
            .add_polygon_room(&square(0.0, 0.0, 6.0), "Hall")
            .unwrap();
        let ground = project.ensure_default_floor();
        let upper = project.add_floor("Superior", true, false);
        project
            .add_polygon_room(&square(0.0, 0.0, 6.0), "Estar")
            .unwrap();
        let shaft = project
            .add_shaft(Shaft {
                id: 0,
                name: "Elevador".to_owned(),
                outline: square(1.0, 1.0, 2.0),
                from_floor: Some(ground),
                to_floor: Some(upper),
            })
            .unwrap();
        let cuts = project.shaft_cuts(shaft).unwrap();
        assert_eq!(cuts.len(), 2, "{cuts:?}");
        assert!(cuts.iter().all(|c| (c.area_m2 - 4.0).abs() < 1e-9));
        let outline = square(0.0, 0.0, 6.0);
        assert!((project.shaft_area_inside(&outline) - 4.0).abs() < 1e-9);
        assert_eq!(project.shaft_holes_inside(&outline).len(), 1);
        assert!(!project.shaft_marks().is_empty());
    }
}
