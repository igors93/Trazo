//! Editing aids of the desktop (T-21): pinned elements that refuse to move
//! or go (`PN`/`UP`: axes, limits, columns), matching properties from one
//! element to others (`MA`), taking a member out of a group, and repeating
//! details (a brick, block or tile drawn again and again along a line, as
//! in a section).

use serde::{Deserialize, Serialize};

use super::{element::Element, geometry::Point, model::Project};

/// Most symbols one repeating detail draws.
const MAX_REPEATS: usize = 2_000;

/// What a repeating detail repeats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailSymbol {
    /// A brick or block in section: a rectangle with a diagonal.
    #[default]
    Brick,
    /// A roof tile: an arc over the line.
    Tile,
    /// A post or bar: a small filled circle.
    Bar,
    /// A batten: a short tick across the line.
    Tick,
}

impl DetailSymbol {
    pub const ALL: [DetailSymbol; 4] = [
        DetailSymbol::Brick,
        DetailSymbol::Tile,
        DetailSymbol::Bar,
        DetailSymbol::Tick,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DetailSymbol::Brick => "Tijolo/bloco",
            DetailSymbol::Tile => "Telha",
            DetailSymbol::Bar => "Barra/estaca",
            DetailSymbol::Tick => "Sarrafo",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_lowercase().as_str() {
            "tijolo" | "bloco" | "brick" => Some(DetailSymbol::Brick),
            "telha" | "tile" => Some(DetailSymbol::Tile),
            "barra" | "estaca" | "bar" => Some(DetailSymbol::Bar),
            "sarrafo" | "tick" => Some(DetailSymbol::Tick),
            _ => None,
        }
    }
}

/// A symbol repeated along a line every `spacing_m`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RepeatingDetail {
    pub id: u64,
    pub start: Point,
    pub end: Point,
    pub symbol: DetailSymbol,
    /// From one symbol to the next, in metres.
    pub spacing_m: f64,
    /// The symbol's height across the line, in metres.
    pub size_m: f64,
}

impl RepeatingDetail {
    /// The symbols' lines, in plan metres.
    pub fn segments(&self) -> Vec<(Point, Point)> {
        let length = self.start.distance(self.end);
        let Some(along) = self.end.minus(self.start).normalized() else {
            return Vec::new();
        };
        if !self.spacing_m.is_finite() || self.spacing_m <= 0.0 {
            return Vec::new();
        }
        let across = Point::new(-along.y, along.x);
        let count = ((length / self.spacing_m).floor() as usize).min(MAX_REPEATS);
        let size = self.size_m;
        let mut out = Vec::new();
        for index in 0..count {
            let a = self
                .start
                .translated(along.scaled(index as f64 * self.spacing_m));
            let b = a.translated(along.scaled(self.spacing_m));
            match self.symbol {
                DetailSymbol::Brick => {
                    let (a2, b2) = (
                        a.translated(across.scaled(size)),
                        b.translated(across.scaled(size)),
                    );
                    out.extend([(a, b), (b, b2), (b2, a2), (a2, a), (a, b2)]);
                }
                DetailSymbol::Tile => {
                    let steps = 8;
                    let mut previous = a;
                    for step in 1..=steps {
                        let t = step as f64 / steps as f64;
                        let lift = (t * std::f64::consts::PI).sin() * size;
                        let point = a
                            .translated(along.scaled(t * self.spacing_m))
                            .translated(across.scaled(lift));
                        out.push((previous, point));
                        previous = point;
                    }
                }
                DetailSymbol::Bar => {
                    let centre = a
                        .translated(along.scaled(self.spacing_m * 0.5))
                        .translated(across.scaled(size * 0.5));
                    let r = size * 0.5;
                    let steps = 12;
                    for step in 0..steps {
                        let t0 = step as f64 / steps as f64 * std::f64::consts::TAU;
                        let t1 = (step + 1) as f64 / steps as f64 * std::f64::consts::TAU;
                        out.push((
                            Point::new(centre.x + r * t0.cos(), centre.y + r * t0.sin()),
                            Point::new(centre.x + r * t1.cos(), centre.y + r * t1.sin()),
                        ));
                    }
                }
                DetailSymbol::Tick => {
                    out.push((
                        a.translated(across.scaled(-size * 0.5)),
                        a.translated(across.scaled(size * 0.5)),
                    ));
                }
            }
        }
        out
    }
}

impl Project {
    pub fn is_pinned(&self, element: Element) -> bool {
        self.pinned.contains(&element)
    }

    /// `PN` / `UP`: pins or frees `elements`; returns how many changed.
    pub fn set_pinned(&mut self, elements: &[Element], pinned: bool) -> usize {
        let mut changed = 0;
        for element in elements {
            if !self.element_exists(*element) {
                continue;
            }
            let has = self.pinned.contains(element);
            if pinned && !has {
                self.pinned.push(*element);
                changed += 1;
            } else if !pinned && has {
                self.pinned.retain(|e| e != element);
                changed += 1;
            }
        }
        changed
    }

    /// The first pinned element an edit from `before` moved or removed.
    pub fn pinned_violation(&self, before: &Project) -> Option<String> {
        for element in &before.pinned {
            if !self.element_exists(*element) {
                return Some(format!(
                    "Elemento fixado ({}) não pode ser apagado; solte-o (UP) antes.",
                    element.id()
                ));
            }
            let (Some(was), Some(now)) = (
                before.element_outline(*element),
                self.element_outline(*element),
            ) else {
                continue;
            };
            let moved =
                was.len() != now.len() || was.iter().zip(&now).any(|(a, b)| !a.near(*b, 1e-6));
            if moved {
                return Some(format!(
                    "Elemento fixado ({}) não pode ser movido nem deformado; solte-o (UP) antes.",
                    element.id()
                ));
            }
        }
        None
    }

    /// Drops pins of elements that are gone.
    pub fn prune_pinned(&mut self) {
        if self.pinned.is_empty() {
            return;
        }
        let pins = std::mem::take(&mut self.pinned);
        self.pinned = pins
            .into_iter()
            .filter(|e| self.element_exists(*e))
            .collect();
    }

    /// `MA`: gives `targets` the type properties of `source` (walls: block,
    /// layers, height, layer; doors and windows: size, sill and type;
    /// rooms: hatch, fill and finishes; fixtures: size; drawings: layer).
    /// Returns how many changed.
    pub fn match_properties(
        &mut self,
        source: Element,
        targets: &[Element],
    ) -> Result<usize, String> {
        if !self.element_exists(source) {
            return Err("Elemento de origem não encontrado.".to_owned());
        }
        let mut count = 0;
        for target in targets.iter().filter(|t| **t != source) {
            if target.kind() != source.kind() {
                continue;
            }
            match (source, *target) {
                (Element::Wall(a), Element::Wall(b)) => {
                    let Some(from) = self.walls.iter().find(|w| w.id == a).cloned() else {
                        continue;
                    };
                    if let Some(to) = self.walls.iter_mut().find(|w| w.id == b) {
                        to.masonry = from.masonry.clone();
                        to.assembly = from.assembly.clone();
                        to.height_m = from.height_m;
                        to.height_end_m = from.height_end_m;
                        to.layer_id = from.layer_id;
                        count += 1;
                    }
                }
                (Element::Opening(a), Element::Opening(b)) => {
                    let Some(from) = self.openings.iter().find(|o| o.id == a).cloned() else {
                        continue;
                    };
                    if let Some(to) = self.openings.iter_mut().find(|o| o.id == b) {
                        to.kind = from.kind;
                        to.width = from.width;
                        to.height = from.height;
                        to.sill = from.sill;
                        to.door_type = from.door_type;
                        to.window_type = from.window_type;
                        count += 1;
                    }
                }
                (Element::Room(a), Element::Room(b)) => {
                    let Some(from) = self.rooms.iter().find(|r| r.id == a).cloned() else {
                        continue;
                    };
                    if let Some(to) = self.rooms.iter_mut().find(|r| r.id == b) {
                        to.hatch = from.hatch;
                        to.fill = from.fill.clone();
                        to.finishes = from.finishes.clone();
                        count += 1;
                    }
                }
                (Element::Fixture(a), Element::Fixture(b)) => {
                    let Some(from) = self.fixtures.iter().find(|f| f.id == a).copied() else {
                        continue;
                    };
                    if let Some(to) = self.fixtures.iter_mut().find(|f| f.id == b)
                        && to.kind == from.kind
                    {
                        to.width = from.width;
                        to.depth = from.depth;
                        count += 1;
                    }
                }
                (Element::Drawing(a), Element::Drawing(b)) => {
                    let Some(layer) = self.drawings.iter().find(|d| d.id == a).map(|d| d.layer_id)
                    else {
                        continue;
                    };
                    if let Some(to) = self.drawings.iter_mut().find(|d| d.id == b) {
                        to.layer_id = layer;
                        count += 1;
                    }
                }
                _ => {}
            }
        }
        if count == 0 {
            return Err("Nenhum destino do mesmo tipo da origem.".to_owned());
        }
        // Openings that grew must still fit on their walls.
        let walls: Vec<u64> = self.walls.iter().map(|w| w.id).collect();
        self.revalidate_openings_on_walls(&walls)?;
        Ok(count)
    }

    /// Takes `element` out of its group (a group of one is undone).
    pub fn exclude_from_group(&mut self, element: Element) -> Result<(), String> {
        let group = self
            .groups
            .iter_mut()
            .find(|g| g.members.contains(&element))
            .ok_or("O elemento não está em um grupo.")?;
        group.members.retain(|m| *m != element);
        self.prune_groups();
        Ok(())
    }

    /// Adds a repeating detail along `start`–`end`; returns its id.
    pub fn add_repeating_detail(
        &mut self,
        start: Point,
        end: Point,
        symbol: DetailSymbol,
        spacing_m: f64,
        size_m: f64,
    ) -> Result<u64, String> {
        if !start.is_finite() || !end.is_finite() || start.distance(end) < 0.05 {
            return Err("A linha do detalhe repetido precisa de comprimento.".to_owned());
        }
        if !spacing_m.is_finite() || !(0.01..=10.0).contains(&spacing_m) {
            return Err("O espaçamento vai de 0,01 m a 10 m.".to_owned());
        }
        if !size_m.is_finite() || !(0.005..=5.0).contains(&size_m) {
            return Err("O tamanho do símbolo vai de 0,005 m a 5 m.".to_owned());
        }
        if start.distance(end) / spacing_m > MAX_REPEATS as f64 {
            return Err("Repetições demais: aumente o espaçamento.".to_owned());
        }
        let id = self
            .repeating_details
            .iter()
            .map(|d| d.id)
            .max()
            .unwrap_or(0)
            + 1;
        self.repeating_details.push(RepeatingDetail {
            id,
            start,
            end,
            symbol,
            spacing_m,
            size_m,
        });
        Ok(id)
    }

    pub fn remove_repeating_detail(&mut self, id: u64) -> bool {
        let before = self.repeating_details.len();
        self.repeating_details.retain(|d| d.id != id);
        self.repeating_details.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::model::OpeningKind;

    #[test]
    fn pinned_elements_refuse_moves_and_deletion_until_freed() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let wall = Element::Wall(project.walls[0].id);
        assert_eq!(project.set_pinned(&[wall], true), 1);
        assert_eq!(project.set_pinned(&[wall], true), 0);
        let before = project.clone();
        project
            .move_elements(&[wall], Point::new(0.0, -0.5))
            .unwrap();
        assert!(project.pinned_violation(&before).is_some());
        let mut deleted = before.clone();
        deleted.delete_elements(&[wall]);
        assert!(deleted.pinned_violation(&before).is_some());
        let mut freed = before.clone();
        freed.set_pinned(&[wall], false);
        let snapshot = freed.clone();
        freed.move_elements(&[wall], Point::new(0.0, -0.5)).unwrap();
        assert!(freed.pinned_violation(&snapshot).is_none());
    }

    #[test]
    fn match_properties_copies_type_data_to_the_same_kind() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(6.0, 3.0), "Sala")
            .unwrap();
        let wall = project.rooms[0].wall_ids[0];
        let a = project
            .add_opening(wall, OpeningKind::Window, 0.25)
            .unwrap();
        let b = project
            .add_opening(wall, OpeningKind::Window, 0.75)
            .unwrap();
        if let Some(opening) = project.openings.iter_mut().find(|o| o.id == a) {
            opening.width = Some(1.5);
            opening.sill = Some(1.6);
        }
        let count = project
            .match_properties(
                Element::Opening(a),
                &[Element::Opening(b), Element::Wall(wall)],
            )
            .unwrap();
        assert_eq!(count, 1);
        let copied = project.openings.iter().find(|o| o.id == b).unwrap();
        assert_eq!(copied.width, Some(1.5));
        assert_eq!(copied.sill, Some(1.6));
        assert!(
            project
                .match_properties(Element::Opening(a), &[Element::Wall(wall)])
                .is_err()
        );
    }

    #[test]
    fn repeating_details_draw_one_symbol_per_spacing() {
        let mut project = Project::default();
        let id = project
            .add_repeating_detail(
                Point::new(0.0, 0.0),
                Point::new(1.0, 0.0),
                DetailSymbol::Brick,
                0.25,
                0.1,
            )
            .unwrap();
        let detail = project
            .repeating_details
            .iter()
            .find(|d| d.id == id)
            .unwrap();
        assert_eq!(detail.segments().len(), 4 * 5);
        assert!(
            project
                .add_repeating_detail(
                    Point::new(0.0, 0.0),
                    Point::new(100.0, 0.0),
                    DetailSymbol::Tick,
                    0.01,
                    0.1
                )
                .is_err()
        );
        assert!(project.remove_repeating_detail(id));
    }
}
