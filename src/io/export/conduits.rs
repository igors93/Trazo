//! Plan marks in SVG exports: the conduits (eletrodutos) with their wire
//! ticks and the beams and labels of the formwork plan, shared by the plan
//! export and the scaled sheets so both draw the same marks.

use std::fmt::Write as _;

use crate::domain::conduits::{Conductor, PlanMark};
use crate::domain::electrical::DeviceRole;
use crate::domain::geometry::Point;
use crate::domain::label_layout::Area;
use crate::domain::model::Project;
use crate::domain::verdict::Light;

use super::{
    ELECTRICAL_INK, STRUCTURE_INK, escaped,
    labels::sheet_text_width,
    sheet::text::{PlanLabels, Style},
};

/// Writes the conduit marks. `point` maps plan metres to SVG units, and
/// `unit` is how many SVG units one metre takes; `heavy`, `thin` and
/// `font` are stroke widths and the text height in SVG units.
pub(super) fn write_conduits(
    svg: &mut String,
    project: &Project,
    point: &dyn Fn(Point) -> (f64, f64),
    unit: f64,
    widths: (f64, f64, f64),
) {
    if !project.conduits.is_empty() {
        write_marks(
            svg,
            &project.conduit_marks(),
            point,
            unit,
            widths,
            ELECTRICAL_INK,
            "eletrodutos",
        );
    }
    let lux_marks = project.lighting_plan_marks();
    if !lux_marks.is_empty() {
        write_marks(
            svg,
            &lux_marks,
            point,
            unit,
            widths,
            "#b46e0a",
            "iluminancia-lux",
        );
    }
    let pv_marks = project.pv_plan_marks();
    if !pv_marks.is_empty() {
        write_marks(
            svg,
            &pv_marks,
            point,
            unit,
            widths,
            "#1565c0",
            "arranjo-fotovoltaico",
        );
    }
    let earth_marks = project.earthing_plan_marks();
    if !earth_marks.is_empty() {
        write_marks(
            svg,
            &earth_marks,
            point,
            unit,
            widths,
            "#2e7d32",
            "aterramento-bep",
        );
    }
    let design_marks = crate::domain::electrical::boards::electrical_design_marks(project);
    if !design_marks.is_empty() {
        write_marks(
            svg,
            &design_marks,
            point,
            unit,
            widths,
            DESIGN_INK,
            "conexoes-eletrocalhas",
        );
    }
}

/// Ink of the connections between equipment and the power trays' tags (T-40).
const DESIGN_INK: &str = "#6a1b9a";

/// Paper-space constraints for electrical labels. An intentional view crop
/// only supplies `bounds`, since its printable area cannot carry a sidebar.
#[derive(Clone, Copy)]
pub(super) struct SheetConduitSpace {
    pub(super) bounds: Area,
    pub(super) content: Option<Area>,
}

/// The screen positions are spaced in model metres, so they need a second
/// layout pass in physical millimetres for small drawing scales.
pub(super) fn write_sheet_conduits(
    svg: &mut String,
    project: &Project,
    point: &dyn Fn(Point) -> (f64, f64),
    unit: f64,
    widths: (f64, f64, f64),
    space: SheetConduitSpace,
    labels: &mut PlanLabels,
) {
    let lighting_visible = project.electrical.lighting.show_plan_overlay
        && project
            .electrical_devices()
            .any(|device| device.kind.role() == Some(DeviceRole::Lighting));
    let table = lighting_visible
        .then(|| write_illuminance_table(svg, project, space))
        .flatten();
    let conduit_marks = project.cached_conduit_marks();
    let pv_marks = project.pv_plan_marks();
    let earth_marks = project.earthing_plan_marks();
    let lux_marks = if lighting_visible && table.is_none() {
        project.lighting_plan_marks()
    } else {
        Vec::new()
    };
    let design_marks = crate::domain::electrical::boards::electrical_design_marks(project);
    let sources: [(&[PlanMark], &str, &str); 5] = [
        (&conduit_marks, ELECTRICAL_INK, "eletrodutos"),
        (&pv_marks, "#1565c0", "arranjo-fotovoltaico"),
        (&earth_marks, "#2e7d32", "aterramento-bep"),
        (&lux_marks, "#b46e0a", "iluminancia-lux"),
        (&design_marks, DESIGN_INK, "conexoes-eletrocalhas"),
    ];
    let fixtures = project
        .fixtures
        .iter()
        .filter(|fixture| {
            fixture.kind.is_electrical()
                && project.category_visible(Project::fixture_category(fixture))
        })
        .map(|fixture| {
            let (low, high) = fixture.visual_bounds();
            Area::from_corners(point(low), point(high))
        });
    labels.reserve(fixtures.chain(table));
    for (marks, ink, group) in sources {
        if marks.is_empty() {
            continue;
        }
        write_marks(
            svg,
            marks
                .iter()
                .filter(|mark| !matches!(mark, PlanMark::Text { .. })),
            point,
            unit,
            widths,
            ink,
            group,
        );
    }
    for (marks, ink, group) in sources {
        if marks.is_empty() {
            continue;
        }
        let _ = writeln!(svg, "<g id=\"{group}-rotulos\">");
        let font = widths.2.max(1.5);
        for mark in marks {
            let PlanMark::Text { anchor, text } = mark else {
                continue;
            };
            let (x, y) = point(*anchor);
            // An anchor outside a deliberate view crop belongs to another
            // part of the plan. Do not bring its tag back inside the crop.
            if space.content.is_none()
                && !contains(space.bounds, Area::centered((x, y), (0.0, 0.0)))
            {
                continue;
            }
            labels.write_centered(
                svg,
                (x, y),
                text,
                Style {
                    font: "Arial, sans-serif",
                    size: font,
                    color: ink,
                    bold: false,
                },
            );
        }
        svg.push_str("</g>\n");
    }
}

fn contains(container: Area, contents: Area) -> bool {
    contents.min_x >= container.min_x
        && contents.min_y >= container.min_y
        && contents.max_x <= container.max_x
        && contents.max_y <= container.max_y
}

fn write_illuminance_table(
    svg: &mut String,
    project: &Project,
    space: SheetConduitSpace,
) -> Option<Area> {
    let content = space.content?;
    let sheet = space.bounds;
    // A separate table is optional only when the unused side of the view is
    // wide enough. Otherwise the same readings are placed by their anchors.
    let gap = 5.0;
    let left = content.min_x - sheet.min_x - gap;
    let right = sheet.max_x - content.max_x - gap;
    let width = left.max(right).min(95.0);
    if width < 70.0 {
        return None;
    }
    let report = project.lighting_report();
    let height = 10.0 + 4.0 * report.rooms.len() as f64;
    if report.rooms.is_empty() || height + 2.0 > sheet.height() {
        return None;
    }
    let font = 1.9;
    let name_width = width - 35.0;
    if report
        .rooms
        .iter()
        .any(|room| sheet_text_width(&room.room_name, font) > name_width)
    {
        return None;
    }
    let x = if right >= left {
        sheet.max_x - width
    } else {
        sheet.min_x
    };
    let y = sheet.min_y + 1.0;
    let end = x + width;
    let area = Area::from_corners((x, y), (end, y + height));
    let _ = writeln!(
        svg,
        "<g id=\"quadro-iluminancia\" font-family=\"Arial, sans-serif\" fill=\"#1d2836\">\
         <rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{width:.2}\" height=\"{height:.2}\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.24\"/>\
         <rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{width:.2}\" height=\"5\" fill=\"#edf2f7\"/>\
         <text x=\"{:.2}\" y=\"{:.2}\" font-size=\"2.2\" font-weight=\"700\">Iluminância por ambiente</text>\
         <text x=\"{:.2}\" y=\"{:.2}\" font-size=\"1.7\" text-anchor=\"end\">Calculado (lx)</text>\
         <text x=\"{:.2}\" y=\"{:.2}\" font-size=\"1.7\" text-anchor=\"end\">Meta (lx)</text>",
        x + 2.0,
        y + 3.5,
        end - 17.0,
        y + 8.2,
        end - 2.0,
        y + 8.2,
    );
    for (index, room) in report.rooms.iter().enumerate() {
        let baseline = y + 13.0 + index as f64 * 4.0;
        let color = if room.light == Light::Red {
            "#9b5d08"
        } else {
            "#1d2836"
        };
        let _ = writeln!(
            svg,
            "<text x=\"{:.2}\" y=\"{baseline:.2}\" font-size=\"{font:.2}\">{}</text>\
             <text x=\"{:.2}\" y=\"{baseline:.2}\" font-size=\"{font:.2}\" text-anchor=\"end\" fill=\"{color}\">{:.0}</text>\
             <text x=\"{:.2}\" y=\"{baseline:.2}\" font-size=\"{font:.2}\" text-anchor=\"end\">{:.0}</text>",
            x + 2.0,
            escaped(&room.room_name),
            end - 17.0,
            room.calculated_lux,
            end - 2.0,
            room.target_lux,
        );
    }
    svg.push_str("</g>\n");
    Some(area)
}

/// Writes structural plan marks filtered by `scope` (`All`, `Superstructure`
/// for `Planta de Forma`, or `Foundations` for `Planta de Fundações`).
pub(super) fn write_structure_scoped(
    svg: &mut String,
    project: &Project,
    scope: crate::domain::structure::StructureMarksScope,
    point: &dyn Fn(Point) -> (f64, f64),
    unit: f64,
    widths: (f64, f64, f64),
) {
    if project.structure.beams.is_empty()
        && project.structure.slabs.is_empty()
        && project.structure.balance_beams.is_empty()
        && project.structure.wall_foundations.is_empty()
        && project.structure.roofs.is_empty()
        && !project.fixtures.iter().any(|f| f.kind.is_structural())
    {
        return;
    }
    let group = match scope {
        crate::domain::structure::StructureMarksScope::Foundations => "fundacoes",
        _ => "estrutura",
    };
    write_marks(
        svg,
        &project.structure_marks_for(scope),
        point,
        unit,
        widths,
        STRUCTURE_INK,
        group,
    );
    write_simulation_overlay(svg, project, point, unit, widths);
}

/// Writes the active on-plan structural simulation overlays (#106) into SVG/PDF
/// exports so screen equals paper: utilisation traffic-light colours, internal-force
/// diagrams directly over beams, exaggerated deformed shapes, directional load path
/// from slab to soil, and overlap-free labels.
pub(super) fn write_simulation_overlay(
    svg: &mut String,
    project: &Project,
    point: &dyn Fn(Point) -> (f64, f64),
    _unit: f64,
    (heavy, thin, font): (f64, f64, f64),
) {
    use crate::domain::plan_results::{
        BeamDiagramOverlay, LoadPathStage, OverlayLabelTone, build_plan_simulation_overlay,
    };
    use crate::domain::verdict::Light;

    let cfg = project.structure.overlay;
    if cfg.is_empty() {
        return;
    }
    let report = project.cached_structure_report();
    let overlay = build_plan_simulation_overlay(project, &report, cfg);
    if overlay.is_empty() {
        return;
    }

    let light_hex = |light: Light| match light {
        Light::Green => "#2e7d32",
        Light::Yellow => "#e67e22",
        Light::Red => "#c62828",
    };
    let tone_hex = |tone: OverlayLabelTone| match tone {
        OverlayLabelTone::Green => "#1b5e20",
        OverlayLabelTone::Yellow => "#bf5a00",
        OverlayLabelTone::Red => "#b71c1c",
        OverlayLabelTone::MomentPos => "#1565c0",
        OverlayLabelTone::MomentNeg => "#b71c1c",
        OverlayLabelTone::Shear => "#6a1b9a",
        OverlayLabelTone::LoadPath => "#00695c",
    };
    let pts_attr = |pts: &[Point]| -> String {
        pts.iter()
            .map(|p| {
                let (x, y) = point(*p);
                format!("{x:.2},{y:.2}")
            })
            .collect::<Vec<_>>()
            .join(" ")
    };

    let _ = writeln!(svg, "<g id=\"simulacao-estrutural\">");

    // 1. Utilisation traffic-light colours on slabs, beams, footings and columns.
    for slab in &overlay.slabs {
        if slab.polygon.len() >= 3 {
            let color = light_hex(slab.light);
            let _ = writeln!(
                svg,
                "<polygon points=\"{}\" fill=\"{color}\" fill-opacity=\"0.14\" stroke=\"{color}\" stroke-width=\"{:.2}\"/>",
                pts_attr(&slab.polygon),
                heavy * 0.9
            );
        }
    }
    for beam in &overlay.beams {
        let (ax, ay) = point(beam.start);
        let (bx, by) = point(beam.end);
        let color = light_hex(beam.light);
        let _ = writeln!(
            svg,
            "<line x1=\"{ax:.2}\" y1=\"{ay:.2}\" x2=\"{bx:.2}\" y2=\"{by:.2}\" stroke=\"{color}\" stroke-width=\"{:.2}\" stroke-opacity=\"0.42\"/>",
            heavy * 3.0
        );
        let _ = writeln!(
            svg,
            "<line x1=\"{ax:.2}\" y1=\"{ay:.2}\" x2=\"{bx:.2}\" y2=\"{by:.2}\" stroke=\"{color}\" stroke-width=\"{:.2}\"/>",
            heavy * 1.1
        );
    }
    let write_box = |svg: &mut String,
                     el: &crate::domain::plan_results::PointUtilisationOverlay,
                     fill_opacity: f64| {
        let (sin, cos) = el.angle_rad.sin_cos();
        let hw = el.width_m.max(0.14) * 0.5;
        let hd = el.depth_m.max(0.14) * 0.5;
        let corners: Vec<Point> = [(-hw, -hd), (hw, -hd), (hw, hd), (-hw, hd)]
            .into_iter()
            .map(|(lx, ly)| {
                Point::new(
                    el.center.x + lx * cos - ly * sin,
                    el.center.y + lx * sin + ly * cos,
                )
            })
            .collect();
        let color = light_hex(el.light);
        let _ = writeln!(
            svg,
            "<polygon points=\"{}\" fill=\"{color}\" fill-opacity=\"{fill_opacity:.2}\" stroke=\"{color}\" stroke-width=\"{:.2}\"/>",
            pts_attr(&corners),
            heavy * 0.9
        );
    };
    for ft in &overlay.footings {
        write_box(svg, ft, 0.18);
    }
    for col in &overlay.columns {
        write_box(svg, col, 0.55);
    }

    // 2. Internal-force diagrams over beams.
    for diag in &overlay.beam_diagrams {
        let (pos_color, neg_color) = match diag.kind {
            BeamDiagramOverlay::Moment => ("#1565c0", "#c62828"),
            BeamDiagramOverlay::Shear => ("#6a1b9a", "#d84315"),
            BeamDiagramOverlay::None => continue,
        };
        for lobe in &diag.positive_lobes {
            let _ = writeln!(
                svg,
                "<polygon points=\"{}\" fill=\"{pos_color}\" fill-opacity=\"0.22\" stroke=\"{pos_color}\" stroke-width=\"{:.2}\"/>",
                pts_attr(lobe),
                thin * 1.1
            );
        }
        for lobe in &diag.negative_lobes {
            let _ = writeln!(
                svg,
                "<polygon points=\"{}\" fill=\"{neg_color}\" fill-opacity=\"0.22\" stroke=\"{neg_color}\" stroke-width=\"{:.2}\"/>",
                pts_attr(lobe),
                thin * 1.1
            );
        }
        if diag.curve.len() >= 2 {
            let _ = writeln!(
                svg,
                "<polyline points=\"{}\" fill=\"none\" stroke=\"{pos_color}\" stroke-width=\"{:.2}\"/>",
                pts_attr(&diag.curve),
                heavy * 0.9
            );
        }
    }

    // 3. Deformed shape over beams.
    for defl in &overlay.deformed_beams {
        let (ax, ay) = point(defl.start);
        let (bx, by) = point(defl.end);
        let color = light_hex(defl.light);
        let _ = writeln!(
            svg,
            "<line x1=\"{ax:.2}\" y1=\"{ay:.2}\" x2=\"{bx:.2}\" y2=\"{by:.2}\" stroke=\"#8c96a3\" stroke-width=\"{:.2}\" stroke-dasharray=\"{:.2} {:.2}\"/>",
            thin * 0.8,
            heavy * 2.0,
            heavy * 1.5
        );
        if defl.curve.len() >= 2 {
            let _ = writeln!(
                svg,
                "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{:.2}\"/>",
                pts_attr(&defl.curve),
                heavy * 1.25
            );
        }
    }

    // 4. Static directional load-path arrows (slab -> beam -> column -> footing/soil).
    for arrow in &overlay.load_paths {
        let (ax, ay) = point(arrow.from);
        let (bx, by) = point(arrow.to);
        let dx = bx - ax;
        let dy = by - ay;
        let len = dx.hypot(dy);
        if len < 1e-3 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        let nx = -uy;
        let ny = ux;
        let head = (heavy * 4.2).min(len * 0.35);
        let (color, stroke_w) = match arrow.stage {
            LoadPathStage::SlabToBeam => ("#0277bd", heavy * 0.9),
            LoadPathStage::BeamToColumn => ("#00897b", heavy * 1.1),
            LoadPathStage::ColumnToFooting => ("#c62828", heavy * 1.35),
        };
        let _ = writeln!(
            svg,
            "<line x1=\"{ax:.2}\" y1=\"{ay:.2}\" x2=\"{bx:.2}\" y2=\"{by:.2}\" stroke=\"{color}\" stroke-width=\"{stroke_w:.2}\"/>"
        );
        let lx = bx - ux * head + nx * (head * 0.45);
        let ly = by - uy * head + ny * (head * 0.45);
        let rx = bx - ux * head - nx * (head * 0.45);
        let ry = by - uy * head - ny * (head * 0.45);
        let _ = writeln!(
            svg,
            "<polygon points=\"{bx:.2},{by:.2} {lx:.2},{ly:.2} {rx:.2},{ry:.2}\" fill=\"{color}\"/>"
        );
    }

    // 5. Overlap-free labels.
    let label_font = (font * 0.92).max(1.6);
    for label in &overlay.labels {
        let (x, y) = point(label.anchor);
        let color = tone_hex(label.tone);
        let _ = writeln!(
            svg,
            "<text x=\"{x:.2}\" y=\"{y:.2}\" text-anchor=\"middle\" dominant-baseline=\"middle\" font-family=\"Arial, sans-serif\" font-size=\"{label_font:.2}\" font-weight=\"700\" fill=\"{color}\" stroke=\"#ffffff\" stroke-width=\"{:.2}\" paint-order=\"stroke\">{}</text>",
            label_font * 0.28,
            escaped(&label.text)
        );
    }

    svg.push_str("</g>\n");
}

/// Writes the beams and the P, V, L and S labels of the combined plan.
pub(super) fn write_structure(
    svg: &mut String,
    project: &Project,
    point: &dyn Fn(Point) -> (f64, f64),
    unit: f64,
    widths: (f64, f64, f64),
) {
    write_structure_scoped(
        svg,
        project,
        crate::domain::structure::StructureMarksScope::All,
        point,
        unit,
        widths,
    );
}

/// Wall ink, which the architectural plan also fills cut columns with.
const WALL_INK: &str = "#1d2836";
/// Ink of the roof projection on the architectural plan.
const PROJECTION_INK: &str = "#3b4e63";

/// The structure as the architectural plan (Tudo / Arquitetura) shows it
/// while its own layer is hidden, NBR 6492: the columns and posts the
/// section plane cuts, in concrete section (white, crossed hatch, heavy cut
/// outline), and the roof projection with its downhill arrows, slope and
/// tile. Arguments as in [`write_conduits`].
pub(super) fn write_structure_reference(
    svg: &mut String,
    project: &Project,
    point: &dyn Fn(Point) -> (f64, f64),
    unit: f64,
    widths: (f64, f64, f64),
) {
    use crate::domain::layers::LayerCategory;
    if project.category_visible(LayerCategory::Structure)
        || !project.category_visible(LayerCategory::Walls)
    {
        return;
    }
    let cuts: Vec<&crate::domain::fixtures::Fixture> = project
        .fixtures
        .iter()
        .filter(|f| f.kind.is_cut_by_plan())
        .collect();
    let roofs = project.roof_projection_marks();
    if cuts.is_empty() && roofs.is_empty() {
        return;
    }
    let (heavy, thin, _) = widths;
    // Hatch lines four thin strokes apart, whatever the scale.
    let spacing = thin * 4.0 / unit.max(1e-9);
    let xy = |p: Point| {
        let (x, y) = point(p);
        format!("{x:.2},{y:.2}")
    };
    let _ = writeln!(svg, "<g id=\"estrutura-arquitetura\">");
    for fixture in cuts {
        let Some(outline) = fixture.plan_cut_outline() else {
            continue;
        };
        let points = outline.iter().map(|p| xy(*p)).collect::<Vec<_>>().join(" ");
        let _ = writeln!(
            svg,
            "<g data-corte=\"pilar\"><polygon points=\"{points}\" fill=\"#ffffff\"/>"
        );
        for (a, b) in fixture.plan_cut_hatch(spacing) {
            let ((x1, y1), (x2, y2)) = (point(a), point(b));
            let _ = writeln!(
                svg,
                "<line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"{WALL_INK}\" stroke-width=\"{:.2}\" data-hachura=\"concreto\"/>",
                thin * 0.6
            );
        }
        let _ = writeln!(
            svg,
            "<polygon points=\"{points}\" fill=\"none\" stroke=\"{WALL_INK}\" stroke-width=\"{heavy:.2}\" stroke-linejoin=\"miter\"/></g>"
        );
    }
    if !roofs.is_empty() {
        write_marks(
            svg,
            &roofs,
            point,
            unit,
            widths,
            PROJECTION_INK,
            "projecao-cobertura",
        );
    }
    svg.push_str("</g>\n");
}

/// Writes plan marks in one colour, inside a group named `group`.
pub(super) fn write_marks<'a>(
    svg: &mut String,
    marks: impl IntoIterator<Item = &'a PlanMark>,
    point: &dyn Fn(Point) -> (f64, f64),
    unit: f64,
    (heavy, thin, font): (f64, f64, f64),
    ink: &str,
    group: &str,
) {
    let dash = format!("{:.2} {:.2}", unit * 0.15, unit * 0.1);
    let _ = writeln!(svg, "<g id=\"{group}\">");
    for mark in marks {
        match mark {
            PlanMark::Line {
                points,
                dashed,
                heavy: is_conduit,
            } => {
                let list = points
                    .iter()
                    .map(|p| {
                        let (x, y) = point(*p);
                        format!("{x:.2},{y:.2}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = writeln!(
                    svg,
                    "<polyline points=\"{list}\" fill=\"none\" stroke=\"{ink}\" stroke-width=\"{:.2}\"{}/>",
                    if *is_conduit { heavy } else { thin },
                    if *dashed {
                        format!(" stroke-dasharray=\"{dash}\"")
                    } else {
                        String::new()
                    }
                );
            }
            PlanMark::Circle { center, radius } => {
                let (x, y) = point(*center);
                let _ = writeln!(
                    svg,
                    "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{:.2}\" fill=\"none\" stroke=\"{ink}\" stroke-width=\"{thin:.2}\"/>",
                    radius * unit
                );
            }
            PlanMark::Text { anchor, text } => {
                let (x, y) = point(*anchor);
                let _ = writeln!(
                    svg,
                    "<text x=\"{x:.2}\" y=\"{y:.2}\" text-anchor=\"middle\" dominant-baseline=\"middle\" font-family=\"Arial, sans-serif\" font-size=\"{font:.2}\" fill=\"{ink}\" stroke=\"#ffffff\" stroke-width=\"{:.2}\" paint-order=\"stroke\">{}</text>",
                    font * 0.25,
                    escaped(text)
                );
            }
        }
    }
    svg.push_str("</g>\n");
}

/// A small legend of the wire ticks, drawn at (`x`, `y`) in sheet
/// millimetres, when the plan has conduits.
pub(super) fn write_wire_legend(svg: &mut String, project: &Project, x: f64, y: f64) {
    if project.conduits.is_empty() {
        return;
    }
    let _ = writeln!(
        svg,
        "<g id=\"legenda-fiacao\"><text x=\"{x:.2}\" y=\"{y:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.2\" font-weight=\"700\" fill=\"#1d2836\">Fiação e eletrodutos</text>"
    );
    for (i, conductor) in Conductor::ALL.iter().enumerate() {
        let cy = y + 4.0 + i as f64 * 3.6;
        let cx = x + 3.0;
        let _ = writeln!(
            svg,
            "<line x1=\"{:.2}\" y1=\"{cy:.2}\" x2=\"{:.2}\" y2=\"{cy:.2}\" stroke=\"{ELECTRICAL_INK}\" stroke-width=\"0.25\"/>\
             <line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{ELECTRICAL_INK}\" stroke-width=\"0.18\"/>",
            cx - 3.0,
            cx + 3.0,
            cx - 0.4,
            cy + 1.0,
            cx + 0.4,
            cy - 1.0
        );
        let top = (cx + 0.4, cy - 1.0);
        let extra = match conductor {
            Conductor::Phase => format!(
                "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{ELECTRICAL_INK}\" stroke-width=\"0.18\"/>",
                top.0,
                top.1,
                top.0 + 0.7,
                top.1
            ),
            Conductor::Neutral => String::new(),
            Conductor::Return => format!(
                "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"0.3\" fill=\"none\" stroke=\"{ELECTRICAL_INK}\" stroke-width=\"0.15\"/>",
                top.0,
                top.1 - 0.3
            ),
            Conductor::Earth => format!(
                "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{ELECTRICAL_INK}\" stroke-width=\"0.18\"/>",
                top.0 - 0.5,
                top.1,
                top.0 + 0.5,
                top.1
            ),
        };
        let _ = writeln!(
            svg,
            "{extra}<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"1.8\" fill=\"#1d2836\">{}</text>",
            cx + 5.0,
            cy + 0.6,
            conductor.label()
        );
    }
    let notes = [
        "Linha cheia: teto/parede · tracejada: piso",
        "Eletroduto sem indicação: Ø20 mm",
    ];
    for (i, note) in notes.iter().enumerate() {
        let _ = writeln!(
            svg,
            "<text x=\"{x:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"1.7\" fill=\"#3b4e63\">{note}</text>",
            y + 19.0 + i as f64 * 2.8
        );
    }
    svg.push_str("</g>\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lux_readings_get_a_separate_table_only_when_it_fits_beside_the_plan() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala & Estudo")
            .expect("a room with valid dimensions");
        let bounds = Area::from_corners((0.0, 0.0), (200.0, 160.0));
        let content = Area::from_corners((5.0, 5.0), (108.0, 155.0));
        let mut svg = String::new();
        let table = write_illuminance_table(
            &mut svg,
            &project,
            SheetConduitSpace {
                bounds,
                content: Some(content),
            },
        )
        .expect("sidebar is large enough");
        assert!(contains(bounds, table));
        assert!(!table.intersects(&content, 4.9));
        assert!(svg.contains("Sala &amp; Estudo"));
        assert!(svg.contains("Calculado (lx)"));
        assert!(svg.contains("Meta (lx)"));
        assert!(
            write_illuminance_table(
                &mut svg,
                &project,
                SheetConduitSpace {
                    bounds,
                    content: Some(Area::from_corners((50.0, 0.0), (150.0, 160.0))),
                },
            )
            .is_none()
        );
    }
}
