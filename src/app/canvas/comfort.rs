//! On-screen rendering of comfort & performance overlays (Section G):
//! - `#130` Solar shadows on the lot, sun direction ray and solar info badge.
//! - `#132` Per-room natural lighting and ventilation ratio pills.

use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, Vec2};

use crate::domain::{
    comfort::{
        daylight::daylight_ventilation_report,
        solar::{cardinal_direction, format_date_short, format_hour, solar_study_report},
    },
    model::Project,
    verdict::Light,
};

use super::ViewTransform;

/// Paints projected building shadows on the lot when `comfort.solar.show_shadows_on_plan`
/// is enabled (#130). Drawn after the terrain fill and before room fills/walls so the
/// floor plan stays crisp while shadows fall cleanly across the lot.
pub(super) fn paint_solar_shadows(painter: &Painter, view: ViewTransform, project: &Project) {
    if !project.comfort.solar.show_shadows_on_plan {
        return;
    }
    let report = solar_study_report(project);
    if !report.position.above_horizon || report.shadows.is_empty() {
        return;
    }

    // Prefer roof / room / mass shadows when present, falling back to wall shadows for
    // standalone walls, to minimise translucent overlap stripes in immediate-mode egui.
    let has_volume_shadows = report
        .shadows
        .iter()
        .any(|s| s.source_kind != "parede");

    let fill = Color32::from_rgba_unmultiplied(30, 48, 72, if has_volume_shadows { 52 } else { 44 });
    let edge = Stroke::new(0.8, Color32::from_rgba_unmultiplied(30, 48, 72, 95));

    for shadow in &report.shadows {
        if has_volume_shadows && shadow.source_kind == "parede" {
            // Still draw tall/freestanding walls whose height exceeds rooms or when there are no rooms.
            if !project.rooms.is_empty() {
                continue;
            }
        }
        if shadow.polygon.len() < 3 {
            continue;
        }
        let pts: Vec<Pos2> = shadow.polygon.iter().map(|&p| view.to_screen(p)).collect();
        painter.add(Shape::convex_polygon(pts, fill, edge));
    }
}

/// Paints a subtle sun-ray compass indicator and compact solar info badge in the
/// top-right corner of the canvas when shadows are shown on the plan (#130).
pub(super) fn paint_solar_badge(painter: &Painter, view: ViewTransform, project: &Project) {
    let settings = project.comfort.solar;
    if !settings.show_shadows_on_plan || !settings.show_sun_badge {
        return;
    }
    let report = solar_study_report(project);
    let pos = report.position;
    let date_s = format_date_short(pos.day, pos.month);
    let hour_s = format_hour(pos.hour_local);
    let label = if pos.above_horizon {
        let mut s = format!(
            "Sol · {date_s} {hour_s} · Alt {:.0}° · Az {:.0}° ({})",
            pos.altitude_deg,
            pos.azimuth_deg,
            cardinal_direction(pos.azimuth_deg),
        );
        if let Some(pct) = report.lot_shaded_pct {
            s.push_str(&format!(" · Lote {:.0}% sombra", pct));
        }
        s
    } else {
        format!("Sol · {date_s} {hour_s} · abaixo do horizonte")
    };

    let font = FontId::proportional(11.0);
    let text_color = Color32::from_rgb(44, 62, 80);
    let galley = painter.layout_no_wrap(label, font, text_color);
    let badge_w = galley.size().x + 36.0;
    let badge_h = 26.0;
    let badge_rect = Rect::from_min_size(
        Pos2::new(view.rect.right() - badge_w - 12.0, view.rect.top() + 10.0),
        Vec2::new(badge_w, badge_h),
    );

    painter.rect_filled(
        badge_rect,
        6.0,
        Color32::from_rgba_unmultiplied(255, 253, 245, 235),
    );
    painter.rect_stroke(
        badge_rect,
        6.0,
        Stroke::new(1.0, Color32::from_rgb(230, 159, 0)),
        egui::StrokeKind::Inside,
    );

    // Sun icon + directional ray arrow inside the badge.
    let sun_center = Pos2::new(badge_rect.left() + 14.0, badge_rect.center().y);
    if pos.above_horizon {
        painter.circle_filled(sun_center, 5.0, Color32::from_rgb(245, 158, 11));
        let dir = Vec2::new(
            report.shadow_dir_plan.x as f32,
            report.shadow_dir_plan.y as f32,
        );
        if dir.length() > 0.1 {
            let u = dir.normalized();
            let from = sun_center - u * 8.0;
            let to = sun_center + u * 8.5;
            painter.line_segment([from, to], Stroke::new(1.6, Color32::from_rgb(217, 119, 6)));
            let perp = Vec2::new(-u.y, u.x);
            painter.line_segment(
                [to, to - u * 3.5 + perp * 2.5],
                Stroke::new(1.5, Color32::from_rgb(217, 119, 6)),
            );
            painter.line_segment(
                [to, to - u * 3.5 - perp * 2.5],
                Stroke::new(1.5, Color32::from_rgb(217, 119, 6)),
            );
        }
    } else {
        painter.circle_stroke(sun_center, 4.5, Stroke::new(1.3, Color32::from_gray(120)));
    }

    painter.text(
        Pos2::new(badge_rect.left() + 28.0, badge_rect.center().y),
        Align2::LEFT_CENTER,
        galley.text(),
        FontId::proportional(11.0),
        text_color,
    );
}

/// Paints per-room natural lighting & ventilation ratio badges when enabled (#132).
pub(super) fn paint_daylight_ratios(
    painter: &Painter,
    view: ViewTransform,
    project: &Project,
    occupied: &mut Vec<Rect>,
) {
    if !project.comfort.daylight.show_ratios_on_plan || view.scale < 22.0 {
        return;
    }
    let report = daylight_ventilation_report(project);
    let font_size = (view.scale * 0.135).clamp(8.5, 11.0);
    for r in &report.rooms {
        let Some(room) = project.rooms.iter().find(|rm| rm.id == r.room_id) else {
            continue;
        };
        let Some((anchor, _, _)) = project.room_label_anchor(room) else {
            continue;
        };
        let (fg, bg, border) = match r.overall {
            Light::Green => (
                Color32::from_rgb(27, 94, 32),
                Color32::from_rgba_unmultiplied(236, 253, 245, 232),
                Color32::from_rgb(52, 168, 83),
            ),
            Light::Yellow => (
                Color32::from_rgb(180, 83, 9),
                Color32::from_rgba_unmultiplied(255, 251, 235, 232),
                Color32::from_rgb(230, 159, 0),
            ),
            Light::Red => (
                Color32::from_rgb(183, 28, 28),
                Color32::from_rgba_unmultiplied(254, 242, 242, 232),
                Color32::from_rgb(220, 38, 38),
            ),
        };
        let text = r.plan_badge_text();
        let galley = painter.layout_no_wrap(text, FontId::proportional(font_size), fg);
        let pill_size = galley.size() + Vec2::new(14.0, 5.0);
        let base_center = view.to_screen(anchor);
        // Place just below the room label (avoiding already occupied label boxes).
        let mut center = base_center + Vec2::new(0.0, 22.0);
        let mut rect = Rect::from_center_size(center, pill_size);
        if occupied.iter().any(|o| o.expand(2.0).intersects(rect)) {
            center = base_center + Vec2::new(0.0, 34.0);
            rect = Rect::from_center_size(center, pill_size);
        }
        painter.rect_filled(rect, 4.0, bg);
        painter.rect_stroke(rect, 4.0, Stroke::new(0.9, border), egui::StrokeKind::Inside);
        painter.circle_filled(
            Pos2::new(rect.left() + 5.5, rect.center().y),
            2.6,
            border,
        );
        painter.galley(
            Pos2::new(rect.left() + 10.5, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
        occupied.push(rect);
    }
}
