//! Shape editing of floors, terraces and slabs (T-25): spot elevations and
//! break lines turn a flat top into planes over an exact constrained
//! Delaunay mesh (0.01 mm grid), with an optional variable layer — the
//! screed takes the shape and the slab underneath stays flat — and spot
//! slope arrows on the plan.

use serde::{Deserialize, Serialize};

use super::{
    geometry::{Point, cdt, distance_to_segment},
    model::Project,
    roof::{MarkStyle, PlanMark, arrow_marks},
};

/// A point raised (positive) or lowered (negative) from the top, metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpotPoint {
    pub at: Point,
    pub offset_m: f64,
}

/// A break line (crease) with the offset at each end, metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BreakLine {
    pub a: Point,
    pub b: Point,
    pub offset_a_m: f64,
    pub offset_b_m: f64,
}

/// A shape-edited floor or slab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeEdit {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    /// The outline when it follows no room.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outline: Vec<Point>,
    /// The room whose outline it follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<SpotPoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<BreakLine>,
    /// Thickness of a variable layer at the top level, metres: the layer
    /// takes the shape and the bottom stays flat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable_layer_m: Option<f64>,
}

/// A spot slope annotation: where, downhill direction and slope, percent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotSlope {
    pub at: Point,
    pub downhill: Point,
    pub percent: f64,
}

/// The solved surface.
#[derive(Clone, Debug, Default)]
pub struct ShapeSurface {
    pub triangles: Vec<[(Point, f64); 3]>,
    pub slopes: Vec<SpotSlope>,
    pub area_m2: f64,
    pub lowest_m: f64,
    pub highest_m: f64,
    /// Volume and thinnest point of the variable layer.
    pub layer_m3: Option<f64>,
    pub thinnest_m: Option<f64>,
    pub problems: Vec<String>,
}

impl ShapeSurface {
    /// Offset of the surface over `p`, metres.
    pub fn offset_at(&self, p: Point) -> Option<f64> {
        self.triangles.iter().find_map(|t| {
            let [(a, za), (b, zb), (c, zc)] = *t;
            let det = b.minus(a).cross(c.minus(a));
            if det.abs() < 1e-12 {
                return None;
            }
            let u = p.minus(a).cross(c.minus(a)) / det;
            let v = b.minus(a).cross(p.minus(a)) / det;
            (u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9)
                .then_some(za + u * (zb - za) + v * (zc - za))
        })
    }
}

impl ShapeEdit {
    pub fn check(&self) -> Result<(), String> {
        let values = self
            .points
            .iter()
            .map(|p| p.offset_m)
            .chain(self.lines.iter().flat_map(|l| [l.offset_a_m, l.offset_b_m]));
        for v in values {
            if !v.is_finite() || v.abs() > 5.0 {
                return Err("As cotas editadas devem ficar entre -5 e +5 m.".to_owned());
            }
        }
        if let Some(t) = self.variable_layer_m
            && !(0.0..=1.0).contains(&t)
        {
            return Err("A camada variável deve ter de 0 a 1 m.".to_owned());
        }
        Ok(())
    }

    /// Solves the surface over `outline` with `holes` (shafts, openings).
    pub fn solve(&self, outline: &[Point], holes: &[Vec<Point>]) -> Result<ShapeSurface, String> {
        self.check()?;
        let segments: Vec<(Point, Point)> = self.lines.iter().map(|l| (l.a, l.b)).collect();
        let points: Vec<Point> = self.points.iter().map(|p| p.at).collect();
        let mesh = cdt::triangulate(outline, holes, &points, &segments)?;
        let mut problems = Vec::new();
        for p in &self.points {
            if mesh.index_of(p.at).is_none() {
                problems.push(format!(
                    "O ponto de cota em ({:.2}; {:.2}) ficou fora do piso.",
                    p.at.x, -p.at.y
                ));
            }
        }
        let z: Vec<f64> = mesh
            .points
            .iter()
            .map(|q| {
                if let Some(spot) = self.points.iter().find(|s| s.at.distance(*q) < 1e-4) {
                    return spot.offset_m;
                }
                for line in &self.lines {
                    if distance_to_segment(*q, line.a, line.b) < 1e-4 {
                        let length = line.a.distance(line.b).max(1e-9);
                        let t = (q.distance(line.a) / length).clamp(0.0, 1.0);
                        return line.offset_a_m + (line.offset_b_m - line.offset_a_m) * t;
                    }
                }
                0.0
            })
            .collect();
        let mut surface = ShapeSurface {
            lowest_m: z.iter().copied().fold(0.0, f64::min),
            highest_m: z.iter().copied().fold(0.0, f64::max),
            ..ShapeSurface::default()
        };
        let mut layer = 0.0;
        for t in &mesh.triangles {
            let corners = [
                (mesh.points[t[0]], z[t[0]]),
                (mesh.points[t[1]], z[t[1]]),
                (mesh.points[t[2]], z[t[2]]),
            ];
            let [(a, za), (b, zb), (c, zc)] = corners;
            let (e1, e2) = (b.minus(a), c.minus(a));
            let det = e1.cross(e2);
            let area = (det * 0.5).abs();
            surface.area_m2 += area;
            if det.abs() > 1e-12 {
                let (d1, d2) = (zb - za, zc - za);
                let grad = Point::new((d1 * e2.y - d2 * e1.y) / det, (e1.x * d2 - e2.x * d1) / det);
                let percent = grad.length() * 100.0;
                if percent > 0.05 && area > 0.3 {
                    surface.slopes.push(SpotSlope {
                        at: Point::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0),
                        downhill: grad.normalized().map_or(Point::ORIGIN, |g| g.scaled(-1.0)),
                        percent,
                    });
                }
            }
            if let Some(base) = self.variable_layer_m {
                layer += area * (base + (za + zb + zc) / 3.0);
            }
            surface.triangles.push(corners);
        }
        if let Some(base) = self.variable_layer_m {
            let thinnest = base + surface.lowest_m;
            if thinnest < 0.0 {
                problems.push(format!(
                    "A camada variável ficaria com {:.1} cm no ponto mais baixo: aumente a espessura ou rebaixe a laje.",
                    thinnest * 100.0
                ));
            }
            surface.layer_m3 = Some(layer);
            surface.thinnest_m = Some(thinnest);
        }
        surface.problems = problems;
        Ok(surface)
    }
}

impl Project {
    /// The outline and holes shape edit `edit` works over: its room's (or
    /// its own) outline less the shafts through it.
    pub fn shape_edit_region(
        &self,
        edit: &ShapeEdit,
    ) -> Result<(Vec<Point>, Vec<Vec<Point>>), String> {
        let outline = match edit.room_id {
            Some(id) => {
                let room = self
                    .rooms
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or("Cômodo da edição de forma não encontrado.")?;
                self.room_usable_polygon(room)
                    .or_else(|| self.room_polygon(room))
                    .ok_or("O cômodo não tem contorno fechado.")?
            }
            None => edit.outline.clone(),
        };
        let holes = self.shaft_holes_inside(&outline);
        Ok((outline, holes))
    }

    /// Solves shape edit `id`.
    pub fn solve_shape_edit(&self, id: u64) -> Result<ShapeSurface, String> {
        let edit = self
            .shape_edits
            .iter()
            .find(|e| e.id == id)
            .ok_or("Edição de forma não encontrada.")?;
        let (outline, holes) = self.shape_edit_region(edit)?;
        edit.solve(&outline, &holes)
    }

    /// Adds a shape edit, returning its id.
    pub fn add_shape_edit(&mut self, mut edit: ShapeEdit) -> Result<u64, String> {
        let (outline, holes) = self.shape_edit_region(&edit)?;
        edit.solve(&outline, &holes)?;
        edit.id = self.id();
        let id = edit.id;
        self.shape_edits.push(edit);
        Ok(id)
    }

    /// Changes shape edit `id` through `change`, kept only if it still solves.
    pub fn edit_shape_edit(
        &mut self,
        id: u64,
        change: impl FnOnce(&mut ShapeEdit),
    ) -> Result<(), String> {
        let mut edit = self
            .shape_edits
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or("Edição de forma não encontrada.")?;
        change(&mut edit);
        edit.id = id;
        let (outline, holes) = self.shape_edit_region(&edit)?;
        edit.solve(&outline, &holes)?;
        if let Some(slot) = self.shape_edits.iter_mut().find(|e| e.id == id) {
            *slot = edit;
        }
        Ok(())
    }

    /// Break lines and spot slope arrows of every shape edit, with the
    /// slope labels.
    pub fn shape_edit_marks(&self) -> (Vec<PlanMark>, Vec<(Point, String)>) {
        let mut marks = Vec::new();
        let mut labels = Vec::new();
        for edit in &self.shape_edits {
            let Ok(surface) = self.solve_shape_edit(edit.id) else {
                continue;
            };
            for line in &edit.lines {
                marks.push(PlanMark {
                    a: line.a,
                    b: line.b,
                    style: MarkStyle::Ridge,
                });
            }
            for slope in &surface.slopes {
                marks.extend(arrow_marks(slope.at, slope.downhill, 0.5));
                labels.push((slope.at, format!("{:.1}%", slope.percent).replace('.', ",")));
            }
        }
        (marks, labels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Vec<Point> {
        vec![
            Point::new(0.0, 0.0),
            Point::new(w, 0.0),
            Point::new(w, h),
            Point::new(0.0, h),
        ]
    }

    #[test]
    fn a_lowered_point_makes_four_slopes_and_a_variable_layer() {
        let edit = ShapeEdit {
            id: 1,
            name: String::new(),
            outline: rect(4.0, 4.0),
            room_id: None,
            points: vec![SpotPoint {
                at: Point::new(2.0, 2.0),
                offset_m: -0.04,
            }],
            lines: Vec::new(),
            variable_layer_m: Some(0.05),
        };
        let surface = edit.solve(&edit.outline, &[]).unwrap();
        assert_eq!(surface.triangles.len(), 4);
        assert!((surface.area_m2 - 16.0).abs() < 1e-9);
        assert!((surface.lowest_m + 0.04).abs() < 1e-12);
        assert_eq!(surface.slopes.len(), 4);
        assert!(
            surface
                .slopes
                .iter()
                .all(|s| (s.percent - 2.0).abs() < 1e-6)
        );
        // Layer: 16 m² × 5 cm less the pyramid (16 × 0.04 / 3).
        let expected = 16.0 * 0.05 - 16.0 * 0.04 / 3.0;
        assert!((surface.layer_m3.unwrap() - expected).abs() < 1e-9);
        assert!((surface.offset_at(Point::new(2.0, 2.0)).unwrap() + 0.04).abs() < 1e-9);
        assert!(surface.problems.is_empty());
    }

    #[test]
    fn a_break_line_sets_a_ramp_and_thin_layers_are_reported() {
        let edit = ShapeEdit {
            id: 1,
            name: String::new(),
            outline: rect(6.0, 2.0),
            room_id: None,
            points: Vec::new(),
            lines: vec![BreakLine {
                a: Point::new(3.0, 0.0),
                b: Point::new(3.0, 2.0),
                offset_a_m: -0.10,
                offset_b_m: -0.10,
            }],
            variable_layer_m: Some(0.05),
        };
        let surface = edit.solve(&edit.outline, &[]).unwrap();
        assert!((surface.lowest_m + 0.10).abs() < 1e-12);
        assert!(!surface.problems.is_empty());
        let mid = surface.offset_at(Point::new(1.5, 1.0)).unwrap();
        assert!((mid + 0.05).abs() < 1e-9, "{mid}");
    }
}
