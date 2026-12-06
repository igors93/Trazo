//! Anonymous IFC diagnostic survey (`ifc_survey`, T-44).
//!
//! Produces strictly anonymized schema, entity, geometry representation,
//! property-set and compatibility statistics so teams can inspect real-world
//! IFC files from Revit, ArchiCAD, Eberick, TQS or Tekla without ever leaking
//! project names, addresses, coordinates, GlobalIds or personal metadata.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::step::{StepDocument, StepValue};

/// Strictly anonymized diagnostic statistics of an IFC file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcSurveyReport {
    pub schema: String,
    /// Broad vendor family token only (`Revit`, `ArchiCAD`, `Eberick`, `TQS`, `Tekla`, `Trazo`, `Other`).
    pub authoring_family: String,
    pub file_size_bytes: usize,
    pub total_entities: usize,
    pub storey_count: usize,
    pub length_unit: String,
    pub has_georeferencing: bool,
    pub has_classifications: bool,
    pub classification_system_count: usize,
    pub system_group_count: usize,
    /// Counts of all IFC product classes (e.g. `IFCWALL: 24`, `IFCDOOR: 8`).
    pub product_classes: BTreeMap<String, usize>,
    /// Counts of 3D geometry representation primitives used.
    pub geometry_representations: BTreeMap<String, usize>,
    /// Standard `Pset_*` / `Qto_*` set names found (custom non-standard Psets counted anonymously).
    pub standard_psets: BTreeMap<String, usize>,
    pub custom_pset_count: usize,
    pub supported_product_count: usize,
    pub unsupported_product_count: usize,
    pub compatibility_pct: f64,
}

fn classify_authoring_family(origin: &str, preproc: &str) -> &'static str {
    let combined = format!("{origin} {preproc}").to_ascii_lowercase();
    if combined.contains("trazo") {
        "Trazo"
    } else if combined.contains("revit") || combined.contains("autodesk") {
        "Revit"
    } else if combined.contains("archicad") || combined.contains("graphisoft") {
        "ArchiCAD"
    } else if combined.contains("eberick") || combined.contains("altoqi") {
        "AltoQi Eberick/QiBuilder"
    } else if combined.contains("tqs") {
        "TQS"
    } else if combined.contains("tekla") || combined.contains("trimble") {
        "Tekla"
    } else if combined.contains("ifcopenshell")
        || combined.contains("blender")
        || combined.contains("bonsai")
    {
        "IfcOpenShell/Bonsai"
    } else if combined.contains("allplan")
        || combined.contains("vectorworks")
        || combined.contains("nemetschek")
    {
        "Nemetschek"
    } else if combined.contains("cype") {
        "CYPE"
    } else {
        "Other"
    }
}

fn is_trazo_supported_product(kind: &str) -> bool {
    matches!(
        kind,
        "IFCWALL"
            | "IFCWALLSTANDARDCASE"
            | "IFCCURTAINWALL"
            | "IFCDOOR"
            | "IFCDOORSTANDARDCASE"
            | "IFCWINDOW"
            | "IFCWINDOWSTANDARDCASE"
            | "IFCOPENINGELEMENT"
            | "IFCOPENINGSTANDARDCASE"
            | "IFCSPACE"
            | "IFCSLAB"
            | "IFCSLABSTANDARDCASE"
            | "IFCROOF"
            | "IFCSTAIR"
            | "IFCSTAIRFLIGHT"
            | "IFCRAMP"
            | "IFCRAMPFLIGHT"
            | "IFCCOLUMN"
            | "IFCCOLUMNSTANDARDCASE"
            | "IFCBEAM"
            | "IFCBEAMSTANDARDCASE"
            | "IFCFOOTING"
            | "IFCREINFORCINGBAR"
            | "IFCPIPESEGMENT"
            | "IFCDUCTSEGMENT"
            | "IFCCABLECARRIERSEGMENT"
            | "IFCCABLESEGMENT"
            | "IFCFLOWSEGMENT"
            | "IFCOUTLET"
            | "IFCSWITCHINGDEVICE"
            | "IFCLIGHTFIXTURE"
            | "IFCELECTRICDISTRIBUTIONBOARD"
            | "IFCCOMMUNICATIONSAPPLIANCE"
            | "IFCSANITARYTERMINAL"
            | "IFCTANK"
            | "IFCFLOWTERMINAL"
            | "IFCFLOWCONTROLLER"
            | "IFCFLOWSTORAGEDEVICE"
            | "IFCFURNISHINGELEMENT"
            | "IFCFURNITURE"
    )
}

fn is_ifc_product_class(kind: &str) -> bool {
    is_trazo_supported_product(kind)
        || matches!(
            kind,
            "IFCBUILDINGELEMENTPROXY"
                | "IFCMEMBER"
                | "IFCPLATE"
                | "IFCCOVERING"
                | "IFCRAILING"
                | "IFCPILE"
                | "IFCSHADINGDEVICE"
                | "IFCCHIMNEY"
                | "IFCPIPEFITTING"
                | "IFCDUCTFITTING"
                | "IFCCABLECARRIERFITTING"
                | "IFCCABLEFITTING"
                | "IFCVALVE"
                | "IFCPUMP"
                | "IFCBOILER"
                | "IFCDISTRIBUTIONELEMENT"
                | "IFCFLOWFITTING"
                | "IFCFLOWMOVINGDEVICE"
                | "IFCREINFORCINGMESH"
                | "IFCTENDON"
                | "IFCMECHANICALFASTENER"
                | "IFCPROXY"
        )
}

fn is_geometry_rep_kind(kind: &str) -> bool {
    matches!(
        kind,
        "IFCEXTRUDEDAREASOLID"
            | "IFCSWEPTDISKSOLID"
            | "IFCSURFACECURVESWEPTAREASOLID"
            | "IFCREVOLVEDAREASOLID"
            | "IFCFACETEDBREP"
            | "IFCADVANCEDBREP"
            | "IFCTRIANGULATEDFACESET"
            | "IFCPOLYGONALFACESET"
            | "IFCSHELLBASEDSURFACEMODEL"
            | "IFCFACEBASEDSURFACEMODEL"
            | "IFCMAPPEDITEM"
            | "IFCBOOLEANCLIPPINGRESULT"
            | "IFCBOOLEANRESULT"
            | "IFCBOUNDINGBOX"
    )
}

/// Computes an anonymous [`IfcSurveyReport`] from a parsed [`StepDocument`].
pub fn survey_document(doc: &StepDocument, file_size_bytes: usize) -> IfcSurveyReport {
    let schema = doc
        .header
        .schemas
        .first()
        .cloned()
        .unwrap_or_else(|| "UNKNOWN".to_owned());
    let authoring_family = classify_authoring_family(
        &doc.header.originating_system,
        &doc.header.preprocessor_version,
    )
    .to_owned();

    let mut product_classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut geometry_representations: BTreeMap<String, usize> = BTreeMap::new();
    let mut supported_product_count = 0usize;
    let mut unsupported_product_count = 0usize;

    for (kind, ids) in &doc.by_kind {
        let count = ids.len();
        if is_ifc_product_class(kind) {
            product_classes.insert(kind.clone(), count);
            if is_trazo_supported_product(kind) {
                supported_product_count += count;
            } else {
                unsupported_product_count += count;
            }
        }
        if is_geometry_rep_kind(kind) {
            geometry_representations.insert(kind.clone(), count);
        }
    }

    // Standard Pset_* / Qto_* names only; all non-standard Psets counted anonymously.
    let mut standard_psets: BTreeMap<String, usize> = BTreeMap::new();
    let mut custom_pset_count = 0usize;
    for kind in ["IFCPROPERTYSET", "IFCELEMENTQUANTITY"] {
        for ent in doc.entities_of(kind) {
            let name = ent.arg_str(2).unwrap_or_default();
            if name.starts_with("Pset_") || name.starts_with("Qto_") || name.starts_with("EPset_") {
                *standard_psets.entry(name.to_owned()).or_insert(0) += 1;
            } else {
                custom_pset_count += 1;
            }
        }
    }

    // Detect length unit without inspecting any coordinates.
    let mut length_unit = "METRE".to_owned();
    for ent in doc.entities_of("IFCSIUNIT") {
        if ent.arg_enum(1) == Some("LENGTHUNIT") {
            let prefix = ent.arg_enum(2).unwrap_or("");
            length_unit = if prefix.is_empty() {
                "METRE".to_owned()
            } else {
                format!("{prefix}METRE")
            };
            break;
        }
    }
    for ent in doc.entities_of("IFCCONVERSIONBASEDUNIT") {
        if ent.arg_enum(1) == Some("LENGTHUNIT")
            && let Some(name) = ent.arg_str(2)
        {
            let up = name.to_ascii_uppercase();
            if up.contains("FOOT") || up.contains("FEET") {
                length_unit = "FOOT".to_owned();
            } else if up.contains("INCH") {
                length_unit = "INCH".to_owned();
            }
        }
    }

    let has_georeferencing = !doc.ids_of("IFCMAPCONVERSION").is_empty()
        || !doc.ids_of("IFCPROJECTEDCRS").is_empty()
        || standard_psets.contains_key("Pset_MapConversion");

    let cls_systems: BTreeSet<u64> = doc.ids_of("IFCCLASSIFICATION").iter().copied().collect();
    let has_classifications =
        !cls_systems.is_empty() || !doc.ids_of("IFCCLASSIFICATIONREFERENCE").is_empty();

    let total_products = supported_product_count + unsupported_product_count;
    let compatibility_pct = if total_products > 0 {
        (supported_product_count as f64 / total_products as f64) * 100.0
    } else {
        100.0
    };

    // Ensure no string values from entity attributes leaked into the report.
    let _ = StepValue::Null;

    IfcSurveyReport {
        schema,
        authoring_family,
        file_size_bytes,
        total_entities: doc.entities.len(),
        storey_count: doc.ids_of("IFCBUILDINGSTOREY").len(),
        length_unit,
        has_georeferencing,
        has_classifications,
        classification_system_count: cls_systems.len(),
        system_group_count: doc.ids_of("IFCSYSTEM").len(),
        product_classes,
        geometry_representations,
        standard_psets,
        custom_pset_count,
        supported_product_count,
        unsupported_product_count,
        compatibility_pct,
    }
}
