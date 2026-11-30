//! Conceptual masses (T-29): an extrusion or a loft between a base and a
//! top outline, cut into mass floors by storey height, giving at once the
//! gross floor area, the floor area ratio (*coeficiente de aproveitamento*)
//! and the site coverage (*taxa de ocupação*) against the lot; then walls,
//! floor (a room) and roof made from its faces, kept linked so "update to
//! face" carries a changed mass into them.

use serde::{Deserialize, Serialize};

use super::{
    families::mesh::resample,
    geometry::{Point, polygon_area, polygon_is_simple},
    model::Project,
    roof::{MarkStyle, PlanMark, SkeletonRoof},
};

/// A conceptual mass.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mass {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    pub outline: Vec<Point>,
    /// Top outline for a loft (same outline when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Vec<Point>>,
    #[serde(default)]
    pub base_m: f64,
    pub height_m: f64,
    /// Storey height of the mass floors, metres.
    pub floor_height_m: f64,
    /// Walls made from its vertical faces: (edge, wall id).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub face_walls: Vec<(usize, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_room: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_roof: Option<u64>,
}

/// Areas of a mass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MassStudy {
    /// (level above the base, area) of each mass floor.
    pub floors: Vec<(f64, f64)>,
    pub gross_area_m2: f64,
    pub footprint_m2: f64,
    pub volume_m3: f64,
    /// Against the lot (`None` without a lot).
    pub floor_area_ratio: Option<f64>,
    pub coverage: Option<f64>,
}

impl Mass {
    pub fn check(&self) -> Result<(), String> {
        if self.outline.len() < 3
            || !polygon_is_simple(&self.outline)
            || polygon_area(&self.outline) < 0.5
        {
            return Err("A massa precisa de um contorno simples com área.".to_owned());
        }
        if let Some(top) = &self.top
            && (top.len() < 3 || !polygon_is_simple(top))
        {
            return Err("O contorno do topo precisa ser simples.".to_owned());
        }
        if !(0.5..=500.0).contains(&self.height_m) || !(2.0..=10.0).contains(&self.floor_height_m) {
            return Err("Altura de 0,5 a 500 m e pé-direito de 2 a 10 m.".to_owned());
        }
        Ok(())
    }

    /// The outline at `t` (0 base, 1 top) of the loft.
    pub fn outline_at(&self, t: f64) -> Vec<Point> {
        let Some(top) = &self.top else {
            return self.outline.clone();
        };
        let n = self.outline.len().max(top.len()).max(16);
        let pts = |p: &[Point]| p.iter().map(|q| [q.x, q.y]).collect::<Vec<_>>();
        let (a, b) = (resample(&pts(&self.outline), n), resample(&pts(top), n));
        a.iter()
            .zip(&b)
            .map(|(p, q)| Point::new(p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t))
            .collect()
    }

    /// Mass floors and areas, against `lot_m2`.
    pub fn study(&self, lot_m2: Option<f64>) -> MassStudy {
        let mut study = MassStudy {
            footprint_m2: polygon_area(&self.outline),
            ..MassStudy::default()
        };
        let mut level = 0.0;
        while level < self.height_m - 1e-6 {
            let area = polygon_area(&self.outline_at(level / self.height_m));
            study.floors.push((level, area));
            study.gross_area_m2 += area;
            level += self.floor_height_m;
        }
        // Prismoid volume (Simpson) of the loft.
        let mid = polygon_area(&self.outline_at(0.5));
        let top = polygon_area(&self.outline_at(1.0));
        study.volume_m3 = self.height_m / 6.0 * (study.footprint_m2 + 4.0 * mid + top);
        if let Some(lot) = lot_m2.filter(|a| *a > 1e-6) {
            study.floor_area_ratio = Some(study.gross_area_m2 / lot);
            study.coverage = Some(study.footprint_m2 / lot);
        }
        study
    }
}

impl Project {
    /// The lot area: the terrain outline.
    pub fn lot_area(&self) -> Option<f64> {
        self.terrain
            .as_ref()
            .map(|t| t.area())
            .filter(|a| *a > 1e-6)
    }

    /// Adds a mass, returning its id.
    pub fn add_mass(&mut self, mut mass: Mass) -> Result<u64, String> {
        mass.check()?;
        mass.id = self.id();
        let id = mass.id;
        self.masses.push(mass);
        Ok(id)
    }

    /// Walls and a room on the mass's base outline (Wall and Floor by
    /// Face), linked to it.
    pub fn mass_walls_and_floor(&mut self, id: u64) -> Result<(usize, u64), String> {
        let mass = self
            .masses
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or("Massa não encontrada.")?;
        if !mass.face_walls.is_empty() {
            return Err("As faces dessa massa já têm paredes: use atualizar.".to_owned());
        }
        let before: Vec<u64> = self.walls.iter().map(|w| w.id).collect();
        let room = self.add_polygon_room(
            &mass.outline,
            if mass.name.is_empty() {
                "Massa"
            } else {
                &mass.name
            },
        )?;
        let new_walls: Vec<(Point, Point, u64)> = self
            .walls
            .iter()
            .filter(|w| !before.contains(&w.id))
            .map(|w| (w.start, w.end, w.id))
            .collect();
        let n = mass.outline.len();
        let mut links = Vec::new();
        for edge in 0..n {
            let (a, b) = (mass.outline[edge], mass.outline[(edge + 1) % n]);
            if let Some((_, _, wall)) = new_walls.iter().find(|(s, e, _)| {
                (s.distance(a) < 0.05 && e.distance(b) < 0.05)
                    || (s.distance(b) < 0.05 && e.distance(a) < 0.05)
            }) {
                links.push((edge, *wall));
            }
        }
        if let Some(slot) = self.masses.iter_mut().find(|m| m.id == id) {
            slot.face_walls = links.clone();
            slot.face_room = Some(room);
        }
        for (_, wall) in &links {
            let _ = self.set_wall_height(*wall, Some(mass.floor_height_m.min(mass.height_m)), None);
        }
        Ok((links.len(), room))
    }

    /// A free-form roof on the mass's top outline (Roof by Face), linked.
    pub fn mass_roof(&mut self, id: u64, pitch_percent: f64) -> Result<u64, String> {
        let mass = self
            .masses
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or("Massa não encontrada.")?;
        let mut roof = SkeletonRoof::new(mass.outline_at(1.0));
        roof.pitch_percent = pitch_percent;
        roof.eave_m = (mass.base_m + mass.height_m).max(1.5);
        roof.overhang_m = 0.0;
        let roof_id = self.add_skeleton_roof(roof)?;
        if let Some(slot) = self.masses.iter_mut().find(|m| m.id == id) {
            slot.face_roof = Some(roof_id);
        }
        Ok(roof_id)
    }

    /// Update to Face: moves the linked walls onto the mass's edges and
    /// the linked roof onto its top. Returns what could not follow.
    pub fn update_mass_faces(&mut self, id: u64) -> Result<Vec<String>, String> {
        let mass = self
            .masses
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or("Massa não encontrada.")?;
        mass.check()?;
        let mut problems = Vec::new();
        let n = mass.outline.len();
        for (edge, wall) in &mass.face_walls {
            if *edge >= n {
                problems.push(format!(
                    "A face {edge} não existe mais: a parede {wall} ficou como estava."
                ));
                continue;
            }
            let (a, b) = (mass.outline[*edge], mass.outline[(edge + 1) % n]);
            match self.walls.iter_mut().find(|w| w.id == *wall) {
                Some(w) => {
                    w.start = a;
                    w.end = b;
                }
                None => problems.push(format!("A parede {wall} foi apagada.")),
            }
        }
        if let Some(roof) = mass.face_roof {
            let top = mass.outline_at(1.0);
            let eave = (mass.base_m + mass.height_m).max(1.5);
            if let Err(e) = self.edit_skeleton_roof(roof, |r| {
                r.outline = top;
                r.eave_m = eave;
            }) {
                problems.push(format!("Telhado {roof}: {e}"));
            }
        }
        Ok(problems)
    }

    /// Outlines of the masses and their floors, for the plan.
    pub fn mass_marks(&self) -> Vec<PlanMark> {
        let mut out = Vec::new();
        for mass in &self.masses {
            for (t, style) in [(0.0, MarkStyle::Eave), (1.0, MarkStyle::Wall)] {
                let ring = mass.outline_at(t);
                let n = ring.len();
                for i in 0..n {
                    out.push(PlanMark {
                        a: ring[i],
                        b: ring[(i + 1) % n],
                        style,
                    });
                }
                if mass.top.is_none() {
                    break;
                }
            }
        }
        out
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
    fn mass_floors_give_area_ratio_and_coverage() {
        let mass = Mass {
            id: 0,
            name: String::new(),
            outline: rect(10.0, 12.0),
            top: None,
            base_m: 0.0,
            height_m: 9.0,
            floor_height_m: 3.0,
            face_walls: Vec::new(),
            face_room: None,
            face_roof: None,
        };
        let study = mass.study(Some(360.0));
        assert_eq!(study.floors.len(), 3);
        assert!((study.gross_area_m2 - 360.0).abs() < 1e-9);
        assert!((study.floor_area_ratio.unwrap() - 1.0).abs() < 1e-9);
        assert!((study.coverage.unwrap() - 120.0 / 360.0).abs() < 1e-9);
        assert!((study.volume_m3 - 1080.0).abs() < 1e-6);
        // A loft narrowing to half the width.
        let loft = Mass {
            top: Some(rect(5.0, 12.0)),
            ..mass.clone()
        };
        let s = loft.study(None);
        assert!(s.gross_area_m2 < 360.0 && s.gross_area_m2 > 180.0);
    }

    #[test]
    fn faces_make_walls_floor_and_roof_that_follow_the_mass() {
        let mut project = Project::default();
        let id = project
            .add_mass(Mass {
                id: 0,
                name: "Bloco".to_owned(),
                outline: rect(10.0, 8.0),
                top: None,
                base_m: 0.0,
                height_m: 3.0,
                floor_height_m: 3.0,
                face_walls: Vec::new(),
                face_room: None,
                face_roof: None,
            })
            .unwrap();
        let (walls, room) = project.mass_walls_and_floor(id).unwrap();
        assert_eq!(walls, 4);
        assert!(project.rooms.iter().any(|r| r.id == room));
        let roof = project.mass_roof(id, 30.0).unwrap();
        // Stretch the mass and update to face.
        project.masses[0].outline = rect(12.0, 8.0);
        assert!(project.update_mass_faces(id).unwrap().is_empty());
        let room = project.rooms.iter().find(|r| r.id == room).unwrap().clone();
        assert!((project.room_area(&room).unwrap() - 96.0).abs() < 1e-6);
        let r = project
            .skeleton_roofs
            .iter()
            .find(|r| r.id == roof)
            .unwrap();
        assert!((polygon_area(&r.outline) - 96.0).abs() < 1e-9);
    }
}
