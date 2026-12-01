//! Sharp Zoom vertex/mesh builder for continuous 2D GPU zooming (T-31).
//!
//! Standard egui tessellation bakes line widths and 1-pixel anti-aliasing
//! fringes into screen-space triangles, which blur when scaled on the GPU
//! during continuous zoom. Here each segment is stored as a quad anchored on
//! its centre line (`pos`) with unit expansion vectors (`out`) and signed half
//! width (`half`). The WGSL motion vertex shader places the centre line at the
//! zoomed position while keeping screen-pixel thickness constant and fading the
//! outer 1 px analytically. Filled polygons keep `half = 0` so they scale
//! crisply without blurring.

use bytemuck::{Pod, Zeroable};
use eframe::egui::epaint::{self, ColorMode, Shape};
use eframe::egui::{Color32, Pos2, Vec2};

/// Vertex layout consumed by `vs_motion` in `retained.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct MotionVertex {
    /// Centre-line anchor (for a segment) or polygon corner (for a fill), in points.
    pub pos: [f32; 2],
    /// Unit offset direction (`across * side + along * end`) for segments; `[0, 0]` for fills.
    pub out: [f32; 2],
    /// Signed half line width in points (`±width/2`); `0.0` marks a filled triangle vertex.
    pub half: f32,
    /// Packed premultiplied sRGBA bytes matching `egui::Color32`.
    pub color: u32,
}

/// Size of [`MotionVertex`] in bytes (`24`).
pub(crate) const STRIDE: u64 = std::mem::size_of::<MotionVertex>() as u64;

/// CPU-side geometry ready to upload to the GPU Sharp Zoom buffers.
#[derive(Clone, Debug, Default)]
pub(crate) struct MotionMesh {
    pub vertices: Vec<MotionVertex>,
    pub indices: Vec<u32>,
}

#[inline]
pub(crate) fn pack_color(c: Color32) -> u32 {
    u32::from_le_bytes(c.to_array())
}

impl MotionMesh {
    /// Appends every line and filled primitive from `shape`.
    pub(crate) fn add(&mut self, shape: &Shape) {
        match shape {
            Shape::Vec(shapes) => {
                for s in shapes {
                    self.add(s);
                }
            }
            Shape::LineSegment { points, stroke } => {
                self.segment(points[0], points[1], stroke.width, stroke.color);
            }
            Shape::Path(path) => {
                if path.fill != Color32::TRANSPARENT && path.points.len() >= 3 {
                    let first = self.vertices.len() as u32;
                    let fill = pack_color(path.fill);
                    for p in &path.points {
                        self.vertices.push(MotionVertex {
                            pos: [p.x, p.y],
                            color: fill,
                            ..Default::default()
                        });
                    }
                    for i in 1..(path.points.len() as u32 - 1) {
                        self.indices.extend([first, first + i, first + i + 1]);
                    }
                }
                if let ColorMode::Solid(color) = path.stroke.color
                    && path.stroke.width > 0.0
                    && color != Color32::TRANSPARENT
                {
                    for pair in path.points.windows(2) {
                        self.segment(pair[0], pair[1], path.stroke.width, color);
                    }
                    if path.closed
                        && let (Some(&last), Some(&first)) =
                            (path.points.last(), path.points.first())
                    {
                        self.segment(last, first, path.stroke.width, color);
                    }
                }
            }
            Shape::Rect(rect_shape) => {
                let r = rect_shape.rect;
                let corners = [
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                ];
                if rect_shape.fill != Color32::TRANSPARENT {
                    let first = self.vertices.len() as u32;
                    let fill = pack_color(rect_shape.fill);
                    for p in corners {
                        self.vertices.push(MotionVertex {
                            pos: [p.x, p.y],
                            color: fill,
                            ..Default::default()
                        });
                    }
                    self.indices
                        .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
                }
                if rect_shape.stroke.width > 0.0 && rect_shape.stroke.color != Color32::TRANSPARENT
                {
                    for i in 0..4 {
                        self.segment(
                            corners[i],
                            corners[(i + 1) % 4],
                            rect_shape.stroke.width,
                            rect_shape.stroke.color,
                        );
                    }
                }
            }
            Shape::Circle(circle) => {
                let segments = 20usize;
                let pts: Vec<Pos2> = (0..segments)
                    .map(|i| {
                        let a = (i as f32 / segments as f32) * std::f32::consts::TAU;
                        Pos2::new(
                            circle.center.x + circle.radius * a.cos(),
                            circle.center.y + circle.radius * a.sin(),
                        )
                    })
                    .collect();
                if circle.fill != Color32::TRANSPARENT && circle.radius > 0.0 {
                    let first = self.vertices.len() as u32;
                    let fill = pack_color(circle.fill);
                    for &p in &pts {
                        self.vertices.push(MotionVertex {
                            pos: [p.x, p.y],
                            color: fill,
                            ..Default::default()
                        });
                    }
                    for i in 1..(pts.len() as u32 - 1) {
                        self.indices.extend([first, first + i, first + i + 1]);
                    }
                }
                if circle.stroke.width > 0.0 && circle.stroke.color != Color32::TRANSPARENT {
                    for i in 0..pts.len() {
                        self.segment(
                            pts[i],
                            pts[(i + 1) % pts.len()],
                            circle.stroke.width,
                            circle.stroke.color,
                        );
                    }
                }
            }
            Shape::Mesh(mesh) => self.add_epaint_mesh(mesh),
            // Text / custom callbacks stay on the exact overlay pass.
            _ => {}
        }
    }

    fn add_epaint_mesh(&mut self, mesh: &epaint::Mesh) {
        let first = self.vertices.len() as u32;
        self.vertices
            .extend(mesh.vertices.iter().map(|v| MotionVertex {
                pos: [v.pos.x, v.pos.y],
                color: pack_color(v.color),
                ..Default::default()
            }));
        self.indices.extend(mesh.indices.iter().map(|i| first + i));
    }

    /// Emits a quad around `a -> b` with squared half-width endcaps so joined
    /// polyline segments meet cleanly without gaps.
    fn segment(&mut self, a: Pos2, b: Pos2, width: f32, color: Color32) {
        if width <= 0.0 || color == Color32::TRANSPARENT || !(a.is_finite() && b.is_finite()) {
            return;
        }
        let along: Vec2 = (b - a).normalized();
        let along = if along.is_finite() && along != Vec2::ZERO {
            along
        } else {
            Vec2::X
        };
        let across = along.rot90();
        let half = width * 0.5;
        let packed = pack_color(color);
        let first = self.vertices.len() as u32;
        for (p, end) in [(a, -1.0f32), (b, 1.0)] {
            for side in [-1.0f32, 1.0] {
                let out = across * side + along * end;
                self.vertices.push(MotionVertex {
                    pos: [p.x, p.y],
                    out: [out.x, out.y],
                    half: half * side,
                    color: packed,
                });
            }
        }
        self.indices
            .extend([first, first + 1, first + 3, first, first + 3, first + 2]);
    }

    /// Shifts all indices by `base` when concatenating parallel worker chunks.
    pub(crate) fn offset(&mut self, base: u32) {
        for idx in &mut self.indices {
            *idx += base;
        }
    }
}

/// CPU mirror of `vs_motion` in `retained.wgsl` used by unit tests to verify
/// pixel-exact Sharp Zoom expansion and 1 px analytical anti-aliasing.
#[cfg(test)]
pub(crate) fn placed(v: &MotionVertex, k: f32, moved: Vec2, ppp: f32) -> (Pos2, f32, f32) {
    let fade = 1.0 / ppp;
    let half = v.half.abs();
    let reach = if v.half == 0.0 { 0.0 } else { half + fade };
    let at = Pos2::new(v.pos[0], v.pos[1]) * k + moved + Vec2::new(v.out[0], v.out[1]) * reach;
    (at, reach * v.half.signum(), half)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Stroke, pos2};

    #[test]
    fn sharp_zoom_keeps_constant_pixel_width_and_one_pixel_aa_fringe() {
        let mut mesh = MotionMesh::default();
        mesh.add(&Shape::line_segment(
            [pos2(10.0, 10.0), pos2(110.0, 10.0)],
            Stroke::new(3.0, Color32::BLACK),
        ));
        mesh.add(&Shape::line_segment(
            [pos2(10.0, 20.0), pos2(110.0, 20.0)],
            Stroke::new(1.0, Color32::BLACK),
        ));
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (8, 12));

        // At 4x zoom, centre line scales 4x, width stays 3 pt, fade stays 1 px.
        let (at, across, half) = placed(&mesh.vertices[1], 4.0, Vec2::ZERO, 1.0);
        assert_eq!((at, across, half), (pos2(40.0 - 2.5, 40.0 - 2.5), 2.5, 1.5));

        // On HiDPI (ppp = 2.0), 1 physical px fade = 0.5 pt.
        let (_, across_hidpi, _) = placed(&mesh.vertices[1], 4.0, Vec2::ZERO, 2.0);
        assert_eq!(across_hidpi, 2.0);

        // Hairline (1 pt) keeps 0.5 pt half-width + 1 px fade.
        let (at_hair, across_hair, half_hair) = placed(&mesh.vertices[5], 4.0, Vec2::ZERO, 1.0);
        assert_eq!(
            (at_hair, across_hair, half_hair),
            (pos2(40.0 - 1.5, 80.0 - 1.5), 1.5, 0.5)
        );
    }

    #[test]
    fn fills_scale_without_stroke_expansion_and_rects_decompose() {
        let mut mesh = MotionMesh::default();
        let square = vec![
            pos2(0.0, 0.0),
            pos2(10.0, 0.0),
            pos2(10.0, 10.0),
            pos2(0.0, 10.0),
        ];
        mesh.add(&Shape::convex_polygon(
            square,
            Color32::RED,
            Stroke::new(2.0, Color32::BLUE),
        ));
        assert_eq!(mesh.vertices.len(), 4 + 4 * 4);
        assert_eq!(mesh.indices.len(), 6 + 4 * 6);
        assert!(
            mesh.vertices[..4]
                .iter()
                .all(|v| v.half == 0.0 && v.out == [0.0, 0.0])
        );
        assert_eq!(
            placed(&mesh.vertices[2], 2.0, Vec2::new(5.0, 0.0), 1.0).0,
            pos2(25.0, 20.0)
        );
    }
}
