//! Optional 3Dconnexion SpaceMouse 6-DOF HID controller support (T-35).
//!
//! Reads non-blocking 6-DOF HID packets via `hidapi` (`windows-native`, zero
//! `unsafe`) when a 3Dconnexion device (Logitech VID `0x046D` or 3Dconnexion
//! VID `0x256F`) is attached on Windows, and compiles cleanly as a safe no-op
//! on Linux/macOS or when no SpaceMouse is connected.

use crate::domain::view3d::{Camera3D, Vec3};

/// 3Dconnexion / Logitech USB Vendor IDs.
#[cfg(windows)]
const SPACEMOUSE_VIDS: [u16; 2] = [0x256F, 0x046D];

/// Normalized 6-DOF motion sample (`-1.0..=1.0` per axis).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SpaceMouseSample {
    pub tx: f32,
    pub ty: f32,
    pub tz: f32,
    pub rx: f32,
    pub ry: f32,
    pub rz: f32,
}

impl SpaceMouseSample {
    pub(crate) fn is_active(&self) -> bool {
        self.tx.abs() > 0.01
            || self.ty.abs() > 0.01
            || self.tz.abs() > 0.01
            || self.rx.abs() > 0.01
            || self.ry.abs() > 0.01
            || self.rz.abs() > 0.01
    }
}

/// Parses a standard 3Dconnexion HID packet into a normalized [`SpaceMouseSample`].
/// Supports both split 7-byte reports (`id=1` translation, `id=2` rotation) and
/// combined 13-byte reports (`id=1` carrying all 6 axes as little-endian `i16`).
#[cfg(any(windows, test))]
pub(crate) fn parse_hid_report(packet: &[u8]) -> Option<SpaceMouseSample> {
    if packet.len() < 7 {
        return None;
    }
    let norm = |lo: u8, hi: u8| -> f32 {
        let raw = i16::from_le_bytes([lo, hi]);
        let scaled = (f32::from(raw) / 350.0).clamp(-1.0, 1.0);
        if scaled.abs() < 0.04 { 0.0 } else { scaled }
    };
    match packet[0] {
        1 if packet.len() >= 13 => Some(SpaceMouseSample {
            tx: norm(packet[1], packet[2]),
            ty: norm(packet[3], packet[4]),
            tz: norm(packet[5], packet[6]),
            rx: norm(packet[7], packet[8]),
            ry: norm(packet[9], packet[10]),
            rz: norm(packet[11], packet[12]),
        }),
        1 => Some(SpaceMouseSample {
            tx: norm(packet[1], packet[2]),
            ty: norm(packet[3], packet[4]),
            tz: norm(packet[5], packet[6]),
            ..Default::default()
        }),
        2 => Some(SpaceMouseSample {
            rx: norm(packet[1], packet[2]),
            ry: norm(packet[3], packet[4]),
            rz: norm(packet[5], packet[6]),
            ..Default::default()
        }),
        _ => None,
    }
}

/// Applies a 6-DOF SpaceMouse sample smoothly to a 3D [`Camera3D`].
pub(crate) fn apply_spacemouse(camera: &mut Camera3D, sample: SpaceMouseSample, dt_secs: f32) {
    if !sample.is_active() {
        return;
    }
    let dt = dt_secs.clamp(0.001, 0.1);
    let offset = camera.eye.sub(camera.target);
    let dist = offset.length().max(1.0);
    let fwd = camera.target.sub(camera.eye).normalized();
    let right = fwd.cross(Vec3::Z).normalized();
    let up = right.cross(fwd).normalized();

    let move_speed = dist * 0.65 * dt;
    let shift = right
        .scale(sample.tx * move_speed)
        .add(fwd.scale(-sample.ty * move_speed))
        .add(up.scale(-sample.tz * move_speed));
    camera.eye = camera.eye.add(shift);
    camera.target = camera.target.add(shift);

    // Rotation around camera target.
    if sample.rz.abs() > 0.01 || sample.rx.abs() > 0.01 {
        super::orbit::orbit_around_pivot(
            camera,
            camera.target,
            sample.rz * 180.0 * dt,
            sample.rx * 180.0 * dt,
        );
    }
}

/// Optional live SpaceMouse HID handle (non-blocking).
#[derive(Default)]
pub(crate) struct SpaceMouseHandle {
    #[cfg(windows)]
    device: Option<hidapi::HidDevice>,
    #[cfg(windows)]
    probed: bool,
    connected_name: Option<String>,
}

impl SpaceMouseHandle {
    pub(crate) fn connected_name(&self) -> Option<&str> {
        self.connected_name.as_deref()
    }

    #[cfg(windows)]
    pub(crate) fn poll(&mut self) -> Option<SpaceMouseSample> {
        if !self.probed {
            self.probed = true;
            if let Ok(api) = hidapi::HidApi::new() {
                for info in api.device_list() {
                    if SPACEMOUSE_VIDS.contains(&info.vendor_id())
                        && let Ok(dev) = info.open_device(&api)
                    {
                        let _ = dev.set_blocking_mode(false);
                        self.connected_name = info
                            .product_string()
                            .map(str::to_owned)
                            .or_else(|| Some("3Dconnexion SpaceMouse".to_owned()));
                        self.device = Some(dev);
                        break;
                    }
                }
            }
        }
        let dev = self.device.as_ref()?;
        let mut buf = [0u8; 16];
        let mut combined = SpaceMouseSample::default();
        let mut any = false;
        while let Ok(n) = dev.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Some(s) = parse_hid_report(&buf[..n]) {
                combined.tx += s.tx;
                combined.ty += s.ty;
                combined.tz += s.tz;
                combined.rx += s.rx;
                combined.ry += s.ry;
                combined.rz += s.rz;
                any = true;
            }
        }
        any.then_some(combined)
    }

    #[cfg(not(windows))]
    pub(crate) fn poll(&mut self) -> Option<SpaceMouseSample> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_and_combined_3dconnexion_hid_reports_and_moves_camera() {
        let mut pkt_t = [0u8; 7];
        pkt_t[0] = 1;
        pkt_t[1..3].copy_from_slice(&175i16.to_le_bytes());
        let st = parse_hid_report(&pkt_t).expect("translation report");
        assert!((st.tx - 0.5).abs() < 0.01);

        let mut pkt_r = [0u8; 7];
        pkt_r[0] = 2;
        pkt_r[5..7].copy_from_slice(&(-350i16).to_le_bytes());
        let sr = parse_hid_report(&pkt_r).expect("rotation report");
        assert!((sr.rz + 1.0).abs() < 0.01);

        let mut pkt_13 = [0u8; 13];
        pkt_13[0] = 1;
        pkt_13[3..5].copy_from_slice(&350i16.to_le_bytes());
        pkt_13[11..13].copy_from_slice(&175i16.to_le_bytes());
        let sc = parse_hid_report(&pkt_13).expect("combined 6-DOF report");
        assert!((sc.ty - 1.0).abs() < 0.01);
        assert!((sc.rz - 0.5).abs() < 0.01);

        let mut cam = Camera3D::default();
        let before = cam.eye;
        apply_spacemouse(&mut cam, sc, 0.05);
        assert_ne!(cam.eye, before);
    }
}
