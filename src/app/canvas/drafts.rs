//! Shapes being drawn, before they become part of the project.

use eframe::egui::{self, Painter, Pos2, Rect, Shape, Stroke};

use super::ViewTransform;
use crate::app::theme;
use crate::domain::geometry::{Point, format_meters};

/// A room being drawn corner by corner: its sides so far, the side to the
/// pointer and, dashed, the side that would close it; or, `closed`, the
/// finished outline waiting for a name.
pub fn paint_polygon_draft(
    painter: &Painter,
    view: ViewTransform,
    corners: &[Point],
    cursor: Option<Point>,
    closed: bool,
) {
    let mut outline: Vec<Point> = corners.to_vec();
    if let Some(cursor) = cursor {
        outline.push(cursor);
    }
    let color = theme::ACCENT;
    let triangles = crate::domain::geometry::triangulate_polygon(&outline);
    for triangle in triangles {
        painter.add(Shape::convex_polygon(
            triangle
                .iter()
                .map(|corner| view.to_screen(*corner))
                .collect(),
            color.gamma_multiply(0.10),
            Stroke::NONE,
        ));
    }
    let screen: Vec<Pos2> = outline
        .iter()
        .map(|corner| view.to_screen(*corner))
        .collect();
    if closed && screen.len() >= 3 {
        painter.add(Shape::closed_line(screen.clone(), Stroke::new(2.0, color)));
    } else {
        painter.add(Shape::line(screen.clone(), Stroke::new(2.0, color)));
        if screen.len() >= 3 {
            painter.extend(Shape::dashed_line(
                &[screen[screen.len() - 1], screen[0]],
                Stroke::new(1.2, color.gamma_multiply(0.7)),
                5.0,
                4.0,
            ));
        }
    }
    for (index, corner) in screen.iter().enumerate() {
        let size = if index == 0 && !closed { 9.0 } else { 6.0 };
        painter.rect(
            Rect::from_center_size(*corner, egui::vec2(size, size)),
            1.0,
            theme::PANEL,
            Stroke::new(1.4, color),
            egui::StrokeKind::Middle,
        );
    }
    // The length of the side being drawn.
    if let (Some(cursor), Some(last)) = (cursor, corners.last()) {
        let label = format_meters(last.distance(cursor));
        let galley = painter.layout_no_wrap(label, theme::strong(11.0), theme::ACCENT_TEXT);
        let middle = view.to_screen(last.midpoint(cursor));
        let rect = Rect::from_center_size(
            middle + egui::vec2(0.0, -14.0),
            galley.size() + egui::vec2(10.0, 4.0),
        );
        painter.rect(
            rect,
            3.0,
            theme::PANEL,
            Stroke::new(1.0, theme::ACCENT_RING),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + egui::vec2(5.0, 2.0), galley, theme::ACCENT_TEXT);
    }
}

/// What a modify tool would make, drawn see-through in the accent colour:
/// walls at their thickness, fixtures as ghosts, drawings as lines.
pub fn paint_fragment_ghost(
    painter: &Painter,
    view: ViewTransform,
    fragment: &crate::domain::model::Fragment,
) {
    let color = theme::ACCENT;
    for wall in &fragment.walls {
        let (a, b) = (view.to_screen(wall.start), view.to_screen(wall.end));
        let width = view.pixels(wall.thickness()).max(2.0);
        painter.line_segment([a, b], Stroke::new(width, color.gamma_multiply(0.30)));
        painter.line_segment([a, b], Stroke::new(1.0, color.gamma_multiply(0.8)));
    }
    for fixture in &fragment.fixtures {
        super::paint_fixture(painter, view, fixture, super::FixtureTone::Ghost);
    }
    for drawing in &fragment.drawings {
        super::drawings::paint_shape(
            painter,
            view,
            &drawing.shape,
            Stroke::new(1.6, color.gamma_multiply(0.85)),
        );
    }
}

/// The rubber band of a modify tool from its first point to the pointer;
/// for mirroring, the whole axis across the view.
pub fn paint_modify_guide(
    painter: &Painter,
    view: ViewTransform,
    anchor: Point,
    cursor: Point,
    axis: bool,
) {
    let (a, b) = (view.to_screen(anchor), view.to_screen(cursor));
    let stroke = Stroke::new(1.2, theme::ACCENT.gamma_multiply(0.8));
    let ends = if axis && a.distance(b) > 1.0 {
        let along = (b - a).normalized() * (view.rect.width() + view.rect.height());
        [a - along, b + along]
    } else {
        [a, b]
    };
    painter.extend(Shape::dashed_line(&ends, stroke, 6.0, 4.0));
    painter.rect(
        Rect::from_center_size(a, egui::vec2(7.0, 7.0)),
        1.0,
        theme::PANEL,
        Stroke::new(1.4, theme::ACCENT),
        egui::StrokeKind::Middle,
    );
}

/// Paints a floating two-box dynamic CAD input HUD beside the cursor showing
/// live segment length (in project units) and angle in degrees; highlights the
/// field currently being typed (`Tab` jumps from length to `<angle>`).
pub fn paint_dynamic_input_hud(
    painter: &Painter,
    view: ViewTransform,
    start: Point,
    end: Point,
    typed: &str,
    units: &crate::domain::geometry::UnitSettings,
) {
    let dist = start.distance(end);
    if !dist.is_finite() {
        return;
    }
    let dx = end.x - start.x;
    let dy_up = -(end.y - start.y);
    let angle_deg = dy_up.atan2(dx).to_degrees();
    let angle_clean = if angle_deg.abs() < 0.05 {
        0.0
    } else {
        angle_deg
    };

    let editing_angle = typed.contains('<');
    let editing_len = !typed.is_empty() && !editing_angle;

    let len_text = if editing_len {
        typed.to_owned()
    } else if let Some((left, _)) = typed.split_once('<')
        && !left.trim().is_empty()
    {
        left.trim().to_owned()
    } else {
        units.format_length(dist)
    };
    let ang_text = if let Some((_, right)) = typed.split_once('<')
        && !right.trim().is_empty()
    {
        format!("∠ {}°", right.trim())
    } else {
        format!("∠ {:.1}°", angle_clean).replace('.', ",")
    };

    let anchor = view.to_screen(end) + egui::vec2(14.0, -28.0);
    let font = theme::mono(11.0);
    let len_galley = painter.layout_no_wrap(
        len_text,
        font.clone(),
        if editing_len {
            theme::ACCENT_TEXT
        } else {
            theme::TEXT
        },
    );
    let ang_galley = painter.layout_no_wrap(
        ang_text,
        font,
        if editing_angle {
            theme::ACCENT_TEXT
        } else {
            theme::TEXT_2
        },
    );

    let len_rect = Rect::from_min_size(anchor, len_galley.size() + egui::vec2(10.0, 5.0));
    let ang_rect = Rect::from_min_size(
        Pos2::new(len_rect.right() + 4.0, anchor.y),
        ang_galley.size() + egui::vec2(10.0, 5.0),
    );

    let draw_box = |rect: Rect, galley, active: bool| {
        painter.rect(
            rect,
            3.0,
            if active {
                theme::ACCENT_SOFTER
            } else {
                theme::PANEL
            },
            Stroke::new(
                if active { 1.4 } else { 1.0 },
                if active {
                    theme::ACCENT
                } else {
                    theme::BORDER_STRONG
                },
            ),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + egui::vec2(5.0, 2.5), galley, theme::TEXT);
    };
    draw_box(len_rect, len_galley, editing_len);
    draw_box(ang_rect, ang_galley, editing_angle);
}

/// Live preview for multi-point Measure modes (Perimeter, Angle, Area, Volume).
pub fn paint_measure_draft(
    painter: &Painter,
    view: ViewTransform,
    mode: crate::app::MeasureMode,
    points: &[Point],
    cursor: Option<Point>,
    wall_height_m: f64,
    units: &crate::domain::geometry::UnitSettings,
) {
    use crate::app::MeasureMode;
    let mut pts = points.to_vec();
    if let Some(c) = cursor {
        pts.push(c);
    }
    if pts.len() < 2 {
        return;
    }
    let color = theme::ACCENT;
    let screen: Vec<Pos2> = pts.iter().map(|p| view.to_screen(*p)).collect();

    if matches!(mode, MeasureMode::Area | MeasureMode::Volume) && pts.len() >= 3 {
        for tri in crate::domain::geometry::triangulate_polygon(&pts) {
            painter.add(Shape::convex_polygon(
                tri.into_iter().map(|p| view.to_screen(p)).collect(),
                color.gamma_multiply(0.12),
                Stroke::NONE,
            ));
        }
        painter.add(Shape::closed_line(screen.clone(), Stroke::new(1.6, color)));
    } else if mode == MeasureMode::Angle {
        // Vertex is pts[0]; rays go to pts[1] and optionally pts[2].
        painter.line_segment([screen[0], screen[1]], Stroke::new(1.6, color));
        if screen.len() >= 3 {
            painter.line_segment([screen[0], screen[2]], Stroke::new(1.6, color));
        }
    } else {
        painter.add(Shape::line(screen.clone(), Stroke::new(1.6, color)));
    }

    for &p in &screen {
        painter.circle_filled(p, 3.0, color);
    }

    let summary = match mode {
        MeasureMode::Perimeter => {
            let total: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
            format!("Perímetro: {}", units.format_length(total))
        }
        MeasureMode::Angle if pts.len() >= 3 => {
            let v1 = pts[1].minus(pts[0]).normalized();
            let v2 = pts[2].minus(pts[0]).normalized();
            if let (Some(a), Some(b)) = (v1, v2) {
                let deg = a.dot(b).clamp(-1.0, 1.0).acos().to_degrees();
                format!("Ângulo: {:.1}°", deg).replace('.', ",")
            } else {
                String::new()
            }
        }
        MeasureMode::Area if pts.len() >= 3 => {
            let area = crate::domain::geometry::polygon_area(&pts);
            format!("Área: {}", units.format_area(area))
        }
        MeasureMode::Volume if pts.len() >= 3 => {
            let vol = crate::domain::geometry::polygon_area(&pts) * wall_height_m;
            if units.length.uses_imperial() {
                format!("Volume: {:.2} ft³", vol * 35.314_666_7)
            } else {
                format!("Volume: {:.2} m³", vol).replace('.', ",")
            }
        }
        _ => String::new(),
    };
    if !summary.is_empty()
        && let Some(&anchor) = screen.last()
    {
        let galley = painter.layout_no_wrap(summary, theme::strong(11.5), theme::ACCENT_TEXT);
        let rect = Rect::from_min_size(
            anchor + egui::vec2(10.0, 10.0),
            galley.size() + egui::vec2(10.0, 5.0),
        );
        painter.rect(
            rect,
            3.0,
            theme::PANEL,
            Stroke::new(1.0, theme::ACCENT_RING),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + egui::vec2(5.0, 2.5), galley, theme::ACCENT_TEXT);
    }
}

/// The graduated ruler beside the side being drawn (T-12): a tick every
/// 10 cm while they stay apart on screen (else every 50 cm or metre),
/// longer ticks every half metre, the metres numbered; and at the start,
/// the angle arc from the previous side (or the horizontal) with its value.
pub fn paint_draft_ruler(
    painter: &Painter,
    view: ViewTransform,
    start: Point,
    end: Point,
    previous: Option<Point>,
) {
    let length = start.distance(end);
    if length < 0.05 || !length.is_finite() {
        return;
    }
    let (s, e) = (view.to_screen(start), view.to_screen(end));
    let along = (e - s).normalized();
    // The ruler sits on the left of the drawing direction, 16 px away.
    let normal = egui::vec2(along.y, -along.x);
    let offset = normal * 16.0;
    let color = theme::ACCENT.gamma_multiply(0.75);
    let stroke = Stroke::new(1.0, color);
    painter.line_segment([s + offset, e + offset], stroke);
    let per_metre = view.scale;
    let step = [0.1_f64, 0.5, 1.0]
        .into_iter()
        .find(|step| *step as f32 * per_metre >= 6.0)
        .unwrap_or(1.0);
    let count = (length / step + 1e-6).floor() as usize;
    for index in 0..=count.min(2000) {
        let at_m = index as f64 * step;
        let whole = (at_m - at_m.round()).abs() < 1e-6;
        let half = (at_m * 2.0 - (at_m * 2.0).round()).abs() < 1e-6;
        let tick = if whole {
            9.0
        } else if half {
            6.0
        } else {
            3.5
        };
        let base = s + along * (at_m as f32 * per_metre) + offset;
        painter.line_segment([base, base + normal * tick], stroke);
        if whole && at_m > 0.0 && per_metre >= 30.0 {
            painter.text(
                base + normal * (tick + 7.0),
                egui::Align2::CENTER_CENTER,
                format!("{:.0}", at_m),
                theme::regular(10.0),
                color,
            );
        }
    }

    // The angle at the start, against the previous side or the horizontal.
    let heading = |from: Point, to: Point| (-(to.y - from.y)).atan2(to.x - from.x);
    let new_angle = heading(start, end);
    let reference = previous
        .filter(|before| before.distance(start) > 0.05)
        .map(|before| heading(start, before))
        .unwrap_or(0.0);
    let mut sweep = (new_angle - reference).rem_euclid(std::f64::consts::TAU);
    if sweep > std::f64::consts::PI {
        sweep -= std::f64::consts::TAU;
    }
    let degrees = sweep.abs().to_degrees();
    if degrees < 0.5 {
        return;
    }
    let radius = view.metres(30.0);
    let steps = 24;
    let arc: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let angle = reference + sweep * i as f64 / steps as f64;
            view.to_screen(Point::new(
                start.x + radius * angle.cos(),
                start.y - radius * angle.sin(),
            ))
        })
        .collect();
    painter.add(Shape::line(arc, stroke));
    if previous.is_none() {
        let flat = view.to_screen(Point::new(start.x + radius * 1.3, start.y));
        painter.extend(Shape::dashed_line(&[s, flat], stroke, 3.0, 3.0));
    }
    let middle = reference + sweep * 0.5;
    let label_at = view.to_screen(Point::new(
        start.x + radius * 1.55 * middle.cos(),
        start.y - radius * 1.55 * middle.sin(),
    ));
    painter.text(
        label_at,
        egui::Align2::CENTER_CENTER,
        crate::domain::snap::format_guide_angle(degrees),
        theme::strong(10.5),
        theme::ACCENT_TEXT,
    );
}
