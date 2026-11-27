//! Drawing a view's graphic overrides on the sheet (T-14): a piece of SVG
//! recoloured, given another pen or pattern, faded (halftone) or made
//! transparent, the way the view's `VV`, filters or template say.

use std::fmt::Write as _;

use crate::domain::{
    element::Element,
    graphics::{GraphicOverride, StyleCategory},
    model::Project,
};

/// How much a halftone fades what it covers.
const HALFTONE_OPACITY: f64 = 0.45;

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Replaces the colour of every `attribute="#rrggbb"` that is not white.
fn recolor_attribute(svg: &str, attribute: &str, color: &str) -> String {
    let needle = format!("{attribute}=\"#");
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find(&needle) {
        let value_start = at + needle.len() - 1;
        out.push_str(&rest[..value_start]);
        let after = &rest[value_start..];
        let end = after[1..].find('"').map(|i| i + 1).unwrap_or(after.len());
        let value = &after[..end];
        if value.eq_ignore_ascii_case("#ffffff") || value.eq_ignore_ascii_case("#fff") {
            out.push_str(value);
        } else {
            out.push_str(color);
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Sets every `stroke-width` to `width` millimetres.
fn repen(svg: &str, width: f64) -> String {
    let needle = "stroke-width=\"";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find(needle) {
        let value_start = at + needle.len();
        out.push_str(&rest[..value_start]);
        let after = &rest[value_start..];
        let end = after.find('"').unwrap_or(after.len());
        let _ = write!(out, "{width:.2}");
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// `snippet` drawn the way `graphics` says.
pub(super) fn override_svg(snippet: &str, graphics: &GraphicOverride, project: &Project) -> String {
    let mut body = snippet.to_owned();
    if let Some(color) = graphics.color {
        let color = hex(color);
        body = recolor_attribute(&body, "stroke", &color);
        body = recolor_attribute(&body, "fill", &color);
    }
    if let Some(pen) = graphics.pen {
        let width = project
            .graphics
            .pens
            .width(pen, project.sheet.scale.denominator());
        body = repen(&body, width);
    }
    let mut attributes = String::new();
    if let Some(dash) = graphics
        .pattern
        .as_deref()
        .and_then(|name| project.graphics.pattern(name))
        .and_then(|pattern| pattern.dasharray())
    {
        let _ = write!(attributes, " stroke-dasharray=\"{dash}\"");
    }
    if graphics.halftone {
        let _ = write!(attributes, " opacity=\"{HALFTONE_OPACITY:.2}\"");
    }
    if graphics.transparency > 0 {
        let fill = 1.0 - f64::from(graphics.transparency.min(100)) / 100.0;
        let _ = write!(attributes, " fill-opacity=\"{fill:.2}\"");
    }
    if attributes.is_empty() {
        body
    } else {
        format!("<g{attributes} data-vv=\"sim\">\n{body}</g>\n")
    }
}

/// Redraws what was written to `svg` since `start` with the view's
/// override for `element` (or, with `None`, for the whole `category`).
pub(super) fn finish_override(
    svg: &mut String,
    start: usize,
    project: &Project,
    element: Option<Element>,
    category: StyleCategory,
) {
    let Some(rendering) = &project.graphics.rendering else {
        return;
    };
    let graphics = match element {
        Some(element) => rendering.override_for(element, category),
        None => rendering.category_override(category).cloned(),
    };
    let Some(graphics) = graphics else {
        return;
    };
    if start > svg.len() || !svg.is_char_boundary(start) {
        return;
    }
    let snippet = svg.split_off(start);
    svg.push_str(&override_svg(&snippet, &graphics, project));
}

/// Walls with their own colour or halftone in the view (from a filter or
/// `VV`) get their footprint painted over the double line.
pub(super) fn wall_overlays(
    svg: &mut String,
    project: &Project,
    pt: &dyn Fn(crate::domain::geometry::Point) -> (f64, f64),
) {
    let Some(rendering) = &project.graphics.rendering else {
        return;
    };
    for wall in &project.walls {
        let element = Element::Wall(wall.id);
        let Some(own) = rendering
            .elements
            .iter()
            .find(|(el, _)| *el == element)
            .map(|(_, graphics)| graphics)
        else {
            continue;
        };
        let Some(dir) = wall.end.minus(wall.start).normalized() else {
            continue;
        };
        let half = wall.thickness() * 0.5;
        let normal = crate::domain::geometry::Point::new(-dir.y, dir.x).scaled(half);
        let corners = [
            wall.start.translated(normal),
            wall.end.translated(normal),
            wall.end.translated(normal.scaled(-1.0)),
            wall.start.translated(normal.scaled(-1.0)),
        ];
        let points: String = corners
            .iter()
            .map(|corner| {
                let (x, y) = pt(*corner);
                format!("{x:.2},{y:.2}")
            })
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(color) = own.color {
            let _ = writeln!(
                svg,
                "<polygon points=\"{points}\" fill=\"{}\" fill-opacity=\"0.65\" data-vv=\"parede\"/>",
                hex(color)
            );
        }
        if own.halftone {
            let _ = writeln!(
                svg,
                "<polygon points=\"{points}\" fill=\"#ffffff\" fill-opacity=\"0.55\" data-vv=\"meio-tom\"/>"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_recolour_everything_but_white_and_wrap_the_rest() {
        let project = Project::default();
        let snippet = "<line stroke=\"#1d2836\" stroke-width=\"0.35\"/><rect fill=\"#ffffff\"/><polygon fill=\"#abcdef\"/>";
        let blue = GraphicOverride {
            color: Some([40, 120, 210]),
            pen: Some(7),
            halftone: true,
            ..GraphicOverride::default()
        };
        let out = override_svg(snippet, &blue, &project);
        assert!(out.contains("stroke=\"#2878d2\""));
        assert!(out.contains("fill=\"#ffffff\""));
        assert!(out.contains("fill=\"#2878d2\""));
        assert!(out.contains("stroke-width=\"0.70\""));
        assert!(out.starts_with("<g opacity=\"0.45\""));
        let plain = override_svg(snippet, &GraphicOverride::default(), &project);
        assert_eq!(plain, snippet);
    }

    #[test]
    fn a_sheet_of_a_plan_view_follows_its_template() {
        use crate::domain::{
            geometry::Point, graphics::GraphicsTarget, sheet::DrawingScale, sheet_set::SheetContent,
        };
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let view = project
            .graphics
            .add_view("Térreo", None, DrawingScale::S1_50)
            .unwrap();
        let template = project
            .graphics
            .template_from_view(view, "Executivo")
            .unwrap();
        project
            .graphics
            .set_view_template(view, Some(template))
            .unwrap();
        let base = project.sheet.clone();
        let sheet =
            project
                .sheet_set
                .add_sheet("Planta", SheetContent::PlanView { id: view }, &base);
        let item = project
            .sheet_set
            .sheets
            .iter()
            .find(|s| s.id == sheet)
            .unwrap()
            .clone();
        let green = "#0ac80a";
        let before = super::super::sheet::scaled_sheet_item_svg(&project, &item);
        assert!(!before.contains(green));
        // Changing the template recolours the walls on the sheet.
        project
            .graphics
            .set_category_graphics(
                GraphicsTarget::Template(template),
                StyleCategory::Walls,
                true,
                GraphicOverride {
                    color: Some([10, 200, 10]),
                    ..GraphicOverride::default()
                },
            )
            .unwrap();
        let after = super::super::sheet::scaled_sheet_item_svg(&project, &item);
        assert!(after.contains(green));
        // Hiding the rooms in the template leaves the room fill out.
        project
            .graphics
            .set_category_graphics(
                GraphicsTarget::Template(template),
                StyleCategory::Rooms,
                false,
                GraphicOverride::default(),
            )
            .unwrap();
        let shown = project.for_plan_view(view).unwrap();
        assert!(shown.rooms.is_empty());
    }
}
