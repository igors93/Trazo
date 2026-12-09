//! Real-geometry IFC2x3 / IFC4 / IFC4.3 importer (T-44, #86).
//!
//! Extracts geometry from actual STEP representation items (extrusions, swept
//! disks, revolutions, Brep/tessellated solids, mapped items, booleans and axis
//! curves), evaluates hierarchical `IfcLocalPlacement` transforms, honours
//! length units (SI prefixes & imperial conversion units), restores multi-storey
//! spatial trees, classifies elements, imports georeferencing (`IfcMapConversion`
//! or IFC2x3 `Pset_MapConversion`), and preserves external property sets
//! (Eberick, TQS, Revit, ArchiCAD) keyed by element UUID for lossless round-trip.

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::circulation::{
    CirculationElement, CirculationKind, RailingSide, StairDetails, StairShape,
};
use crate::domain::classification::{AssignmentOrigin, ClassificationSystem, ClassificationTarget};
use crate::domain::element::Element;
use crate::domain::fixtures::{Fixture, FixtureKind};
use crate::domain::floors::{FloorLevel, FloorPlanData};
use crate::domain::geometry::Point;
use crate::domain::georef::{Crs, GeoSite};
use crate::domain::guid::Guid;
use crate::domain::model::{Opening, OpeningKind, Project, Room, Wall};
use crate::domain::openings::{DoorType, WindowType};
use crate::domain::parameters::ExternalPropertySet;
use crate::domain::roof::{Roof, RoofSide, RoofStyle};
use crate::domain::runs::{Justify, Run, RunKind, RunProfile, RunType, SectionShapeKind};
use crate::domain::wall_layers::{WallAssembly, WallLayer, WallLayerRole};
use crate::io::memory::MemoryBudget;

use super::step::{MAX_STEP_DEPTH, StepDocument, StepEntity, StepValue};
use super::{IfcImportOptions, IfcImportReport};

/// 3D affine transform: `p_world = rot * p_local + origin` (columns are X, Y, Z axes).
#[derive(Clone, Copy, Debug)]
struct Transform3 {
    /// Column 0 (local X axis in parent/world space).
    x: [f64; 3],
    /// Column 1 (local Y axis in parent/world space).
    y: [f64; 3],
    /// Column 2 (local Z axis in parent/world space).
    z: [f64; 3],
    /// Translation in metres.
    origin: [f64; 3],
}

impl Default for Transform3 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform3 {
    const IDENTITY: Self = Self {
        x: [1.0, 0.0, 0.0],
        y: [0.0, 1.0, 0.0],
        z: [0.0, 0.0, 1.0],
        origin: [0.0, 0.0, 0.0],
    };

    fn point(&self, p: [f64; 3]) -> [f64; 3] {
        [
            self.origin[0] + self.x[0] * p[0] + self.y[0] * p[1] + self.z[0] * p[2],
            self.origin[1] + self.x[1] * p[0] + self.y[1] * p[1] + self.z[1] * p[2],
            self.origin[2] + self.x[2] * p[0] + self.y[2] * p[1] + self.z[2] * p[2],
        ]
    }

    fn vec(&self, v: [f64; 3]) -> [f64; 3] {
        [
            self.x[0] * v[0] + self.y[0] * v[1] + self.z[0] * v[2],
            self.x[1] * v[0] + self.y[1] * v[1] + self.z[1] * v[2],
            self.x[2] * v[0] + self.y[2] * v[1] + self.z[2] * v[2],
        ]
    }

    /// Composes `self` (parent) * `child` (local).
    fn mul(&self, child: &Self) -> Self {
        Self {
            x: self.vec(child.x),
            y: self.vec(child.y),
            z: self.vec(child.z),
            origin: self.point(child.origin),
        }
    }
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-12 && len.is_finite() {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale3(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn len3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// Converts IFC plan `(x, y)` (Y-up) into Trazo plan `Point(x, -y)` (Y-down).
fn ifc_xy_to_trazo(x: f64, y: f64) -> Point {
    Point::new(x, -y)
}

/// Detected profile section from an extruded/swept geometry item.
#[derive(Clone, Debug)]
struct ExtractedProfile {
    /// 2D vertices in local profile coordinates (metres).
    points_2d: Vec<[f64; 2]>,
    width_m: f64,
    depth_m: f64,
    round: bool,
    steel: Option<RunProfile>,
}

/// Extracted 3D world-space geometry of an IFC product.
#[derive(Clone, Debug, Default)]
struct ExtractedGeom {
    /// All sampled 3D vertices in world IFC metres.
    vertices: Vec<[f64; 3]>,
    /// Extracted 2D horizontal footprint polygon in IFC `(x, y)` metres (if available).
    footprint: Vec<[f64; 2]>,
    /// Extracted 3D centerline/axis polyline in world IFC metres (from `Axis`, `SweptDiskSolid` or extrusion spine).
    axis_3d: Vec<[f64; 3]>,
    /// Primary extrusion or sweep section dimensions `(width_m, depth_m, round, optional steel profile)`.
    section: Option<(f64, f64, bool, Option<RunProfile>)>,
    /// Local product placement in world IFC metres.
    placement: Transform3,
    min: [f64; 3],
    max: [f64; 3],
    has_bounds: bool,
}

impl ExtractedGeom {
    fn new(placement: Transform3) -> Self {
        Self {
            vertices: Vec::new(),
            footprint: Vec::new(),
            axis_3d: Vec::new(),
            section: None,
            placement,
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
            has_bounds: false,
        }
    }

    fn push_vertex(&mut self, p: [f64; 3]) {
        if !(p[0].is_finite() && p[1].is_finite() && p[2].is_finite()) {
            return;
        }
        self.min[0] = self.min[0].min(p[0]);
        self.min[1] = self.min[1].min(p[1]);
        self.min[2] = self.min[2].min(p[2]);
        self.max[0] = self.max[0].max(p[0]);
        self.max[1] = self.max[1].max(p[1]);
        self.max[2] = self.max[2].max(p[2]);
        self.has_bounds = true;
        self.vertices.push(p);
    }

    fn size(&self) -> [f64; 3] {
        if self.has_bounds {
            [
                (self.max[0] - self.min[0]).max(0.0),
                (self.max[1] - self.min[1]).max(0.0),
                (self.max[2] - self.min[2]).max(0.0),
            ]
        } else {
            [0.0, 0.0, 0.0]
        }
    }

    fn center(&self) -> [f64; 3] {
        if self.has_bounds {
            [
                (self.min[0] + self.max[0]) * 0.5,
                (self.min[1] + self.max[1]) * 0.5,
                (self.min[2] + self.max[2]) * 0.5,
            ]
        } else {
            self.placement.origin
        }
    }
}

/// Property-set list attached to one IFC product: `(pset_name, properties)`.
type ProductPsets = Vec<(String, BTreeMap<String, String>)>;

/// Pre-indexed IFC lookup tables built once per document.
struct IfcContext<'a> {
    doc: &'a StepDocument,
    scale_to_m: f64,
    unit_label: String,
    /// `product_id -> Vec<(pset_name, BTreeMap<prop_name, String>)>`
    psets: BTreeMap<u64, ProductPsets>,
    /// `product_id -> Vec<(system_name, code, title)>`
    classifications: BTreeMap<u64, Vec<(String, String, String)>>,
    /// `product_id -> material_entity_id`
    materials: BTreeMap<u64, u64>,
    /// `product_id -> system_name`
    systems: BTreeMap<u64, String>,
    /// `opening_id -> host_wall_id` (from `IFCRELVOIDSELEMENT`)
    opening_host: BTreeMap<u64, u64>,
    /// `filling_id (door/window) -> opening_id` (from `IFCRELFILLSELEMENT`)
    filling_opening: BTreeMap<u64, u64>,
    /// `element_id -> storey_id` (from `IFCRELCONTAINEDINSPATIALSTRUCTURE` & `IFCRELAGGREGATES`)
    element_storey: BTreeMap<u64, u64>,
    /// `storey_id -> elevation_m`
    storey_elevations: BTreeMap<u64, f64>,
    /// `element_id -> type_entity_id` (from `IFCRELDEFINESBYTYPE`, e.g. `IfcDoorType`, `IfcWindowType`)
    element_type: BTreeMap<u64, u64>,
}

impl<'a> IfcContext<'a> {
    fn build(doc: &'a StepDocument) -> Self {
        let (scale_to_m, unit_label) = detect_length_unit(doc);
        let mut ctx = Self {
            doc,
            scale_to_m,
            unit_label,
            psets: BTreeMap::new(),
            classifications: BTreeMap::new(),
            materials: BTreeMap::new(),
            systems: BTreeMap::new(),
            opening_host: BTreeMap::new(),
            filling_opening: BTreeMap::new(),
            element_storey: BTreeMap::new(),
            storey_elevations: BTreeMap::new(),
            element_type: BTreeMap::new(),
        };
        ctx.index_relationships();
        ctx
    }

    fn index_relationships(&mut self) {
        // Storeys & elevations.
        for st in self.doc.entities_of("IFCBUILDINGSTOREY") {
            let elev = st
                .arg_f64(9)
                .map(|v| v * self.scale_to_m)
                .unwrap_or_else(|| {
                    st.arg_ref(5)
                        .map(|p| self.eval_placement(p, 0).origin[2])
                        .unwrap_or(0.0)
                });
            self.storey_elevations.insert(st.id, elev);
        }

        // Spatial containment: storey -> contained products.
        for rel in self.doc.entities_of("IFCRELCONTAINEDINSPATIALSTRUCTURE") {
            let Some(struct_id) = rel.arg_ref(5) else {
                continue;
            };
            let target_storey = self.resolve_storey_id(struct_id);
            if let (Some(st_id), Some(items)) = (target_storey, rel.arg_list(4)) {
                for item in items {
                    if let Some(eid) = item.as_ref() {
                        self.element_storey.insert(eid, st_id);
                    }
                }
            }
        }

        // Spatial aggregation: storey -> IfcSpace, or parent -> child products.
        for rel in self.doc.entities_of("IFCRELAGGREGATES") {
            let Some(parent_id) = rel.arg_ref(4) else {
                continue;
            };
            if self.storey_elevations.contains_key(&parent_id)
                && let Some(children) = rel.arg_list(5)
            {
                for child in children {
                    if let Some(cid) = child.as_ref() {
                        self.element_storey.entry(cid).or_insert(parent_id);
                    }
                }
            }
        }
        // Second pass for objects contained in IfcSpace (space -> storey).
        for rel in self.doc.entities_of("IFCRELCONTAINEDINSPATIALSTRUCTURE") {
            let Some(struct_id) = rel.arg_ref(5) else {
                continue;
            };
            if let Some(&st_id) = self.element_storey.get(&struct_id)
                && let Some(items) = rel.arg_list(4)
            {
                for item in items {
                    if let Some(eid) = item.as_ref() {
                        self.element_storey.entry(eid).or_insert(st_id);
                    }
                }
            }
        }

        // Voids & Fills.
        for rel in self.doc.entities_of("IFCRELVOIDSELEMENT") {
            if let (Some(host_id), Some(opening_id)) = (rel.arg_ref(4), rel.arg_ref(5)) {
                self.opening_host.insert(opening_id, host_id);
            }
        }
        for rel in self.doc.entities_of("IFCRELFILLSELEMENT") {
            if let (Some(opening_id), Some(filling_id)) = (rel.arg_ref(4), rel.arg_ref(5)) {
                self.filling_opening.insert(filling_id, opening_id);
            }
        }
        // Type definitions (`IFCRELDEFINESBYTYPE` -> `IfcDoorType`, `IfcWindowType`, etc.).
        for rel in self.doc.entities_of("IFCRELDEFINESBYTYPE") {
            if let (Some(objs), Some(type_id)) = (rel.arg_list(4), rel.arg_ref(5)) {
                for o in objs {
                    if let Some(oid) = o.as_ref() {
                        self.element_type.insert(oid, type_id);
                    }
                }
            }
        }

        // Property Sets (`IFCRELDEFINESBYPROPERTIES`).
        for rel in self.doc.entities_of("IFCRELDEFINESBYPROPERTIES") {
            let Some(pset_ref) = rel.arg_ref(5) else {
                continue;
            };
            let Some(pset_ent) = self.doc.get(pset_ref) else {
                continue;
            };
            if pset_ent.kind != "IFCPROPERTYSET" {
                continue;
            }
            let pset_name = pset_ent
                .arg_str(2)
                .unwrap_or("Pset_Unknown")
                .trim()
                .to_owned();
            let mut props = BTreeMap::new();
            if let Some(prop_refs) = pset_ent.arg_list(4) {
                for pr in prop_refs {
                    let Some(pid) = pr.as_ref() else { continue };
                    let Some(pe) = self.doc.get(pid) else {
                        continue;
                    };
                    let Some(pname) = pe.arg_str(0) else { continue };
                    let val_opt = match pe.kind.as_str() {
                        "IFCPROPERTYSINGLEVALUE" => {
                            pe.arg(2).and_then(StepValue::to_display_string)
                        }
                        "IFCPROPERTYENUMERATEDVALUE" => {
                            pe.arg(2).and_then(StepValue::to_display_string)
                        }
                        "IFCPROPERTYLISTVALUE" => pe.arg(2).and_then(StepValue::to_display_string),
                        "IFCPROPERTYBOUNDEDVALUE" => pe
                            .arg(2)
                            .and_then(StepValue::to_display_string)
                            .or_else(|| pe.arg(3).and_then(StepValue::to_display_string)),
                        _ => None,
                    };
                    if let Some(val) = val_opt {
                        props.insert(pname.to_owned(), val);
                    }
                }
            }
            if props.is_empty() {
                continue;
            }
            if let Some(objs) = rel.arg_list(4) {
                for o in objs {
                    if let Some(oid) = o.as_ref() {
                        self.psets
                            .entry(oid)
                            .or_default()
                            .push((pset_name.clone(), props.clone()));
                    }
                }
            }
        }

        // Materials (`IFCRELASSOCIATESMATERIAL`).
        for rel in self.doc.entities_of("IFCRELASSOCIATESMATERIAL") {
            let Some(mat_id) = rel.arg_ref(5) else {
                continue;
            };
            if let Some(objs) = rel.arg_list(4) {
                for o in objs {
                    if let Some(oid) = o.as_ref() {
                        self.materials.insert(oid, mat_id);
                    }
                }
            }
        }

        // Classifications (`IFCRELASSOCIATESCLASSIFICATION`).
        for rel in self.doc.entities_of("IFCRELASSOCIATESCLASSIFICATION") {
            let Some(cls_ref_id) = rel.arg_ref(5) else {
                continue;
            };
            let Some(cls_ref) = self.doc.get(cls_ref_id) else {
                continue;
            };
            let (sys_name, code, title) = if cls_ref.kind == "IFCCLASSIFICATIONREFERENCE" {
                let code = cls_ref.arg_str(1).unwrap_or("").trim().to_owned();
                let title = cls_ref.arg_str(2).unwrap_or("").trim().to_owned();
                let sys_name = cls_ref
                    .arg_ref(3)
                    .and_then(|cid| self.resolve_classification_name(cid, 0))
                    .unwrap_or_else(|| "Custom".to_owned());
                (sys_name, code, title)
            } else if cls_ref.kind == "IFCCLASSIFICATION" {
                let name = cls_ref.arg_str(3).unwrap_or("Custom").trim().to_owned();
                (name.clone(), name.clone(), name)
            } else {
                continue;
            };
            if code.is_empty() {
                continue;
            }
            if let Some(objs) = rel.arg_list(4) {
                for o in objs {
                    if let Some(oid) = o.as_ref() {
                        self.classifications.entry(oid).or_default().push((
                            sys_name.clone(),
                            code.clone(),
                            title.clone(),
                        ));
                    }
                }
            }
        }

        // Systems (`IFCRELASSIGNSTOGROUP`).
        for rel in self.doc.entities_of("IFCRELASSIGNSTOGROUP") {
            let Some(grp_id) = rel.arg_ref(6) else {
                continue;
            };
            let Some(grp) = self.doc.get(grp_id) else {
                continue;
            };
            if !matches!(
                grp.kind.as_str(),
                "IFCSYSTEM" | "IFCDISTRIBUTIONSYSTEM" | "IFCBUILDINGSYSTEM" | "IFCGROUP"
            ) {
                continue;
            }
            let sys_name = grp.arg_str(2).unwrap_or("").trim().to_owned();
            if sys_name.is_empty() {
                continue;
            }
            if let Some(objs) = rel.arg_list(4) {
                for o in objs {
                    if let Some(oid) = o.as_ref() {
                        self.systems.entry(oid).or_insert_with(|| sys_name.clone());
                    }
                }
            }
        }
    }

    fn resolve_storey_id(&self, id: u64) -> Option<u64> {
        if self.storey_elevations.contains_key(&id) {
            return Some(id);
        }
        self.element_storey.get(&id).copied()
    }

    fn resolve_classification_name(&self, id: u64, depth: usize) -> Option<String> {
        if depth >= MAX_STEP_DEPTH {
            return None;
        }
        let ent = self.doc.get(id)?;
        match ent.kind.as_str() {
            "IFCCLASSIFICATION" => ent.arg_str(3).map(str::to_owned),
            "IFCCLASSIFICATIONREFERENCE" => ent
                .arg_ref(3)
                .and_then(|parent| self.resolve_classification_name(parent, depth + 1))
                .or_else(|| ent.arg_str(2).map(str::to_owned)),
            _ => None,
        }
    }

    fn pt3(&self, id: u64) -> Option<[f64; 3]> {
        let ent = self.doc.get(id)?;
        if ent.kind != "IFCCARTESIANPOINT" {
            return None;
        }
        let coords = ent.arg_list(0)?;
        let x = coords.first().and_then(StepValue::as_f64)? * self.scale_to_m;
        let y = coords.get(1).and_then(StepValue::as_f64).unwrap_or(0.0) * self.scale_to_m;
        let z = coords.get(2).and_then(StepValue::as_f64).unwrap_or(0.0) * self.scale_to_m;
        Some([x, y, z])
    }

    fn dir3(&self, id: u64) -> Option<[f64; 3]> {
        let ent = self.doc.get(id)?;
        if ent.kind != "IFCDIRECTION" {
            return None;
        }
        let ratios = ent.arg_list(0)?;
        let x = ratios.first().and_then(StepValue::as_f64)?;
        let y = ratios.get(1).and_then(StepValue::as_f64).unwrap_or(0.0);
        let z = ratios.get(2).and_then(StepValue::as_f64).unwrap_or(0.0);
        Some(norm3([x, y, z]))
    }

    fn eval_axis2(&self, id: u64) -> Transform3 {
        let Some(ent) = self.doc.get(id) else {
            return Transform3::IDENTITY;
        };
        match ent.kind.as_str() {
            "IFCAXIS2PLACEMENT3D" => {
                let origin = ent.arg_ref(0).and_then(|p| self.pt3(p)).unwrap_or([0.0; 3]);
                let z = ent
                    .arg_ref(1)
                    .and_then(|d| self.dir3(d))
                    .unwrap_or([0.0, 0.0, 1.0]);
                let raw_x = ent
                    .arg_ref(2)
                    .and_then(|d| self.dir3(d))
                    .unwrap_or_else(|| {
                        if z[0].abs() < 0.9 {
                            [1.0, 0.0, 0.0]
                        } else {
                            [0.0, 1.0, 0.0]
                        }
                    });
                // Gram-Schmidt orthonormalization so x ⟂ z and y = z × x.
                let proj = dot3(raw_x, z);
                let ortho_x = sub3(raw_x, scale3(z, proj));
                let x = if len3(ortho_x) > 1e-9 {
                    norm3(ortho_x)
                } else if z[0].abs() < 0.9 {
                    norm3(cross3([0.0, 1.0, 0.0], z))
                } else {
                    norm3(cross3([0.0, 0.0, 1.0], z))
                };
                let y = norm3(cross3(z, x));
                Transform3 { x, y, z, origin }
            }
            "IFCAXIS2PLACEMENT2D" => {
                let origin = ent.arg_ref(0).and_then(|p| self.pt3(p)).unwrap_or([0.0; 3]);
                let rx = ent
                    .arg_ref(1)
                    .and_then(|d| self.dir3(d))
                    .unwrap_or([1.0, 0.0, 0.0]);
                let x = norm3([rx[0], rx[1], 0.0]);
                let y = [-x[1], x[0], 0.0];
                Transform3 {
                    x,
                    y,
                    z: [0.0, 0.0, 1.0],
                    origin: [origin[0], origin[1], 0.0],
                }
            }
            _ => Transform3::IDENTITY,
        }
    }

    fn eval_placement(&self, id: u64, depth: usize) -> Transform3 {
        if depth >= MAX_STEP_DEPTH {
            return Transform3::IDENTITY;
        }
        let Some(ent) = self.doc.get(id) else {
            return Transform3::IDENTITY;
        };
        if ent.kind == "IFCLOCALPLACEMENT" {
            let parent = ent
                .arg_ref(0)
                .map(|pid| self.eval_placement(pid, depth + 1))
                .unwrap_or(Transform3::IDENTITY);
            let local = ent
                .arg_ref(1)
                .map(|aid| self.eval_axis2(aid))
                .unwrap_or(Transform3::IDENTITY);
            parent.mul(&local)
        } else {
            self.eval_axis2(id)
        }
    }

    fn eval_cartesian_operator(&self, id: u64) -> Transform3 {
        let Some(ent) = self.doc.get(id) else {
            return Transform3::IDENTITY;
        };
        if !ent.kind.starts_with("IFCCARTESIANTRANSFORMATIONOPERATOR") {
            return Transform3::IDENTITY;
        }
        let is_3d = ent.kind.contains("3D");
        let a1 = ent
            .arg_ref(0)
            .and_then(|d| self.dir3(d))
            .unwrap_or([1.0, 0.0, 0.0]);
        let a2 = ent
            .arg_ref(1)
            .and_then(|d| self.dir3(d))
            .unwrap_or([0.0, 1.0, 0.0]);
        let origin = ent.arg_ref(2).and_then(|p| self.pt3(p)).unwrap_or([0.0; 3]);
        let s1 = ent.arg_f64(3).unwrap_or(1.0);
        let a3 = if is_3d {
            ent.arg_ref(4)
                .and_then(|d| self.dir3(d))
                .unwrap_or_else(|| norm3(cross3(a1, a2)))
        } else {
            [0.0, 0.0, 1.0]
        };
        let s2 = if ent.kind.contains("NONUNIFORM") {
            ent.arg_f64(if is_3d { 5 } else { 4 }).unwrap_or(s1)
        } else {
            s1
        };
        let s3 = if ent.kind.contains("NONUNIFORM") && is_3d {
            ent.arg_f64(6).unwrap_or(s1)
        } else {
            s1
        };
        Transform3 {
            x: scale3(a1, s1),
            y: scale3(a2, s2),
            z: scale3(a3, s3),
            origin,
        }
    }

    fn extract_curve_points(&self, id: u64, depth: usize) -> Vec<[f64; 3]> {
        if depth >= MAX_STEP_DEPTH {
            return Vec::new();
        }
        let Some(ent) = self.doc.get(id) else {
            return Vec::new();
        };
        match ent.kind.as_str() {
            "IFCPOLYLINE" => ent
                .arg_list(0)
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_ref().and_then(|pid| self.pt3(pid)))
                        .collect()
                })
                .unwrap_or_default(),
            "IFCINDEXEDPOLYCURVE" => {
                let Some(plist_id) = ent.arg_ref(0) else {
                    return Vec::new();
                };
                self.extract_point_list(plist_id)
            }
            "IFCTRIMMEDCURVE" => {
                let mut pts = Vec::new();
                for idx in [1, 2] {
                    if let Some(list) = ent.arg_list(idx) {
                        for item in list {
                            if let Some(pid) = item.as_ref()
                                && let Some(p) = self.pt3(pid)
                            {
                                pts.push(p);
                            }
                        }
                    }
                }
                if pts.len() < 2
                    && let Some(basis_id) = ent.arg_ref(0)
                {
                    let basis = self.extract_curve_points(basis_id, depth + 1);
                    if basis.len() >= 2 {
                        return basis;
                    }
                }
                pts
            }
            "IFCCOMPOSITECURVE" => {
                let mut pts = Vec::new();
                if let Some(segs) = ent.arg_list(0) {
                    for seg_v in segs {
                        if let Some(sid) = seg_v.as_ref()
                            && let Some(seg) = self.doc.get(sid)
                            && let Some(cid) = seg.arg_ref(2)
                        {
                            pts.extend(self.extract_curve_points(cid, depth + 1));
                        }
                    }
                }
                pts
            }
            "IFCLINE" => {
                if let (Some(p0), Some(vec_id)) =
                    (ent.arg_ref(0).and_then(|p| self.pt3(p)), ent.arg_ref(1))
                    && let Some(vec_ent) = self.doc.get(vec_id)
                    && let Some(dir) = vec_ent.arg_ref(0).and_then(|d| self.dir3(d))
                {
                    let mag = vec_ent.arg_f64(1).unwrap_or(1.0) * self.scale_to_m;
                    return vec![p0, add3(p0, scale3(dir, mag))];
                }
                Vec::new()
            }
            "IFCCIRCLE" => {
                let xf = ent
                    .arg_ref(0)
                    .map(|aid| self.eval_axis2(aid))
                    .unwrap_or(Transform3::IDENTITY);
                let r = ent.arg_f64(1).unwrap_or(0.1) * self.scale_to_m;
                (0..16)
                    .map(|i| {
                        let a = (i as f64 / 16.0) * std::f64::consts::TAU;
                        xf.point([r * a.cos(), r * a.sin(), 0.0])
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn extract_point_list(&self, id: u64) -> Vec<[f64; 3]> {
        let Some(ent) = self.doc.get(id) else {
            return Vec::new();
        };
        let Some(rows) = ent.arg_list(0) else {
            return Vec::new();
        };
        let mut pts = Vec::with_capacity(rows.len());
        for row in rows {
            if let Some(coords) = row.as_list()
                && let Some(x) = coords.first().and_then(StepValue::as_f64)
            {
                let y = coords.get(1).and_then(StepValue::as_f64).unwrap_or(0.0);
                let z = coords.get(2).and_then(StepValue::as_f64).unwrap_or(0.0);
                pts.push([
                    x * self.scale_to_m,
                    y * self.scale_to_m,
                    z * self.scale_to_m,
                ]);
            }
        }
        pts
    }

    fn extract_profile(&self, id: u64, depth: usize) -> Option<ExtractedProfile> {
        if depth >= MAX_STEP_DEPTH {
            return None;
        }
        let ent = self.doc.get(id)?;
        let pos = ent
            .arg_ref(2)
            .map(|aid| self.eval_axis2(aid))
            .unwrap_or(Transform3::IDENTITY);
        let apply_pos = |pts: Vec<[f64; 2]>| -> Vec<[f64; 2]> {
            pts.into_iter()
                .map(|[px, py]| {
                    let w = pos.point([px, py, 0.0]);
                    [w[0], w[1]]
                })
                .collect()
        };

        match ent.kind.as_str() {
            "IFCRECTANGLEPROFILEDEF" | "IFCRECTANGLEHOLLOWPROFILEDEF" => {
                let xdim = ent.arg_f64(3)? * self.scale_to_m;
                let ydim = ent.arg_f64(4)? * self.scale_to_m;
                let (hx, hy) = (xdim * 0.5, ydim * 0.5);
                let pts = apply_pos(vec![[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]);
                let steel = if ent.kind == "IFCRECTANGLEHOLLOWPROFILEDEF" {
                    let wt = ent.arg_f64(5).unwrap_or(0.004) * self.scale_to_m;
                    Some(RunProfile {
                        shape: SectionShapeKind::Rhs,
                        name: ent.arg_str(1).unwrap_or("RHS").to_owned(),
                        depth_m: ydim,
                        flange_m: xdim,
                        web_thickness_m: wt,
                        flange_thickness_m: wt,
                        turned: false,
                    })
                } else {
                    None
                };
                Some(ExtractedProfile {
                    points_2d: pts,
                    width_m: xdim,
                    depth_m: ydim,
                    round: false,
                    steel,
                })
            }
            "IFCCIRCLEPROFILEDEF" | "IFCCIRCLEHOLLOWPROFILEDEF" => {
                let r = ent.arg_f64(3)? * self.scale_to_m;
                let d = (r * 2.0).max(0.004);
                let pts = apply_pos(
                    (0..12)
                        .map(|i| {
                            let a = (i as f64 / 12.0) * std::f64::consts::TAU;
                            [r * a.cos(), r * a.sin()]
                        })
                        .collect(),
                );
                let steel = if ent.kind == "IFCCIRCLEHOLLOWPROFILEDEF" {
                    let wt = ent.arg_f64(4).unwrap_or(0.003) * self.scale_to_m;
                    Some(RunProfile {
                        shape: SectionShapeKind::Chs,
                        name: ent.arg_str(1).unwrap_or("CHS").to_owned(),
                        depth_m: d,
                        flange_m: d,
                        web_thickness_m: wt,
                        flange_thickness_m: wt,
                        turned: false,
                    })
                } else {
                    None
                };
                Some(ExtractedProfile {
                    points_2d: pts,
                    width_m: d,
                    depth_m: d,
                    round: true,
                    steel,
                })
            }
            "IFCISHAPEPROFILEDEF" => {
                let w = ent.arg_f64(3)? * self.scale_to_m;
                let h = ent.arg_f64(4)? * self.scale_to_m;
                let tw = ent.arg_f64(5).unwrap_or(0.006) * self.scale_to_m;
                let tf = ent.arg_f64(6).unwrap_or(0.008) * self.scale_to_m;
                let (hx, hy) = (w * 0.5, h * 0.5);
                Some(ExtractedProfile {
                    points_2d: apply_pos(vec![[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]),
                    width_m: w,
                    depth_m: h,
                    round: false,
                    steel: Some(RunProfile {
                        shape: SectionShapeKind::I,
                        name: ent.arg_str(1).unwrap_or("W-Profile").to_owned(),
                        depth_m: h,
                        flange_m: w,
                        web_thickness_m: tw,
                        flange_thickness_m: tf,
                        turned: false,
                    }),
                })
            }
            "IFCUSHAPEPROFILEDEF" => {
                let h = ent.arg_f64(3)? * self.scale_to_m;
                let w = ent.arg_f64(4)? * self.scale_to_m;
                let tw = ent.arg_f64(5).unwrap_or(0.005) * self.scale_to_m;
                let tf = ent.arg_f64(6).unwrap_or(0.007) * self.scale_to_m;
                let (hx, hy) = (w * 0.5, h * 0.5);
                Some(ExtractedProfile {
                    points_2d: apply_pos(vec![[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]),
                    width_m: w,
                    depth_m: h,
                    round: false,
                    steel: Some(RunProfile {
                        shape: SectionShapeKind::U,
                        name: ent.arg_str(1).unwrap_or("U-Profile").to_owned(),
                        depth_m: h,
                        flange_m: w,
                        web_thickness_m: tw,
                        flange_thickness_m: tf,
                        turned: false,
                    }),
                })
            }
            "IFCLSHAPEPROFILEDEF" => {
                let h = ent.arg_f64(3)? * self.scale_to_m;
                let w = ent.arg_f64(4).unwrap_or(h / self.scale_to_m) * self.scale_to_m;
                let t = ent.arg_f64(5).unwrap_or(0.005) * self.scale_to_m;
                let (hx, hy) = (w * 0.5, h * 0.5);
                Some(ExtractedProfile {
                    points_2d: apply_pos(vec![[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]),
                    width_m: w,
                    depth_m: h,
                    round: false,
                    steel: Some(RunProfile {
                        shape: SectionShapeKind::L,
                        name: ent.arg_str(1).unwrap_or("L-Profile").to_owned(),
                        depth_m: h,
                        flange_m: w,
                        web_thickness_m: t,
                        flange_thickness_m: t,
                        turned: false,
                    }),
                })
            }
            "IFCTSHAPEPROFILEDEF" => {
                let h = ent.arg_f64(3)? * self.scale_to_m;
                let w = ent.arg_f64(4)? * self.scale_to_m;
                let tw = ent.arg_f64(5).unwrap_or(0.006) * self.scale_to_m;
                let tf = ent.arg_f64(6).unwrap_or(0.008) * self.scale_to_m;
                let (hx, hy) = (w * 0.5, h * 0.5);
                Some(ExtractedProfile {
                    points_2d: apply_pos(vec![[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]),
                    width_m: w,
                    depth_m: h,
                    round: false,
                    steel: Some(RunProfile {
                        shape: SectionShapeKind::T,
                        name: ent.arg_str(1).unwrap_or("T-Profile").to_owned(),
                        depth_m: h,
                        flange_m: w,
                        web_thickness_m: tw,
                        flange_thickness_m: tf,
                        turned: false,
                    }),
                })
            }
            "IFCARBITRARYCLOSEDPROFILEDEF" | "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
                let curve_id = ent.arg_ref(2)?;
                let curve_pts = self.extract_curve_points(curve_id, depth + 1);
                if curve_pts.len() < 3 {
                    return None;
                }
                let mut pts: Vec<[f64; 2]> = curve_pts.iter().map(|p| [p[0], p[1]]).collect();
                // Drop duplicate closing point if identical.
                if pts.len() >= 4
                    && let (Some(a), Some(b)) = (pts.first(), pts.last())
                    && (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6
                {
                    pts.pop();
                }
                let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
                let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
                for &[px, py] in &pts {
                    min_x = min_x.min(px);
                    max_x = max_x.max(px);
                    min_y = min_y.min(py);
                    max_y = max_y.max(py);
                }
                Some(ExtractedProfile {
                    points_2d: pts,
                    width_m: (max_x - min_x).max(0.01),
                    depth_m: (max_y - min_y).max(0.01),
                    round: false,
                    steel: None,
                })
            }
            "IFCDERIVEDPROFILEDEF" => {
                let parent_id = ent.arg_ref(2)?;
                let mut prof = self.extract_profile(parent_id, depth + 1)?;
                if let Some(op_id) = ent.arg_ref(3) {
                    let xf = self.eval_cartesian_operator(op_id);
                    prof.points_2d = prof
                        .points_2d
                        .into_iter()
                        .map(|[px, py]| {
                            let p = xf.point([px, py, 0.0]);
                            [p[0], p[1]]
                        })
                        .collect();
                }
                Some(prof)
            }
            _ => None,
        }
    }

    fn extract_product_geom(&self, product: &StepEntity) -> ExtractedGeom {
        let placement = product
            .arg_ref(5)
            .map(|pid| self.eval_placement(pid, 0))
            .unwrap_or(Transform3::IDENTITY);
        let mut geom = ExtractedGeom::new(placement);
        let Some(rep_id) = product.arg_ref(6) else {
            return geom;
        };
        let Some(rep_ent) = self.doc.get(rep_id) else {
            return geom;
        };
        let Some(reps) = rep_ent.arg_list(2) else {
            return geom;
        };
        for rv in reps {
            let Some(srep_id) = rv.as_ref() else { continue };
            let Some(srep) = self.doc.get(srep_id) else {
                continue;
            };
            if srep.kind != "IFCSHAPEREPRESENTATION" {
                continue;
            }
            let rep_id_str = srep.arg_str(1).unwrap_or("");
            let rep_type = srep.arg_str(2).unwrap_or("");
            let is_axis = rep_id_str.eq_ignore_ascii_case("Axis")
                || rep_type.eq_ignore_ascii_case("Curve2D")
                || rep_type.eq_ignore_ascii_case("Curve3D");
            if let Some(items) = srep.arg_list(3) {
                for item in items {
                    if let Some(iid) = item.as_ref() {
                        if is_axis {
                            let pts = self.extract_curve_points(iid, 0);
                            if pts.len() >= 2 && geom.axis_3d.is_empty() {
                                geom.axis_3d =
                                    pts.into_iter().map(|p| placement.point(p)).collect();
                            }
                        } else {
                            self.extract_rep_item(iid, &placement, &mut geom, 0);
                        }
                    }
                }
            }
        }
        geom
    }

    fn extract_rep_item(
        &self,
        item_id: u64,
        parent_xf: &Transform3,
        out: &mut ExtractedGeom,
        depth: usize,
    ) {
        if depth >= MAX_STEP_DEPTH {
            return;
        }
        let Some(ent) = self.doc.get(item_id) else {
            return;
        };
        match ent.kind.as_str() {
            "IFCEXTRUDEDAREASOLID" => {
                let Some(prof_id) = ent.arg_ref(0) else {
                    return;
                };
                let Some(prof) = self.extract_profile(prof_id, depth + 1) else {
                    return;
                };
                let local_xf = ent
                    .arg_ref(1)
                    .map(|aid| self.eval_axis2(aid))
                    .unwrap_or(Transform3::IDENTITY);
                let dir = ent
                    .arg_ref(2)
                    .and_then(|did| self.dir3(did))
                    .unwrap_or([0.0, 0.0, 1.0]);
                let ext_depth = ent.arg_f64(3).unwrap_or(0.0) * self.scale_to_m;
                let xf = parent_xf.mul(&local_xf);
                let delta = scale3(dir, ext_depth);

                if out.section.is_none() {
                    out.section =
                        Some((prof.width_m, prof.depth_m, prof.round, prof.steel.clone()));
                }

                // Detect extrusion axis in world space (helpful for beams, pipes, conduits).
                let start_w = xf.point([0.0, 0.0, 0.0]);
                let end_w = xf.point(delta);
                let world_dir = sub3(end_w, start_w);
                if out.axis_3d.is_empty() && len3(world_dir) > 0.01 {
                    let horiz = world_dir[0].hypot(world_dir[1]);
                    if horiz > world_dir[2].abs() * 0.1
                        || len3(world_dir) > prof.width_m.max(prof.depth_m)
                    {
                        out.axis_3d = vec![start_w, end_w];
                    }
                }

                // Sample base & top profile polygons in world space.
                let mut base_xy = Vec::with_capacity(prof.points_2d.len());
                for &[px, py] in &prof.points_2d {
                    let b = xf.point([px, py, 0.0]);
                    let t = xf.point([px + delta[0], py + delta[1], delta[2]]);
                    out.push_vertex(b);
                    out.push_vertex(t);
                    base_xy.push([b[0], b[1]]);
                }
                // Record horizontal footprint when extrusion is roughly vertical.
                if out.footprint.is_empty()
                    && base_xy.len() >= 3
                    && world_dir[2].abs() >= world_dir[0].hypot(world_dir[1]) * 0.5
                {
                    out.footprint = base_xy;
                }
            }
            "IFCSWEPTDISKSOLID" => {
                let Some(curve_id) = ent.arg_ref(0) else {
                    return;
                };
                let radius = ent.arg_f64(1).unwrap_or(0.0125) * self.scale_to_m;
                let diam = (radius * 2.0).max(0.004);
                let pts = self.extract_curve_points(curve_id, depth + 1);
                if pts.len() >= 2 {
                    let world_pts: Vec<[f64; 3]> =
                        pts.into_iter().map(|p| parent_xf.point(p)).collect();
                    for &p in &world_pts {
                        out.push_vertex([p[0] - radius, p[1] - radius, p[2] - radius]);
                        out.push_vertex([p[0] + radius, p[1] + radius, p[2] + radius]);
                    }
                    if out.axis_3d.is_empty() {
                        out.axis_3d = world_pts;
                    }
                    if out.section.is_none() {
                        out.section = Some((diam, diam, true, None));
                    }
                }
            }
            "IFCREVOLVEDAREASOLID" => {
                let Some(prof_id) = ent.arg_ref(0) else {
                    return;
                };
                let Some(prof) = self.extract_profile(prof_id, depth + 1) else {
                    return;
                };
                let local_xf = ent
                    .arg_ref(1)
                    .map(|aid| self.eval_axis2(aid))
                    .unwrap_or(Transform3::IDENTITY);
                let angle = ent.arg_f64(3).unwrap_or(std::f64::consts::TAU);
                let xf = parent_xf.mul(&local_xf);
                let steps = 8usize;
                for s in 0..=steps {
                    let a = angle * (s as f64 / steps as f64);
                    let (sa, ca) = a.sin_cos();
                    for &[px, py] in &prof.points_2d {
                        // Approximate revolution around local Y axis.
                        let p = xf.point([px * ca, py, px * sa]);
                        out.push_vertex(p);
                    }
                }
            }
            "IFCFACETEDBREP" | "IFCADVANCEDBREP" => {
                if let Some(shell_id) = ent.arg_ref(0) {
                    self.extract_shell(shell_id, parent_xf, out, depth + 1);
                }
            }
            "IFCSHELLBASEDSURFACEMODEL" | "IFCFACEBASEDSURFACEMODEL" => {
                if let Some(shells) = ent.arg_list(0) {
                    for sh in shells {
                        if let Some(sid) = sh.as_ref() {
                            self.extract_shell(sid, parent_xf, out, depth + 1);
                        }
                    }
                }
            }
            "IFCTRIANGULATEDFACESET" | "IFCPOLYGONALFACESET" => {
                if let Some(coords_id) = ent.arg_ref(0) {
                    for p in self.extract_point_list(coords_id) {
                        out.push_vertex(parent_xf.point(p));
                    }
                }
            }
            "IFCMAPPEDITEM" => {
                let Some(src_id) = ent.arg_ref(0) else {
                    return;
                };
                let Some(map_ent) = self.doc.get(src_id) else {
                    return;
                };
                let map_origin = map_ent
                    .arg_ref(0)
                    .map(|aid| self.eval_axis2(aid))
                    .unwrap_or(Transform3::IDENTITY);
                let target_xf = ent
                    .arg_ref(1)
                    .map(|tid| self.eval_cartesian_operator(tid))
                    .unwrap_or(Transform3::IDENTITY);
                let combined = parent_xf.mul(&target_xf).mul(&map_origin);
                if let Some(srep_id) = map_ent.arg_ref(1)
                    && let Some(srep) = self.doc.get(srep_id)
                    && let Some(items) = srep.arg_list(3)
                {
                    for sub in items {
                        if let Some(sid) = sub.as_ref() {
                            self.extract_rep_item(sid, &combined, out, depth + 1);
                        }
                    }
                }
            }
            "IFCBOOLEANCLIPPINGRESULT" | "IFCBOOLEANRESULT" => {
                if let Some(first_id) = ent.arg_ref(1) {
                    self.extract_rep_item(first_id, parent_xf, out, depth + 1);
                }
            }
            "IFCBOUNDINGBOX" => {
                let corner = ent
                    .arg_ref(0)
                    .and_then(|pid| self.pt3(pid))
                    .unwrap_or([0.0; 3]);
                let dx = ent.arg_f64(1).unwrap_or(0.0) * self.scale_to_m;
                let dy = ent.arg_f64(2).unwrap_or(0.0) * self.scale_to_m;
                let dz = ent.arg_f64(3).unwrap_or(0.0) * self.scale_to_m;
                for ox in [0.0, dx] {
                    for oy in [0.0, dy] {
                        for oz in [0.0, dz] {
                            out.push_vertex(parent_xf.point([
                                corner[0] + ox,
                                corner[1] + oy,
                                corner[2] + oz,
                            ]));
                        }
                    }
                }
            }
            "IFCPOLYLINE" | "IFCINDEXEDPOLYCURVE" | "IFCTRIMMEDCURVE" | "IFCCOMPOSITECURVE" => {
                let pts = self.extract_curve_points(item_id, depth + 1);
                let world_pts: Vec<[f64; 3]> =
                    pts.into_iter().map(|p| parent_xf.point(p)).collect();
                for &p in &world_pts {
                    out.push_vertex(p);
                }
                if out.axis_3d.is_empty() && world_pts.len() >= 2 {
                    out.axis_3d = world_pts;
                }
            }
            _ => {}
        }
    }

    fn extract_shell(
        &self,
        shell_id: u64,
        parent_xf: &Transform3,
        out: &mut ExtractedGeom,
        depth: usize,
    ) {
        if depth >= MAX_STEP_DEPTH {
            return;
        }
        let Some(shell) = self.doc.get(shell_id) else {
            return;
        };
        let Some(faces) = shell.arg_list(0) else {
            return;
        };
        for fv in faces {
            let Some(fid) = fv.as_ref() else { continue };
            let Some(face) = self.doc.get(fid) else {
                continue;
            };
            let Some(bounds) = face.arg_list(0) else {
                continue;
            };
            for bv in bounds {
                let Some(bid) = bv.as_ref() else { continue };
                let Some(bound) = self.doc.get(bid) else {
                    continue;
                };
                let Some(loop_id) = bound.arg_ref(0) else {
                    continue;
                };
                let Some(ploop) = self.doc.get(loop_id) else {
                    continue;
                };
                if ploop.kind == "IFCPOLYLOOP"
                    && let Some(pts) = ploop.arg_list(0)
                {
                    for pv in pts {
                        if let Some(pid) = pv.as_ref()
                            && let Some(p) = self.pt3(pid)
                        {
                            out.push_vertex(parent_xf.point(p));
                        }
                    }
                }
            }
        }
    }

    fn wall_assembly_for(&self, product_id: u64) -> Option<WallAssembly> {
        let mat_id = *self.materials.get(&product_id)?;
        let mat_ent = self.doc.get(mat_id)?;
        let layer_set_id = match mat_ent.kind.as_str() {
            "IFCMATERIALLAYERSETUSAGE" => mat_ent.arg_ref(0)?,
            "IFCMATERIALLAYERSET" => mat_id,
            _ => return None,
        };
        let ls = self.doc.get(layer_set_id)?;
        if ls.kind != "IFCMATERIALLAYERSET" {
            return None;
        }
        let name = ls
            .arg_str(1)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Parede importada IFC")
            .to_owned();
        let layer_refs = ls.arg_list(0)?;
        let mut layers = Vec::new();
        for lr in layer_refs {
            let Some(lid) = lr.as_ref() else { continue };
            let Some(le) = self.doc.get(lid) else {
                continue;
            };
            if le.kind != "IFCMATERIALLAYER" {
                continue;
            }
            let mat_name = le
                .arg_ref(0)
                .and_then(|mid| self.doc.get(mid))
                .and_then(|m| m.arg_str(0))
                .unwrap_or("Camada")
                .to_owned();
            let thick_m = le.arg_f64(1).unwrap_or(0.02) * self.scale_to_m;
            if !thick_m.is_finite() || thick_m < 0.002 {
                continue;
            }
            let low = mat_name.to_lowercase();
            let role = if low.contains("reboco")
                || low.contains("emboço")
                || low.contains("plaster")
                || low.contains("gesso")
            {
                WallLayerRole::Plaster
            } else if low.contains("isol")
                || low.contains("lã")
                || low.contains("eps")
                || low.contains("insul")
            {
                WallLayerRole::Insulation
            } else if low.contains("ar") || low.contains("gap") || low.contains("câmara") {
                WallLayerRole::AirGap
            } else if low.contains("acab")
                || low.contains("tint")
                || low.contains("cerâm")
                || low.contains("finish")
                || low.contains("revest")
            {
                WallLayerRole::Finish
            } else {
                WallLayerRole::Structure
            };
            layers.push(WallLayer {
                name: mat_name,
                role,
                thickness_m: thick_m.clamp(0.002, 0.60),
                color: role.default_color(),
            });
        }
        let asm = WallAssembly { name, layers };
        asm.valid().then_some(asm)
    }

    fn pset_prop(&self, product_id: u64, key: &str) -> Option<&str> {
        let list = self.psets.get(&product_id)?;
        for (_pname, props) in list {
            for (k, v) in props {
                if k.eq_ignore_ascii_case(key) {
                    return Some(v.as_str());
                }
            }
        }
        None
    }

    fn external_psets_for(&self, product_id: u64) -> Vec<ExternalPropertySet> {
        let Some(list) = self.psets.get(&product_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (pset_name, props) in list {
            // Skip Trazo's own internal custom pset (avoid double export) and standard base
            // common psets that Trazo already regenerates from domain fields, UNLESS they contain
            // extra non-standard vendor attributes.
            if pset_name.eq_ignore_ascii_case("Pset_TrazoCustom") {
                continue;
            }
            let is_regenerated_common = matches!(
                pset_name.as_str(),
                "Pset_WallCommon"
                    | "Pset_ColumnCommon"
                    | "Pset_BeamCommon"
                    | "Pset_DoorCommon"
                    | "Pset_WindowCommon"
                    | "Pset_SpaceCommon"
                    | "Pset_SlabCommon"
                    | "Pset_RoofCommon"
                    | "Pset_StairCommon"
                    | "Pset_RampCommon"
                    | "Pset_MapConversion"
            );
            if is_regenerated_common {
                // Keep only extra attributes that Trazo does not synthesize natively.
                let extras: BTreeMap<String, String> = props
                    .iter()
                    .filter(|(k, _)| {
                        !matches!(
                            k.as_str(),
                            "LoadBearing" | "IsExternal" | "Status" | "Reference"
                        )
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !extras.is_empty() {
                    out.push(ExternalPropertySet {
                        name: pset_name.clone(),
                        properties: extras,
                    });
                }
            } else if !props.is_empty() {
                out.push(ExternalPropertySet {
                    name: pset_name.clone(),
                    properties: props.clone(),
                });
            }
        }
        out
    }
}

fn detect_length_unit(doc: &StepDocument) -> (f64, String) {
    // Check IfcConversionBasedUnit first (feet/inches take precedence if listed in UnitAssignment).
    let mut assigned_ids: Vec<u64> = Vec::new();
    for ua in doc.entities_of("IFCUNITASSIGNMENT") {
        if let Some(list) = ua.arg_list(0) {
            for item in list {
                if let Some(id) = item.as_ref() {
                    assigned_ids.push(id);
                }
            }
        }
    }
    let check_ids: Vec<u64> = if !assigned_ids.is_empty() {
        assigned_ids
    } else {
        doc.ids_of("IFCCONVERSIONBASEDUNIT")
            .iter()
            .chain(doc.ids_of("IFCSIUNIT").iter())
            .copied()
            .collect()
    };

    for id in check_ids {
        let Some(ent) = doc.get(id) else { continue };
        match ent.kind.as_str() {
            "IFCSIUNIT"
                if ent
                    .arg_enum(1)
                    .is_some_and(|e| e.eq_ignore_ascii_case("LENGTHUNIT")) =>
            {
                let prefix = ent.arg_enum(2).unwrap_or("");
                return match prefix.to_ascii_uppercase().as_str() {
                    "MILLI" => (0.001, "mm".to_owned()),
                    "CENTI" => (0.01, "cm".to_owned()),
                    "DECI" => (0.1, "dm".to_owned()),
                    "KILO" => (1000.0, "km".to_owned()),
                    _ => (1.0, "m".to_owned()),
                };
            }
            "IFCCONVERSIONBASEDUNIT"
                if ent
                    .arg_enum(1)
                    .is_some_and(|e| e.eq_ignore_ascii_case("LENGTHUNIT")) =>
            {
                let name = ent.arg_str(2).unwrap_or("imperial");
                if let Some(cf_id) = ent.arg_ref(3)
                    && let Some(mwu) = doc.get(cf_id)
                    && let Some(val) = mwu.arg_f64(0)
                {
                    let base_scale = mwu
                        .arg_ref(1)
                        .and_then(|uid| doc.get(uid))
                        .map(
                            |u| match u.arg_enum(2).unwrap_or("").to_ascii_uppercase().as_str() {
                                "MILLI" => 0.001,
                                "CENTI" => 0.01,
                                _ => 1.0,
                            },
                        )
                        .unwrap_or(1.0);
                    let s = val * base_scale;
                    if s.is_finite() && s > 0.0 {
                        return (s, name.to_owned());
                    }
                }
                let up = name.to_ascii_uppercase();
                if up.contains("FOOT") || up.contains("FEET") {
                    return (0.3048, "ft".to_owned());
                }
                if up.contains("INCH") {
                    return (0.0254, "in".to_owned());
                }
            }
            _ => {}
        }
    }
    (1.0, "m".to_owned())
}

fn parse_classification_system(name: &str) -> ClassificationSystem {
    if let Some(sys) = ClassificationSystem::parse(name) {
        return sys;
    }
    let low = name.to_lowercase();
    if low.contains("15965") || low.contains("abnt") {
        ClassificationSystem::Nbr15965
    } else if low.contains("uniclass") {
        ClassificationSystem::Uniclass2015
    } else if low.contains("omniclass") {
        ClassificationSystem::OmniClass
    } else if low.contains("uniformat") {
        ClassificationSystem::UniFormat
    } else if low.contains("masterformat") {
        ClassificationSystem::MasterFormat
    } else if low.contains("cobie") {
        ClassificationSystem::Cobie24
    } else if low.contains("sinapi") {
        ClassificationSystem::Sinapi
    } else if low.contains("tcpo") {
        ClassificationSystem::Tcpo
    } else {
        ClassificationSystem::Custom
    }
}

fn parse_epsg_number(raw: &str) -> Option<u32> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if digits.len() >= 4 {
        digits.parse::<u32>().ok()
    } else {
        None
    }
}

fn import_georeference(ctx: &IfcContext<'_>, project: &mut Project) -> bool {
    // 1. Native IFC4 / IFC4.3: IfcProjectedCRS + IfcMapConversion.
    if let Some(mc) = ctx.doc.entities_of("IFCMAPCONVERSION").next() {
        let eastings = mc.arg_f64(2).unwrap_or(0.0) * ctx.scale_to_m;
        let northings = mc.arg_f64(3).unwrap_or(0.0) * ctx.scale_to_m;
        let ortho_h = mc.arg_f64(4).unwrap_or(0.0) * ctx.scale_to_m;
        let xa = mc.arg_f64(5).unwrap_or(1.0);
        let xo = mc.arg_f64(6).unwrap_or(0.0);
        let grid_rot_deg = (-xo.atan2(xa)).to_degrees();
        let mut crs = Crs::Utm {
            zone: 23,
            south: true,
        };
        let mut site_name = "Localização IFC".to_owned();
        if let Some(crs_id) = mc.arg_ref(1)
            && let Some(crs_ent) = ctx.doc.get(crs_id)
        {
            if let Some(name) = crs_ent.arg_str(0) {
                if let Some(epsg) = parse_epsg_number(name)
                    && let Some(parsed) = Crs::from_epsg(epsg)
                {
                    crs = parsed;
                }
                site_name = name.to_owned();
            }
            if let Some(desc) = crs_ent.arg_str(1)
                && !desc.trim().is_empty()
            {
                site_name = desc.trim().to_owned();
            }
        }
        project.georeference.sites.push(GeoSite {
            name: site_name,
            crs,
            base_internal: Point::ORIGIN,
            base_east: eastings,
            base_north: northings,
            base_level: ortho_h,
            grid_rotation_deg: grid_rot_deg,
            survey: None,
        });
        project.georeference.active = 0;
        return true;
    }

    // 2. IFC2x3 fallback: Pset_MapConversion attached to IfcSite / IfcProject.
    for psets in ctx.psets.values() {
        for (pname, props) in psets {
            if pname.eq_ignore_ascii_case("Pset_MapConversion") {
                let east = props
                    .get("Eastings")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let north = props
                    .get("Northings")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let elev = props
                    .get("OrthogonalHeight")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let xa = props
                    .get("XAxisAbscissa")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(1.0);
                let xo = props
                    .get("XAxisOrdinate")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let grid_rot_deg = (-xo.atan2(xa)).to_degrees();
                let crs = props
                    .get("ProjectedCRS")
                    .and_then(|s| parse_epsg_number(s))
                    .and_then(Crs::from_epsg)
                    .unwrap_or(Crs::Utm {
                        zone: 23,
                        south: true,
                    });
                project.georeference.sites.push(GeoSite {
                    name: props
                        .get("ProjectedCRS")
                        .cloned()
                        .unwrap_or_else(|| "Localização IFC2x3".to_owned()),
                    crs,
                    base_internal: Point::ORIGIN,
                    base_east: east,
                    base_north: north,
                    base_level: elev,
                    grid_rotation_deg: grid_rot_deg,
                    survey: None,
                });
                project.georeference.active = 0;
                return true;
            }
        }
    }
    false
}

/// Computes wall centerline `(start, end)`, thickness and height from extracted 3D geometry.
fn extract_wall_geometry(
    geom: &ExtractedGeom,
    default_height: f64,
) -> Option<(Point, Point, f64, f64)> {
    let size = geom.size();
    let height = if size[2] > 0.20 {
        size[2]
    } else {
        default_height
    };

    // Prefer explicit `Axis` curve if it has usable length.
    if geom.axis_3d.len() >= 2 {
        let a = geom.axis_3d[0];
        let b = *geom.axis_3d.last()?;
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        if len >= 0.08 {
            let thick = geom
                .section
                .as_ref()
                .map(|(w, d, _, _)| w.min(*d))
                .filter(|t| *t >= 0.04 && *t <= 1.0)
                .unwrap_or_else(|| {
                    // Project body vertices onto wall normal to measure exact thickness.
                    let ux = (b[0] - a[0]) / len;
                    let uy = (b[1] - a[1]) / len;
                    let (nx, ny) = (-uy, ux);
                    let (mut mn, mut mx) = (f64::INFINITY, f64::NEG_INFINITY);
                    for v in &geom.vertices {
                        let d = (v[0] - a[0]) * nx + (v[1] - a[1]) * ny;
                        mn = mn.min(d);
                        mx = mx.max(d);
                    }
                    let span = mx - mn;
                    if span.is_finite() && (0.04..=1.0).contains(&span) {
                        span
                    } else {
                        0.15
                    }
                });
            return Some((
                ifc_xy_to_trazo(a[0], a[1]),
                ifc_xy_to_trazo(b[0], b[1]),
                thick,
                height,
            ));
        }
    }

    // Fallback: project all body vertices onto placement local X and Y axes.
    if !geom.has_bounds {
        return None;
    }
    let ox = geom.placement.origin;
    let ux = norm3([geom.placement.x[0], geom.placement.x[1], 0.0]);
    let uy = [-ux[1], ux[0], 0.0];
    let (mut min_u, mut max_u) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in &geom.vertices {
        let dx = v[0] - ox[0];
        let dy = v[1] - ox[1];
        let pu = dx * ux[0] + dy * ux[1];
        let pv = dx * uy[0] + dy * uy[1];
        min_u = min_u.min(pu);
        max_u = max_u.max(pu);
        min_v = min_v.min(pv);
        max_v = max_v.max(pv);
    }
    let span_u = max_u - min_u;
    let span_v = max_v - min_v;
    if !(span_u.is_finite() && span_v.is_finite()) || span_u.max(span_v) < 0.08 {
        return None;
    }
    let (start_ifc, end_ifc, thick) = if span_u >= span_v {
        let mid_v = (min_v + max_v) * 0.5;
        (
            [
                ox[0] + ux[0] * min_u + uy[0] * mid_v,
                ox[1] + ux[1] * min_u + uy[1] * mid_v,
            ],
            [
                ox[0] + ux[0] * max_u + uy[0] * mid_v,
                ox[1] + ux[1] * max_u + uy[1] * mid_v,
            ],
            span_v.clamp(0.05, 1.0),
        )
    } else {
        let mid_u = (min_u + max_u) * 0.5;
        (
            [
                ox[0] + ux[0] * mid_u + uy[0] * min_v,
                ox[1] + ux[1] * mid_u + uy[1] * min_v,
            ],
            [
                ox[0] + ux[0] * mid_u + uy[0] * max_v,
                ox[1] + ux[1] * mid_u + uy[1] * max_v,
            ],
            span_u.clamp(0.05, 1.0),
        )
    };
    Some((
        ifc_xy_to_trazo(start_ifc[0], start_ifc[1]),
        ifc_xy_to_trazo(end_ifc[0], end_ifc[1]),
        thick,
        height,
    ))
}

/// Computes local orientation (`quarter_turns`, `angle_rad`) from a placement's local X axis.
fn placement_orientation(placement: &Transform3) -> (u8, f64) {
    // In Trazo (Y-down), IFC +X = (x0, -x1).
    let angle = (-placement.x[1]).atan2(placement.x[0]);
    let norm = angle.rem_euclid(std::f64::consts::TAU);
    let q_float = norm / std::f64::consts::FRAC_PI_2;
    let q_round = q_float.round();
    if (q_float - q_round).abs() < 0.05 {
        (((q_round as i32).rem_euclid(4)) as u8, 0.0)
    } else {
        (0, angle)
    }
}

/// Maps an IFC terminal / fixture / furniture entity into Trazo's [`FixtureKind`].
fn classify_fixture_kind(ent: &StepEntity) -> FixtureKind {
    let kind = ent.kind.as_str();
    let name = ent.arg_str(2).unwrap_or("").to_lowercase();
    let obj_type = ent.arg_str(4).unwrap_or("").to_lowercase();
    let predefined = ent.arg_enum(8).unwrap_or("").to_ascii_uppercase();
    let combined = format!("{name} {obj_type}");

    match kind {
        "IFCCOLUMN" | "IFCCOLUMNSTANDARDCASE" => {
            if combined.contains("mour")
                || combined.contains("madeira")
                || combined.contains("timber")
            {
                FixtureKind::TimberPost
            } else {
                FixtureKind::Column
            }
        }
        "IFCFOOTING" => {
            if predefined == "PILE_CAP" || combined.contains("bloco") || combined.contains("broca")
            {
                FixtureKind::PileCap
            } else {
                FixtureKind::Footing
            }
        }
        "IFCTANK" | "IFCFLOWSTORAGEDEVICE" => FixtureKind::WaterTank,
        "IFCELECTRICDISTRIBUTIONBOARD" => FixtureKind::Panel,
        "IFCSWITCHINGDEVICE" => {
            if combined.contains("intermedi") {
                FixtureKind::SwitchIntermediate
            } else if combined.contains("paralel") || combined.contains("threeway") {
                FixtureKind::SwitchTwoWay
            } else {
                FixtureKind::Switch
            }
        }
        "IFCLIGHTFIXTURE" => {
            if combined.contains("arandela")
                || combined.contains("wall")
                || predefined == "DIRECTIONSOURCE"
            {
                FixtureKind::WallLight
            } else {
                FixtureKind::CeilingLight
            }
        }
        "IFCCOMMUNICATIONSAPPLIANCE" => {
            if combined.contains("rack")
                || predefined == "RACK"
                || predefined == "NETWORKBRIDGE"
                || predefined == "ROUTER"
            {
                FixtureKind::TelecomRack
            } else if combined.contains("wi-fi")
                || combined.contains("wifi")
                || combined.contains("access")
                || predefined == "ANTENNA"
            {
                FixtureKind::WifiAp
            } else if combined.contains("voz")
                || combined.contains("telef")
                || combined.contains("rj11")
            {
                FixtureKind::VoicePoint
            } else {
                FixtureKind::DataPoint
            }
        }
        "IFCOUTLET" => {
            if predefined == "DATAOUTLET" || combined.contains("dados") || combined.contains("rj45")
            {
                FixtureKind::DataPoint
            } else if predefined == "TELEPHONEOUTLET"
                || combined.contains("telef")
                || combined.contains("voz")
            {
                FixtureKind::VoicePoint
            } else if combined.contains("tue") || combined.contains("espec") {
                FixtureKind::OutletSpecific
            } else if combined.contains("alta") {
                FixtureKind::OutletHigh
            } else if combined.contains("média") || combined.contains("media") {
                FixtureKind::OutletMid
            } else {
                FixtureKind::OutletLow
            }
        }
        "IFCSANITARYTERMINAL" => match predefined.as_str() {
            "TOILETPAN" | "WCSEAT" => FixtureKind::Toilet,
            "WASHHANDBASIN" => FixtureKind::Washbasin,
            "SHOWER" => FixtureKind::Shower,
            "SINK" => FixtureKind::KitchenSink,
            "BATH" => FixtureKind::Bathtub,
            _ => {
                if combined.contains("vaso")
                    || combined.contains("bacia")
                    || combined.contains("toilet")
                {
                    FixtureKind::Toilet
                } else if combined.contains("chuveiro")
                    || combined.contains("ducha")
                    || combined.contains("shower")
                {
                    FixtureKind::Shower
                } else if combined.contains("banheira") || combined.contains("bath") {
                    FixtureKind::Bathtub
                } else if combined.contains("pia")
                    || combined.contains("cozinha")
                    || combined.contains("sink")
                {
                    FixtureKind::KitchenSink
                } else {
                    FixtureKind::Washbasin
                }
            }
        },
        "IFCFLOWCONTROLLER" => {
            if combined.contains("quadro")
                || combined.contains("qdc")
                || combined.contains("panel")
                || combined.contains("board")
            {
                FixtureKind::Panel
            } else {
                FixtureKind::Switch
            }
        }
        "IFCFLOWTERMINAL" => {
            if combined.contains("rack") {
                FixtureKind::TelecomRack
            } else if combined.contains("wi-fi")
                || combined.contains("wifi")
                || combined.contains("ap")
            {
                FixtureKind::WifiAp
            } else if combined.contains("telef") || combined.contains("voz") {
                FixtureKind::VoicePoint
            } else if combined.contains("dados")
                || combined.contains("rj45")
                || combined.contains("data")
            {
                FixtureKind::DataPoint
            } else if combined.contains("luz")
                || combined.contains("lumin")
                || combined.contains("light")
            {
                FixtureKind::CeilingLight
            } else if combined.contains("arandela") {
                FixtureKind::WallLight
            } else if combined.contains("tomada") || combined.contains("outlet") {
                if combined.contains("tue") || combined.contains("espec") {
                    FixtureKind::OutletSpecific
                } else if combined.contains("alta") {
                    FixtureKind::OutletHigh
                } else if combined.contains("média") || combined.contains("media") {
                    FixtureKind::OutletMid
                } else {
                    FixtureKind::OutletLow
                }
            } else if combined.contains("vaso") || combined.contains("toilet") {
                FixtureKind::Toilet
            } else if combined.contains("chuveiro") || combined.contains("shower") {
                FixtureKind::Shower
            } else if combined.contains("pia") || combined.contains("sink") {
                FixtureKind::KitchenSink
            } else if combined.contains("banheira") {
                FixtureKind::Bathtub
            } else {
                FixtureKind::Washbasin
            }
        }
        "IFCELECTRICAPPLIANCE" => {
            if combined.contains("geladeira")
                || combined.contains("fridge")
                || combined.contains("refrig")
            {
                FixtureKind::Fridge
            } else if combined.contains("fog") || combined.contains("stove") {
                FixtureKind::Stove
            } else if combined.contains("lavar") || combined.contains("washer") {
                FixtureKind::Washer
            } else {
                FixtureKind::HeavyEquipment
            }
        }
        _ => {
            if combined.contains("cama de casal") || combined.contains("double bed") {
                FixtureKind::BedDouble
            } else if combined.contains("cama") || combined.contains("bed") {
                FixtureKind::BedSingle
            } else if combined.contains("sofá") || combined.contains("sofa") {
                FixtureKind::Sofa
            } else if combined.contains("poltrona") || combined.contains("armchair") {
                FixtureKind::Armchair
            } else if combined.contains("guarda-roupa")
                || combined.contains("wardrobe")
                || combined.contains("armário")
            {
                FixtureKind::Wardrobe
            } else if combined.contains("escrivaninha") || combined.contains("desk") {
                FixtureKind::Desk
            } else if combined.contains("jantar") || combined.contains("dining") {
                FixtureKind::DiningSet
            } else if combined.contains("bancada") || combined.contains("counter") {
                FixtureKind::Counter
            } else if combined.contains("churrasqueira") || combined.contains("grill") {
                FixtureKind::Grill
            } else if combined.contains("geladeira") || combined.contains("fridge") {
                FixtureKind::Fridge
            } else if combined.contains("fogão a lenha") {
                FixtureKind::WoodStove
            } else if combined.contains("fogão") || combined.contains("stove") {
                FixtureKind::Stove
            } else if combined.contains("lavar") || combined.contains("washer") {
                FixtureKind::Washer
            } else if combined.contains("tv") {
                FixtureKind::TvStand
            } else if combined.contains("carro") || combined.contains("car") {
                FixtureKind::Car
            } else if combined.contains("prateleira") || combined.contains("shel") {
                FixtureKind::Shelves
            } else if combined.contains("guarda-sol") || combined.contains("umbrella") {
                FixtureKind::Umbrella
            } else if combined.contains("espreguiçadeira")
                || combined.contains("cadeira de sol")
                || combined.contains("lounger")
            {
                FixtureKind::SunLounger
            } else if combined.contains("rack") {
                FixtureKind::TelecomRack
            } else {
                FixtureKind::Table
            }
        }
    }
}

/// Resolves `RunKind` for a linear MEP/structural IFC entity (supports IFC2x3 `IFCFLOWSEGMENT` too).
fn classify_run_kind(ent: &StepEntity, system_name: Option<&str>) -> Option<RunKind> {
    let kind = ent.kind.as_str();
    let obj_type = ent.arg_str(4).unwrap_or("");
    let name = ent.arg_str(2).unwrap_or("");
    let predefined = ent.arg_enum(8);
    let combined = format!(
        "{} {} {}",
        name.to_lowercase(),
        obj_type.to_lowercase(),
        system_name.unwrap_or("").to_lowercase()
    );

    let declared = if combined.contains("descida") || combined.contains("downconductor") {
        Some(RunKind::DownConductor)
    } else if combined.contains("aterramento") || combined.contains("groundconductor") {
        Some(RunKind::GroundConductor)
    } else if combined.contains("cabo de dados")
        || combined.contains("cat6")
        || combined.contains("cat5")
        || combined.contains("utp")
        || combined.contains("fibra")
        || combined.contains("telecom")
        || combined.contains("cabeamento")
    {
        Some(RunKind::Cable)
    } else if combined.contains("eletrocalha")
        || combined.contains("tray")
        || combined.contains("leito")
    {
        Some(RunKind::CableTray)
    } else if combined.contains("eletroduto") || combined.contains("conduit") {
        Some(RunKind::Conduit)
    } else if combined.contains("condutor") || combined.contains("fio") || combined.contains("wire")
    {
        Some(RunKind::Wire)
    } else if combined.contains("duto") || combined.contains("duct") || combined.contains("hvac") {
        Some(RunKind::Duct)
    } else if combined.contains("sapata") || combined.contains("strip") {
        Some(RunKind::StripFooting)
    } else if combined.contains("viga") || combined.contains("beam") {
        Some(RunKind::Beam)
    } else if combined.contains("tubo")
        || combined.contains("tubul")
        || combined.contains("pipe")
        || combined.contains("água")
        || combined.contains("agua")
        || combined.contains("esgoto")
        || combined.contains("pluvial")
    {
        Some(RunKind::Pipe)
    } else {
        None
    };

    if let Some(rk) = RunKind::from_ifc(kind, predefined, declared) {
        return Some(rk);
    }
    if matches!(kind, "IFCFLOWSEGMENT" | "IFCDISTRIBUTIONFLOWELEMENT") {
        return declared.or(Some(RunKind::Pipe));
    }
    None
}

/// Ensures `project.run_types` contains a matching `RunType` and returns its name.
fn ensure_run_type(
    project: &mut Project,
    kind: RunKind,
    preferred_name: &str,
    width_m: f64,
    depth_m: f64,
    round: bool,
    profile: Option<RunProfile>,
) -> String {
    let w = width_m.clamp(0.004, 2.0);
    let d = depth_m.clamp(0.004, 2.0);
    let name = if !preferred_name.trim().is_empty() {
        preferred_name.trim().to_owned()
    } else if round {
        format!("{} Ø{:.0} mm", kind.label(), w * 1000.0)
    } else {
        format!("{} {:.0}×{:.0} cm", kind.label(), w * 100.0, d * 100.0)
    };
    if let Some(existing) = project
        .run_types
        .iter()
        .find(|rt| rt.kind == kind && rt.name == name)
    {
        return existing.name.clone();
    }
    project.run_types.push(RunType {
        name: name.clone(),
        kind,
        width_m: w,
        depth_m: d,
        round,
        material: kind.default_type_name().to_owned(),
        profile,
    });
    name
}

/// Imports a parsed [`StepDocument`] into a fresh Trazo [`Project`] plus honest [`IfcImportReport`].
pub fn import_document(
    doc: &StepDocument,
    options: &IfcImportOptions,
    budget: &MemoryBudget,
) -> Result<(Project, IfcImportReport), String> {
    budget.check()?;
    let ctx = IfcContext::build(doc);

    let mut project = Project::default();
    let mut report = IfcImportReport {
        detected_schema: doc
            .header
            .schemas
            .first()
            .cloned()
            .unwrap_or_else(|| "DESCONHECIDO".to_owned()),
        length_unit_label: ctx.unit_label.clone(),
        length_scale_to_m: ctx.scale_to_m,
        ..IfcImportReport::default()
    };

    // Project metadata & GlobalId.
    if let Some(ifc_proj) = doc.entities_of("IFCPROJECT").next() {
        if let Some(name) = ifc_proj.arg_str(2)
            && !name.trim().is_empty()
        {
            project.name = name.trim().to_owned();
        }
        if let Some(gid_str) = ifc_proj.arg_str(0)
            && let Some(g) = Guid::parse(gid_str)
        {
            project.guids.project = g;
        }
    }
    if project.name.trim().is_empty() {
        project.name = if !doc.header.file_name.trim().is_empty() {
            doc.header.file_name.trim().to_owned()
        } else {
            "Projeto importado IFC".to_owned()
        };
    }

    // Georeferencing (`IfcMapConversion` or IFC2x3 `Pset_MapConversion`).
    report.georeference_imported = import_georeference(&ctx, &mut project);

    // Build ordered storey slots.
    struct StoreyBucket {
        ifc_id: Option<u64>,
        name: String,
        elevation_m: f64,
        ceiling_height_m: f64,
        slab_thickness_m: f64,
        guid: Option<Guid>,
        data: FloorPlanData,
    }

    let mut storeys: Vec<StoreyBucket> = doc
        .entities_of("IFCBUILDINGSTOREY")
        .map(|st| {
            let elev = ctx.storey_elevations.get(&st.id).copied().unwrap_or(0.0);
            let name = st
                .arg_str(2)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Pavimento")
                .to_owned();
            let guid = st.arg_str(0).and_then(Guid::parse);
            StoreyBucket {
                ifc_id: Some(st.id),
                name,
                elevation_m: elev,
                ceiling_height_m: 2.80,
                slab_thickness_m: 0.12,
                guid,
                data: FloorPlanData::default(),
            }
        })
        .collect();
    storeys.sort_by(|a, b| a.elevation_m.total_cmp(&b.elevation_m));

    if storeys.is_empty() {
        storeys.push(StoreyBucket {
            ifc_id: None,
            name: "Térreo".to_owned(),
            elevation_m: 0.0,
            ceiling_height_m: 2.80,
            slab_thickness_m: 0.12,
            guid: None,
            data: FloorPlanData::default(),
        });
    } else {
        for i in 0..storeys.len() {
            if let Some(next) = storeys.get(i + 1) {
                let delta = next.elevation_m - storeys[i].elevation_m;
                if (2.0..=12.0).contains(&delta) {
                    storeys[i].ceiling_height_m = delta;
                }
            }
        }
    }
    report.storeys_imported = storeys.len();

    let storey_idx_by_ifc: BTreeMap<u64, usize> = storeys
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.ifc_id.map(|id| (id, i)))
        .collect();

    let storey_elevs: Vec<f64> = storeys.iter().map(|s| s.elevation_m).collect();
    let pick_storey = |ifc_ent_id: u64, z_m: Option<f64>| -> usize {
        if let Some(&st_ifc) = ctx.element_storey.get(&ifc_ent_id)
            && let Some(&idx) = storey_idx_by_ifc.get(&st_ifc)
        {
            return idx;
        }
        if let Some(z) = z_m {
            let mut best = 0usize;
            let mut best_dist = f64::INFINITY;
            for (i, &elev) in storey_elevs.iter().enumerate() {
                let d = (z - elev).abs();
                if d < best_dist {
                    best_dist = d;
                    best = i;
                }
            }
            return best;
        }
        0
    };

    // Track `wall_ifc_id -> (storey_idx, trazo_wall_id)` for opening/door/window attachment.
    let mut wall_map: BTreeMap<u64, (usize, u64)> = BTreeMap::new();
    // Track `ifc_id -> (Element, Option<Guid>)` for post-pass classifications, phasing & external Psets.
    let mut imported_elements: Vec<(u64, Element, Guid)> = Vec::new();
    let mut skipped_counts: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut processed = 0usize;

    let register_element = |project: &mut Project,
                            ifc_ent: &StepEntity,
                            elem: Element,
                            imported: &mut Vec<(u64, Element, Guid)>| {
        let guid = match ifc_ent.arg_str(0).and_then(Guid::parse) {
            Some(g) => g,
            None => Guid::new(),
        };
        project.guids.elements.insert(elem.id(), guid);
        imported.push((ifc_ent.id, elem, guid));
    };

    // Pass 1: Walls (`IFCWALL`, `IFCWALLSTANDARDCASE`, `IFCWALLELEMENTEDCASE`, `IFCCURTAINWALL`).
    for kind in [
        "IFCWALL",
        "IFCWALLSTANDARDCASE",
        "IFCWALLELEMENTEDCASE",
        "IFCCURTAINWALL",
    ] {
        for ent in doc.entities_of(kind) {
            processed += 1;
            if processed.is_multiple_of(256) {
                budget.check()?;
            }
            let geom = ctx.extract_product_geom(ent);
            let z_hint = geom.has_bounds.then_some(geom.min[2]);
            let st_idx = pick_storey(ent.id, z_hint);
            let default_h = storeys[st_idx].ceiling_height_m;
            let Some((start, end, thick, height)) = extract_wall_geometry(&geom, default_h) else {
                let entry = skipped_counts
                    .entry(ent.kind.clone())
                    .or_insert_with(|| (0, "geometria ausente ou degenerada".to_owned()));
                entry.0 += 1;
                continue;
            };
            let wall_id = project.id();
            let mut assembly = ctx.wall_assembly_for(ent.id);
            if assembly.is_none() && (thick - 0.12).abs() > 0.005 {
                assembly = Some(WallAssembly {
                    name: ent
                        .arg_str(2)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("Parede IFC")
                        .to_owned(),
                    layers: vec![WallLayer {
                        name: "Núcleo IFC".to_owned(),
                        role: WallLayerRole::Structure,
                        thickness_m: thick.clamp(0.04, 0.60),
                        color: WallLayerRole::Structure.default_color(),
                    }],
                });
            }
            let mut wall = Wall {
                id: wall_id,
                start,
                end,
                masonry: None,
                assembly,
                role: Default::default(),
                layer_id: None,
                height_m: Some(height.clamp(0.30, 20.0)),
                height_end_m: None,
                shape: Default::default(),
                framing: None,
            };
            if kind == "IFCCURTAINWALL" {
                wall.shape.curtain = Some(Default::default());
            }
            storeys[st_idx].data.walls.push(wall);
            wall_map.insert(ent.id, (st_idx, wall_id));
            register_element(
                &mut project,
                ent,
                Element::Wall(wall_id),
                &mut imported_elements,
            );
            report.walls_imported += 1;
        }
    }

    // Pass 2: Doors, Windows & un-filled OpeningElements.
    let mut filled_opening_ids: BTreeSet<u64> = BTreeSet::new();
    for kind in [
        "IFCDOOR",
        "IFCDOORSTANDARDCASE",
        "IFCWINDOW",
        "IFCWINDOWSTANDARDCASE",
    ] {
        for ent in doc.entities_of(kind) {
            processed += 1;
            if processed.is_multiple_of(256) {
                budget.check()?;
            }
            let is_window = kind.starts_with("IFCWINDOW");
            let geom = ctx.extract_product_geom(ent);
            let opening_id_opt = ctx.filling_opening.get(&ent.id).copied();
            if let Some(oid) = opening_id_opt {
                filled_opening_ids.insert(oid);
            }
            let host_wall_ifc = opening_id_opt.and_then(|oid| ctx.opening_host.get(&oid).copied());
            let mut host_resolved = host_wall_ifc.and_then(|wid| wall_map.get(&wid).copied());

            let center_ifc = geom.center();
            let center_trazo = ifc_xy_to_trazo(center_ifc[0], center_ifc[1]);
            let st_guess = pick_storey(ent.id, Some(center_ifc[2]));

            // Fallback: snap to nearest wall on the same storey if no explicit IfcRelFillsElement.
            if host_resolved.is_none() {
                let mut best: Option<(u64, f64)> = None;
                for w in &storeys[st_guess].data.walls {
                    let d =
                        crate::domain::geometry::distance_to_segment(center_trazo, w.start, w.end);
                    if d <= w.thickness().max(0.45) && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((w.id, d));
                    }
                }
                if let Some((wid, _)) = best {
                    host_resolved = Some((st_guess, wid));
                }
            }

            let Some((st_idx, wall_id)) = host_resolved else {
                let entry = skipped_counts
                    .entry(ent.kind.clone())
                    .or_insert_with(|| (0, "sem parede hospedeira correspondente".to_owned()));
                entry.0 += 1;
                continue;
            };
            let Some(wall) = storeys[st_idx].data.walls.iter().find(|w| w.id == wall_id) else {
                continue;
            };
            let (_, raw_t) = crate::domain::geometry::nearest_point_on_segment(
                center_trazo,
                wall.start,
                wall.end,
            );

            // OverallHeight (arg 8), OverallWidth (arg 9) in IFC2x3/IFC4/IFC4.3; fallback to geometry.
            let overall_h = ent.arg_f64(8).map(|v| v * ctx.scale_to_m);
            let overall_w = ent.arg_f64(9).map(|v| v * ctx.scale_to_m);
            let size = geom.size();
            let geom_w = size[0].hypot(size[1]);
            let width = overall_w
                .filter(|v| (0.30..=10.0).contains(v))
                .or_else(|| (0.30..=10.0).contains(&geom_w).then_some(geom_w))
                .unwrap_or(if is_window { 1.20 } else { 0.90 });
            let height = overall_h
                .filter(|v| (0.30..=6.0).contains(v))
                .or_else(|| (0.30..=6.0).contains(&size[2]).then_some(size[2]));

            let wall_len = wall.length().max(0.25);
            let clamped_w = width.min((wall_len - 0.04).max(0.30));
            let half_t = (clamped_w / (2.0 * wall_len)).clamp(0.01, 0.48);
            let t = raw_t.clamp(half_t, 1.0 - half_t);

            let sill = if is_window {
                let raw_sill = if geom.has_bounds {
                    geom.min[2] - storeys[st_idx].elevation_m
                } else {
                    1.10
                };
                Some(raw_sill.clamp(0.0, 2.40))
            } else {
                None
            };

            let op_kind = if is_window {
                OpeningKind::Window
            } else if ent.arg_str(2).is_some_and(|n| {
                n.to_lowercase().contains("portão") || n.to_lowercase().contains("gate")
            }) {
                OpeningKind::Gate
            } else {
                OpeningKind::Door
            };

            let type_ent = ctx
                .element_type
                .get(&ent.id)
                .and_then(|tid| doc.get(*tid));
            let (door_type, flip_hinge) = if is_window {
                (None, false)
            } else {
                decode_door_typology(ent, type_ent)
            };
            let window_type = if is_window {
                decode_window_typology(ent, type_ent)
            } else {
                None
            };

            let op_id = project.id();
            storeys[st_idx].data.openings.push(Opening {
                id: op_id,
                wall_id,
                kind: op_kind,
                t,
                width: Some(clamped_w),
                flip_side: false,
                flip_hinge,
                height,
                sill,
                door_type,
                window_type,
                window_open_graphic: false,
            });
            register_element(
                &mut project,
                ent,
                Element::Opening(op_id),
                &mut imported_elements,
            );
            report.openings_imported += 1;
        }
    }

    // Unfilled wall openings -> OpeningKind::Gap.
    for ent in doc.entities_of("IFCOPENINGELEMENT") {
        if filled_opening_ids.contains(&ent.id) {
            continue;
        }
        let Some(&host_wall_ifc) = ctx.opening_host.get(&ent.id) else {
            continue;
        };
        let Some(&(st_idx, wall_id)) = wall_map.get(&host_wall_ifc) else {
            continue;
        };
        let geom = ctx.extract_product_geom(ent);
        if !geom.has_bounds {
            continue;
        }
        let Some(wall) = storeys[st_idx].data.walls.iter().find(|w| w.id == wall_id) else {
            continue;
        };
        let center_ifc = geom.center();
        let center_trazo = ifc_xy_to_trazo(center_ifc[0], center_ifc[1]);
        let (_, raw_t) =
            crate::domain::geometry::nearest_point_on_segment(center_trazo, wall.start, wall.end);
        let size = geom.size();
        let wall_len = wall.length().max(0.25);
        let width = size[0]
            .max(size[1])
            .clamp(0.40, (wall_len - 0.04).max(0.40));
        let half_t = (width / (2.0 * wall_len)).clamp(0.01, 0.48);
        let op_id = project.id();
        storeys[st_idx].data.openings.push(Opening {
            id: op_id,
            wall_id,
            kind: OpeningKind::Gap,
            t: raw_t.clamp(half_t, 1.0 - half_t),
            width: Some(width),
            flip_side: false,
            flip_hinge: false,
            height: (size[2] >= 0.30).then_some(size[2]),
            sill: None,
            door_type: None,
            window_type: None,
            window_open_graphic: false,
        });
        register_element(
            &mut project,
            ent,
            Element::Opening(op_id),
            &mut imported_elements,
        );
        report.openings_imported += 1;
    }

    // Pass 3: Spaces (`IFCSPACE` -> `Room`).
    for ent in doc.entities_of("IFCSPACE") {
        processed += 1;
        if processed.is_multiple_of(256) {
            budget.check()?;
        }
        let geom = ctx.extract_product_geom(ent);
        let z_hint = geom.has_bounds.then_some(geom.min[2]);
        let st_idx = pick_storey(ent.id, z_hint);

        let poly: Vec<Point> = if geom.footprint.len() >= 3 {
            geom.footprint
                .iter()
                .map(|&[x, y]| ifc_xy_to_trazo(x, y))
                .collect()
        } else if geom.has_bounds && geom.size()[0] > 0.20 && geom.size()[1] > 0.20 {
            let p0 = ifc_xy_to_trazo(geom.min[0], geom.max[1]);
            let p1 = ifc_xy_to_trazo(geom.max[0], geom.max[1]);
            let p2 = ifc_xy_to_trazo(geom.max[0], geom.min[1]);
            let p3 = ifc_xy_to_trazo(geom.min[0], geom.min[1]);
            vec![p0, p1, p2, p3]
        } else {
            let entry = skipped_counts
                .entry(ent.kind.clone())
                .or_insert_with(|| (0, "espaço sem polígono ou volume de piso".to_owned()));
            entry.0 += 1;
            continue;
        };

        let name = ent
            .arg_str(7) // LongName on IfcSpatialStructureElement
            .filter(|s| !s.trim().is_empty())
            .or_else(|| ent.arg_str(2).filter(|s| !s.trim().is_empty()))
            .unwrap_or("Ambiente")
            .trim()
            .to_owned();

        // Associate any walls along the space's perimeter.
        let wall_ids: Vec<u64> = storeys[st_idx]
            .data
            .walls
            .iter()
            .filter(|w| {
                let mid = w.start.lerp(w.end, 0.5);
                poly.iter().enumerate().any(|(i, &a)| {
                    let b = poly[(i + 1) % poly.len()];
                    crate::domain::geometry::distance_to_segment(mid, a, b) <= w.thickness() + 0.15
                })
            })
            .map(|w| w.id)
            .collect();

        let room_id = project.id();
        storeys[st_idx].data.rooms.push(Room {
            id: room_id,
            name,
            legacy_kind: None,
            wall_ids,
            hatch: None,
            finishes: None,
            frozen_outline: Some(poly),
            fill: None,
        });
        register_element(
            &mut project,
            ent,
            Element::Room(room_id),
            &mut imported_elements,
        );
        report.spaces_imported += 1;
    }

    // Pass 4: Structural Columns, Beams, Footings, Slabs, Roofs, Stairs & Ramps.
    for kind in ["IFCCOLUMN", "IFCCOLUMNSTANDARDCASE"] {
        for ent in doc.entities_of(kind) {
            processed += 1;
            if processed.is_multiple_of(256) {
                budget.check()?;
            }
            let geom = ctx.extract_product_geom(ent);
            let c = geom.center();
            let st_idx = pick_storey(ent.id, Some(geom.min[2]));
            let (w, d) = geom
                .section
                .as_ref()
                .map(|(sw, sd, _, _)| (*sw, *sd))
                .unwrap_or_else(|| {
                    let s = geom.size();
                    (s[0], s[1])
                });
            let (qt, ang) = placement_orientation(&geom.placement);
            let fx_id = project.id();
            storeys[st_idx].data.fixtures.push(Fixture {
                id: fx_id,
                kind: classify_fixture_kind(ent),
                center: ifc_xy_to_trazo(c[0], c[1]),
                width: w.clamp(0.10, 3.0),
                depth: d.clamp(0.10, 3.0),
                quarter_turns: qt,
                angle_rad: ang,
                electrical: None,
                structural_load_kn: None,
                pile: None,
            });
            register_element(
                &mut project,
                ent,
                Element::Fixture(fx_id),
                &mut imported_elements,
            );
            report.columns_imported += 1;
        }
    }

    for kind in ["IFCBEAM", "IFCBEAMSTANDARDCASE"] {
        for ent in doc.entities_of(kind) {
            processed += 1;
            if processed.is_multiple_of(256) {
                budget.check()?;
            }
            let geom = ctx.extract_product_geom(ent);
            let Some((a3, b3)) = extract_linear_endpoints(&geom) else {
                let entry = skipped_counts
                    .entry(ent.kind.clone())
                    .or_insert_with(|| (0, "eixo linear não identificado".to_owned()));
                entry.0 += 1;
                continue;
            };
            let st_idx = pick_storey(ent.id, Some(a3[2].min(b3[2])));
            let st_elev = storeys[st_idx].elevation_m;
            let (sec_w, sec_d, round, steel) = geom.section.clone().unwrap_or_else(|| {
                let s = geom.size();
                (
                    s[0].min(s[1]).clamp(0.10, 0.80),
                    s[2].clamp(0.12, 1.50),
                    false,
                    None,
                )
            });
            let type_name = ensure_run_type(
                &mut project,
                RunKind::Beam,
                ent.arg_str(4).or_else(|| ent.arg_str(2)).unwrap_or(""),
                sec_w,
                sec_d,
                round,
                steel,
            );
            let run_id = project.id();
            let off_a = (a3[2] - st_elev).clamp(-5.0, 20.0);
            let off_b = (b3[2] - st_elev).clamp(-5.0, 20.0);
            storeys[st_idx].data.runs.push(Run {
                id: run_id,
                kind: RunKind::Beam,
                type_name,
                start: ifc_xy_to_trazo(a3[0], a3[1]),
                end: ifc_xy_to_trazo(b3[0], b3[1]),
                offset_m: off_a,
                end_offset_m: ((off_b - off_a).abs() > 0.005).then_some(off_b),
                justify: Justify::Centre,
                join: true,
                system: ctx
                    .systems
                    .get(&ent.id)
                    .cloned()
                    .unwrap_or_else(|| "Estrutura".to_owned()),
                layer_id: None,
                params: BTreeMap::new(),
            });
            register_element(
                &mut project,
                ent,
                Element::Run(run_id),
                &mut imported_elements,
            );
            report.beams_imported += 1;
        }
    }

    for ent in doc.entities_of("IFCFOOTING") {
        processed += 1;
        if processed.is_multiple_of(256) {
            budget.check()?;
        }
        let geom = ctx.extract_product_geom(ent);
        let predefined = ent.arg_enum(8).unwrap_or("");
        let s = geom.size();
        let is_strip = predefined.eq_ignore_ascii_case("STRIP_FOOTING")
            || (s[0].max(s[1]) > s[0].min(s[1]).max(0.1) * 2.5 && s[0].max(s[1]) >= 1.2);

        if is_strip && let Some((a3, b3)) = extract_linear_endpoints(&geom) {
            let st_idx = pick_storey(ent.id, Some(a3[2]));
            let st_elev = storeys[st_idx].elevation_m;
            let (sec_w, sec_d, round, steel) = geom.section.clone().unwrap_or((
                s[0].min(s[1]).clamp(0.25, 1.5),
                s[2].clamp(0.20, 1.5),
                false,
                None,
            ));
            let type_name = ensure_run_type(
                &mut project,
                RunKind::StripFooting,
                ent.arg_str(4).or_else(|| ent.arg_str(2)).unwrap_or(""),
                sec_w,
                sec_d,
                round,
                steel,
            );
            let run_id = project.id();
            storeys[st_idx].data.runs.push(Run {
                id: run_id,
                kind: RunKind::StripFooting,
                type_name,
                start: ifc_xy_to_trazo(a3[0], a3[1]),
                end: ifc_xy_to_trazo(b3[0], b3[1]),
                offset_m: (a3[2] - st_elev).clamp(-5.0, 5.0),
                end_offset_m: None,
                justify: Justify::Top,
                join: true,
                system: ctx
                    .systems
                    .get(&ent.id)
                    .cloned()
                    .unwrap_or_else(|| "Fundação".to_owned()),
                layer_id: None,
                params: BTreeMap::new(),
            });
            register_element(
                &mut project,
                ent,
                Element::Run(run_id),
                &mut imported_elements,
            );
            report.footings_imported += 1;
        } else {
            let c = geom.center();
            let st_idx = pick_storey(ent.id, Some(geom.min[2]));
            let (qt, ang) = placement_orientation(&geom.placement);
            let fx_id = project.id();
            storeys[st_idx].data.fixtures.push(Fixture {
                id: fx_id,
                kind: classify_fixture_kind(ent),
                center: ifc_xy_to_trazo(c[0], c[1]),
                width: s[0].clamp(0.25, 6.0),
                depth: s[1].clamp(0.25, 6.0),
                quarter_turns: qt,
                angle_rad: ang,
                electrical: None,
                structural_load_kn: None,
                pile: None,
            });
            register_element(
                &mut project,
                ent,
                Element::Fixture(fx_id),
                &mut imported_elements,
            );
            report.footings_imported += 1;
        }
    }

    // Slabs: absorb storey slab thickness cleanly (floor slabs are implicit per storey in Trazo).
    for ent in doc.entities_of("IFCSLAB") {
        let geom = ctx.extract_product_geom(ent);
        if geom.has_bounds {
            let st_idx = pick_storey(ent.id, Some(geom.max[2]));
            let thick = geom.size()[2];
            if (0.05..=0.50).contains(&thick) {
                storeys[st_idx].slab_thickness_m = thick;
            }
        }
    }

    // Roofs (`IFCROOF`).
    for ent in doc.entities_of("IFCROOF") {
        let geom = ctx.extract_product_geom(ent);
        if !geom.has_bounds || geom.size()[0] < 0.3 || geom.size()[1] < 0.3 {
            continue;
        }
        let st_idx = pick_storey(ent.id, Some(geom.min[2]));
        let st_elev = storeys[st_idx].elevation_m;
        let p_a = ifc_xy_to_trazo(geom.min[0], geom.max[1]);
        let p_b = ifc_xy_to_trazo(geom.max[0], geom.min[1]);
        let low_m = (geom.min[2] - st_elev).clamp(1.5, 15.0);
        let high_m = (geom.max[2] - st_elev).max(low_m + 0.25).clamp(1.8, 20.0);
        let mut roof = Roof::new(p_a, p_b, RoofSide::West, high_m, low_m);
        roof.id = project.id();
        roof.style = match ent.arg_enum(8).unwrap_or("").to_ascii_uppercase().as_str() {
            "GABLE_ROOF" => RoofStyle::Gable,
            "HIP_ROOF" => RoofStyle::Hip,
            _ => RoofStyle::MonoPitch,
        };
        if let Some(gid_str) = ent.arg_str(0)
            && let Some(g) = Guid::parse(gid_str)
        {
            project.guids.elements.insert(roof.id, g);
        }
        storeys[st_idx].data.roofs.push(roof);
        report.roofs_imported += 1;
    }

    // Stairs & Ramps.
    for kind in ["IFCSTAIR", "IFCSTAIRFLIGHT", "IFCRAMP", "IFCRAMPFLIGHT"] {
        for ent in doc.entities_of(kind) {
            let geom = ctx.extract_product_geom(ent);
            if !geom.has_bounds {
                continue;
            }
            let st_idx = pick_storey(ent.id, Some(geom.min[2]));
            let s = geom.size();
            let is_ramp = kind.starts_with("IFCRAMP");
            let origin = ifc_xy_to_trazo(geom.min[0], geom.max[1]);
            let rise = s[2].clamp(0.15, 6.0);
            let circ_id = project.id();
            let name = ent
                .arg_str(2)
                .filter(|v| !v.trim().is_empty())
                .unwrap_or(if is_ramp { "Rampa IFC" } else { "Escada IFC" })
                .to_owned();
            let circ_kind = if is_ramp {
                CirculationKind::Ramp {
                    width_m: s[0].min(s[1]).clamp(0.80, 5.0),
                    length_m: s[0].max(s[1]).clamp(1.0, 30.0),
                    total_rise_m: rise,
                    landing_depth_m: 1.20,
                }
            } else {
                CirculationKind::Stair {
                    shape: StairShape::Straight,
                    width_m: s[0].min(s[1]).clamp(0.75, 4.0),
                    total_rise_m: rise,
                    tread_m: 0.28,
                    landing_depth_m: 1.20,
                }
            };
            let rot_deg = (-geom.placement.x[1])
                .atan2(geom.placement.x[0])
                .to_degrees();
            storeys[st_idx].data.circulations.push(CirculationElement {
                id: circ_id,
                name,
                origin,
                rotation_deg: if rot_deg.is_finite() { rot_deg } else { 0.0 },
                railing: RailingSide::Both,
                kind: circ_kind,
                stair_details: StairDetails::default(),
                extras: Default::default(),
            });
            if let Some(gid_str) = ent.arg_str(0)
                && let Some(g) = Guid::parse(gid_str)
            {
                project.guids.elements.insert(circ_id, g);
            }
            report.circulations_imported += 1;
        }
    }

    // Pass 5: Linear MEP, Electrical, SPDA & Telecom Runs.
    for kind in [
        "IFCPIPESEGMENT",
        "IFCDUCTSEGMENT",
        "IFCCABLECARRIERSEGMENT",
        "IFCCABLESEGMENT",
        "IFCFLOWSEGMENT",
        "IFCDISTRIBUTIONFLOWELEMENT",
    ] {
        for ent in doc.entities_of(kind) {
            processed += 1;
            if processed.is_multiple_of(256) {
                budget.check()?;
            }
            let sys_opt = ctx.systems.get(&ent.id).map(String::as_str);
            let Some(run_kind) = classify_run_kind(ent, sys_opt) else {
                continue;
            };
            let geom = ctx.extract_product_geom(ent);
            let Some((a3, b3)) = extract_linear_endpoints(&geom) else {
                let entry = skipped_counts
                    .entry(ent.kind.clone())
                    .or_insert_with(|| (0, "segmento linear sem eixo 3D".to_owned()));
                entry.0 += 1;
                continue;
            };
            let st_idx = pick_storey(ent.id, Some(a3[2].min(b3[2])));
            let st_elev = storeys[st_idx].elevation_m;
            let (sec_w, sec_d, round, steel) =
                geom.section.clone().unwrap_or((0.025, 0.025, true, None));
            let type_name = ensure_run_type(
                &mut project,
                run_kind,
                ent.arg_str(4).or_else(|| ent.arg_str(2)).unwrap_or(""),
                sec_w,
                sec_d,
                round,
                steel,
            );
            let run_id = project.id();
            let off_a = (a3[2] - st_elev).clamp(-5.0, 20.0);
            let off_b = (b3[2] - st_elev).clamp(-5.0, 20.0);
            storeys[st_idx].data.runs.push(Run {
                id: run_id,
                kind: run_kind,
                type_name,
                start: ifc_xy_to_trazo(a3[0], a3[1]),
                end: ifc_xy_to_trazo(b3[0], b3[1]),
                offset_m: off_a,
                end_offset_m: ((off_b - off_a).abs() > 0.005).then_some(off_b),
                justify: run_kind.default_justify(),
                join: true,
                system: sys_opt.unwrap_or("").to_owned(),
                layer_id: None,
                params: BTreeMap::new(),
            });
            register_element(
                &mut project,
                ent,
                Element::Run(run_id),
                &mut imported_elements,
            );
            report.runs_imported += 1;
        }
    }

    // Pass 6: Terminals, Devices, Equipment & Furniture (`Fixture`).
    for kind in [
        "IFCOUTLET",
        "IFCSWITCHINGDEVICE",
        "IFCLIGHTFIXTURE",
        "IFCELECTRICDISTRIBUTIONBOARD",
        "IFCCOMMUNICATIONSAPPLIANCE",
        "IFCSANITARYTERMINAL",
        "IFCTANK",
        "IFCFLOWTERMINAL",
        "IFCFLOWCONTROLLER",
        "IFCFLOWSTORAGEDEVICE",
        "IFCELECTRICAPPLIANCE",
        "IFCFURNISHINGELEMENT",
        "IFCFURNITURE",
    ] {
        for ent in doc.entities_of(kind) {
            processed += 1;
            if processed.is_multiple_of(256) {
                budget.check()?;
            }
            let geom = ctx.extract_product_geom(ent);
            let c = geom.center();
            let st_idx = pick_storey(ent.id, Some(c[2]));
            let fk = classify_fixture_kind(ent);
            let (def_w, def_d) = fk.default_size();
            let s = geom.size();
            let (w, d) = if geom.has_bounds && s[0] >= 0.05 && s[1] >= 0.05 {
                let (rw, rd) = geom
                    .section
                    .as_ref()
                    .map(|(sw, sd, _, _)| (*sw, *sd))
                    .unwrap_or((s[0], s[1]));
                (rw.clamp(0.10, 6.0), rd.clamp(0.10, 6.0))
            } else {
                (def_w, def_d)
            };
            let (qt, ang) = placement_orientation(&geom.placement);
            let fx_id = project.id();
            storeys[st_idx].data.fixtures.push(Fixture {
                id: fx_id,
                kind: fk,
                center: ifc_xy_to_trazo(c[0], c[1]),
                width: w,
                depth: d,
                quarter_turns: qt,
                angle_rad: ang,
                electrical: None,
                structural_load_kn: None,
                pile: None,
            });
            register_element(
                &mut project,
                ent,
                Element::Fixture(fx_id),
                &mut imported_elements,
            );
            report.fixtures_imported += 1;
        }
    }

    // Pass 7: Structural Axes (`IfcGrid` + `IfcGridAxis`, Phase 5.4).
    import_structural_grids(&ctx, &mut project);

    // Track any other IFC product classes that were present in the file but not mapped.
    let handled_products: BTreeSet<&str> = [
        "IFCPROJECT",
        "IFCSITE",
        "IFCBUILDING",
        "IFCBUILDINGSTOREY",
        "IFCGRID",
        "IFCSPACE",
        "IFCWALL",
        "IFCWALLSTANDARDCASE",
        "IFCWALLELEMENTEDCASE",
        "IFCCURTAINWALL",
        "IFCDOOR",
        "IFCDOORSTANDARDCASE",
        "IFCWINDOW",
        "IFCWINDOWSTANDARDCASE",
        "IFCOPENINGELEMENT",
        "IFCSLAB",
        "IFCROOF",
        "IFCSTAIR",
        "IFCSTAIRFLIGHT",
        "IFCRAMP",
        "IFCRAMPFLIGHT",
        "IFCCOLUMN",
        "IFCCOLUMNSTANDARDCASE",
        "IFCBEAM",
        "IFCBEAMSTANDARDCASE",
        "IFCFOOTING",
        "IFCPIPESEGMENT",
        "IFCDUCTSEGMENT",
        "IFCCABLECARRIERSEGMENT",
        "IFCCABLESEGMENT",
        "IFCFLOWSEGMENT",
        "IFCDISTRIBUTIONFLOWELEMENT",
        "IFCOUTLET",
        "IFCSWITCHINGDEVICE",
        "IFCLIGHTFIXTURE",
        "IFCELECTRICDISTRIBUTIONBOARD",
        "IFCCOMMUNICATIONSAPPLIANCE",
        "IFCSANITARYTERMINAL",
        "IFCTANK",
        "IFCFLOWTERMINAL",
        "IFCFLOWCONTROLLER",
        "IFCFLOWSTORAGEDEVICE",
        "IFCELECTRICAPPLIANCE",
        "IFCFURNISHINGELEMENT",
        "IFCFURNITURE",
    ]
    .into_iter()
    .collect();

    for (kind, ids) in &doc.by_kind {
        if handled_products.contains(kind.as_str()) {
            continue;
        }
        // Only report product-like IFC classes (those carrying ObjectPlacement + Representation).
        let is_product_class = ids.first().and_then(|id| doc.get(*id)).is_some_and(|e| {
            e.args.len() >= 7
                && (e.arg_ref(5).is_some() || e.arg_ref(6).is_some())
                && !kind.starts_with("IFCREL")
                && !kind.starts_with("IFCPROPERTY")
                && !kind.starts_with("IFCELEMENTQUANTITY")
                && !kind.starts_with("IFCQUANTITY")
                && !kind.starts_with("IFCTYPE")
                && !kind.ends_with("TYPE")
                && !kind.ends_with("STYLE")
        });
        if is_product_class {
            let reason = if kind == "IFCREINFORCINGBAR" || kind == "IFCREINFORCINGMESH" {
                "armaduras 3D importadas apenas como referência (Trazo calcula armadura a partir da estrutura)"
            } else {
                "classe IFC ainda sem entidade nativa editável no Trazo"
            };
            skipped_counts
                .entry(kind.clone())
                .or_insert_with(|| (0, reason.to_owned()))
                .0 += ids.len();
        }
    }

    // Install storeys into `project` (activating lowest storey).
    if storeys.len() == 1 {
        let only = storeys.remove(0);
        project.wall_height = only.ceiling_height_m.max(2.0);
        install_floor_into_live(&mut project, only.data);
    } else {
        let mut levels = Vec::with_capacity(storeys.len());
        let mut first_data: Option<FloorPlanData> = None;
        let mut first_id = 0u64;
        let mut first_h = 2.80;
        for (i, st) in storeys.into_iter().enumerate() {
            let floor_id = project.id();
            if let Some(g) = st.guid {
                project.guids.elements.insert(floor_id, g);
            }
            if i == 0 {
                first_id = floor_id;
                first_h = st.ceiling_height_m.max(2.0);
                first_data = Some(st.data);
                levels.push(FloorLevel {
                    id: floor_id,
                    name: st.name,
                    elevation_m: st.elevation_m,
                    ceiling_height_m: first_h,
                    slab_thickness_m: st.slab_thickness_m,
                    data: FloorPlanData::default(),
                });
            } else {
                levels.push(FloorLevel {
                    id: floor_id,
                    name: st.name,
                    elevation_m: st.elevation_m,
                    ceiling_height_m: st.ceiling_height_m.max(2.0),
                    slab_thickness_m: st.slab_thickness_m,
                    data: st.data,
                });
            }
        }
        project.floors.levels = levels;
        project.floors.active_floor_id = Some(first_id);
        project.wall_height = first_h;
        if let Some(data) = first_data {
            install_floor_into_live(&mut project, data);
        }
    }

    // Post-pass: classifications, phasing `Status` and preserved external Psets.
    for (ifc_id, elem, guid) in &imported_elements {
        // 1. External Pset preservation (Eberick, TQS, Revit, ArchiCAD, custom Psets).
        if options.preserve_external_psets {
            let ext = ctx.external_psets_for(*ifc_id);
            if !ext.is_empty() {
                report.external_psets_preserved += ext.len();
                project
                    .parameters
                    .external_psets
                    .insert(guid.to_uuid_string(), ext);
            }
        }

        // 2. BIM Classifications (T-43).
        if options.import_classifications
            && let Some(cls_list) = ctx.classifications.get(ifc_id)
        {
            for (sys_name, code, title) in cls_list {
                let system = parse_classification_system(sys_name);
                let target = ClassificationTarget::Element {
                    element: *elem,
                    element_guid: guid.to_uuid_string(),
                };
                if project
                    .classification
                    .assign(
                        target,
                        system,
                        code,
                        (!title.is_empty()).then_some(title.as_str()),
                        AssignmentOrigin::Imported,
                        Some("IFC".to_owned()),
                    )
                    .is_ok()
                {
                    report.classifications_imported += 1;
                }
            }
        }

        // 3. Phasing status (`Pset_*Common.Status` = EXISTING / DEMOLISH).
        if let Some(status) = ctx.pset_prop(*ifc_id, "Status") {
            let up = status.trim().to_ascii_uppercase();
            if up == "EXISTING" {
                let _ = project.mark_existing(&[*elem]);
            } else if up == "DEMOLISH" {
                let _ = project.mark_existing(&[*elem]);
                let _ = project.demolish(&[*elem]);
            }
        }
    }

    // Auto-create enclosing terrain covering all storeys with 2 m margin so Trazo invariants hold.
    if let Some((min_pt, max_pt)) = compute_all_storeys_bounds(&project) {
        let pad = 2.0;
        let _ = project.set_terrain(
            Point::new((min_pt.x - pad).floor(), (min_pt.y - pad).floor()),
            Point::new((max_pt.x + pad).ceil(), (max_pt.y + pad).ceil()),
        );
    }

    project.ensure_all_guids();

    report.skipped = skipped_counts
        .into_iter()
        .map(|(k, (c, r))| (k, c, r))
        .collect();

    if report.total_imported() == 0 {
        report.warnings.push(
            "Nenhum elemento construtivo compatível com geometria válida foi encontrado no arquivo IFC."
                .to_owned(),
        );
    }

    report.summary = format!(
        "IFC ({}, unidade {}) importado: {} pavimento(s), {} parede(s), {} abertura(s), {} ambiente(s), {} pilar(es), {} viga(s), {} fundação(ões), {} trecho(s) MEP/telecom, {} item(ns)/equipamento(s), {} classificação(ões) e {} Pset(s) externo(s) preservado(s).",
        report.detected_schema,
        report.length_unit_label,
        report.storeys_imported,
        report.walls_imported,
        report.openings_imported,
        report.spaces_imported,
        report.columns_imported,
        report.beams_imported,
        report.footings_imported,
        report.runs_imported,
        report.fixtures_imported,
        report.classifications_imported,
        report.external_psets_preserved,
    );

    Ok((project, report))
}

fn install_floor_into_live(project: &mut Project, data: FloorPlanData) {
    project.walls = data.walls;
    project.rooms = data.rooms;
    project.openings = data.openings;
    project.fixtures = data.fixtures;
    project.drawings = data.drawings;
    project.dimensions = data.dimensions;
    project.notes = data.notes;
    project.markups = data.markups;
    project.circulations = data.circulations;
    project.conduits = data.conduits;
    project.runs = data.runs;
    project.structure.beams = data.beams;
    project.structure.balance_beams = data.balance_beams;
    project.structure.wall_foundations = data.wall_foundations;
    project.structure.roofs = data.roofs;
    project.structure.slabs = data.slabs;
    project.room_separators = data.room_separators;
    project.family_instances = data.family_instances;
    project.structure.steel_members = data.steel_members;
    project.structure.slab_framing = data.slab_framing;
}

fn extract_linear_endpoints(geom: &ExtractedGeom) -> Option<([f64; 3], [f64; 3])> {
    if geom.axis_3d.len() >= 2 {
        let a = geom.axis_3d[0];
        let b = *geom.axis_3d.last()?;
        if len3(sub3(b, a)) >= 0.02 {
            return Some((a, b));
        }
    }
    if !geom.has_bounds {
        return None;
    }
    let s = geom.size();
    let c = geom.center();
    // Pick longest axis from bounding box as fallback spine.
    if s[0] >= s[1] && s[0] >= s[2] && s[0] >= 0.05 {
        Some(([geom.min[0], c[1], c[2]], [geom.max[0], c[1], c[2]]))
    } else if s[1] >= s[0] && s[1] >= s[2] && s[1] >= 0.05 {
        Some(([c[0], geom.min[1], c[2]], [c[0], geom.max[1], c[2]]))
    } else if s[2] >= 0.05 {
        Some(([c[0], c[1], geom.min[2]], [c[0], c[1], geom.max[2]]))
    } else {
        None
    }
}

fn compute_all_storeys_bounds(project: &Project) -> Option<(Point, Point)> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut touch = |p: Point| {
        if p.x.is_finite() && p.y.is_finite() {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
    };

    let mut visit =
        |walls: &[Wall], fixtures: &[Fixture], runs: &[Run], rooms: &[Room], roofs: &[Roof]| {
            for w in walls {
                touch(w.start);
                touch(w.end);
            }
            for f in fixtures {
                let (a, b) = f.bounds();
                touch(a);
                touch(b);
            }
            for r in runs {
                touch(r.start);
                touch(r.end);
            }
            for rm in rooms {
                if let Some(poly) = &rm.frozen_outline {
                    for &p in poly {
                        touch(p);
                    }
                }
            }
            for rf in roofs {
                touch(rf.min);
                touch(rf.max);
            }
        };

    visit(
        &project.walls,
        &project.fixtures,
        &project.runs,
        &project.rooms,
        &project.structure.roofs,
    );
    for lvl in &project.floors.levels {
        visit(
            &lvl.data.walls,
            &lvl.data.fixtures,
            &lvl.data.runs,
            &lvl.data.rooms,
            &lvl.data.roofs,
        );
    }
    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        Some((Point::new(min_x, min_y), Point::new(max_x, max_y)))
    } else {
        None
    }
}

/// Decodes expanded Trazo `DoorType` + hinge flip from `IfcDoor` / `IfcDoorType`.
fn decode_door_typology(
    ent: &StepEntity,
    type_ent: Option<&StepEntity>,
) -> (Option<DoorType>, bool) {
    let tag_candidates = [
        ent.arg_str(4),
        type_ent.and_then(|t| t.arg_str(8)),
        ent.arg_str(12),
        type_ent.and_then(|t| t.arg_str(12)),
        type_ent.and_then(|t| t.arg_str(2)),
        ent.arg_str(2),
    ];
    for raw in tag_candidates.into_iter().flatten() {
        let low = raw.trim().to_ascii_lowercase();
        if low.contains("trazo:double_swing") {
            return (Some(DoorType::DoubleSwing), false);
        }
        if low.contains("trazo:uneven_swing") {
            return (Some(DoorType::UnevenSwing), false);
        }
        if low.contains("trazo:opposing_swing") {
            return (Some(DoorType::OpposingSwing), false);
        }
        if low.contains("trazo:double_sliding") {
            return (Some(DoorType::DoubleSliding), false);
        }
        if low.contains("trazo:bypass_sliding") {
            return (Some(DoorType::BypassSliding), false);
        }
        if low.contains("trazo:pocket_sliding") {
            return (Some(DoorType::PocketSliding), false);
        }
        if low.contains("trazo:sliding_glass") {
            return (Some(DoorType::SlidingGlass), false);
        }
        if low.contains("trazo:sliding") {
            return (Some(DoorType::Sliding), false);
        }
        if low.contains("trazo:pivot") || low == "pivot" {
            return (Some(DoorType::Pivot), false);
        }
        if low.contains("trazo:double_bifold") {
            return (Some(DoorType::DoubleBifold), false);
        }
        if low.contains("trazo:bifold") {
            return (Some(DoorType::Bifold), false);
        }
        if low.contains("trazo:overhead_garage") || low.contains("overhead_garage") {
            return (Some(DoorType::OverheadGarage), false);
        }
        if low.contains("trazo:revolving") {
            return (Some(DoorType::Revolving), false);
        }
        if low.contains("trazo:swing") {
            let flip = ent.arg_enum(11) == Some("SINGLE_SWING_RIGHT")
                || type_ent.and_then(|t| t.arg_enum(10)) == Some("SINGLE_SWING_RIGHT");
            return (Some(DoorType::Swing), flip);
        }
    }
    let op_enum = ent
        .arg_enum(11)
        .or_else(|| type_ent.and_then(|t| t.arg_enum(10)))
        .or_else(|| type_ent.and_then(|t| t.arg_enum(8)));
    match op_enum {
        Some("SINGLE_SWING_RIGHT") => (Some(DoorType::Swing), true),
        Some("SINGLE_SWING_LEFT") => (Some(DoorType::Swing), false),
        Some("DOUBLE_DOOR_SINGLE_SWING") => (Some(DoorType::DoubleSwing), false),
        Some("DOUBLE_DOOR_SINGLE_SWING_OPPOSITE_LEFT" | "DOUBLE_DOOR_SINGLE_SWING_OPPOSITE_RIGHT") => {
            (Some(DoorType::OpposingSwing), false)
        }
        Some("SLIDING_TO_LEFT" | "SLIDING_TO_RIGHT") => (Some(DoorType::Sliding), false),
        Some("DOUBLE_DOOR_SLIDING") => (Some(DoorType::DoubleSliding), false),
        Some("FOLDING_TO_LEFT" | "FOLDING_TO_RIGHT") => (Some(DoorType::Bifold), false),
        Some("DOUBLE_DOOR_FOLDING") => (Some(DoorType::DoubleBifold), false),
        Some("REVOLVING") => (Some(DoorType::Revolving), false),
        _ => (None, false),
    }
}

/// Decodes expanded Trazo `WindowType` from `IfcWindow` / `IfcWindowType`.
fn decode_window_typology(
    ent: &StepEntity,
    type_ent: Option<&StepEntity>,
) -> Option<WindowType> {
    let tag_candidates = [
        ent.arg_str(4),
        type_ent.and_then(|t| t.arg_str(8)),
        ent.arg_str(12),
        type_ent.and_then(|t| t.arg_str(12)),
        type_ent.and_then(|t| t.arg_str(2)),
        ent.arg_str(2),
    ];
    for raw in tag_candidates.into_iter().flatten() {
        let low = raw.trim().to_ascii_lowercase();
        if low.contains("trazo:basculante") || low.contains("basculante") {
            return Some(WindowType::Basculante);
        }
        if low.contains("trazo:maxim_ar") || low.contains("maxim") {
            return Some(WindowType::MaximAr);
        }
        if low.contains("trazo:casement") {
            return Some(WindowType::Casement);
        }
        if low.contains("trazo:tilt_turn") {
            return Some(WindowType::TiltTurn);
        }
        if low.contains("trazo:fixed") {
            return Some(WindowType::Fixed);
        }
        if low.contains("trazo:bay_window") || low.contains("bay window") {
            return Some(WindowType::BayWindow);
        }
        if low.contains("trazo:garden_window") || low.contains("garden window") {
            return Some(WindowType::GardenWindow);
        }
        if low.contains("trazo:window_wall") || low.contains("window wall") {
            return Some(WindowType::WindowWall);
        }
        if low.contains("trazo:sliding") {
            return Some(WindowType::Sliding);
        }
    }
    let part_enum = ent
        .arg_enum(11)
        .or_else(|| type_ent.and_then(|t| t.arg_enum(10)));
    match part_enum {
        Some("DOUBLE_PANEL_HORIZONTAL") => Some(WindowType::Sliding),
        Some("DOUBLE_PANEL_VERTICAL") => Some(WindowType::Casement),
        Some("TRIPLE_PANEL_VERTICAL") => Some(WindowType::BayWindow),
        Some("TRIPLE_PANEL_HORIZONTAL") => Some(WindowType::WindowWall),
        Some("SINGLE_PANEL") => Some(WindowType::Fixed),
        _ => None,
    }
}

/// Imports `IfcGrid` + `IfcGridAxis` into persistent `Project::structural_axes` (Phase 5.4).
fn import_structural_grids(ctx: &IfcContext<'_>, project: &mut Project) {
    let mut seq = 1usize;
    for grid in ctx.doc.entities_of("IFCGRID") {
        let placement = grid
            .arg_ref(5)
            .map(|pid| ctx.eval_placement(pid, 0))
            .unwrap_or_default();
        for list_idx in [7usize, 8, 9] {
            let Some(axis_refs) = grid.arg_list(list_idx) else {
                continue;
            };
            for item in axis_refs {
                let Some(aid) = item.as_ref() else {
                    continue;
                };
                let Some(axis_ent) = ctx.doc.get(aid) else {
                    continue;
                };
                if axis_ent.kind != "IFCGRIDAXIS" {
                    continue;
                }
                let Some(curve_id) = axis_ent.arg_ref(1) else {
                    continue;
                };
                let pts = ctx.extract_curve_points(curve_id, 0);
                if pts.len() < 2 {
                    continue;
                }
                let p0 = placement.point(pts[0]);
                let p1 = placement.point(pts[pts.len() - 1]);
                let start = ifc_xy_to_trazo(p0[0], p0[1]);
                let end = ifc_xy_to_trazo(p1[0], p1[1]);
                let label = axis_ent
                    .arg_str(0)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        let s = seq.to_string();
                        seq += 1;
                        s
                    });
                let _ = project.add_structural_axis(&label, start, end);
            }
        }
    }
}
