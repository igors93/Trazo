//! FPS-style Fly Mode (`FY`) navigation for walking inside rooms in 3D (T-35):
//! - `W`/`S`: move forward/backward
//! - `A`/`D`: strafe left/right
//! - `Q`/`E`: move down/up
//! - Mouse drag: look around (yaw + pitch)
//! - Mouse wheel: adjust movement speed (`0.5..=20.0 m/s`)
//! - `Shift`: 2.5× sprint multiplier

use eframe::egui::{self, Key};

use crate::domain::view3d::{Camera3D, Projection3D, Vec3};

/// Stateful Fly Mode controller.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FlyModeState {
    pub active: bool,
    /// Walking/flying speed in metres per second.
    pub speed_mps: f32,
}

impl Default for FlyModeState {
    fn default() -> Self {
        Self {
            active: false,
            speed_mps: 3.5,
        }
    }
}

/// Abstract keyboard/mouse input snapshot (testable headless without a window).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FlyInput {
    pub forward: f32,
    pub right: f32,
    pub up: f32,
    pub sprint: bool,
    pub look_dx: f32,
    pub look_dy: f32,
    pub wheel_y: f32,
    pub dt_secs: f32,
}

impl FlyModeState {
    pub(crate) fn toggle(&mut self, camera: &mut Camera3D) {
        self.active = !self.active;
        if self.active && matches!(camera.projection, Projection3D::Axonometric) {
            camera.projection = Projection3D::from_focal_mm(28.0);
        }
    }

    /// Reads WASD/QE + Shift + wheel from `egui::InputState` and advances `camera`.
    pub(crate) fn update_from_egui(
        &mut self,
        ctx: &egui::Context,
        camera: &mut Camera3D,
        look_delta: egui::Vec2,
        wheel_y: f32,
    ) -> bool {
        if !self.active {
            return false;
        }
        let input = ctx.input(|i| {
            let axis = |pos: Key, neg: Key| -> f32 {
                (if i.key_down(pos) { 1.0 } else { 0.0 })
                    - (if i.key_down(neg) { 1.0 } else { 0.0 })
            };
            FlyInput {
                forward: axis(Key::W, Key::S),
                right: axis(Key::D, Key::A),
                up: axis(Key::E, Key::Q),
                sprint: i.modifiers.shift,
                look_dx: look_delta.x,
                look_dy: look_delta.y,
                wheel_y,
                dt_secs: i.stable_dt.clamp(0.001, 0.1),
            }
        });
        self.step(camera, input)
    }

    /// Pure deterministic Fly Mode kinematics step; returns `true` when camera moved.
    pub(crate) fn step(&mut self, camera: &mut Camera3D, input: FlyInput) -> bool {
        if !self.active {
            return false;
        }
        let mut moved = false;

        // Scroll wheel adjusts fly speed smoothly.
        if input.wheel_y.abs() > 1e-4 {
            let factor = (input.wheel_y * 0.002).exp().clamp(0.7, 1.45);
            self.speed_mps = (self.speed_mps * factor).clamp(0.5, 20.0);
        }

        let offset = camera.target.sub(camera.eye);
        let look_dist = offset.length().max(1.0);
        let mut dir = offset.normalized();

        // Mouse look rotates yaw & pitch around the eye position.
        if input.look_dx.abs() > 1e-4 || input.look_dy.abs() > 1e-4 {
            let yaw = dir.y.atan2(dir.x) - input.look_dx * 0.0045;
            let horiz = dir.x.hypot(dir.y);
            let pitch = (dir.z.atan2(horiz) - input.look_dy * 0.0045).clamp(-1.45, 1.45);
            let (sp, cp) = pitch.sin_cos();
            let (sy, cy) = yaw.sin_cos();
            dir = Vec3::new(cp * cy, cp * sy, sp).normalized();
            moved = true;
        }

        // WASD / QE translation (safe fallback when looking straight along ±Z).
        let raw_right = dir.cross(Vec3::Z);
        let right = if raw_right.length() > 1e-3 {
            raw_right.normalized()
        } else {
            dir.cross(Vec3::Y).normalized()
        };
        let move_vec = dir
            .scale(input.forward)
            .add(right.scale(input.right))
            .add(Vec3::Z.scale(input.up));
        if move_vec.length() > 1e-4 {
            let speed = self.speed_mps * if input.sprint { 2.5 } else { 1.0 };
            let step = move_vec.normalized().scale(speed * input.dt_secs);
            camera.eye = camera.eye.add(step);
            moved = true;
        }

        if moved {
            camera.target = camera.eye.add(dir.scale(look_dist));
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fly_mode_moves_wasd_qe_and_adjusts_speed_with_wheel() {
        let mut cam = Camera3D {
            eye: Vec3::new(0.0, 0.0, 1.6),
            target: Vec3::new(0.0, 5.0, 1.6),
            ..Default::default()
        };
        let mut fly = FlyModeState::default();
        fly.toggle(&mut cam);
        assert!(fly.active);

        let moved = fly.step(
            &mut cam,
            FlyInput {
                forward: 1.0,
                right: 0.0,
                up: 0.0,
                sprint: false,
                look_dx: 0.0,
                look_dy: 0.0,
                wheel_y: 0.0,
                dt_secs: 0.5,
            },
        );
        assert!(moved);
        assert!((cam.eye.y - 1.75).abs() < 0.05);

        let old_speed = fly.speed_mps;
        let _ = fly.step(
            &mut cam,
            FlyInput {
                wheel_y: 120.0,
                dt_secs: 0.016,
                ..Default::default()
            },
        );
        assert!(fly.speed_mps > old_speed);
    }
}
