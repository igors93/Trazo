//! Full BIM interoperability via IFC2x3, IFC4 and IFC4.3 (T-44, #86).
//!
//! - [`step`]: Pure-Rust ISO 10303-21 STEP parser & Unicode encoder guarded by
//!   nesting depth limits and [`crate::io::memory::MemoryBudget`].
//! - [`export`]: Native IFC4 exporter with IFC4.3 (`IFC4X3_ADD2`) adapter and
//!   automatic IFC2x3 schema downgrader covering composite walls, voids/openings,
//!   spaces with `Qto_SpaceBaseQuantities`, slabs, roofs, stairs/ramps, structure
//!   with `LoadBearing` and 3D `IfcReinforcingBar`, MEP/telecom `IfcSystem`s,
//!   `IfcClassificationReference`, phasing `Status`, `IfcMapConversion`
//!   georeferencing and preserved external Psets.
//! - [`import`]: Real-geometry IFC2x3/IFC4/IFC4.3 importer handling extrusions,
//!   sweeps, revolutions, Brep/tessellated solids, `IfcMappedItem`, units,
//!   surface styles, classifications, georeferencing and external Pset
//!   round-trip preservation (Eberick, TQS, Revit, ArchiCAD).
//! - [`survey`]: Anonymous `ifc_survey` diagnostic tool returning structural &
//!   compatibility statistics without leaking names, coordinates or metadata.

pub mod export;
pub mod import;
pub mod step;
pub mod survey;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::domain::model::Project;
use crate::io::memory::{IFC_FACTOR, MemoryBudget};

/// Fallback file size limit for IFC import when no live OS RAM meter is active (256 MiB).
pub const MAX_IFC_FALLBACK_BYTES: u64 = 256 << 20;

/// Supported buildingSMART IFC schemas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfcSchema {
    Ifc2x3,
    #[default]
    Ifc4,
    Ifc4x3,
}

impl IfcSchema {
    pub const ALL: [Self; 3] = [Self::Ifc4, Self::Ifc4x3, Self::Ifc2x3];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ifc2x3 => "IFC2x3 (TC1)",
            Self::Ifc4 => "IFC4 (ADD2 TC1)",
            Self::Ifc4x3 => "IFC4.3 (ADD2)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Ifc2x3 => "ifc2x3",
            Self::Ifc4 => "ifc4",
            Self::Ifc4x3 => "ifc4x3",
        }
    }

    /// Exact STEP `FILE_SCHEMA` identifier.
    pub fn file_schema(self) -> &'static str {
        match self {
            Self::Ifc2x3 => "IFC2X3",
            Self::Ifc4 => "IFC4",
            Self::Ifc4x3 => "IFC4X3_ADD2",
        }
    }

    /// View definition string written to `FILE_DESCRIPTION`.
    pub fn view_definition(self) -> &'static str {
        match self {
            Self::Ifc2x3 => "ViewDefinition [CoordinationView_V2.0]",
            Self::Ifc4 => "ViewDefinition [ReferenceView_V1.2]",
            Self::Ifc4x3 => "ViewDefinition [ReferenceView]",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let up = raw.trim().to_ascii_uppercase().replace(['.', '-', ' '], "");
        if up.starts_with("IFC2X3") || up == "2X3" {
            Some(Self::Ifc2x3)
        } else if up.starts_with("IFC4X3") || up.starts_with("IFC43") || up == "43" || up == "4X3" {
            Some(Self::Ifc4x3)
        } else if up.starts_with("IFC4") || up == "4" {
            Some(Self::Ifc4)
        } else {
            None
        }
    }
}

/// Configuration options for exporting a Trazo [`Project`] to IFC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfcExportOptions {
    pub schema: IfcSchema,
    pub include_spaces: bool,
    pub include_structure: bool,
    pub include_rebar: bool,
    pub include_mep: bool,
    pub include_furniture: bool,
    pub author: String,
    pub organization: String,
}

impl Default for IfcExportOptions {
    fn default() -> Self {
        Self {
            schema: IfcSchema::Ifc4,
            include_spaces: true,
            include_structure: true,
            include_rebar: true,
            include_mep: true,
            include_furniture: true,
            author: String::new(),
            organization: "Trazo".to_owned(),
        }
    }
}

/// Honest report returned by IFC export, listing counts and schema-specific omissions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IfcExportReport {
    pub schema: IfcSchema,
    pub total_entities: usize,
    pub product_count: usize,
    pub by_class: BTreeMap<String, usize>,
    pub systems_exported: usize,
    pub classifications_exported: usize,
    pub rebars_exported: usize,
    pub georeferenced: bool,
    pub file_size_bytes: usize,
    /// Explicit disclosure of features downgraded or omitted in the target schema.
    pub omissions: Vec<String>,
    pub summary: String,
}

/// Configuration options for importing an IFC file into Trazo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfcImportOptions {
    /// Preserve external property sets (Eberick, TQS, Revit, ArchiCAD) for round-trip.
    pub preserve_external_psets: bool,
    /// Import IFC classification references into Trazo's T-43 manager.
    pub import_classifications: bool,
}

impl Default for IfcImportOptions {
    fn default() -> Self {
        Self {
            preserve_external_psets: true,
            import_classifications: true,
        }
    }
}

/// Honest report returned by IFC import detailing what entered and what was skipped.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcImportReport {
    pub detected_schema: String,
    pub length_unit_label: String,
    pub length_scale_to_m: f64,
    pub storeys_imported: usize,
    pub walls_imported: usize,
    pub openings_imported: usize,
    pub spaces_imported: usize,
    pub columns_imported: usize,
    pub beams_imported: usize,
    pub footings_imported: usize,
    pub roofs_imported: usize,
    pub circulations_imported: usize,
    pub fixtures_imported: usize,
    pub runs_imported: usize,
    pub classifications_imported: usize,
    pub external_psets_preserved: usize,
    pub georeference_imported: bool,
    /// Unsupported or non-geometric IFC classes skipped `(ifc_class, count, reason)`.
    pub skipped: Vec<(String, usize, String)>,
    pub warnings: Vec<String>,
    pub summary: String,
}

impl IfcImportReport {
    pub fn total_imported(&self) -> usize {
        self.walls_imported
            + self.openings_imported
            + self.spaces_imported
            + self.columns_imported
            + self.beams_imported
            + self.footings_imported
            + self.roofs_imported
            + self.circulations_imported
            + self.fixtures_imported
            + self.runs_imported
    }
}

/// Exports `project` to an IFC STEP string and returns `(step_text, report)`.
pub fn export_ifc_string(
    project: &Project,
    options: &IfcExportOptions,
) -> Result<(String, IfcExportReport), String> {
    export::export_project(project, options)
}

/// Exports `project` directly to a `.ifc` file on disk.
pub fn export_ifc_file(
    project: &Project,
    path: &Path,
    options: &IfcExportOptions,
) -> Result<IfcExportReport, String> {
    let (content, report) = export_ifc_string(project, options)?;
    std::fs::write(path, content).map_err(|e| {
        format!(
            "Não foi possível gravar o arquivo IFC {}: {e}",
            path.display()
        )
    })?;
    Ok(report)
}

/// Imports an IFC2x3/IFC4/IFC4.3 file from disk using [`MemoryBudget`] protection.
pub fn import_ifc_file(
    path: &Path,
    options: &IfcImportOptions,
) -> Result<(Project, IfcImportReport), String> {
    let budget = MemoryBudget::for_file(path, IFC_FACTOR, MAX_IFC_FALLBACK_BYTES)?;
    budget.check()?;
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Não foi possível ler o arquivo IFC {}: {e}", path.display()))?;
    budget.check()?;
    import_ifc_bytes(&bytes, options, &budget)
}

/// Imports IFC bytes from memory guarded by `budget`.
pub fn import_ifc_bytes(
    bytes: &[u8],
    options: &IfcImportOptions,
    budget: &MemoryBudget,
) -> Result<(Project, IfcImportReport), String> {
    let doc = step::parse_step_bytes(bytes, budget)?;
    import::import_document(&doc, options, budget)
}

/// Runs the anonymous `ifc_survey` diagnostic on an IFC file on disk.
pub fn survey_ifc_file(path: &Path) -> Result<survey::IfcSurveyReport, String> {
    let budget = MemoryBudget::for_file(path, IFC_FACTOR, MAX_IFC_FALLBACK_BYTES)?;
    budget.check()?;
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Não foi possível ler o arquivo IFC {}: {e}", path.display()))?;
    budget.check()?;
    let doc = step::parse_step_bytes(&bytes, &budget)?;
    Ok(survey::survey_document(&doc, bytes.len()))
}
