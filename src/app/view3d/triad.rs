//! Interactive 3D Axis Triad gizmo (T-35):
//! - Displays live X (red), Y (green) and Z (blue) orientation axes in the
//!   corner of the 3D viewport.
//! - Click any axis tip (`+X`, `-X`, `+Y`, `-Y`, `+Z`, `-Z`) or `ISO` center
//!   to snap the camera to that canonical architectural view.
//! - `Alt+Click` any axis to set the active 3D [`WorkPlane3D`] perpendicular
//!   to that axis (`±Z` → `XY`, `±Y` → `XZ`, `±X` → `YZ`).

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Stroke, Vec2};

use crate::app::theme;
use crate::domain::view3d::{Aabb3, Camera3D, Vec3, WorkPlane3D, WorkPlaneAxis};

/// Action emitted when the user interacts with the triad gizmo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TriadAction {
    SnapView(Vec3),
    SetWorkPlane(WorkPlaneAxis),
}

const AXES: [(&str, Vec3, Color32, WorkPlaneAxis); 6] = [
    (
        "+X",
        Vec3::new(1.0, 0.0, 0.0),
        Color32::from_rgb(208, 56, 48),
        WorkPlaneAxis::YZ,
    ),
    (
        "-X",
        Vec3::new(-1.0, 0.0, 0.0),
        Color32::from_rgb(160, 88, 84),
        WorkPlaneAxis::YZ,
    ),
    (
        "+Y",
        Vec3::new(0.0, 1.0, 0.0),
        Color32::from_rgb(38, 152, 86),
        WorkPlaneAxis::XZ,
    ),
    (
        "-Y",
        Vec3::new(0.0, -1.0, 0.0),
        Color32::from_rgb(86, 146, 108),
        WorkPlaneAxis::XZ,
    ),
    (
        "+Z",
        Vec3::new(0.0, 0.0, 1.0),
        Color32::from_rgb(33, 107, 214),
        WorkPlaneAxis::XY,
    ),
    (
        "-Z",
        Vec3::new(0.0, 0.0, -1.0),
        Color32::from_rgb(92, 128, 180),
        WorkPlaneAxis::XY,
    ),
];

/// Paints the interactive X/Y/Z axis triad in the top-right corner of `viewport`
/// and returns a [`TriadAction`] if an axis (or `Alt+axis`) was clicked.
pub(crate) fn paint_triad(
    ui: &mut egui::Ui,
    painter: &Painter,
    viewport: Rect,
    camera: &Camera3D,
) -> Option<TriadAction> {
    let size = 78.0f32;
    let center = Pos2::new(
        viewport.right() - size * 0.5 - 10.0,
        viewport.top() + size * 0.5 + 10.0,
    );
    let triad_rect = Rect::from_center_size(center, Vec2::splat(size));
    if !viewport.contains_rect(triad_rect) {
        return None;
    }

    painter.circle(
        center,
        size * 0.48,
        Color32::from_rgba_unmultiplied(250, 251, 252, 220),
        Stroke::new(1.0, theme::BORDER_STRONG),
    );

    // Camera basis vectors to project world axes into 2D gizmo space.
    let fwd = camera.target.sub(camera.eye).normalized();
    let up_ref = if fwd.cross(Vec3::Z).length() < 1e-3 {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let right = fwd.cross(up_ref).normalized();
    let up = right.cross(fwd).normalized();
    let arm = size * 0.34;

    let mut projected: Vec<(&str, Vec3, Color32, WorkPlaneAxis, Pos2, f32)> = AXES
        .iter()
        .map(|&(label, dir, col, wp)| {
            let sx = dir.dot(right);
            let sy = dir.dot(up);
            let depth = dir.dot(fwd);
            let tip = Pos2::new(center.x + sx * arm, center.y - sy * arm);
            (label, dir, col, wp, tip, depth)
        })
        .collect();
    // Draw far axes first, near axes on top.
    projected.sort_by(|a, b| b.5.total_cmp(&a.5));

    let resp = ui.interact(
        triad_rect,
        ui.make_persistent_id("trazo_3d_triad"),
        egui::Sense::click(),
    );
    let hover = resp.hover_pos();
    let alt = ui.input(|i| i.modifiers.alt);

    let mut action = None;
    for &(label, dir, col, wp, tip, depth) in &projected {
        let primary = label.starts_with('+');
        if primary {
            painter.line_segment([center, tip], Stroke::new(2.0, col));
        }
        let r = if primary { 8.5 } else { 6.0 };
        let is_hovered = hover.is_some_and(|p| p.distance(tip) <= r + 3.0);
        let fill = if is_hovered {
            theme::ACCENT
        } else if primary {
            col
        } else {
            Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 165)
        };
        painter.circle_filled(tip, r, fill);
        if primary || is_hovered {
            painter.text(
                tip,
                egui::Align2::CENTER_CENTER,
                label.trim_start_matches('+'),
                theme::strong(9.0),
                Color32::WHITE,
            );
        }
        if resp.clicked() && is_hovered && depth <= 1.0 {
            action = Some(if alt {
                TriadAction::SetWorkPlane(wp)
            } else {
                TriadAction::SnapView(dir)
            });
        }
    }

    // Center ISO dot.
    let iso_hover = hover.is_some_and(|p| p.distance(center) <= 7.0);
    painter.circle_filled(
        center,
        4.5,
        if iso_hover {
            theme::ACCENT
        } else {
            theme::TEXT_2
        },
    );
    if resp.clicked() && action.is_none() && iso_hover {
        action = Some(TriadAction::SnapView(
            Vec3::new(0.62, -0.62, 0.48).normalized(),
        ));
    }

    let _ = resp
        .on_hover_text("Clique num eixo para alinhar vista · Alt+clique define Plano de Trabalho");
    action
}

/// Applies a [`TriadAction`] to `camera` or `work_plane`.
pub(crate) fn apply_triad_action(
    action: TriadAction,
    camera: &mut Camera3D,
    work_plane: &mut WorkPlane3D,
    bounds: Aabb3,
) {
    match action {
        TriadAction::SnapView(axis_dir) => {
            let center = bounds.center();
            let dist = camera
                .eye
                .sub(camera.target)
                .length()
                .max(bounds.radius() * 2.2)
                .max(4.0);
            camera.target = center;
            camera.eye = center.add(axis_dir.normalized().scale(dist));
        }
        TriadAction::SetWorkPlane(axis) => {
            work_plane.axis = axis;
            work_plane.visible = true;
            let c = bounds.center();
            work_plane.offset_m = match axis {
                WorkPlaneAxis::XY => 0.0,
                WorkPlaneAxis::XZ => c.y,
                WorkPlaneAxis::YZ => c.x,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triad_snaps_camera_and_alt_click_sets_work_plane() {
        let bounds = Aabb3::new(Vec3::new(0.0, -6.0, 0.0), Vec3::new(8.0, 0.0, 3.0));
        let mut cam = Camera3D::fit_bounds(bounds, Default::default());
        let mut wp = WorkPlane3D::default();

        // Click +Z -> top view looking straight down.
        apply_triad_action(TriadAction::SnapView(Vec3::Z), &mut cam, &mut wp, bounds);
        assert!(cam.eye.z > bounds.max.z);
        assert!((cam.eye.x - bounds.center().x).abs() < 1e-3);

        // Alt+click +X -> YZ work plane.
        apply_triad_action(
            TriadAction::SetWorkPlane(WorkPlaneAxis::YZ),
            &mut cam,
            &mut wp,
            bounds,
        );
        assert_eq!(wp.axis, WorkPlaneAxis::YZ);
        assert!(wp.visible);
    }
}
