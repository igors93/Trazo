//! Exact physical-scale (millimetre-accurate) sheet export in SVG and PDF.
//!
//! One SVG user unit equals exactly 1.00 mm on paper (`width="420.00mm"
//! height="297.00mm" viewBox="0 0 420.00 297.00"`), so a 1.00 m wall at 1:50
//! is rendered at literally 20.00 mm and checks out with a physical scale ruler.

use std::{fmt::Write as _, fs, path::Path};

mod tables;
pub(super) mod text;

use super::{
    CONTRAST_VEIL_OPACITY, ExportView, escaped, fixture_in_discipline_overlay, project_on_floor,
};
use crate::domain::{
    annotations::building_dimensions,
    dimensions::ResolvedDimension,
    discipline::Discipline,
    doc_style::DimensionTick,
    fixtures::{Fixture, SymbolShape, Weight},
    geometry::Point,
    hatch::{HatchPattern, hatch_segments_in_polygon},
    label_layout::Area,
    layers::LayerCategory,
    model::{OpeningKind, Project},
    notes::{NoteKind, TechnicalSymbol},
    schedules::ScheduleTable,
    sheet::{DrawingScale, SheetLayout},
    sheet_set::SheetItem,
};

#[path = "sheet_layout.rs"]
mod layout_fit;
use layout_fit::PaperRect;

fn write_dimension_tick(
    svg: &mut String,
    tick: DimensionTick,
    x: f64,
    y: f64,
    color: &str,
    horizontal: bool,
) {
    match tick {
        DimensionTick::Oblique45 => {
            let _ = writeln!(
                svg,
                "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{color}\" stroke-width=\"0.25\"/>",
                x - 0.8,
                y + 0.8,
                x + 0.8,
                y - 0.8
            );
        }
        DimensionTick::Dot => {
            let _ = writeln!(
                svg,
                "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"0.55\" fill=\"{color}\"/>"
            );
        }
        DimensionTick::Arrow => {
            if horizontal {
                let _ = writeln!(
                    svg,
                    "<polygon points=\"{x:.2},{y:.2} {:.2},{:.2} {:.2},{:.2}\" fill=\"{color}\"/>",
                    x - 1.1,
                    y - 0.45,
                    x - 1.1,
                    y + 0.45
                );
            } else {
                let _ = writeln!(
                    svg,
                    "<polygon points=\"{x:.2},{y:.2} {:.2},{:.2} {:.2},{:.2}\" fill=\"{color}\"/>",
                    x - 0.45,
                    y - 1.1,
                    x + 0.45,
                    y - 1.1
                );
            }
        }
    }
}

fn write_sheet_fixture(
    svg: &mut String,
    fixture: &Fixture,
    pt: &dyn Fn(Point) -> (f64, f64),
    mm_per_m: f64,
) {
    let electrical = fixture.kind.is_electrical();
    let interior = !electrical && !fixture.kind.is_structural();
    for shape in fixture.symbol() {
        let (color, stroke_w) = match &shape {
            SymbolShape::Polyline {
                weight: Weight::Outline,
                ..
            }
            | SymbolShape::Circle {
                weight: Weight::Outline,
                ..
            } if electrical => (crate::io::export::ELECTRICAL_INK, 0.2),
            _ if electrical => (crate::io::export::ELECTRICAL_INK, 0.12),
            SymbolShape::Polyline {
                weight: Weight::Outline,
                ..
            }
            | SymbolShape::Circle {
                weight: Weight::Outline,
                ..
            } => ("#3b4e63", 0.22),
            SymbolShape::Polyline {
                weight: Weight::Fine,
                ..
            }
            | SymbolShape::Circle {
                weight: Weight::Fine,
                ..
            } => ("#84909e", 0.09),
            _ => ("#627489", 0.14),
        };
        let (color, stroke_w) = match &shape {
            SymbolShape::Polyline {
                weight: Weight::Outline,
                ..
            }
            | SymbolShape::Circle {
                weight: Weight::Outline,
                ..
            } if fixture.kind.is_structural() => (crate::io::export::STRUCTURE_INK, 0.25),
            _ if fixture.kind.is_structural() => (crate::io::export::STRUCTURE_INK, 0.1),
            _ => (color, stroke_w),
        };
        match shape {
            SymbolShape::Polyline {
                points,
                closed,
                dashed,
                weight,
            } => {
                let pts = points
                    .iter()
                    .map(|local| {
                        let (px, py) = pt(fixture.to_world(*local));
                        format!("{px:.2},{py:.2}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let elem = if closed { "polygon" } else { "polyline" };
                let fill = if interior && closed && weight == Weight::Outline {
                    "#ffffff"
                } else {
                    "none"
                };
                let dash = if dashed {
                    " stroke-dasharray=\"1.2 0.8\""
                } else {
                    ""
                };
                let _ = writeln!(
                    svg,
                    "<{elem} points=\"{pts}\" fill=\"{fill}\" stroke=\"{color}\" stroke-width=\"{stroke_w:.2}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"{dash}/>"
                );
            }
            SymbolShape::Circle {
                center,
                radius,
                weight,
            } => {
                let fill = if interior && weight == Weight::Outline {
                    "#ffffff"
                } else {
                    "none"
                };
                let (cx, cy) = pt(fixture.to_world(center));
                let _ = writeln!(
                    svg,
                    "<circle cx=\"{cx:.2}\" cy=\"{cy:.2}\" r=\"{:.2}\" fill=\"{fill}\" stroke=\"{color}\" stroke-width=\"{stroke_w:.2}\"/>",
                    radius * mm_per_m
                );
            }
        }
    }
}

fn write_sheet_discipline_overlay(
    svg: &mut String,
    project: &Project,
    discipline: Discipline,
    pt: &dyn Fn(Point) -> (f64, f64),
    mm_per_m: f64,
    conduit_space: super::conduits::SheetConduitSpace,
    labels: &mut text::PlanLabels,
) {
    let _ = writeln!(
        svg,
        "<g id=\"disciplina-foco\" data-discipline=\"{}\">",
        discipline.key()
    );
    for fixture in &project.fixtures {
        if !fixture_in_discipline_overlay(discipline, fixture) {
            continue;
        }
        if !project.category_visible(Project::fixture_category(fixture)) {
            continue;
        }
        write_sheet_fixture(svg, fixture, pt, mm_per_m);
    }
    match discipline {
        Discipline::Structure => {
            if project.category_visible(LayerCategory::Structure) {
                super::conduits::write_structure_scoped(
                    svg,
                    project,
                    crate::domain::structure::StructureMarksScope::Superstructure,
                    pt,
                    mm_per_m,
                    (0.25, 0.15, (mm_per_m * 0.12).clamp(1.4, 2.4)),
                );
            }
        }
        Discipline::Foundations => {
            if project.category_visible(LayerCategory::Structure) {
                super::conduits::write_structure_scoped(
                    svg,
                    project,
                    crate::domain::structure::StructureMarksScope::Foundations,
                    pt,
                    mm_per_m,
                    (0.25, 0.15, (mm_per_m * 0.12).clamp(1.4, 2.4)),
                );
            }
        }
        Discipline::Electrical => {
            if project.category_visible(LayerCategory::Electrical) {
                super::conduits::write_sheet_conduits(
                    svg,
                    project,
                    pt,
                    mm_per_m,
                    (0.25, 0.15, (mm_per_m * 0.11).clamp(1.3, 2.2)),
                    conduit_space,
                    labels,
                );
            }
        }
        Discipline::Plumbing => super::plumbing::write_plumbing(
            svg,
            project,
            pt,
            &super::plumbing::Marks {
                radius: (mm_per_m * 0.018).clamp(0.6, 1.1),
                stroke: 0.3,
                font: Some((mm_per_m * 0.04).clamp(1.4, 2.2)),
            },
        ),
        Discipline::All | Discipline::Architecture => {}
    }
    svg.push_str("</g>\n");
}

fn effective_scale_with_overlay(
    project: &Project,
    layout: &SheetLayout,
    focused_overlay: Option<(&Project, Discipline)>,
    revision_item: Option<&SheetItem>,
) -> f64 {
    let (frame_x, frame_y, frame_w, frame_h) = layout.printable_rect_mm();
    let bounds_source = focused_overlay.map_or(project, |(overlay, _)| overlay);
    let crop = project
        .graphics
        .rendering
        .as_ref()
        .and_then(|rendering| rendering.crop);
    let (min, max) = match crop {
        Some([low, high]) => (low, high),
        None => layout_fit::sheet_bounds(project, focused_overlay.map(|(view, _)| view)),
    };
    let plan_w_m = (max.x - min.x).max(0.5);
    let plan_h_m = (max.y - min.y).max(0.5);
    let frame = PaperRect {
        left: frame_x,
        top: frame_y,
        width: frame_w,
        height: frame_h,
    };
    let wire_legend = bounds_source.category_visible(LayerCategory::Electrical)
        && !bounds_source.conduits.is_empty();
    let beside_schedules = layout_fit::legend_beside_schedules(
        layout,
        frame_w,
        project.schedules.include_on_sheet,
        wire_legend,
    );
    let footer = layout_fit::footer_reserve_mm(
        layout,
        frame_w,
        frame_h,
        wire_legend,
        beside_schedules,
        revision_item,
    );
    let dimensions = project.category_visible(LayerCategory::Dimensions)
        && (building_dimensions(project).is_some() || !project.dimensions.is_empty());
    let plan_rect = layout_fit::plan_rect(
        frame,
        footer,
        project.schedules.include_on_sheet,
        layout.title_block.show_north,
        dimensions,
        plan_w_m,
        plan_h_m,
    );
    let geometry = plan_rect.geometry_rect(dimensions);
    let required = 1000.0 * (plan_w_m / geometry.width).max(plan_h_m / geometry.height);
    layout_fit::export_scale_denominator(layout.scale, required)
}

/// Computes the exact effective scale denominator that `scaled_sheet_svg` will
/// use for `project` on `layout`, taking into account margins, title block,
/// legend, schedules, north arrow and exterior dimension chains.
pub(crate) fn effective_scale_denominator(project: &Project, layout: &SheetLayout) -> f64 {
    effective_scale_with_overlay(project, layout, None, None)
}

/// Computes the exact effective scale denominator that `scaled_sheet_svg_for_view`
/// produces for `view` (including discipline overlays, floor selection, active
/// plan view, wire legend, schedules, north arrow and exterior dimension chains).
pub(crate) fn effective_scale_denominator_for_view(project: &Project, view: &ExportView) -> f64 {
    let base = project_on_floor(project, view.floor_id);
    let themed_base = match base.graphics.active_view {
        Some(active)
            if base.graphics.view(active).is_none_or(|pv| {
                pv.floor_id.is_none() || pv.floor_id == base.floors.active_floor_id
            }) =>
        {
            base.for_plan_view(active)
                .unwrap_or_else(|| base.into_owned())
        }
        _ => base.into_owned(),
    };
    if view.discipline.focus().is_some() {
        let underlay = themed_base.for_underlay(view.discipline, &view.hidden_layers);
        let overlay = themed_base.for_view(view.discipline, &view.hidden_layers);
        effective_scale_with_overlay(
            &underlay,
            &themed_base.sheet,
            Some((&overlay, view.discipline)),
            None,
        )
    } else {
        let shown = themed_base.for_view(view.discipline, &view.hidden_layers);
        effective_scale_with_overlay(&shown, &themed_base.sheet, None, None)
    }
}

/// Returns `Some((min_width_mm, min_height_mm))` when `project` does not fit
/// inside `layout` at its requested `layout.scale`, giving the exact minimum
/// physical sheet dimensions needed to draw `project` at `layout.scale` without
/// shrinking. Returns `None` when `layout.scale` already fits cleanly.
pub(crate) fn minimum_sheet_mm_for_scale(
    project: &Project,
    layout: &SheetLayout,
) -> Option<(f64, f64)> {
    let eff = effective_scale_denominator(project, layout);
    if eff <= layout.scale.denominator() + 1e-6 {
        return None;
    }
    let crop = project
        .graphics
        .rendering
        .as_ref()
        .and_then(|rendering| rendering.crop);
    let (min, max) = match crop {
        Some([low, high]) => (low, high),
        None => layout_fit::sheet_bounds(project, None),
    };
    let plan_w_m = (max.x - min.x).max(0.5);
    let plan_h_m = (max.y - min.y).max(0.5);
    let mm_per_m = layout.scale.mm_per_meter();
    let dimensions = project.category_visible(LayerCategory::Dimensions)
        && (building_dimensions(project).is_some() || !project.dimensions.is_empty());
    let dim_pad = if dimensions { 20.0 } else { 8.0 };
    let need_plan_w = plan_w_m * mm_per_m + dim_pad + 2.0;
    let need_plan_h = plan_h_m * mm_per_m + dim_pad + 2.0;
    let right_extra = if project.schedules.include_on_sheet {
        95.0
    } else if layout.title_block.show_north {
        24.0
    } else {
        0.0
    };
    let need_frame_w = (need_plan_w + right_extra).max(260.0);
    let wire_legend =
        project.category_visible(LayerCategory::Electrical) && !project.conduits.is_empty();
    let beside_schedules = layout_fit::legend_beside_schedules(
        layout,
        need_frame_w,
        project.schedules.include_on_sheet,
        wire_legend,
    );
    let footer = layout_fit::footer_reserve_mm(
        layout,
        need_frame_w,
        2000.0,
        wire_legend,
        beside_schedules,
        None,
    );
    let need_frame_h = need_plan_h + footer;
    let need_w =
        (need_frame_w + layout.margins.left_mm + layout.margins.right_mm).clamp(100.0, 5000.0);
    let need_h =
        (need_frame_h + layout.margins.top_mm + layout.margins.bottom_mm).clamp(100.0, 5000.0);
    Some((need_w, need_h))
}

/// Renders the project onto its configured physical sheet (`A4`–`A0` or custom).
/// The SVG uses physical millimetres and records the scale that fits the plan.
pub fn scaled_sheet_svg(project: &Project) -> String {
    scaled_sheet_svg_with_overlay(project, None, None).drawing
}

/// Renders one view/tab onto the project's configured physical sheet, matching
/// the tab's discipline (with faded architectural reference
/// underlay for specialized disciplines), floor, hidden layers and pagination.
pub fn scaled_sheet_svg_for_view(
    project: &Project,
    view: &ExportView,
    sheet_page: Option<(usize, usize)>,
) -> String {
    render_sheet_view(project, view, sheet_page).drawing
}

fn render_sheet_view(
    project: &Project,
    view: &ExportView,
    sheet_page: Option<(usize, usize)>,
) -> RenderedSheet {
    let base = project_on_floor(project, view.floor_id);
    let mut themed_base = match base.graphics.active_view {
        Some(active)
            if base.graphics.view(active).is_none_or(|pv| {
                pv.floor_id.is_none() || pv.floor_id == base.floors.active_floor_id
            }) =>
        {
            base.for_plan_view(active)
                .unwrap_or_else(|| base.into_owned())
        }
        _ => base.into_owned(),
    };
    let multi_floor = themed_base.floors.levels.len() > 1;
    let floor_suffix = if multi_floor {
        themed_base
            .active_floor()
            .map(|f| format!(" · {}", f.name))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let default_title = themed_base.sheet.title_block.drawing_title.trim();
    if view.discipline.focus().is_some()
        || default_title.is_empty()
        || default_title.eq_ignore_ascii_case("Planta Baixa")
        || sheet_page.is_some()
    {
        themed_base.sheet.title_block.drawing_title =
            format!("{}{}", view.discipline.sheet_title(), floor_suffix);
    }
    if let Some((index, total)) = sheet_page {
        themed_base.sheet.title_block.sheet_number = format!("{index:02}/{total:02}");
    }
    if view.discipline.focus().is_some() {
        let underlay = themed_base.for_underlay(view.discipline, &view.hidden_layers);
        let overlay = themed_base.for_view(view.discipline, &view.hidden_layers);
        scaled_sheet_svg_with_overlay(&underlay, Some((&overlay, view.discipline)), None)
    } else {
        let shown = themed_base.for_view(view.discipline, &view.hidden_layers);
        scaled_sheet_svg_with_overlay(&shown, None, None)
    }
}

fn scaled_sheet_svg_with_overlay(
    project: &Project,
    focused_overlay: Option<(&Project, Discipline)>,
    revision_item: Option<&SheetItem>,
) -> RenderedSheet {
    let layout = &project.sheet;
    let (sheet_w, sheet_h) = layout.sheet_mm();
    let (frame_x, frame_y, frame_w, frame_h) = layout.printable_rect_mm();
    let bounds_source = focused_overlay.map_or(project, |(overlay, _)| overlay);
    // A cropped view (a dependent view's part) fits and shows its crop (T-15).
    let crop = project
        .graphics
        .rendering
        .as_ref()
        .and_then(|rendering| rendering.crop);
    let (min, max) = match crop {
        Some([low, high]) => (low, high),
        None => layout_fit::sheet_bounds(project, focused_overlay.map(|(view, _)| view)),
    };
    let plan_w_m = (max.x - min.x).max(0.5);
    let plan_h_m = (max.y - min.y).max(0.5);
    let frame = PaperRect {
        left: frame_x,
        top: frame_y,
        width: frame_w,
        height: frame_h,
    };
    let wire_legend = bounds_source.category_visible(LayerCategory::Electrical)
        && !bounds_source.conduits.is_empty();
    let beside_schedules = layout_fit::legend_beside_schedules(
        layout,
        frame_w,
        project.schedules.include_on_sheet,
        wire_legend,
    );
    let footer = layout_fit::footer_reserve_mm(
        layout,
        frame_w,
        frame_h,
        wire_legend,
        beside_schedules,
        revision_item,
    );
    let dimensions = project.category_visible(LayerCategory::Dimensions)
        && (building_dimensions(project).is_some() || !project.dimensions.is_empty());
    let plan_rect = layout_fit::plan_rect(
        frame,
        footer,
        project.schedules.include_on_sheet,
        layout.title_block.show_north,
        dimensions,
        plan_w_m,
        plan_h_m,
    );
    let PaperRect {
        left: plan_left,
        top: plan_top,
        width: plan_width,
        height: plan_height,
    } = plan_rect;
    let geometry = plan_rect.geometry_rect(dimensions);
    let required = 1000.0 * (plan_w_m / geometry.width).max(plan_h_m / geometry.height);
    let denominator = layout_fit::export_scale_denominator(layout.scale, required);
    let mm_per_m = 1000.0 / denominator;
    let effective_scale = if denominator == layout.scale.denominator() {
        layout.scale
    } else {
        DrawingScale::Custom { denominator }
    };
    let scale_label = if denominator > effective_scale.denominator() {
        format!("1:{denominator:.0}")
    } else {
        effective_scale.label()
    };
    let requested_label = layout.scale.label();
    let origin_x = geometry.left + (geometry.width - plan_w_m * mm_per_m) * 0.5;
    let origin_y = geometry.top + (geometry.height - plan_h_m * mm_per_m) * 0.5;

    let scaled_style = project
        .graphics
        .scaled_doc_style(&project.doc_style, effective_scale);
    let doc_style = &scaled_style;
    let wall_color = doc_style.wall_color();
    let opening_color = doc_style.opening_color();
    let dim_color = doc_style.dimension_color();
    let room_fill = doc_style.room_fill();
    let font_family = escaped(&doc_style.font_family);

    let pt = |p: Point| -> (f64, f64) {
        (
            origin_x + (p.x - min.x) * mm_per_m,
            origin_y + (p.y - min.y) * mm_per_m,
        )
    };

    let sheet_label_geometry = project
        .label_obstacles()
        .into_iter()
        .map(|(a, b)| Area::from_corners(pt(a), pt(b)))
        .collect();

    let plan_content = Area::from_corners(pt(min), pt(max));
    let conduit_space = super::conduits::SheetConduitSpace {
        bounds: if crop.is_some() {
            plan_content
        } else {
            Area::from_corners(
                (plan_rect.left, plan_rect.top),
                (
                    plan_rect.left + plan_rect.width,
                    plan_rect.top + plan_rect.height,
                ),
            )
        },
        content: crop.is_none().then_some(Area::from_corners(
            (plan_content.min_x - 7.0, plan_content.min_y - 7.0),
            (plan_content.max_x + 7.0, plan_content.max_y + 7.0),
        )),
    };
    let mut sheet_labels = text::PlanLabels::new(conduit_space.bounds, sheet_label_geometry);

    let mut svg = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{sheet_w:.2}mm\" height=\"{sheet_h:.2}mm\" viewBox=\"0 0 {sheet_w:.2} {sheet_h:.2}\" data-escala-solicitada=\"{requested_label}\" data-escala-efetiva=\"{scale_label}\">\n\
         <rect width=\"{sheet_w:.2}\" height=\"{sheet_h:.2}\" fill=\"#ffffff\"/>\n\
         <defs><clipPath id=\"sheet-viewport\"><rect x=\"{plan_left:.2}\" y=\"{plan_top:.2}\" width=\"{plan_width:.2}\" height=\"{plan_height:.2}\"/></clipPath></defs>\n"
    );

    // Outer sheet cut guide and ABNT drawing margin frame.
    let _ = writeln!(
        svg,
        "<g id=\"prancha-moldura\">\n\
         <rect x=\"0\" y=\"0\" width=\"{sheet_w:.2}\" height=\"{sheet_h:.2}\" fill=\"none\" stroke=\"#b8c4d0\" stroke-width=\"0.25\"/>\n\
         <rect x=\"{frame_x:.2}\" y=\"{frame_y:.2}\" width=\"{frame_w:.2}\" height=\"{frame_h:.2}\" fill=\"none\" stroke=\"#1d2836\" stroke-width=\"0.50\"/>\n\
         </g>"
    );

    let _ = writeln!(
        svg,
        "<g id=\"planta-escala\" clip-path=\"url(#sheet-viewport)\">"
    );
    if let Some([low, high]) = crop {
        let (x0, y0) = pt(low);
        let (x1, y1) = pt(high);
        let _ = writeln!(
            svg,
            "<defs><clipPath id=\"vista-recorte\"><rect x=\"{x0:.2}\" y=\"{y0:.2}\" width=\"{:.2}\" height=\"{:.2}\"/></clipPath></defs><g clip-path=\"url(#vista-recorte)\" data-recorte=\"vista\">",
            x1 - x0,
            y1 - y0
        );
    }

    let terrain_start = svg.len();
    // Terrain.
    if project.category_visible(LayerCategory::Terrain)
        && let Some(terrain) = &project.terrain
    {
        let outline = terrain.outline();
        let points_str: String = outline
            .iter()
            .map(|p| {
                let (x, y) = pt(*p);
                format!("{x:.2},{y:.2}")
            })
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(
            svg,
            "<polygon points=\"{points_str}\" fill=\"#f8fbfe\" stroke=\"#5e8bbf\" stroke-width=\"0.25\" stroke-dasharray=\"4.0 1.2 0.8 1.2\"/>"
        );
    }

    super::view_graphics::finish_override(
        &mut svg,
        terrain_start,
        project,
        None,
        crate::domain::graphics::StyleCategory::Terrain,
    );

    // Projected solar shadows on the lot when enabled (#130).
    if project.comfort.solar.show_shadows_on_plan {
        let solar = crate::domain::comfort::solar::solar_study_report(project);
        if solar.position.above_horizon && !solar.shadows.is_empty() {
            let _ = writeln!(svg, "<g opacity=\"0.26\" fill=\"#2c3e50\">");
            for shadow in &solar.shadows {
                if shadow.polygon.len() < 3 {
                    continue;
                }
                let pts: String = shadow
                    .polygon
                    .iter()
                    .map(|p| {
                        let (x, y) = pt(*p);
                        format!("{x:.2},{y:.2}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = writeln!(svg, "<polygon points=\"{pts}\"/>");
            }
            let _ = writeln!(svg, "</g>");
        }
    }

    // Rooms and material hatches.
    if project.category_visible(LayerCategory::Rooms) {
        for room in &project.rooms {
            let room_start = svg.len();
            let Some(poly) = project.room_polygon(room) else {
                continue;
            };
            let pts: String = poly
                .iter()
                .map(|p| {
                    let (x, y) = pt(*p);
                    format!("{x:.2},{y:.2}")
                })
                .collect::<Vec<_>>()
                .join(" ");
            let fill = match (&room.fill, room.hatch) {
                // The two-layer hatch's background (T-19).
                (
                    Some(crate::domain::hatch::RoomFill {
                        background: Some(color),
                        ..
                    }),
                    _,
                ) if !doc_style.monochrome => crate::domain::hatch::RoomFill::hex(*color),
                (_, Some(style))
                    if style.pattern == HatchPattern::Solid && !doc_style.monochrome =>
                {
                    style.hex_color()
                }
                _ => room_fill.to_owned(),
            };
            let _ = writeln!(svg, "<polygon points=\"{pts}\" fill=\"{fill}\"/>");
            if let Some(fill) = &room.fill {
                let stroke = if doc_style.monochrome {
                    "#444444".to_owned()
                } else {
                    crate::domain::hatch::RoomFill::hex(fill.color)
                };
                for (a, b) in project.room_fill_segments(room, &poly) {
                    let (x1, y1) = pt(a);
                    let (x2, y2) = pt(b);
                    let _ = writeln!(
                        svg,
                        "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{stroke}\" stroke-width=\"{:.2}\" data-pat=\"sim\"/>",
                        doc_style.hatch_pen_mm
                    );
                }
            }
            if let Some(style) = room.hatch {
                let stroke = if doc_style.monochrome {
                    "#444444".to_owned()
                } else {
                    style.hex_color()
                };
                for (a, b) in hatch_segments_in_polygon(&poly, &style) {
                    let (x1, y1) = pt(a);
                    let (x2, y2) = pt(b);
                    let _ = writeln!(
                        svg,
                        "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{stroke}\" stroke-width=\"{:.2}\" opacity=\"0.8\"/>",
                        doc_style.hatch_pen_mm
                    );
                }
            }
            super::view_graphics::finish_override(
                &mut svg,
                room_start,
                project,
                Some(crate::domain::element::Element::Room(room.id)),
                crate::domain::graphics::StyleCategory::Rooms,
            );
        }
    }

    // Architectural double-line (hollow) walls at exact scaled thickness in
    // three passes so L-, T-, and X-junctions merge seamlessly:
    //   1) outer dark contour (junction patches + wall runs),
    //   2) inner white hollow cavity (inset junctions + inset runs),
    //   3) openings (jambs, doors, windows, passages) on top.
    let base_wall_mm = (project.masonry.thickness() * mm_per_m).max(doc_style.wall_pen_mm);
    let border_mm = doc_style.wall_pen_mm.min(base_wall_mm * 0.28).max(0.18);
    let draw_hollow = base_wall_mm >= 2.0 * border_mm + 0.3;

    let sheet_walls: Vec<_> = if project.category_visible(LayerCategory::Walls) {
        project
            .walls
            .iter()
            .filter(|wall| project.is_wall_drawn_straight(wall))
            .map(|wall| {
                let wall_w_mm = (wall.thickness() * mm_per_m).max(doc_style.wall_pen_mm);
                let half_w = wall_w_mm * 0.5;
                let (x, y) = pt(wall.start);
                let len_mm = wall.length() * mm_per_m;
                let angle = (wall.end.y - wall.start.y)
                    .atan2(wall.end.x - wall.start.x)
                    .to_degrees();
                let mut openings: Vec<_> = project
                    .openings
                    .iter()
                    .filter(|o| o.wall_id == wall.id)
                    .collect();
                openings.sort_by(|a, b| a.t.total_cmp(&b.t));
                let mut runs = Vec::with_capacity(openings.len() + 1);
                let mut cursor = 0.0;
                let mut run_start = -half_w;
                for op in &openings {
                    let half = op.width() * mm_per_m * 0.5;
                    let center = op.t * len_mm;
                    let left = center - half;
                    let right = center + half;
                    if left > cursor {
                        runs.push((run_start, left));
                    }
                    cursor = right;
                    run_start = right;
                }
                if cursor < len_mm {
                    runs.push((run_start, len_mm + half_w));
                }
                (wall_w_mm, half_w, x, y, len_mm, angle, openings, runs)
            })
            .collect()
    } else {
        Vec::new()
    };

    let walls_start = svg.len();
    // Pass 1: outer contours.
    if project.category_visible(LayerCategory::Walls) {
        for junction in project.wall_junctions() {
            let pts: String = junction
                .outline
                .iter()
                .map(|p| {
                    let (x, y) = pt(*p);
                    format!("{x:.2},{y:.2}")
                })
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(svg, "<polygon points=\"{pts}\" fill=\"{wall_color}\"/>");
        }
    }
    for &(wall_w_mm, half_w, x, y, _, angle, _, ref runs) in &sheet_walls {
        let _ = writeln!(
            svg,
            "<g transform=\"translate({x:.2} {y:.2}) rotate({angle:.3})\">"
        );
        for &(x0, x1) in runs {
            let w = (x1 - x0).max(0.0);
            if w > 0.02 {
                let _ = writeln!(
                    svg,
                    "<rect x=\"{x0:.2}\" y=\"{:.2}\" width=\"{w:.2}\" height=\"{wall_w_mm:.2}\" fill=\"{wall_color}\"/>",
                    -half_w
                );
            }
        }
        svg.push_str("</g>\n");
    }

    // Pass 2: inner white hollow cavity.
    if draw_hollow && project.category_visible(LayerCategory::Walls) {
        let border_m = border_mm / mm_per_m;
        for junction in project.wall_junctions_with_inset(border_m) {
            let pts: String = junction
                .outline
                .iter()
                .map(|p| {
                    let (x, y) = pt(*p);
                    format!("{x:.2},{y:.2}")
                })
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(svg, "<polygon points=\"{pts}\" fill=\"#ffffff\"/>");
        }
    }
    for &(wall_w_mm, half_w, x, y, _, angle, _, ref runs) in &sheet_walls {
        let inner_h = wall_w_mm - 2.0 * border_mm;
        if inner_h < 0.3 {
            continue;
        }
        let _ = writeln!(
            svg,
            "<g transform=\"translate({x:.2} {y:.2}) rotate({angle:.3})\">"
        );
        for &(x0, x1) in runs {
            let ix0 = x0 + border_mm;
            let ix1 = x1 - border_mm;
            if ix1 - ix0 > 0.1 {
                let _ = writeln!(
                    svg,
                    "<rect x=\"{ix0:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{inner_h:.2}\" fill=\"#ffffff\"/>",
                    -(half_w - border_mm),
                    ix1 - ix0
                );
            }
        }
        svg.push_str("</g>\n");
    }

    super::view_graphics::finish_override(
        &mut svg,
        walls_start,
        project,
        None,
        crate::domain::graphics::StyleCategory::Walls,
    );
    super::view_graphics::wall_overlays(&mut svg, project, &pt);

    // Pass 3: openings (jambs, doors, windows, passages) on top of walls.
    for &(wall_w_mm, half_w, x, y, len_mm, angle, ref openings, _) in &sheet_walls {
        if openings.is_empty() {
            continue;
        }
        let _ = writeln!(
            svg,
            "<g transform=\"translate({x:.2} {y:.2}) rotate({angle:.3})\">"
        );
        for op in openings {
            let linework = project
                .graphics
                .linework_for(crate::domain::element::Element::Opening(op.id));
            if linework.is_some_and(|line| line.invisible) {
                continue;
            }
            let opening_start = svg.len();
            let half = op.width() * mm_per_m * 0.5;
            let center = op.t * len_mm;
            let left = center - half;
            let right = center + half;
            for jamb_x in [left, right] {
                let _ = writeln!(
                    svg,
                    "<line x1=\"{jamb_x:.2}\" y1=\"{:.2}\" x2=\"{jamb_x:.2}\" y2=\"{half_w:.2}\" stroke=\"{wall_color}\" stroke-width=\"{border_mm:.2}\"/>",
                    -half_w
                );
            }
            // A window above the cut plane is seen from below: dashed (T-13).
            let above = matches!(
                project.opening_range_zone(op),
                crate::domain::graphics::RangeZone::Above
                    | crate::domain::graphics::RangeZone::Hidden
            );
            let pattern_dash = linework
                .and_then(|line| line.pattern.as_deref())
                .and_then(|name| project.graphics.pattern(name))
                .and_then(|pattern| pattern.dasharray());
            let group_dash = pattern_dash.or_else(|| above.then(|| "1.20 0.80".to_owned()));
            if let Some(dash) = &group_dash {
                let _ = writeln!(
                    svg,
                    "<g stroke-dasharray=\"{dash}\" data-intervalo-vista=\"acima\">"
                );
            }
            match op.kind {
                OpeningKind::Door | OpeningKind::Gate => {
                    use crate::domain::openings::DoorType;
                    let leaf = half * 2.0;
                    let side = if op.flip_side { -1.0 } else { 1.0 };
                    let (hinge, along) = if op.flip_hinge {
                        (right, -1.0)
                    } else {
                        (left, 1.0)
                    };
                    match op.effective_door_type() {
                        DoorType::Swing => {
                            let arc: String = (0..=16)
                                .map(|s| {
                                    let theta = std::f64::consts::FRAC_PI_2 * s as f64 / 16.0;
                                    format!(
                                        "{:.2},{:.2}",
                                        hinge + along * theta.sin() * leaf,
                                        side * theta.cos() * leaf
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(" ");
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{hinge:.2}\" y1=\"0\" x2=\"{hinge:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><polyline points=\"{arc}\" fill=\"none\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\"/>",
                                side * leaf,
                                doc_style.opening_pen_mm,
                                doc_style.dimension_pen_mm
                            );
                        }
                        DoorType::DoubleSwing => {
                            for (h, dir_h) in [(left, 1.0), (right, -1.0)] {
                                let arc: String = (0..=12)
                                    .map(|s| {
                                        let theta = std::f64::consts::FRAC_PI_2 * s as f64 / 12.0;
                                        format!(
                                            "{:.2},{:.2}",
                                            h + dir_h * theta.sin() * half,
                                            side * theta.cos() * half
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                let _ = writeln!(
                                    svg,
                                    "<line x1=\"{h:.2}\" y1=\"0\" x2=\"{h:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><polyline points=\"{arc}\" fill=\"none\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\"/>",
                                    side * half,
                                    doc_style.opening_pen_mm,
                                    doc_style.dimension_pen_mm
                                );
                            }
                        }
                        DoorType::UnevenSwing => {
                            let pairs = if op.flip_hinge {
                                [(right, -1.0, leaf * 0.67), (left, 1.0, leaf * 0.33)]
                            } else {
                                [(left, 1.0, leaf * 0.67), (right, -1.0, leaf * 0.33)]
                            };
                            for (h, dir_h, r) in pairs {
                                let arc: String = (0..=12)
                                    .map(|s| {
                                        let theta = std::f64::consts::FRAC_PI_2 * s as f64 / 12.0;
                                        format!(
                                            "{:.2},{:.2}",
                                            h + dir_h * theta.sin() * r,
                                            side * theta.cos() * r
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                let _ = writeln!(
                                    svg,
                                    "<line x1=\"{h:.2}\" y1=\"0\" x2=\"{h:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><polyline points=\"{arc}\" fill=\"none\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\"/>",
                                    side * r,
                                    doc_style.opening_pen_mm,
                                    doc_style.dimension_pen_mm
                                );
                            }
                        }
                        DoorType::OpposingSwing => {
                            for (h, dir_h, s) in [(left, 1.0, side), (right, -1.0, -side)] {
                                let arc: String = (0..=12)
                                    .map(|st| {
                                        let theta = std::f64::consts::FRAC_PI_2 * st as f64 / 12.0;
                                        format!(
                                            "{:.2},{:.2}",
                                            h + dir_h * theta.sin() * half,
                                            s * theta.cos() * half
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                let _ = writeln!(
                                    svg,
                                    "<line x1=\"{h:.2}\" y1=\"0\" x2=\"{h:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><polyline points=\"{arc}\" fill=\"none\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\"/>",
                                    s * half,
                                    doc_style.opening_pen_mm,
                                    doc_style.dimension_pen_mm
                                );
                            }
                        }
                        DoorType::Sliding => {
                            let y_leaf = side * (wall_w_mm * 0.5 + 0.8);
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{hinge:.2}\" y1=\"{y_leaf:.2}\" x2=\"{:.2}\" y2=\"{y_leaf:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                                hinge + along * leaf,
                                doc_style.opening_pen_mm * 1.3
                            );
                        }
                        DoorType::DoubleSliding => {
                            let y1 = side * (wall_w_mm * 0.5 + 0.6);
                            let y2 = side * (wall_w_mm * 0.5 + 1.1);
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"{y1:.2}\" x2=\"{center:.2}\" y2=\"{y1:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><line x1=\"{center:.2}\" y1=\"{y2:.2}\" x2=\"{right:.2}\" y2=\"{y2:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                                doc_style.opening_pen_mm * 1.2,
                                doc_style.opening_pen_mm * 1.2
                            );
                        }
                        DoorType::BypassSliding => {
                            let oy = (wall_w_mm * 0.20).max(0.3);
                            let ov = (half * 0.14).min(1.0);
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><line x1=\"{:.2}\" y1=\"{oy:.2}\" x2=\"{right:.2}\" y2=\"{oy:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                                -oy,
                                center + ov,
                                -oy,
                                doc_style.opening_pen_mm * 1.2,
                                center - ov,
                                doc_style.opening_pen_mm * 1.2
                            );
                        }
                        DoorType::PocketSliding => {
                            let pocket = hinge - along * leaf;
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{hinge:.2}\" y1=\"0\" x2=\"{pocket:.2}\" y2=\"0\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.2 0.8\"/><line x1=\"{hinge:.2}\" y1=\"0\" x2=\"{:.2}\" y2=\"0\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                                doc_style.dimension_pen_mm,
                                hinge + along * (leaf * 0.65),
                                doc_style.opening_pen_mm * 1.3
                            );
                        }
                        DoorType::SlidingGlass => {
                            let oy = (wall_w_mm * 0.25).max(0.35);
                            let ov = (half * 0.14).min(1.0);
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/><line x1=\"{:.2}\" y1=\"{oy:.2}\" x2=\"{right:.2}\" y2=\"{oy:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                                -oy,
                                center + ov,
                                -oy,
                                doc_style.opening_pen_mm,
                                center - ov,
                                doc_style.opening_pen_mm
                            );
                        }
                        DoorType::Pivot => {
                            let pivot = hinge + along * (leaf * 0.20);
                            let _ = writeln!(
                                svg,
                                "<circle cx=\"{pivot:.2}\" cy=\"0\" r=\"0.4\" fill=\"{wall_color}\"/><line x1=\"{pivot:.2}\" y1=\"{:.2}\" x2=\"{pivot:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                                -side * leaf * 0.20,
                                side * leaf * 0.80,
                                doc_style.opening_pen_mm
                            );
                        }
                        DoorType::Bifold => {
                            let step = leaf * 0.72 / 4.0;
                            let peak = half * 0.55;
                            let pts: String = (0..=4)
                                .map(|i| {
                                    let y = if i % 2 == 1 { side * peak } else { 0.0 };
                                    format!("{:.2},{y:.2}", hinge + along * step * i as f64)
                                })
                                .collect::<Vec<_>>()
                                .join(" ");
                            let _ = writeln!(
                                svg,
                                "<polyline points=\"{pts}\" fill=\"none\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                                doc_style.opening_pen_mm
                            );
                        }
                        DoorType::DoubleBifold => {
                            let step = half * 0.72 / 2.0;
                            let peak = half * 0.45;
                            let _ = writeln!(
                                svg,
                                "<polyline points=\"{left:.2},0 {:.2},{:.2} {:.2},0\" fill=\"none\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><polyline points=\"{right:.2},0 {:.2},{:.2} {:.2},0\" fill=\"none\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                                left + step,
                                side * peak,
                                left + step * 2.0,
                                doc_style.opening_pen_mm,
                                right - step,
                                side * peak,
                                right - step * 2.0,
                                doc_style.opening_pen_mm
                            );
                        }
                        DoorType::OverheadGarage => {
                            let depth = (leaf * 0.55).max(3.0);
                            let y_d = side * depth;
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"0\" x2=\"{right:.2}\" y2=\"0\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><polyline points=\"{left:.2},0 {left:.2},{y_d:.2} {right:.2},{y_d:.2} {right:.2},0\" fill=\"none\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.2 0.8\"/>",
                                doc_style.opening_pen_mm * 1.2,
                                doc_style.dimension_pen_mm
                            );
                        }
                        DoorType::Revolving => {
                            let d = half * std::f64::consts::FRAC_1_SQRT_2;
                            let _ = writeln!(
                                svg,
                                "<circle cx=\"{center:.2}\" cy=\"0\" r=\"{half:.2}\" fill=\"none\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\"/><line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/><line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                                doc_style.dimension_pen_mm,
                                center - d,
                                -d,
                                center + d,
                                d,
                                doc_style.opening_pen_mm,
                                center - d,
                                d,
                                center + d,
                                -d,
                                doc_style.opening_pen_mm
                            );
                        }
                    }
                }
                OpeningKind::SaloonDoor => {
                    let side = if op.flip_side { -1.0 } else { 1.0 };
                    for hinge in [left, right] {
                        let _ = writeln!(
                            svg,
                            "<line x1=\"{hinge:.2}\" y1=\"0\" x2=\"{hinge:.2}\" y2=\"{:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                            side * half,
                            doc_style.opening_pen_mm
                        );
                    }
                }
                OpeningKind::Gap => {
                    let _ = writeln!(
                        svg,
                        "<line x1=\"{left:.2}\" y1=\"0\" x2=\"{right:.2}\" y2=\"0\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.5 1.0\"/>",
                        doc_style.dimension_pen_mm
                    );
                }
                OpeningKind::Window => {
                    use crate::domain::openings::WindowType;
                    let off = (wall_w_mm * 0.25).max(0.4);
                    let side = if op.flip_side { -1.0 } else { 1.0 };
                    let _ = writeln!(
                        svg,
                        "<line x1=\"{left:.2}\" y1=\"{:.2}\" x2=\"{right:.2}\" y2=\"{:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/><line x1=\"{left:.2}\" y1=\"{off:.2}\" x2=\"{right:.2}\" y2=\"{off:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                        -off, -off, doc_style.opening_pen_mm, doc_style.opening_pen_mm
                    );
                    match op.effective_window_type() {
                        WindowType::Sliding => {
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"0\" x2=\"{right:.2}\" y2=\"0\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                                doc_style.dimension_pen_mm
                            );
                        }
                        WindowType::Basculante => {
                            let py = side * (off + 1.0);
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"{py:.2}\" x2=\"{right:.2}\" y2=\"{py:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.0 0.7\"/>",
                                doc_style.dimension_pen_mm
                            );
                        }
                        WindowType::MaximAr => {
                            let py = side * (off + 1.8);
                            let _ = writeln!(
                                svg,
                                "<polyline points=\"{left:.2},0 {center:.2},{py:.2} {right:.2},0\" fill=\"none\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.0 0.7\"/>",
                                doc_style.dimension_pen_mm
                            );
                        }
                        WindowType::Casement | WindowType::TiltTurn => {
                            let r = half * 0.75;
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"0\" x2=\"{left:.2}\" y2=\"{:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/><line x1=\"{right:.2}\" y1=\"0\" x2=\"{right:.2}\" y2=\"{:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                                side * r,
                                doc_style.dimension_pen_mm,
                                side * r,
                                doc_style.dimension_pen_mm
                            );
                        }
                        WindowType::Fixed => {
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"0\" x2=\"{right:.2}\" y2=\"0\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                                doc_style.opening_pen_mm
                            );
                        }
                        WindowType::BayWindow => {
                            let py = side * (off + 2.5);
                            let inset = half * 0.35;
                            let _ = writeln!(
                                svg,
                                "<polyline points=\"{left:.2},0 {:.2},{py:.2} {:.2},{py:.2} {right:.2},0\" fill=\"none\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                                left + inset,
                                right - inset,
                                doc_style.opening_pen_mm
                            );
                        }
                        WindowType::GardenWindow => {
                            let py = side * (off + 2.2);
                            let _ = writeln!(
                                svg,
                                "<polyline points=\"{left:.2},0 {left:.2},{py:.2} {right:.2},{py:.2} {right:.2},0\" fill=\"none\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/><line x1=\"{left:.2}\" y1=\"{:.2}\" x2=\"{right:.2}\" y2=\"{:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.0 0.7\"/>",
                                doc_style.opening_pen_mm,
                                py * 0.55,
                                py * 0.55,
                                doc_style.dimension_pen_mm
                            );
                        }
                        WindowType::WindowWall => {
                            let bays = ((op.width().max(0.4) / 0.90).round() as usize).clamp(2, 8);
                            let _ = writeln!(
                                svg,
                                "<line x1=\"{left:.2}\" y1=\"0\" x2=\"{right:.2}\" y2=\"0\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                                doc_style.opening_pen_mm
                            );
                            for i in 1..bays {
                                let x = left + (right - left) * (i as f64 / bays as f64);
                                let _ = writeln!(
                                    svg,
                                    "<line x1=\"{x:.2}\" y1=\"{:.2}\" x2=\"{x:.2}\" y2=\"{off:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                                    -off, doc_style.opening_pen_mm
                                );
                            }
                        }
                    }
                    if op.window_open_graphic
                        && !matches!(
                            op.effective_window_type(),
                            WindowType::Fixed | WindowType::WindowWall
                        )
                    {
                        let py = side * (off + 1.5);
                        let _ = writeln!(
                            svg,
                            "<line x1=\"{left:.2}\" y1=\"{py:.2}\" x2=\"{right:.2}\" y2=\"{py:.2}\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                            doc_style.dimension_pen_mm
                        );
                    }
                }
            }
            if group_dash.is_some() {
                svg.push_str("</g>\n");
            }
            super::view_graphics::finish_override(
                &mut svg,
                opening_start,
                project,
                Some(crate::domain::element::Element::Opening(op.id)),
                crate::domain::graphics::StyleCategory::Openings,
            );
        }
        svg.push_str("</g>\n");
    }

    // Fixtures, by where they fall in the view range (T-13).
    for fixture in &project.fixtures {
        let fixture_start = svg.len();
        if !project.category_visible(Project::fixture_category(fixture)) {
            continue;
        }
        let linework = project
            .graphics
            .linework_for(crate::domain::element::Element::Fixture(fixture.id));
        if linework.is_some_and(|line| line.invisible) {
            continue;
        }
        let pattern_dash = linework
            .and_then(|line| line.pattern.as_deref())
            .and_then(|name| project.graphics.pattern(name))
            .and_then(|pattern| pattern.dasharray());
        let group = match project.fixture_range_zone(fixture) {
            crate::domain::graphics::RangeZone::Hidden => continue,
            crate::domain::graphics::RangeZone::Above => Some(format!(
                "<g stroke-dasharray=\"{}\" data-intervalo-vista=\"acima\">",
                pattern_dash.as_deref().unwrap_or("1.50 1.00")
            )),
            crate::domain::graphics::RangeZone::Depth => {
                Some("<g opacity=\"0.45\" data-intervalo-vista=\"profundidade\">".to_owned())
            }
            _ => pattern_dash.map(|dash| format!("<g stroke-dasharray=\"{dash}\">")),
        };
        if let Some(open) = &group {
            let _ = writeln!(svg, "{open}");
        }
        write_sheet_fixture(&mut svg, fixture, &pt, mm_per_m);
        if group.is_some() {
            svg.push_str("</g>\n");
        }
        super::view_graphics::finish_override(
            &mut svg,
            fixture_start,
            project,
            Some(crate::domain::element::Element::Fixture(fixture.id)),
            crate::domain::graphics::StyleCategory::Fixtures,
        );
    }

    let structure_start = svg.len();
    // Beams and labels of the formwork plan.
    if project.category_visible(LayerCategory::Structure) {
        super::conduits::write_structure(
            &mut svg,
            project,
            &pt,
            mm_per_m,
            (0.25, 0.15, (mm_per_m * 0.12).clamp(1.4, 2.4)),
        );
    } else if focused_overlay.is_none() {
        // Only the architectural plan has no discipline overlay.
        super::conduits::write_structure_reference(
            &mut svg,
            project,
            &pt,
            mm_per_m,
            (0.25, 0.15, (mm_per_m * 0.12).clamp(1.4, 2.4)),
        );
    }

    super::view_graphics::finish_override(
        &mut svg,
        structure_start,
        project,
        None,
        crate::domain::graphics::StyleCategory::Structure,
    );

    let electrical_start = svg.len();
    // Conduits and their wiring.
    if project.category_visible(LayerCategory::Electrical) {
        super::conduits::write_sheet_conduits(
            &mut svg,
            project,
            &pt,
            mm_per_m,
            (0.25, 0.15, (mm_per_m * 0.11).clamp(1.3, 2.2)),
            conduit_space,
            &mut sheet_labels,
        );
    }

    super::view_graphics::finish_override(
        &mut svg,
        electrical_start,
        project,
        None,
        crate::domain::graphics::StyleCategory::Electrical,
    );

    // CAD Drawings.
    for drawing in &project.drawings {
        let drawing_start = svg.len();
        if !project.is_drawing_visible(drawing) {
            continue;
        }
        let outline = drawing.shape.outline();
        let Some((first, rest)) = outline.split_first() else {
            continue;
        };
        let (x, y) = pt(*first);
        let mut path = format!("M{x:.2} {y:.2}");
        for corner in rest {
            let (cx, cy) = pt(*corner);
            let _ = write!(path, " L{cx:.2} {cy:.2}");
        }
        let layer = project.effective_drawing_layer(drawing);
        let color = if doc_style.monochrome {
            wall_color.to_owned()
        } else {
            layer
                .map(|l| l.hex_color())
                .unwrap_or_else(|| wall_color.to_owned())
        };
        // Linework (T-13): its own pen, its own pattern or not drawn at all.
        let linework = project
            .graphics
            .linework_for(crate::domain::element::Element::Drawing(drawing.id));
        if linework.is_some_and(|line| line.invisible) {
            continue;
        }
        let width_mm = linework
            .and_then(|line| line.pen)
            .map(|pen| project.graphics.pens.width(pen, layout.scale.denominator()))
            .or_else(|| layer.map(|l| l.line_weight_mm))
            .unwrap_or(0.20);
        if let Some(pattern) = linework
            .and_then(|line| line.pattern.as_deref())
            .and_then(|name| project.graphics.pattern(name))
            .filter(|pattern| {
                pattern.has_text()
                    || pattern.shape != crate::domain::graphics::PatternShape::Straight
            })
        {
            let paper: Vec<(f64, f64)> = outline.iter().map(|corner| pt(*corner)).collect();
            svg.push_str(&pattern.svg_along(&paper, width_mm, &color, &font_family));
            continue;
        }
        let dash = linework
            .and_then(|line| line.pattern.as_deref())
            .and_then(|name| project.graphics.pattern(name))
            .map(|pattern| pattern.dasharray())
            .unwrap_or_else(|| {
                layer
                    .and_then(|l| l.line_type.svg_dasharray_mm())
                    .map(str::to_owned)
            })
            .map(|d| format!(" stroke-dasharray=\"{d}\""))
            .unwrap_or_default();
        let _ = writeln!(
            svg,
            "<path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{width_mm:.2}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"{dash}/>"
        );
        super::view_graphics::finish_override(
            &mut svg,
            drawing_start,
            project,
            Some(crate::domain::element::Element::Drawing(drawing.id)),
            crate::domain::graphics::StyleCategory::Drawings,
        );
    }

    // Arc walls (T-22): bands with the door and window gaps.
    if project.category_visible(LayerCategory::Walls) {
        for wall in project
            .walls
            .iter()
            .filter(|w| w.is_arc() && project.is_wall_visible(w))
        {
            let points = |outline: &[Point]| {
                outline
                    .iter()
                    .map(|p| {
                        let (x, y) = pt(*p);
                        format!("{x:.2},{y:.2}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let _ = writeln!(
                svg,
                "<polygon points=\"{}\" fill=\"{wall_color}\" data-parede-curva=\"{}\"/>",
                points(&wall.band(0.0, 1.0)),
                wall.id
            );
            let length = wall.true_length().max(1e-6);
            for opening in project.openings.iter().filter(|o| o.wall_id == wall.id) {
                let half = opening.width() / length * 0.5;
                let gap = wall.band((opening.t - half).max(0.0), (opening.t + half).min(1.0));
                let _ = writeln!(
                    svg,
                    "<polygon points=\"{}\" fill=\"#ffffff\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\"/>",
                    points(&gap),
                    doc_style.opening_pen_mm
                );
            }
        }
    }

    // Curtain walls (T-23): glass line and mullions.
    if project.category_visible(LayerCategory::Walls) {
        for wall in project
            .walls
            .iter()
            .filter(|w| w.shape.curtain.is_some() && project.is_wall_visible(w))
        {
            let (Some(layout), Some(spec)) =
                (project.curtain_layout(wall.id), wall.shape.curtain.as_ref())
            else {
                continue;
            };
            let line: Vec<String> = wall
                .centerline()
                .iter()
                .map(|p| {
                    let (x, y) = pt(*p);
                    format!("{x:.2},{y:.2}")
                })
                .collect();
            let _ = writeln!(
                svg,
                "<polyline points=\"{}\" fill=\"none\" stroke=\"{opening_color}\" stroke-width=\"{:.2}\" data-fachada-cortina=\"{}\"/>",
                line.join(" "),
                doc_style.opening_pen_mm * 1.5,
                wall.id
            );
            let length = wall.true_length().max(1e-6);
            let side = (spec.mullion_width_m.max(spec.mullion_depth_m) * mm_per_m).max(0.6);
            for at in layout.columns.iter().chain([0.0, length].iter()) {
                let (x, y) = pt(wall.point_at(at / length));
                let _ = writeln!(
                    svg,
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{side:.2}\" height=\"{side:.2}\" fill=\"{wall_color}\"/>",
                    x - side / 2.0,
                    y - side / 2.0
                );
            }
        }
    }

    // Free-form roof plans and slab falls (T-24).
    {
        use crate::domain::roof::MarkStyle;
        let mut roof_marks = Vec::new();
        if project.category_visible(LayerCategory::Structure) {
            roof_marks.extend(project.skeleton_roof_marks());
        }
        if project.category_visible(LayerCategory::Plumbing) {
            roof_marks.extend(project.falls_marks());
        }
        // Shafts with the ABNT cross, shape-edited floors (T-25).
        if project.category_visible(LayerCategory::Structure) {
            roof_marks.extend(project.shaft_marks());
            roof_marks.extend(project.adaptive_marks());
            let (shape_marks, labels) = project.shape_edit_marks();
            roof_marks.extend(shape_marks);
            for (at, text) in labels {
                let (x, y) = pt(at);
                let _ = writeln!(
                    svg,
                    "<text x=\"{x:.2}\" y=\"{:.2}\" font-family=\"{font_family}\" font-size=\"1.8\" fill=\"{opening_color}\" text-anchor=\"middle\">{}</text>",
                    y - 1.2,
                    escaped(&text)
                );
            }
        }
        // Contours, masses and property lines (T-29).
        if project.category_visible(LayerCategory::Terrain) {
            roof_marks.extend(project.site_marks());
            for line in &project.property_lines {
                let pts: Vec<String> = line
                    .vertices
                    .iter()
                    .map(|p| {
                        let (x, y) = pt(*p);
                        format!("{x:.2},{y:.2}")
                    })
                    .collect();
                let _ = writeln!(
                    svg,
                    "<polygon points=\"{}\" fill=\"none\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"4.0 1.2 0.8 1.2\" data-limite=\"{}\"/>",
                    pts.join(" "),
                    doc_style.dimension_pen_mm * 1.5,
                    line.id
                );
            }
        }
        if project.category_visible(LayerCategory::Drawings) {
            roof_marks.extend(project.mass_marks());
        }
        // Spot coordinates (T-30).
        if project.category_visible(LayerCategory::Annotations) {
            roof_marks.extend(project.spot_marks());
            for (at, text) in project.spot_labels() {
                let (x, y) = pt(at);
                let _ = writeln!(
                    svg,
                    "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"{font_family}\" font-size=\"1.8\" fill=\"{wall_color}\">{}</text>",
                    x + 1.0,
                    y - 1.0,
                    escaped(&text)
                );
            }
        }
        // Plan symbols of parametric families (T-27).
        if project.category_visible(LayerCategory::Fixtures) {
            roof_marks.extend(project.family_marks(crate::domain::families::Detail::Medium));
        }
        if project.category_visible(LayerCategory::Rooms) {
            for separator in &project.room_separators {
                let (x1, y1) = pt(separator.start);
                let (x2, y2) = pt(separator.end);
                let _ = writeln!(
                    svg,
                    "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.5 1.0\" data-separador=\"{}\"/>",
                    doc_style.dimension_pen_mm, separator.id
                );
            }
        }
        for mark in roof_marks {
            let (x1, y1) = pt(mark.a);
            let (x2, y2) = pt(mark.b);
            let (color, width, dash, tag) = match mark.style {
                MarkStyle::Eave => (
                    wall_color.to_string(),
                    doc_style.wall_pen_mm * 0.7,
                    "",
                    "beiral",
                ),
                MarkStyle::Wall => (
                    wall_color.to_string(),
                    doc_style.dimension_pen_mm,
                    " stroke-dasharray=\"1.2 0.8\"",
                    "parede-sob-beiral",
                ),
                MarkStyle::Hip => (
                    wall_color.to_string(),
                    doc_style.dimension_pen_mm * 1.4,
                    "",
                    "espigao",
                ),
                MarkStyle::Rake => (
                    wall_color.to_string(),
                    doc_style.dimension_pen_mm * 1.4,
                    "",
                    "empena",
                ),
                MarkStyle::Ridge => (
                    wall_color.to_string(),
                    doc_style.dimension_pen_mm * 1.6,
                    " stroke-dasharray=\"4.0 1.2 0.8 1.2\"",
                    "cumeeira",
                ),
                MarkStyle::Valley => (
                    "#3d8fc7".to_owned(),
                    doc_style.dimension_pen_mm * 1.4,
                    "",
                    "rincao",
                ),
                MarkStyle::Drain => ("#3d8fc7".to_owned(), doc_style.dimension_pen_mm, "", "ralo"),
                MarkStyle::Arrow => (
                    opening_color.to_string(),
                    doc_style.dimension_pen_mm,
                    "",
                    "caimento",
                ),
            };
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{color}\" stroke-width=\"{width:.2}\"{dash} data-cobertura=\"{tag}\"/>"
            );
        }
    }

    // Repeating details (T-21).
    for detail in &project.repeating_details {
        for (a, b) in detail.segments() {
            let (x1, y1) = pt(a);
            let (x2, y2) = pt(b);
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\" data-detalhe-repetido=\"{}\"/>",
                doc_style.dimension_pen_mm, detail.id
            );
        }
    }

    let stairs_start = svg.len();
    // Stairs, ramps, landings, railings and level transitions.
    for elem in &project.circulations {
        let geom = elem.plan_geometry();
        for poly in &geom.polygons {
            let pts: String = poly
                .iter()
                .map(|p| {
                    let (x, y) = pt(*p);
                    format!("{x:.2},{y:.2}")
                })
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(
                svg,
                "<polygon points=\"{pts}\" fill=\"{room_fill}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                doc_style.opening_pen_mm
            );
        }
        for (a, b) in &geom.lines {
            let (x1, y1) = pt(*a);
            let (x2, y2) = pt(*b);
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\"/>",
                doc_style.dimension_pen_mm
            );
        }
        for (a, b) in &geom.dashed_lines {
            let (x1, y1) = pt(*a);
            let (x2, y2) = pt(*b);
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\" stroke-dasharray=\"1.2,0.9\"/>",
                doc_style.dimension_pen_mm * 0.9
            );
        }
        if let Some((a, b)) = geom.cut_line {
            let (x1, y1) = pt(a);
            let (x2, y2) = pt(b);
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                doc_style.wall_pen_mm
            );
        }
        for (a, b) in &geom.railing_lines {
            let (x1, y1) = pt(*a);
            let (x2, y2) = pt(*b);
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                doc_style.wall_pen_mm
            );
        }
        if let Some((a, b)) = geom.arrow {
            let (x1, y1) = pt(a);
            let (x2, y2) = pt(b);
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{wall_color}\" stroke-width=\"{:.2}\"/>",
                doc_style.opening_pen_mm
            );
        }
        for (pt_num, num) in &geom.step_numbers {
            let (nx, ny) = pt(*pt_num);
            let _ = writeln!(
                svg,
                "<text x=\"{nx:.2}\" y=\"{ny:.2}\" font-family=\"{font_family}\" font-size=\"1.4\" fill=\"{dim_color}\" text-anchor=\"middle\" dominant-baseline=\"central\">{}</text>",
                escaped(num)
            );
        }
        if !geom.label.is_empty() {
            let (lx, ly) = pt(geom.label_pos);
            let _ = writeln!(
                svg,
                "<text x=\"{lx:.2}\" y=\"{ly:.2}\" font-family=\"{font_family}\" font-size=\"2.1\" font-weight=\"700\" fill=\"{wall_color}\" text-anchor=\"middle\">{}</text>",
                escaped(&geom.label)
            );
        }
        if let Some((pos, formula)) = &geom.formula_label {
            let (fx, fy) = pt(*pos);
            let _ = writeln!(
                svg,
                "<text x=\"{fx:.2}\" y=\"{fy:.2}\" font-family=\"{font_family}\" font-size=\"1.7\" fill=\"{dim_color}\" text-anchor=\"middle\">{}</text>",
                escaped(formula)
            );
        }
    }

    super::view_graphics::finish_override(
        &mut svg,
        stairs_start,
        project,
        None,
        crate::domain::graphics::StyleCategory::Stairs,
    );

    let dimensions_start = svg.len();
    let dim_text = text::Style {
        size: 2.3,
        color: wall_color,
        font: &font_family,
        bold: false,
    };
    // Building dimension chains & associative dimensions.
    if project.category_visible(LayerCategory::Dimensions) {
        if let Some(dims) = building_dimensions(project) {
            let (left, top) = pt(dims.min);
            for (row, stations) in [
                (top - 6.0, dims.xs.clone()),
                (top - 11.5, vec![dims.min.x, dims.max.x]),
            ] {
                let xs: Vec<f64> = stations
                    .iter()
                    .map(|x| pt(Point::new(*x, dims.min.y)).0)
                    .collect();
                let _ = writeln!(
                    svg,
                    "<line x1=\"{:.2}\" y1=\"{row:.2}\" x2=\"{:.2}\" y2=\"{row:.2}\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\"/>",
                    xs[0],
                    xs[xs.len() - 1],
                    doc_style.dimension_pen_mm
                );
                for x in &xs {
                    write_dimension_tick(&mut svg, doc_style.tick, *x, row, wall_color, true);
                }
                for (pair, span) in stations.windows(2).zip(xs.windows(2)) {
                    let val = doc_style.format_length(pair[1] - pair[0]);
                    sheet_labels.write_centered(
                        &mut svg,
                        ((span[0] + span[1]) * 0.5, row - 0.8),
                        &val,
                        dim_text,
                    );
                }
            }
            for (col, stations) in [
                (left - 6.0, dims.ys.clone()),
                (left - 11.5, vec![dims.min.y, dims.max.y]),
            ] {
                let ys: Vec<f64> = stations
                    .iter()
                    .map(|y| pt(Point::new(dims.min.x, *y)).1)
                    .collect();
                let _ = writeln!(
                    svg,
                    "<line x1=\"{col:.2}\" y1=\"{:.2}\" x2=\"{col:.2}\" y2=\"{:.2}\" stroke=\"{dim_color}\" stroke-width=\"{:.2}\"/>",
                    ys[0],
                    ys[ys.len() - 1],
                    doc_style.dimension_pen_mm
                );
                for y in &ys {
                    write_dimension_tick(&mut svg, doc_style.tick, col, *y, wall_color, false);
                }
                for (pair, span) in stations.windows(2).zip(ys.windows(2)) {
                    let val = doc_style.format_length(pair[1] - pair[0]);
                    sheet_labels.write_vertical(
                        &mut svg,
                        (col - 0.9, (span[0] + span[1]) * 0.5),
                        &val,
                        dim_text,
                    );
                }
            }
        }

        for dim in &project.dimensions {
            if !dim.visible {
                continue;
            }
            let Some(resolved) = project.resolve_dimension(dim) else {
                continue;
            };
            match &resolved {
                ResolvedDimension::Linear {
                    dim_p1,
                    dim_p2,
                    label,
                    ..
                } => {
                    let (x1, y1) = pt(*dim_p1);
                    let (x2, y2) = pt(*dim_p2);
                    let _ = writeln!(
                        svg,
                        "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"#3b4e63\" stroke-width=\"0.15\"/>"
                    );
                    let center = ((x1 + x2) * 0.5, (y1 + y2) * 0.5);
                    if (y2 - y1).abs() > 1.5 * (x2 - x1).abs() {
                        sheet_labels.write_vertical(
                            &mut svg,
                            (center.0 - 0.8, center.1),
                            label,
                            dim_text,
                        );
                    } else {
                        sheet_labels.write_centered(
                            &mut svg,
                            (center.0, center.1 - 0.8),
                            label,
                            dim_text,
                        );
                    }
                }
                ResolvedDimension::Angular {
                    vertex,
                    start_angle,
                    sweep,
                    radius,
                    label,
                    ..
                } => {
                    let pts: String = resolved
                        .arc_points(16)
                        .into_iter()
                        .map(|p| {
                            let (x, y) = pt(p);
                            format!("{x:.2},{y:.2}")
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    let mid = crate::domain::drawing::point_at_angle(
                        *vertex,
                        radius + 0.18,
                        start_angle + sweep * 0.5,
                    );
                    let (mx, my) = pt(mid);
                    let _ = writeln!(
                        svg,
                        "<polyline points=\"{pts}\" fill=\"none\" stroke=\"#3b4e63\" stroke-width=\"0.15\"/>"
                    );
                    sheet_labels.write_centered(&mut svg, (mx, my), label, dim_text);
                }
                ResolvedDimension::Radial {
                    center,
                    rim,
                    opposite,
                    label,
                    ..
                } => {
                    let (cx, cy) = pt(*center);
                    let (rx, ry) = pt(*rim);
                    let (sx, sy) = opposite.map(pt).unwrap_or((cx, cy));
                    let _ = writeln!(
                        svg,
                        "<line x1=\"{sx:.2}\" y1=\"{sy:.2}\" x2=\"{rx:.2}\" y2=\"{ry:.2}\" stroke=\"#3b4e63\" stroke-width=\"0.15\"/>"
                    );
                    let mid = ((cx + rx) * 0.5, (cy + ry) * 0.5 - 0.8);
                    sheet_labels.write_centered(&mut svg, mid, label, dim_text);
                }
            }
        }
    }

    super::view_graphics::finish_override(
        &mut svg,
        dimensions_start,
        project,
        None,
        crate::domain::graphics::StyleCategory::Dimensions,
    );

    // The electrical room schedule supplies context without adding another
    // layer of text to the circuit symbols.
    let electrical_room_schedule = focused_overlay
        .is_some_and(|(_, discipline)| discipline == Discipline::Electrical)
        && project.schedules.include_on_sheet
        && project.schedules.show_rooms_schedule;
    if project.category_visible(LayerCategory::Rooms) && !electrical_room_schedule {
        let labels = super::labels::write_sheet_room_labels(
            &mut svg,
            project,
            focused_overlay.map_or(project, |(overlay, _)| overlay),
            &pt,
            conduit_space.bounds,
            mm_per_m,
            sheet_labels.occupied(),
        );
        sheet_labels.reserve(labels.occupied);
        for (anchor, name) in labels.unplaced {
            sheet_labels.write(
                &mut svg,
                anchor,
                Some(anchor),
                &name,
                text::Style {
                    size: 2.2,
                    color: "#1d2836",
                    font: "Arial, sans-serif",
                    bold: true,
                },
            );
        }
    }

    // Structural grid axes (1, 2, 3… / A, B, C…) with head bubbles.
    if !project.structural_axes.is_empty() && project.category_visible(LayerCategory::Structure) {
        let _ = writeln!(svg, "<g data-layer=\"structural_axes\">");
        let bubble_r = 2.6_f64;
        for axis in &project.structural_axes {
            let (x1, y1) = pt(axis.start);
            let (x2, y2) = pt(axis.end);
            let dx = x2 - x1;
            let dy = y2 - y1;
            let len = dx.hypot(dy);
            if len < 0.5 {
                continue;
            }
            let (ux, uy) = (dx / len, dy / len);
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"#00695c\" stroke-width=\"0.14\" stroke-dasharray=\"3.5 1.2 0.7 1.2\"/>"
            );
            for (enabled, cx, cy) in [
                (axis.bubble_start, x1 - ux * bubble_r, y1 - uy * bubble_r),
                (axis.bubble_end, x2 + ux * bubble_r, y2 + uy * bubble_r),
            ] {
                if enabled {
                    let _ = writeln!(
                        svg,
                        "<circle cx=\"{cx:.2}\" cy=\"{cy:.2}\" r=\"{bubble_r:.2}\" fill=\"#ffffff\" stroke=\"#00695c\" stroke-width=\"0.20\"/><text x=\"{cx:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.2\" font-weight=\"700\" fill=\"#00695c\" text-anchor=\"middle\">{}</text>",
                        cy + 0.75,
                        escaped(&axis.label)
                    );
                }
            }
        }
        let _ = writeln!(svg, "</g>");
    }

    // Notes & symbols.
    if project.category_visible(LayerCategory::Annotations) {
        let note_style = text::Style {
            font: &font_family,
            size: 2.5,
            color: wall_color,
            bold: false,
        };
        for note in project
            .notes
            .iter()
            .filter(|note| project.is_note_visible(note))
        {
            let anchor = pt(note.position);
            if crop.is_some() && !sheet_labels.contains(anchor) {
                continue;
            }
            let txt = project.effective_note_text(note);
            match note.kind {
                NoteKind::Text | NoteKind::Note => {
                    sheet_labels.write(&mut svg, anchor, None, &txt, note_style)
                }
                NoteKind::Table => {
                    let (x, y) = anchor;
                    let cols = note
                        .table_rows
                        .iter()
                        .map(Vec::len)
                        .max()
                        .unwrap_or(1)
                        .max(1);
                    let col_w = 18.0;
                    let row_h = 4.2;
                    let tw = col_w * cols as f64;
                    let th = row_h * (note.table_rows.len() as f64 + 1.0);
                    let _ = writeln!(
                        svg,
                        "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{tw:.2}\" height=\"{th:.2}\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.22\"/><text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.2\" font-weight=\"700\" fill=\"#1d2836\" text-anchor=\"middle\">{}</text>",
                        x + tw * 0.5,
                        y + 3.0,
                        escaped(&txt)
                    );
                    for (r_idx, row) in note.table_rows.iter().enumerate() {
                        let ry = y + row_h * (r_idx as f64 + 1.0);
                        let _ = writeln!(
                            svg,
                            "<line x1=\"{x:.2}\" y1=\"{ry:.2}\" x2=\"{:.2}\" y2=\"{ry:.2}\" stroke=\"#64748b\" stroke-width=\"0.14\"/>",
                            x + tw
                        );
                        for (c_idx, cell) in row.iter().enumerate() {
                            let _ = writeln!(
                                svg,
                                "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"1.9\" fill=\"#1d2836\">{}</text>",
                                x + col_w * c_idx as f64 + 1.0,
                                ry + 3.0,
                                escaped(cell)
                            );
                        }
                    }
                }
                NoteKind::Legend => {
                    let (x, y) = anchor;
                    let entries = project.legend_entries();
                    let row_h = 3.8;
                    let tw = 42.0;
                    let th = row_h * (entries.len() as f64 + 1.2);
                    let _ = writeln!(
                        svg,
                        "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{tw:.2}\" height=\"{th:.2}\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.22\"/><text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.1\" font-weight=\"700\" fill=\"#1d2836\" text-anchor=\"middle\">{}</text>",
                        x + tw * 0.5,
                        y + 2.8,
                        escaped(&txt)
                    );
                    for (idx, (label, [r, g, b])) in entries.iter().enumerate() {
                        let ry = y + row_h * (idx as f64 + 1.15);
                        let _ = writeln!(
                            svg,
                            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"3.2\" height=\"2.2\" fill=\"#{r:02x}{g:02x}{b:02x}\" stroke=\"#1d2836\" stroke-width=\"0.14\"/><text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"1.8\" fill=\"#1d2836\">{}</text>",
                            x + 1.4,
                            ry + 0.6,
                            x + 5.8,
                            ry + 2.5,
                            escaped(label)
                        );
                    }
                }
                NoteKind::Callout { target } => {
                    sheet_labels.write(&mut svg, anchor, Some(pt(target)), &txt, note_style);
                }
                NoteKind::Symbol(TechnicalSymbol::LevelMark { .. }) => {
                    let (x, y) = anchor;
                    let _ = writeln!(
                        svg,
                        "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"1.6\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.22\"/>"
                    );
                    sheet_labels.reserve([Area::centered(anchor, (3.2, 3.2))]);
                    sheet_labels.write(
                        &mut svg,
                        (x + 2.4, y + 0.8),
                        None,
                        &txt,
                        text::Style {
                            size: 2.2,
                            bold: true,
                            ..note_style
                        },
                    );
                }
                NoteKind::Symbol(_) => {
                    sheet_labels.write(
                        &mut svg,
                        anchor,
                        None,
                        &txt,
                        text::Style {
                            bold: true,
                            ..note_style
                        },
                    );
                }
            }
        }
        for section in &project.views.sections {
            let (x1, y1) = pt(section.start);
            let (x2, y2) = pt(section.end);
            let tag = escaped(&section.label);
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{wall_color}\" stroke-width=\"0.35\" stroke-dasharray=\"5.0 1.4 0.9 1.4\"/>\n\
                 <circle cx=\"{x1:.2}\" cy=\"{y1:.2}\" r=\"2.4\" fill=\"#ffffff\" stroke=\"{wall_color}\" stroke-width=\"0.30\"/><text x=\"{x1:.2}\" y=\"{:.2}\" font-family=\"{font_family}\" font-size=\"2.0\" font-weight=\"700\" fill=\"{wall_color}\" text-anchor=\"middle\">{tag}</text>\n\
                 <circle cx=\"{x2:.2}\" cy=\"{y2:.2}\" r=\"2.4\" fill=\"#ffffff\" stroke=\"{wall_color}\" stroke-width=\"0.30\"/><text x=\"{x2:.2}\" y=\"{:.2}\" font-family=\"{font_family}\" font-size=\"2.0\" font-weight=\"700\" fill=\"{wall_color}\" text-anchor=\"middle\">{tag}</text>",
                y1 + 0.7,
                y2 + 0.7
            );
        }
        for detail in project
            .views
            .details
            .iter()
            .filter(|detail| detail.show_in_plan)
        {
            let (cx, cy) = pt(detail.center);
            let r = detail.radius * mm_per_m;
            // The tag follows the sheet that shows the detail (T-15).
            let tag = project.detail_tag(detail);
            let outline = if detail.rectangle {
                format!(
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"none\" stroke=\"{wall_color}\" stroke-width=\"0.28\" stroke-dasharray=\"2.2 1.2\"/>",
                    cx - r,
                    cy - r,
                    r * 2.0,
                    r * 2.0
                )
            } else {
                format!(
                    "<circle cx=\"{cx:.2}\" cy=\"{cy:.2}\" r=\"{r:.2}\" fill=\"none\" stroke=\"{wall_color}\" stroke-width=\"0.28\" stroke-dasharray=\"2.2 1.2\"/>"
                )
            };
            svg.push_str(&outline);
            sheet_labels.write_centered(
                &mut svg,
                (cx, cy - r - 1.2),
                &tag,
                text::Style {
                    size: 2.2,
                    bold: true,
                    ..note_style
                },
            );
        }
    }

    if let Some((overlay_project, discipline)) = focused_overlay {
        let _ = writeln!(
            svg,
            "<rect x=\"{frame_x:.2}\" y=\"{frame_y:.2}\" width=\"{frame_w:.2}\" height=\"{frame_h:.2}\" fill=\"#ffffff\" fill-opacity=\"{CONTRAST_VEIL_OPACITY:.2}\" data-contrast-veil=\"true\"/>"
        );
        write_sheet_discipline_overlay(
            &mut svg,
            overlay_project,
            discipline,
            &pt,
            mm_per_m,
            conduit_space,
            &mut sheet_labels,
        );
    }

    super::markups::write(&mut svg, bounds_source, pt, 3.0);
    if crop.is_some() {
        svg.push_str("</g>\n");
    }
    svg.push_str("</g>\n");

    let tb = &layout.title_block;
    let side_space = layout_fit::title_block_side_space_mm(layout, frame_w);
    let title_h = if tb.show_title_block {
        layout_fit::sheet_title_height(frame_h)
    } else {
        8.0
    };
    let rev_band = revision_item
        .filter(|item| !item.revisions.is_empty())
        .map_or(0.0, |item| layout_fit::revision_table_height(item) + 2.5);
    let stacked_narrow = tb.show_title_block && side_space < 74.0;

    if tb.show_title_block {
        write_title_block(
            &mut svg,
            project,
            frame_x,
            frame_y,
            frame_w,
            frame_h,
            &scale_label,
            layout.size.short_name(),
        );
    } else {
        let _ = writeln!(
            svg,
            "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"3.0\" font-weight=\"700\" fill=\"#1d2836\">{} · {} · Escala {}</text>",
            frame_x + 4.0,
            frame_y + frame_h - 3.5,
            escaped(&project.name),
            escaped(layout.size.short_name()),
            escaped(&scale_label)
        );
    }

    if !layout.viewports.is_empty() {
        let _ = writeln!(svg, "<g id=\"paper_space_viewports\">");
        for vp in &layout.viewports {
            let vx = frame_x + vp.x_mm;
            let vy = frame_y + vp.y_mm;
            let _ = writeln!(
                svg,
                "<rect x=\"{vx:.2}\" y=\"{vy:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"none\" stroke=\"#64748b\" stroke-width=\"0.22\" stroke-dasharray=\"1.5,1.0\"/>",
                vp.width_mm, vp.height_mm
            );
            let title = if let Some(sc) = vp.scale {
                format!("{} ({})", vp.title, sc.label())
            } else {
                vp.title.clone()
            };
            let _ = writeln!(
                svg,
                "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.2\" font-weight=\"700\" fill=\"#1d2836\">{}</text>",
                vx + 2.0,
                vy + vp.height_mm - 2.0,
                escaped(&title)
            );
        }
        svg.push_str("</g>\n");
    }

    let stack_bottom = frame_y + frame_h - title_h - rev_band;
    // The schedules column, and the legend block at its foot on narrow sheets.
    let table_width = layout_fit::schedule_width_mm(frame_w);
    let column_left = frame_x + frame_w - table_width - 3.0;
    let column_footer = if beside_schedules {
        layout_fit::column_footer_mm(layout)
    } else {
        0.0
    };
    if tb.show_legend {
        let (leg_x, leg_y, wire_y) = if beside_schedules {
            let top = stack_bottom - column_footer + 1.0;
            (column_left, top, top)
        } else if stacked_narrow {
            (frame_x + 4.0, stack_bottom - 22.0, stack_bottom - 48.0)
        } else if tb.show_title_block {
            (
                frame_x + 4.0,
                frame_y + frame_h - 32.0,
                frame_y + frame_h - 62.0,
            )
        } else {
            (
                frame_x + 4.0,
                frame_y + frame_h - 30.0,
                frame_y + frame_h - 60.0,
            )
        };
        write_legend(&mut svg, leg_x, leg_y);
        let wire_source = focused_overlay.map_or(project, |(overlay, _)| overlay);
        if wire_source.category_visible(LayerCategory::Electrical) {
            super::conduits::write_wire_legend(&mut svg, wire_source, leg_x, wire_y);
        }
    }
    if tb.show_north {
        // True north once georeferenced (T-30).
        let turn = -project.true_north_deg();
        let (cx, cy) = (frame_x + frame_w - 14.0, frame_y + 15.0);
        if turn.abs() > 1e-6 {
            let _ = writeln!(svg, "<g transform=\"rotate({turn:.3} {cx:.2} {cy:.2})\">");
            write_north_symbol(&mut svg, cx, cy);
            let _ = writeln!(svg, "</g>");
        } else {
            write_north_symbol(&mut svg, cx, cy);
        }
    }
    if tb.show_scale_bar {
        let (sx, sy, max_w) = if beside_schedules {
            (column_left, stack_bottom - 5.0, table_width)
        } else if stacked_narrow {
            if tb.show_legend && frame_w >= 112.0 {
                (
                    frame_x + 72.0,
                    stack_bottom - 10.0,
                    (frame_w - 76.0).max(20.0),
                )
            } else {
                (frame_x + 4.0, stack_bottom - 8.0, (frame_w - 8.0).max(20.0))
            }
        } else if tb.show_title_block {
            (
                frame_x + 4.0,
                frame_y + frame_h - 8.0,
                (side_space - 8.0).max(24.0),
            )
        } else if tb.show_legend && frame_w >= 120.0 {
            (
                frame_x + 72.0,
                frame_y + frame_h - 14.0,
                (frame_w - 76.0).max(24.0),
            )
        } else {
            (
                frame_x + 4.0,
                frame_y + frame_h - 14.0,
                (frame_w - 8.0).max(24.0),
            )
        };
        write_scale_bar(&mut svg, sx, sy, mm_per_m, max_w);
    }
    let mut overflow = if project.schedules.include_on_sheet {
        // Room under the tables for the legend block and the annex note.
        let below_tables = if beside_schedules {
            column_footer + 2.5
        } else {
            0.0
        };
        tables::write(
            &mut svg,
            crate::domain::schedules::active_schedules(project, &project.schedules),
            PaperRect {
                left: column_left,
                top: frame_y + 26.0,
                width: table_width,
                height: (frame_h - footer - 29.0 - below_tables).max(0.0),
            },
            false,
        )
    } else {
        Vec::new()
    };
    if !sheet_labels.deferred().is_empty() {
        overflow.push(ScheduleTable {
            title: "Rótulos complementares da planta".to_owned(),
            headers: vec!["Texto".to_owned()],
            rows: sheet_labels
                .deferred()
                .iter()
                .map(|value| vec![value.clone()])
                .collect(),
            footer: None,
        });
    }
    if !overflow.is_empty() {
        let message = "Quadros complementares no anexo do PDF";
        let style = text::Style {
            font: &font_family,
            size: 1.9,
            color: "#3b4e63",
            bold: false,
        };
        let (msg_pos, msg_w) = if beside_schedules {
            (
                (column_left, stack_bottom - column_footer - 1.5),
                table_width,
            )
        } else if stacked_narrow {
            if tb.show_legend && frame_w >= 120.0 {
                (
                    (frame_x + 72.0, stack_bottom - 2.0),
                    (frame_w - 76.0).max(30.0),
                )
            } else {
                (
                    (frame_x + 4.0, stack_bottom - 1.5),
                    (frame_w - 8.0).max(30.0),
                )
            }
        } else if tb.show_title_block {
            (
                (frame_x + 4.0, frame_y + frame_h - 1.4),
                (side_space - 6.0).max(30.0),
            )
        } else {
            (
                (frame_x + 4.0, frame_y + frame_h - 7.5),
                (frame_w - 8.0).max(30.0),
            )
        };
        style
            .fitted(message, msg_w)
            .write(&mut svg, msg_pos, message);
    }
    svg.push_str("</svg>\n");
    RenderedSheet {
        drawing: svg,
        supplements: overflow,
        frame,
        paper: (sheet_w, sheet_h),
        title: layout.title_block.drawing_title.clone(),
    }
}

struct RenderedSheet {
    drawing: String,
    supplements: Vec<ScheduleTable>,
    frame: PaperRect,
    paper: (f64, f64),
    title: String,
}

impl RenderedSheet {
    fn into_pages(self) -> Vec<String> {
        let Self {
            drawing,
            mut supplements,
            mut frame,
            paper: (mut w, mut h),
            title,
        } = self;
        let mut pages = vec![drawing];
        if frame.width < 80.0 || frame.height < 70.0 {
            // A tiny custom drawing frame cannot carry a readable table.
            // The PDF supplement has its own paper size.
            (w, h) = (210.0, 297.0);
            frame = PaperRect {
                left: 10.0,
                top: 10.0,
                width: 190.0,
                height: 277.0,
            };
        }
        while !supplements.is_empty() {
            let (x, y, fw, fh) = (frame.left, frame.top, frame.width, frame.height);
            let mut page = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.2}mm\" height=\"{h:.2}mm\" viewBox=\"0 0 {w:.2} {h:.2}\">\n<rect width=\"{w:.2}\" height=\"{h:.2}\" fill=\"white\"/><rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{fw:.2}\" height=\"{fh:.2}\" fill=\"none\" stroke=\"#1d2836\" stroke-width=\"0.3\"/>"
            );
            let heading = format!("{} · Quadros complementares · {}", title, pages.len());
            let style = text::Style {
                font: "Arial, sans-serif",
                size: 3.0,
                color: "#1d2836",
                bold: true,
            };
            style
                .fitted(&heading, fw - 8.0)
                .write(&mut page, (x + 4.0, y + 7.0), &heading);
            supplements = tables::write(
                &mut page,
                supplements,
                PaperRect {
                    left: x + 4.0,
                    top: y + 12.0,
                    width: fw - 8.0,
                    height: fh - 16.0,
                },
                true,
            );
            page.push_str("</svg>\n");
            pages.push(page);
        }
        pages
    }
}

fn write_pdf_pages(pages: Vec<String>, path: &Path) -> Result<usize, String> {
    if let [page] = pages.as_slice() {
        super::write_single_svg_pdf(page, path)?;
    } else {
        let pdf = crate::io::report::pages_to_pdf(&pages)?;
        fs::write(path, pdf).map_err(|error| error.to_string())?;
    }
    Ok(pages.len())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn write_title_block(
    svg: &mut String,
    project: &Project,
    frame_x: f64,
    frame_y: f64,
    frame_w: f64,
    frame_h: f64,
    scale_label: &str,
    paper_name: &str,
) {
    let tb = &project.sheet.title_block;
    let (nom_w, nom_h) = tb.template.dimensions_mm();
    let w = nom_w.min(frame_w);
    let h = nom_h.min(
        frame_h
            * if tb.template == crate::domain::sheet::TitleBlockTemplate::SideStrip {
                0.85
            } else {
                0.35
            },
    );
    let x = frame_x + frame_w - w;
    let y = frame_y + frame_h - h;

    let _ = writeln!(svg, "<g id=\"carimbo\">");
    let _ = writeln!(
        svg,
        "<rect data-template=\"{}\" x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.45\"/>",
        escaped(tb.template.label())
    );
    if !tb.logo_data_uri.trim().is_empty() {
        let logo_h = (h * 0.24).clamp(6.0, 11.0);
        let logo_w = (logo_h * 2.2).min(w * 0.26);
        let lx = x + w - logo_w - 2.0;
        let ly = y + 1.2;
        let _ = writeln!(
            svg,
            "<image href=\"{}\" x=\"{lx:.2}\" y=\"{ly:.2}\" width=\"{logo_w:.2}\" height=\"{logo_h:.2}\" preserveAspectRatio=\"xMaxYMid meet\"/>",
            escaped(tb.logo_data_uri.trim())
        );
    } else if !tb.office_name.trim().is_empty() {
        let _ = writeln!(
            svg,
            "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.2\" font-weight=\"700\" fill=\"#2878d2\" text-anchor=\"end\">{}</text>",
            x + w - 2.2,
            y + 4.5,
            escaped(tb.office_name.trim())
        );
    }
    let factor = h / 44.0;
    let at = |dy: f64| y + dy * factor;
    for dy in [12.0, 22.0, 32.0] {
        let cy = at(dy);
        let _ = writeln!(
            svg,
            "<line x1=\"{x:.2}\" y1=\"{cy:.2}\" x2=\"{:.2}\" y2=\"{cy:.2}\" stroke=\"#1d2836\" stroke-width=\"0.22\"/>",
            x + w
        );
    }
    let col1 = x + w * 0.50;
    let col2 = x + w * 0.72;
    let col3 = x + w * 0.86;
    for cx in [col1, col2, col3] {
        let _ = writeln!(
            svg,
            "<line x1=\"{cx:.2}\" y1=\"{:.2}\" x2=\"{cx:.2}\" y2=\"{:.2}\" stroke=\"#1d2836\" stroke-width=\"0.22\"/>",
            at(22.0),
            y + h
        );
    }

    let fallback = |value: &str, default: &str| {
        let value = value.trim();
        if value.is_empty() {
            default.to_owned()
        } else {
            value.to_owned()
        }
    };
    let title = fallback(&tb.drawing_title, "Planta Baixa");
    let mut client = fallback(&tb.client, "—");
    if !tb.address.trim().is_empty() {
        client.push_str(&format!(" · {}", tb.address.trim()));
    }
    if !tb.permit_number.trim().is_empty() {
        client.push_str(&format!(" · Proc. {}", tb.permit_number.trim()));
    }
    let mut author = fallback(&tb.author, "—");
    if !tb.registration.trim().is_empty() {
        author.push_str(&format!(" · {}", tb.registration.trim()));
    }
    let date = fallback(&tb.date, "—");
    let sheet_num = fallback(&tb.sheet_number, "01/01");
    let rev = fallback(&tb.revision, "R00");

    let caption = text::Style {
        font: "Arial, sans-serif",
        size: 1.9 * factor,
        color: "#627489",
        bold: false,
    };
    let value_style = text::Style {
        font: "Arial, sans-serif",
        size: 2.4 * factor,
        color: "#1d2836",
        bold: false,
    };
    for (left, right, caption_y, value_y, key, value, size, bold) in [
        (
            x,
            x + w,
            3.5,
            9.2,
            "PROJETO",
            project.name.as_str(),
            4.0,
            true,
        ),
        (
            x,
            x + w,
            15.2,
            19.8,
            "DESENHO / CONTEÚDO",
            title.as_str(),
            3.0,
            true,
        ),
        (
            x,
            col1,
            25.0,
            29.5,
            "CLIENTE / ENDEREÇO",
            client.as_str(),
            2.4,
            false,
        ),
        (
            x,
            col1,
            35.0,
            40.0,
            "RESPONSÁVEL TÉCNICO",
            author.as_str(),
            2.4,
            false,
        ),
        (col1, col2, 25.0, 29.8, "ESCALA", scale_label, 3.0, true),
        (col1, col2, 35.0, 40.0, "FORMATO", paper_name, 2.8, false),
        (col2, col3, 25.0, 29.8, "DATA", date.as_str(), 2.4, false),
        (col2, col3, 35.0, 40.0, "REVISÃO", rev.as_str(), 2.6, true),
        (
            col3,
            x + w,
            26.0,
            37.0,
            "PRANCHA",
            sheet_num.as_str(),
            4.2,
            true,
        ),
    ] {
        let width = (right - left - 5.0).max(1.0);
        caption
            .fitted(key, width)
            .write(svg, (left + 2.5, at(caption_y)), key);
        text::Style {
            size: size * factor,
            bold,
            ..value_style
        }
        .fitted(value, width)
        .write(svg, (left + 2.5, at(value_y)), value);
    }

    svg.push_str("</g>\n");
}

fn write_legend(svg: &mut String, x: f64, y: f64) {
    let _ = writeln!(
        svg,
        "<g id=\"legenda\">\n\
         <rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"64\" height=\"20\" fill=\"#ffffff\" stroke=\"#b8c4d0\" stroke-width=\"0.22\"/>\n\
         <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.2\" font-weight=\"700\" fill=\"#1d2836\">LEGENDA</text>\n\
         <rect x=\"{:.2}\" y=\"{:.2}\" width=\"9.5\" height=\"1.8\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.35\"/><text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#3b4e63\">Alvenaria</text>\n\
         <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#2878d2\" stroke-width=\"0.6\"/><text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#3b4e63\">Esquadrias</text>\n\
         <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#5e8bbf\" stroke-width=\"0.4\" stroke-dasharray=\"2.5 1.0 0.5 1.0\"/><text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#3b4e63\">Divisa do terreno</text>\n\
         </g>",
        x + 2.5,
        y + 3.8,
        x + 2.5,
        y + 7.1,
        x + 14.5,
        y + 8.8,
        x + 2.5,
        y + 12.5,
        x + 12.0,
        y + 12.5,
        x + 14.5,
        y + 13.3,
        x + 2.5,
        y + 17.0,
        x + 12.0,
        y + 17.0,
        x + 14.5,
        y + 17.8,
    );
}

fn write_north_symbol(svg: &mut String, cx: f64, cy: f64) {
    let _ = writeln!(
        svg,
        "<g id=\"norte\">\n\
         <circle cx=\"{cx:.2}\" cy=\"{cy:.2}\" r=\"5.5\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.28\"/>\n\
         <polygon points=\"{cx:.2},{:.2} {:.2},{:.2} {:.2},{:.2}\" fill=\"#1d2836\"/>\n\
         <text x=\"{cx:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"3.0\" font-weight=\"700\" fill=\"#1d2836\" text-anchor=\"middle\">N</text>\n\
         </g>",
        cy - 4.5,
        cx + 2.4,
        cy + 3.0,
        cx - 2.4,
        cy + 3.0,
        cy - 6.8
    );
}

fn format_scale_span(metres: f64) -> String {
    if (metres - metres.round()).abs() < 1e-4 {
        format!("{:.0} m", metres.round())
    } else {
        format!("{metres:.1} m").replace('.', ",")
    }
}

fn write_scale_bar(svg: &mut String, x: f64, y: f64, mm_per_m: f64, max_width_mm: f64) {
    const CANDIDATES: [f64; 11] = [0.25, 0.5, 1.0, 2.0, 4.0, 5.0, 8.0, 10.0, 20.0, 40.0, 50.0];
    let mm_per_m = mm_per_m.max(0.01);
    let max_w = max_width_mm.max(16.0);
    // Pick a clean span fitting inside `max_w` and staying legible (~24–54 mm wide).
    let total_m = CANDIDATES
        .iter()
        .copied()
        .find(|&m| {
            let w = m * mm_per_m;
            w <= max_w && w >= 24.0
        })
        .or_else(|| {
            CANDIDATES
                .iter()
                .rev()
                .copied()
                .find(|&m| m * mm_per_m <= max_w)
        })
        .unwrap_or(0.25);
    let total_mm = total_m * mm_per_m;
    let part = total_mm / 4.0;
    let _ = writeln!(svg, "<g id=\"escala-grafica\">");
    for i in 0..4 {
        let fill = if i % 2 == 0 { "#1d2836" } else { "#ffffff" };
        let _ = writeln!(
            svg,
            "<rect x=\"{:.2}\" y=\"{y:.2}\" width=\"{part:.2}\" height=\"2.0\" fill=\"{fill}\" stroke=\"#1d2836\" stroke-width=\"0.2\"/>",
            x + part * i as f64
        );
    }
    let mid_label = format_scale_span(total_m * 0.5);
    let end_label = format_scale_span(total_m);
    let _ = writeln!(
        svg,
        "<text x=\"{x:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#3b4e63\">0</text>\n\
         <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#3b4e63\" text-anchor=\"middle\">{mid_label}</text>\n\
         <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#3b4e63\" text-anchor=\"end\">{end_label}</text>\n\
         </g>",
        y - 1.0,
        x + total_mm * 0.5,
        y - 1.0,
        x + total_mm,
        y - 1.0,
    );
}

pub fn export_scaled_svg_for_view(
    project: &Project,
    view: &ExportView,
    path: &Path,
) -> Result<(), String> {
    project.sheet.validate()?;
    fs::write(path, scaled_sheet_svg_for_view(project, view, None))
        .map_err(|error| error.to_string())
}

pub fn export_scaled_pdf(project: &Project, path: &Path) -> Result<(), String> {
    project.sheet.validate()?;
    write_pdf_pages(
        scaled_sheet_svg_with_overlay(project, None, None).into_pages(),
        path,
    )
    .map(|_| ())
}

pub fn export_scaled_pdf_for_view(
    project: &Project,
    view: &ExportView,
    path: &Path,
) -> Result<(), String> {
    project.sheet.validate()?;
    write_pdf_pages(render_sheet_view(project, view, None).into_pages(), path).map(|_| ())
}

/// Exports multiple open tabs/views of `project` onto separate scaled ABNT
/// sheets inside a single multi-page PDF, automatically numbering each sheet
/// (`01/03`, `02/03`, ...).
pub fn export_scaled_pdf_views(
    project: &Project,
    views: &[ExportView],
    path: &Path,
) -> Result<usize, String> {
    project.sheet.validate()?;
    if views.is_empty() {
        return Err("Nenhuma aba disponível para exportar pranchas em PDF.".to_owned());
    }
    let total = views.len();
    let pages: Vec<String> = views
        .iter()
        .enumerate()
        .flat_map(|(index, view)| {
            let number = (total > 1).then_some((index + 1, total));
            render_sheet_view(project, view, number).into_pages()
        })
        .collect();
    write_pdf_pages(pages, path)
}

/// Renders a specific sheet from a `SheetSet`, applying its own layout,
/// pagination (`01/03`), latest revision code, status badge and revision table
/// positioned directly above the title block.
pub fn scaled_sheet_item_svg(
    project: &Project,
    item: &crate::domain::sheet_set::SheetItem,
) -> String {
    render_sheet_item(project, item).drawing
}

fn extract_svg_viewbox_and_body(raw: &str) -> Option<(String, &str)> {
    let open_start = raw.find("<svg")?;
    let open_end = raw[open_start..].find('>')? + open_start;
    let close_start = raw.rfind("</svg>")?;
    if close_start <= open_end {
        return None;
    }
    let header = &raw[open_start..open_end];
    let view_box = header
        .split_once("viewBox=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(vb, _)| vb.to_owned())
        .unwrap_or_else(|| "0 0 800 500".to_owned());
    Some((view_box, &raw[open_end + 1..close_start]))
}

fn render_embedded_view_sheet(
    themed: &Project,
    item: &SheetItem,
    content_kind: &str,
    embedded_svg: Result<String, String>,
) -> RenderedSheet {
    let layout = &themed.sheet;
    let (sheet_w, sheet_h) = layout.sheet_mm();
    let (frame_x, frame_y, frame_w, frame_h) = layout.printable_rect_mm();
    let tb = &layout.title_block;
    let tb_h = if tb.show_title_block {
        layout_fit::sheet_title_height(frame_h)
    } else {
        8.0
    };
    let rev_h = if item.revisions.is_empty() {
        0.0
    } else {
        layout_fit::revision_table_height(item) + 2.5
    };
    let draw_x = frame_x + 4.0;
    let draw_y = frame_y + 4.0;
    let draw_w = (frame_w - 8.0).max(20.0);
    let draw_h = (frame_h - tb_h - rev_h - 8.0).max(20.0);
    let scale_label = layout.scale.label();

    let mut svg = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{sheet_w:.2}mm\" height=\"{sheet_h:.2}mm\" viewBox=\"0 0 {sheet_w:.2} {sheet_h:.2}\" data-escala-solicitada=\"{scale_label}\" data-escala-efetiva=\"{scale_label}\">\n\
         <rect width=\"{sheet_w:.2}\" height=\"{sheet_h:.2}\" fill=\"#ffffff\"/>\n\
         <g id=\"prancha-moldura\">\n\
         <rect x=\"0\" y=\"0\" width=\"{sheet_w:.2}\" height=\"{sheet_h:.2}\" fill=\"none\" stroke=\"#b8c4d0\" stroke-width=\"0.25\"/>\n\
         <rect x=\"{frame_x:.2}\" y=\"{frame_y:.2}\" width=\"{frame_w:.2}\" height=\"{frame_h:.2}\" fill=\"none\" stroke=\"#1d2836\" stroke-width=\"0.50\"/>\n\
         </g>\n\
         <g id=\"vista-prancha\" data-conteudo=\"{content_kind}\">\n"
    );

    match embedded_svg {
        Ok(raw) => {
            if let Some((vb, body)) = extract_svg_viewbox_and_body(&raw) {
                let _ = writeln!(
                    svg,
                    "<svg x=\"{draw_x:.2}\" y=\"{draw_y:.2}\" width=\"{draw_w:.2}\" height=\"{draw_h:.2}\" viewBox=\"{vb}\" preserveAspectRatio=\"xMidYMid meet\">\n{body}\n</svg>"
                );
            }
        }
        Err(missing_msg) => {
            let _ = writeln!(
                svg,
                "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"3.6\" fill=\"#627489\" text-anchor=\"middle\">{}</text>",
                draw_x + draw_w * 0.5,
                draw_y + draw_h * 0.5,
                escaped(&missing_msg)
            );
        }
    }
    svg.push_str("</g>\n");

    if tb.show_title_block {
        write_title_block(
            &mut svg,
            themed,
            frame_x,
            frame_y,
            frame_w,
            frame_h,
            &scale_label,
            layout.size.short_name(),
        );
    } else {
        let _ = writeln!(
            svg,
            "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"3.0\" font-weight=\"700\" fill=\"#1d2836\">{} · {} · Escala {}</text>",
            frame_x + 4.0,
            frame_y + frame_h - 4.0,
            escaped(&themed.name),
            escaped(layout.size.short_name()),
            escaped(&scale_label)
        );
    }
    svg.push_str("</svg>\n");

    RenderedSheet {
        drawing: svg,
        supplements: Vec::new(),
        frame: PaperRect {
            left: frame_x,
            top: frame_y,
            width: frame_w,
            height: frame_h,
        },
        paper: (sheet_w, sheet_h),
        title: themed.sheet.title_block.drawing_title.clone(),
    }
}

fn render_sheet_item(project: &Project, item: &SheetItem) -> RenderedSheet {
    use crate::domain::sheet_set::SheetContent;

    let mut effective = item.clone();
    let current_red = crate::domain::sheet_set::red_checks(project);
    effective.status = item.effective_status(&current_red);
    if effective.status != crate::domain::sheet_set::SheetStatus::LiberadoObra
        || current_red.is_empty()
    {
        effective.release_review = None;
    }
    let item = &effective;
    // Each sheet shows its own discipline (#96) with the same faded reference
    // underlay used on screen for specialized disciplines. A sheet of a plan
    // view draws that view: its floor, scale, VV, filters and template (T-14).
    let view_id = match item.content {
        SheetContent::PlanView { id } => Some(id),
        _ => None,
    };
    let mut themed = view_id
        .and_then(|id| project.for_plan_view(id))
        .unwrap_or_else(|| project.clone());
    let view_scale = view_id.map(|_| themed.sheet.scale);
    themed.sheet = item.layout.clone();
    if let Some(scale) = view_scale {
        themed.sheet.scale = scale;
    }
    themed.sheet.title_block.sheet_number = item.number.clone();
    themed.sheet.title_block.revision = item.latest_revision_code().to_owned();
    let title = if item.title.trim().is_empty() {
        item.content.label()
    } else {
        item.title.trim()
    };
    themed.sheet.title_block.drawing_title =
        format!("{} · {} ({})", item.code, title, item.status.label());

    let mut rendered = match item.content {
        SheetContent::Section { id } => {
            let embedded = project
                .views
                .sections
                .iter()
                .find(|s| s.id == id)
                .map(|s| crate::domain::views::section_svg(project, s))
                .ok_or_else(|| format!("Corte #{id} não encontrado no projeto."));
            render_embedded_view_sheet(&themed, item, "corte", embedded)
        }
        SheetContent::Elevation { id } => {
            let embedded = project
                .views
                .elevations
                .iter()
                .find(|e| e.id == id)
                .map(|e| crate::domain::views::elevation_svg(project, e))
                .ok_or_else(|| format!("Fachada #{id} não encontrada no projeto."));
            render_embedded_view_sheet(&themed, item, "fachada", embedded)
        }
        SheetContent::Detail { id } => {
            let embedded = project
                .views
                .details
                .iter()
                .find(|d| d.id == id)
                .map(|d| crate::domain::views::detail_svg(project, d))
                .ok_or_else(|| format!("Detalhe #{id} não encontrado no projeto."));
            render_embedded_view_sheet(&themed, item, "detalhe", embedded)
        }
        SheetContent::RebarDetail { host_id } => {
            let st = project.cached_structure_report();
            let reinf = project.cached_reinforcement_report();
            let embedded = crate::domain::reinforcement::detail::render_element_detail_svg(
                project,
                &st,
                &reinf,
                &reinf.bars3d,
                host_id,
                &item.detail_stations_m,
            );
            render_embedded_view_sheet(&themed, item, "armadura", embedded)
        }
        SheetContent::FloorPlan | SheetContent::PlanView { .. } => {
            if item.discipline.focus().is_some() {
                let underlay = themed.for_underlay(item.discipline, &[]);
                let overlay = themed.for_view(item.discipline, &[]);
                scaled_sheet_svg_with_overlay(
                    &underlay,
                    Some((&overlay, item.discipline)),
                    Some(item),
                )
            } else {
                let shown = themed.for_view(item.discipline, &[]);
                scaled_sheet_svg_with_overlay(&shown, None, Some(item))
            }
        }
    };
    if !item.revisions.is_empty()
        && let Some(end_idx) = rendered.drawing.rfind("</svg>")
    {
        let (frame_x, frame_y, frame_w, frame_h) = themed.sheet.printable_rect_mm();
        let mut rev_block = String::new();
        write_revision_table(&mut rev_block, item, frame_x, frame_y, frame_w, frame_h);
        rendered.drawing.insert_str(end_idx, &rev_block);
    }
    rendered
}

fn write_revision_table(
    svg: &mut String,
    item: &crate::domain::sheet_set::SheetItem,
    frame_x: f64,
    frame_y: f64,
    frame_w: f64,
    frame_h: f64,
) {
    let w = 175.0_f64.min(frame_w);
    let tb_h = if item.layout.title_block.show_title_block {
        layout_fit::sheet_title_height(frame_h)
    } else {
        8.0
    };
    let row_h = 3.6;
    let visible_revs: Vec<_> = item.revisions.iter().rev().take(4).collect();
    let table_h = layout_fit::revision_table_height(item);
    let x = frame_x + frame_w - w;
    let y = (frame_y + frame_h - tb_h - table_h - 1.5).max(frame_y + 2.0);

    let _ = writeln!(
        svg,
        "<g id=\"quadro-revisoes\">\n<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{table_h:.2}\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.24\"/>\n<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{row_h:.2}\" fill=\"#edf2f7\" stroke=\"#1d2836\" stroke-width=\"0.20\"/>"
    );
    let heading = format!(
        "CONTROLE DE REVISÕES — {} ({})",
        item.code,
        item.status.label()
    );
    let body = text::Style {
        font: "Arial, sans-serif",
        size: 1.7,
        color: "#1d2836",
        bold: false,
    };
    let heading_style = text::Style {
        size: 2.0,
        bold: true,
        ..body
    };
    heading_style
        .fitted(&heading, w - 4.0)
        .write(svg, (x + 2.0, y + 2.6), &heading);
    let mut cy = y + row_h;
    let fields = [0.0, 0.08, 0.22, 0.43, 1.0];
    let mut write_row = |values: [&str; 4], baseline: f64, style: text::Style<'_>| {
        for (index, value) in values.into_iter().enumerate() {
            let left = x + fields[index] * w + 2.0;
            let width = w * (fields[index + 1] - fields[index]) - 3.0;
            style
                .fitted(value, width)
                .write(svg, (left, baseline), value);
        }
    };
    write_row(
        ["REV", "DATA", "RESP.", "DESCRIÇÃO"],
        cy + 2.5,
        text::Style {
            color: "#3b4e63",
            bold: true,
            ..body
        },
    );
    cy += row_h;
    for rev in visible_revs {
        write_row(
            [&rev.code, &rev.date, &rev.author, &rev.description],
            cy + 2.4,
            body,
        );
        cy += row_h;
    }
    if let Some(review) = &item.release_review {
        let note = format!(
            "VERMELHOS REVISADOS: {} · {} · {}",
            review.reviewer, review.registration, review.date
        );
        let style = text::Style { size: 1.8, ..body };
        style
            .fitted(&note, w - 4.0)
            .write(svg, (x + 2.0, cy + 2.4), &note);
    }
    svg.push_str("</g>\n");
}

pub fn export_sheet_item_svg(
    project: &Project,
    item: &crate::domain::sheet_set::SheetItem,
    path: &Path,
) -> Result<(), String> {
    item.layout.validate()?;
    fs::write(path, scaled_sheet_item_svg(project, item)).map_err(|error| error.to_string())
}

/// Exports the active sheet as a layered vector PDF with PDF 1.5 Optional
/// Content Groups (`/OCG`) matching Trazo's active layer groups (Phase 3.8).
#[allow(dead_code)]
pub fn layered_sheet_pdf(project: &Project) -> Result<Vec<u8>, String> {
    let mut owned_layers: Vec<(String, bool, String)> = Vec::new();
    // Base sheet layer (frame, walls, title block).
    owned_layers.push(("Arquitetura".to_owned(), true, scaled_sheet_svg(project)));
    // Emit one isolated OCG layer for each distinct non-empty Trazo layer.
    for layer in &project.layers {
        let mut isolated = project.clone();
        for l in &mut isolated.layers {
            l.visible = l.id == layer.id;
        }
        isolated.sheet.title_block.show_title_block = false;
        isolated.sheet.title_block.show_legend = false;
        isolated.sheet.title_block.show_north = false;
        isolated.sheet.title_block.show_scale_bar = false;
        owned_layers.push((
            layer.name.clone(),
            layer.visible,
            scaled_sheet_svg(&isolated),
        ));
    }
    let specs: Vec<trazo_documentation::pdf::PdfLayerSpec<'_>> = owned_layers
        .iter()
        .map(
            |(name, visible, svg)| trazo_documentation::pdf::PdfLayerSpec {
                name: name.as_str(),
                visible: *visible,
                svg_markup: svg.as_str(),
            },
        )
        .collect();
    let options = super::svg2pdf_options();
    trazo_documentation::pdf::layered_svg_to_pdf(&specs, &options)
}

pub fn export_sheet_item_pdf(
    project: &Project,
    item: &crate::domain::sheet_set::SheetItem,
    path: &Path,
) -> Result<(), String> {
    item.layout.validate()?;
    write_pdf_pages(render_sheet_item(project, item).into_pages(), path).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sheet::{DrawingScale, Orientation, PaperSize, SheetLayout};

    #[test]
    fn scaled_sheet_svg_uses_exact_physical_mm_and_scale() {
        let mut project = Project::default();
        project.sheet = SheetLayout::standard(PaperSize::A3, Orientation::Landscape);
        project.sheet.scale = DrawingScale::S1_50;
        project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let markup = scaled_sheet_svg(&project);
        assert!(markup.contains("width=\"420.00mm\" height=\"297.00mm\""));
        assert!(markup.contains("viewBox=\"0 0 420.00 297.00\""));
        // 4.00 m at 1:50 = 80.00 mm (+ 2 × half wall thickness end caps),
        // rendered as a hollow architectural double-line wall.
        let expected_h = project.masonry.thickness() * 20.0;
        let expected_w = 80.0 + expected_h;
        assert!(markup.contains(&format!(
            "width=\"{expected_w:.2}\" height=\"{expected_h:.2}\""
        )));
        assert!(markup.contains("fill=\"#ffffff\""));
        assert!(markup.contains("1:50"));
        assert!(markup.contains("id=\"carimbo\""));
        assert!(markup.contains("id=\"legenda\""));
        assert!(markup.contains("id=\"norte\""));
        assert!(markup.contains("id=\"escala-grafica\""));
        assert!(markup.contains("id=\"quadros\""));
        assert!(markup.contains("Quadro de Áreas"));
        assert!(markup.contains("01/01"));
    }

    #[test]
    fn hidden_detail_is_available_for_a_standalone_export() {
        let mut project = Project::default();
        project.set_terrain(Point::ORIGIN, Point::new(12.0, 16.0));
        let id = project
            .add_detail_callout(
                "DET-M01",
                Point::new(4.0, 4.0),
                2.0,
                DrawingScale::S1_25,
                None,
            )
            .unwrap();
        assert!(scaled_sheet_svg(&project).contains("DET-M01"));
        project.views.details[0].show_in_plan = false;

        assert!(!scaled_sheet_svg(&project).contains("DET-M01"));
        let detail = project
            .views
            .details
            .iter()
            .find(|detail| detail.id == id)
            .unwrap();
        assert!(crate::domain::views::detail_svg(&project, detail).contains("DET-M01"));
    }

    #[test]
    fn pdf_appendix_keeps_all_overflow_rows_on_additional_sheets() {
        let rows = (1..=100).map(|n| vec![format!("Texto {n:03}")]).collect();
        let pages = RenderedSheet {
            drawing: "Planta".to_owned(),
            supplements: vec![ScheduleTable {
                title: "Anotações".to_owned(),
                headers: vec!["Texto".to_owned()],
                rows,
                footer: None,
            }],
            frame: PaperRect {
                left: 38.0,
                top: 38.0,
                width: 24.0,
                height: 24.0,
            },
            paper: (100.0, 100.0),
            title: "PR-01".to_owned(),
        }
        .into_pages();
        assert!(pages.len() > 2);
        assert!(pages[1].contains("width=\"210.00mm\" height=\"297.00mm\""));
        for n in 1..=100 {
            let value = format!(">Texto {n:03}</text>");
            assert_eq!(pages.iter().filter(|page| page.contains(&value)).count(), 1);
        }
    }

    #[test]
    fn doc_style_presets_apply_monochrome_colors_and_metre_units() {
        use crate::domain::doc_style::{DimensionTick, DimensionUnit, DocStyle, DocStylePreset};

        let mut project = Project::default();
        project.doc_style = DocStyle::from_preset(DocStylePreset::ObraMonocromatico);
        project.doc_style.unit = DimensionUnit::Metres;
        project.doc_style.tick = DimensionTick::Dot;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let markup = scaled_sheet_svg(&project);
        assert!(markup.contains("fill=\"#000000\""));
        assert!(markup.contains("fill=\"#ffffff\""));
        assert!(markup.contains("4,00 m"));
        assert!(markup.contains("<circle "));
    }

    #[test]
    fn sheet_set_item_renders_revision_control_table_and_pagination() {
        use crate::domain::sheet_set::SheetContent;

        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let base = project.sheet.clone();
        let s1 = project
            .sheet_set
            .add_sheet("Planta Baixa", SheetContent::FloorPlan, &base);
        let _s2 = project
            .sheet_set
            .add_sheet("Corte AA", SheetContent::Section { id: 1 }, &base);
        project
            .sheet_set
            .add_revision(s1, "19/11/2026", "Arq. Ana", "Revisão de cotas")
            .unwrap();

        let item = project.sheet_set.sheets[0].clone();
        let markup = scaled_sheet_item_svg(&project, &item);
        assert!(markup.contains("id=\"quadro-revisoes\""));
        assert!(markup.contains("01/02"));
        assert!(markup.contains("R01"));
        assert!(markup.contains("Revisão de cotas"));
    }

    #[test]
    fn oversized_plan_reduces_scale_and_preserves_requested_scale_when_it_fits() {
        let mut project = Project::default();
        project.sheet = SheetLayout::standard(PaperSize::A4, Orientation::Portrait);
        project.sheet.scale = DrawingScale::S1_25;
        // 10 m × 8 m at 1:25 needs 400 × 320 mm — overflows A4 portrait.
        project
            .add_room(Point::new(0.0, 0.0), Point::new(10.0, 8.0), "Salão")
            .unwrap();
        let adjusted = scaled_sheet_svg(&project);
        assert!(adjusted.contains("data-escala-solicitada=\"1:25\""));
        assert!(adjusted.contains("data-escala-efetiva=\"1:150\""));
        assert!(adjusted.contains(">1:150</text>"));
        assert!(!adjusted.contains("id=\"aviso-recorte\""));

        // At 1:100 on A3 landscape (420 × 297 mm) it fits comfortably.
        project.sheet = SheetLayout::standard(PaperSize::A3, Orientation::Landscape);
        project.sheet.scale = DrawingScale::S1_100;
        let fitting = scaled_sheet_svg(&project);
        assert!(fitting.contains("data-escala-efetiva=\"1:100\""));
    }

    #[test]
    fn long_lot_uses_drawing_area_clear_of_schedules_and_revision_table() {
        use crate::domain::sheet_set::SheetContent;

        let mut project = Project::default();
        project.sheet.scale = DrawingScale::S1_200;
        project.set_terrain(Point::ORIGIN, Point::new(10.0, 50.0));
        project
            .sheet_set
            .add_sheet("Implantação", SheetContent::FloorPlan, &project.sheet);
        let item = &project.sheet_set.sheets[0];
        let markup = scaled_sheet_item_svg(&project, item);
        let viewport = markup
            .split_once("<clipPath id=\"sheet-viewport\"><rect")
            .unwrap()
            .1
            .split_once("/>")
            .unwrap()
            .0;
        let attribute = |name| {
            viewport
                .split_once(&format!("{name}=\""))
                .unwrap()
                .1
                .split_once('"')
                .unwrap()
                .0
                .parse::<f64>()
                .unwrap()
        };
        let (frame_x, frame_y, frame_w, frame_h) = project.sheet.printable_rect_mm();
        let schedules_left = frame_x + frame_w - layout_fit::schedule_width_mm(frame_w) - 3.0;
        let revision_top = frame_y + frame_h
            - layout_fit::sheet_title_height(frame_h)
            - layout_fit::revision_table_height(item)
            - 1.5;
        assert!(attribute("x") + attribute("width") < schedules_left);
        assert!(attribute("y") + attribute("height") < revision_top);
        assert!(markup.contains("data-escala-efetiva=\"1:250\""));
    }

    #[test]
    fn scaled_pdf_views_paginates_each_discipline_tab_separately() {
        let mut project = Project::default();
        project.name = "Residência".to_owned();
        project.set_terrain(Point::new(-2.0, -2.0), Point::new(20.0, 20.0));
        project.sheet = SheetLayout::standard(PaperSize::A3, Orientation::Landscape);
        project.sheet.scale = DrawingScale::S1_100;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        project.generate_structure();

        let views = vec![
            ExportView::for_discipline(&project, Discipline::All),
            ExportView::for_discipline(&project, Discipline::Structure),
            ExportView::for_discipline(&project, Discipline::Foundations),
        ];
        let s1 = scaled_sheet_svg_for_view(&project, &views[0], Some((1, 3)));
        let s2 = scaled_sheet_svg_for_view(&project, &views[1], Some((2, 3)));
        let s3 = scaled_sheet_svg_for_view(&project, &views[2], Some((3, 3)));
        assert!(s1.contains("01/03"));
        assert!(s1.contains("Planta Baixa"));
        assert!(!s1.contains("data-contrast-veil=\"true\""));
        assert!(s2.contains("02/03"));
        assert!(s2.contains("Planta de Forma"));
        assert!(s2.contains("data-contrast-veil=\"true\""));
        assert!(s3.contains("03/03"));
        assert!(s3.contains("Planta de Fundações"));
        assert!(s3.contains("data-contrast-veil=\"true\""));

        let dir = std::env::temp_dir().join(format!("trazo-sheets-pdf-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("pranchas-abas.pdf");
        let pages = export_scaled_pdf_views(&project, &views, &pdf_path).unwrap();
        assert_eq!(pages, 3);
        let bytes = fs::read(&pdf_path).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        assert!(String::from_utf8_lossy(&bytes).contains("/Count 3"));
        let _ = fs::remove_file(pdf_path);
        let _ = fs::remove_dir(dir);
    }

    #[test]
    fn single_page_scaled_pdf_preserves_exact_physical_page_size() {
        let mut project = Project::default();
        project.sheet.size = PaperSize::A3;
        project.sheet.orientation = Orientation::Landscape;
        project.sheet.scale = DrawingScale::S1_50;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();

        let path = std::env::temp_dir().join(format!("trazo-a3-dpi-{}.pdf", std::process::id()));
        export_scaled_pdf(&project, &path).unwrap();
        let bytes = fs::read(&path).unwrap();
        let _ = fs::remove_file(&path);
        let text = String::from_utf8_lossy(&bytes);
        let marker = "/MediaBox [";
        let start = text.find(marker).expect("PDF missing /MediaBox") + marker.len();
        let end = text[start..].find(']').expect("unterminated /MediaBox");
        let nums: Vec<f64> = text[start..start + end]
            .split_whitespace()
            .map(|s| s.parse::<f64>().unwrap())
            .collect();
        assert_eq!(nums.len(), 4);
        // A3 landscape = 420 x 297 mm = 1190.55 x 841.89 pt (at 72 pt/in).
        let expected_w = 420.0 * 72.0 / 25.4;
        let expected_h = 297.0 * 72.0 / 25.4;
        assert!(
            (nums[2] - expected_w).abs() < 1.0 && (nums[3] - expected_h).abs() < 1.0,
            "expected A3 MediaBox ~({expected_w:.2}, {expected_h:.2}), got ({}, {})",
            nums[2],
            nums[3]
        );
    }

    #[test]
    fn scaled_sheet_svg_for_view_keeps_requested_floor_when_active_plan_view_targets_another_floor()
    {
        let mut project = Project::default();
        let ground = project.ensure_default_floor();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala Terreo")
            .unwrap();
        let upper = project.add_floor("Superior", false, false);
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Suite Superior")
            .unwrap();
        project.switch_floor(ground).unwrap();

        let pv_id = project
            .graphics
            .add_view("Planta Térreo", Some(ground), DrawingScale::S1_50)
            .unwrap();
        project.graphics.active_view = Some(pv_id);

        let mut upper_view = ExportView::for_discipline(&project, Discipline::All);
        upper_view.floor_id = Some(upper);
        let svg = scaled_sheet_svg_for_view(&project, &upper_view, None);
        assert!(
            svg.contains("Superior"),
            "title block should reference Superior floor"
        );
        assert!(
            svg.contains("Suite Superior"),
            "export should render Upper floor rooms instead of being hijacked by Ground plan view"
        );
    }

    #[test]
    fn sheet_items_render_actual_section_elevation_and_detail_views_inside_abnt_frame() {
        use crate::domain::{sheet_set::SheetContent, views::ElevationSide};

        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        let sec_id = project.add_default_section(true).unwrap();
        let elev_id = project.add_elevation_view(ElevationSide::South, None);
        let det_id = project
            .add_detail_callout("D1", Point::new(2.5, 2.0), 1.5, DrawingScale::S1_25, None)
            .unwrap();

        let base = project.sheet.clone();
        project
            .sheet_set
            .add_sheet("Corte AA", SheetContent::Section { id: sec_id }, &base);
        project.sheet_set.add_sheet(
            "Fachada Sul",
            SheetContent::Elevation { id: elev_id },
            &base,
        );
        project
            .sheet_set
            .add_sheet("Detalhe D1", SheetContent::Detail { id: det_id }, &base);
        project
            .sheet_set
            .add_sheet("Corte Removido", SheetContent::Section { id: 999 }, &base);

        let opts = super::super::svg2pdf_options();

        let sec_svg = scaled_sheet_item_svg(&project, &project.sheet_set.sheets[0]);
        assert!(sec_svg.contains("data-conteudo=\"corte\""));
        assert!(sec_svg.contains("id=\"prancha-moldura\""));
        assert!(!sec_svg.contains("id=\"planta-escala\""));
        assert!(svg2pdf::usvg::Tree::from_str(&sec_svg, &opts).is_ok());

        let elev_svg = scaled_sheet_item_svg(&project, &project.sheet_set.sheets[1]);
        assert!(elev_svg.contains("data-conteudo=\"fachada\""));
        assert!(elev_svg.contains("Fachada Sul"));
        assert!(svg2pdf::usvg::Tree::from_str(&elev_svg, &opts).is_ok());

        let det_svg = scaled_sheet_item_svg(&project, &project.sheet_set.sheets[2]);
        assert!(det_svg.contains("data-conteudo=\"detalhe\""));
        assert!(det_svg.contains("D1"));
        assert!(svg2pdf::usvg::Tree::from_str(&det_svg, &opts).is_ok());

        let missing_svg = scaled_sheet_item_svg(&project, &project.sheet_set.sheets[3]);
        assert!(missing_svg.contains("Corte #999 não encontrado"));
        assert!(!missing_svg.contains("id=\"planta-escala\""));
    }

    #[test]
    fn narrow_a4_portrait_stacks_legend_and_scale_bar_above_title_block_without_overlap() {
        let mut project = Project::default();
        project.sheet = SheetLayout::standard(PaperSize::A4, Orientation::Portrait);
        project.sheet.scale = DrawingScale::S1_50;
        // Without the schedules column the legend stacks above the title block.
        project.schedules.include_on_sheet = false;
        project
            .add_room(Point::ORIGIN, Point::new(10.0, 50.0), "Casa")
            .unwrap();
        let svg = scaled_sheet_svg(&project);

        let attr_in = |section: &str, name: &str| -> f64 {
            section
                .split_once(&format!("{name}=\""))
                .unwrap()
                .1
                .split_once('"')
                .unwrap()
                .0
                .parse::<f64>()
                .unwrap()
        };
        let carimbo = svg.split_once("<g id=\"carimbo\">").unwrap().1;
        let carimbo_top = attr_in(carimbo, "y");
        let legenda = svg.split_once("<g id=\"legenda\">").unwrap().1;
        let leg_top = attr_in(legenda, "y");
        let leg_h = attr_in(legenda, "height");
        let scale_bar = svg.split_once("<g id=\"escala-grafica\">").unwrap().1;
        let sb_x = attr_in(scale_bar, "x");
        let sb_top = attr_in(scale_bar, "y");

        // Legend and scale bar must sit cleanly above the carimbo, not inside it.
        assert!(leg_top + leg_h <= carimbo_top + 0.01);
        assert!(sb_top + 2.0 <= carimbo_top + 0.01);
        // Scale bar sits to the right of the 64 mm legend box (x = 29..93).
        assert!(sb_x >= attr_in(legenda, "x") + 64.0);
        // Viewport stops cleanly above legend & carimbo.
        let vp = svg
            .split_once("<clipPath id=\"sheet-viewport\"><rect")
            .unwrap()
            .1;
        let vp_bottom = attr_in(vp, "y") + attr_in(vp, "height");
        assert!(vp_bottom <= leg_top + 0.01);
    }

    #[test]
    fn narrow_a4_portrait_puts_the_legend_under_the_schedules_and_enlarges_the_plan() {
        use crate::domain::sheet::SheetMargins;
        let mut project = Project::default();
        project.sheet = SheetLayout::standard(PaperSize::A4, Orientation::Portrait);
        project.sheet.scale = DrawingScale::S1_75;
        project.set_terrain(Point::ORIGIN, Point::new(10.0, 50.0));
        project
            .add_room(Point::new(0.5, 0.5), Point::new(9.5, 49.5), "Casa")
            .unwrap();
        assert!(project.schedules.include_on_sheet);
        let svg = scaled_sheet_svg(&project);

        let attr_in = |section: &str, name: &str| -> f64 {
            section
                .split_once(&format!("{name}=\""))
                .unwrap()
                .1
                .split_once('"')
                .unwrap()
                .0
                .parse::<f64>()
                .unwrap()
        };
        let (frame_x, _, frame_w, _) = project.sheet.printable_rect_mm();
        let column_left = frame_x + frame_w - layout_fit::schedule_width_mm(frame_w) - 3.0;
        let carimbo_top = attr_in(svg.split_once("<g id=\"carimbo\">").unwrap().1, "y");
        let legenda = svg.split_once("<g id=\"legenda\">").unwrap().1;
        let (leg_x, leg_top, leg_h) = (
            attr_in(legenda, "x"),
            attr_in(legenda, "y"),
            attr_in(legenda, "height"),
        );
        let scale_bar = svg.split_once("<g id=\"escala-grafica\">").unwrap().1;
        let (sb_x, sb_top) = (attr_in(scale_bar, "x"), attr_in(scale_bar, "y"));
        let viewport = svg
            .split_once("<clipPath id=\"sheet-viewport\"><rect")
            .unwrap()
            .1;
        let vp_right = attr_in(viewport, "x") + attr_in(viewport, "width");
        let vp_bottom = attr_in(viewport, "y") + attr_in(viewport, "height");

        // Legend and scale bar sit at the foot of the schedules column,
        // the scale bar under the legend, both above the title block.
        assert!(
            (leg_x - column_left).abs() < 0.01,
            "{leg_x} vs {column_left}"
        );
        assert!((sb_x - column_left).abs() < 0.01);
        assert!(sb_top - 3.0 >= leg_top + leg_h);
        assert!(sb_top + 2.0 <= carimbo_top + 0.01);
        // The plan keeps clear of the column and takes the height the full
        // legend band used to take: the 50 m lot fits at 1:250, not 1:300.
        assert!(vp_right < column_left);
        assert!(vp_bottom > leg_top);
        assert!(vp_bottom <= carimbo_top + 0.01);
        assert!(svg.contains("data-escala-efetiva=\"1:250\""), "scale");

        // Sheets that will not be bound start 7 mm in, like the other sides.
        project.sheet.margins = SheetMargins::for_size(PaperSize::A4, false);
        let loose = scaled_sheet_svg(&project);
        assert!(loose.contains(
            "<rect x=\"7.00\" y=\"7.00\" width=\"196.00\" height=\"283.00\" fill=\"none\" stroke=\"#1d2836\" stroke-width=\"0.50\"/>"
        ));
    }
}
