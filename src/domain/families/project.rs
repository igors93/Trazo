//! Families in the project (T-27): instances placed free, in a wall (the
//! hole follows the family: changing `Largura` or `Altura` of a window
//! resizes its opening, plan symbol, schedule and 3D), or on a face (wall
//! side, ceiling, floor); plan symbols; world meshes and OBJ; the person's
//! favourite families kept between projects.

use serde::{Deserialize, Serialize};

use super::{Detail, Evaluated, Family, FamilyCategory, PlacedConnector, catalog, csg::P3};
use crate::domain::{
    geometry::Point,
    model::{OpeningKind, Project},
    roof::{MarkStyle, PlanMark},
};

/// Triangles of each solid, by name.
pub type NamedTriangles = Vec<(String, Vec<[P3; 3]>)>;

/// Where a face-placed family sits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "face", rename_all = "snake_case")]
pub enum FaceHost {
    /// On one side of a wall, facing out of it.
    WallSide { wall: u64, outside: bool },
    /// Hanging from the ceiling of the storey.
    Ceiling,
    /// Standing on the floor.
    Floor,
}

/// A placed family.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FamilyInstance {
    pub id: u64,
    pub family: String,
    #[serde(default)]
    pub type_name: String,
    /// Plan position of the family's origin, metres.
    pub position: Point,
    #[serde(default)]
    pub elevation_m: f64,
    #[serde(default)]
    pub rotation_deg: f64,
    /// The opening it cuts, for windows and doors in a wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<FaceHost>,
    /// Instance parameter values, mm.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<(String, f64)>,
}

/// One schedule row of a family instance.
#[derive(Clone, Debug, PartialEq)]
pub struct FamilyRow {
    pub id: u64,
    pub family: String,
    pub type_name: String,
    pub category: FamilyCategory,
    pub values: Vec<(String, f64)>,
}

/// World-space evaluated connector of a placed family instance.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldConnector {
    pub placed: PlacedConnector,
    /// Plan coordinates (metres) in the model's XY frame (`None` if no local `at`).
    pub position_m: Option<Point>,
    /// World elevation (metres, active floor base + local z), `None` if no local `at`.
    pub z_m: Option<f64>,
    /// Rotated direction vector in plan-world axes.
    pub direction: Option<[f64; 3]>,
}

impl Project {
    /// The family called `name`: the project's own first, then the catalogue.
    pub fn family_definition(&self, name: &str) -> Option<Family> {
        self.families
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
            .cloned()
            .or_else(|| catalog::family_named(name))
    }

    /// Works instance `inst` out.
    pub fn evaluate_instance(
        &self,
        inst: &FamilyInstance,
        detail: Detail,
    ) -> Result<Evaluated, String> {
        let family = self
            .family_definition(&inst.family)
            .ok_or_else(|| format!("Família '{}' não encontrada.", inst.family))?;
        family.evaluate(&inst.type_name, &inst.values, detail, &|n| {
            self.family_definition(n)
        })
    }

    /// Plan origin, elevation and rotation of an instance (hosted ones
    /// follow their opening).
    pub(crate) fn instance_frame(
        &self,
        inst: &FamilyInstance,
        ev: &Evaluated,
    ) -> (Point, f64, f64) {
        if let Some(opening) = inst
            .opening_id
            .and_then(|id| self.openings.iter().find(|o| o.id == id))
            && let Some(wall) = self.walls.iter().find(|w| w.id == opening.wall_id)
        {
            let dir = wall.end.minus(wall.start);
            let length = dir.length().max(1e-9);
            let unit = dir.scaled(1.0 / length);
            let width = ev.cut.map_or(opening.width(), |c| c.0 / 1000.0);
            let left = wall
                .start
                .translated(unit.scaled(opening.t * length - width / 2.0));
            return (left, opening.sill(), unit.y.atan2(unit.x).to_degrees());
        }
        (inst.position, inst.elevation_m, inst.rotation_deg)
    }

    fn library_fn(&self) -> impl Fn(&str) -> Option<Family> + '_ {
        |n| self.family_definition(n)
    }

    /// Places `family` free at `position`, returning the instance id.
    pub fn place_family(
        &mut self,
        family: &str,
        type_name: &str,
        position: Point,
        rotation_deg: f64,
        values: Vec<(String, f64)>,
    ) -> Result<u64, String> {
        let definition = self
            .family_definition(family)
            .ok_or_else(|| format!("Família '{family}' não encontrada."))?;
        if definition.category.hosted() {
            return Err("Janelas e portas vão numa parede: use o id da parede.".to_owned());
        }
        definition.evaluate(type_name, &values, Detail::Coarse, &self.library_fn())?;
        let id = self.id();
        self.family_instances.push(FamilyInstance {
            id,
            family: definition.name,
            type_name: type_name.to_owned(),
            position,
            elevation_m: 0.0,
            rotation_deg,
            opening_id: None,
            face: None,
            values,
        });
        Ok(id)
    }

    /// Places a window or door family in wall `wall` at `t` (0..1 along
    /// it): the opening comes from the family's hole.
    pub fn place_family_in_wall(
        &mut self,
        family: &str,
        type_name: &str,
        wall: u64,
        t: f64,
        values: Vec<(String, f64)>,
    ) -> Result<u64, String> {
        let definition = self
            .family_definition(family)
            .ok_or_else(|| format!("Família '{family}' não encontrada."))?;
        let ev = definition.evaluate(type_name, &values, Detail::Coarse, &self.library_fn())?;
        let (w, h, sill) = ev.cut.ok_or("Essa família não recorta parede.")?;
        let kind = match definition.category {
            FamilyCategory::Door => OpeningKind::Door,
            _ => OpeningKind::Window,
        };
        let opening = self
            .add_opening_sized(wall, kind, t, Some(w / 1000.0))
            .ok_or("A janela ou porta não cabe nesse ponto da parede.")?;
        let sill = (kind == OpeningKind::Window).then_some(sill / 1000.0);
        if let Err(e) = self.set_opening_heights(opening, Some(h / 1000.0), sill) {
            self.openings.retain(|o| o.id != opening);
            return Err(e);
        }
        let id = self.id();
        self.family_instances.push(FamilyInstance {
            id,
            family: definition.name,
            type_name: type_name.to_owned(),
            position: Point::ORIGIN,
            elevation_m: 0.0,
            rotation_deg: 0.0,
            opening_id: Some(opening),
            face: None,
            values,
        });
        Ok(id)
    }

    /// Places `family` on a face: a wall side (at the point of it nearest
    /// `position`), the ceiling or the floor.
    pub fn place_family_on_face(
        &mut self,
        family: &str,
        type_name: &str,
        face: FaceHost,
        position: Point,
        values: Vec<(String, f64)>,
    ) -> Result<u64, String> {
        let id = self.place_family(family, type_name, position, 0.0, values)?;
        let inst = self
            .family_instances
            .iter()
            .find(|i| i.id == id)
            .cloned()
            .ok_or("Instância sumiu.")?;
        let ev = self.evaluate_instance(&inst, Detail::Coarse)?;
        let top = ev
            .triangles()
            .flat_map(|t| t.iter().map(|p| p[2]))
            .chain(ev.connectors.iter().filter_map(|c| c.at_mm.map(|p| p[2])))
            .fold(0.0, f64::max)
            / 1000.0;
        let (position, elevation, rotation) = match face {
            FaceHost::Floor => (position, 0.0, 0.0),
            FaceHost::Ceiling => (position, (self.wall_height - top).max(0.0), 0.0),
            FaceHost::WallSide { wall, outside } => {
                let w = self
                    .walls
                    .iter()
                    .find(|w| w.id == wall)
                    .ok_or("Parede não encontrada.")?;
                let (on, _) =
                    crate::domain::geometry::nearest_point_on_segment(position, w.start, w.end);
                let dir = w
                    .end
                    .minus(w.start)
                    .normalized()
                    .ok_or("Parede sem comprimento.")?;
                let normal = Point::new(-dir.y, dir.x).scaled(if outside { -1.0 } else { 1.0 });
                let at = on.translated(normal.scaled(w.thickness() / 2.0));
                // Family y points away from the face.
                (
                    at,
                    inst.elevation_m,
                    normal.y.atan2(normal.x).to_degrees() - 90.0,
                )
            }
        };
        if let Some(slot) = self.family_instances.iter_mut().find(|i| i.id == id) {
            slot.position = position;
            slot.elevation_m = elevation;
            slot.rotation_deg = rotation;
            slot.face = Some(face);
        }
        Ok(id)
    }

    /// Changes instance `id`'s type and parameter values; a hosted family's
    /// opening follows.
    pub fn set_family_instance(
        &mut self,
        id: u64,
        type_name: Option<String>,
        values: Vec<(String, f64)>,
    ) -> Result<(), String> {
        let mut inst = self
            .family_instances
            .iter()
            .find(|i| i.id == id)
            .cloned()
            .ok_or("Instância de família não encontrada.")?;
        if let Some(t) = type_name {
            inst.type_name = t;
        }
        for (k, v) in values {
            inst.values.retain(|(n, _)| !n.eq_ignore_ascii_case(&k));
            inst.values.push((k, v));
        }
        let ev = self.evaluate_instance(&inst, Detail::Coarse)?;
        if let (Some(opening), Some((w, h, sill))) = (inst.opening_id, ev.cut) {
            self.update_opening_width(opening, w / 1000.0)?;
            let is_window = self
                .openings
                .iter()
                .any(|o| o.id == opening && o.kind == OpeningKind::Window);
            self.set_opening_heights(
                opening,
                Some(h / 1000.0),
                is_window.then_some(sill / 1000.0),
            )?;
        }
        if let Some(slot) = self.family_instances.iter_mut().find(|i| i.id == id) {
            *slot = inst;
        }
        Ok(())
    }

    /// Re-applies every hosted family's hole to its opening (after the
    /// family itself was edited). Returns what could not follow.
    pub fn sync_family_openings(&mut self) -> Vec<String> {
        let hosted: Vec<FamilyInstance> = self
            .family_instances
            .iter()
            .filter(|i| i.opening_id.is_some())
            .cloned()
            .collect();
        let mut problems = Vec::new();
        for inst in hosted {
            if let Err(e) = self.set_family_instance(inst.id, None, Vec::new()) {
                problems.push(format!("{} ({}): {e}", inst.family, inst.id));
            }
        }
        problems
    }

    /// Removes instance `id` and the opening it cut.
    pub fn remove_family_instance(&mut self, id: u64) -> bool {
        let Some(inst) = self.family_instances.iter().find(|i| i.id == id).cloned() else {
            return false;
        };
        if let Some(opening) = inst.opening_id {
            self.openings.retain(|o| o.id != opening);
        }
        self.family_instances.retain(|i| i.id != id);
        true
    }

    pub(crate) fn to_world(origin: Point, rotation_deg: f64, x: f64, y: f64) -> Point {
        let (s, c) = rotation_deg.to_radians().sin_cos();
        let (x, y) = (x / 1000.0, y / 1000.0);
        Point::new(origin.x + x * c - y * s, origin.y + x * s + y * c)
    }

    /// Evaluates every typed connector of `inst` transformed into world metres.
    pub fn instance_connectors(
        &self,
        inst: &FamilyInstance,
    ) -> Result<Vec<WorldConnector>, String> {
        let ev = self.evaluate_instance(inst, Detail::Coarse)?;
        let (origin, elevation, rotation) = self.instance_frame(inst, &ev);
        let floor_z = self.active_floor().map_or(0.0, |lvl| lvl.elevation_m);
        let (s, c) = rotation.to_radians().sin_cos();
        Ok(ev
            .connectors
            .into_iter()
            .map(|placed| {
                let (position_m, z_m) = match placed.at_mm {
                    Some(p) => (
                        Some(Self::to_world(origin, rotation, p[0], p[1])),
                        Some(floor_z + elevation + p[2] / 1000.0),
                    ),
                    None => (None, None),
                };
                let direction = placed
                    .direction
                    .map(|d| [d[0] * c - d[1] * s, d[0] * s + d[1] * c, d[2]]);
                WorldConnector {
                    placed,
                    position_m,
                    z_m,
                    direction,
                }
            })
            .collect())
    }

    /// Plan symbols of every instance at `detail`.
    pub fn family_marks(&self, detail: Detail) -> Vec<PlanMark> {
        let mut out = Vec::new();
        for inst in &self.family_instances {
            let Ok(ev) = self.evaluate_instance(inst, detail) else {
                continue;
            };
            let (origin, _, rotation) = self.instance_frame(inst, &ev);
            for (a, b) in &ev.symbol {
                out.push(PlanMark {
                    a: Self::to_world(origin, rotation, a[0], a[1]),
                    b: Self::to_world(origin, rotation, b[0], b[1]),
                    style: MarkStyle::Hip,
                });
            }
        }
        out
    }

    /// World triangles of instance `id`, metres (x, y in plan, z up).
    pub fn family_world_triangles(&self, id: u64) -> Result<NamedTriangles, String> {
        let inst = self
            .family_instances
            .iter()
            .find(|i| i.id == id)
            .ok_or("Instância de família não encontrada.")?;
        let ev = self.evaluate_instance(inst, Detail::Fine)?;
        let (origin, elevation, rotation) = self.instance_frame(inst, &ev);
        let place = |p: P3| {
            let q = Self::to_world(origin, rotation, p[0], p[1]);
            [q.x, q.y, elevation + p[2] / 1000.0]
        };
        Ok(ev
            .solids
            .iter()
            .map(|(name, _, tris)| {
                (
                    name.clone(),
                    tris.iter()
                        .map(|t| [place(t[0]), place(t[1]), place(t[2])])
                        .collect(),
                )
            })
            .collect())
    }

    /// Wavefront OBJ of instances `ids` (every one when empty).
    pub fn family_obj(&self, ids: &[u64]) -> Result<String, String> {
        let mut out = String::from("# Trazo — famílias paramétricas\n");
        let mut base = 1;
        for inst in &self.family_instances {
            if !ids.is_empty() && !ids.contains(&inst.id) {
                continue;
            }
            for (name, tris) in self.family_world_triangles(inst.id)? {
                out.push_str(&format!(
                    "o {}_{}_{}\n",
                    inst.family.replace(' ', "_"),
                    inst.id,
                    name.replace(' ', "_")
                ));
                for t in &tris {
                    for p in t {
                        // OBJ is y-up: plan y runs south, so it becomes -z.
                        out.push_str(&format!("v {:.4} {:.4} {:.4}\n", p[0], p[2], p[1]));
                    }
                }
                for k in 0..tris.len() {
                    let i = base + 3 * k;
                    out.push_str(&format!("f {} {} {}\n", i, i + 1, i + 2));
                }
                base += 3 * tris.len();
            }
        }
        Ok(out)
    }

    /// Schedule rows: every instance with its parameter values.
    pub fn family_rows(&self) -> Vec<FamilyRow> {
        self.family_instances
            .iter()
            .filter_map(|inst| {
                let family = self.family_definition(&inst.family)?;
                let ev = self.evaluate_instance(inst, Detail::Coarse).ok()?;
                Some(FamilyRow {
                    id: inst.id,
                    family: family.name,
                    type_name: if inst.type_name.is_empty() {
                        family
                            .types
                            .first()
                            .map(|t| t.name.clone())
                            .unwrap_or_default()
                    } else {
                        inst.type_name.clone()
                    },
                    category: family.category,
                    values: family
                        .parameters
                        .iter()
                        .filter_map(|p| ev.values.get(&p.name).map(|v| (p.name.clone(), *v)))
                        .collect(),
                })
            })
            .collect()
    }
}

fn favourites_path() -> std::path::PathBuf {
    crate::io::data_dir().join("familias-favoritas.json")
}

/// The person's favourite families, kept between projects.
pub fn favourites() -> Vec<String> {
    std::fs::read_to_string(favourites_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Marks or unmarks `name` as a favourite.
pub fn set_favourite(name: &str, favourite: bool) -> Result<Vec<String>, String> {
    let mut list = favourites();
    list.retain(|n| !n.eq_ignore_ascii_case(name));
    if favourite {
        list.push(name.to_owned());
    }
    let path = favourites_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    crate::io::publish::atomic_write(&path, text.as_bytes())?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widening_a_window_resizes_its_opening_symbol_and_schedule() {
        let mut project = Project::default();
        project
            .add_polygon_room(
                &[
                    Point::new(0.0, 0.0),
                    Point::new(6.0, 0.0),
                    Point::new(6.0, 4.0),
                    Point::new(0.0, 4.0),
                ],
                "Sala",
            )
            .unwrap();
        let wall = project.walls[0].id;
        let id = project
            .place_family_in_wall("Janela de correr 2 folhas", "", wall, 0.5, Vec::new())
            .unwrap();
        let opening = project.family_instances[0].opening_id.unwrap();
        let width = |p: &Project| p.openings.iter().find(|o| o.id == opening).unwrap().width();
        assert!((width(&project) - 1.2).abs() < 1e-9);
        project
            .set_family_instance(
                id,
                None,
                vec![
                    ("Largura".to_owned(), 1500.0),
                    ("Altura".to_owned(), 1200.0),
                ],
            )
            .unwrap();
        assert!((width(&project) - 1.5).abs() < 1e-9);
        let o = project.openings.iter().find(|o| o.id == opening).unwrap();
        assert_eq!(o.height, Some(1.2));
        let span: f64 = project
            .family_marks(Detail::Coarse)
            .iter()
            .map(|m| m.a.distance(m.b))
            .fold(0.0, f64::max);
        assert!((span - 1.5).abs() < 1e-6, "{span}");
        let row = &project.family_rows()[0];
        assert!(
            row.values
                .iter()
                .any(|(n, v)| n == "Largura" && *v == 1500.0)
        );
        let obj = project.family_obj(&[]).unwrap();
        assert!(obj.contains("Vidro") && obj.contains("\nf "));
        assert!(project.remove_family_instance(id));
        assert!(!project.openings.iter().any(|o| o.id == opening));
    }

    #[test]
    fn a_light_hangs_from_the_ceiling() {
        let mut project = Project::default();
        let id = project
            .place_family_on_face(
                "Luminária pendente",
                "",
                FaceHost::Ceiling,
                Point::new(2.0, 2.0),
                Vec::new(),
            )
            .unwrap();
        let inst = project
            .family_instances
            .iter()
            .find(|i| i.id == id)
            .unwrap();
        assert!(
            (inst.elevation_m - (project.wall_height - 0.82)).abs() < 1e-9,
            "{}",
            inst.elevation_m
        );
        assert!(
            project
                .place_family(
                    "Janela de correr 2 folhas",
                    "",
                    Point::ORIGIN,
                    0.0,
                    Vec::new()
                )
                .is_err()
        );
    }
}
