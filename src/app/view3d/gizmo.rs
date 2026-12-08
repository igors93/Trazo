//! Direct 3D transform gizmos for interactive editing in the 3D viewport (4.1).
//!
//! Uses `Camera3D::project_to_ndc` and `Ray3::intersect_plane` to let the user
//! drag wall heights, opening sills/headers, roof ridge pitch, and fixture XY
//! positions directly inside the native 3D viewport with single-step undo.

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Response, Stroke, Vec2};

use crate::app::theme;
use crate::domain::element::Element;
use crate::domain::geometry::Point;
use crate::domain::model::{OpeningKind, Project};
use crate::domain::roof::{RoofSide, RoofStyle};
use crate::domain::view3d::{Camera3D, Ray3, Vec3};

/// Screen-space hit radius (pixels) around a 3D gizmo handle tip.
const HANDLE_HIT_RADIUS_PX: f32 = 13.0;

/// Kind of interactive 3D handle currently displayed or dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum GizmoHandleKind {
    WallHeight { wall_id: u64 },
    OpeningHeader { opening_id: u64 },
    OpeningSill { opening_id: u64 },
    RoofRidge { roof_id: u64 },
    RoofEave { roof_id: u64, outward: Point },
    FixtureMoveX { fixture_id: u64 },
    FixtureMoveY { fixture_id: u64 },
    FixtureMoveXY { fixture_id: u64 },
}

/// Snapshot of the initial numeric value at drag start so incremental drags
/// remain drift-free and snap cleanly to 0.05 m increments.
#[derive(Clone, Copy, Debug)]
pub(crate) enum GizmoOriginValue {
    Scalar(f64),
    OpeningSillHeader { sill: f64, head: f64 },
    Point2(Point),
}

#[derive(Clone, Debug)]
struct ActiveGizmoDrag {
    kind: GizmoHandleKind,
    plane_origin: Vec3,
    plane_normal: Vec3,
    start_hit: Vec3,
    orig_value: GizmoOriginValue,
    before_project: Box<Project>,
    changed: bool,
    live_label: String,
}

/// Persistent 3D gizmo interaction state owned by `View3DState`.
#[derive(Default)]
pub(crate) struct Gizmo3DState {
    active: Option<ActiveGizmoDrag>,
}

impl Gizmo3DState {
    pub(crate) fn is_dragging(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn cancel(&mut self) {
        self.active = None;
    }
}

/// Outcome returned from [`paint_and_handle_gizmos`] to `FloorPlanApp`.
pub(crate) struct GizmoFrameOutcome {
    /// True when the gizmo consumed pointer interaction (prevents box select / click pick).
    pub consumed: bool,
    /// Set when the project was mutated live during the drag (triggers scene refresh).
    pub mutated: bool,
    /// When drag finishes after a change: `(before_snapshot, status_message)`.
    pub committed: Option<(Project, String)>,
}

struct ProjectedHandle {
    kind: GizmoHandleKind,
    base_world: Vec3,
    tip_world: Vec3,
    base_screen: Pos2,
    tip_screen: Pos2,
    color: Color32,
    short_tag: &'static str,
    orig_value: GizmoOriginValue,
}

fn world_to_screen(camera: &Camera3D, rect: Rect, world: Vec3) -> Option<Pos2> {
    let aspect = rect.width() / rect.height().max(1.0);
    let ndc = camera.project_to_ndc(world, aspect)?;
    if ndc.z < -0.1 || ndc.z > 1.1 {
        return None;
    }
    let sx = rect.left() + (ndc.x * 0.5 + 0.5) * rect.width();
    let sy = rect.top() + (0.5 - ndc.y * 0.5) * rect.height();
    Some(Pos2::new(sx, sy))
}

fn screen_to_ray(camera: &Camera3D, rect: Rect, pos: Pos2) -> Ray3 {
    let ndc_x = ((pos.x - rect.left()) / rect.width().max(1.0)) * 2.0 - 1.0;
    let ndc_y = 1.0 - ((pos.y - rect.top()) / rect.height().max(1.0)) * 2.0;
    let aspect = rect.width() / rect.height().max(1.0);
    camera.ray_for_ndc(ndc_x, ndc_y, aspect)
}

/// Computes a vertical drag plane passing through `origin` facing the camera horizontally.
fn vertical_drag_plane(camera: &Camera3D, origin: Vec3) -> Vec3 {
    let to_cam = camera.eye.sub(origin);
    let horiz = Vec3::new(to_cam.x, to_cam.y, 0.0);
    if horiz.length() > 1e-3 {
        horiz.normalized()
    } else {
        Vec3::Y
    }
}

fn snap_05(v: f64) -> f64 {
    (v * 20.0).round() / 20.0
}

fn active_floor_base_z(project: &Project) -> f64 {
    project.active_floor().map(|f| f.elevation_m).unwrap_or(0.0)
}

fn roof_ridge_anchor(roof: &crate::domain::roof::Roof, base_z: f64) -> Vec3 {
    let mid_x = (roof.min.x + roof.max.x) * 0.5;
    let mid_y = (roof.min.y + roof.max.y) * 0.5;
    let p = match roof.style {
        RoofStyle::Gable | RoofStyle::Hip => Point::new(mid_x, mid_y),
        RoofStyle::MonoPitch => match roof.high_side {
            RoofSide::North => Point::new(mid_x, roof.min.y),
            RoofSide::South => Point::new(mid_x, roof.max.y),
            RoofSide::West => Point::new(roof.min.x, mid_y),
            RoofSide::East => Point::new(roof.max.x, mid_y),
        },
    };
    Vec3::from_plan(p, base_z + roof.high_m)
}

fn collect_handles(
    project: &Project,
    selection: Option<Element>,
    camera: &Camera3D,
    rect: Rect,
) -> Vec<ProjectedHandle> {
    let mut handles = Vec::new();
    let base_z = active_floor_base_z(project);
    let storey_h = project.wall_height.max(1.0);

    if let Some(el) = selection {
        match el {
            Element::Wall(wall_id) => {
                if let Some(wall) = project.walls.iter().find(|w| w.id == wall_id) {
                    let mid = wall.start.midpoint(wall.end);
                    let (h0, h1) = wall.heights(storey_h);
                    let top_h = (h0 + h1) * 0.5;
                    let base = Vec3::from_plan(mid, base_z + top_h);
                    let tip = Vec3::new(base.x, base.y, base.z + 0.65);
                    if let (Some(bs), Some(ts)) = (
                        world_to_screen(camera, rect, base),
                        world_to_screen(camera, rect, tip),
                    ) {
                        handles.push(ProjectedHandle {
                            kind: GizmoHandleKind::WallHeight { wall_id },
                            base_world: base,
                            tip_world: tip,
                            base_screen: bs,
                            tip_screen: ts,
                            color: Color32::from_rgb(56, 130, 246),
                            short_tag: "H",
                            orig_value: GizmoOriginValue::Scalar(top_h),
                        });
                    }
                }
            }
            Element::Opening(opening_id) => {
                if let Some(op) = project.openings.iter().find(|o| o.id == opening_id)
                    && let Some(wall) = project.walls.iter().find(|w| w.id == op.wall_id)
                {
                    let len = wall.length().max(0.01);
                    let dir = wall.end.minus(wall.start).scaled(1.0 / len);
                    let mid = wall
                        .start
                        .translated(dir.scaled((op.t * len).clamp(0.0, len)));
                    let (h0, h1) = wall.heights(storey_h);
                    let wall_top = h0 + (h1 - h0) * op.t.clamp(0.0, 1.0);
                    let sill = op.sill().max(0.0);
                    let op_h = op.height().unwrap_or(wall_top);
                    let head = (sill + op_h).min(wall_top);

                    // Top header/height handle.
                    let head_base = Vec3::from_plan(mid, base_z + head);
                    let head_tip = Vec3::new(head_base.x, head_base.y, head_base.z + 0.45);
                    if let (Some(bs), Some(ts)) = (
                        world_to_screen(camera, rect, head_base),
                        world_to_screen(camera, rect, head_tip),
                    ) {
                        handles.push(ProjectedHandle {
                            kind: GizmoHandleKind::OpeningHeader { opening_id },
                            base_world: head_base,
                            tip_world: head_tip,
                            base_screen: bs,
                            tip_screen: ts,
                            color: Color32::from_rgb(56, 130, 246),
                            short_tag: "Topo",
                            orig_value: GizmoOriginValue::OpeningSillHeader { sill, head },
                        });
                    }

                    // Bottom sill handle for windows & gaps.
                    if matches!(op.kind, OpeningKind::Window | OpeningKind::Gap) {
                        let sill_base = Vec3::from_plan(mid, base_z + sill);
                        let sill_tip = Vec3::new(sill_base.x, sill_base.y, sill_base.z - 0.40);
                        if let (Some(bs), Some(ts)) = (
                            world_to_screen(camera, rect, sill_base),
                            world_to_screen(camera, rect, sill_tip),
                        ) {
                            handles.push(ProjectedHandle {
                                kind: GizmoHandleKind::OpeningSill { opening_id },
                                base_world: sill_base,
                                tip_world: sill_tip,
                                base_screen: bs,
                                tip_screen: ts,
                                color: Color32::from_rgb(234, 152, 34),
                                short_tag: "Peit.",
                                orig_value: GizmoOriginValue::OpeningSillHeader { sill, head },
                            });
                        }
                    }
                }
            }
            Element::Fixture(fixture_id) => {
                if let Some(fix) = project.fixtures.iter().find(|f| f.id == fixture_id) {
                    let origin = Vec3::from_plan(fix.center, base_z + 0.45);
                    let axis_len = 0.75f32;
                    let tip_x = Vec3::new(origin.x + axis_len, origin.y, origin.z);
                    let tip_y = Vec3::new(origin.x, origin.y + axis_len, origin.z);
                    if let Some(os) = world_to_screen(camera, rect, origin) {
                        if let Some(tx) = world_to_screen(camera, rect, tip_x) {
                            handles.push(ProjectedHandle {
                                kind: GizmoHandleKind::FixtureMoveX { fixture_id },
                                base_world: origin,
                                tip_world: tip_x,
                                base_screen: os,
                                tip_screen: tx,
                                color: Color32::from_rgb(220, 62, 62),
                                short_tag: "X",
                                orig_value: GizmoOriginValue::Point2(fix.center),
                            });
                        }
                        if let Some(ty) = world_to_screen(camera, rect, tip_y) {
                            handles.push(ProjectedHandle {
                                kind: GizmoHandleKind::FixtureMoveY { fixture_id },
                                base_world: origin,
                                tip_world: tip_y,
                                base_screen: os,
                                tip_screen: ty,
                                color: Color32::from_rgb(46, 174, 88),
                                short_tag: "Y",
                                orig_value: GizmoOriginValue::Point2(fix.center),
                            });
                        }
                        handles.push(ProjectedHandle {
                            kind: GizmoHandleKind::FixtureMoveXY { fixture_id },
                            base_world: origin,
                            tip_world: origin,
                            base_screen: os,
                            tip_screen: os,
                            color: Color32::from_rgb(236, 180, 44),
                            short_tag: "XY",
                            orig_value: GizmoOriginValue::Point2(fix.center),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    // Always expose ridge pitch handles on active-floor roofs so roof slope can
    // be adjusted directly in 3D without needing a separate Roof Element variant.
    for roof in &project.structure.roofs {
        let base = roof_ridge_anchor(roof, base_z);
        let tip = Vec3::new(base.x, base.y, base.z + 0.65);
        if let (Some(bs), Some(ts)) = (
            world_to_screen(camera, rect, base),
            world_to_screen(camera, rect, tip),
        ) {
            handles.push(ProjectedHandle {
                kind: GizmoHandleKind::RoofRidge { roof_id: roof.id },
                base_world: base,
                tip_world: tip,
                base_screen: bs,
                tip_screen: ts,
                color: Color32::from_rgb(198, 92, 52),
                short_tag: "Cum.",
                orig_value: GizmoOriginValue::Scalar(roof.high_m),
            });
        }
        // Low-side eave overhang handle (4.3).
        let low_side = roof.high_side.opposite();
        let mid_x = (roof.min.x + roof.max.x) * 0.5;
        let mid_y = (roof.min.y + roof.max.y) * 0.5;
        let (eave_pt, outward) = match low_side {
            RoofSide::North => (
                Point::new(mid_x, roof.min.y - roof.overhang_m),
                Point::new(0.0, -1.0),
            ),
            RoofSide::South => (
                Point::new(mid_x, roof.max.y + roof.overhang_m),
                Point::new(0.0, 1.0),
            ),
            RoofSide::West => (
                Point::new(roof.min.x - roof.overhang_m, mid_y),
                Point::new(-1.0, 0.0),
            ),
            RoofSide::East => (
                Point::new(roof.max.x + roof.overhang_m, mid_y),
                Point::new(1.0, 0.0),
            ),
        };
        let eave_base = Vec3::from_plan(eave_pt, base_z + roof.low_m);
        let eave_tip = Vec3::from_plan(
            eave_pt.translated(outward.scaled(0.55)),
            base_z + roof.low_m,
        );
        if let (Some(bs), Some(ts)) = (
            world_to_screen(camera, rect, eave_base),
            world_to_screen(camera, rect, eave_tip),
        ) {
            handles.push(ProjectedHandle {
                kind: GizmoHandleKind::RoofEave {
                    roof_id: roof.id,
                    outward,
                },
                base_world: eave_base,
                tip_world: eave_tip,
                base_screen: bs,
                tip_screen: ts,
                color: Color32::from_rgb(218, 134, 42),
                short_tag: "Beir.",
                orig_value: GizmoOriginValue::Scalar(roof.overhang_m),
            });
        }
    }

    handles
}

/// Applies a single 3D gizmo drag delta to `project`, returning a formatted live
/// status readout when a valid update occurred.
pub(crate) fn apply_gizmo_drag(
    project: &mut Project,
    kind: GizmoHandleKind,
    start_hit: Vec3,
    current_hit: Vec3,
    orig_value: GizmoOriginValue,
) -> Option<String> {
    let delta = current_hit.sub(start_hit);
    let storey_h = project.wall_height.max(1.0);
    match (kind, orig_value) {
        (GizmoHandleKind::WallHeight { wall_id }, GizmoOriginValue::Scalar(orig_h)) => {
            let wall = project.walls.iter_mut().find(|w| w.id == wall_id)?;
            let new_h = snap_05((orig_h + f64::from(delta.z)).clamp(0.40, 12.0));
            wall.height_m = Some(new_h);
            if wall.height_end_m.is_some() {
                wall.height_end_m = Some(new_h);
            }
            Some(format!("Altura da parede: {:.2} m", new_h).replace('.', ","))
        }
        (
            GizmoHandleKind::OpeningHeader { opening_id },
            GizmoOriginValue::OpeningSillHeader { sill, head },
        ) => {
            let wall_id = project
                .openings
                .iter()
                .find(|o| o.id == opening_id)?
                .wall_id;
            let wall_top = project
                .walls
                .iter()
                .find(|w| w.id == wall_id)
                .map(|w| {
                    let (h0, h1) = w.heights(storey_h);
                    h0.max(h1)
                })
                .unwrap_or(storey_h);
            let op = project.openings.iter_mut().find(|o| o.id == opening_id)?;
            let new_head = snap_05((head + f64::from(delta.z)).clamp(sill + 0.40, wall_top));
            let new_h = (new_head - sill).max(0.40);
            op.height = Some(new_h);
            Some(
                format!(
                    "Altura da abertura: {:.2} m (topo {:.2} m)",
                    new_h, new_head
                )
                .replace('.', ","),
            )
        }
        (
            GizmoHandleKind::OpeningSill { opening_id },
            GizmoOriginValue::OpeningSillHeader { sill, head },
        ) => {
            let op = project.openings.iter_mut().find(|o| o.id == opening_id)?;
            let new_sill = snap_05((sill + f64::from(delta.z)).clamp(0.0, (head - 0.40).max(0.0)));
            let new_h = (head - new_sill).max(0.40);
            op.sill = Some(new_sill);
            op.height = Some(new_h);
            Some(format!("Peitoril: {:.2} m (altura {:.2} m)", new_sill, new_h).replace('.', ","))
        }
        (GizmoHandleKind::RoofRidge { roof_id }, GizmoOriginValue::Scalar(orig_high)) => {
            let roof = project
                .structure
                .roofs
                .iter_mut()
                .find(|r| r.id == roof_id)?;
            let min_high = roof.low_m + 0.15;
            let new_high = snap_05((orig_high + f64::from(delta.z)).clamp(min_high, 15.0));
            roof.high_m = new_high;
            let span = (roof.max.x - roof.min.x)
                .min(roof.max.y - roof.min.y)
                .max(0.5);
            let half_run = if roof.style == RoofStyle::MonoPitch {
                span
            } else {
                span * 0.5
            };
            let slope_pct = ((new_high - roof.low_m) / half_run) * 100.0;
            Some(
                format!(
                    "Cumeeira: {:.2} m · Inclinação: {:.0}%",
                    new_high, slope_pct
                )
                .replace('.', ","),
            )
        }
        (
            GizmoHandleKind::RoofEave { roof_id, outward },
            GizmoOriginValue::Scalar(orig_overhang),
        ) => {
            let roof = project
                .structure
                .roofs
                .iter_mut()
                .find(|r| r.id == roof_id)?;
            // Project 3D horizontal drag delta onto plan outward direction (`3D +Y == plan -Y`).
            let proj = f64::from(delta.x) * outward.x - f64::from(delta.y) * outward.y;
            let next = snap_05((orig_overhang + proj).clamp(0.0, 1.5));
            roof.overhang_m = next;
            Some(format!("Beiral do telhado: {:.2} m", next).replace('.', ","))
        }
        (GizmoHandleKind::FixtureMoveX { fixture_id }, GizmoOriginValue::Point2(orig)) => {
            let fix = project.fixtures.iter_mut().find(|f| f.id == fixture_id)?;
            let nx = snap_05(orig.x + f64::from(delta.x));
            fix.center = Point::new(nx, orig.y);
            Some(format!("Mobiliário ΔX = {:+.2} m", nx - orig.x).replace('.', ","))
        }
        (GizmoHandleKind::FixtureMoveY { fixture_id }, GizmoOriginValue::Point2(orig)) => {
            let fix = project.fixtures.iter_mut().find(|f| f.id == fixture_id)?;
            // 3D +Y corresponds to plan -Y (`Vec3::from_plan(p, z) = (p.x, -p.y, z)`).
            let ny = snap_05(orig.y - f64::from(delta.y));
            fix.center = Point::new(orig.x, ny);
            Some(format!("Mobiliário ΔY = {:+.2} m", -(ny - orig.y)).replace('.', ","))
        }
        (GizmoHandleKind::FixtureMoveXY { fixture_id }, GizmoOriginValue::Point2(orig)) => {
            let fix = project.fixtures.iter_mut().find(|f| f.id == fixture_id)?;
            let nx = snap_05(orig.x + f64::from(delta.x));
            let ny = snap_05(orig.y - f64::from(delta.y));
            fix.center = Point::new(nx, ny);
            Some(format!("Mobiliário ({:.2} m, {:.2} m)", nx, -ny).replace('.', ","))
        }
        _ => None,
    }
}

/// Returns `true` if `pos` is within the hit radius of any active 3D gizmo handle.
pub(crate) fn hits_any_handle(
    project: &Project,
    selection: Option<Element>,
    camera: &Camera3D,
    rect: Rect,
    pos: Pos2,
) -> bool {
    collect_handles(project, selection, camera, rect)
        .iter()
        .any(|h| pos.distance(h.tip_screen) <= HANDLE_HIT_RADIUS_PX)
}

/// Paints active 3D gizmos on top of the 3D viewport and handles drag interaction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_and_handle_gizmos(
    state: &mut Gizmo3DState,
    project: &mut Project,
    selection: Option<Element>,
    camera: &Camera3D,
    rect: Rect,
    response: &Response,
    painter: &Painter,
    enabled: bool,
) -> GizmoFrameOutcome {
    if !enabled {
        state.cancel();
        return GizmoFrameOutcome {
            consumed: false,
            mutated: false,
            committed: None,
        };
    }

    let handles = collect_handles(project, selection, camera, rect);
    let pointer = response
        .interact_pointer_pos()
        .or_else(|| response.hover_pos());

    // Find closest hovered handle.
    let hovered_idx = pointer.and_then(|pos| {
        handles
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let d = pos.distance(h.tip_screen);
                (d <= HANDLE_HIT_RADIUS_PX).then_some((i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });

    let mut consumed = false;
    let mut mutated = false;
    let mut committed: Option<(Project, String)> = None;

    // Start gizmo drag when primary drag begins on a handle.
    if state.active.is_none()
        && response.drag_started_by(egui::PointerButton::Primary)
        && let (Some(idx), Some(pos)) = (hovered_idx, pointer)
    {
        let h = &handles[idx];
        let (plane_origin, plane_normal) = match h.kind {
            GizmoHandleKind::FixtureMoveX { .. }
            | GizmoHandleKind::FixtureMoveY { .. }
            | GizmoHandleKind::FixtureMoveXY { .. }
            | GizmoHandleKind::RoofEave { .. } => (h.base_world, Vec3::Z),
            _ => (h.tip_world, vertical_drag_plane(camera, h.tip_world)),
        };
        let ray = screen_to_ray(camera, rect, pos);
        if let Some(hit) = ray.intersect_plane(plane_origin, plane_normal) {
            state.active = Some(ActiveGizmoDrag {
                kind: h.kind,
                plane_origin,
                plane_normal,
                start_hit: hit,
                orig_value: h.orig_value,
                before_project: Box::new(project.clone()),
                changed: false,
                live_label: String::new(),
            });
            consumed = true;
        }
    }

    // Continue active drag.
    if let Some(active) = state.active.as_mut() {
        consumed = true;
        if response.dragged_by(egui::PointerButton::Primary)
            && let Some(pos) = pointer
        {
            let ray = screen_to_ray(camera, rect, pos);
            if let Some(hit) = ray.intersect_plane(active.plane_origin, active.plane_normal)
                && let Some(label) = apply_gizmo_drag(
                    project,
                    active.kind,
                    active.start_hit,
                    hit,
                    active.orig_value,
                )
            {
                active.changed = true;
                active.live_label = label;
                mutated = true;
            }
        } else if response.drag_stopped_by(egui::PointerButton::Primary)
            || !response.dragged_by(egui::PointerButton::Primary)
        {
            if let Some(done) = state.active.take()
                && done.changed
            {
                committed = Some((*done.before_project, done.live_label));
            }
        }
    } else if hovered_idx.is_some() && response.clicked_by(egui::PointerButton::Primary) {
        consumed = true;
    }

    // Paint all gizmo handles with crisp CAD styling.
    let active_kind = state.active.as_ref().map(|a| a.kind);
    for (i, h) in handles.iter().enumerate() {
        let highlighted = active_kind == Some(h.kind) || hovered_idx == Some(i);
        let stroke_w = if highlighted { 3.0 } else { 2.0 };
        let radius = if highlighted { 8.0 } else { 6.0 };

        if h.base_screen.distance(h.tip_screen) >= 3.0 {
            painter.line_segment(
                [h.base_screen, h.tip_screen],
                Stroke::new(
                    stroke_w + 1.5,
                    Color32::from_rgba_unmultiplied(18, 22, 28, 175),
                ),
            );
            painter.line_segment(
                [h.base_screen, h.tip_screen],
                Stroke::new(stroke_w, h.color),
            );
        }
        painter.circle_filled(h.tip_screen, radius, h.color);
        painter.circle_stroke(h.tip_screen, radius, Stroke::new(1.5, Color32::WHITE));
        painter.text(
            h.tip_screen + Vec2::new(radius + 4.0, -4.0),
            egui::Align2::LEFT_CENTER,
            h.short_tag,
            theme::strong(10.5),
            if highlighted { Color32::WHITE } else { h.color },
        );
    }

    // Live floating readout pill during active 3D drag.
    if let Some(active) = &state.active
        && !active.live_label.is_empty()
        && let Some(pos) = pointer
    {
        let pill_pos = pos + Vec2::new(14.0, -26.0);
        let galley = painter.layout_no_wrap(
            active.live_label.clone(),
            theme::strong(11.5),
            Color32::WHITE,
        );
        let pill_rect = Rect::from_min_size(pill_pos, galley.size() + Vec2::new(14.0, 8.0));
        painter.rect_filled(
            pill_rect,
            4.0,
            Color32::from_rgba_unmultiplied(20, 30, 46, 225),
        );
        painter.rect_stroke(
            pill_rect,
            4.0,
            Stroke::new(1.0, Color32::from_rgb(80, 150, 250)),
            egui::StrokeKind::Inside,
        );
        painter.galley(pill_pos + Vec2::new(7.0, 4.0), galley, Color32::WHITE);
    }

    GizmoFrameOutcome {
        consumed,
        mutated,
        committed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixtures::FixtureKind;
    use crate::domain::roof::{Roof, RoofSide};

    #[test]
    fn gizmo_drag_updates_wall_height_opening_sill_header_roof_pitch_and_fixture_xy() {
        let mut project = Project::default();
        let wall_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(5.0, 0.0))
            .unwrap();
        let win_id = project
            .add_opening_sized(wall_id, OpeningKind::Window, 0.5, Some(1.2))
            .unwrap();
        let fix_id = project
            .add_fixture(FixtureKind::Sofa, Point::new(2.0, 2.0), 2.0, 0.9, 0)
            .unwrap();
        let mut roof = Roof::new(
            Point::new(0.0, 0.0),
            Point::new(5.0, 4.0),
            RoofSide::North,
            4.0,
            2.8,
        );
        roof.id = 99;
        project.structure.roofs.push(roof);

        // 1. Wall height drag (+0.60 m).
        let msg = apply_gizmo_drag(
            &mut project,
            GizmoHandleKind::WallHeight { wall_id },
            Vec3::new(2.5, 0.0, 2.8),
            Vec3::new(2.5, 0.0, 3.4),
            GizmoOriginValue::Scalar(2.8),
        )
        .unwrap();
        assert!(msg.contains("3,40"));
        assert_eq!(project.walls[0].height_m, Some(3.4));

        // 2. Opening sill drag (-0.20 m from 1.10 m -> 0.90 m, keeping header 2.10 m -> height 1.20 m).
        let msg_sill = apply_gizmo_drag(
            &mut project,
            GizmoHandleKind::OpeningSill { opening_id: win_id },
            Vec3::new(2.5, 0.0, 1.1),
            Vec3::new(2.5, 0.0, 0.9),
            GizmoOriginValue::OpeningSillHeader {
                sill: 1.1,
                head: 2.1,
            },
        )
        .unwrap();
        assert!(msg_sill.contains("0,90"));
        assert_eq!(project.openings[0].sill, Some(0.9));
        assert!((project.openings[0].height.unwrap() - 1.2).abs() < 1e-6);

        // 3. Opening header drag (+0.30 m from 2.10 m -> 2.40 m).
        apply_gizmo_drag(
            &mut project,
            GizmoHandleKind::OpeningHeader { opening_id: win_id },
            Vec3::new(2.5, 0.0, 2.1),
            Vec3::new(2.5, 0.0, 2.4),
            GizmoOriginValue::OpeningSillHeader {
                sill: 0.9,
                head: 2.1,
            },
        )
        .unwrap();
        assert!((project.openings[0].height.unwrap() - 1.5).abs() < 1e-6);

        // 4. Roof ridge pitch drag (+0.50 m -> high_m = 4.50 m).
        let msg_roof = apply_gizmo_drag(
            &mut project,
            GizmoHandleKind::RoofRidge { roof_id: 99 },
            Vec3::new(2.5, 0.0, 4.0),
            Vec3::new(2.5, 0.0, 4.5),
            GizmoOriginValue::Scalar(4.0),
        )
        .unwrap();
        assert!(msg_roof.contains("4,50"));
        assert!((project.structure.roofs[0].high_m - 4.5).abs() < 1e-6);

        // 5. Fixture XY drag (+0.50 m in X, +0.40 m in 3D +Y -> -0.40 m in plan Y).
        apply_gizmo_drag(
            &mut project,
            GizmoHandleKind::FixtureMoveXY { fixture_id: fix_id },
            Vec3::new(2.0, -2.0, 0.45),
            Vec3::new(2.5, -1.6, 0.45),
            GizmoOriginValue::Point2(Point::new(2.0, 2.0)),
        )
        .unwrap();
        let moved = project.fixtures.iter().find(|f| f.id == fix_id).unwrap();
        assert!((moved.center.x - 2.5).abs() < 1e-6);
        assert!((moved.center.y - 1.6).abs() < 1e-6);
    }
}
