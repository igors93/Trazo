//! Property-level changes as the assistant reads them: the element (GUID,
//! local id and type), the property, its value before and after and its
//! unit. Previews, edit receipts, dry runs and `mudancas_desde` all write
//! changes through here, so they say the same thing the same way.

use serde_json::{Value, json};

use super::{round, xy};
use crate::domain::{
    element::{Element, ElementKind},
    model::{PROPERTY_COVERAGE, Project, PropertyChange, PropertyValue},
};

/// The type of `element` as the assistant names it: an opening by its kind
/// (`janela`, `porta`...), the rest as `comodo`, `parede`, `objeto`...
pub(in crate::app) fn element_type(project: &Project, element: Element) -> &'static str {
    match element {
        Element::Opening(id) => project
            .openings
            .iter()
            .find(|opening| opening.id == id)
            .map_or("abertura", |opening| opening.kind.key()),
        Element::Room(_) => "comodo",
        Element::Wall(_) => "parede",
        Element::Fixture(_) => "objeto",
        Element::Drawing(_) => "desenho",
        Element::Run(_) => "trecho",
        Element::Terrain(_) => "terreno",
    }
}

/// The plural key of a kind in the coverage list.
fn kind_key(kind: ElementKind) -> &'static str {
    match kind {
        ElementKind::Opening => "aberturas",
        ElementKind::Room => "comodos",
        ElementKind::Wall => "paredes",
        ElementKind::Fixture => "objetos",
        ElementKind::Drawing => "desenhos",
        ElementKind::Run => "trechos",
        ElementKind::Terrain => "terreno",
    }
}

/// An element by GUID, local id and type.
pub(in crate::app) fn element_json(project: &Project, element: Element) -> Value {
    json!({
        "guid": project.guid_of(element.id()).map(|guid| guid.to_uuid_string()),
        "id": element.id(),
        "tipo": element_type(project, element),
    })
}

pub(in crate::app) fn elements_json(project: &Project, elements: &[Element]) -> Value {
    Value::Array(
        elements
            .iter()
            .map(|element| element_json(project, *element))
            .collect(),
    )
}

/// A value in the assistant's terms: numbers to the millimetre (fractions
/// to the ten-thousandth), points with Y up.
pub(in crate::app) fn value_json(value: &PropertyValue, unit: Option<&str>) -> Value {
    match value {
        PropertyValue::Number(number) if unit == Some("fração") => {
            json!((number * 10_000.0).round() / 10_000.0 + 0.0)
        }
        PropertyValue::Number(number) => json!(round(*number)),
        PropertyValue::Text(text) => json!(text),
        PropertyValue::Flag(flag) => json!(flag),
        PropertyValue::Id(id) => json!(id),
        PropertyValue::Point(point) => xy(*point),
        PropertyValue::None => Value::Null,
    }
}

/// One changed property, read against `project` for the element's GUID
/// and type.
pub(in crate::app) fn property_change_json(project: &Project, change: &PropertyChange) -> Value {
    let mut value = element_json(project, change.element);
    if let Value::Object(map) = &mut value {
        map.insert("propriedade".to_owned(), json!(change.property));
        map.insert("antes".to_owned(), value_json(&change.before, change.unit));
        map.insert("depois".to_owned(), value_json(&change.after, change.unit));
        map.insert("unidade".to_owned(), json!(change.unit));
    }
    value
}

/// Which properties are compared one by one, by kind of element; an
/// element changed outside them is listed without detail.
pub(in crate::app) fn coverage_json() -> Value {
    Value::Object(
        PROPERTY_COVERAGE
            .iter()
            .map(|(kind, properties)| (kind_key(*kind).to_owned(), json!(properties)))
            .collect(),
    )
}

/// The covered properties of `element` in `project`, as an object.
pub(in crate::app) fn properties_json(project: &Project, element: Element) -> Value {
    let Some(properties) = project.element_properties(element) else {
        return Value::Null;
    };
    Value::Object(
        properties
            .into_iter()
            .map(|(name, unit, value)| (name.to_owned(), value_json(&value, unit)))
            .collect(),
    )
}
