//! What an edit changed, property by property: the value each property of
//! an element had before and after, matched by element identity. The
//! assistant's previews, edit receipts and the revision log all read this
//! one comparison, so the three agree on what changed.
//!
//! Only the properties listed in [`COVERAGE`] are compared one by one; an
//! element that changed in some other way is reported as changed without
//! detail, so a caller can say what the comparison does not cover.

use std::collections::HashMap;

use super::{Opening, OpeningKind, Project, Room, Wall};
use crate::domain::{element::Element, element::ElementKind, fixtures::Fixture, geometry::Point};

/// Below this, two numbers are the same value (model units).
const SAME: f64 = 1e-9;

/// A property's value, as it is in effect (a window with no sill of its
/// own reads its 1.10 m default).
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyValue {
    Number(f64),
    Text(String),
    Flag(bool),
    /// Another element's local id, such as the wall hosting an opening.
    Id(u64),
    /// A point of the plan, in model coordinates.
    Point(Point),
    /// The property does not apply or is not set.
    None,
}

impl PropertyValue {
    fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => (a - b).abs() <= SAME,
            (Self::Point(a), Self::Point(b)) => a.distance(*b) <= SAME,
            (a, b) => a == b,
        }
    }
}

/// One property of one element that an edit changed.
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyChange {
    pub element: Element,
    pub property: &'static str,
    /// `m`, `m²`, `cm`, `graus` or `fração`; `None` for names and flags.
    pub unit: Option<&'static str>,
    pub before: PropertyValue,
    pub after: PropertyValue,
}

/// The property-level comparison of two states of a project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropertyDiff {
    pub changes: Vec<PropertyChange>,
    /// Elements that changed, but in none of the properties compared one
    /// by one (outside [`COVERAGE`]).
    pub undetailed: Vec<Element>,
}

/// The properties compared one by one, by kind of element.
pub const COVERAGE: [(ElementKind, &[&str]); 4] = [
    (
        ElementKind::Opening,
        &[
            "tipo",
            "parede_id",
            "posicao",
            "batente_inicio_m",
            "batente_fim_m",
            "largura_m",
            "altura_m",
            "peitoril_m",
            "tipo_porta",
            "tipo_janela",
            "grafica_aberta",
            "lado_invertido",
            "dobradica_no_fim",
            "abre_para",
        ],
    ),
    (
        ElementKind::Room,
        &[
            "nome",
            "area_m2",
            "acabamento_piso",
            "acabamento_parede",
            "acabamento_teto",
            "rodape",
            "rodape_cm",
            "impermeabilizacao",
            "notas_acabamento",
            "forro_rebaixo_m",
        ],
    ),
    (
        ElementKind::Wall,
        &[
            "inicio",
            "fim",
            "comprimento_m",
            "espessura_m",
            "altura_inicio_m",
            "altura_fim_m",
        ],
    ),
    (
        ElementKind::Fixture,
        &["centro", "largura_m", "profundidade_m", "rotacao_graus"],
    ),
];

/// A property: its name, its unit and its value.
pub type Property = (&'static str, Option<&'static str>, PropertyValue);

fn number(value: f64) -> PropertyValue {
    PropertyValue::Number(value)
}

fn text(value: &str) -> PropertyValue {
    if value.trim().is_empty() {
        PropertyValue::None
    } else {
        PropertyValue::Text(value.to_owned())
    }
}

/// An opening's properties, as in effect: its jambs measured from the
/// ends of its wall along the centreline, and for doors the room the leaf
/// swings into (`exterior` when no room is on that side).
pub fn opening_properties(project: &Project, opening: &Opening) -> Vec<Property> {
    let window = opening.kind == OpeningKind::Window;
    let door_typed = matches!(opening.kind, OpeningKind::Door | OpeningKind::Gate);
    let length = project
        .walls
        .iter()
        .find(|wall| wall.id == opening.wall_id)
        .map(|wall| wall.length());
    let start_jamb = length.map(|length| opening.t * length - opening.width() / 2.0);
    let end_jamb = length.map(|length| length - opening.t * length - opening.width() / 2.0);
    let swings_into = if opening.kind.is_door() {
        PropertyValue::Text(
            project
                .room_beside_opening(opening.id, true)
                .and_then(|id| project.rooms.iter().find(|room| room.id == id))
                .map_or_else(
                    || "exterior".to_owned(),
                    |room| room.display_name().to_owned(),
                ),
        )
    } else {
        PropertyValue::None
    };
    vec![
        (
            "tipo",
            None,
            PropertyValue::Text(opening.kind.key().to_owned()),
        ),
        ("parede_id", None, PropertyValue::Id(opening.wall_id)),
        ("posicao", Some("fração"), number(opening.t)),
        (
            "batente_inicio_m",
            Some("m"),
            start_jamb.map_or(PropertyValue::None, number),
        ),
        (
            "batente_fim_m",
            Some("m"),
            end_jamb.map_or(PropertyValue::None, number),
        ),
        ("largura_m", Some("m"), number(opening.width())),
        (
            "altura_m",
            Some("m"),
            opening.height().map_or(PropertyValue::None, number),
        ),
        (
            "peitoril_m",
            Some("m"),
            if window {
                number(opening.sill())
            } else {
                PropertyValue::None
            },
        ),
        (
            "tipo_porta",
            None,
            if door_typed {
                PropertyValue::Text(opening.effective_door_type().key().to_owned())
            } else {
                PropertyValue::None
            },
        ),
        (
            "tipo_janela",
            None,
            if window {
                PropertyValue::Text(opening.effective_window_type().key().to_owned())
            } else {
                PropertyValue::None
            },
        ),
        (
            "grafica_aberta",
            None,
            if window {
                PropertyValue::Flag(opening.window_open_graphic)
            } else {
                PropertyValue::None
            },
        ),
        (
            "lado_invertido",
            None,
            PropertyValue::Flag(opening.flip_side),
        ),
        (
            "dobradica_no_fim",
            None,
            PropertyValue::Flag(opening.flip_hinge),
        ),
        ("abre_para", None, swings_into),
    ]
}

/// A room's properties, as in effect: a room without finishes reads like
/// one with empty finishes and the usual 10 cm baseboard.
pub fn room_properties(project: &Project, room: &Room) -> Vec<Property> {
    let finishes = room
        .finishes
        .clone()
        .unwrap_or_else(|| crate::domain::finishes::RoomFinishes {
            baseboard_height_cm: 10.0,
            ..Default::default()
        });
    vec![
        ("nome", None, text(room.display_name())),
        (
            "area_m2",
            Some("m²"),
            project.room_area(room).map_or(PropertyValue::None, number),
        ),
        ("acabamento_piso", None, text(&finishes.floor)),
        ("acabamento_parede", None, text(&finishes.wall)),
        ("acabamento_teto", None, text(&finishes.ceiling)),
        ("rodape", None, text(&finishes.baseboard)),
        (
            "rodape_cm",
            Some("cm"),
            number(finishes.baseboard_height_cm),
        ),
        (
            "impermeabilizacao",
            None,
            PropertyValue::Flag(finishes.waterproofing),
        ),
        ("notas_acabamento", None, text(&finishes.notes)),
        (
            "forro_rebaixo_m",
            Some("m"),
            number(finishes.ceiling_drop_m),
        ),
    ]
}

/// A wall's properties; its heights follow the storey when it has none.
pub fn wall_properties(project: &Project, wall: &Wall) -> Vec<Property> {
    let (start, end) = wall.heights(project.wall_height);
    vec![
        ("inicio", Some("m"), PropertyValue::Point(wall.start)),
        ("fim", Some("m"), PropertyValue::Point(wall.end)),
        ("comprimento_m", Some("m"), number(wall.length())),
        ("espessura_m", Some("m"), number(wall.thickness())),
        ("altura_inicio_m", Some("m"), number(start)),
        ("altura_fim_m", Some("m"), number(end)),
    ]
}

/// A fixture's properties.
pub fn fixture_properties(fixture: &Fixture) -> Vec<Property> {
    vec![
        ("centro", Some("m"), PropertyValue::Point(fixture.center)),
        ("largura_m", Some("m"), number(fixture.width)),
        ("profundidade_m", Some("m"), number(fixture.depth)),
        (
            "rotacao_graus",
            Some("graus"),
            number(fixture.rotation_rad().to_degrees().rem_euclid(360.0)),
        ),
    ]
}

impl Project {
    /// The covered properties of `element` as they are in this project,
    /// or `None` when it is not here or none of its properties is covered.
    pub fn element_properties(&self, element: Element) -> Option<Vec<Property>> {
        match element {
            Element::Opening(id) => self
                .openings
                .iter()
                .find(|o| o.id == id)
                .map(|opening| opening_properties(self, opening)),
            Element::Room(id) => self
                .rooms
                .iter()
                .find(|r| r.id == id)
                .map(|room| room_properties(self, room)),
            Element::Wall(id) => self
                .walls
                .iter()
                .find(|w| w.id == id)
                .map(|wall| wall_properties(self, wall)),
            Element::Fixture(id) => self
                .fixtures
                .iter()
                .find(|f| f.id == id)
                .map(fixture_properties),
            _ => None,
        }
    }

    /// The value property `name` of `element` has in this project.
    pub fn element_property(&self, element: Element, name: &str) -> Option<PropertyValue> {
        self.element_properties(element)?
            .into_iter()
            .find(|(property, _, _)| *property == name)
            .map(|(_, _, value)| value)
    }

    /// What changed since `before`, property by property, for the elements
    /// `changed` names (from [`Project::changes_since`]).
    pub fn property_changes_since(&self, before: &Project, changed: &[Element]) -> PropertyDiff {
        let mut diff = PropertyDiff::default();
        for &element in changed {
            let (Some(old), Some(new)) = (
                before.element_properties(element),
                self.element_properties(element),
            ) else {
                diff.undetailed.push(element);
                continue;
            };
            let old: HashMap<&str, PropertyValue> = old
                .into_iter()
                .map(|(name, _, value)| (name, value))
                .collect();
            let mut found = false;
            for (property, unit, after) in new {
                let before = old.get(property).cloned().unwrap_or(PropertyValue::None);
                if !before.same_as(&after) {
                    found = true;
                    diff.changes.push(PropertyChange {
                        element,
                        property,
                        unit,
                        before,
                        after,
                    });
                }
            }
            if !found {
                diff.undetailed.push(element);
            }
        }
        diff
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    fn names(properties: Vec<Property>) -> Vec<&'static str> {
        properties.into_iter().map(|(name, _, _)| name).collect()
    }

    fn covered(kind: ElementKind) -> Vec<&'static str> {
        COVERAGE
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, list)| list.to_vec())
            .unwrap()
    }

    #[test]
    fn the_coverage_lists_exactly_the_properties_compared() {
        let mut project = Project::default();
        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let window = project.add_opening(wall, OpeningKind::Window, 0.5).unwrap();
        let opening = project.openings.iter().find(|o| o.id == window).unwrap();
        assert_eq!(
            names(opening_properties(&project, opening)),
            covered(ElementKind::Opening)
        );
        let wall = project.walls.iter().find(|w| w.id == wall).unwrap();
        assert_eq!(
            names(wall_properties(&project, wall)),
            covered(ElementKind::Wall)
        );
        let room = project
            .add_room(Point::new(0.0, 1.0), Point::new(3.0, 4.0), "Sala")
            .unwrap();
        let room = project.rooms.iter().find(|r| r.id == room).unwrap();
        assert_eq!(
            names(room_properties(&project, room)),
            covered(ElementKind::Room)
        );
    }

    #[test]
    fn a_sill_change_is_one_property_with_its_effective_values() {
        let mut project = Project::default();
        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let window = project.add_opening(wall, OpeningKind::Window, 0.5).unwrap();
        let before = project.clone();
        project
            .set_opening_heights(window, None, Some(1.2))
            .unwrap();
        let changed = project.changes_since(&before).changed;
        let diff = project.property_changes_since(&before, &changed);
        assert_eq!(
            diff.changes,
            vec![PropertyChange {
                element: Element::Opening(window),
                property: "peitoril_m",
                unit: Some("m"),
                before: PropertyValue::Number(1.1),
                after: PropertyValue::Number(1.2),
            }]
        );
        assert!(diff.undetailed.is_empty());
    }

    #[test]
    fn a_change_outside_the_coverage_is_reported_without_detail() {
        let mut project = Project::default();
        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let before = project.clone();
        project.walls[0].layer_id = Some(7);
        let changed = project.changes_since(&before).changed;
        let diff = project.property_changes_since(&before, &changed);
        assert!(diff.changes.is_empty());
        assert_eq!(diff.undetailed, vec![Element::Wall(wall)]);
    }
}
