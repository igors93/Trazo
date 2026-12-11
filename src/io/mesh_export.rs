//! 3D mesh interchange exporters: glTF 2.0 / GLB (with PBR materials and element
//! hierarchy), Wavefront OBJ + MTL, and Binary STL (4.8 / ROADMAP T-47).
//!
//! Consumes Trazo's triangulated [`Scene3D`] (both per-element mesh fragments
//! and GPU-instanced boxes) so exported geometry has 100% parity with the native
//! 3D viewport.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use base64::Engine as _;
use serde_json::json;

use crate::domain::model::Project;
use crate::domain::view3d::{
    DisciplineFilter3D, FragmentKey, Mat4, Scene3D, Vec3,
    raster::{UNIT_CUBE_INDICES, UNIT_CUBE_VERTS},
    textures::PbrProperties,
};

/// Normalized triangle mesh chunk grouped by element node name and material slot.
struct ExportChunk {
    name: String,
    material_id: u32,
    base_rgba: [f32; 4],
    translucent: bool,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

/// Summary statistics returned by every 3D mesh export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshExportStats {
    pub nodes: usize,
    pub materials: usize,
    pub vertices: usize,
    pub triangles: usize,
}

fn fragment_name(key: FragmentKey) -> String {
    match key {
        FragmentKey::Wall(st, id) => format!("Wall_F{st}_{id}"),
        FragmentKey::Opening(st, id) => format!("Opening_F{st}_{id}"),
        FragmentKey::RoomSlab(st, id) => format!("RoomSlab_F{st}_{id}"),
        FragmentKey::Ceiling(st, id) => format!("Ceiling_F{st}_{id}"),
        FragmentKey::Roof(st, id) => format!("Roof_F{st}_{id}"),
        FragmentKey::SkeletonRoof(id) => format!("SkeletonRoof_{id}"),
        FragmentKey::Beam(st, id) => format!("Beam_F{st}_{id}"),
        FragmentKey::Framing => "Framing".to_owned(),
        FragmentKey::Rebars => "Rebars".to_owned(),
        FragmentKey::PlumbingNetwork => "PlumbingNetwork".to_owned(),
        FragmentKey::Stair(st, id) => format!("Stair_F{st}_{id}"),
        FragmentKey::CurtainGlass(st, id) => format!("CurtainGlass_F{st}_{id}"),
        FragmentKey::Run(st, id) => format!("Run_F{st}_{id}"),
        FragmentKey::Family(st, id) => format!("Family_F{st}_{id}"),
        FragmentKey::Mass(id) => format!("Mass_{id}"),
        FragmentKey::Toposolid => "Toposolid".to_owned(),
        FragmentKey::Terrain => "Terrain".to_owned(),
    }
}

/// Quantized material key for deduplicating PBR materials across chunks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MatKey {
    material_id: u32,
    rgba_q: [u8; 4],
    translucent: bool,
}

fn quantize_rgba(c: [f32; 4]) -> [u8; 4] {
    [
        (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

/// Converts Trazo Z-up world coordinates `(x, y, z)` to glTF/OBJ Y-up `(x, z, -y)`
/// when `y_up == true`, preserving right-handed winding.
fn convert_pos(p: [f32; 3], y_up: bool) -> [f32; 3] {
    if y_up { [p[0], p[2], -p[1]] } else { p }
}

fn convert_norm(n: [f32; 3], y_up: bool) -> [f32; 3] {
    let raw = if y_up { [n[0], n[2], -n[1]] } else { n };
    let len = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]).sqrt();
    if len > 1e-6 {
        [raw[0] / len, raw[1] / len, raw[2] / len]
    } else if y_up {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Collects all triangles from `scene` (fragments + expanded instanced boxes) into
/// cleanly named per-element chunks.
fn collect_chunks(scene: &Scene3D, y_up: bool) -> Vec<ExportChunk> {
    let mut chunks = Vec::new();
    let mut keys: Vec<FragmentKey> = scene.fragments.keys().copied().collect();
    keys.sort_by_key(|k| fragment_name(*k));

    for key in keys {
        let Some(frag) = scene.fragments.get(&key) else {
            continue;
        };
        let base_name = fragment_name(key);
        for (verts, indices, translucent, suffix) in [
            (&frag.opaque_verts, &frag.opaque_indices, false, ""),
            (
                &frag.translucent_verts,
                &frag.translucent_indices,
                true,
                "_Glass",
            ),
        ] {
            if verts.is_empty() || indices.len() < 3 {
                continue;
            }
            // Each triangle keeps its own vertices' material: one chunk per
            // material of the fragment, not the first vertex's for all of
            // it (review 11.1).
            let mut by_material: BTreeMap<MatKey, Vec<[u32; 3]>> = BTreeMap::new();
            for tri in indices.as_chunks::<3>().0 {
                if tri.iter().any(|&i| i as usize >= verts.len()) {
                    continue;
                }
                let v = verts[tri[0] as usize];
                let key = MatKey {
                    material_id: v.material_id,
                    rgba_q: quantize_rgba(v.color),
                    translucent,
                };
                by_material.entry(key).or_default().push(*tri);
            }
            let several = by_material.len() > 1;
            for (n, (key, triangles)) in by_material.into_iter().enumerate() {
                let mut remap = vec![u32::MAX; verts.len()];
                let mut positions = Vec::new();
                let mut normals = Vec::new();
                let mut uvs = Vec::new();
                let mut chunk_indices = Vec::with_capacity(triangles.len() * 3);
                for &i in triangles.iter().flatten() {
                    let slot = &mut remap[i as usize];
                    if *slot == u32::MAX {
                        let v = verts[i as usize];
                        *slot = positions.len() as u32;
                        positions.push(convert_pos(v.pos, y_up));
                        normals.push(convert_norm(v.normal, y_up));
                        uvs.push(v.uv);
                    }
                    chunk_indices.push(*slot);
                }
                let name = if several {
                    format!("{base_name}{suffix}_{}", n + 1)
                } else {
                    format!("{base_name}{suffix}")
                };
                chunks.push(ExportChunk {
                    name,
                    material_id: key.material_id,
                    base_rgba: verts[triangles[0][0] as usize].color,
                    translucent,
                    positions,
                    normals,
                    uvs,
                    indices: chunk_indices,
                });
            }
        }
    }

    // Expand GPU-instanced boxes (columns, furniture, mullions, conduits) into mesh chunks.
    let mut inst_groups: BTreeMap<(String, MatKey), ExportChunk> = BTreeMap::new();
    for (inst, meta) in scene.instances.iter().zip(&scene.instance_meta) {
        let model = Mat4 {
            cols: [inst.col0, inst.col1, inst.col2, inst.col3],
        };
        let group_name = match meta.element {
            Some(crate::domain::element::Element::Fixture(id)) => format!("Fixture_{id}"),
            Some(crate::domain::element::Element::Wall(id)) => format!("WallDetail_{id}"),
            Some(crate::domain::element::Element::Run(id)) => format!("RunInst_{id}"),
            _ => "InstancedDetails".to_owned(),
        };
        let translucent = inst.color[3] < 0.95;
        let mkey = MatKey {
            material_id: inst.material_id,
            rgba_q: quantize_rgba(inst.color),
            translucent,
        };
        let entry = inst_groups
            .entry((group_name.clone(), mkey))
            .or_insert_with(|| ExportChunk {
                name: group_name,
                material_id: inst.material_id,
                base_rgba: inst.color,
                translucent,
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                indices: Vec::new(),
            });
        let base_v = entry.positions.len() as u32;
        for &(vp, vn, _) in &UNIT_CUBE_VERTS {
            let wp = model.transform_point(Vec3::new(vp[0], vp[1], vp[2]));
            let wn = Vec3::new(
                inst.col0[0] * vn[0] + inst.col1[0] * vn[1] + inst.col2[0] * vn[2],
                inst.col0[1] * vn[0] + inst.col1[1] * vn[1] + inst.col2[1] * vn[2],
                inst.col0[2] * vn[0] + inst.col1[2] * vn[1] + inst.col2[2] * vn[2],
            )
            .normalized();
            entry.positions.push(convert_pos([wp.x, wp.y, wp.z], y_up));
            entry.normals.push(convert_norm([wn.x, wn.y, wn.z], y_up));
            entry.uvs.push([vp[0] + 0.5, vp[1] + 0.5]);
        }
        for &idx in &UNIT_CUBE_INDICES {
            entry.indices.push(base_v + idx);
        }
    }
    chunks.extend(inst_groups.into_values());
    chunks
}

fn build_gltf_payload(
    scene: &Scene3D,
) -> Result<(serde_json::Value, Vec<u8>, MeshExportStats), String> {
    let chunks = collect_chunks(scene, true);
    if chunks.is_empty() {
        return Err("Cena 3D vazia — não há geometria para exportar.".to_owned());
    }

    // Deduplicate PBR materials.
    let mut mat_map: BTreeMap<MatKey, usize> = BTreeMap::new();
    let mut materials_json = Vec::new();
    for ch in &chunks {
        let key = MatKey {
            material_id: ch.material_id,
            rgba_q: quantize_rgba(ch.base_rgba),
            translucent: ch.translucent,
        };
        if mat_map.contains_key(&key) {
            continue;
        }
        let idx = materials_json.len();
        mat_map.insert(key, idx);
        let pbr = PbrProperties::for_material_id(ch.material_id);
        let mut mat = json!({
            "name": format!("TrazoMat_{}_{}", ch.material_id, idx),
            "pbrMetallicRoughness": {
                "baseColorFactor": [
                    ch.base_rgba[0].clamp(0.0, 1.0),
                    ch.base_rgba[1].clamp(0.0, 1.0),
                    ch.base_rgba[2].clamp(0.0, 1.0),
                    ch.base_rgba[3].clamp(0.0, 1.0)
                ],
                "metallicFactor": pbr.metallic.clamp(0.0, 1.0),
                "roughnessFactor": pbr.roughness.clamp(0.05, 1.0)
            },
            "doubleSided": true
        });
        if ch.translucent
            && let Some(obj) = mat.as_object_mut()
        {
            obj.insert("alphaMode".to_owned(), json!("BLEND"));
        }
        materials_json.push(mat);
    }

    let mut bin: Vec<u8> = Vec::new();
    let mut buffer_views = Vec::new();
    let mut accessors = Vec::new();
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();
    let mut total_verts = 0usize;
    let mut total_tris = 0usize;

    let pad4 = |buf: &mut Vec<u8>| {
        while !buf.len().is_multiple_of(4) {
            buf.push(0);
        }
    };

    for ch in &chunks {
        let key = MatKey {
            material_id: ch.material_id,
            rgba_q: quantize_rgba(ch.base_rgba),
            translucent: ch.translucent,
        };
        let mat_idx = mat_map.get(&key).copied().unwrap_or(0);

        // Positions (VEC3 f32) with exact min/max bounds required by glTF 2.0 spec.
        pad4(&mut bin);
        let pos_offset = bin.len();
        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        for p in &ch.positions {
            for k in 0..3 {
                min_p[k] = min_p[k].min(p[k]);
                max_p[k] = max_p[k].max(p[k]);
                bin.extend_from_slice(&p[k].to_le_bytes());
            }
        }
        let pos_len = bin.len() - pos_offset;
        let pos_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": pos_offset,
            "byteLength": pos_len,
            "target": 34962
        }));
        let pos_acc = accessors.len();
        accessors.push(json!({
            "bufferView": pos_bv,
            "componentType": 5126,
            "count": ch.positions.len(),
            "type": "VEC3",
            "min": min_p,
            "max": max_p
        }));

        // Normals (VEC3 f32).
        pad4(&mut bin);
        let nrm_offset = bin.len();
        for n in &ch.normals {
            for c in n {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let nrm_len = bin.len() - nrm_offset;
        let nrm_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": nrm_offset,
            "byteLength": nrm_len,
            "target": 34962
        }));
        let nrm_acc = accessors.len();
        accessors.push(json!({
            "bufferView": nrm_bv,
            "componentType": 5126,
            "count": ch.normals.len(),
            "type": "VEC3"
        }));

        // UVs (VEC2 f32).
        pad4(&mut bin);
        let uv_offset = bin.len();
        for uv in &ch.uvs {
            bin.extend_from_slice(&uv[0].to_le_bytes());
            bin.extend_from_slice(&uv[1].to_le_bytes());
        }
        let uv_len = bin.len() - uv_offset;
        let uv_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": uv_offset,
            "byteLength": uv_len,
            "target": 34962
        }));
        let uv_acc = accessors.len();
        accessors.push(json!({
            "bufferView": uv_bv,
            "componentType": 5126,
            "count": ch.uvs.len(),
            "type": "VEC2"
        }));

        // Indices (SCALAR u32).
        pad4(&mut bin);
        let idx_offset = bin.len();
        for &i in &ch.indices {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        let idx_len = bin.len() - idx_offset;
        let idx_bv = buffer_views.len();
        buffer_views.push(json!({
            "buffer": 0,
            "byteOffset": idx_offset,
            "byteLength": idx_len,
            "target": 34963
        }));
        let idx_acc = accessors.len();
        accessors.push(json!({
            "bufferView": idx_bv,
            "componentType": 5125,
            "count": ch.indices.len(),
            "type": "SCALAR"
        }));

        let mesh_idx = meshes.len();
        meshes.push(json!({
            "name": ch.name,
            "primitives": [{
                "attributes": {
                    "POSITION": pos_acc,
                    "NORMAL": nrm_acc,
                    "TEXCOORD_0": uv_acc
                },
                "indices": idx_acc,
                "material": mat_idx
            }]
        }));
        nodes.push(json!({
            "name": ch.name,
            "mesh": mesh_idx
        }));
        total_verts += ch.positions.len();
        total_tris += ch.indices.len() / 3;
    }

    pad4(&mut bin);
    let node_indices: Vec<usize> = (0..nodes.len()).collect();
    let gltf = json!({
        "asset": {
            "version": "2.0",
            "generator": "Trazo CAD/BIM"
        },
        "scene": 0,
        "scenes": [{
            "name": "TrazoScene",
            "nodes": node_indices
        }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials_json,
        "bufferViews": buffer_views,
        "accessors": accessors,
        "buffers": [{
            "byteLength": bin.len()
        }]
    });

    let stats = MeshExportStats {
        nodes: meshes.len(),
        materials: mat_map.len(),
        vertices: total_verts,
        triangles: total_tris,
    };
    Ok((gltf, bin, stats))
}

/// Exports `scene` to a self-contained binary **glTF 2.0 (`.glb`)** file (4.8).
pub fn export_glb_scene(scene: &Scene3D, path: &Path) -> Result<MeshExportStats, String> {
    let (gltf, bin, stats) = build_gltf_payload(scene)?;
    let mut json_bytes =
        serde_json::to_vec(&gltf).map_err(|e| format!("Falha ao serializar JSON glTF: {e}"))?;
    // glTF 2.0 spec requires JSON chunk padded with ASCII space (0x20) to 4-byte boundary.
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(0x20);
    }

    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total_len);
    // GLB header: magic "glTF", version 2, total byte length.
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    // Chunk 0: JSON.
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    // Chunk 1: BIN.
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&bin);

    std::fs::write(path, out)
        .map_err(|e| format!("Não foi possível gravar GLB em {}: {e}", path.display()))?;
    Ok(stats)
}

/// Exports `scene` to a standalone **glTF 2.0 (`.gltf`)** JSON file with embedded base64 buffer.
pub fn export_gltf_scene(scene: &Scene3D, path: &Path) -> Result<MeshExportStats, String> {
    let (mut gltf, bin, stats) = build_gltf_payload(scene)?;
    let uri = format!(
        "data:application/octet-stream;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bin)
    );
    if let Some(buffers) = gltf.get_mut("buffers").and_then(|v| v.as_array_mut())
        && let Some(first) = buffers.first_mut().and_then(|v| v.as_object_mut())
    {
        first.insert("uri".to_owned(), json!(uri));
    }
    let text = serde_json::to_string_pretty(&gltf)
        .map_err(|e| format!("Falha ao serializar glTF: {e}"))?;
    std::fs::write(path, text)
        .map_err(|e| format!("Não foi possível gravar glTF em {}: {e}", path.display()))?;
    Ok(stats)
}

/// Exports `scene` to **Wavefront OBJ + companion MTL** (`.obj` + `.mtl`) (4.8).
pub fn export_obj_scene(scene: &Scene3D, obj_path: &Path) -> Result<MeshExportStats, String> {
    let chunks = collect_chunks(scene, true);
    if chunks.is_empty() {
        return Err("Cena 3D vazia — não há geometria para exportar.".to_owned());
    }
    let mtl_path = obj_path.with_extension("mtl");
    let mtl_name = mtl_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("trazo.mtl");

    let mut obj = String::with_capacity(chunks.len() * 1024);
    let mut mtl = String::with_capacity(1024);
    let _ = writeln!(obj, "# Exported by Trazo CAD/BIM");
    let _ = writeln!(obj, "mtllib {mtl_name}");
    let _ = writeln!(mtl, "# Material Library exported by Trazo CAD/BIM");

    let mut mat_map: BTreeMap<MatKey, String> = BTreeMap::new();
    let mut v_offset = 1u32;
    let mut total_verts = 0usize;
    let mut total_tris = 0usize;

    for ch in &chunks {
        let key = MatKey {
            material_id: ch.material_id,
            rgba_q: quantize_rgba(ch.base_rgba),
            translucent: ch.translucent,
        };
        let mat_name = mat_map
            .entry(key)
            .or_insert_with(|| {
                let name = format!(
                    "mat_{}_{:02x}{:02x}{:02x}",
                    ch.material_id, key.rgba_q[0], key.rgba_q[1], key.rgba_q[2]
                );
                let pbr = PbrProperties::for_material_id(ch.material_id);
                let ns = ((1.0 - pbr.roughness).clamp(0.05, 1.0) * 180.0).max(8.0);
                let spec = 0.08 + 0.55 * (1.0 - pbr.roughness) + 0.35 * pbr.metallic;
                let _ = writeln!(mtl, "\nnewmtl {name}");
                let _ = writeln!(
                    mtl,
                    "Kd {:.4} {:.4} {:.4}",
                    ch.base_rgba[0], ch.base_rgba[1], ch.base_rgba[2]
                );
                let _ = writeln!(mtl, "Ks {:.4} {:.4} {:.4}", spec, spec, spec);
                let _ = writeln!(mtl, "Ns {:.1}", ns);
                let _ = writeln!(mtl, "Ni {:.2}", pbr.ior);
                let _ = writeln!(mtl, "d {:.4}", ch.base_rgba[3].clamp(0.05, 1.0));
                name
            })
            .clone();

        let _ = writeln!(obj, "\no {}", ch.name);
        let _ = writeln!(obj, "usemtl {mat_name}");
        for p in &ch.positions {
            let _ = writeln!(obj, "v {:.5} {:.5} {:.5}", p[0], p[1], p[2]);
        }
        for uv in &ch.uvs {
            let _ = writeln!(obj, "vt {:.5} {:.5}", uv[0], uv[1]);
        }
        for n in &ch.normals {
            let _ = writeln!(obj, "vn {:.5} {:.5} {:.5}", n[0], n[1], n[2]);
        }
        for tri in ch.indices.as_chunks::<3>().0 {
            let i0 = v_offset + tri[0];
            let i1 = v_offset + tri[1];
            let i2 = v_offset + tri[2];
            let _ = writeln!(obj, "f {i0}/{i0}/{i0} {i1}/{i1}/{i1} {i2}/{i2}/{i2}");
        }
        v_offset += ch.positions.len() as u32;
        total_verts += ch.positions.len();
        total_tris += ch.indices.len() / 3;
    }

    std::fs::write(obj_path, obj)
        .map_err(|e| format!("Não foi possível gravar OBJ em {}: {e}", obj_path.display()))?;
    std::fs::write(&mtl_path, mtl)
        .map_err(|e| format!("Não foi possível gravar MTL em {}: {e}", mtl_path.display()))?;
    Ok(MeshExportStats {
        nodes: chunks.len(),
        materials: mat_map.len(),
        vertices: total_verts,
        triangles: total_tris,
    })
}

/// Exports `scene` to a watertight little-endian **Binary STL** file for 3D printing (4.8).
pub fn export_stl_scene(scene: &Scene3D, path: &Path) -> Result<MeshExportStats, String> {
    let chunks = collect_chunks(scene, false); // Z-up native for 3D slicers!
    let mut tris: Vec<([f32; 3], [f32; 3], [f32; 3])> = Vec::new();
    let mut total_verts = 0usize;
    for ch in &chunks {
        total_verts += ch.positions.len();
        for tri in ch.indices.as_chunks::<3>().0 {
            let a = ch.positions[tri[0] as usize];
            let b = ch.positions[tri[1] as usize];
            let c = ch.positions[tri[2] as usize];
            // Skip degenerate zero-area triangles to keep slicers happy.
            let ab = Vec3::new(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
            let ac = Vec3::new(c[0] - a[0], c[1] - a[1], c[2] - a[2]);
            if ab.cross(ac).length() > 1e-8 {
                tris.push((a, b, c));
            }
        }
    }
    if tris.is_empty() {
        return Err("Cena 3D vazia — não há triângulos válidos para exportar em STL.".to_owned());
    }

    let mut out = Vec::with_capacity(84 + tris.len() * 50);
    let mut header = [0u8; 80];
    let banner = b"Trazo 3D CAD/BIM Binary STL (units: metres, Z-up)";
    header[..banner.len()].copy_from_slice(banner);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());

    for (a, b, c) in &tris {
        let ab = Vec3::new(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
        let ac = Vec3::new(c[0] - a[0], c[1] - a[1], c[2] - a[2]);
        let n = ab.cross(ac).normalized();
        for f in [
            n.x, n.y, n.z, a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2],
        ] {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }

    std::fs::write(path, out)
        .map_err(|e| format!("Não foi possível gravar STL em {}: {e}", path.display()))?;
    Ok(MeshExportStats {
        nodes: chunks.len(),
        materials: 0,
        vertices: total_verts,
        triangles: tris.len(),
    })
}

/// Convenience wrappers exporting directly from a [`Project`] under `filter`.
pub fn export_project_glb(
    project: &Project,
    filter: DisciplineFilter3D,
    path: &Path,
) -> Result<MeshExportStats, String> {
    let scene = Scene3D::build(project, filter);
    export_glb_scene(&scene, path)
}

pub fn export_project_gltf(
    project: &Project,
    filter: DisciplineFilter3D,
    path: &Path,
) -> Result<MeshExportStats, String> {
    let scene = Scene3D::build(project, filter);
    export_gltf_scene(&scene, path)
}

pub fn export_project_obj(
    project: &Project,
    filter: DisciplineFilter3D,
    path: &Path,
) -> Result<MeshExportStats, String> {
    let scene = Scene3D::build(project, filter);
    export_obj_scene(&scene, path)
}

pub fn export_project_stl(
    project: &Project,
    filter: DisciplineFilter3D,
    path: &Path,
) -> Result<MeshExportStats, String> {
    let scene = Scene3D::build(project, filter);
    export_stl_scene(&scene, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixtures::FixtureKind;
    use crate::domain::geometry::Point;
    use crate::domain::model::OpeningKind;

    #[test]
    fn each_material_of_a_fragment_is_exported_as_its_own() {
        use crate::domain::view3d::Vertex3D;
        let mut p = Project::default();
        p.add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        let mut scene = Scene3D::build(&p, DisciplineFilter3D::All);
        let key = *scene.fragments.keys().next().unwrap();
        let base = fragment_name(key);
        // Two triangles of one fragment, in two materials and colours.
        let vertex = |x: f32, material_id: u32, color: [f32; 4]| Vertex3D {
            pos: [x, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            color,
            plane_id: 0,
            material_id,
        };
        let (red, blue) = ([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]);
        let fragment = scene.fragments.get_mut(&key).unwrap();
        fragment.opaque_verts = vec![
            vertex(0.0, 3, red),
            vertex(1.0, 3, red),
            vertex(2.0, 3, red),
            vertex(5.0, 7, blue),
            vertex(6.0, 7, blue),
            vertex(7.0, 7, blue),
        ];
        fragment.opaque_indices = vec![0, 1, 2, 3, 4, 5];
        fragment.translucent_verts.clear();
        fragment.translucent_indices.clear();

        let chunks: Vec<ExportChunk> = collect_chunks(&scene, false)
            .into_iter()
            .filter(|c| c.name == format!("{base}_1") || c.name == format!("{base}_2"))
            .collect();
        // The second triangle used to take the first one's material.
        let found: Vec<(u32, [f32; 4], usize)> = chunks
            .iter()
            .map(|c| (c.material_id, c.base_rgba, c.positions.len()))
            .collect();
        assert_eq!(found, [(3, red, 3), (7, blue, 3)]);
        assert!(chunks.iter().all(|c| c.indices == [0, 1, 2]));
    }

    #[test]
    fn exports_valid_glb_gltf_obj_mtl_and_binary_stl_from_project() {
        let mut p = Project::default();
        p.add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        let w = p.walls[0].id;
        p.add_opening_sized(w, OpeningKind::Window, 0.5, Some(1.4))
            .unwrap();
        p.add_fixture(FixtureKind::Sofa, Point::new(2.5, 2.0), 2.0, 0.9, 0)
            .unwrap();

        let dir = std::env::temp_dir().join("trazo-mesh-export-test-48");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Binary glTF 2.0 (.glb)
        let glb_path = dir.join("casa.glb");
        let glb_stats = export_project_glb(&p, DisciplineFilter3D::All, &glb_path).unwrap();
        assert!(glb_stats.nodes >= 4);
        assert!(glb_stats.materials >= 2);
        assert!(glb_stats.triangles > 30);
        let glb_bytes = std::fs::read(&glb_path).unwrap();
        assert_eq!(&glb_bytes[0..4], b"glTF");
        let version = u32::from_le_bytes(glb_bytes[4..8].try_into().unwrap());
        assert_eq!(version, 2);
        let total_len = u32::from_le_bytes(glb_bytes[8..12].try_into().unwrap()) as usize;
        assert_eq!(total_len, glb_bytes.len());

        // 2. JSON glTF 2.0 (.gltf)
        let gltf_path = dir.join("casa.gltf");
        export_project_gltf(&p, DisciplineFilter3D::All, &gltf_path).unwrap();
        let gltf_val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&gltf_path).unwrap()).unwrap();
        assert_eq!(gltf_val["asset"]["version"], "2.0");
        assert!(
            gltf_val["buffers"][0]["uri"]
                .as_str()
                .unwrap()
                .starts_with("data:application/octet-stream;base64,")
        );

        // 3. Wavefront OBJ + MTL
        let obj_path = dir.join("casa.obj");
        let obj_stats = export_project_obj(&p, DisciplineFilter3D::All, &obj_path).unwrap();
        assert_eq!(obj_stats.triangles, glb_stats.triangles);
        let obj_txt = std::fs::read_to_string(&obj_path).unwrap();
        let mtl_txt = std::fs::read_to_string(dir.join("casa.mtl")).unwrap();
        assert!(obj_txt.contains("mtllib casa.mtl"));
        assert!(obj_txt.contains("o Wall_"));
        assert!(mtl_txt.contains("newmtl "));

        // 4. Watertight Binary STL
        let stl_path = dir.join("casa.stl");
        let stl_stats = export_project_stl(&p, DisciplineFilter3D::All, &stl_path).unwrap();
        let stl_bytes = std::fs::read(&stl_path).unwrap();
        let tri_count = u32::from_le_bytes(stl_bytes[80..84].try_into().unwrap()) as usize;
        assert_eq!(tri_count, stl_stats.triangles);
        assert_eq!(stl_bytes.len(), 84 + tri_count * 50);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
