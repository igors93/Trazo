//! Native IFC4 exporter with IFC4.3 (`IFC4X3_ADD2`) adapter and automatic
//! IFC2x3 downgrader (T-44, #86).
//!
//! Converts Trazo's model coordinates (plan `(x, y)` metres with Y downwards, Z
//! upwards) to standard right-handed IFC 3D coordinates `(x, -y, z)` in metres.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::domain::circulation::{CirculationElement, CirculationKind};
use crate::domain::classification::IfcClassificationRef;
use crate::domain::element::Element;
use crate::domain::fixtures::{Fixture, FixtureKind};
use crate::domain::geometry::{Point, polygon_area};
use crate::domain::guid::{Guid, fnv1a_seed};
use crate::domain::model::{Opening, OpeningKind, Project, Room, Wall};
use crate::domain::openings::{DoorType, WindowType};
use crate::domain::phasing::PhaseStatus;
use crate::domain::reinforcement::model3d::RebarRole;
use crate::domain::roof::{Roof, RoofStyle};
use crate::domain::runs::{Run, RunGeom, RunKind};
use crate::domain::structure::Beam;

use super::step::{encode_opt_string, encode_real, encode_step_string};
use super::{IfcExportOptions, IfcExportReport, IfcSchema};

/// Internal STEP writer tracking entity IDs, unique IFC GlobalIds and class counts.
struct IfcWriter {
    schema: IfcSchema,
    next_id: u64,
    lines: Vec<String>,
    used_guids: BTreeSet<String>,
    class_counts: BTreeMap<String, usize>,
    owner_history: u64,
    model_ctx: u64,
    body_subctx: u64,
    axis_subctx: u64,
    world_origin: u64,
    dir_z: u64,
    dir_x: u64,
    dir_y: u64,
    dir_neg_z: u64,
    /// Cached `IfcMaterial` entity IDs by material name.
    materials: BTreeMap<String, u64>,
    /// Cached `IfcClassification` entity IDs by `(system_name, source, edition)`.
    classifications: BTreeMap<(String, String, String), u64>,
    /// Cached `IfcClassificationReference` entity IDs by `(cls_id, code, name)`.
    classification_refs: BTreeMap<(u64, String, String), u64>,
    /// Map `cls_ref_id -> Vec<product_id>` for batched `IfcRelAssociatesClassification`.
    classification_members: BTreeMap<u64, Vec<u64>>,
    /// Map `system_name -> Vec<product_id>` for `IfcSystem` grouping.
    system_members: BTreeMap<String, Vec<u64>>,
    /// Cached surface style IDs by RGB triple.
    styles: BTreeMap<[u8; 3], u64>,
    /// Cached `IfcDoorType` / `IfcWindowType` IDs and their member product IDs (IFC4/4.3).
    type_entities: BTreeMap<String, u64>,
    type_members: BTreeMap<u64, Vec<u64>>,
    /// Counter for deterministic fallback GUIDs.
    guid_seq: u64,
}

impl IfcWriter {
    fn new(schema: IfcSchema) -> Self {
        Self {
            schema,
            next_id: 1,
            lines: Vec::with_capacity(2048),
            used_guids: BTreeSet::new(),
            class_counts: BTreeMap::new(),
            owner_history: 0,
            model_ctx: 0,
            body_subctx: 0,
            axis_subctx: 0,
            world_origin: 0,
            dir_z: 0,
            dir_x: 0,
            dir_y: 0,
            dir_neg_z: 0,
            materials: BTreeMap::new(),
            classifications: BTreeMap::new(),
            classification_refs: BTreeMap::new(),
            classification_members: BTreeMap::new(),
            system_members: BTreeMap::new(),
            styles: BTreeMap::new(),
            type_entities: BTreeMap::new(),
            type_members: BTreeMap::new(),
            guid_seq: 1,
        }
    }

    fn emit(&mut self, class: &str, args: &str) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let upper = class.to_ascii_uppercase();
        self.lines.push(format!("#{id}={upper}({args});"));
        id
    }

    fn emit_product(&mut self, class: &str, args: &str) -> u64 {
        let upper = class.to_ascii_uppercase();
        *self.class_counts.entry(upper.clone()).or_insert(0) += 1;
        self.emit(&upper, args)
    }

    /// Allocates a guaranteed-unique 22-char IFC `GlobalId` (preserving `preferred` when valid & unused).
    fn unique_guid(&mut self, preferred: Option<Guid>, salt: &str) -> String {
        if let Some(g) = preferred
            && !g.is_nil()
        {
            let s = g.to_ifc_global_id();
            if self.used_guids.insert(s.clone()) {
                return s;
            }
        }
        loop {
            let seq = self.guid_seq;
            self.guid_seq += 1;
            let seed = fnv1a_seed(&[b"trazo-ifc", salt.as_bytes(), &seq.to_le_bytes()]);
            let s = Guid::seeded(seed, seq).to_ifc_global_id();
            if self.used_guids.insert(s.clone()) {
                return s;
            }
        }
    }

    fn pt3(&mut self, x: f64, y: f64, z: f64) -> u64 {
        let args = format!("({},{},{})", encode_real(x), encode_real(y), encode_real(z));
        self.emit("IFCCARTESIANPOINT", &args)
    }

    fn pt2(&mut self, x: f64, y: f64) -> u64 {
        let args = format!("({},{})", encode_real(x), encode_real(y));
        self.emit("IFCCARTESIANPOINT", &args)
    }

    fn dir3(&mut self, dx: f64, dy: f64, dz: f64) -> u64 {
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        let (x, y, z) = if len > 1e-12 {
            (dx / len, dy / len, dz / len)
        } else {
            (1.0, 0.0, 0.0)
        };
        let args = format!("({},{},{})", encode_real(x), encode_real(y), encode_real(z));
        self.emit("IFCDIRECTION", &args)
    }

    fn axis2_3d(&mut self, origin: u64, axis: Option<u64>, ref_dir: Option<u64>) -> u64 {
        let a = axis.map_or_else(|| "$".to_owned(), |id| format!("#{id}"));
        let r = ref_dir.map_or_else(|| "$".to_owned(), |id| format!("#{id}"));
        self.emit("IFCAXIS2PLACEMENT3D", &format!("#{origin},{a},{r}"))
    }

    fn local_placement(
        &mut self,
        parent: Option<u64>,
        x: f64,
        y: f64,
        z: f64,
        yaw_rad: f64,
    ) -> u64 {
        let pt = self.pt3(x, y, z);
        let ref_dir = if yaw_rad.abs() < 1e-9 {
            Some(self.dir_x)
        } else {
            Some(self.dir3(yaw_rad.cos(), yaw_rad.sin(), 0.0))
        };
        let placement = self.axis2_3d(pt, Some(self.dir_z), ref_dir);
        let rel = parent.map_or_else(|| "$".to_owned(), |id| format!("#{id}"));
        self.emit("IFCLOCALPLACEMENT", &format!("{rel},#{placement}"))
    }

    /// Creates a styled `IfcProductDefinitionShape` from a single `Body` solid item.
    fn body_shape(&mut self, solid_id: u64, rgb: Option<[u8; 3]>) -> u64 {
        self.body_shape_of(solid_id, rgb, "SweptSolid")
    }

    /// As [`Self::body_shape`], declaring the representation type its item
    /// needs (`IfcShapeRepresentationTypes`): `SweptSolid` takes swept areas,
    /// a swept disk (a rebar) is an `AdvancedSweptSolid`.
    fn body_shape_of(&mut self, solid_id: u64, rgb: Option<[u8; 3]>, rep_type: &str) -> u64 {
        if let Some(color) = rgb {
            self.attach_color(solid_id, color);
        }
        let body_rep = self.emit(
            "IFCSHAPEREPRESENTATION",
            &format!(
                "#{ctx},'Body','{rep_type}',(#{solid_id})",
                ctx = self.body_subctx
            ),
        );
        self.emit("IFCPRODUCTDEFINITIONSHAPE", &format!("$,$,(#{body_rep})"))
    }

    /// Creates a `Body` + `Axis` representation (used for walls so viewers & tools see both 3D solid and centreline).
    fn wall_shape(&mut self, solid_id: u64, length: f64, rgb: Option<[u8; 3]>) -> u64 {
        if let Some(color) = rgb {
            self.attach_color(solid_id, color);
        }
        let p0 = self.pt2(0.0, 0.0);
        let p1 = self.pt2(length.max(0.01), 0.0);
        let axis_poly = self.emit("IFCPOLYLINE", &format!("(#{p0},#{p1})"));
        let axis_rep = self.emit(
            "IFCSHAPEREPRESENTATION",
            &format!(
                "#{ctx},'Axis','Curve2D',(#{axis_poly})",
                ctx = self.axis_subctx
            ),
        );
        let body_rep = self.emit(
            "IFCSHAPEREPRESENTATION",
            &format!(
                "#{ctx},'Body','SweptSolid',(#{solid_id})",
                ctx = self.body_subctx
            ),
        );
        self.emit(
            "IFCPRODUCTDEFINITIONSHAPE",
            &format!("$,$,(#{axis_rep},#{body_rep})"),
        )
    }

    fn attach_color(&mut self, geom_item_id: u64, rgb: [u8; 3]) {
        let style_id = if let Some(&cached) = self.styles.get(&rgb) {
            cached
        } else {
            let r = f64::from(rgb[0]) / 255.0;
            let g = f64::from(rgb[1]) / 255.0;
            let b = f64::from(rgb[2]) / 255.0;
            let col = self.emit(
                "IFCCOLOURRGB",
                &format!("$,{},{},{}", encode_real(r), encode_real(g), encode_real(b)),
            );
            let rendering = self.emit(
                "IFCSURFACESTYLERENDERING",
                &format!("#{col},0.0,$,$,$,$,$,$,.NOTDEFINED."),
            );
            let surface_style = self.emit(
                "IFCSURFACESTYLE",
                &format!(
                    "'Color_{}_{}_{}',.BOTH.,(#{rendering})",
                    rgb[0], rgb[1], rgb[2]
                ),
            );
            let style_ref = if self.schema == IfcSchema::Ifc2x3 {
                self.emit(
                    "IFCPRESENTATIONSTYLEASSIGNMENT",
                    &format!("(#{surface_style})"),
                )
            } else {
                surface_style
            };
            self.styles.insert(rgb, style_ref);
            style_ref
        };
        self.emit("IFCSTYLEDITEM", &format!("#{geom_item_id},(#{style_id}),$"));
    }

    /// A profile's position: omitted at the origin where the schema allows
    /// it (IFC4), always written in IFC2X3, where `Position` is mandatory.
    fn profile_position(&mut self, center_x: f64, center_y: f64) -> String {
        if self.schema != IfcSchema::Ifc2x3 && center_x.abs() < 1e-9 && center_y.abs() < 1e-9 {
            return "$".to_owned();
        }
        let pt = self.pt2(center_x, center_y);
        let a2 = self.emit("IFCAXIS2PLACEMENT2D", &format!("#{pt},$"));
        format!("#{a2}")
    }

    /// Extrudes an axis-aligned rectangle `[0..x_len] × [-y_dim/2..+y_dim/2]` or centred `[-x/2..x/2] × [-y/2..y/2]` along +Z.
    fn rect_extrusion(
        &mut self,
        x_dim: f64,
        y_dim: f64,
        height: f64,
        center_x: f64,
        center_y: f64,
    ) -> u64 {
        let x = x_dim.max(0.005);
        let y = y_dim.max(0.005);
        let h = height.max(0.005);
        let pos2d = self.profile_position(center_x, center_y);
        let profile = self.emit(
            "IFCRECTANGLEPROFILEDEF",
            &format!(".AREA.,$,{pos2d},{},{}", encode_real(x), encode_real(y)),
        );
        let pos3d = self.axis2_3d(self.world_origin, Some(self.dir_z), Some(self.dir_x));
        self.emit(
            "IFCEXTRUDEDAREASOLID",
            &format!(
                "#{profile},#{pos3d},#{dz},{}",
                encode_real(h),
                dz = self.dir_z
            ),
        )
    }

    /// Extrudes a closed 2D polygon `(x, y)` (already in IFC Y-up coords) vertically by `height` along +Z.
    fn polygon_extrusion(&mut self, pts: &[(f64, f64)], height: f64) -> Option<u64> {
        if pts.len() < 3 {
            return None;
        }
        let mut pt_ids = Vec::with_capacity(pts.len() + 1);
        for &(x, y) in pts {
            pt_ids.push(self.pt2(x, y));
        }
        // Explicitly close the polyline loop (required by EXPRESS WR on IfcArbitraryClosedProfileDef).
        if let Some(&first) = pt_ids.first() {
            pt_ids.push(first);
        }
        let list = id_list(&pt_ids);
        let curve = self.emit("IFCPOLYLINE", &format!("({list})"));
        let profile = self.emit(
            "IFCARBITRARYCLOSEDPROFILEDEF",
            &format!(".AREA.,$,#{curve}"),
        );
        let pos3d = self.axis2_3d(self.world_origin, Some(self.dir_z), Some(self.dir_x));
        let h = height.max(0.005);
        Some(self.emit(
            "IFCEXTRUDEDAREASOLID",
            &format!(
                "#{profile},#{pos3d},#{dz},{}",
                encode_real(h),
                dz = self.dir_z
            ),
        ))
    }

    /// Extrudes a circle of `radius` along +Z by `length` (used for columns, pipes, cables, conduits).
    fn circle_extrusion(&mut self, radius: f64, length: f64) -> u64 {
        let r = radius.max(0.003);
        let l = length.max(0.005);
        let pos2d = self.profile_position(0.0, 0.0);
        let profile = self.emit(
            "IFCCIRCLEPROFILEDEF",
            &format!(".AREA.,$,{pos2d},{}", encode_real(r)),
        );
        let pos3d = self.axis2_3d(self.world_origin, Some(self.dir_z), Some(self.dir_x));
        self.emit(
            "IFCEXTRUDEDAREASOLID",
            &format!(
                "#{profile},#{pos3d},#{dz},{}",
                encode_real(l),
                dz = self.dir_z
            ),
        )
    }

    /// Places a 3D segment from `a = [x,y,z]` to `b = [x,y,z]` (in IFC Y-up storey coords) with local +Z along `b - a`.
    fn segment_placement(&mut self, parent: u64, a: [f64; 3], b: [f64; 3]) -> (u64, f64) {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let dz = b[2] - a[2];
        let len = (dx * dx + dy * dy + dz * dz).sqrt().max(0.005);
        let ux = dx / len;
        let uy = dy / len;
        let uz = dz / len;
        // Choose a perpendicular reference X axis (horizontal left when non-vertical, else +X).
        let (rx, ry, rz) = if uz.abs() < 0.999 {
            let hx = -uy;
            let hy = ux;
            let hl = (hx * hx + hy * hy).sqrt().max(1e-9);
            (hx / hl, hy / hl, 0.0)
        } else {
            (1.0, 0.0, 0.0)
        };
        let orig = self.pt3(a[0], a[1], a[2]);
        let axis = self.dir3(ux, uy, uz);
        let ref_d = self.dir3(rx, ry, rz);
        let a2 = self.axis2_3d(orig, Some(axis), Some(ref_d));
        let lp = self.emit("IFCLOCALPLACEMENT", &format!("#{parent},#{a2}"));
        (lp, len)
    }

    fn material(&mut self, name: &str) -> u64 {
        let trimmed = name.trim();
        let key = if trimmed.is_empty() {
            "Concreto / Alvenaria"
        } else {
            trimmed
        };
        if let Some(&id) = self.materials.get(key) {
            return id;
        }
        let id = if self.schema == IfcSchema::Ifc2x3 {
            self.emit("IFCMATERIAL", &encode_step_string(key))
        } else {
            self.emit("IFCMATERIAL", &format!("{},$,$", encode_step_string(key)))
        };
        self.materials.insert(key.to_owned(), id);
        id
    }

    fn attach_pset(&mut self, product_id: u64, pset_name: &str, props: &[(&str, String)]) {
        if props.is_empty() {
            return;
        }
        let mut prop_ids = Vec::with_capacity(props.len());
        for (k, val_expr) in props {
            let pid = self.emit(
                "IFCPROPERTYSINGLEVALUE",
                &format!("{},$,{val_expr},$", encode_step_string(k)),
            );
            prop_ids.push(pid);
        }
        let pset_guid = self.unique_guid(None, &format!("pset-{product_id}-{pset_name}"));
        let list = id_list(&prop_ids);
        let pset_id = self.emit(
            "IFCPROPERTYSET",
            &format!(
                "{},#{oh},{},$,({list})",
                encode_step_string(&pset_guid),
                encode_step_string(pset_name),
                oh = self.owner_history
            ),
        );
        let rel_guid = self.unique_guid(None, &format!("relpset-{product_id}-{pset_name}"));
        self.emit(
            "IFCRELDEFINESBYPROPERTIES",
            &format!(
                "{},#{oh},$,$,(#{product_id}),#{pset_id}",
                encode_step_string(&rel_guid),
                oh = self.owner_history
            ),
        );
    }

    fn attach_quantities(
        &mut self,
        product_id: u64,
        qto_name: &str,
        quantities: &[(&str, &str, f64)],
    ) {
        if quantities.is_empty() {
            return;
        }
        let mut q_ids = Vec::with_capacity(quantities.len());
        for &(ifc_q_kind, name, val) in quantities {
            let args = if self.schema == IfcSchema::Ifc2x3 {
                format!("{},$,$,{}", encode_step_string(name), encode_real(val))
            } else {
                format!("{},$,$,{},$", encode_step_string(name), encode_real(val))
            };
            q_ids.push(self.emit(ifc_q_kind, &args));
        }
        let qto_guid = self.unique_guid(None, &format!("qto-{product_id}-{qto_name}"));
        let list = id_list(&q_ids);
        let qto_id = self.emit(
            "IFCELEMENTQUANTITY",
            &format!(
                "{},#{oh},{},$,$,({list})",
                encode_step_string(&qto_guid),
                encode_step_string(qto_name),
                oh = self.owner_history
            ),
        );
        let rel_guid = self.unique_guid(None, &format!("relqto-{product_id}-{qto_name}"));
        self.emit(
            "IFCRELDEFINESBYPROPERTIES",
            &format!(
                "{},#{oh},$,$,(#{product_id}),#{qto_id}",
                encode_step_string(&rel_guid),
                oh = self.owner_history
            ),
        );
    }

    fn record_classifications(&mut self, product_id: u64, refs: &[IfcClassificationRef]) {
        for r in refs {
            let cls_key = (r.system_name.clone(), r.source.clone(), r.edition.clone());
            let cls_id = if let Some(&id) = self.classifications.get(&cls_key) {
                id
            } else {
                let id = if self.schema == IfcSchema::Ifc2x3 {
                    self.emit(
                        "IFCCLASSIFICATION",
                        &format!(
                            "{},{},$,{}",
                            encode_step_string(&r.source),
                            encode_step_string(&r.edition),
                            encode_step_string(&r.system_name)
                        ),
                    )
                } else {
                    self.emit(
                        "IFCCLASSIFICATION",
                        &format!(
                            "{},{},$,{},$,{},$",
                            encode_step_string(&r.source),
                            encode_step_string(&r.edition),
                            encode_step_string(&r.system_name),
                            encode_opt_string(Some(&r.location))
                        ),
                    )
                };
                self.classifications.insert(cls_key, id);
                id
            };

            let ref_key = (cls_id, r.item_reference.clone(), r.name.clone());
            let ref_id = if let Some(&id) = self.classification_refs.get(&ref_key) {
                id
            } else {
                let id = if self.schema == IfcSchema::Ifc2x3 {
                    self.emit(
                        "IFCCLASSIFICATIONREFERENCE",
                        &format!(
                            "{},{},{},#{cls_id}",
                            encode_opt_string(Some(&r.location)),
                            encode_step_string(&r.item_reference),
                            encode_step_string(&r.name)
                        ),
                    )
                } else {
                    self.emit(
                        "IFCCLASSIFICATIONREFERENCE",
                        &format!(
                            "{},{},{},#{cls_id},$,$",
                            encode_opt_string(Some(&r.location)),
                            encode_step_string(&r.item_reference),
                            encode_step_string(&r.name)
                        ),
                    )
                };
                self.classification_refs.insert(ref_key, id);
                id
            };
            self.classification_members
                .entry(ref_id)
                .or_default()
                .push(product_id);
        }
    }

    fn record_system_member(&mut self, system_name: &str, product_id: u64) {
        let name = if system_name.trim().is_empty() {
            "Instalações Prediais"
        } else {
            system_name.trim()
        };
        self.system_members
            .entry(name.to_owned())
            .or_default()
            .push(product_id);
    }

    fn attach_custom_and_preserved_psets(
        &mut self,
        project: &Project,
        element: Element,
        product_id: u64,
    ) {
        let custom = project.custom_parameters_of(element);
        let owned_custom: Vec<(String, String)> = custom
            .iter()
            .filter_map(|(def, val)| {
                val.as_ref().map(|v| {
                    (
                        def.name.clone(),
                        format!("IFCTEXT({})", encode_step_string(&v.as_text())),
                    )
                })
            })
            .collect();
        if !owned_custom.is_empty() {
            let borrowed: Vec<(&str, String)> = owned_custom
                .iter()
                .map(|(k, v)| (k.as_str(), v.clone()))
                .collect();
            self.attach_pset(product_id, "Pset_TrazoCustom", &borrowed);
        }

        if let Some(guid) = project.guids.element_guid(element.id()) {
            let uuid_key = guid.to_uuid_string();
            let ifc_key = guid.to_ifc_global_id();
            let psets = project
                .parameters
                .external_psets
                .get(&uuid_key)
                .or_else(|| project.parameters.external_psets.get(&ifc_key));
            if let Some(list) = psets {
                for ext in list {
                    let borrowed: Vec<(&str, String)> = ext
                        .properties
                        .iter()
                        .map(|(k, v)| (k.as_str(), format!("IFCLABEL({})", encode_step_string(v))))
                        .collect();
                    self.attach_pset(product_id, &ext.name, &borrowed);
                }
            }
        }
    }
}

fn id_list(ids: &[u64]) -> String {
    ids.iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// Converts Trazo plan `(x, y)` (Y-down) to IFC plan `(x, -y)` (Y-up).
fn to_ifc_xy(p: Point) -> (f64, f64) {
    (p.x, -p.y)
}

fn phase_status_ifc(project: &Project, element: Element) -> &'static str {
    match project.phase_status(element, project.phasing.current) {
        PhaseStatus::Existing => "EXISTING",
        PhaseStatus::Demolished | PhaseStatus::Temporary | PhaseStatus::Gone => "DEMOLISH",
        PhaseStatus::New | PhaseStatus::Future => "NEW",
    }
}

struct ExportStorey<'a> {
    name: String,
    elevation_m: f64,
    ceiling_h: f64,
    slab_h: f64,
    guid: Option<Guid>,
    walls: &'a [Wall],
    rooms: &'a [Room],
    openings: &'a [Opening],
    fixtures: &'a [Fixture],
    beams: &'a [Beam],
    roofs: &'a [Roof],
    circulations: &'a [CirculationElement],
    runs: &'a [Run],
}

fn collect_export_storeys(project: &Project) -> Vec<ExportStorey<'_>> {
    if project.floors.levels.is_empty() {
        return vec![ExportStorey {
            name: "Térreo".to_owned(),
            elevation_m: 0.0,
            ceiling_h: project.wall_height.max(0.5),
            slab_h: 0.12,
            guid: None,
            walls: &project.walls,
            rooms: &project.rooms,
            openings: &project.openings,
            fixtures: &project.fixtures,
            beams: &project.structure.beams,
            roofs: &project.structure.roofs,
            circulations: &project.circulations,
            runs: &project.runs,
        }];
    }
    let active_id = project.floors.active_floor_id;
    let mut storeys: Vec<ExportStorey<'_>> = project
        .floors
        .levels
        .iter()
        .map(|lvl| {
            let active = Some(lvl.id) == active_id;
            ExportStorey {
                name: lvl.name.clone(),
                elevation_m: lvl.elevation_m,
                ceiling_h: lvl.ceiling_height_m.max(0.5),
                slab_h: lvl.slab_thickness_m.clamp(0.05, 0.50),
                guid: project.guids.element_guid(lvl.id),
                walls: if active {
                    &project.walls
                } else {
                    &lvl.data.walls
                },
                rooms: if active {
                    &project.rooms
                } else {
                    &lvl.data.rooms
                },
                openings: if active {
                    &project.openings
                } else {
                    &lvl.data.openings
                },
                fixtures: if active {
                    &project.fixtures
                } else {
                    &lvl.data.fixtures
                },
                beams: if active {
                    &project.structure.beams
                } else {
                    &lvl.data.beams
                },
                roofs: if active {
                    &project.structure.roofs
                } else {
                    &lvl.data.roofs
                },
                circulations: if active {
                    &project.circulations
                } else {
                    &lvl.data.circulations
                },
                runs: if active {
                    &project.runs
                } else {
                    &lvl.data.runs
                },
            }
        })
        .collect();
    storeys.sort_by(|a, b| a.elevation_m.total_cmp(&b.elevation_m));
    storeys
}

/// Exports `project` to a full STEP ISO 10303-21 IFC file for `options.schema`.
pub fn export_project(
    project: &Project,
    options: &IfcExportOptions,
) -> Result<(String, IfcExportReport), String> {
    let mut proj = project.clone();
    proj.ensure_all_guids();

    let schema = options.schema;
    let mut w = IfcWriter::new(schema);
    let mut omissions: Vec<String> = Vec::new();

    // 1. OwnerHistory, Application, Units, Representation Contexts.
    let author_name = if !options.author.trim().is_empty() {
        options.author.trim()
    } else if !proj.info.author.trim().is_empty() {
        proj.info.author.trim()
    } else {
        "Trazo"
    };
    let org_name = if !options.organization.trim().is_empty() {
        options.organization.trim()
    } else {
        "Trazo"
    };
    let person = w.emit(
        "IFCPERSON",
        &format!("$,{},$,$,$,$,$,$", encode_step_string(author_name)),
    );
    let org = w.emit(
        "IFCORGANIZATION",
        &format!("$,{},$,$,$", encode_step_string(org_name)),
    );
    let p_and_o = w.emit("IFCPERSONANDORGANIZATION", &format!("#{person},#{org},$"));
    let app_dev = w.emit("IFCORGANIZATION", "$,'Trazo','Trazo CAD/BIM',$,$");
    let app = w.emit(
        "IFCAPPLICATION",
        &format!("#{app_dev},'{}','Trazo','Trazo'", env!("CARGO_PKG_VERSION")),
    );
    w.owner_history = w.emit(
        "IFCOWNERHISTORY",
        &format!("#{p_and_o},#{app},$,.ADDED.,1765000000,$,$,1765000000"),
    );

    w.world_origin = w.pt3(0.0, 0.0, 0.0);
    w.dir_z = w.dir3(0.0, 0.0, 1.0);
    w.dir_x = w.dir3(1.0, 0.0, 0.0);
    w.dir_y = w.dir3(0.0, 1.0, 0.0);
    w.dir_neg_z = w.dir3(0.0, 0.0, -1.0);

    let wcs = w.axis2_3d(w.world_origin, Some(w.dir_z), Some(w.dir_x));
    let true_north_deg = proj.true_north_deg();
    let tn_rad = true_north_deg.to_radians();
    // IFC TrueNorth 2D direction vector: (sin(angle), cos(angle)) for clockwise azimuth from +Y.
    let true_north = w.emit(
        "IFCDIRECTION",
        &format!(
            "({},{})",
            encode_real(tn_rad.sin()),
            encode_real(tn_rad.cos())
        ),
    );
    w.model_ctx = w.emit(
        "IFCGEOMETRICREPRESENTATIONCONTEXT",
        &format!("$,'Model',3,1.0E-5,#{wcs},#{true_north}"),
    );
    w.body_subctx = w.emit(
        "IFCGEOMETRICREPRESENTATIONSUBCONTEXT",
        &format!(
            "'Body','Model',*,*,*,*,#{ctx},$,.MODEL_VIEW.,$",
            ctx = w.model_ctx
        ),
    );
    w.axis_subctx = w.emit(
        "IFCGEOMETRICREPRESENTATIONSUBCONTEXT",
        &format!(
            "'Axis','Model',*,*,*,*,#{ctx},$,.GRAPH_VIEW.,$",
            ctx = w.model_ctx
        ),
    );

    let u_len = w.emit("IFCSIUNIT", "*,.LENGTHUNIT.,$,.METRE.");
    let u_area = w.emit("IFCSIUNIT", "*,.AREAUNIT.,$,.SQUARE_METRE.");
    let u_vol = w.emit("IFCSIUNIT", "*,.VOLUMEUNIT.,$,.CUBIC_METRE.");
    let u_ang = w.emit("IFCSIUNIT", "*,.PLANEANGLEUNIT.,$,.RADIAN.");
    let u_mass = w.emit("IFCSIUNIT", "*,.MASSUNIT.,.KILO.,.GRAM.");
    let units = w.emit(
        "IFCUNITASSIGNMENT",
        &format!("(#{u_len},#{u_area},#{u_vol},#{u_ang},#{u_mass})"),
    );

    let proj_guid = w.unique_guid(Some(proj.guids.project), "project");
    let proj_name = if proj.name.trim().is_empty() {
        "Projeto Trazo"
    } else {
        proj.name.trim()
    };
    let ifc_project = w.emit(
        "IFCPROJECT",
        &format!(
            "{},#{oh},{},{},$,{},$,(#{ctx}),#{units}",
            encode_step_string(&proj_guid),
            encode_step_string(proj_name),
            encode_opt_string(Some(&proj.info.address)),
            encode_opt_string(Some(&proj.info.work)),
            oh = w.owner_history,
            ctx = w.model_ctx
        ),
    );

    // 2. Georeferencing (IfcProjectedCRS + IfcMapConversion in IFC4/IFC4.3; downgraded in IFC2x3).
    let mut georeferenced = false;
    let active_geo = proj.georeference.sites.get(proj.georeference.active);
    if let Some(geo) = active_geo {
        georeferenced = true;
        let epsg = format!("EPSG:{}", geo.crs.epsg());
        let rot_rad = (-geo.grid_rotation_deg).to_radians();
        if schema == IfcSchema::Ifc2x3 {
            omissions.push(format!(
                "IFC2x3 não possui IfcMapConversion/IfcProjectedCRS nativos: georreferenciamento {epsg} rebaixado para Pset_MapConversion em IfcSite."
            ));
        } else {
            let zone_label = match geo.crs {
                crate::domain::georef::Crs::Utm { zone, south } => {
                    format!("{zone}{}", if south { "S" } else { "N" })
                }
            };
            let crs_id = w.emit(
                "IFCPROJECTEDCRS",
                &format!(
                    "{},{},'SIRGAS 2000',$,'UTM',{},#{u_len}",
                    encode_step_string(&epsg),
                    encode_step_string(&geo.name),
                    encode_step_string(&zone_label)
                ),
            );
            w.emit(
                "IFCMAPCONVERSION",
                &format!(
                    "#{ctx},#{crs_id},{},{},{},{},{},1.0",
                    encode_real(geo.base_east),
                    encode_real(geo.base_north),
                    encode_real(geo.base_level),
                    encode_real(rot_rad.cos()),
                    encode_real(rot_rad.sin()),
                    ctx = w.model_ctx
                ),
            );
        }
    }

    // 3. Spatial structure: IfcSite -> IfcBuilding -> IfcBuildingStorey(s).
    let site_lp = w.local_placement(None, 0.0, 0.0, 0.0, 0.0);
    let site_guid = w.unique_guid(None, "site");
    let site_shape = if let Some(terrain) = &proj.terrain {
        let poly: Vec<(f64, f64)> = terrain.outline().into_iter().map(to_ifc_xy).collect();
        if let Some(solid) = w.polygon_extrusion(&poly, 0.05) {
            let s = w.body_shape(solid, Some([192, 206, 178]));
            format!("#{s}")
        } else {
            "$".to_owned()
        }
    } else {
        "$".to_owned()
    };
    let ifc_site = w.emit(
        "IFCSITE",
        &format!(
            "{},#{oh},'Terreno',$,$,#{site_lp},{site_shape},$,.ELEMENT.,$,$,0.0,$,$",
            encode_step_string(&site_guid),
            oh = w.owner_history
        ),
    );
    if schema == IfcSchema::Ifc2x3
        && let Some(geo) = active_geo
    {
        let epsg = format!("EPSG:{}", geo.crs.epsg());
        let rot_rad = (-geo.grid_rotation_deg).to_radians();
        w.attach_pset(
            ifc_site,
            "Pset_MapConversion",
            &[
                ("CRS", format!("IFCLABEL({})", encode_step_string(&epsg))),
                (
                    "Eastings",
                    format!("IFCREAL({})", encode_real(geo.base_east)),
                ),
                (
                    "Northings",
                    format!("IFCREAL({})", encode_real(geo.base_north)),
                ),
                (
                    "OrthogonalHeight",
                    format!("IFCREAL({})", encode_real(geo.base_level)),
                ),
                (
                    "XAxisAbscissa",
                    format!("IFCREAL({})", encode_real(rot_rad.cos())),
                ),
                (
                    "XAxisOrdinate",
                    format!("IFCREAL({})", encode_real(rot_rad.sin())),
                ),
            ],
        );
    }
    if proj.terrain.is_some() {
        let t_refs = proj.ifc_classification_references(Element::Terrain(1));
        w.record_classifications(ifc_site, &t_refs);
    }

    let bldg_lp = w.local_placement(Some(site_lp), 0.0, 0.0, 0.0, 0.0);
    let bldg_guid = w.unique_guid(None, "building");
    let ifc_building = w.emit(
        "IFCBUILDING",
        &format!(
            "{},#{oh},{},$,$,#{bldg_lp},$,$,.ELEMENT.,0.0,0.0,$",
            encode_step_string(&bldg_guid),
            encode_step_string(proj_name),
            oh = w.owner_history
        ),
    );

    let rel_proj_site_guid = w.unique_guid(None, "agg-proj-site");
    w.emit(
        "IFCRELAGGREGATES",
        &format!(
            "{},#{oh},$,$,#{ifc_project},(#{ifc_site})",
            encode_step_string(&rel_proj_site_guid),
            oh = w.owner_history
        ),
    );
    let rel_site_bldg_guid = w.unique_guid(None, "agg-site-bldg");
    w.emit(
        "IFCRELAGGREGATES",
        &format!(
            "{},#{oh},$,$,#{ifc_site},(#{ifc_building})",
            encode_step_string(&rel_site_bldg_guid),
            oh = w.owner_history
        ),
    );

    // Track if any IFC2x3 downgrades happened for honest omission reporting.
    let mut downgraded_mep_count = 0usize;
    let mut approximated_curved_walls = 0usize;
    let mut rebars_exported = 0usize;

    let storeys = collect_export_storeys(&proj);
    let mut storey_ids = Vec::with_capacity(storeys.len());

    for (s_idx, storey) in storeys.iter().enumerate() {
        let storey_lp = w.local_placement(Some(bldg_lp), 0.0, 0.0, storey.elevation_m, 0.0);
        let st_guid = w.unique_guid(storey.guid, &format!("storey-{s_idx}"));
        let ifc_storey = w.emit(
            "IFCBUILDINGSTOREY",
            &format!(
                "{},#{oh},{},$,$,#{storey_lp},$,$,.ELEMENT.,{}",
                encode_step_string(&st_guid),
                encode_step_string(&storey.name),
                encode_real(storey.elevation_m),
                oh = w.owner_history
            ),
        );
        storey_ids.push(ifc_storey);

        let mut contained_products: Vec<u64> = Vec::new();
        let mut space_ids: Vec<u64> = Vec::new();
        let mut wall_id_to_ifc: BTreeMap<u64, (u64, u64, &Wall)> = BTreeMap::new();

        // 3a. Walls (with composite IfcMaterialLayerSet, phasing Status, LoadBearing and quantities).
        for wall in storey.walls {
            let len = wall.length();
            if len < 0.01 {
                continue;
            }
            if wall.shape.sagitta_m.abs() > 1e-4 {
                approximated_curved_walls += 1;
            }
            let (sx, sy) = to_ifc_xy(wall.start);
            let (ex, ey) = to_ifc_xy(wall.end);
            let yaw = (ey - sy).atan2(ex - sx);
            let h = wall.height_m.unwrap_or(storey.ceiling_h).max(0.2);
            let thick = wall.thickness().max(0.05);
            let wall_lp = w.local_placement(Some(storey_lp), sx, sy, 0.0, yaw);
            let solid = w.rect_extrusion(len, thick, h, len * 0.5, 0.0);
            let is_curtain = wall.shape.curtain.is_some();
            let color = if is_curtain {
                [150, 200, 224]
            } else {
                [215, 210, 202]
            };
            let shape = w.wall_shape(solid, len, Some(color));
            let guid = w.unique_guid(
                proj.guids.element_guid(wall.id),
                &format!("wall-{}", wall.id),
            );
            let masonry = wall.masonry.as_ref().unwrap_or(&proj.masonry);
            let wall_name = format!("Parede W{} · {}", wall.id, masonry.name);
            let tag = format!("W{}", wall.id);

            let (ifc_class, extra_pred) = if is_curtain {
                (
                    "IFCCURTAINWALL",
                    if schema == IfcSchema::Ifc2x3 {
                        ""
                    } else {
                        ",.USERDEFINED."
                    },
                )
            } else {
                (
                    "IFCWALL",
                    if schema == IfcSchema::Ifc2x3 {
                        ""
                    } else {
                        ",.SOLIDWALL."
                    },
                )
            };
            let ifc_wall = w.emit_product(
                ifc_class,
                &format!(
                    "{},#{oh},{},$,{},#{wall_lp},#{shape},{}{extra_pred}",
                    encode_step_string(&guid),
                    encode_step_string(&wall_name),
                    encode_step_string(&masonry.name),
                    encode_step_string(&tag),
                    oh = w.owner_history
                ),
            );
            contained_products.push(ifc_wall);
            wall_id_to_ifc.insert(wall.id, (ifc_wall, wall_lp, wall));

            // Composite material layers (`IfcMaterialLayerSet` + `IfcMaterialLayerSetUsage`).
            let layers_spec: Vec<(String, f64)> = if let Some(asm) = &wall.assembly
                && !asm.layers.is_empty()
            {
                asm.layers
                    .iter()
                    .map(|l| (l.name.clone(), l.thickness_m.max(0.002)))
                    .collect()
            } else {
                let plaster = masonry.plaster.clamp(0.005, 0.04);
                let core = (thick - 2.0 * plaster).max(0.04);
                vec![
                    ("Reboco externo".to_owned(), plaster),
                    (masonry.name.clone(), core),
                    ("Reboco interno".to_owned(), plaster),
                ]
            };
            let mut layer_ids = Vec::with_capacity(layers_spec.len());
            for (lname, lthick) in &layers_spec {
                let mat = w.material(lname);
                let lid = if schema == IfcSchema::Ifc2x3 {
                    w.emit(
                        "IFCMATERIALLAYER",
                        &format!("#{mat},{},.F.", encode_real(*lthick)),
                    )
                } else {
                    w.emit(
                        "IFCMATERIALLAYER",
                        &format!(
                            "#{mat},{},.F.,{},$,$,$",
                            encode_real(*lthick),
                            encode_step_string(lname)
                        ),
                    )
                };
                layer_ids.push(lid);
            }
            let llist = id_list(&layer_ids);
            let lset = if schema == IfcSchema::Ifc2x3 {
                w.emit(
                    "IFCMATERIALLAYERSET",
                    &format!("({llist}),{}", encode_step_string(&masonry.name)),
                )
            } else {
                w.emit(
                    "IFCMATERIALLAYERSET",
                    &format!("({llist}),{},$", encode_step_string(&masonry.name)),
                )
            };
            let usage = if schema == IfcSchema::Ifc2x3 {
                w.emit(
                    "IFCMATERIALLAYERSETUSAGE",
                    &format!("#{lset},.AXIS2.,.POSITIVE.,{}", encode_real(-thick * 0.5)),
                )
            } else {
                w.emit(
                    "IFCMATERIALLAYERSETUSAGE",
                    &format!("#{lset},.AXIS2.,.POSITIVE.,{},$", encode_real(-thick * 0.5)),
                )
            };
            let rel_mat_guid = w.unique_guid(None, &format!("mat-wall-{}", wall.id));
            w.emit(
                "IFCRELASSOCIATESMATERIAL",
                &format!(
                    "{},#{oh},$,$,(#{ifc_wall}),#{usage}",
                    encode_step_string(&rel_mat_guid),
                    oh = w.owner_history
                ),
            );

            // Pset_WallCommon (LoadBearing, Status from phasing, Reference).
            let load_bearing = masonry.name.to_lowercase().contains("estrutural");
            let status = phase_status_ifc(&proj, Element::Wall(wall.id));
            w.attach_pset(
                ifc_wall,
                "Pset_WallCommon",
                &[
                    (
                        "Reference",
                        format!("IFCIDENTIFIER({})", encode_step_string(&masonry.name)),
                    ),
                    (
                        "LoadBearing",
                        format!("IFCBOOLEAN({})", if load_bearing { ".T." } else { ".F." }),
                    ),
                    ("Status", format!("IFCLABEL('{status}')")),
                ],
            );
            let gross_area = len * h;
            let op_area: f64 = storey
                .openings
                .iter()
                .filter(|o| o.wall_id == wall.id)
                .map(|o| o.width() * o.height().unwrap_or(h))
                .sum();
            let net_area = (gross_area - op_area).max(0.0);
            w.attach_quantities(
                ifc_wall,
                "Qto_WallBaseQuantities",
                &[
                    ("IFCQUANTITYLENGTH", "Length", len),
                    ("IFCQUANTITYLENGTH", "Width", thick),
                    ("IFCQUANTITYLENGTH", "Height", h),
                    ("IFCQUANTITYAREA", "GrossFootprintArea", len * thick),
                    ("IFCQUANTITYAREA", "GrossSideArea", gross_area),
                    ("IFCQUANTITYAREA", "NetSideArea", net_area),
                    ("IFCQUANTITYVOLUME", "GrossVolume", gross_area * thick),
                    ("IFCQUANTITYVOLUME", "NetVolume", net_area * thick),
                ],
            );
            let cls_refs = proj.ifc_classification_references(Element::Wall(wall.id));
            w.record_classifications(ifc_wall, &cls_refs);
            w.attach_custom_and_preserved_psets(&proj, Element::Wall(wall.id), ifc_wall);
        }

        // 3b. Openings (IfcOpeningElement + IfcRelVoidsElement + IfcDoor/IfcWindow + IfcRelFillsElement).
        for op in storey.openings {
            let Some(&(ifc_wall, wall_lp, wall)) = wall_id_to_ifc.get(&op.wall_id) else {
                continue;
            };
            let wall_len = wall.length();
            let wall_h = wall.height_m.unwrap_or(storey.ceiling_h).max(0.2);
            let wall_thick = wall.thickness().max(0.05);
            let op_w = op.width().clamp(0.20, (wall_len - 0.02).max(0.20));
            let op_h = op.height().unwrap_or(wall_h).clamp(0.20, wall_h);
            let sill = op.sill().clamp(0.0, (wall_h - op_h).max(0.0));
            let cx = (op.t.clamp(0.0, 1.0) * wall_len)
                .clamp(op_w * 0.5, (wall_len - op_w * 0.5).max(op_w * 0.5));

            let void_lp = w.local_placement(Some(wall_lp), cx, 0.0, sill, 0.0);
            let void_solid = w.rect_extrusion(op_w, wall_thick + 0.04, op_h, 0.0, 0.0);
            let void_shape = w.body_shape(void_solid, None);
            let void_guid = w.unique_guid(None, &format!("void-op-{}", op.id));
            let void_pred = if schema == IfcSchema::Ifc2x3 {
                ""
            } else {
                ",.OPENING."
            };
            let ifc_void = w.emit_product(
                "IFCOPENINGELEMENT",
                &format!(
                    "{},#{oh},'Vão {}',$,$,#{void_lp},#{void_shape},'O{}'{void_pred}",
                    encode_step_string(&void_guid),
                    op.id,
                    op.id,
                    oh = w.owner_history
                ),
            );
            let rel_void_guid = w.unique_guid(None, &format!("relvoid-{}", op.id));
            w.emit(
                "IFCRELVOIDSELEMENT",
                &format!(
                    "{},#{oh},$,$,#{ifc_wall},#{ifc_void}",
                    encode_step_string(&rel_void_guid),
                    oh = w.owner_history
                ),
            );

            if op.kind == OpeningKind::Gap {
                continue;
            }
            let fill_lp = w.local_placement(Some(void_lp), 0.0, 0.0, 0.0, 0.0);
            let leaf_thick = if op.kind.is_door() { 0.045 } else { 0.06 };
            let fill_color = if op.kind.is_door() {
                [168, 124, 82]
            } else {
                [135, 195, 232]
            };
            let fill_solid = w.rect_extrusion(op_w, leaf_thick, op_h, 0.0, 0.0);
            let fill_shape = w.body_shape(fill_solid, Some(fill_color));
            let fill_guid = w.unique_guid(proj.guids.element_guid(op.id), &format!("op-{}", op.id));
            let fill_name = format!(
                "{} {:.0}×{:.0}",
                op.kind.label(),
                op_w * 100.0,
                op_h * 100.0
            );
            let fill_tag = format!("{}{}", if op.kind.is_door() { "P" } else { "J" }, op.id);

            let (ifc_fill, pset_name) = if op.kind.is_door() {
                let dt = op.door_type.unwrap_or_default();
                let (op_enum, obj_tag, user_op) = door_type_ifc_mapping(dt, op.flip_hinge);
                let pred = if op.kind == OpeningKind::Gate {
                    ".GATE."
                } else {
                    ".DOOR."
                };
                let extra = if schema == IfcSchema::Ifc2x3 {
                    String::new()
                } else {
                    format!(",{pred},{op_enum},{}", encode_opt_string(user_op))
                };
                let id = w.emit_product(
                    "IFCDOOR",
                    &format!(
                        "{},#{oh},{},$,{},#{fill_lp},#{fill_shape},{},{},{}{extra}",
                        encode_step_string(&fill_guid),
                        encode_step_string(&fill_name),
                        encode_step_string(obj_tag),
                        encode_step_string(&fill_tag),
                        encode_real(op_h),
                        encode_real(op_w),
                        oh = w.owner_history
                    ),
                );
                if schema != IfcSchema::Ifc2x3 {
                    let type_key = format!("DOOR:{obj_tag}:{pred}:{op_enum}");
                    let type_id = if let Some(&cached) = w.type_entities.get(&type_key) {
                        cached
                    } else {
                        let tguid = w.unique_guid(None, &format!("doortype-{type_key}"));
                        let tid = w.emit(
                            "IFCDOORTYPE",
                            &format!(
                                "{},#{oh},{},$,$,$,$,$,{},{pred},{op_enum},.F.,{}",
                                encode_step_string(&tguid),
                                encode_step_string(dt.label()),
                                encode_step_string(obj_tag),
                                encode_opt_string(user_op),
                                oh = w.owner_history
                            ),
                        );
                        w.type_entities.insert(type_key, tid);
                        tid
                    };
                    w.type_members.entry(type_id).or_default().push(id);
                }
                (id, "Pset_DoorCommon")
            } else {
                let wt = op.window_type.unwrap_or_default();
                let (part_enum, obj_tag, user_part) = window_type_ifc_mapping(wt);
                let extra = if schema == IfcSchema::Ifc2x3 {
                    String::new()
                } else {
                    format!(",.WINDOW.,{part_enum},{}", encode_opt_string(user_part))
                };
                let id = w.emit_product(
                    "IFCWINDOW",
                    &format!(
                        "{},#{oh},{},$,{},#{fill_lp},#{fill_shape},{},{},{}{extra}",
                        encode_step_string(&fill_guid),
                        encode_step_string(&fill_name),
                        encode_step_string(obj_tag),
                        encode_step_string(&fill_tag),
                        encode_real(op_h),
                        encode_real(op_w),
                        oh = w.owner_history
                    ),
                );
                if schema != IfcSchema::Ifc2x3 {
                    let type_key = format!("WIN:{obj_tag}:{part_enum}");
                    let type_id = if let Some(&cached) = w.type_entities.get(&type_key) {
                        cached
                    } else {
                        let tguid = w.unique_guid(None, &format!("wintype-{type_key}"));
                        let tid = w.emit(
                            "IFCWINDOWTYPE",
                            &format!(
                                "{},#{oh},{},$,$,$,$,$,{},.WINDOW.,{part_enum},.F.,{}",
                                encode_step_string(&tguid),
                                encode_step_string(wt.label()),
                                encode_step_string(obj_tag),
                                encode_opt_string(user_part),
                                oh = w.owner_history
                            ),
                        );
                        w.type_entities.insert(type_key, tid);
                        tid
                    };
                    w.type_members.entry(type_id).or_default().push(id);
                }
                (id, "Pset_WindowCommon")
            };
            contained_products.push(ifc_fill);
            let rel_fill_guid = w.unique_guid(None, &format!("relfill-{}", op.id));
            w.emit(
                "IFCRELFILLSELEMENT",
                &format!(
                    "{},#{oh},$,$,#{ifc_void},#{ifc_fill}",
                    encode_step_string(&rel_fill_guid),
                    oh = w.owner_history
                ),
            );
            let status = phase_status_ifc(&proj, Element::Opening(op.id));
            w.attach_pset(
                ifc_fill,
                pset_name,
                &[
                    (
                        "Reference",
                        format!("IFCIDENTIFIER({})", encode_step_string(&fill_name)),
                    ),
                    ("Status", format!("IFCLABEL('{status}')")),
                ],
            );
            let cls_refs = proj.ifc_classification_references(Element::Opening(op.id));
            w.record_classifications(ifc_fill, &cls_refs);
            w.attach_custom_and_preserved_psets(&proj, Element::Opening(op.id), ifc_fill);
        }

        // 3c. Rooms -> IfcSpace (+ Qto_SpaceBaseQuantities) AND floor slabs -> IfcSlab (.FLOOR.).
        for room in storey.rooms {
            let Some(poly_plan) = room_polygon_for_storey(&proj, room, storey.walls) else {
                continue;
            };
            let area = polygon_area(&poly_plan);
            if area < 0.05 {
                continue;
            }
            let perimeter: f64 = (0..poly_plan.len())
                .map(|i| poly_plan[i].distance(poly_plan[(i + 1) % poly_plan.len()]))
                .sum();
            let poly_ifc: Vec<(f64, f64)> = poly_plan.iter().copied().map(to_ifc_xy).collect();

            if options.include_spaces
                && let Some(solid) = w.polygon_extrusion(&poly_ifc, storey.ceiling_h)
            {
                let sp_lp = w.local_placement(Some(storey_lp), 0.0, 0.0, 0.0, 0.0);
                let sp_shape = w.body_shape(solid, None);
                let sp_guid = w.unique_guid(
                    proj.guids.element_guid(room.id),
                    &format!("space-{}", room.id),
                );
                let sp_code = format!("AMB-{}", room.id);
                let space_attr_9 = if schema == IfcSchema::Ifc2x3 {
                    ".INTERNAL."
                } else {
                    ".SPACE."
                };
                let ifc_space = w.emit_product(
                    "IFCSPACE",
                    &format!(
                        "{},#{oh},{},$,$,#{sp_lp},#{sp_shape},{},.ELEMENT.,{space_attr_9},0.0",
                        encode_step_string(&sp_guid),
                        encode_step_string(&sp_code),
                        encode_step_string(room.display_name()),
                        oh = w.owner_history
                    ),
                );
                space_ids.push(ifc_space);
                w.attach_quantities(
                    ifc_space,
                    "Qto_SpaceBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Height", storey.ceiling_h),
                        ("IFCQUANTITYLENGTH", "FinishCeilingHeight", storey.ceiling_h),
                        ("IFCQUANTITYLENGTH", "NetPerimeter", perimeter),
                        ("IFCQUANTITYAREA", "NetFloorArea", area),
                        ("IFCQUANTITYAREA", "GrossFloorArea", area),
                        ("IFCQUANTITYVOLUME", "NetVolume", area * storey.ceiling_h),
                    ],
                );
                let cls_refs = proj.ifc_classification_references(Element::Room(room.id));
                w.record_classifications(ifc_space, &cls_refs);
                w.attach_custom_and_preserved_psets(&proj, Element::Room(room.id), ifc_space);
            }

            // Floor slab under the room (z in [-slab_h, 0]).
            if let Some(slab_solid) = w.polygon_extrusion(&poly_ifc, storey.slab_h) {
                let slab_lp = w.local_placement(Some(storey_lp), 0.0, 0.0, -storey.slab_h, 0.0);
                let slab_shape = w.body_shape(slab_solid, Some([198, 200, 204]));
                let slab_guid = w.unique_guid(None, &format!("slab-room-{}", room.id));
                let ifc_slab = w.emit_product(
                    "IFCSLAB",
                    &format!(
                        "{},#{oh},{},$,'Laje de piso',#{slab_lp},#{slab_shape},'L{}',.FLOOR.",
                        encode_step_string(&slab_guid),
                        encode_step_string(&format!("Laje {}", room.display_name())),
                        room.id,
                        oh = w.owner_history
                    ),
                );
                contained_products.push(ifc_slab);
                w.attach_pset(
                    ifc_slab,
                    "Pset_SlabCommon",
                    &[
                        ("LoadBearing", "IFCBOOLEAN(.T.)".to_owned()),
                        ("Status", "IFCLABEL('NEW')".to_owned()),
                    ],
                );
                w.attach_quantities(
                    ifc_slab,
                    "Qto_SlabBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Width", storey.slab_h),
                        ("IFCQUANTITYLENGTH", "Perimeter", perimeter),
                        ("IFCQUANTITYAREA", "GrossArea", area),
                        ("IFCQUANTITYAREA", "NetArea", area),
                        ("IFCQUANTITYVOLUME", "GrossVolume", area * storey.slab_h),
                        ("IFCQUANTITYVOLUME", "NetVolume", area * storey.slab_h),
                    ],
                );
            }
        }

        // 3d. Structural Beams (legacy structure.beams).
        if options.include_structure {
            let col_map: BTreeMap<u64, Point> = storey
                .fixtures
                .iter()
                .filter(|f| matches!(f.kind, FixtureKind::Column | FixtureKind::TimberPost))
                .map(|f| (f.id, f.center))
                .collect();
            for beam in storey.beams {
                let (Some(&a), Some(&b)) = (col_map.get(&beam.from), col_map.get(&beam.to)) else {
                    continue;
                };
                let len = a.distance(b);
                if len < 0.05 {
                    continue;
                }
                let (ax, ay) = to_ifc_xy(a);
                let (bx, by) = to_ifc_xy(b);
                let yaw = (by - ay).atan2(bx - ax);
                let bw = beam.width_m.max(0.10);
                let bh = beam.height_m.max(0.15);
                let z_bot = (storey.ceiling_h - bh).max(0.0);
                let beam_lp = w.local_placement(Some(storey_lp), ax, ay, z_bot, yaw);
                let solid = w.rect_extrusion(len, bw, bh, len * 0.5, 0.0);
                let shape = w.body_shape(solid, Some([145, 152, 162]));
                let guid = w.unique_guid(
                    proj.guids.element_guid(beam.id),
                    &format!("beam-{}", beam.id),
                );
                let pred = if schema == IfcSchema::Ifc2x3 {
                    ""
                } else {
                    ",.BEAM."
                };
                let ifc_beam = w.emit_product(
                    "IFCBEAM",
                    &format!(
                        "{},#{oh},'Viga V{}',$,'Concreto armado',#{beam_lp},#{shape},'V{}'{pred}",
                        encode_step_string(&guid),
                        beam.id,
                        beam.id,
                        oh = w.owner_history
                    ),
                );
                contained_products.push(ifc_beam);
                w.attach_pset(
                    ifc_beam,
                    "Pset_BeamCommon",
                    &[
                        ("LoadBearing", "IFCBOOLEAN(.T.)".to_owned()),
                        ("Span", format!("IFCLENGTHMEASURE({})", encode_real(len))),
                        ("Status", "IFCLABEL('NEW')".to_owned()),
                    ],
                );
                let cross_area = bw * bh;
                let outer_area = 2.0 * (bw + bh) * len;
                let vol = cross_area * len;
                w.attach_quantities(
                    ifc_beam,
                    "Qto_BeamBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", len),
                        ("IFCQUANTITYAREA", "CrossSectionArea", cross_area),
                        ("IFCQUANTITYAREA", "OuterSurfaceArea", outer_area),
                        ("IFCQUANTITYVOLUME", "GrossVolume", vol),
                        ("IFCQUANTITYVOLUME", "NetVolume", vol),
                    ],
                );
            }
        }

        // 3e. Roofs (structure.roofs).
        for roof in storey.roofs {
            let rx0 = roof.min.x - roof.overhang_m;
            let ry0 = roof.min.y - roof.overhang_m;
            let rx1 = roof.max.x + roof.overhang_m;
            let ry1 = roof.max.y + roof.overhang_m;
            let (ix0, iy0) = to_ifc_xy(Point::new(rx0, ry1));
            let (ix1, iy1) = to_ifc_xy(Point::new(rx1, ry0));
            let rw = (ix1 - ix0).abs().max(0.5);
            let rd = (iy1 - iy0).abs().max(0.5);
            let rh = (roof.high_m - roof.low_m).abs().max(0.20);
            let roof_lp =
                w.local_placement(Some(storey_lp), ix0.min(ix1), iy0.min(iy1), roof.low_m, 0.0);
            let solid = w.rect_extrusion(rw, rd, rh, rw * 0.5, rd * 0.5);
            let shape = w.body_shape(solid, Some([178, 92, 68]));
            let guid = w.unique_guid(
                proj.guids.element_guid(roof.id),
                &format!("roof-{}", roof.id),
            );
            let rtype = match roof.style {
                RoofStyle::MonoPitch => ".SHED_ROOF.",
                RoofStyle::Gable => ".GABLE_ROOF.",
                RoofStyle::Hip => ".HIP_ROOF.",
            };
            let ifc_roof = w.emit_product(
                "IFCROOF",
                &format!(
                    "{},#{oh},'Telhado T{}',$,$,#{roof_lp},#{shape},'T{}',{rtype}",
                    encode_step_string(&guid),
                    roof.id,
                    roof.id,
                    oh = w.owner_history
                ),
            );
            contained_products.push(ifc_roof);
            w.attach_pset(
                ifc_roof,
                "Pset_RoofCommon",
                &[
                    ("IsExternal", "IFCBOOLEAN(.T.)".to_owned()),
                    ("Status", "IFCLABEL('NEW')".to_owned()),
                ],
            );
        }

        // 3f. Stairs & Ramps (circulations).
        for circ in storey.circulations {
            let (cx, cy) = to_ifc_xy(circ.origin);
            let yaw = -circ.rotation_deg.to_radians();
            let (len, wid, rise, is_stair) = match circ.kind {
                CirculationKind::Stair {
                    width_m,
                    total_rise_m,
                    tread_m,
                    ..
                } => {
                    let risers = ((total_rise_m / 0.175).round() as usize).max(2);
                    (
                        (risers.saturating_sub(1) as f64) * tread_m.max(0.25),
                        width_m.max(0.8),
                        total_rise_m.max(0.3),
                        true,
                    )
                }
                CirculationKind::Ramp {
                    width_m,
                    length_m,
                    total_rise_m,
                    ..
                } => (
                    length_m.max(1.0),
                    width_m.max(0.9),
                    total_rise_m.max(0.15),
                    false,
                ),
                CirculationKind::Landing {
                    width_m, depth_m, ..
                } => (depth_m.max(0.8), width_m.max(0.8), 0.15, true),
                CirculationKind::Railing { end, height_m } => (
                    circ.origin.distance(end).max(0.5),
                    0.08,
                    height_m.max(0.9),
                    true,
                ),
                CirculationKind::LevelChange {
                    end,
                    from_elev_m,
                    to_elev_m,
                } => (
                    0.35,
                    circ.origin.distance(end).max(0.8),
                    (to_elev_m - from_elev_m).abs().max(0.15),
                    true,
                ),
            };
            let lp = w.local_placement(Some(storey_lp), cx, cy, 0.0, yaw);
            let solid = w.rect_extrusion(len, wid, rise, len * 0.5, 0.0);
            let shape = w.body_shape(solid, Some([182, 178, 170]));
            let guid = w.unique_guid(
                proj.guids.element_guid(circ.id),
                &format!("circ-{}", circ.id),
            );
            let (class, pred, pset) = if is_stair {
                ("IFCSTAIR", ".STRAIGHT_RUN_STAIR.", "Pset_StairCommon")
            } else {
                ("IFCRAMP", ".STRAIGHT_RUN_RAMP.", "Pset_RampCommon")
            };
            let ifc_circ = w.emit_product(
                class,
                &format!(
                    "{},#{oh},{},$,$,#{lp},#{shape},'C{}',{pred}",
                    encode_step_string(&guid),
                    encode_step_string(&circ.name),
                    circ.id,
                    oh = w.owner_history
                ),
            );
            contained_products.push(ifc_circ);
            w.attach_pset(ifc_circ, pset, &[("Status", "IFCLABEL('NEW')".to_owned())]);
        }

        // 3g. Fixtures (Structural columns/footings, Electrical, Telecom T-42, Plumbing, Furniture).
        for fix in storey.fixtures {
            let is_struct = fix.kind.is_structural();
            let is_mep = fix.kind.is_electrical() || fix.kind.is_plumbing();
            if is_struct && !options.include_structure {
                continue;
            }
            if is_mep && !options.include_mep {
                continue;
            }
            if !is_struct && !is_mep && !options.include_furniture {
                continue;
            }

            let (fx, fy) = to_ifc_xy(fix.center);
            let yaw = -fix.rotation_rad();
            let (h, z0, color) = match fix.kind {
                FixtureKind::Column | FixtureKind::TimberPost => {
                    (storey.ceiling_h, 0.0, [138, 146, 158])
                }
                FixtureKind::Footing => (0.50, -0.50, [120, 114, 106]),
                FixtureKind::PileCap => (0.60, -0.60, [112, 108, 102]),
                FixtureKind::WaterTank => (1.10, storey.ceiling_h + 0.20, [52, 132, 206]),
                FixtureKind::TelecomRack => (1.80, 0.0, [62, 58, 122]),
                FixtureKind::WifiAp => (0.07, (storey.ceiling_h - 0.07).max(2.1), [92, 82, 198]),
                FixtureKind::DataPoint | FixtureKind::VoicePoint => (
                    0.14,
                    fix.electrical.map_or(0.30, |e| e.height_m.max(0.1)),
                    [112, 78, 198],
                ),
                FixtureKind::Panel => (0.45, 1.35, [205, 65, 55]),
                FixtureKind::CeilingLight => {
                    (0.08, (storey.ceiling_h - 0.08).max(2.1), [235, 185, 50])
                }
                k if k.is_electrical() => (
                    0.14,
                    fix.electrical.map_or(0.30, |e| e.height_m.max(0.1)),
                    [210, 68, 56],
                ),
                k if k.is_plumbing() => (0.75, 0.0, [48, 138, 212]),
                _ => (0.75, 0.0, [194, 176, 148]),
            };

            let lp = w.local_placement(Some(storey_lp), fx, fy, z0, yaw);
            let solid =
                if fix.kind == FixtureKind::TimberPost && (fix.width - fix.depth).abs() < 1e-6 {
                    w.circle_extrusion(fix.width * 0.5, h)
                } else {
                    w.rect_extrusion(fix.width, fix.depth, h, 0.0, 0.0)
                };
            let shape = w.body_shape(solid, Some(color));
            let guid = w.unique_guid(proj.guids.element_guid(fix.id), &format!("fix-{}", fix.id));
            let name = format!("{} #{}", fix.kind.label(), fix.id);
            let tag = format!("F{}", fix.id);

            let (ifc_class, obj_type, pred_opt, system_opt) = match fix.kind {
                FixtureKind::Column | FixtureKind::TimberPost => (
                    "IFCCOLUMN",
                    fix.kind.key(),
                    (schema != IfcSchema::Ifc2x3).then_some(".COLUMN."),
                    None,
                ),
                FixtureKind::Footing => ("IFCFOOTING", "sapata", Some(".PAD_FOOTING."), None),
                FixtureKind::PileCap => ("IFCFOOTING", "bloco_broca", Some(".PILE_CAP."), None),
                FixtureKind::WaterTank => {
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        ("IFCFLOWSTORAGEDEVICE", "IfcTank", None, Some("Água fria"))
                    } else {
                        (
                            "IFCTANK",
                            "caixa_agua",
                            Some(".STORAGE."),
                            Some("Água fria"),
                        )
                    }
                }
                FixtureKind::Panel => {
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        (
                            "IFCFLOWCONTROLLER",
                            "IfcElectricDistributionBoard",
                            None,
                            Some("Elétrica · NBR 5410"),
                        )
                    } else {
                        (
                            "IFCELECTRICDISTRIBUTIONBOARD",
                            "quadro",
                            Some(".DISTRIBUTIONBOARD."),
                            Some("Elétrica · NBR 5410"),
                        )
                    }
                }
                FixtureKind::Switch
                | FixtureKind::SwitchTwoWay
                | FixtureKind::SwitchIntermediate => {
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        (
                            "IFCFLOWCONTROLLER",
                            "IfcSwitchingDevice",
                            None,
                            Some("Elétrica · NBR 5410"),
                        )
                    } else {
                        (
                            "IFCSWITCHINGDEVICE",
                            fix.kind.key(),
                            Some(".TOGGLESWITCH."),
                            Some("Elétrica · NBR 5410"),
                        )
                    }
                }
                FixtureKind::CeilingLight | FixtureKind::WallLight => {
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        (
                            "IFCFLOWTERMINAL",
                            "IfcLightFixture",
                            None,
                            Some("Elétrica · NBR 5410"),
                        )
                    } else {
                        (
                            "IFCLIGHTFIXTURE",
                            fix.kind.key(),
                            Some(".POINTSOURCE."),
                            Some("Elétrica · NBR 5410"),
                        )
                    }
                }
                FixtureKind::OutletLow
                | FixtureKind::OutletMid
                | FixtureKind::OutletHigh
                | FixtureKind::OutletSpecific => {
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        (
                            "IFCFLOWTERMINAL",
                            "IfcOutlet",
                            None,
                            Some("Elétrica · NBR 5410"),
                        )
                    } else {
                        (
                            "IFCOUTLET",
                            fix.kind.key(),
                            Some(".POWEROUTLET."),
                            Some("Elétrica · NBR 5410"),
                        )
                    }
                }
                FixtureKind::DataPoint => {
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        (
                            "IFCFLOWTERMINAL",
                            "IfcOutlet.DATAOUTLET",
                            None,
                            Some("Telecom · Cabeamento Estruturado"),
                        )
                    } else {
                        (
                            "IFCOUTLET",
                            "ponto_dados",
                            Some(".DATAOUTLET."),
                            Some("Telecom · Cabeamento Estruturado"),
                        )
                    }
                }
                FixtureKind::VoicePoint => {
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        (
                            "IFCFLOWTERMINAL",
                            "IfcOutlet.TELEPHONEOUTLET",
                            None,
                            Some("Telecom · Cabeamento Estruturado"),
                        )
                    } else {
                        (
                            "IFCOUTLET",
                            "ponto_voz",
                            Some(".TELEPHONEOUTLET."),
                            Some("Telecom · Cabeamento Estruturado"),
                        )
                    }
                }
                FixtureKind::WifiAp | FixtureKind::TelecomRack => {
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        (
                            "IFCFLOWTERMINAL",
                            fix.kind.key(),
                            None,
                            Some("Telecom · Cabeamento Estruturado"),
                        )
                    } else {
                        (
                            "IFCCOMMUNICATIONSAPPLIANCE",
                            fix.kind.key(),
                            Some(".USERDEFINED."),
                            Some("Telecom · Cabeamento Estruturado"),
                        )
                    }
                }
                k if k.is_plumbing() => {
                    let pt = match k {
                        FixtureKind::Toilet => ".TOILETPAN.",
                        FixtureKind::Washbasin => ".WASHHANDBASIN.",
                        FixtureKind::KitchenSink => ".SINK.",
                        FixtureKind::Shower => ".SHOWER.",
                        FixtureKind::Bathtub => ".BATH.",
                        _ => ".USERDEFINED.",
                    };
                    if schema == IfcSchema::Ifc2x3 {
                        downgraded_mep_count += 1;
                        ("IFCFLOWTERMINAL", k.key(), None, Some("Hidrossanitário"))
                    } else {
                        (
                            "IFCSANITARYTERMINAL",
                            k.key(),
                            Some(pt),
                            Some("Hidrossanitário"),
                        )
                    }
                }
                _ => ("IFCFURNISHINGELEMENT", fix.kind.key(), None, None),
            };

            let pred_suffix = pred_opt.map_or_else(String::new, |p| format!(",{p}"));
            let ifc_fix = w.emit_product(
                ifc_class,
                &format!(
                    "{},#{oh},{},$,{},#{lp},#{shape},{}{pred_suffix}",
                    encode_step_string(&guid),
                    encode_step_string(&name),
                    encode_step_string(obj_type),
                    encode_step_string(&tag),
                    oh = w.owner_history
                ),
            );
            contained_products.push(ifc_fix);

            if matches!(fix.kind, FixtureKind::Column | FixtureKind::TimberPost) {
                let mut col_props = vec![
                    ("LoadBearing", "IFCBOOLEAN(.T.)".to_owned()),
                    (
                        "Status",
                        format!(
                            "IFCLABEL('{}')",
                            phase_status_ifc(&proj, Element::Fixture(fix.id))
                        ),
                    ),
                ];
                if let Some(steel) = proj.structure.steel_members.get(&fix.id) {
                    col_props.push((
                        "Reference",
                        format!("IFCIDENTIFIER({})", encode_step_string(&steel.profile_name)),
                    ));
                }
                w.attach_pset(ifc_fix, "Pset_ColumnCommon", &col_props);
                let col_area = fix.width.max(0.05) * fix.depth.max(0.05);
                let col_outer = 2.0 * (fix.width.max(0.05) + fix.depth.max(0.05)) * h;
                let col_vol = col_area * h;
                w.attach_quantities(
                    ifc_fix,
                    "Qto_ColumnBaseQuantities",
                    &[
                        ("IFCQUANTITYLENGTH", "Length", h),
                        ("IFCQUANTITYAREA", "CrossSectionArea", col_area),
                        ("IFCQUANTITYAREA", "OuterSurfaceArea", col_outer),
                        ("IFCQUANTITYVOLUME", "GrossVolume", col_vol),
                        ("IFCQUANTITYVOLUME", "NetVolume", col_vol),
                    ],
                );
            } else if matches!(fix.kind, FixtureKind::Footing | FixtureKind::PileCap) {
                w.attach_pset(
                    ifc_fix,
                    "Pset_FootingCommon",
                    &[
                        ("LoadBearing", "IFCBOOLEAN(.T.)".to_owned()),
                        (
                            "Status",
                            format!(
                                "IFCLABEL('{}')",
                                phase_status_ifc(&proj, Element::Fixture(fix.id))
                            ),
                        ),
                    ],
                );
            }
            if let Some(sys) = system_opt {
                w.record_system_member(sys, ifc_fix);
            }
            let cls_refs = proj.ifc_classification_references(Element::Fixture(fix.id));
            w.record_classifications(ifc_fix, &cls_refs);
            w.attach_custom_and_preserved_psets(&proj, Element::Fixture(fix.id), ifc_fix);
        }

        // 3h. Unified 3D Runs (pipes, conduits, cable trays, data cables, SPDA, beams, strip footings).
        for run in storey.runs {
            let is_struct = matches!(run.kind, RunKind::Beam | RunKind::StripFooting);
            if is_struct && !options.include_structure {
                continue;
            }
            if !is_struct && !options.include_mep {
                continue;
            }
            let ty = proj.resolve_run_type(run);
            let geom = RunGeom::of(0.0, run, &ty);
            if geom.length() < 0.005 {
                continue;
            }
            let a_ifc = [geom.a[0], -geom.a[1], geom.a[2]];
            let b_ifc = [geom.b[0], -geom.b[1], geom.b[2]];
            let (lp, seg_len) = w.segment_placement(storey_lp, a_ifc, b_ifc);
            let solid = if geom.round {
                w.circle_extrusion(geom.width_m * 0.5, seg_len)
            } else {
                w.rect_extrusion(geom.width_m, geom.depth_m, seg_len, 0.0, 0.0)
            };
            let shape = w.body_shape(solid, Some(run.kind.default_color_rgb()));
            let guid = w.unique_guid(proj.guids.element_guid(run.id), &format!("run-{}", run.id));
            let (raw_class, raw_pred) = run.kind.ifc_mapping();
            let (ifc_class, pred_opt) = if schema == IfcSchema::Ifc2x3 {
                match run.kind {
                    RunKind::Beam => ("IFCBEAM", None),
                    RunKind::StripFooting => ("IFCFOOTING", Some(".STRIP_FOOTING.")),
                    _ => {
                        downgraded_mep_count += 1;
                        ("IFCFLOWSEGMENT", None)
                    }
                }
            } else {
                (raw_class, Some(raw_pred))
            };
            let pred_suffix = pred_opt.map_or_else(String::new, |p| format!(",{p}"));
            let ifc_run = w.emit_product(
                ifc_class,
                &format!(
                    "{},#{oh},{},$,{},#{lp},#{shape},'R{}'{pred_suffix}",
                    encode_step_string(&guid),
                    encode_step_string(&format!("{} #{}", run.kind.label(), run.id)),
                    encode_step_string(&format!("{}:{}", run.kind.key(), run.type_name)),
                    run.id,
                    oh = w.owner_history
                ),
            );
            contained_products.push(ifc_run);

            if is_struct {
                let pset = if run.kind == RunKind::Beam {
                    "Pset_BeamCommon"
                } else {
                    "Pset_FootingCommon"
                };
                w.attach_pset(
                    ifc_run,
                    pset,
                    &[
                        ("LoadBearing", "IFCBOOLEAN(.T.)".to_owned()),
                        (
                            "Reference",
                            format!("IFCIDENTIFIER({})", encode_step_string(&run.type_name)),
                        ),
                    ],
                );
                if run.kind == RunKind::Beam {
                    let cross_area = geom.width_m * geom.depth_m;
                    let outer_area = 2.0 * (geom.width_m + geom.depth_m) * seg_len;
                    let vol = cross_area * seg_len;
                    w.attach_quantities(
                        ifc_run,
                        "Qto_BeamBaseQuantities",
                        &[
                            ("IFCQUANTITYLENGTH", "Length", seg_len),
                            ("IFCQUANTITYAREA", "CrossSectionArea", cross_area),
                            ("IFCQUANTITYAREA", "OuterSurfaceArea", outer_area),
                            ("IFCQUANTITYVOLUME", "GrossVolume", vol),
                            ("IFCQUANTITYVOLUME", "NetVolume", vol),
                        ],
                    );
                }
            } else {
                let default_sys = match run.kind {
                    RunKind::Pipe | RunKind::Duct => "Hidrossanitário",
                    RunKind::DownConductor | RunKind::GroundConductor => {
                        "SPDA / Aterramento (NBR 5419)"
                    }
                    RunKind::Cable | RunKind::CableTray => "Telecom · Cabeamento Estruturado",
                    _ => "Elétrica · NBR 5410",
                };
                let sys_name = if run.system.trim().is_empty() {
                    default_sys
                } else {
                    run.system.trim()
                };
                w.record_system_member(sys_name, ifc_run);
            }
            let cls_refs = proj.ifc_classification_references(Element::Run(run.id));
            w.record_classifications(ifc_run, &cls_refs);
            w.attach_custom_and_preserved_psets(&proj, Element::Run(run.id), ifc_run);
        }

        // 3i. 3D Reinforcement (`IfcReinforcingBar`, active storey).
        if options.include_structure && options.include_rebar && s_idx == 0 {
            let structure_rep = proj.structure_report();
            let reinf =
                crate::domain::reinforcement::build_reinforcement_report(&proj, &structure_rep);
            // Export up to 600 physical bent bars per storey cleanly (each with real 3D SweptDiskSolid).
            for bar in reinf.bars3d.iter().take(600) {
                if bar.path.len() < 2 {
                    continue;
                }
                let mut pt_ids = Vec::with_capacity(bar.path.len());
                let mut bar_len = 0.0_f64;
                // A closed stirrup would sweep its disk onto its own start, a
                // solid no kernel can build: the loop stops one bar diameter
                // short, where the hooks overlap on site.
                let mut directrix = bar.path.clone();
                let n = directrix.len();
                if n >= 3 {
                    let (first, last, before) = (directrix[0], directrix[n - 1], directrix[n - 2]);
                    let gap = (bar.diameter_mm / 1000.0).max(0.004);
                    let d = [
                        last[0] - before[0],
                        last[1] - before[1],
                        last[2] - before[2],
                    ];
                    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    let closed = (0..3).all(|k| (first[k] - last[k]).abs() < 1e-6);
                    if closed && len > 2.0 * gap {
                        directrix[n - 1] = [
                            last[0] - d[0] / len * gap,
                            last[1] - d[1] / len * gap,
                            last[2] - d[2] / len * gap,
                        ];
                    }
                }
                for &[x, y, z] in &directrix {
                    pt_ids.push(w.pt3(x, -y, z));
                }
                // The bar's own length, hooks' overlap included.
                for pair in bar.path.windows(2) {
                    let ([px, py, pz], [x, y, z]) = (pair[0], pair[1]);
                    bar_len += ((x - px).powi(2) + (y - py).powi(2) + (z - pz).powi(2)).sqrt();
                }
                if bar_len < 0.05 {
                    continue;
                }
                let plist = id_list(&pt_ids);
                let curve = w.emit("IFCPOLYLINE", &format!("({plist})"));
                let diam_m = (bar.diameter_mm / 1000.0).max(0.004);
                let radius_m = diam_m * 0.5;
                let area_m2 = std::f64::consts::PI * radius_m * radius_m;
                // IFC2X3 requires the directrix's parameter range: an
                // IfcPolyline runs one unit of parameter per segment.
                let params = if w.schema == IfcSchema::Ifc2x3 {
                    format!("0.,{}", encode_real((pt_ids.len() - 1) as f64))
                } else {
                    "$,$".to_owned()
                };
                let solid = w.emit(
                    "IFCSWEPTDISKSOLID",
                    &format!("#{curve},{},$,{params}", encode_real(radius_m)),
                );
                let shape = w.body_shape_of(solid, Some([192, 58, 46]), "AdvancedSweptSolid");
                let lp = w.local_placement(Some(storey_lp), 0.0, 0.0, 0.0, 0.0);
                let guid = w.unique_guid(None, &format!("rebar-{}", bar.id));
                let role_enum = match bar.role {
                    RebarRole::Stirrup | RebarRole::Tie => ".LIGATURE.",
                    _ => ".MAIN.",
                };
                let ifc_bar = w.emit_product(
                    "IFCREINFORCINGBAR",
                    &format!(
                        "{},#{oh},{},$,{},#{lp},#{shape},'N{}',{},{},{},{},{role_enum},.TEXTURED.",
                        encode_step_string(&guid),
                        encode_step_string(&format!(
                            "Armadura {} Ø{:.1}",
                            bar.host_label, bar.diameter_mm
                        )),
                        encode_step_string(bar.role.layer_name()),
                        bar.id,
                        encode_step_string(&bar.grade),
                        encode_real(diam_m),
                        encode_real(area_m2),
                        encode_real(bar_len),
                        oh = w.owner_history
                    ),
                );
                contained_products.push(ifc_bar);
                rebars_exported += 1;
            }
            if reinf.bars3d.len() > 600 {
                omissions.push(format!(
                    "Armaduras 3D limitadas a 600 barras (de {} totais) para manter o arquivo IFC enxuto.",
                    reinf.bars3d.len()
                ));
            }
        }

        // Spatial containment & space aggregation on this storey.
        if !contained_products.is_empty() {
            let rel_guid = w.unique_guid(None, &format!("contain-storey-{s_idx}"));
            let plist = id_list(&contained_products);
            w.emit(
                "IFCRELCONTAINEDINSPATIALSTRUCTURE",
                &format!(
                    "{},#{oh},$,$,({plist}),#{ifc_storey}",
                    encode_step_string(&rel_guid),
                    oh = w.owner_history
                ),
            );
        }
        if !space_ids.is_empty() {
            let rel_guid = w.unique_guid(None, &format!("agg-spaces-{s_idx}"));
            let slist = id_list(&space_ids);
            w.emit(
                "IFCRELAGGREGATES",
                &format!(
                    "{},#{oh},$,$,#{ifc_storey},({slist})",
                    encode_step_string(&rel_guid),
                    oh = w.owner_history
                ),
            );
        }
    }

    // Aggregate storeys under building.
    if !storey_ids.is_empty() {
        let rel_guid = w.unique_guid(None, "agg-bldg-storeys");
        let slist = id_list(&storey_ids);
        w.emit(
            "IFCRELAGGREGATES",
            &format!(
                "{},#{oh},$,$,#{ifc_building},({slist})",
                encode_step_string(&rel_guid),
                oh = w.owner_history
            ),
        );
    }

    // 3j. Structural Axes -> `IfcGrid` + `IfcGridAxis` (contained in `IfcBuilding`, Phase 5.4).
    if options.include_structure && !proj.structural_axes.is_empty() {
        let mut u_axes: Vec<u64> = Vec::new();
        let mut v_axes: Vec<u64> = Vec::new();
        let mut w_axes: Vec<u64> = Vec::new();
        let mut has_oblique = false;
        let mut axis_curves: Vec<u64> = Vec::new();

        for axis in &proj.structural_axes {
            let (sx, sy) = to_ifc_xy(axis.start);
            let (ex, ey) = to_ifc_xy(axis.end);
            let p0 = w.pt2(sx, sy);
            let p1 = w.pt2(ex, ey);
            let poly = w.emit("IFCPOLYLINE", &format!("(#{p0},#{p1})"));
            axis_curves.push(poly);
            let ga_id = w.emit(
                "IFCGRIDAXIS",
                &format!("{},#{poly},.T.", encode_step_string(&axis.label)),
            );
            if axis.is_vertical() {
                u_axes.push(ga_id);
            } else if axis.is_horizontal() {
                v_axes.push(ga_id);
            } else {
                has_oblique = true;
                w_axes.push(ga_id);
            }
        }
        // IFC EXPRESS mandates LIST[1:?] for both UAxes and VAxes.
        if u_axes.is_empty() && !w_axes.is_empty() {
            u_axes.push(w_axes.remove(0));
        }
        if v_axes.is_empty() && !w_axes.is_empty() {
            v_axes.push(w_axes.remove(0));
        }
        if u_axes.is_empty() && v_axes.len() >= 2 {
            let split = v_axes.len() / 2;
            u_axes = v_axes.split_off(split);
        } else if v_axes.is_empty() && u_axes.len() >= 2 {
            let split = u_axes.len() / 2;
            v_axes = u_axes.split_off(split);
        }
        if !u_axes.is_empty() && !v_axes.is_empty() {
            let grid_lp = w.local_placement(Some(bldg_lp), 0.0, 0.0, 0.0, 0.0);
            let curve_list = id_list(&axis_curves);
            let foot_rep = w.emit(
                "IFCSHAPEREPRESENTATION",
                &format!(
                    "#{ctx},'FootPrint','GeometricCurveSet',({curve_list})",
                    ctx = w.axis_subctx
                ),
            );
            let grid_shape = w.emit("IFCPRODUCTDEFINITIONSHAPE", &format!("$,$,(#{foot_rep})"));
            let grid_guid = w.unique_guid(None, "structural-grid");
            let u_list = id_list(&u_axes);
            let v_list = id_list(&v_axes);
            let w_attr = if w_axes.is_empty() {
                "$".to_owned()
            } else {
                format!("({})", id_list(&w_axes))
            };
            let grid_pred = if schema == IfcSchema::Ifc2x3 {
                ""
            } else if has_oblique {
                ",.IRREGULAR."
            } else {
                ",.RECTANGULAR."
            };
            let ifc_grid = w.emit_product(
                "IFCGRID",
                &format!(
                    "{},#{oh},'Eixos estruturais',$,$,#{grid_lp},#{grid_shape},({u_list}),({v_list}),{w_attr}{grid_pred}",
                    encode_step_string(&grid_guid),
                    oh = w.owner_history
                ),
            );
            let rel_grid_guid = w.unique_guid(None, "relcontain-grid");
            w.emit(
                "IFCRELCONTAINEDINSPATIALSTRUCTURE",
                &format!(
                    "{},#{oh},$,$,(#{ifc_grid}),#{ifc_building}",
                    encode_step_string(&rel_grid_guid),
                    oh = w.owner_history
                ),
            );
        }
    }

    // 3k. Emit `IfcRelDefinesByType` for `IfcDoorType` / `IfcWindowType` (IFC4/4.3).
    let type_entries: Vec<(u64, Vec<u64>)> = w
        .type_members
        .iter()
        .map(|(&k, v)| (k, v.clone()))
        .collect();
    for (type_id, members) in type_entries {
        if members.is_empty() {
            continue;
        }
        let rel_guid = w.unique_guid(None, &format!("reltype-{type_id}"));
        let mlist = id_list(&members);
        w.emit(
            "IFCRELDEFINESBYTYPE",
            &format!(
                "{},#{oh},$,$,({mlist}),#{type_id}",
                encode_step_string(&rel_guid),
                oh = w.owner_history
            ),
        );
    }

    // 4. Emit `IfcSystem` groups for MEP/SPDA/Telecom.
    let system_entries: Vec<(String, Vec<u64>)> = w
        .system_members
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let systems_exported = system_entries.len();
    for (sys_name, members) in system_entries {
        if members.is_empty() {
            continue;
        }
        let sys_guid = w.unique_guid(None, &format!("sys-{sys_name}"));
        let sys_id = w.emit(
            "IFCSYSTEM",
            &format!(
                "{},#{oh},{},$,$",
                encode_step_string(&sys_guid),
                encode_step_string(&sys_name),
                oh = w.owner_history
            ),
        );
        let rel_guid = w.unique_guid(None, &format!("relsys-{sys_name}"));
        let mlist = id_list(&members);
        w.emit(
            "IFCRELASSIGNSTOGROUP",
            &format!(
                "{},#{oh},$,$,({mlist}),$,#{sys_id}",
                encode_step_string(&rel_guid),
                oh = w.owner_history
            ),
        );
        let srv_guid = w.unique_guid(None, &format!("relsrv-{sys_name}"));
        w.emit(
            "IFCRELSERVICESBUILDINGS",
            &format!(
                "{},#{oh},$,$,#{sys_id},(#{ifc_building})",
                encode_step_string(&srv_guid),
                oh = w.owner_history
            ),
        );
    }

    // 5. Emit `IfcRelAssociatesClassification` for all T-43 classifications.
    let cls_entries: Vec<(u64, Vec<u64>)> = w
        .classification_members
        .iter()
        .map(|(&k, v)| (k, v.clone()))
        .collect();
    let classifications_exported = cls_entries.len();
    for (ref_id, members) in cls_entries {
        if members.is_empty() {
            continue;
        }
        let rel_guid = w.unique_guid(None, &format!("relcls-{ref_id}"));
        let mlist = id_list(&members);
        w.emit(
            "IFCRELASSOCIATESCLASSIFICATION",
            &format!(
                "{},#{oh},$,$,({mlist}),#{ref_id}",
                encode_step_string(&rel_guid),
                oh = w.owner_history
            ),
        );
    }

    // 6. Honest omissions disclosure.
    if downgraded_mep_count > 0 {
        omissions.push(format!(
            "IFC2x3: {downgraded_mep_count} elemento(s) MEP/telecom rebaixados para IfcFlowSegment/IfcFlowTerminal/IfcFlowController (subtipo preservado em ObjectType)."
        ));
    }
    if approximated_curved_walls > 0 {
        omissions.push(format!(
            "{approximated_curved_walls} parede(s) em arco exportadas pelo eixo reto entre extremidades."
        ));
    }
    if !proj.drawings.is_empty() || !proj.dimensions.is_empty() || !proj.notes.is_empty() {
        omissions.push(
            "Anotações 2D puras (desenhos 2D, cotas e textos de prancha) não integram o modelo 3D IFC."
                .to_owned(),
        );
    }

    // 7. Assemble final ISO-10303-21 STEP file.
    let mut out = String::with_capacity(w.lines.len() * 64 + 512);
    out.push_str("ISO-10303-21;\nHEADER;\n");
    let _ = writeln!(
        out,
        "FILE_DESCRIPTION(('{}'),'2;1');",
        schema.view_definition()
    );
    let _ = writeln!(
        out,
        "FILE_NAME({},'2026-12-06T12:00:00',({}),({}),'Trazo {}','Trazo CAD/BIM','');",
        encode_step_string(&format!("{proj_name}.ifc")),
        encode_step_string(author_name),
        encode_step_string(org_name),
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "FILE_SCHEMA(('{}'));", schema.file_schema());
    out.push_str("ENDSEC;\nDATA;\n");
    for line in &w.lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");

    let product_count: usize = w.class_counts.values().sum();
    let total_entities = w.lines.len();
    let file_size_bytes = out.len();
    let summary = format!(
        "Exportado em {} ({product_count} produtos, {total_entities} entidades STEP, {} sistema(s) MEP, {} referência(s) de classificação, {} barra(s) de armadura).",
        schema.label(),
        systems_exported,
        classifications_exported,
        rebars_exported
    );

    let report = IfcExportReport {
        schema,
        total_entities,
        product_count,
        by_class: w.class_counts,
        systems_exported,
        classifications_exported,
        rebars_exported,
        georeferenced,
        file_size_bytes,
        omissions,
        summary,
    };
    Ok((out, report))
}

fn room_polygon_for_storey(project: &Project, room: &Room, walls: &[Wall]) -> Option<Vec<Point>> {
    if let Some(frozen) = &room.frozen_outline
        && frozen.len() >= 3
    {
        return Some(frozen.clone());
    }
    // Try active project helper first if walls belong to active storey.
    if let Some(poly) = project.room_polygon(room)
        && poly.len() >= 3
    {
        return Some(poly);
    }
    // Reconstruct ordered loop from `storey.walls` for inactive storeys.
    let segs: Vec<(Point, Point)> = room
        .wall_ids
        .iter()
        .filter_map(|wid| walls.iter().find(|w| w.id == *wid))
        .map(|w| (w.start, w.end))
        .collect();
    if segs.len() < 3 {
        return None;
    }
    let mut used = vec![false; segs.len()];
    let mut ring = vec![segs[0].0, segs[0].1];
    used[0] = true;
    for _ in 1..segs.len() {
        let Some(&tip) = ring.last() else {
            break;
        };
        let mut found = None;
        for (idx, &(a, b)) in segs.iter().enumerate() {
            if used[idx] {
                continue;
            }
            if a.distance(tip) < 0.05 {
                found = Some((idx, b));
                break;
            }
            if b.distance(tip) < 0.05 {
                found = Some((idx, a));
                break;
            }
        }
        if let Some((idx, next_pt)) = found {
            used[idx] = true;
            if ring.first().is_none_or(|&f| next_pt.distance(f) > 0.05) {
                ring.push(next_pt);
            }
        } else {
            break;
        }
    }
    (ring.len() >= 3).then_some(ring)
}

fn door_type_ifc_mapping(
    dt: DoorType,
    flip_hinge: bool,
) -> (&'static str, &'static str, Option<&'static str>) {
    match dt {
        DoorType::Swing => (
            if flip_hinge {
                ".SINGLE_SWING_RIGHT."
            } else {
                ".SINGLE_SWING_LEFT."
            },
            "trazo:swing",
            None,
        ),
        DoorType::DoubleSwing => (".DOUBLE_DOOR_SINGLE_SWING.", "trazo:double_swing", None),
        DoorType::UnevenSwing => (".DOUBLE_DOOR_SINGLE_SWING.", "trazo:uneven_swing", None),
        DoorType::OpposingSwing => (
            ".DOUBLE_DOOR_SINGLE_SWING_OPPOSITE_LEFT.",
            "trazo:opposing_swing",
            None,
        ),
        DoorType::Sliding => (".SLIDING_TO_LEFT.", "trazo:sliding", None),
        DoorType::DoubleSliding => (".DOUBLE_DOOR_SLIDING.", "trazo:double_sliding", None),
        DoorType::BypassSliding => (".DOUBLE_DOOR_SLIDING.", "trazo:bypass_sliding", None),
        DoorType::PocketSliding => (".SLIDING_TO_RIGHT.", "trazo:pocket_sliding", None),
        DoorType::Pivot => (".USERDEFINED.", "trazo:pivot", Some("PIVOT")),
        DoorType::Bifold => (".FOLDING_TO_LEFT.", "trazo:bifold", None),
        DoorType::DoubleBifold => (".DOUBLE_DOOR_FOLDING.", "trazo:double_bifold", None),
        DoorType::SlidingGlass => (".DOUBLE_DOOR_SLIDING.", "trazo:sliding_glass", None),
        DoorType::OverheadGarage => (
            ".USERDEFINED.",
            "trazo:overhead_garage",
            Some("OVERHEAD_GARAGE"),
        ),
        DoorType::Revolving => (".REVOLVING.", "trazo:revolving", None),
    }
}

fn window_type_ifc_mapping(wt: WindowType) -> (&'static str, &'static str, Option<&'static str>) {
    match wt {
        WindowType::Sliding => (".DOUBLE_PANEL_HORIZONTAL.", "trazo:sliding", None),
        WindowType::Basculante => (".SINGLE_PANEL.", "trazo:basculante", None),
        WindowType::MaximAr => (".SINGLE_PANEL.", "trazo:maxim_ar", None),
        WindowType::Casement => (".DOUBLE_PANEL_VERTICAL.", "trazo:casement", None),
        WindowType::TiltTurn => (".SINGLE_PANEL.", "trazo:tilt_turn", None),
        WindowType::Fixed => (".SINGLE_PANEL.", "trazo:fixed", None),
        WindowType::BayWindow => (".TRIPLE_PANEL_VERTICAL.", "trazo:bay_window", None),
        WindowType::GardenWindow => (".TRIPLE_PANEL_VERTICAL.", "trazo:garden_window", None),
        WindowType::WindowWall => (".TRIPLE_PANEL_HORIZONTAL.", "trazo:window_wall", None),
    }
}
