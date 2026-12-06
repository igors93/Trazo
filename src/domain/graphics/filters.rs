//! View filters and the parameters they read (T-14): every element answers
//! a few named parameters (category, layer, material, length, area...);
//! a rule compares one of them with a value using one of 14 operators.
//! The schedules (T-18) filter their rows with the same operators.

use serde::{Deserialize, Serialize};

use super::StyleCategory;
use crate::domain::{
    element::Element, geometry::polygon_area, layers::LayerCategory, model::Project,
};

/// A parameter's value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParamValue {
    Number(f64),
    Bool(bool),
    Text(String),
}

impl ParamValue {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            ParamValue::Number(value) => Some(*value),
            ParamValue::Bool(value) => Some(if *value { 1.0 } else { 0.0 }),
            ParamValue::Text(text) => parse_number(text),
        }
    }

    pub fn as_text(&self) -> String {
        match self {
            ParamValue::Number(value) => {
                let text = format!("{value:.3}");
                text.trim_end_matches('0')
                    .trim_end_matches('.')
                    .replace('.', ",")
            }
            ParamValue::Bool(true) => "sim".to_owned(),
            ParamValue::Bool(false) => "não".to_owned(),
            ParamValue::Text(text) => text.clone(),
        }
    }

    fn is_empty(&self) -> bool {
        matches!(self, ParamValue::Text(text) if text.trim().is_empty())
    }
}

/// "3,50", "3.5", "sim" → a number.
pub fn parse_number(text: &str) -> Option<f64> {
    let cleaned = text.trim().replace(',', ".");
    match cleaned.to_lowercase().as_str() {
        "sim" | "true" | "verdadeiro" => return Some(1.0),
        "não" | "nao" | "false" | "falso" => return Some(0.0),
        _ => {}
    }
    cleaned
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

/// The 14 comparisons a filter rule can make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Equals,
    NotEquals,
    Greater,
    GreaterOrEqual,
    Less,
    LessOrEqual,
    Contains,
    NotContains,
    BeginsWith,
    NotBeginsWith,
    EndsWith,
    NotEndsWith,
    HasValue,
    HasNoValue,
}

impl FilterOp {
    pub const ALL: [FilterOp; 14] = [
        FilterOp::Equals,
        FilterOp::NotEquals,
        FilterOp::Greater,
        FilterOp::GreaterOrEqual,
        FilterOp::Less,
        FilterOp::LessOrEqual,
        FilterOp::Contains,
        FilterOp::NotContains,
        FilterOp::BeginsWith,
        FilterOp::NotBeginsWith,
        FilterOp::EndsWith,
        FilterOp::NotEndsWith,
        FilterOp::HasValue,
        FilterOp::HasNoValue,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterOp::Equals => "igual a",
            FilterOp::NotEquals => "diferente de",
            FilterOp::Greater => "maior que",
            FilterOp::GreaterOrEqual => "maior ou igual a",
            FilterOp::Less => "menor que",
            FilterOp::LessOrEqual => "menor ou igual a",
            FilterOp::Contains => "contém",
            FilterOp::NotContains => "não contém",
            FilterOp::BeginsWith => "começa com",
            FilterOp::NotBeginsWith => "não começa com",
            FilterOp::EndsWith => "termina com",
            FilterOp::NotEndsWith => "não termina com",
            FilterOp::HasValue => "tem valor",
            FilterOp::HasNoValue => "não tem valor",
        }
    }

    /// `igual`, `maior_igual`, `contem`... as MCP writes them.
    pub fn key(self) -> &'static str {
        match self {
            FilterOp::Equals => "igual",
            FilterOp::NotEquals => "diferente",
            FilterOp::Greater => "maior",
            FilterOp::GreaterOrEqual => "maior_igual",
            FilterOp::Less => "menor",
            FilterOp::LessOrEqual => "menor_igual",
            FilterOp::Contains => "contem",
            FilterOp::NotContains => "nao_contem",
            FilterOp::BeginsWith => "comeca",
            FilterOp::NotBeginsWith => "nao_comeca",
            FilterOp::EndsWith => "termina",
            FilterOp::NotEndsWith => "nao_termina",
            FilterOp::HasValue => "tem_valor",
            FilterOp::HasNoValue => "sem_valor",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.trim().to_lowercase();
        let symbol = match key.as_str() {
            "=" | "==" => Some(FilterOp::Equals),
            "!=" | "<>" => Some(FilterOp::NotEquals),
            ">" => Some(FilterOp::Greater),
            ">=" => Some(FilterOp::GreaterOrEqual),
            "<" => Some(FilterOp::Less),
            "<=" => Some(FilterOp::LessOrEqual),
            _ => None,
        };
        symbol.or_else(|| {
            Self::ALL
                .into_iter()
                .find(|op| op.key() == key || op.label() == key)
        })
    }

    /// Whether `value` (the element's) passes against `wanted`.
    pub fn matches(self, value: Option<&ParamValue>, wanted: &str) -> bool {
        let present = value.filter(|value| !value.is_empty());
        match self {
            FilterOp::HasValue => return present.is_some(),
            FilterOp::HasNoValue => return present.is_none(),
            _ => {}
        }
        let Some(value) = present else {
            // Without a value only the negative text rules pass.
            return matches!(
                self,
                FilterOp::NotEquals
                    | FilterOp::NotContains
                    | FilterOp::NotBeginsWith
                    | FilterOp::NotEndsWith
            );
        };
        let numbers = value.as_number().zip(parse_number(wanted));
        let text = value.as_text().to_lowercase();
        let wanted_text = wanted.trim().to_lowercase();
        match self {
            FilterOp::Equals => match numbers {
                Some((a, b)) => (a - b).abs() <= 1e-6 * a.abs().max(1.0),
                None => text == wanted_text,
            },
            FilterOp::NotEquals => !FilterOp::Equals.matches(Some(value), wanted),
            FilterOp::Greater => numbers.is_some_and(|(a, b)| a > b),
            FilterOp::GreaterOrEqual => numbers.is_some_and(|(a, b)| a >= b),
            FilterOp::Less => numbers.is_some_and(|(a, b)| a < b),
            FilterOp::LessOrEqual => numbers.is_some_and(|(a, b)| a <= b),
            FilterOp::Contains => text.contains(&wanted_text),
            FilterOp::NotContains => !text.contains(&wanted_text),
            FilterOp::BeginsWith => text.starts_with(&wanted_text),
            FilterOp::NotBeginsWith => !text.starts_with(&wanted_text),
            FilterOp::EndsWith => text.ends_with(&wanted_text),
            FilterOp::NotEndsWith => !text.ends_with(&wanted_text),
            FilterOp::HasValue | FilterOp::HasNoValue => false,
        }
    }
}

/// One condition of a filter: `parameter op value`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterRule {
    pub parameter: String,
    pub op: FilterOp,
    #[serde(default)]
    pub value: String,
}

/// A named filter: elements of its categories (all, when empty) that pass
/// every rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewFilter {
    pub id: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<StyleCategory>,
    #[serde(default)]
    pub rules: Vec<FilterRule>,
}

/// The parameters every element answers, by name.
pub const BUILTIN_PARAMETERS: [&str; 17] = [
    "Fase",
    "Categoria",
    "Camada",
    "Id",
    "Tipo",
    "Nome",
    "Material",
    "Comprimento",
    "Espessura",
    "Altura",
    "Largura",
    "Profundidade",
    "Peitoril",
    "Área",
    "Perímetro",
    "PéDireito",
    "Estrutural",
];

fn same_name(a: &str, b: &str) -> bool {
    let fold = |text: &str| {
        text.trim()
            .to_lowercase()
            .replace(['á', 'à', 'â', 'ã'], "a")
            .replace(['é', 'ê'], "e")
            .replace('í', "i")
            .replace(['ó', 'ô', 'õ'], "o")
            .replace('ú', "u")
            .replace('ç', "c")
            .replace([' ', '_', '-'], "")
    };
    fold(a) == fold(b)
}

impl Project {
    /// The object-style category of an element.
    pub fn element_style_category(&self, element: Element) -> StyleCategory {
        match element {
            Element::Wall(_) => StyleCategory::Walls,
            Element::Room(_) => StyleCategory::Rooms,
            Element::Opening(_) => StyleCategory::Openings,
            Element::Drawing(_) => StyleCategory::Drawings,
            Element::Run(id) => self
                .runs
                .iter()
                .find(|r| r.id == id)
                .map_or(StyleCategory::Structure, |r| r.kind.style_category()),
            Element::Terrain(_) => StyleCategory::Terrain,
            Element::Fixture(id) => self
                .fixtures
                .iter()
                .find(|fixture| fixture.id == id)
                .map(|fixture| match Project::fixture_category(fixture) {
                    LayerCategory::Electrical => StyleCategory::Electrical,
                    LayerCategory::Structure => StyleCategory::Structure,
                    LayerCategory::Plumbing => StyleCategory::Plumbing,
                    _ => StyleCategory::Fixtures,
                })
                .unwrap_or(StyleCategory::Fixtures),
        }
    }

    fn element_layer_name(&self, element: Element) -> Option<String> {
        let layer = match element {
            Element::Wall(id) => self
                .walls
                .iter()
                .find(|wall| wall.id == id)
                .and_then(|wall| wall.layer_id)
                .and_then(|layer| self.layer(layer))
                .or_else(|| self.layer_for_category(LayerCategory::Walls)),
            Element::Drawing(id) => self
                .drawing(id)
                .and_then(|drawing| self.effective_drawing_layer(drawing)),
            Element::Run(id) => self.runs.iter().find(|r| r.id == id).and_then(|r| {
                r.layer_id.and_then(|lid| self.layer(lid)).or_else(|| {
                    let cat = match r.kind.style_category() {
                        StyleCategory::Structure => LayerCategory::Structure,
                        StyleCategory::Plumbing => LayerCategory::Plumbing,
                        _ => LayerCategory::Electrical,
                    };
                    self.layer_for_category(cat)
                })
            }),
            Element::Room(_) => self.layer_for_category(LayerCategory::Rooms),
            Element::Opening(_) => self.layer_for_category(LayerCategory::Openings),
            Element::Terrain(_) => self.layer_for_category(LayerCategory::Terrain),
            Element::Fixture(id) => self
                .fixtures
                .iter()
                .find(|fixture| fixture.id == id)
                .and_then(|fixture| self.layer_for_category(Project::fixture_category(fixture))),
        };
        layer.map(|layer| layer.name.clone())
    }

    /// The built-in parameter `name` of `element`, if it has one.
    pub fn builtin_parameter(&self, element: Element, name: &str) -> Option<ParamValue> {
        let is = |wanted: &str| same_name(name, wanted);
        if is("Categoria") {
            return Some(ParamValue::Text(
                self.element_style_category(element).label().to_owned(),
            ));
        }
        if is("Id") {
            return Some(ParamValue::Number(element.id() as f64));
        }
        if is("Camada") {
            return self.element_layer_name(element).map(ParamValue::Text);
        }
        if is("Fase") {
            let entry = self.element_phase(element);
            return Some(ParamValue::Text(
                self.phasing.phase_name(entry.created).to_owned(),
            ));
        }
        if is("Classificação") {
            return self
                .element_classification(element, self.classification.active_system)
                .map(|a| ParamValue::Text(format!("{} — {}", a.code, a.title)));
        }
        if is("CódigoClassificação") {
            return self
                .element_classification(element, self.classification.active_system)
                .map(|a| ParamValue::Text(a.code.clone()));
        }
        for (alias, sys) in [
            (
                "NBR15965",
                crate::domain::classification::ClassificationSystem::Nbr15965,
            ),
            (
                "Uniclass",
                crate::domain::classification::ClassificationSystem::Uniclass2015,
            ),
            (
                "OmniClass",
                crate::domain::classification::ClassificationSystem::OmniClass,
            ),
            (
                "UniFormat",
                crate::domain::classification::ClassificationSystem::UniFormat,
            ),
            (
                "MasterFormat",
                crate::domain::classification::ClassificationSystem::MasterFormat,
            ),
            (
                "COBie",
                crate::domain::classification::ClassificationSystem::Cobie24,
            ),
            (
                "SINAPI",
                crate::domain::classification::ClassificationSystem::Sinapi,
            ),
            (
                "TCPO",
                crate::domain::classification::ClassificationSystem::Tcpo,
            ),
        ] {
            if is(alias) {
                return self
                    .element_classification(element, sys)
                    .map(|a| ParamValue::Text(a.code.clone()));
            }
        }
        match element {
            Element::Wall(id) => {
                let wall = self.walls.iter().find(|wall| wall.id == id)?;
                let masonry = wall.masonry.as_ref().unwrap_or(&self.masonry);
                if is("Comprimento") {
                    Some(ParamValue::Number(wall.length()))
                } else if is("Espessura") {
                    Some(ParamValue::Number(wall.thickness()))
                } else if is("Altura") {
                    Some(ParamValue::Number(
                        wall.height_m.unwrap_or(self.wall_height),
                    ))
                } else if is("Material") || is("Tipo") {
                    Some(ParamValue::Text(masonry.name.clone()))
                } else if is("ÁreaVidro") || is("MontantesM") {
                    // Curtain walls (T-23).
                    let layout = self.curtain_layout(id)?;
                    Some(ParamValue::Number(if is("ÁreaVidro") {
                        layout.glass_m2
                    } else {
                        layout.mullion_m
                    }))
                } else if is("Estrutural") {
                    Some(ParamValue::Bool(
                        masonry.name.to_lowercase().contains("estrutural"),
                    ))
                } else {
                    None
                }
            }
            Element::Room(id) => {
                let room = self.rooms.iter().find(|room| room.id == id)?;
                let polygon = self.room_polygon(room);
                if is("Nome") || is("Tipo") {
                    Some(ParamValue::Text(room.display_name().to_owned()))
                } else if is("Área") {
                    polygon.map(|poly| ParamValue::Number(polygon_area(&poly)))
                } else if is("Perímetro") {
                    polygon.map(|poly| {
                        let n = poly.len();
                        ParamValue::Number(
                            (0..n).map(|i| poly[i].distance(poly[(i + 1) % n])).sum(),
                        )
                    })
                } else if is("PéDireito") || is("Altura") {
                    Some(ParamValue::Number(self.wall_height))
                } else {
                    None
                }
            }
            Element::Opening(id) => {
                let opening = self.openings.iter().find(|opening| opening.id == id)?;
                if is("Tipo") || is("Nome") {
                    Some(ParamValue::Text(opening.kind.label().to_owned()))
                } else if is("Largura") {
                    Some(ParamValue::Number(opening.width()))
                } else if is("Altura") {
                    opening.height().map(ParamValue::Number)
                } else if is("Peitoril") {
                    Some(ParamValue::Number(opening.sill()))
                } else {
                    None
                }
            }
            Element::Fixture(id) => {
                let fixture = self.fixtures.iter().find(|fixture| fixture.id == id)?;
                if is("Tipo") || is("Nome") {
                    Some(ParamValue::Text(fixture.kind.label().to_owned()))
                } else if is("Largura") {
                    Some(ParamValue::Number(fixture.width))
                } else if is("Profundidade") {
                    Some(ParamValue::Number(fixture.depth))
                } else {
                    None
                }
            }
            Element::Drawing(id) => {
                let drawing = self.drawing(id)?;
                if is("Tipo") {
                    Some(ParamValue::Text(drawing.shape.label().to_owned()))
                } else {
                    None
                }
            }
            Element::Run(id) => {
                let run = self.runs.iter().find(|r| r.id == id)?;
                let ty = self.resolve_run_type(run);
                let geom = crate::domain::runs::RunGeom::of(self.active_floor_z_m(), run, &ty);
                if is("Tipo") {
                    Some(ParamValue::Text(run.type_name.clone()))
                } else if is("Nome") {
                    Some(ParamValue::Text(run.kind.label().to_owned()))
                } else if is("Sistema") {
                    Some(ParamValue::Text(run.system.clone()))
                } else if is("Comprimento") {
                    Some(ParamValue::Number(geom.length()))
                } else if is("Largura") {
                    Some(ParamValue::Number(ty.width_m))
                } else if is("Altura") || is("Profundidade") {
                    Some(ParamValue::Number(ty.depth_m))
                } else if is("Inclinação") {
                    Some(ParamValue::Number(geom.slope_deg()))
                } else if is("Categoria IFC") {
                    Some(ParamValue::Text(run.kind.ifc_mapping().0.to_owned()))
                } else {
                    None
                }
            }
            Element::Terrain(_) => {
                let terrain = self.terrain.as_ref()?;
                if is("Área") {
                    Some(ParamValue::Number(polygon_area(&terrain.outline())))
                } else {
                    None
                }
            }
        }
    }

    /// Any parameter of `element`, by name: its custom parameters (T-17)
    /// first, then the built-in ones.
    pub fn element_parameter(&self, element: Element, name: &str) -> Option<ParamValue> {
        self.custom_parameter_value(element, name)
            .or_else(|| self.builtin_parameter(element, name))
    }

    /// Whether `element` passes `filter`.
    pub fn element_matches_filter(&self, element: Element, filter: &ViewFilter) -> bool {
        if !filter.categories.is_empty()
            && !filter
                .categories
                .contains(&self.element_style_category(element))
        {
            return false;
        }
        filter.rules.iter().all(|rule| {
            let value = self.element_parameter(element, &rule.parameter);
            rule.op.matches(value.as_ref(), &rule.value)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn the_fourteen_operators_compare_numbers_and_text() {
        let three = ParamValue::Number(3.0);
        let text = ParamValue::Text("Bloco estrutural 14".to_owned());
        assert!(FilterOp::Equals.matches(Some(&three), "3,0"));
        assert!(FilterOp::NotEquals.matches(Some(&three), "4"));
        assert!(FilterOp::Greater.matches(Some(&three), "2.5"));
        assert!(FilterOp::GreaterOrEqual.matches(Some(&three), "3"));
        assert!(FilterOp::Less.matches(Some(&three), "3,5"));
        assert!(FilterOp::LessOrEqual.matches(Some(&three), "3"));
        assert!(FilterOp::Contains.matches(Some(&text), "ESTRUTURAL"));
        assert!(FilterOp::NotContains.matches(Some(&text), "cerâmico"));
        assert!(FilterOp::BeginsWith.matches(Some(&text), "bloco"));
        assert!(FilterOp::NotBeginsWith.matches(Some(&text), "tijolo"));
        assert!(FilterOp::EndsWith.matches(Some(&text), "14"));
        assert!(FilterOp::NotEndsWith.matches(Some(&text), "19"));
        assert!(FilterOp::HasValue.matches(Some(&text), ""));
        assert!(FilterOp::HasNoValue.matches(None, ""));
        assert!(!FilterOp::Greater.matches(Some(&text), "2"));
        assert!(FilterOp::NotEquals.matches(None, "x"));
        assert_eq!(FilterOp::from_key(">="), Some(FilterOp::GreaterOrEqual));
        assert_eq!(
            FilterOp::from_key("nao_contem"),
            Some(FilterOp::NotContains)
        );
        assert_eq!(FilterOp::ALL.len(), 14);
    }

    #[test]
    fn filters_pick_walls_by_material_and_rooms_by_area() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project
            .add_room(Point::new(4.0, 0.0), Point::new(6.0, 2.0), "WC")
            .unwrap();
        let big = ViewFilter {
            id: 1,
            name: "Cômodos grandes".to_owned(),
            categories: vec![StyleCategory::Rooms],
            rules: vec![FilterRule {
                parameter: "area".to_owned(),
                op: FilterOp::Greater,
                value: "6".to_owned(),
            }],
        };
        let rooms: Vec<Element> = project
            .rooms
            .iter()
            .map(|room| Element::Room(room.id))
            .collect();
        assert!(project.element_matches_filter(rooms[0], &big));
        assert!(!project.element_matches_filter(rooms[1], &big));
        // A wall is not in the filter's categories.
        let wall = Element::Wall(project.walls[0].id);
        assert!(!project.element_matches_filter(wall, &big));
        assert_eq!(
            project.element_parameter(wall, "Categoria"),
            Some(ParamValue::Text("Paredes".to_owned()))
        );
        assert!(matches!(
            project.element_parameter(wall, "comprimento"),
            Some(ParamValue::Number(_))
        ));
        assert_eq!(
            project.element_parameter(wall, "Estrutural"),
            Some(ParamValue::Bool(false))
        );
    }
}
