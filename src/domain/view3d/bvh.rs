//! 3D Bounding Volume Hierarchy (`Bvh3D`) for sub-millisecond ray picking
//! (Möller–Trumbore) and frustum culling (T-33).

use std::collections::HashMap;

use super::{Aabb3, FragmentKey, InstanceMeta3D, Ray3, SceneFragment, SectionBox3D, Vec3};
use crate::domain::element::Element;

/// Detailed surface intersection returned by [`Bvh3D::trace_surface`] for ray tracing (4.7).
#[derive(Clone, Copy, Debug)]
pub struct RaySurfaceHit {
    pub point: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub material_id: u32,
    pub translucent: bool,
}

/// Result of a 3D ray pick against the scene BVH.
#[derive(Clone, Copy, Debug)]
pub struct PickHit3D {
    pub element: Option<Element>,
    pub point: Vec3,
    pub normal: Vec3,
    pub distance: f32,
    pub plane_id: u32,
}

#[derive(Clone, Copy, Debug)]
enum BvhItem {
    Fragment(FragmentKey),
    Instance(usize),
}

#[derive(Clone, Debug)]
struct BvhNode {
    bounds: Aabb3,
    left: usize,
    right: usize,
    first_item: usize,
    item_count: usize,
}

/// Static-per-revision BVH accelerating 3D ray picking and box queries.
#[derive(Clone, Debug, Default)]
pub struct Bvh3D {
    nodes: Vec<BvhNode>,
    items: Vec<BvhItem>,
}

impl Bvh3D {
    pub fn build(
        fragments: &HashMap<FragmentKey, SceneFragment>,
        instances: &[InstanceMeta3D],
    ) -> Self {
        let mut entries: Vec<(Aabb3, Vec3, BvhItem)> =
            Vec::with_capacity(fragments.len() + instances.len());
        for (&key, frag) in fragments {
            if frag.bounds.is_valid() {
                entries.push((frag.bounds, frag.bounds.center(), BvhItem::Fragment(key)));
            }
        }
        for (idx, meta) in instances.iter().enumerate() {
            if meta.bounds.is_valid() {
                entries.push((meta.bounds, meta.bounds.center(), BvhItem::Instance(idx)));
            }
        }
        if entries.is_empty() {
            return Self::default();
        }
        let mut bvh = Self {
            nodes: Vec::with_capacity(entries.len() * 2),
            items: Vec::with_capacity(entries.len()),
        };
        let len = entries.len();
        bvh.build_node(&mut entries, 0, len);
        bvh
    }

    fn build_node(
        &mut self,
        entries: &mut [(Aabb3, Vec3, BvhItem)],
        start: usize,
        end: usize,
    ) -> usize {
        let mut bounds = Aabb3::EMPTY;
        let mut centroid_bounds = Aabb3::EMPTY;
        for (b, c, _) in &entries[start..end] {
            bounds.expand_aabb(*b);
            centroid_bounds.expand_point(*c);
        }
        let count = end - start;
        let node_idx = self.nodes.len();
        self.nodes.push(BvhNode {
            bounds,
            left: 0,
            right: 0,
            first_item: 0,
            item_count: 0,
        });

        if count <= 4 {
            let first = self.items.len();
            for (_, _, item) in &entries[start..end] {
                self.items.push(*item);
            }
            self.nodes[node_idx].first_item = first;
            self.nodes[node_idx].item_count = count;
            return node_idx;
        }

        let extent = centroid_bounds.size();
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        let slice = &mut entries[start..end];
        let mid_rel = count / 2;
        slice.select_nth_unstable_by(mid_rel, |a, b| {
            let ca = [a.1.x, a.1.y, a.1.z][axis];
            let cb = [b.1.x, b.1.y, b.1.z][axis];
            ca.total_cmp(&cb)
        });
        let mid = start + mid_rel;
        let left = self.build_node(entries, start, mid);
        let right = self.build_node(entries, mid, end);
        self.nodes[node_idx].left = left;
        self.nodes[node_idx].right = right;
        node_idx
    }

    /// Intersects `ray` with every scene triangle and instance box via BVH traversal.
    pub fn pick_ray(
        &self,
        ray: Ray3,
        fragments: &HashMap<FragmentKey, SceneFragment>,
        instances: &[InstanceMeta3D],
        section_box: Option<SectionBox3D>,
    ) -> Option<PickHit3D> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best: Option<PickHit3D> = None;
        let mut best_t = f32::INFINITY;
        let mut stack = Vec::with_capacity(64);
        stack.push(0usize);

        while let Some(node_idx) = stack.pop() {
            let node = &self.nodes[node_idx];
            if ray_aabb_hit(ray, node.bounds, best_t).is_none() {
                continue;
            }
            if node.item_count > 0 {
                let end = node.first_item + node.item_count;
                for &item in &self.items[node.first_item..end] {
                    match item {
                        BvhItem::Fragment(key) => {
                            let Some(frag) = fragments.get(&key) else {
                                continue;
                            };
                            if ray_aabb_hit(ray, frag.bounds, best_t).is_none() {
                                continue;
                            }
                            for (verts, indices) in [
                                (&frag.opaque_verts, &frag.opaque_indices),
                                (&frag.translucent_verts, &frag.translucent_indices),
                            ] {
                                for tri in indices.as_chunks::<3>().0 {
                                    let (i0, i1, i2) =
                                        (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                                    if i0 >= verts.len() || i1 >= verts.len() || i2 >= verts.len() {
                                        continue;
                                    }
                                    let v0 = Vec3::new(
                                        verts[i0].pos[0],
                                        verts[i0].pos[1],
                                        verts[i0].pos[2],
                                    );
                                    let v1 = Vec3::new(
                                        verts[i1].pos[0],
                                        verts[i1].pos[1],
                                        verts[i1].pos[2],
                                    );
                                    let v2 = Vec3::new(
                                        verts[i2].pos[0],
                                        verts[i2].pos[1],
                                        verts[i2].pos[2],
                                    );
                                    if let Some(t) = ray_triangle_hit(ray, v0, v1, v2, best_t) {
                                        let hit_pt = ray.origin.add(ray.dir.scale(t));
                                        if section_box.is_some_and(|sb| !sb.contains_point(hit_pt))
                                        {
                                            continue;
                                        }
                                        best_t = t;
                                        best = Some(PickHit3D {
                                            element: frag.element,
                                            point: hit_pt,
                                            normal: Vec3::new(
                                                verts[i0].normal[0],
                                                verts[i0].normal[1],
                                                verts[i0].normal[2],
                                            )
                                            .normalized(),
                                            distance: t,
                                            plane_id: verts[i0].plane_id,
                                        });
                                    }
                                }
                            }
                        }
                        BvhItem::Instance(idx) => {
                            let Some(meta) = instances.get(idx) else {
                                continue;
                            };
                            let bounds = if let Some(sb) = section_box.filter(|s| s.enabled) {
                                let min = Vec3::new(
                                    meta.bounds.min.x.max(sb.min.x),
                                    meta.bounds.min.y.max(sb.min.y),
                                    meta.bounds.min.z.max(sb.min.z),
                                );
                                let max = Vec3::new(
                                    meta.bounds.max.x.min(sb.max.x),
                                    meta.bounds.max.y.min(sb.max.y),
                                    meta.bounds.max.z.min(sb.max.z),
                                );
                                if min.x > max.x || min.y > max.y || min.z > max.z {
                                    continue;
                                }
                                Aabb3 { min, max }
                            } else {
                                meta.bounds
                            };
                            if let Some((t, normal)) = ray_instance_aabb_hit(ray, bounds, best_t) {
                                let hit_pt = ray.origin.add(ray.dir.scale(t));
                                best_t = t;
                                best = Some(PickHit3D {
                                    element: meta.element,
                                    point: hit_pt,
                                    normal,
                                    distance: t,
                                    plane_id: super::INSTANCE_PLANE_ID_BASE
                                        + idx as u32 * super::INSTANCE_PLANE_ID_STRIDE,
                                });
                            }
                        }
                    }
                }
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
        best
    }

    /// Traces a ray against opaque + translucent fragments and instanced boxes,
    /// returning full surface shading data for the progressive ray-tracer (4.7).
    #[allow(clippy::too_many_arguments)]
    pub fn trace_surface(
        &self,
        ray: Ray3,
        fragments: &HashMap<FragmentKey, SceneFragment>,
        instances: &[InstanceMeta3D],
        instance_data: &[super::Instance3D],
        section_box: Option<SectionBox3D>,
        max_t: f32,
        include_translucent: bool,
    ) -> Option<RaySurfaceHit> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best: Option<RaySurfaceHit> = None;
        let mut best_t = max_t;
        let mut stack = Vec::with_capacity(64);
        stack.push(0usize);

        while let Some(node_idx) = stack.pop() {
            let node = &self.nodes[node_idx];
            if ray_aabb_hit(ray, node.bounds, best_t).is_none() {
                continue;
            }
            if node.item_count > 0 {
                let end = node.first_item + node.item_count;
                for &item in &self.items[node.first_item..end] {
                    match item {
                        BvhItem::Fragment(key) => {
                            let Some(frag) = fragments.get(&key) else {
                                continue;
                            };
                            if ray_aabb_hit(ray, frag.bounds, best_t).is_none() {
                                continue;
                            }
                            let passes: [(&[super::Vertex3D], &[u32], bool); 2] = [
                                (&frag.opaque_verts, &frag.opaque_indices, false),
                                (&frag.translucent_verts, &frag.translucent_indices, true),
                            ];
                            for (verts, indices, is_trans) in passes {
                                if is_trans && !include_translucent {
                                    continue;
                                }
                                for tri in indices.as_chunks::<3>().0 {
                                    let (i0, i1, i2) =
                                        (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                                    if i0 >= verts.len() || i1 >= verts.len() || i2 >= verts.len() {
                                        continue;
                                    }
                                    let v0 = Vec3::new(
                                        verts[i0].pos[0],
                                        verts[i0].pos[1],
                                        verts[i0].pos[2],
                                    );
                                    let v1 = Vec3::new(
                                        verts[i1].pos[0],
                                        verts[i1].pos[1],
                                        verts[i1].pos[2],
                                    );
                                    let v2 = Vec3::new(
                                        verts[i2].pos[0],
                                        verts[i2].pos[1],
                                        verts[i2].pos[2],
                                    );
                                    if let Some(t) = ray_triangle_hit(ray, v0, v1, v2, best_t) {
                                        let hit_pt = ray.origin.add(ray.dir.scale(t));
                                        if section_box.is_some_and(|sb| !sb.contains_point(hit_pt))
                                        {
                                            continue;
                                        }
                                        let mut n = Vec3::new(
                                            verts[i0].normal[0],
                                            verts[i0].normal[1],
                                            verts[i0].normal[2],
                                        )
                                        .normalized();
                                        if n.dot(ray.dir) > 0.0 {
                                            n = n.scale(-1.0);
                                        }
                                        best_t = t;
                                        best = Some(RaySurfaceHit {
                                            point: hit_pt,
                                            normal: n,
                                            uv: [
                                                (verts[i0].uv[0]
                                                    + verts[i1].uv[0]
                                                    + verts[i2].uv[0])
                                                    / 3.0,
                                                (verts[i0].uv[1]
                                                    + verts[i1].uv[1]
                                                    + verts[i2].uv[1])
                                                    / 3.0,
                                            ],
                                            color: verts[i0].color,
                                            material_id: verts[i0].material_id,
                                            translucent: is_trans,
                                        });
                                    }
                                }
                            }
                        }
                        BvhItem::Instance(idx) => {
                            let (Some(meta), Some(inst)) =
                                (instances.get(idx), instance_data.get(idx))
                            else {
                                continue;
                            };
                            let is_trans = inst.color[3] < 0.95;
                            if is_trans && !include_translucent {
                                continue;
                            }
                            if let Some((t, normal)) =
                                ray_instance_aabb_hit(ray, meta.bounds, best_t)
                            {
                                let hit_pt = ray.origin.add(ray.dir.scale(t));
                                if section_box.is_some_and(|sb| !sb.contains_point(hit_pt)) {
                                    continue;
                                }
                                best_t = t;
                                best = Some(RaySurfaceHit {
                                    point: hit_pt,
                                    normal,
                                    uv: [hit_pt.x, hit_pt.y],
                                    color: inst.color,
                                    material_id: inst.material_id,
                                    translucent: is_trans,
                                });
                            }
                        }
                    }
                }
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
        best
    }

    /// Fast early-exit any-hit occlusion query for shadow and ambient-occlusion rays (4.7).
    /// Translucent glass surfaces do not block sunlight.
    pub fn is_occluded(
        &self,
        ray: Ray3,
        fragments: &HashMap<FragmentKey, SceneFragment>,
        instances: &[InstanceMeta3D],
        instance_data: &[super::Instance3D],
        section_box: Option<SectionBox3D>,
        max_t: f32,
    ) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let mut stack = Vec::with_capacity(48);
        stack.push(0usize);
        while let Some(node_idx) = stack.pop() {
            let node = &self.nodes[node_idx];
            if ray_aabb_hit(ray, node.bounds, max_t).is_none() {
                continue;
            }
            if node.item_count > 0 {
                let end = node.first_item + node.item_count;
                for &item in &self.items[node.first_item..end] {
                    match item {
                        BvhItem::Fragment(key) => {
                            let Some(frag) = fragments.get(&key) else {
                                continue;
                            };
                            if ray_aabb_hit(ray, frag.bounds, max_t).is_none() {
                                continue;
                            }
                            let verts = &frag.opaque_verts;
                            for tri in frag.opaque_indices.as_chunks::<3>().0 {
                                let (i0, i1, i2) =
                                    (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                                if i0 >= verts.len() || i1 >= verts.len() || i2 >= verts.len() {
                                    continue;
                                }
                                let v0 =
                                    Vec3::new(verts[i0].pos[0], verts[i0].pos[1], verts[i0].pos[2]);
                                let v1 =
                                    Vec3::new(verts[i1].pos[0], verts[i1].pos[1], verts[i1].pos[2]);
                                let v2 =
                                    Vec3::new(verts[i2].pos[0], verts[i2].pos[1], verts[i2].pos[2]);
                                if let Some(t) = ray_triangle_hit(ray, v0, v1, v2, max_t) {
                                    let hit_pt = ray.origin.add(ray.dir.scale(t));
                                    if section_box.is_none_or(|sb| sb.contains_point(hit_pt)) {
                                        return true;
                                    }
                                }
                            }
                        }
                        BvhItem::Instance(idx) => {
                            let (Some(meta), Some(inst)) =
                                (instances.get(idx), instance_data.get(idx))
                            else {
                                continue;
                            };
                            if inst.color[3] < 0.95 {
                                continue;
                            }
                            if let Some((t, _)) = ray_instance_aabb_hit(ray, meta.bounds, max_t) {
                                let hit_pt = ray.origin.add(ray.dir.scale(t));
                                if section_box.is_none_or(|sb| sb.contains_point(hit_pt)) {
                                    return true;
                                }
                            }
                        }
                    }
                }
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
        false
    }
}

/// Slab-method ray-AABB intersection for BVH node culling.
/// Returns `Some(t)` with `t >= 0` (`t = 0` when the ray origin starts inside
/// `aabb`) whenever the ray overlaps `aabb` before `max_t`.
pub fn ray_aabb_hit(ray: Ray3, aabb: Aabb3, max_t: f32) -> Option<f32> {
    let mut tmin = 0.0f32;
    let mut tmax = max_t;
    let origins = [ray.origin.x, ray.origin.y, ray.origin.z];
    let dirs = [ray.dir.x, ray.dir.y, ray.dir.z];
    let mins = [aabb.min.x, aabb.min.y, aabb.min.z];
    let maxs = [aabb.max.x, aabb.max.y, aabb.max.z];
    for axis in 0..3 {
        if dirs[axis].abs() < 1e-7 {
            if origins[axis] < mins[axis] || origins[axis] > maxs[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / dirs[axis];
            let mut t1 = (mins[axis] - origins[axis]) * inv;
            let mut t2 = (maxs[axis] - origins[axis]) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(tmin)
}

/// Strict front-surface slab hit for solid instance AABBs.
/// Requires an actual entry distance `1e-4 < t_entry < max_t` so rays starting
/// inside an instance AABB never return `t = 0.0` and lock out picking ahead.
fn ray_instance_aabb_hit(ray: Ray3, aabb: Aabb3, max_t: f32) -> Option<(f32, Vec3)> {
    let mut tmin = f32::NEG_INFINITY;
    let mut tmax = f32::INFINITY;
    let mut hit_axis = 0usize;
    let mut hit_sign = -1.0f32;

    let origins = [ray.origin.x, ray.origin.y, ray.origin.z];
    let dirs = [ray.dir.x, ray.dir.y, ray.dir.z];
    let mins = [aabb.min.x, aabb.min.y, aabb.min.z];
    let maxs = [aabb.max.x, aabb.max.y, aabb.max.z];

    for axis in 0..3 {
        if dirs[axis].abs() < 1e-7 {
            if origins[axis] < mins[axis] || origins[axis] > maxs[axis] {
                return None;
            }
        } else {
            let inv = 1.0 / dirs[axis];
            let mut t1 = (mins[axis] - origins[axis]) * inv;
            let mut t2 = (maxs[axis] - origins[axis]) * inv;
            let mut sign = -1.0;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
                sign = 1.0;
            }
            if t1 > tmin {
                tmin = t1;
                hit_axis = axis;
                hit_sign = sign;
            }
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    if tmin <= 1e-4 || tmin >= max_t || tmax <= 1e-4 {
        return None;
    }
    let normal = match hit_axis {
        0 => Vec3::new(hit_sign, 0.0, 0.0),
        1 => Vec3::new(0.0, hit_sign, 0.0),
        _ => Vec3::new(0.0, 0.0, hit_sign),
    };
    Some((tmin, normal))
}

/// Möller–Trumbore ray-triangle intersection (double-sided) within `(1e-4, max_t)`.
pub fn ray_triangle_hit(ray: Ray3, v0: Vec3, v1: Vec3, v2: Vec3, max_t: f32) -> Option<f32> {
    let e1 = v1.sub(v0);
    let e2 = v2.sub(v0);
    let h = ray.dir.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-6 {
        return None;
    }
    let f = 1.0 / a;
    let s = ray.origin.sub(v0);
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * ray.dir.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * e2.dot(q);
    if t > 1e-4 && t < max_t { Some(t) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_ray_inside_instance_aabb_hits_target_ahead_and_respects_section_box() {
        let enclosing_bounds = Aabb3::new(Vec3::new(-2.0, -2.0, -2.0), Vec3::new(2.0, 2.0, 2.0));
        let enclosing = InstanceMeta3D {
            element: Some(Element::Wall(1)),
            bounds: enclosing_bounds,
        };
        let target_bounds = Aabb3::new(Vec3::new(5.0, -1.0, -1.0), Vec3::new(7.0, 1.0, 1.0));
        let target = InstanceMeta3D {
            element: Some(Element::Wall(2)),
            bounds: target_bounds,
        };
        let instances = vec![enclosing, target];
        let fragments = HashMap::new();
        let bvh = Bvh3D::build(&fragments, &instances);

        let ray = Ray3 {
            origin: Vec3::new(0.0, 0.0, 0.0),
            dir: Vec3::new(1.0, 0.0, 0.0),
        };
        let hit = bvh
            .pick_ray(ray, &fragments, &instances, None)
            .expect("ray starting inside enclosing AABB must still hit target ahead");
        assert_eq!(hit.element, Some(Element::Wall(2)));
        assert!((hit.distance - 5.0).abs() < 1e-4);

        // Section box slicing off the front half of `target` (x < 6) must still allow
        // picking the visible remainder starting at x = 6.
        let sb = SectionBox3D {
            enabled: true,
            min: Vec3::new(6.0, -5.0, -5.0),
            max: Vec3::new(10.0, 5.0, 5.0),
            sync_with_plan: false,
        };
        let clipped_hit = bvh
            .pick_ray(ray, &fragments, &instances, Some(sb))
            .expect("ray must pick clipped portion of instance inside section box");
        assert_eq!(clipped_hit.element, Some(Element::Wall(2)));
        assert!((clipped_hit.distance - 6.0).abs() < 1e-4);
    }
}
