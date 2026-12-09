//! Drawing aids painted over the plan: graphic scale, north arrow, the CAD
//! crosshair and snap markers, and where the navigation bar sits.

use eframe::egui::{self, Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

use super::ViewTransform;
use crate::app::theme;

/// Buttons in the navigation bar at the top right of the view.
pub const NAVIGATION_BUTTONS: usize = 4;
pub const NAVIGATION_BUTTON: f32 = 30.0;

/// Where the floating navigation bar sits in the canvas `rect`.
pub fn navigation_rect(rect: Rect) -> Rect {
    let height = NAVIGATION_BUTTONS as f32 * NAVIGATION_BUTTON + 9.0 + 8.0;
    Rect::from_min_size(
        Pos2::new(
            rect.right() - 12.0 - (NAVIGATION_BUTTON + 6.0),
            rect.top() + 12.0,
        ),
        vec2(NAVIGATION_BUTTON + 6.0, height),
    )
}

/// The floating plate behind the navigation bar.
pub fn paint_floating_plate(painter: &Painter, rect: Rect) {
    let shadow = egui::Shadow {
        offset: [0, 3],
        blur: 12,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(22, 50, 92, 34),
    };
    painter.add(shadow.as_shape(rect, 8));
    painter.rect(
        rect,
        8.0,
        theme::PANEL,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
}

/// The length of a graphic scale bar that reads well at `scale` px per metre.
pub fn scale_bar_length(scale: f32) -> f32 {
    const STEPS: [f32; 12] = [
        0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0,
    ];
    STEPS
        .iter()
        .copied()
        .rev()
        .find(|meters| meters * scale <= 150.0)
        .unwrap_or(STEPS[0])
}

/// Major tick spacing (in metres) for graduated screen rulers at `scale` px/m.
pub fn ruler_step_meters(scale: f32) -> f64 {
    const STEPS: [f64; 13] = [
        0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0,
    ];
    STEPS
        .iter()
        .copied()
        .find(|&meters| (meters as f32) * scale >= 56.0)
        .unwrap_or(1000.0)
}

/// Paints optional graduated top and left screen rulers along the canvas frame,
/// displaying coordinates in the active `UnitSettings` (with UCS origin offset)
/// and live cursor tick markers.
pub fn paint_screen_rulers(
    painter: &Painter,
    view: ViewTransform,
    cursor: Option<Pos2>,
    units: &crate::domain::geometry::UnitSettings,
) {
    const TOP_H: f32 = 20.0;
    const LEFT_W: f32 = 30.0;
    if view.rect.width() < LEFT_W + 80.0 || view.rect.height() < TOP_H + 80.0 {
        return;
    }
    let bg = Color32::from_rgba_unmultiplied(248, 250, 252, 232);
    let border = Stroke::new(1.0, theme::BORDER);
    let tick_major = Stroke::new(1.0, theme::BORDER_STRONG);
    let tick_minor = Stroke::new(0.8, theme::BORDER);
    let font = theme::regular(9.5);

    let top_rect = Rect::from_min_max(
        Pos2::new(view.rect.left() + LEFT_W, view.rect.top()),
        Pos2::new(view.rect.right(), view.rect.top() + TOP_H),
    );
    let left_rect = Rect::from_min_max(
        Pos2::new(view.rect.left(), view.rect.top() + TOP_H),
        Pos2::new(view.rect.left() + LEFT_W, view.rect.bottom()),
    );
    let corner_rect = Rect::from_min_size(view.rect.left_top(), vec2(LEFT_W, TOP_H));

    painter.rect_filled(top_rect, 0.0, bg);
    painter.rect_filled(left_rect, 0.0, bg);
    painter.rect_filled(corner_rect, 0.0, theme::PANEL_ALT);

    let major = ruler_step_meters(view.scale);
    let minor = major / 5.0;
    let top_left_world = view.to_world(Pos2::new(top_rect.left(), left_rect.top()));
    let bottom_right_world = view.to_world(Pos2::new(top_rect.right(), left_rect.bottom()));

    let format_tick = |metres: f64| -> String {
        let converted = units.length.convert_from_metres(metres);
        if converted.abs() < 1e-4 {
            "0".to_owned()
        } else if (converted - converted.round()).abs() < 1e-2 {
            format!("{:.0}", converted.round())
        } else {
            let formatted = format!("{converted:.1}");
            if units.length.uses_imperial() {
                formatted
            } else {
                formatted.replace('.', ",")
            }
        }
    };

    // Horizontal (X) ruler ticks relative to UCS origin X
    let origin_x = units.ucs_origin.x;
    let first_x = ((top_left_world.x - origin_x) / minor).floor() as i64;
    let last_x = ((bottom_right_world.x - origin_x) / minor).ceil() as i64;
    if last_x - first_x <= 2000 {
        for idx in first_x..=last_x {
            let rel_x = idx as f64 * minor;
            let sx = view
                .to_screen(crate::domain::geometry::Point::new(origin_x + rel_x, 0.0))
                .x;
            if sx < top_rect.left() || sx > top_rect.right() {
                continue;
            }
            let is_major = idx.rem_euclid(5) == 0;
            let tick_len = if is_major { 8.0 } else { 4.0 };
            painter.line_segment(
                [
                    Pos2::new(sx, top_rect.bottom() - tick_len),
                    Pos2::new(sx, top_rect.bottom()),
                ],
                if is_major { tick_major } else { tick_minor },
            );
            if is_major {
                painter.text(
                    Pos2::new(sx + 2.0, top_rect.top() + 2.0),
                    Align2::LEFT_TOP,
                    format_tick(rel_x),
                    font.clone(),
                    theme::TEXT_2,
                );
            }
        }
    }

    // Vertical (Y-up) ruler ticks relative to UCS origin Y
    let origin_y = units.ucs_origin.y;
    let first_y = ((top_left_world.y - origin_y) / minor).floor() as i64;
    let last_y = ((bottom_right_world.y - origin_y) / minor).ceil() as i64;
    if last_y - first_y <= 2000 {
        for idx in first_y..=last_y {
            let rel_y = idx as f64 * minor;
            let sy = view
                .to_screen(crate::domain::geometry::Point::new(0.0, origin_y + rel_y))
                .y;
            if sy < left_rect.top() || sy > left_rect.bottom() {
                continue;
            }
            let is_major = idx.rem_euclid(5) == 0;
            let tick_len = if is_major { 7.0 } else { 3.5 };
            painter.line_segment(
                [
                    Pos2::new(left_rect.right() - tick_len, sy),
                    Pos2::new(left_rect.right(), sy),
                ],
                if is_major { tick_major } else { tick_minor },
            );
            if is_major {
                let display_y = if rel_y.abs() < 1e-6 { 0.0 } else { -rel_y };
                painter.text(
                    Pos2::new(left_rect.left() + 2.0, sy + 1.0),
                    Align2::LEFT_TOP,
                    format_tick(display_y),
                    font.clone(),
                    theme::TEXT_2,
                );
            }
        }
    }

    // Live cursor indicators on both rulers
    if let Some(pos) = cursor {
        let marker = Stroke::new(1.5, theme::ACCENT);
        if pos.x >= top_rect.left() && pos.x <= top_rect.right() {
            painter.line_segment(
                [
                    Pos2::new(pos.x, top_rect.top()),
                    Pos2::new(pos.x, top_rect.bottom()),
                ],
                marker,
            );
        }
        if pos.y >= left_rect.top() && pos.y <= left_rect.bottom() {
            painter.line_segment(
                [
                    Pos2::new(left_rect.left(), pos.y),
                    Pos2::new(left_rect.right(), pos.y),
                ],
                marker,
            );
        }
    }

    painter.line_segment([top_rect.left_bottom(), top_rect.right_bottom()], border);
    painter.line_segment([left_rect.right_top(), left_rect.right_bottom()], border);
    painter.rect_stroke(corner_rect, 0.0, border, StrokeKind::Inside);
    painter.text(
        corner_rect.center(),
        Align2::CENTER_CENTER,
        units.length.symbol(),
        font,
        theme::MUTED,
    );
}

/// Paints persistent horizontal and vertical user drafting guide lines across
/// the visible canvas area.
pub fn paint_guide_lines(
    painter: &Painter,
    view: ViewTransform,
    guides: &[crate::domain::snap::GuideLine],
) {
    if guides.is_empty() {
        return;
    }
    let stroke = Stroke::new(1.1, Color32::from_rgba_unmultiplied(14, 152, 178, 175));
    for guide in guides {
        if guide.horizontal {
            let sy = view
                .to_screen(crate::domain::geometry::Point::new(0.0, guide.position_m))
                .y;
            if sy >= view.rect.top() && sy <= view.rect.bottom() {
                painter.extend(Shape::dashed_line(
                    &[
                        Pos2::new(view.rect.left(), sy),
                        Pos2::new(view.rect.right(), sy),
                    ],
                    stroke,
                    8.0,
                    5.0,
                ));
            }
        } else {
            let sx = view
                .to_screen(crate::domain::geometry::Point::new(guide.position_m, 0.0))
                .x;
            if sx >= view.rect.left() && sx <= view.rect.right() {
                painter.extend(Shape::dashed_line(
                    &[
                        Pos2::new(sx, view.rect.top()),
                        Pos2::new(sx, view.rect.bottom()),
                    ],
                    stroke,
                    8.0,
                    5.0,
                ));
            }
        }
    }
}

/// Paints a small X/Y axis triad at the custom UCS origin when active.
pub fn paint_ucs_origin(
    painter: &Painter,
    view: ViewTransform,
    units: &crate::domain::geometry::UnitSettings,
) {
    if !units.has_custom_ucs() {
        return;
    }
    let origin = view.to_screen(units.ucs_origin);
    if !view.rect.expand(40.0).contains(origin) {
        return;
    }
    let (sin, cos) = units.ucs_angle_deg.to_radians().sin_cos();
    let arm = 26.0_f32;
    let x_end = origin + vec2((cos as f32) * arm, -(sin as f32) * arm);
    let y_end = origin + vec2(-(sin as f32) * arm, -(cos as f32) * arm);
    let x_color = Color32::from_rgb(205, 62, 54);
    let y_color = Color32::from_rgb(38, 148, 88);
    painter.line_segment([origin, x_end], Stroke::new(1.8, x_color));
    painter.line_segment([origin, y_end], Stroke::new(1.8, y_color));
    painter.circle(origin, 3.2, Color32::WHITE, Stroke::new(1.4, theme::TEXT));
    painter.text(
        x_end + vec2(4.0, 0.0),
        Align2::LEFT_CENTER,
        "X",
        theme::strong(10.0),
        x_color,
    );
    painter.text(
        y_end + vec2(0.0, -6.0),
        Align2::CENTER_BOTTOM,
        "Y",
        theme::strong(10.0),
        y_color,
    );
}

/// A marquee zoom-window frame dragged between `start` and `end`.
pub fn paint_zoom_window_box(painter: &Painter, start: Pos2, end: Pos2) {
    let rect = Rect::from_two_pos(start, end);
    let color = theme::ACCENT;
    painter.rect_filled(rect, 0.0, color.gamma_multiply(0.08));
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.extend(Shape::dashed_line(
        &corners,
        Stroke::new(1.4, color),
        6.0,
        4.0,
    ));
    let galley = painter.layout_no_wrap("Zoom janela".to_owned(), theme::regular(11.0), color);
    let badge = Rect::from_min_size(end + vec2(10.0, 10.0), galley.size() + vec2(10.0, 4.0));
    painter.rect(
        badge,
        3.0,
        Color32::WHITE,
        Stroke::new(1.0, color.gamma_multiply(0.6)),
        StrokeKind::Inside,
    );
    painter.galley(badge.min + vec2(5.0, 2.0), galley, color);
}

/// Height of the scale bar's baseline above the bottom of the view.
const SCALE_BAR_BASELINE: f32 = 22.0;
/// How far the scale bar's plate rises above its baseline.
const SCALE_BAR_PLATE_RISE: f32 = 30.0;
/// Height of the top of the scale bar's plate above the bottom of the view:
/// floating controls at the bottom left stay above it.
pub const SCALE_BAR_TOP: f32 = SCALE_BAR_BASELINE + SCALE_BAR_PLATE_RISE;

/// A four-part graphic scale at the bottom left of the view, formatted in the
/// active project display unit.
pub fn paint_scale_bar(
    painter: &Painter,
    view: ViewTransform,
    units: &crate::domain::geometry::UnitSettings,
) {
    let meters = scale_bar_length(view.scale);
    let length = meters * view.scale;
    if length < 20.0 {
        return;
    }
    let font = theme::regular(10.5);
    let fmt_val = |m: f64| -> String {
        let converted = units.length.convert_from_metres(m);
        if (converted - converted.round()).abs() < 1e-2 {
            format!("{:.0}", converted.round())
        } else {
            let s = format!("{converted:.1}");
            if units.length.uses_imperial() {
                s
            } else {
                s.replace('.', ",")
            }
        }
    };
    let mid_label = fmt_val(f64::from(meters) / 2.0);
    let end_label = format!("{} {}", fmt_val(f64::from(meters)), units.length.symbol());
    // The labels are centred on the ticks: the plate leaves the same room
    // past the "0" on the left and past the end label on the right.
    let half_zero = painter
        .layout_no_wrap("0".to_owned(), font.clone(), theme::TEXT_2)
        .size()
        .x
        / 2.0;
    let half_end = painter
        .layout_no_wrap(end_label.clone(), font.clone(), theme::TEXT_2)
        .size()
        .x
        / 2.0;
    const PAD: f32 = 10.0;
    let origin = Pos2::new(
        view.rect.left() + 12.0 + PAD + half_zero,
        view.rect.bottom() - SCALE_BAR_BASELINE,
    );
    let plate = Rect::from_min_max(
        Pos2::new(origin.x - half_zero - PAD, origin.y - SCALE_BAR_PLATE_RISE),
        Pos2::new(origin.x + length + half_end + PAD, origin.y + 10.0),
    );
    if !view.rect.contains_rect(plate) {
        return;
    }
    paint_floating_plate(painter, plate);
    let bar = Rect::from_min_size(Pos2::new(origin.x, origin.y - 5.0), vec2(length, 5.0));
    for part in 0..4 {
        let segment = Rect::from_min_size(
            Pos2::new(bar.left() + length * part as f32 / 4.0, bar.top()),
            vec2(length / 4.0, bar.height()),
        );
        painter.rect_filled(
            segment,
            0.0,
            if part % 2 == 0 {
                theme::WALL
            } else {
                theme::PANEL
            },
        );
    }
    painter.rect_stroke(bar, 0.0, Stroke::new(1.0, theme::WALL), StrokeKind::Middle);
    let label_y = bar.top() - 9.0;
    painter.text(
        Pos2::new(bar.left(), label_y),
        Align2::CENTER_CENTER,
        "0",
        font.clone(),
        theme::TEXT_2,
    );
    painter.text(
        Pos2::new(bar.center().x, label_y),
        Align2::CENTER_CENTER,
        mid_label,
        font.clone(),
        theme::TEXT_2,
    );
    painter.text(
        Pos2::new(bar.right(), label_y),
        Align2::CENTER_CENTER,
        end_label,
        font,
        theme::TEXT_2,
    );
}

/// A north arrow at the bottom right of the view.
pub fn paint_north_arrow(painter: &Painter, rect: Rect) {
    let center = Pos2::new(rect.right() - 38.0, rect.bottom() - 40.0);
    if !rect.contains(center - vec2(30.0, 50.0)) {
        return;
    }
    painter.circle(
        center,
        17.0,
        Color32::from_rgba_unmultiplied(255, 255, 255, 225),
        Stroke::new(1.0, theme::BORDER_STRONG),
    );
    let tip = center + vec2(0.0, -13.0);
    let tail = center + vec2(0.0, 11.0);
    let left = center + vec2(-6.5, 7.0);
    let right = center + vec2(6.5, 7.0);
    painter.add(Shape::convex_polygon(
        vec![tip, tail, left],
        theme::WALL,
        Stroke::NONE,
    ));
    painter.add(Shape::closed_line(
        vec![tip, right, tail],
        Stroke::new(1.0, theme::WALL),
    ));
    painter.text(
        center + vec2(0.0, -27.0),
        Align2::CENTER_CENTER,
        "N",
        theme::strong(12.0),
        theme::TEXT,
    );
}

/// The drawing crosshair that replaces the pointer while a drawing tool is
/// active, with a gap so the snap marker stays visible.
pub fn paint_crosshair(painter: &Painter, position: Pos2) {
    let stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(28, 43, 60, 210));
    let (gap, arm) = (5.0, 26.0);
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let direction = vec2(dx, dy);
        painter.line_segment(
            [position + direction * gap, position + direction * arm],
            stroke,
        );
    }
}

pub use crate::domain::snap::SnapKind;

/// Thin dashed guide line for extension, perpendicular and tangent snaps.
pub fn paint_snap_guide(painter: &Painter, from: Pos2, to: Pos2) {
    let delta = to - from;
    let total = delta.length();
    if total < 2.0 {
        return;
    }
    let dir = delta / total;
    let stroke = Stroke::new(1.1, theme::ACCENT.gamma_multiply(0.7));
    let dash = 6.0;
    let gap = 4.0;
    let mut cursor = 0.0;
    while cursor < total {
        let end = (cursor + dash).min(total);
        painter.line_segment([from + dir * cursor, from + dir * end], stroke);
        cursor += dash + gap;
    }
}

/// The marker of the point a click will use, using standard CAD glyphs for
/// each object snap kind (square for endpoint, triangle for midpoint, X for
/// intersection, circle for centre, right-angle for perpendicular, etc.).
pub fn paint_snap_marker(painter: &Painter, position: Pos2, kind: SnapKind) {
    let stroke = Stroke::new(1.8, theme::ACCENT);
    let fill = theme::ACCENT.gamma_multiply(0.15);
    match kind {
        SnapKind::Endpoint => {
            let square = Rect::from_center_size(position, vec2(11.0, 11.0));
            painter.rect_filled(square, 1.0, fill);
            painter.rect_stroke(square, 1.0, stroke, StrokeKind::Middle);
        }
        SnapKind::Midpoint => {
            let triangle = vec![
                position + vec2(0.0, -7.0),
                position + vec2(6.5, 5.0),
                position + vec2(-6.5, 5.0),
            ];
            painter.add(Shape::convex_polygon(triangle, fill, stroke));
        }
        SnapKind::Intersection => {
            let r = 6.0;
            painter.line_segment([position + vec2(-r, -r), position + vec2(r, r)], stroke);
            painter.line_segment([position + vec2(-r, r), position + vec2(r, -r)], stroke);
        }
        SnapKind::Center => {
            painter.circle(position, 6.5, fill, stroke);
            painter.circle_filled(position, 1.8, theme::ACCENT);
        }
        SnapKind::Quadrant => {
            let diamond = vec![
                position + vec2(0.0, -7.0),
                position + vec2(7.0, 0.0),
                position + vec2(0.0, 7.0),
                position + vec2(-7.0, 0.0),
            ];
            painter.add(Shape::convex_polygon(diamond, fill, stroke));
        }
        SnapKind::Perpendicular => {
            let base = position + vec2(-6.0, 6.0);
            painter.line_segment([base + vec2(0.0, -12.0), base], stroke);
            painter.line_segment([base, base + vec2(12.0, 0.0)], stroke);
            let corner = Rect::from_min_max(base + vec2(0.0, -6.0), base + vec2(6.0, 0.0));
            painter.rect_filled(corner, 0.0, fill);
            painter.rect_stroke(
                corner,
                0.0,
                Stroke::new(1.2, theme::ACCENT),
                StrokeKind::Middle,
            );
        }
        SnapKind::Tangent => {
            painter.circle(position, 5.5, fill, stroke);
            painter.line_segment(
                [position + vec2(-7.5, -5.5), position + vec2(7.5, -5.5)],
                stroke,
            );
        }
        SnapKind::Extension => {
            let r = 6.0;
            painter.line_segment([position + vec2(-r, 0.0), position + vec2(r, 0.0)], stroke);
            painter.line_segment([position + vec2(0.0, -r), position + vec2(0.0, r)], stroke);
        }
        SnapKind::Grid => {
            painter.circle(
                position,
                3.6,
                theme::ACCENT,
                Stroke::new(1.5, Color32::WHITE),
            );
        }
        SnapKind::Angle => {
            painter.circle_stroke(position, 5.5, stroke);
            painter.line_segment(
                [position + vec2(-8.0, 0.0), position + vec2(8.0, 0.0)],
                stroke,
            );
        }
        SnapKind::Face => {
            let diamond = vec![
                position + vec2(0.0, -6.5),
                position + vec2(6.5, 0.0),
                position + vec2(0.0, 6.5),
                position + vec2(-6.5, 0.0),
            ];
            painter.add(Shape::convex_polygon(diamond, fill, stroke));
        }
        SnapKind::Nearest => {
            // Classic CAD hourglass marker for "Nearest / On Wall".
            let r = 5.5;
            painter.line_segment([position + vec2(-r, -r), position + vec2(r, -r)], stroke);
            painter.line_segment([position + vec2(-r, r), position + vec2(r, r)], stroke);
            painter.line_segment([position + vec2(-r, -r), position + vec2(r, r)], stroke);
            painter.line_segment([position + vec2(r, -r), position + vec2(-r, r)], stroke);
        }
    }

    if !matches!(kind, SnapKind::Grid | SnapKind::Endpoint | SnapKind::Face) {
        let galley = painter.layout_no_wrap(
            crate::i18n::tr(kind.label()).to_owned(),
            theme::regular(11.0),
            theme::ACCENT_TEXT,
        );
        let badge = Rect::from_min_size(
            position + vec2(10.0, -22.0),
            galley.size() + vec2(10.0, 4.0),
        );
        painter.rect(
            badge,
            4.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 232),
            Stroke::new(1.0, theme::ACCENT_RING),
            StrokeKind::Inside,
        );
        painter.galley(badge.min + vec2(5.0, 2.0), galley, theme::ACCENT_TEXT);
    }
}

/// Floating CAD command badge showing what the user is typing directly on the
/// canvas (distance, angle, dimensions or coordinates) and how it parses.
pub fn paint_numeric_input_hud(
    painter: &Painter,
    canvas_rect: Rect,
    anchor: Option<Pos2>,
    typed: &str,
    summary: &str,
    valid: bool,
) {
    let input_galley =
        painter.layout_no_wrap(format!("{typed}│"), theme::strong(13.5), theme::TEXT);
    let hint_color = if valid {
        theme::ACCENT_TEXT
    } else {
        theme::WARNING
    };
    let hint_galley = painter.layout_no_wrap(summary.to_owned(), theme::regular(11.5), hint_color);
    let width = input_galley.size().x.max(hint_galley.size().x) + 20.0;
    let height = input_galley.size().y + hint_galley.size().y + 14.0;
    let preferred = anchor
        .map(|pos| pos + vec2(18.0, 20.0))
        .unwrap_or_else(|| Pos2::new(canvas_rect.left() + 20.0, canvas_rect.top() + 20.0));
    let min_x = preferred.x.clamp(
        canvas_rect.left() + 12.0,
        (canvas_rect.right() - width - 12.0).max(canvas_rect.left() + 12.0),
    );
    let min_y = preferred.y.clamp(
        canvas_rect.top() + 12.0,
        (canvas_rect.bottom() - height - 12.0).max(canvas_rect.top() + 12.0),
    );
    let badge = Rect::from_min_size(Pos2::new(min_x, min_y), vec2(width, height));
    paint_floating_plate(painter, badge);
    painter.rect_stroke(
        badge,
        8.0,
        Stroke::new(
            1.2,
            if valid {
                theme::ACCENT_RING
            } else {
                theme::WARNING
            },
        ),
        StrokeKind::Inside,
    );
    painter.galley(badge.min + vec2(10.0, 6.0), input_galley, theme::TEXT);
    painter.galley(badge.min + vec2(10.0, 6.0 + 18.0), hint_galley, hint_color);
}

/// Interactive CAD grip square drawn on editable vertices of the selection.
pub fn paint_vertex_grip(painter: &Painter, position: Pos2, active: bool) {
    let size = if active { 11.0 } else { 9.0 };
    let rect = Rect::from_center_size(position, vec2(size, size));
    let fill = if active {
        theme::ACCENT
    } else {
        Color32::WHITE
    };
    let stroke = if active {
        Stroke::new(1.8, Color32::WHITE)
    } else {
        Stroke::new(1.8, theme::ACCENT)
    };
    painter.rect_filled(rect, 1.5, fill);
    painter.rect_stroke(rect, 1.5, stroke, StrokeKind::Middle);
}

/// The mark of a constraint (∥, ⊥, H, V, =, T, ◎, ●, ↔ 1,20 m) at `position`;
/// stronger when it concerns the selection, and highlighted in red when conflicted.
/// Returns the painted badge rectangle so canvas interaction can hit-test clicks.
pub fn paint_constraint_badge(
    painter: &Painter,
    position: Pos2,
    text: &str,
    strong: bool,
    conflicted: bool,
) -> Rect {
    let color = if conflicted {
        theme::DANGER
    } else if strong {
        theme::ACCENT_TEXT
    } else {
        theme::MUTED
    };
    let fill = if conflicted {
        Color32::from_rgb(254, 242, 242)
    } else {
        Color32::WHITE
    };
    let border = if conflicted {
        theme::DANGER
    } else if strong {
        theme::ACCENT_RING
    } else {
        theme::BORDER_STRONG
    };
    let label = if conflicted {
        format!("! {text}")
    } else {
        text.to_owned()
    };
    let galley = painter.layout_no_wrap(label, theme::strong(11.0), color);
    let badge =
        Rect::from_center_size(position + vec2(0.0, -12.0), galley.size() + vec2(10.0, 4.0));
    painter.rect(
        badge,
        8.0,
        fill,
        Stroke::new(1.2, border),
        StrokeKind::Inside,
    );
    painter.galley(badge.min + vec2(5.0, 2.0), galley, color);
    badge
}

/// A dashed frame around a selected group, with its name on the top edge.
pub fn paint_group_frame(painter: &Painter, rect: Rect, name: &str) {
    let rect = rect.expand(6.0);
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.extend(Shape::dashed_line(
        &corners,
        Stroke::new(1.2, theme::ACCENT.gamma_multiply(0.8)),
        5.0,
        3.0,
    ));
    let galley = painter.layout_no_wrap(name.to_owned(), theme::regular(11.0), theme::ACCENT_TEXT);
    let badge = Rect::from_min_size(
        rect.left_top() + vec2(6.0, -galley.size().y - 6.0),
        galley.size() + vec2(10.0, 4.0),
    );
    painter.rect(
        badge,
        3.0,
        Color32::WHITE,
        Stroke::new(1.0, theme::ACCENT_RING),
        StrokeKind::Inside,
    );
    painter.galley(badge.min + vec2(5.0, 2.0), galley, theme::ACCENT_TEXT);
}

/// The selection box between `start` and `end`: a blue window with a solid
/// edge (whole elements inside) or, drawn right to left, a green crossing
/// box with a dashed edge (whatever it touches).
pub fn paint_selection_box(painter: &Painter, start: Pos2, end: Pos2, crossing: bool) {
    let rect = Rect::from_two_pos(start, end);
    let color = if crossing {
        theme::SUCCESS
    } else {
        theme::ACCENT
    };
    painter.rect_filled(rect, 0.0, color.gamma_multiply(0.10));
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    let stroke = Stroke::new(1.2, color);
    if crossing {
        painter.extend(Shape::dashed_line(&corners, stroke, 6.0, 4.0));
    } else {
        painter.add(Shape::line(corners.to_vec(), stroke));
    }
    let label = if crossing { "Cruzamento" } else { "Janela" };
    let galley = painter.layout_no_wrap(label.to_owned(), theme::regular(11.0), color);
    let anchor = end + vec2(10.0, 10.0);
    let badge = Rect::from_min_size(anchor, galley.size() + vec2(10.0, 4.0));
    painter.rect(
        badge,
        3.0,
        Color32::WHITE,
        Stroke::new(1.0, color.gamma_multiply(0.6)),
        StrokeKind::Inside,
    );
    painter.galley(badge.min + vec2(5.0, 2.0), galley, color);
}

/// Paints a live collaborator presence cursor (pointer arrow + name pill) on the plan.
pub fn paint_peer_cursor(painter: &Painter, position: Pos2, name: &str, rgb: [u8; 3]) {
    let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let tip = position;
    let arrow = vec![
        tip,
        tip + vec2(0.0, 15.0),
        tip + vec2(4.5, 11.5),
        tip + vec2(11.0, 11.0),
    ];
    painter.add(Shape::convex_polygon(
        arrow,
        color,
        Stroke::new(1.2, Color32::WHITE),
    ));
    let galley = painter.layout_no_wrap(name.to_owned(), theme::strong(10.5), Color32::WHITE);
    let pill = Rect::from_min_size(tip + vec2(12.0, 10.0), galley.size() + vec2(10.0, 4.0));
    painter.rect(
        pill,
        4.0,
        color,
        Stroke::new(1.0, Color32::WHITE),
        StrokeKind::Inside,
    );
    painter.galley(pill.min + vec2(5.0, 2.0), galley, Color32::WHITE);
}

/// Paints a checkout lock badge (`🔒 Owner`) above an element currently locked by a collaborator.
pub fn paint_element_lock_badge(painter: &Painter, position: Pos2, owner_name: &str, rgb: [u8; 3]) {
    let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let label = format!("🔒 {owner_name}");
    let galley = painter.layout_no_wrap(label, theme::strong(10.5), color);
    let badge =
        Rect::from_center_size(position + vec2(0.0, -24.0), galley.size() + vec2(10.0, 4.0));
    painter.rect(
        badge,
        6.0,
        Color32::from_rgba_unmultiplied(255, 255, 255, 238),
        Stroke::new(1.2, color),
        StrokeKind::Inside,
    );
    painter.galley(badge.min + vec2(5.0, 2.0), galley, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_bar_stays_between_readable_lengths() {
        for scale in [3.0, 8.0, 20.0, 60.0, 120.0, 240.0] {
            let pixels = scale_bar_length(scale) * scale;
            assert!(pixels <= 150.0, "{scale}: {pixels}");
            assert!(pixels >= 55.0, "{scale}: {pixels}");
        }
    }

    #[test]
    fn navigation_bar_sits_inside_the_view() {
        let view = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        assert!(view.contains_rect(navigation_rect(view)));
    }

    #[test]
    fn ruler_step_keeps_major_ticks_readable() {
        for scale in [3.0, 8.0, 20.0, 60.0, 120.0, 240.0] {
            let px = (ruler_step_meters(scale) as f32) * scale;
            assert!(px >= 56.0, "scale {scale}: {px}px");
        }
    }
}
