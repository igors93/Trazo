//! Smart 3D orbit (pivoting on the 3D point under the cursor or current
//! selection) and 3D Window/Crossing box selection (T-35).

use std::collections::HashMap;

use eframe::egui::{Pos2, Rect};

use crate::domain::element::Element;
use crate::domain::view3d::{Aabb3, Camera3D, Scene3D, SectionBox3D, Vec3};

/// Active 3D box-selection drag rectangle (`start -> end` in viewport screen coords).
#[derive(Clone, Copy, Debug)]
pub(crate) struct BoxSelect3D {
    pub start: Pos2,
    pub end: Pos2,
}

impl BoxSelect3D {
    /// Left-to-right = Window (fully contained); right-to-left = Crossing (touching).
    pub(crate) fn is_crossing(&self) -> bool {
        self.end.x < self.start.x
    }

    pub(crate) fn rect(&self) -> Rect {
        Rect::from_two_pos(self.start, self.end)
    }
}

/// Computes the smart orbit pivot:
/// 1. 3D surface hit directly under the pointer (via BVH ray cast), if any;
/// 2. Else bounding-box center of the currently selected element(s);
/// 3. Else current camera target.
pub(crate) fn resolve_orbit_pivot(
    scene: &Scene3D,
    camera: &Camera3D,
    viewport: Rect,
    pointer: Option<Pos2>,
    selected: &[Element],
    section_box: SectionBox3D,
) -> Vec3 {
    if let Some(pos) = pointer
        && viewport.contains(pos)
    {
        let ndc_x = ((pos.x - viewport.left()) / viewport.width().max(1.0)) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((pos.y - viewport.top()) / viewport.height().max(1.0)) * 2.0;
        let aspect = viewport.width() / viewport.height().max(1.0);
        let ray = camera.ray_for_ndc(ndc_x, ndc_y, aspect);
        if let Some(hit) = scene.pick_ray(ray, Some(section_box)) {
            return hit.point;
        }
    }
    if let Some(bounds) = selection_bounds_3d(scene, selected) {
        return bounds.center();
    }
    camera.target
}

/// Rotates vector `v` around unit axis `k` by `angle` radians (Rodrigues formula).
fn rotate_around_axis(v: Vec3, k: Vec3, angle: f32) -> Vec3 {
    let (s, c) = angle.sin_cos();
    let k_cross_v = k.cross(v);
    let k_dot_v = k.dot(v);
    v.scale(c)
        .add(k_cross_v.scale(s))
        .add(k.scale(k_dot_v * (1.0 - c)))
}

/// Rigidly orbits `camera` around an arbitrary 3D `pivot` (yaw around world Z,
/// pitch around camera's horizontal right axis, clamped to avoid gimbal flip).
pub(crate) fn orbit_around_pivot(camera: &mut Camera3D, pivot: Vec3, dx: f32, dy: f32) {
    let yaw_delta = -dx * 0.0075;
    let raw_pitch_delta = -dy * 0.0075;

    // 1. Yaw around world Z through `pivot`.
    let rel_eye = rotate_around_axis(camera.eye.sub(pivot), Vec3::Z, yaw_delta);
    let rel_tgt = rotate_around_axis(camera.target.sub(pivot), Vec3::Z, yaw_delta);

    // 2. Compute current view elevation and clamp pitch delta to [-1.46, 1.46] rad.
    // Fall back to `Vec3::Y` when viewing straight along ±Z so Top/Bottom views
    // never gimbal-lock (`Vec3::normalized()` would otherwise map zero to `Vec3::Z`).
    let fwd = rel_tgt.sub(rel_eye).normalized();
    let cur_pitch = fwd.z.atan2(fwd.x.hypot(fwd.y));
    let next_pitch = (cur_pitch + raw_pitch_delta).clamp(-1.46, 1.46);
    let pitch_delta = next_pitch - cur_pitch;
    let raw_right = fwd.cross(Vec3::Z);
    let right = if raw_right.length() > 1e-3 {
        raw_right.normalized()
    } else {
        fwd.cross(Vec3::Y).normalized()
    };

    let rel_eye = rotate_around_axis(rel_eye, right, pitch_delta);
    let rel_tgt = rotate_around_axis(rel_tgt, right, pitch_delta);

    camera.eye = pivot.add(rel_eye);
    camera.target = pivot.add(rel_tgt);
}

/// Computes the combined 3D AABB of `selected` elements inside `scene`.
pub(crate) fn selection_bounds_3d(scene: &Scene3D, selected: &[Element]) -> Option<Aabb3> {
    if selected.is_empty() {
        return None;
    }
    let mut bounds = Aabb3::EMPTY;
    for frag in scene.fragments.values() {
        if let Some(el) = frag.element
            && selected.contains(&el)
        {
            bounds.expand_aabb(frag.bounds);
        }
    }
    for meta in &scene.instance_meta {
        if let Some(el) = meta.element
            && selected.contains(&el)
        {
            bounds.expand_aabb(meta.bounds);
        }
    }
    bounds.is_valid().then_some(bounds)
}

fn clip_aabb_to_section_box(aabb: Aabb3, sb: SectionBox3D) -> Option<Aabb3> {
    if !aabb.is_valid() {
        return None;
    }
    if !sb.enabled {
        return Some(aabb);
    }
    let min = Vec3::new(
        aabb.min.x.max(sb.min.x),
        aabb.min.y.max(sb.min.y),
        aabb.min.z.max(sb.min.z),
    );
    let max = Vec3::new(
        aabb.max.x.min(sb.max.x),
        aabb.max.y.min(sb.max.y),
        aabb.max.z.min(sb.max.z),
    );
    (min.x <= max.x && min.y <= max.y && min.z <= max.z).then_some(Aabb3 { min, max })
}

/// Selects all elements in `scene` matching `box_sel` (Window = fully inside
/// projected screen rect; Crossing = screen bounding box intersects selection rect),
/// respecting the active `section_box` and grouping multi-fragment/instance elements
/// into a single combined AABB before testing Window containment.
pub(crate) fn elements_in_box_3d(
    scene: &Scene3D,
    camera: &Camera3D,
    viewport: Rect,
    box_sel: BoxSelect3D,
    section_box: SectionBox3D,
) -> Vec<Element> {
    let sel_rect = box_sel.rect();
    let crossing = box_sel.is_crossing();
    let w = viewport.width().max(1.0);
    let h = viewport.height().max(1.0);
    let vp = camera.view_proj(w / h);

    let project_clip = |clip: [f32; 4]| -> Pos2 {
        let inv = 1.0 / clip[3];
        let sx = viewport.left() + (clip[0] * inv * 0.5 + 0.5) * w;
        let sy = viewport.top() + (0.5 - clip[1] * inv * 0.5) * h;
        Pos2::new(sx, sy)
    };

    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    let project_aabb = |aabb: Aabb3| -> Option<Rect> {
        let corners = [
            Vec3::new(aabb.min.x, aabb.min.y, aabb.min.z),
            Vec3::new(aabb.max.x, aabb.min.y, aabb.min.z),
            Vec3::new(aabb.min.x, aabb.max.y, aabb.min.z),
            Vec3::new(aabb.max.x, aabb.max.y, aabb.min.z),
            Vec3::new(aabb.min.x, aabb.min.y, aabb.max.z),
            Vec3::new(aabb.max.x, aabb.min.y, aabb.max.z),
            Vec3::new(aabb.min.x, aabb.max.y, aabb.max.z),
            Vec3::new(aabb.max.x, aabb.max.y, aabb.max.z),
        ];
        let clips = corners.map(|c| vp.mul_vec4([c.x, c.y, c.z, 1.0]));

        if !crossing {
            // Window mode requires the entire element to lie in front of the
            // near plane and inside the clip depth range [0, w].
            let mut smin = Pos2::new(f32::INFINITY, f32::INFINITY);
            let mut smax = Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
            for clip in clips {
                if clip[3] <= 1e-4 || clip[2] < 0.0 || clip[2] > clip[3] {
                    return None;
                }
                let p = project_clip(clip);
                smin.x = smin.x.min(p.x);
                smin.y = smin.y.min(p.y);
                smax.x = smax.x.max(p.x);
                smax.y = smax.y.max(p.y);
            }
            return Some(Rect::from_min_max(smin, smax));
        }

        // Crossing mode: clip each AABB edge against the near (z >= 0) and far
        // (z <= w) clip planes so elements straddling the near plane project
        // accurately without behind-camera inversion.
        let mut smin = Pos2::new(f32::INFINITY, f32::INFINITY);
        let mut smax = Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut any = false;
        let lerp_clip = |a: [f32; 4], b: [f32; 4], t: f32| {
            [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
                a[3] + (b[3] - a[3]) * t,
            ]
        };
        for (ia, ib) in EDGES {
            let mut a = clips[ia];
            let mut b = clips[ib];
            // Clip against near plane: z >= 0.
            let da = a[2];
            let db = b[2];
            if da < 0.0 && db < 0.0 {
                continue;
            }
            if da < 0.0 {
                let t = da / (da - db);
                a = lerp_clip(a, b, t);
            } else if db < 0.0 {
                let t = da / (da - db);
                b = lerp_clip(a, b, t);
            }
            // Clip against far plane: w - z >= 0.
            let fa = a[3] - a[2];
            let fb = b[3] - b[2];
            if fa < 0.0 && fb < 0.0 {
                continue;
            }
            if fa < 0.0 {
                let t = fa / (fa - fb);
                a = lerp_clip(a, b, t);
            } else if fb < 0.0 {
                let t = fa / (fa - fb);
                b = lerp_clip(a, b, t);
            }
            for pt in [a, b] {
                if pt[3] <= 1e-4 {
                    continue;
                }
                any = true;
                let p = project_clip(pt);
                smin.x = smin.x.min(p.x);
                smin.y = smin.y.min(p.y);
                smax.x = smax.x.max(p.x);
                smax.y = smax.y.max(p.y);
            }
        }
        any.then(|| Rect::from_min_max(smin, smax))
    };

    let mut element_bounds: HashMap<Element, Aabb3> = HashMap::new();
    for frag in scene.fragments.values() {
        if let Some(el) = frag.element
            && let Some(clipped) = clip_aabb_to_section_box(frag.bounds, section_box)
        {
            element_bounds
                .entry(el)
                .and_modify(|b| b.expand_aabb(clipped))
                .or_insert(clipped);
        }
    }
    for meta in &scene.instance_meta {
        if let Some(el) = meta.element
            && let Some(clipped) = clip_aabb_to_section_box(meta.bounds, section_box)
        {
            element_bounds
                .entry(el)
                .and_modify(|b| b.expand_aabb(clipped))
                .or_insert(clipped);
        }
    }

    let mut picked = Vec::new();
    for (el, aabb) in element_bounds {
        let Some(srect) = project_aabb(aabb) else {
            continue;
        };
        let hit = if crossing {
            sel_rect.intersects(srect)
        } else {
            sel_rect.contains_rect(srect)
        };
        if hit {
            picked.push(el);
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{geometry::Point, model::Project, view3d::DisciplineFilter3D};

    #[test]
    fn smart_orbit_pivots_on_selection_and_box_select_distinguishes_window_vs_crossing() {
        let mut project = Project::default();
        let w1 = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let w2 = project
            .add_wall(Point::new(0.0, 5.0), Point::new(4.0, 5.0))
            .unwrap();
        let scene = Scene3D::build(&project, DisciplineFilter3D::All);
        let mut cam = Camera3D::fit_bounds(scene.bounds, Default::default());
        let vp = Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(800.0, 600.0));

        // Pivot resolves to selected wall's center when pointer misses.
        let pivot = resolve_orbit_pivot(
            &scene,
            &cam,
            vp,
            None,
            &[Element::Wall(w1)],
            SectionBox3D::default(),
        );
        assert!((pivot.x - 2.0).abs() < 0.25);

        // Full viewport window selects both walls on the fitted camera.
        let win = BoxSelect3D {
            start: Pos2::new(0.0, 0.0),
            end: Pos2::new(800.0, 600.0),
        };
        assert!(!win.is_crossing());
        let found = elements_in_box_3d(&scene, &cam, vp, win, SectionBox3D::default());
        assert!(found.contains(&Element::Wall(w1)));
        assert!(found.contains(&Element::Wall(w2)));

        // Right-to-left drag sets Crossing mode.
        let cross = BoxSelect3D {
            start: Pos2::new(600.0, 400.0),
            end: Pos2::new(200.0, 100.0),
        };
        assert!(cross.is_crossing());

        // Rigid-body orbit around `pivot` preserves eye-to-target distance.
        let before_eye = cam.eye;
        let before_dist = cam.eye.sub(cam.target).length();
        orbit_around_pivot(&mut cam, pivot, 30.0, -10.0);
        assert_ne!(cam.eye, before_eye);
        assert!((cam.eye.sub(cam.target).length() - before_dist).abs() < 1e-3);
    }

    #[test]
    fn orbit_and_camera_basis_do_not_gimbal_lock_in_top_and_bottom_views() {
        for z in [12.0_f32, -12.0_f32] {
            let origin = Vec3::new(0.0, 0.0, 0.0);
            let mut cam = Camera3D {
                eye: Vec3::new(0.0, 0.0, z),
                target: origin,
                ..Default::default()
            };
            let (_, right, up) = cam.basis();
            // Horizontal basis in Top/Bottom view must stay in the XY plane, never Vec3::Z.
            assert!(right.z.abs() < 1e-4, "right={right:?}");
            assert!(up.z.abs() < 1e-4, "up={up:?}");

            orbit_around_pivot(&mut cam, origin, 20.0, 15.0);
            assert!(
                cam.eye.x.hypot(cam.eye.y) > 0.5,
                "camera stayed gimbal-locked at z={z}: eye={:?}",
                cam.eye
            );
            assert!((cam.eye.length() - 12.0).abs() < 1e-2);
        }
    }

    #[test]
    fn box_select_respects_section_box_behind_camera_and_unified_element_bounds() {
        use crate::domain::view3d::{InstanceMeta3D, Projection3D};

        let mut scene = Scene3D::default();
        // Element 1: two widely separated instances belonging to the same Element.
        let shared = Element::Wall(99);
        let b1 = Aabb3::new(Vec3::new(-0.5, 5.0, 0.0), Vec3::new(0.5, 6.0, 1.0));
        scene.instance_meta.push(InstanceMeta3D {
            element: Some(shared),
            bounds: b1,
            center: b1.center(),
        });
        let b2 = Aabb3::new(Vec3::new(4.0, 5.0, 0.0), Vec3::new(5.0, 6.0, 1.0));
        scene.instance_meta.push(InstanceMeta3D {
            element: Some(shared),
            bounds: b2,
            center: b2.center(),
        });
        // Element 2: extends behind the camera at y = -2..4.
        let straddling = Element::Wall(100);
        let b3 = Aabb3::new(Vec3::new(-0.2, -2.0, 0.0), Vec3::new(0.2, 4.0, 1.0));
        scene.instance_meta.push(InstanceMeta3D {
            element: Some(straddling),
            bounds: b3,
            center: b3.center(),
        });
        // Element 3: entirely inside x = -0.5..0.5, y = 5..6, z = 0..1.
        let small = Element::Wall(101);
        let b4 = Aabb3::new(Vec3::new(-0.5, 5.0, 0.0), Vec3::new(0.5, 6.0, 1.0));
        scene.instance_meta.push(InstanceMeta3D {
            element: Some(small),
            bounds: b4,
            center: b4.center(),
        });

        let cam = Camera3D {
            eye: Vec3::new(0.0, 0.0, 0.5),
            target: Vec3::new(0.0, 6.0, 0.5),
            projection: Projection3D::default(),
            ..Default::default()
        };
        let vp = Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(800.0, 600.0));

        // Window covering center third only (contains x=-0.5..0.5 at y=5..6, NOT x=4..5).
        let center_win = BoxSelect3D {
            start: Pos2::new(260.0, 150.0),
            end: Pos2::new(540.0, 450.0),
        };
        let win_hits = elements_in_box_3d(&scene, &cam, vp, center_win, SectionBox3D::default());
        assert!(win_hits.contains(&small));
        assert!(
            !win_hits.contains(&shared),
            "multi-part element must not match Window when second part is outside rect"
        );
        assert!(
            !win_hits.contains(&straddling),
            "element extending behind camera must not match Window"
        );

        // Crossing mode over the same center region DOES pick `shared`.
        let center_cross = BoxSelect3D {
            start: Pos2::new(540.0, 450.0),
            end: Pos2::new(260.0, 150.0),
        };
        let cross_hits =
            elements_in_box_3d(&scene, &cam, vp, center_cross, SectionBox3D::default());
        assert!(cross_hits.contains(&shared));

        // Active section box excluding y >= 4 hides `small` from box selection.
        let sb = SectionBox3D {
            enabled: true,
            min: Vec3::new(-10.0, -10.0, -10.0),
            max: Vec3::new(10.0, 3.0, 10.0),
            sync_with_plan: false,
        };
        let sb_hits = elements_in_box_3d(&scene, &cam, vp, center_win, sb);
        assert!(!sb_hits.contains(&small));
    }
}
