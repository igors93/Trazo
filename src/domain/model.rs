use crate::domain::decimal::DecimalCommas;
use serde::{Deserialize, Serialize};

use super::drawing::Drawing;
use super::fixtures::{self, Fixture, FixtureKind};
use super::geometry::{JOIN_TOLERANCE, Point, nearest_point_on_segment, round_to_resolution};

mod arrange;
mod auto_rooms;
mod changes;
mod constraints;
mod drawings;
mod elements;
mod fragment;
mod groups;
mod modify;
mod opening_placement;
mod property_changes;
mod room_faces;
mod rooms;
mod shared_walls;
mod site;
mod vertices;
use super::masonry::{self, Masonry};
pub use arrange::{Alignment, Axis, MAX_COPIES};
pub use changes::ChangeSet;
pub use constraints::{Constraint, ConstraintKind, Entity, Vertex};
pub use fragment::Fragment;
pub use groups::Group;
pub use opening_placement::Interference;
pub use property_changes::{COVERAGE as PROPERTY_COVERAGE, PropertyChange, PropertyValue};
pub use room_faces::RoomSide;
pub use rooms::RoomStencil;

/// Versão mais recente do formato `.trazo` gravado em disco.
pub const CURRENT_PROJECT_VERSION: u32 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,

    pub name: String,

    pub walls: Vec<Wall>,

    pub rooms: Vec<Room>,

    pub openings: Vec<Opening>,

    #[serde(default)]
    pub terrain: Option<Terrain>,

    /// Lots created by subdividing the terrain polygon.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lots: Vec<Lot>,

    /// Front, rear and side distances that define the buildable part of the site.
    #[serde(default)]
    pub setbacks: super::setbacks::Setbacks,

    /// Counters, sinks, stoves, bathroom fittings, tables...
    #[serde(default)]
    pub fixtures: Vec<Fixture>,

    /// The brick or block new walls are built with.
    #[serde(default)]
    pub masonry: Masonry,

    /// Height of the walls (pé-direito), for quantity estimates.
    #[serde(default = "default_wall_height")]
    pub wall_height: f64,

    /// Lines, arcs, circles and other plain drawing entities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawings: Vec<Drawing>,

    /// CAD layers with colour, pen weight, line type, visibility and lock.
    #[serde(default = "super::layers::default_layers")]
    pub layers: Vec<super::layers::Layer>,

    /// Optional active custom layer assigned to newly created entities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_layer_id: Option<u64>,

    /// Persistent associative dimensions (internal, external, aligned, angular).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dimensions: Vec<super::dimensions::DimensionEntity>,

    /// Texts, technical notes, leader callouts and architectural symbols.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<super::notes::AnnotationNote>,

    /// Personal and collaborative review marks on the active floor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markups: Vec<super::markups::Markup>,
    #[serde(default)]
    pub markup_settings: super::markups::MarkupSettings,

    /// Technical sheet format (A4–A0 or custom), orientation and margins.
    #[serde(default)]
    pub sheet: super::sheet::SheetLayout,

    /// Configuration for architectural area, openings, rooms and materials schedules.
    #[serde(default)]
    pub schedules: super::schedules::ScheduleConfig,

    /// Documentation graphic style (ABNT NBR 6492:2021, Trazo Visual, or Monochrome).
    #[serde(default)]
    pub doc_style: super::doc_style::DocStyle,

    /// Architectural sections, facade elevations and detail callouts with sheet refs.
    #[serde(default, skip_serializing_if = "super::views::ProjectViews::is_empty")]
    pub views: super::views::ProjectViews,

    /// Multi-sheet documentation set with revision history and control.
    #[serde(default, skip_serializing_if = "super::sheet_set::SheetSet::is_empty")]
    pub sheet_set: super::sheet_set::SheetSet,
    /// Elements picked and moved together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,

    /// Parallels, perpendiculars, coincident points and fixed distances.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Constraint>,

    /// Stairs, ramps, landings, railings and floor level transitions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub circulations: Vec<super::circulation::CirculationElement>,

    /// Multi-storey building floor levels with elevations, ceiling heights and underlay.
    #[serde(
        default,
        skip_serializing_if = "super::floors::ProjectFloors::is_empty"
    )]
    pub floors: super::floors::ProjectFloors,

    /// User-defined custom furniture, equipment and technical symbol presets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub library: Vec<super::library::LibraryItem>,

    /// Reusable user-authored CAD blocks with structured attributes (#43).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<super::blocks::BlockDefinition>,

    /// Placed instances of reusable blocks with per-instance attribute values (#43).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_instances: Vec<super::blocks::BlockInstance>,

    /// Conduits (eletrodutos) between electrical devices (#88).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conduits: Vec<super::conduits::Conduit>,

    /// Unified 3D MEP and structural linear runs on the active storey (T-36).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<super::runs::Run>,

    /// Reusable cross-section and material types for [`Run`]s (T-36).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub run_types: Vec<super::runs::RunType>,

    /// Beams, slabs and the pre-sizing settings of the structure (#92).
    #[serde(
        default,
        skip_serializing_if = "super::structure::ProjectStructure::is_empty"
    )]
    pub structure: super::structure::ProjectStructure,

    /// Voltages of the electrical design (NBR 5410).
    #[serde(
        default,
        skip_serializing_if = "super::electrical::ElectricalSettings::is_default"
    )]
    pub electrical: super::electrical::ElectricalSettings,

    /// Structured cabling, voice, Wi-Fi and telecom infrastructure (NBR 14565, T-42).
    #[serde(
        default,
        skip_serializing_if = "super::telecom::TelecomSettings::is_default"
    )]
    pub telecom: super::telecom::TelecomSettings,

    /// Edited distribution boards, circuit edits and the connections
    /// between equipment (T-40).
    #[serde(
        default,
        skip_serializing_if = "super::electrical::boards::ElectricalDesign::is_default"
    )]
    pub electrical_design: super::electrical::boards::ElectricalDesign,

    /// External raster image and PDF underlays with two-point scale calibration (#40).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub underlays: Vec<super::underlay::ImageUnderlay>,

    /// External references (other `.trazo` or `.dxf` drawings shown and updated live) (#44).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub xrefs: Vec<super::xref::ExternalReference>,

    /// Saved synchronized workspace view tabs (discipline, floor, camera)
    /// restored when reopening the project file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspace_tabs: Vec<super::discipline::WorkspaceTab>,

    /// Stable 128-bit globally unique identifiers (UUID v4 / IFC GlobalId)
    /// for the project and every element, layer, view, sheet and resource.
    #[serde(default, skip_serializing_if = "super::guid::GuidRegistry::is_empty")]
    pub guids: super::guid::GuidRegistry,

    /// Data-driven layered building codes, pinned editions and shared site/climate parameters (T-08, T-09).
    #[serde(
        default,
        skip_serializing_if = "super::codes::BuildingCodes::is_default"
    )]
    pub codes: super::codes::BuildingCodes,

    /// Protection for self-builders: the origin of every calculation
    /// hypothesis, so Trazo can contest one that nothing backs up (#168).
    #[serde(
        default,
        skip_serializing_if = "super::protection::Protection::is_empty"
    )]
    pub protection: super::protection::Protection,

    /// Water, sewage and rain: the plumbing design's settings (section E).
    #[serde(
        default,
        skip_serializing_if = "super::plumbing::PlumbingSettings::is_default"
    )]
    pub plumbing: super::plumbing::PlumbingSettings,

    /// From model to construction (section H): editable materials catalogue
    /// overrides (#135), price table & SINAPI settings (#87), schedule settings
    /// (#137), NR-18 safety checklists (#138) and site progress log (#139).
    #[serde(
        default,
        skip_serializing_if = "super::construction::ConstructionPlan::is_default"
    )]
    pub construction: super::construction::ConstructionPlan,

    /// Pens by scale, object styles, line patterns, the plan's view range
    /// and linework overrides (T-13).
    #[serde(
        default,
        skip_serializing_if = "super::graphics::ProjectGraphics::is_default"
    )]
    pub graphics: super::graphics::ProjectGraphics,

    /// Construction phases (existing, demolish, new) and design options (T-16).
    #[serde(default, skip_serializing_if = "super::phasing::Phasing::is_default")]
    pub phasing: super::phasing::Phasing,

    /// Custom parameters by GUID, their values per element or type (T-17).
    #[serde(
        default,
        skip_serializing_if = "super::parameters::ProjectParameters::is_empty"
    )]
    pub parameters: super::parameters::ProjectParameters,

    /// BIM classification systems (NBR 15965, Uniclass, OmniClass, COBie, SINAPI/TCPO) and reviewed proposals (T-43).
    #[serde(
        default,
        skip_serializing_if = "super::classification::ProjectClassification::is_empty"
    )]
    pub classification: super::classification::ProjectClassification,

    /// `.pat` hatch patterns imported or made (T-19).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pat_patterns: Vec<super::pat::PatPattern>,

    /// The person's own colour table (T-19).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_colors: Vec<super::colors::NamedColor>,

    /// Elements pinned against moves and deletion (`PN`, T-21).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned: Vec<super::element::Element>,

    /// Symbols repeated along lines, as in sections (T-21).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repeating_details: Vec<super::editing_aids::RepeatingDetail>,

    /// Free-form roofs from the straight skeleton (T-24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skeleton_roofs: Vec<super::roof::SkeletonRoof>,

    /// Waterproofed slabs with falls to drains (T-24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slab_falls: Vec<super::falls::SlabFalls>,

    /// Room separation lines of the storey being edited (T-25).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub room_separators: Vec<super::room_separators::RoomSeparator>,

    /// Vertical shafts through storeys (T-25).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shafts: Vec<super::shafts::Shaft>,

    /// Shape-edited floors and slabs (T-25).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape_edits: Vec<super::shape_editing::ShapeEdit>,

    /// The project's own parametric families (T-27).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub families: Vec<super::families::Family>,

    /// Placed families of the storey being edited (T-27).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub family_instances: Vec<super::families::project::FamilyInstance>,

    /// The project's own adaptive families (T-28).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adaptive_families: Vec<super::adaptive::AdaptiveFamily>,

    /// Placed adaptive components (T-28).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adaptive_instances: Vec<super::adaptive::AdaptiveInstance>,

    /// The surveyed 3D terrain (T-29).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toposolid: Option<super::toposolid::Toposolid>,

    /// Lot boundaries as recorded in the deed (T-29).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub property_lines: Vec<super::toposolid::PropertyLine>,

    /// Conceptual masses (T-29).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masses: Vec<super::massing::Mass>,

    /// SIRGAS 2000 / UTM sites, true north and spot coordinates (T-30).
    #[serde(default, skip_serializing_if = "super::georef::Georeference::is_empty")]
    pub georeference: super::georef::Georeference,

    /// Comfort and building performance settings (#130–#134).
    #[serde(
        default,
        skip_serializing_if = "super::comfort::ComfortSettings::is_default"
    )]
    pub comfort: super::comfort::ComfortSettings,

    /// Print sets for the publisher (T-20).
    #[serde(
        default,
        skip_serializing_if = "super::publishing::Publishing::is_empty"
    )]
    pub publishing: super::publishing::Publishing,

    /// The work's information, written into every title block (T-17).
    #[serde(
        default,
        skip_serializing_if = "super::parameters::ProjectInformation::is_empty"
    )]
    pub info: super::parameters::ProjectInformation,

    /// Display/input length units, User Coordinate System (UCS) and geometric tolerances.
    #[serde(
        default,
        skip_serializing_if = "super::geometry::UnitSettings::is_default"
    )]
    pub units: super::geometry::UnitSettings,

    /// Persistent horizontal and vertical user drafting guide lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guide_lines: Vec<super::snap::GuideLine>,

    /// Configurable room tag fields displayed on canvas and exported sheets.
    #[serde(
        default,
        skip_serializing_if = "super::areas::RoomTagTemplate::is_default"
    )]
    pub room_tag_template: super::areas::RoomTagTemplate,

    /// Persistent structural axes / grid lines (`1, 2, 3…` / `A, B, C…`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structural_axes: Vec<super::structural_grid::StructuralAxis>,

    next_id: u64,
}

fn default_wall_height() -> f64 {
    2.8
}

impl Default for Project {
    fn default() -> Self {
        Self {
            version: CURRENT_PROJECT_VERSION,

            name: "Minha planta".to_owned(),

            walls: Vec::new(),

            rooms: Vec::new(),

            openings: Vec::new(),

            terrain: None,

            lots: Vec::new(),

            setbacks: super::setbacks::Setbacks::default(),

            fixtures: Vec::new(),

            masonry: Masonry::default(),

            wall_height: default_wall_height(),

            drawings: Vec::new(),

            layers: super::layers::default_layers(),

            active_layer_id: None,

            dimensions: Vec::new(),

            notes: Vec::new(),
            markups: Vec::new(),
            markup_settings: super::markups::MarkupSettings::default(),

            sheet: super::sheet::SheetLayout::default(),

            schedules: super::schedules::ScheduleConfig::default(),

            doc_style: super::doc_style::DocStyle::default(),

            views: super::views::ProjectViews::default(),

            sheet_set: super::sheet_set::SheetSet::default(),
            groups: Vec::new(),

            constraints: Vec::new(),

            circulations: Vec::new(),

            floors: super::floors::ProjectFloors::default(),

            library: Vec::new(),

            blocks: Vec::new(),

            block_instances: Vec::new(),

            conduits: Vec::new(),

            runs: Vec::new(),

            run_types: Vec::new(),

            structure: super::structure::ProjectStructure::default(),

            electrical: super::electrical::ElectricalSettings::default(),

            telecom: super::telecom::TelecomSettings::default(),

            electrical_design: super::electrical::boards::ElectricalDesign::default(),

            underlays: Vec::new(),

            xrefs: Vec::new(),

            workspace_tabs: Vec::new(),

            guids: super::guid::GuidRegistry::default(),

            codes: super::codes::BuildingCodes::default(),
            protection: super::protection::Protection::default(),
            plumbing: super::plumbing::PlumbingSettings::default(),
            construction: super::construction::ConstructionPlan::default(),

            graphics: super::graphics::ProjectGraphics::default(),
            phasing: super::phasing::Phasing::default(),
            parameters: super::parameters::ProjectParameters::default(),
            classification: super::classification::ProjectClassification::default(),
            pat_patterns: Vec::new(),
            custom_colors: Vec::new(),
            publishing: super::publishing::Publishing::default(),
            pinned: Vec::new(),
            repeating_details: Vec::new(),
            skeleton_roofs: Vec::new(),
            slab_falls: Vec::new(),
            room_separators: Vec::new(),
            shafts: Vec::new(),
            shape_edits: Vec::new(),
            families: Vec::new(),
            family_instances: Vec::new(),
            adaptive_families: Vec::new(),
            adaptive_instances: Vec::new(),
            toposolid: None,
            property_lines: Vec::new(),
            masses: Vec::new(),
            georeference: super::georef::Georeference::default(),
            comfort: super::comfort::ComfortSettings::default(),
            info: super::parameters::ProjectInformation::default(),
            units: super::geometry::UnitSettings::default(),
            guide_lines: Vec::new(),
            room_tag_template: super::areas::RoomTagTemplate::default(),
            structural_axes: Vec::new(),
            next_id: 1,
        }
    }
}

impl Project {
    /// Updates project display units, UCS origin/angle and geometric tolerances.
    pub fn set_units(&mut self, units: super::geometry::UnitSettings) -> Result<(), String> {
        units.validate()?;
        self.units = units;
        Ok(())
    }
    /// Everything the undo history keeps outside its chunked plan
    /// collections (walls, rooms, openings, fixtures, drawings, dimensions,
    /// notes, markups, circulations, conduits), which are left empty. Every
    /// field is named, so a new one cannot be forgotten by undo and redo.
    pub(crate) fn history_metadata(&self) -> Project {
        Project {
            version: self.version,
            name: self.name.clone(),
            walls: Vec::new(),
            rooms: Vec::new(),
            openings: Vec::new(),
            terrain: self.terrain.clone(),
            lots: self.lots.clone(),
            setbacks: self.setbacks,
            fixtures: Vec::new(),
            masonry: self.masonry.clone(),
            wall_height: self.wall_height,
            drawings: Vec::new(),
            layers: self.layers.clone(),
            active_layer_id: self.active_layer_id,
            dimensions: Vec::new(),
            notes: Vec::new(),
            markups: Vec::new(),
            markup_settings: self.markup_settings,
            sheet: self.sheet.clone(),
            schedules: self.schedules.clone(),
            doc_style: self.doc_style.clone(),
            views: self.views.clone(),
            sheet_set: self.sheet_set.clone(),
            groups: self.groups.clone(),
            constraints: self.constraints.clone(),
            circulations: Vec::new(),
            floors: self.floors.clone(),
            library: self.library.clone(),
            blocks: self.blocks.clone(),
            block_instances: self.block_instances.clone(),
            conduits: Vec::new(),
            runs: self.runs.clone(),
            run_types: self.run_types.clone(),
            structure: self.structure.clone(),
            electrical: self.electrical,
            telecom: self.telecom.clone(),
            electrical_design: self.electrical_design.clone(),
            underlays: self.underlays.clone(),
            xrefs: self.xrefs.clone(),
            workspace_tabs: self.workspace_tabs.clone(),
            guids: self.guids.clone(),
            codes: self.codes.clone(),
            protection: self.protection.clone(),
            plumbing: self.plumbing.clone(),
            construction: self.construction.clone(),
            graphics: self.graphics.clone(),
            phasing: self.phasing.clone(),
            parameters: self.parameters.clone(),
            classification: self.classification.clone(),
            pat_patterns: self.pat_patterns.clone(),
            custom_colors: self.custom_colors.clone(),
            pinned: self.pinned.clone(),
            repeating_details: self.repeating_details.clone(),
            skeleton_roofs: self.skeleton_roofs.clone(),
            slab_falls: self.slab_falls.clone(),
            room_separators: self.room_separators.clone(),
            shafts: self.shafts.clone(),
            shape_edits: self.shape_edits.clone(),
            families: self.families.clone(),
            family_instances: self.family_instances.clone(),
            adaptive_families: self.adaptive_families.clone(),
            adaptive_instances: self.adaptive_instances.clone(),
            toposolid: self.toposolid.clone(),
            property_lines: self.property_lines.clone(),
            masses: self.masses.clone(),
            georeference: self.georeference.clone(),
            comfort: self.comfort.clone(),
            publishing: self.publishing.clone(),
            info: self.info.clone(),
            units: self.units,
            guide_lines: self.guide_lines.clone(),
            room_tag_template: self.room_tag_template,
            structural_axes: self.structural_axes.clone(),
            next_id: self.next_id,
        }
    }

    /// Whether `self` and `other` agree outside the chunked collections.
    pub(crate) fn same_history_metadata(&self, other: &Project) -> bool {
        let Project {
            version,
            name,
            walls: _,
            rooms: _,
            openings: _,
            terrain,
            lots,
            setbacks,
            fixtures: _,
            masonry,
            wall_height,
            drawings: _,
            layers,
            active_layer_id,
            dimensions: _,
            notes: _,
            markups: _,
            markup_settings,
            sheet,
            schedules,
            doc_style,
            views,
            sheet_set,
            groups,
            constraints,
            circulations: _,
            floors,
            library,
            blocks,
            block_instances,
            conduits: _,
            runs,
            run_types,
            structure,
            electrical,
            telecom,
            electrical_design,
            underlays,
            xrefs,
            workspace_tabs,
            guids,
            codes,
            protection,
            plumbing,
            construction,
            graphics,
            phasing,
            parameters,
            classification,
            pat_patterns,
            custom_colors,
            pinned,
            repeating_details,
            skeleton_roofs,
            slab_falls,
            room_separators,
            shafts,
            shape_edits,
            families,
            family_instances,
            adaptive_families,
            adaptive_instances,
            toposolid,
            property_lines,
            masses,
            georeference,
            comfort,
            publishing,
            info,
            units,
            guide_lines,
            room_tag_template,
            structural_axes,
            next_id,
        } = self;
        *version == other.version
            && *name == other.name
            && *terrain == other.terrain
            && *lots == other.lots
            && *setbacks == other.setbacks
            && *masonry == other.masonry
            && *wall_height == other.wall_height
            && *layers == other.layers
            && *active_layer_id == other.active_layer_id
            && *markup_settings == other.markup_settings
            && *sheet == other.sheet
            && *schedules == other.schedules
            && *doc_style == other.doc_style
            && *views == other.views
            && *sheet_set == other.sheet_set
            && *groups == other.groups
            && *constraints == other.constraints
            && *floors == other.floors
            && *library == other.library
            && *blocks == other.blocks
            && *block_instances == other.block_instances
            && *runs == other.runs
            && *run_types == other.run_types
            && *structure == other.structure
            && *electrical == other.electrical
            && *telecom == other.telecom
            && *electrical_design == other.electrical_design
            && *underlays == other.underlays
            && *xrefs == other.xrefs
            && *workspace_tabs == other.workspace_tabs
            && *guids == other.guids
            && *codes == other.codes
            && *protection == other.protection
            && *plumbing == other.plumbing
            && *construction == other.construction
            && *graphics == other.graphics
            && *phasing == other.phasing
            && *parameters == other.parameters
            && *classification == other.classification
            && *pat_patterns == other.pat_patterns
            && *custom_colors == other.custom_colors
            && *pinned == other.pinned
            && *repeating_details == other.repeating_details
            && *skeleton_roofs == other.skeleton_roofs
            && *slab_falls == other.slab_falls
            && *room_separators == other.room_separators
            && *shafts == other.shafts
            && *shape_edits == other.shape_edits
            && *families == other.families
            && *family_instances == other.family_instances
            && *adaptive_families == other.adaptive_families
            && *adaptive_instances == other.adaptive_instances
            && *toposolid == other.toposolid
            && *property_lines == other.property_lines
            && *masses == other.masses
            && *georeference == other.georeference
            && *comfort == other.comfort
            && *publishing == other.publishing
            && *info == other.info
            && *units == other.units
            && *guide_lines == other.guide_lines
            && *room_tag_template == other.room_tag_template
            && *structural_axes == other.structural_axes
            && *next_id == other.next_id
    }
}

impl Project {
    /// Apply a bundled Brazilian city climate preset and propagate `V0` to
    /// `project.structure.wind.v0_ms` (T-09).
    pub fn apply_site_preset(
        &mut self,
        query: &str,
    ) -> Result<&'static super::codes::SitePreset, String> {
        let preset = super::codes::SiteClimate::find_preset(query)
            .ok_or_else(|| format!("Preset de cidade '{query}' não encontrado."))?;
        let site = preset.to_site_climate();
        self.set_site_climate(site)?;
        Ok(preset)
    }

    /// Validate and store site & climate settings, syncing `V0` to structural wind
    /// when within the NBR 6123 structural wind range.
    pub fn set_site_climate(&mut self, site: super::codes::SiteClimate) -> Result<(), String> {
        site.validate()?;
        if let Some(v0) = site.wind_v0_ms
            && (25.0..=65.0).contains(&v0)
        {
            self.structure.wind.v0_ms = v0;
        }
        self.codes.site = site;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    pub id: u64,

    pub start: Point,

    pub end: Point,

    /// What it is built with; walls from older files have none and keep
    /// the old 12 cm thickness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masonry: Option<Masonry>,

    /// Optional multilayer wall composition (structure, insulation, plaster, finish).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assembly: Option<super::wall_layers::WallAssembly>,

    /// Architectural & thermal envelope role (Exterior, Interior, Partition, Retaining).
    #[serde(
        default,
        skip_serializing_if = "super::wall_layers::WallRole::is_default"
    )]
    pub role: super::wall_layers::WallRole,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<u64>,

    /// Height of the top at the start, metres; `None` follows the storey
    /// height (#145).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,

    /// Height of the top at the end for a sloped top, metres; `None` keeps
    /// the top straight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_end_m: Option<f64>,

    /// Arc, slant, edited profile and joins (T-22).
    #[serde(
        default,
        skip_serializing_if = "super::wall_shapes::WallShape::is_plain"
    )]
    pub shape: super::wall_shapes::WallShape,

    /// Optional Wood Frame / Light Steel Frame specification (procedural studs, plates & cut list).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<super::framing::FramingSpec>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Terrain {
    pub id: u64,

    pub min: Point,

    pub max: Point,

    /// Free boundary. Empty in legacy rectangular projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vertices: Vec<Point>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lot {
    pub id: u64,
    pub name: String,
    pub vertices: Vec<Point>,
}

impl Lot {
    #[allow(dead_code)]
    pub fn area(&self) -> f64 {
        super::geometry::polygon_area(&self.vertices)
    }
}

impl Terrain {
    pub fn outline(&self) -> Vec<Point> {
        if self.vertices.len() >= 3 {
            self.vertices.clone()
        } else {
            vec![
                self.min,
                Point::new(self.max.x, self.min.y),
                self.max,
                Point::new(self.min.x, self.max.y),
            ]
        }
    }

    pub fn width(&self) -> f64 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f64 {
        self.max.y - self.min.y
    }

    pub fn area(&self) -> f64 {
        if self.vertices.len() >= 3 {
            super::geometry::polygon_area(&self.vertices)
        } else {
            self.width() * self.height()
        }
    }

    pub fn contains(&self, point: Point) -> bool {
        let outline = self.outline();
        super::geometry::polygon_contains_point(&outline, point)
            || (0..outline.len()).any(|index| {
                super::geometry::distance_to_segment(
                    point,
                    outline[index],
                    outline[(index + 1) % outline.len()],
                ) < super::geometry::POINT_TOLERANCE
            })
    }
}

impl Wall {
    /// The finished thickness: multilayer assembly if defined, else block plus plaster.
    pub fn thickness(&self) -> f64 {
        if let Some(assembly) = &self.assembly {
            return assembly.total_thickness();
        }
        self.masonry
            .as_ref()
            .map(Masonry::thickness)
            .unwrap_or(masonry::LEGACY_THICKNESS)
    }

    pub fn length(&self) -> f64 {
        self.start.distance(self.end)
    }

    /// True when the wall uses Wood Frame / LSF or Drywall instead of masonry blocks.
    pub fn is_framed_or_drywall(&self) -> bool {
        if self.framing.is_some() {
            return true;
        }
        self.assembly.as_ref().is_some_and(|asm| {
            let low = asm.name.to_lowercase();
            low.contains("drywall") || low.contains("frame") || low.contains("lsf")
        })
    }

    /// Characteristic areal dead weight (kN/m² of wall elevation face).
    pub fn areal_weight_kn_m2(&self, masonry_kn_m3: f64) -> f64 {
        if let Some(spec) = &self.framing {
            return spec.system.wall_areal_weight_kn_m2();
        }
        if self.is_framed_or_drywall() {
            return 0.30;
        }
        self.thickness() * masonry_kn_m3
    }

    /// Characteristic line dead load along the wall at plan point `pt` (kN/m).
    pub fn line_load_kn_m_at(&self, storey_height_m: f64, masonry_kn_m3: f64, pt: Point) -> f64 {
        self.areal_weight_kn_m2(masonry_kn_m3) * self.height_at(storey_height_m, pt)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]

pub enum RoomKind {
    Bedroom,

    LivingRoom,

    Kitchen,

    Bathroom,

    DiningRoom,

    Office,

    Other,
}

impl RoomKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bedroom => "Quarto",

            Self::LivingRoom => "Sala",

            Self::Kitchen => "Cozinha",

            Self::Bathroom => "Banheiro",

            Self::DiningRoom => "Sala de jantar",

            Self::Office => "Escritório",

            Self::Other => "Outro cômodo",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Room {
    pub id: u64,

    #[serde(default)]
    pub name: String,

    // Reads room types from older project files without assigning a preset to new rooms.
    #[serde(default, rename = "kind", skip_serializing_if = "Option::is_none")]
    pub legacy_kind: Option<RoomKind>,

    pub wall_ids: Vec<u64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch: Option<super::hatch::HatchStyle>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finishes: Option<super::finishes::RoomFinishes>,

    /// Outline kept as it was when the room was frozen (T-25): no longer
    /// worked out from the walls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen_outline: Option<Vec<Point>>,

    /// The two-layer hatch: a solid background and a `.pat` pattern (T-19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<super::hatch::RoomFill>,
}

impl Room {
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            self.legacy_kind.map(RoomKind::label).unwrap_or("Cômodo")
        } else {
            &self.name
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]

pub enum OpeningKind {
    Door,

    Window,

    /// Double-acting café ("saloon") doors: two half leaves swinging both ways.
    SaloonDoor,

    /// An open span with no leaf, such as the open side of a covered area.
    Gap,

    /// An entrance gate in a boundary or front wall: a pedestrian gate from
    /// 0.80 m or a vehicle gate up to 8 m, sliding by default.
    Gate,
}

impl OpeningKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Door => "Porta",

            Self::Window => "Janela",

            Self::SaloonDoor => "Porta vai-e-vem",

            Self::Gap => "Vão livre",

            Self::Gate => "Portão",
        }
    }

    /// The name the assistant uses for the kind (MCP `tipo`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Door => "porta",
            Self::Window => "janela",
            Self::SaloonDoor => "porta_vai_e_vem",
            Self::Gap => "vao_livre",
            Self::Gate => "portao",
        }
    }

    /// Usual height of the opening; `None` for open spans, which reach the
    /// top of the wall.
    pub fn default_height(self) -> Option<f64> {
        match self {
            Self::Door | Self::SaloonDoor => Some(2.10),
            Self::Gate => Some(2.20),
            Self::Window => Some(1.00),
            Self::Gap => None,
        }
    }

    pub fn is_door(self) -> bool {
        matches!(self, Self::Door | Self::SaloonDoor | Self::Gate)
    }

    pub fn default_width(self) -> f64 {
        match self {
            Self::Door => 0.9,

            Self::Window => 1.2,

            Self::SaloonDoor => 0.8,

            Self::Gap => 2.0,

            Self::Gate => 3.0,
        }
    }

    pub fn width(self) -> f64 {
        self.default_width()
    }

    pub fn min_width(self) -> f64 {
        match self {
            Self::Door => 0.60,

            Self::Window => 0.40,

            Self::SaloonDoor => 0.60,

            Self::Gap => 0.50,

            Self::Gate => 0.80,
        }
    }

    pub fn max_width(self) -> f64 {
        match self {
            Self::Door => 2.00,

            Self::Window => 4.00,

            Self::SaloonDoor => 1.80,

            Self::Gap => 30.00,

            Self::Gate => 8.00,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Opening {
    pub id: u64,
    pub wall_id: u64,
    pub kind: OpeningKind,
    pub t: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The leaf swings to the other side of the wall.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_side: bool,
    /// The hinge is on the jamb towards the wall's end instead of its start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_hinge: bool,
    /// Height of the opening; the kind's usual one when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Sill height (peitoril) of a window; 1,10 m when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sill: Option<f64>,
    /// Architectural door typology (sliding, pivot, double, bifold, etc.) when `kind == Door`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_type: Option<super::openings::DoorType>,
    /// Architectural window typology (sliding, basculante, maxim-ar, etc.) when `kind == Window`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_type: Option<super::openings::WindowType>,
    /// Renders open-sash architectural plan graphics on operable windows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window_open_graphic: bool,
}

impl Opening {
    pub fn effective_door_type(&self) -> super::openings::DoorType {
        // Gates slide unless told otherwise; doors swing.
        match (self.door_type, self.kind) {
            (Some(door_type), _) => door_type,
            (None, OpeningKind::Gate) => super::openings::DoorType::Sliding,
            (None, _) => super::openings::DoorType::default(),
        }
    }

    pub fn effective_window_type(&self) -> super::openings::WindowType {
        self.window_type.unwrap_or_default()
    }
    pub fn width(&self) -> f64 {
        self.width.unwrap_or_else(|| self.kind.width())
    }

    /// Height of the opening; `None` for open spans up to the ceiling.
    pub fn height(&self) -> Option<f64> {
        self.height.or(self.kind.default_height())
    }

    /// Height of the window sill above the floor; 0 for doors.
    pub fn sill(&self) -> f64 {
        match self.kind {
            OpeningKind::Window => self.sill.unwrap_or(1.10),
            _ => 0.0,
        }
    }
}

/// Where segment `p1`-`p2` lies along `a`-`b` (distances from `a`), when it
/// runs on the same line (within 2 cm) and overlaps it by more than 4 cm.
fn is_collinear_and_overlapping(a: Point, b: Point, p1: Point, p2: Point) -> Option<(f64, f64)> {
    let len = a.distance(b);
    let u = b.minus(a).normalized()?;
    let n = Point::new(-u.y, u.x);
    if p1.minus(a).dot(n).abs() > 0.02 || p2.minus(a).dot(n).abs() > 0.02 {
        return None;
    }
    let t1 = p1.minus(a).dot(u);
    let t2 = p2.minus(a).dot(u);
    let (w_min, w_max) = (t1.min(t2), t1.max(t2));
    (w_max.min(len) - w_min.max(0.0) > 0.04).then_some((w_min, w_max))
}

impl Project {
    pub fn content_bounds(&self) -> Option<(Point, Point)> {
        if self.walls.is_empty() && self.fixtures.is_empty() {
            return self.drawings_bounds();
        }

        let mut min = Point::new(f64::INFINITY, f64::INFINITY);

        let mut max = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);

        for wall in &self.walls {
            min.x = min.x.min(wall.start.x.min(wall.end.x));

            min.y = min.y.min(wall.start.y.min(wall.end.y));

            max.x = max.x.max(wall.start.x.max(wall.end.x));

            max.y = max.y.max(wall.start.y.max(wall.end.y));
        }

        for fixture in &self.fixtures {
            let (low, high) = fixture.bounds();
            min = Point::new(min.x.min(low.x), min.y.min(low.y));
            max = Point::new(max.x.max(high.x), max.y.max(high.y));
        }

        if let Some((low, high)) = self.drawings_bounds() {
            min = Point::new(min.x.min(low.x), min.y.min(low.y));
            max = Point::new(max.x.max(high.x), max.y.max(high.y));
        }

        Some((min, max))
    }

    pub fn content_fits_terrain(&self) -> bool {
        let (Some(terrain), Some((min, max))) = (&self.terrain, self.content_bounds()) else {
            return false;
        };

        max.x - min.x <= terrain.width() + 0.001 && max.y - min.y <= terrain.height() + 0.001
    }

    pub fn content_inside_terrain(&self) -> bool {
        let Some(terrain) = &self.terrain else {
            return true;
        };
        self.walls
            .iter()
            .all(|wall| terrain.contains(wall.start) && terrain.contains(wall.end))
            && self.fixtures.iter().all(|fixture| {
                let (low, high) = fixture.bounds();
                [
                    low,
                    Point::new(high.x, low.y),
                    high,
                    Point::new(low.x, high.y),
                ]
                .into_iter()
                .all(|corner| terrain.contains(corner))
            })
    }

    pub fn center_content_on_terrain(&mut self) -> bool {
        let (Some(terrain), Some((min, max))) = (&self.terrain, self.content_bounds()) else {
            return false;
        };

        if !self.content_fits_terrain() {
            return false;
        }

        let delta = Point::new(
            (terrain.min.x + terrain.max.x - min.x - max.x) / 2.0,
            (terrain.min.y + terrain.max.y - min.y - max.y) / 2.0,
        );

        for wall in &mut self.walls {
            wall.start = wall.start.translated(delta);

            wall.end = wall.end.translated(delta);
        }

        for fixture in &mut self.fixtures {
            fixture.center = fixture.center.translated(delta);
        }
        self.translate_drawings(delta);

        true
    }

    pub fn set_terrain(&mut self, first: Point, second: Point) -> Option<u64> {
        let min = Point::new(first.x.min(second.x), first.y.min(second.y));

        let max = Point::new(first.x.max(second.x), first.y.max(second.y));

        if max.x - min.x < 0.25 || max.y - min.y < 0.25 {
            return None;
        }

        let id = self
            .terrain
            .as_ref()
            .map(|terrain| terrain.id)
            .unwrap_or_else(|| self.id());

        self.terrain = Some(Terrain {
            id,
            min,
            max,
            vertices: Vec::new(),
        });
        self.lots.clear();

        Some(id)
    }

    pub fn resize_terrain(&mut self, width: f64, height: f64) -> bool {
        if !width.is_finite() || !height.is_finite() || width < 0.25 || height < 0.25 {
            return false;
        }

        let Some(terrain) = &mut self.terrain else {
            return false;
        };

        if terrain.vertices.len() >= 3 {
            let old_width = terrain.width();
            let old_height = terrain.height();
            for point in &mut terrain.vertices {
                point.x = terrain.min.x + (point.x - terrain.min.x) * width / old_width;
                point.y = terrain.min.y + (point.y - terrain.min.y) * height / old_height;
                *point = point.rounded();
            }
        }
        terrain.max = Point::new(terrain.min.x + width, terrain.min.y + height);
        self.lots.clear();

        true
    }

    pub fn move_terrain(&mut self, id: u64, delta: Point) {
        if let Some(terrain) = &mut self.terrain
            && terrain.id == id
        {
            terrain.min = terrain.min.translated(delta);

            terrain.max = terrain.max.translated(delta);

            for point in &mut terrain.vertices {
                *point = point.translated(delta);
            }

            for lot in &mut self.lots {
                for point in &mut lot.vertices {
                    *point = point.translated(delta);
                }
            }

            for wall in &mut self.walls {
                wall.start = wall.start.translated(delta);

                wall.end = wall.end.translated(delta);
            }

            for fixture in &mut self.fixtures {
                fixture.center = fixture.center.translated(delta);
            }
            self.translate_drawings(delta);
        }
    }

    /// Builds wall `id` with `material`.
    pub fn set_wall_masonry(&mut self, id: u64, material: &Masonry) -> bool {
        let Some(wall) = self.walls.iter_mut().find(|wall| wall.id == id) else {
            return false;
        };
        wall.masonry = Some(material.clone());
        true
    }

    /// Builds every wall with `material`.
    pub fn set_all_walls_masonry(&mut self, material: &Masonry) {
        for wall in &mut self.walls {
            wall.masonry = Some(material.clone());
        }
    }

    /// Wall face area (lengths × each wall's height, less door and window
    /// areas) and the blocks it takes, each wall with its own material.
    pub fn masonry_estimate(&self) -> (f64, f64) {
        let mut area = 0.0;
        let mut blocks = 0.0;
        for wall in &self.walls {
            let material = wall.masonry.as_ref().unwrap_or(&self.masonry);
            let face = self.wall_net_area(wall);
            area += face;
            blocks += face * material.blocks_per_square_metre();
        }
        (area, blocks)
    }

    /// Whether `fixture` lies inside the terrain (or there is none), tested
    /// with its exact oriented corners (OBB) instead of an inflated AABB.
    pub(crate) fn fixture_fits(&self, fixture: &Fixture) -> bool {
        self.terrain.as_ref().is_none_or(|terrain| {
            fixture
                .corners()
                .into_iter()
                .all(|corner| terrain.contains(corner))
        })
    }

    /// Places a fixture centred at `center` without checking collisions against
    /// walls or other fixtures. Test-only: diagnostic tests build overlapping
    /// layouts on purpose, while the editor and the MCP always check.
    #[cfg(test)]
    pub fn add_fixture_unchecked(
        &mut self,
        kind: FixtureKind,
        center: Point,
        width: f64,
        depth: f64,
        quarter_turns: u8,
    ) -> Option<u64> {
        if !fixtures::valid_size(kind, width, depth)
            || !center.x.is_finite()
            || !center.y.is_finite()
        {
            return None;
        }
        let fixture = Fixture {
            id: 0,
            kind,
            center,
            width,
            depth,
            quarter_turns: quarter_turns % 4,
            angle_rad: 0.0,
            electrical: kind.default_electrical(),
            structural_load_kn: kind.default_structural_load_kn(),
            pile: (kind == FixtureKind::PileCap).then(fixtures::PileCapSpec::default),
        };
        if !self.fixture_fits(&fixture) {
            return None;
        }
        let id = self.id();
        self.fixtures.push(Fixture { id, ..fixture });
        Some(id)
    }

    /// Places a fixture centred at `center` with optional free rotation
    /// `angle_rad`, rejecting placements outside the terrain or colliding with
    /// existing walls, openings or incompatible fixtures.
    pub fn add_fixture_checked(
        &mut self,
        kind: FixtureKind,
        center: Point,
        width: f64,
        depth: f64,
        quarter_turns: u8,
        angle_rad: f64,
    ) -> Result<u64, String> {
        if !fixtures::valid_size(kind, width, depth) {
            return Err(format!(
                "Largura e profundidade devem estar entre {:.2} e {:.2} m.",
                kind.min_size(),
                fixtures::MAX_SIZE
            )
            .decimal_commas());
        }
        if !center.x.is_finite() || !center.y.is_finite() || !angle_rad.is_finite() {
            return Err("Posição ou ângulo inválido.".to_owned());
        }
        let fixture = Fixture {
            id: 0,
            kind,
            center,
            width,
            depth,
            quarter_turns: quarter_turns % 4,
            angle_rad,
            electrical: kind.default_electrical(),
            structural_load_kn: kind.default_structural_load_kn(),
            pile: (kind == FixtureKind::PileCap).then(fixtures::PileCapSpec::default),
        };
        if !self.fixture_fits(&fixture) {
            return Err("O objeto precisa ficar dentro do terreno.".to_owned());
        }
        self.check_fixture_placement(&fixture, None)
            .map_err(|conflict| conflict.message)?;
        let id = self.id();
        self.fixtures.push(Fixture { id, ..fixture });
        Ok(id)
    }

    /// Places a fixture centred at `center`; it must fit in the terrain and
    /// must not collide with existing walls, openings or incompatible fixtures.
    pub fn add_fixture(
        &mut self,
        kind: FixtureKind,
        center: Point,
        width: f64,
        depth: f64,
        quarter_turns: u8,
    ) -> Option<u64> {
        self.add_fixture_checked(kind, center, width, depth, quarter_turns, 0.0)
            .ok()
    }

    /// Updates bored-pile parameters (*diâmetro, profundidade, quantidade, arranque*)
    /// of a [`FixtureKind::PileCap`].
    pub fn set_pile_cap_spec(
        &mut self,
        id: u64,
        spec: fixtures::PileCapSpec,
    ) -> Result<(), String> {
        if !spec.valid() {
            return Err(
                "Parâmetros inválidos da broca: diâmetro 15–80 cm, profundidade 2–20 m, 1–4 brocas e arranque até a profundidade."
                    .to_owned(),
            );
        }
        let fixture = self
            .fixtures
            .iter_mut()
            .find(|f| f.id == id && f.kind == FixtureKind::PileCap)
            .ok_or_else(|| "Bloco sobre broca não encontrado.".to_owned())?;
        fixture.pile = Some(spec);
        Ok(())
    }

    /// Changes a fixture's position, size or rotation all at once; nothing
    /// changes when the result would not fit.
    pub fn update_fixture(
        &mut self,
        id: u64,
        center: Option<Point>,
        size: Option<(f64, f64)>,
        quarter_turns: Option<u8>,
    ) -> Result<(), String> {
        let index = self
            .fixtures
            .iter()
            .position(|fixture| fixture.id == id)
            .ok_or("Objeto não encontrado.")?;
        let mut updated = self.fixtures[index];
        if let Some(center) = center {
            updated.center = center;
        }
        if let Some((width, depth)) = size {
            if !fixtures::valid_size(updated.kind, width, depth) {
                return Err(format!(
                    "Largura e profundidade devem estar entre {:.2} e {:.2} m.",
                    updated.kind.min_size(),
                    fixtures::MAX_SIZE
                )
                .decimal_commas());
            }
            updated.width = width;
            updated.depth = depth;
        }
        if let Some(turns) = quarter_turns {
            updated.quarter_turns = turns % 4;
        }
        if !updated.center.x.is_finite() || !updated.center.y.is_finite() {
            return Err("Posição inválida.".to_owned());
        }
        if !self.fixture_fits(&updated) {
            return Err("O objeto precisa ficar dentro do terreno.".to_owned());
        }
        let current = self.fixtures[index];
        if let Err(conflict) = self.check_fixture_placement(&updated, Some(id)) {
            let allows_escape = self
                .check_fixture_placement(&current, Some(id))
                .is_err_and(|prev| conflict.penetration_m < prev.penetration_m - 1e-4);
            if !allows_escape {
                return Err(conflict.message);
            }
        }
        self.fixtures[index] = updated;
        Ok(())
    }

    /// Sets a fixture's orientation to `quarter_turns * 90° + angle_rad`,
    /// rejecting states that leave the terrain or collide with walls/objects.
    pub fn set_fixture_angle(
        &mut self,
        id: u64,
        quarter_turns: u8,
        angle_rad: f64,
    ) -> Result<(), String> {
        if !angle_rad.is_finite() {
            return Err("Ângulo inválido.".to_owned());
        }
        let index = self
            .fixtures
            .iter()
            .position(|fixture| fixture.id == id)
            .ok_or("Objeto não encontrado.")?;
        let current = self.fixtures[index];
        let mut updated = current;
        updated.quarter_turns = quarter_turns % 4;
        updated.angle_rad = angle_rad;
        if !self.fixture_fits(&updated) {
            return Err("Girado, o objeto sairia do terreno.".to_owned());
        }
        if let Err(conflict) = self.check_fixture_placement(&updated, Some(id)) {
            let allows_escape = self
                .check_fixture_placement(&current, Some(id))
                .is_err_and(|prev| conflict.penetration_m < prev.penetration_m - 1e-4);
            if !allows_escape {
                return Err(conflict.message);
            }
        }
        self.fixtures[index] = updated;
        Ok(())
    }

    /// Moves a fixture, stopping at the terrain's edge and smoothly sliding
    /// along walls, openings and other fixtures without penetrating them.
    /// Test-only shorthand that drops the error; the app uses
    /// [`Self::move_fixture_checked`] so a refusal reaches the user.
    #[cfg(test)]
    pub fn move_fixture(&mut self, id: u64, delta: Point) {
        let _ = self.move_fixture_checked(id, delta);
    }

    /// Moves a fixture with collision prevention & smooth tangential sliding;
    /// returns `Err` when the fixture is completely blocked in that direction.
    pub fn move_fixture_checked(&mut self, id: u64, delta: Point) -> Result<(), String> {
        let Some(index) = self.fixtures.iter().position(|fixture| fixture.id == id) else {
            return Err("Objeto não encontrado.".to_owned());
        };
        if !delta.is_finite() {
            return Err("Deslocamento inválido.".to_owned());
        }
        let Some(safe_delta) = self.slide_fixture_delta(id, delta) else {
            // Standing still is not a failure (a drag frame without motion).
            if delta.length() <= 1e-9 {
                return Ok(());
            }
            let mut probe = self.fixtures[index];
            probe.center = probe.center.translated(delta);
            if !self.fixture_fits(&probe) {
                return Err("O objeto precisa ficar dentro do terreno.".to_owned());
            }
            if let Err(conflict) = self.check_fixture_placement(&probe, Some(id)) {
                return Err(conflict.message);
            }
            // The destination is free but a wall or object lies on the way:
            // nothing moved, and saying so keeps callers (the MCP among them)
            // from reporting a move that never happened.
            return Err("Há uma parede ou objeto no caminho; o objeto não foi movido.".to_owned());
        };
        self.fixtures[index].center = self.fixtures[index].center.translated(safe_delta);
        Ok(())
    }

    /// Turns a fixture a quarter turn clockwise about its centre.
    pub fn rotate_fixture(&mut self, id: u64) -> Result<(), String> {
        let turns = self
            .fixtures
            .iter()
            .find(|fixture| fixture.id == id)
            .map(|fixture| fixture.quarter_turns + 1)
            .ok_or("Objeto não encontrado.")?;
        self.update_fixture(id, None, None, Some(turns))
            .map_err(|err| {
                if err.contains("terreno") {
                    "Girado, o objeto sairia do terreno.".to_owned()
                } else {
                    err
                }
            })
    }

    pub fn delete_fixture(&mut self, id: u64) -> bool {
        let before = self.fixtures.len();
        self.fixtures.retain(|fixture| fixture.id != id);
        self.conduits
            .retain(|conduit| conduit.from != id && conduit.to != id);
        self.structure.steel_members.remove(&id);
        let dropped_beams: Vec<u64> = self
            .structure
            .beams
            .iter()
            .filter(|beam| beam.from == id || beam.to == id)
            .map(|beam| beam.id)
            .collect();
        for bid in dropped_beams {
            self.structure.steel_members.remove(&bid);
        }
        self.structure
            .beams
            .retain(|beam| beam.from != id && beam.to != id);
        self.structure
            .balance_beams
            .retain(|beam| beam.column != id && beam.anchor != id);
        self.fixtures.len() < before
    }

    pub fn fixture_at_in_discipline(
        &self,
        point: Point,
        discipline: super::discipline::Discipline,
    ) -> Option<u64> {
        // The last placed is drawn on top, so it is picked first.
        if self.fixtures.len() >= 16 {
            let spatial = self.cached_spatial_index();
            let candidates = spatial.fixture_candidates_near(point, 0.05);
            return candidates
                .into_iter()
                .rev()
                .filter_map(|i| self.fixtures.get(i))
                .find(|fixture| discipline.allows_fixture(fixture.kind) && fixture.contains(point))
                .map(|fixture| fixture.id);
        }
        self.fixtures
            .iter()
            .rev()
            .find(|fixture| discipline.allows_fixture(fixture.kind) && fixture.contains(point))
            .map(|fixture| fixture.id)
    }

    pub fn delete_terrain(&mut self, id: u64) -> bool {
        if self
            .terrain
            .as_ref()
            .is_some_and(|terrain| terrain.id == id)
        {
            self.terrain = None;
            self.lots.clear();

            true
        } else {
            false
        }
    }

    /// Takes new ids from `base` on: in a LAN session each peer gets a range
    /// of its own, so elements made at the same time never share an id.
    pub fn reserve_ids_from(&mut self, base: u64) {
        self.next_id = self.next_id.max(base);
    }

    pub(crate) fn id(&mut self) -> u64 {
        // Imported counters may reach u64::MAX. Wrap safely and skip reserved
        // identities rather than panicking or assigning an existing GUID again.
        self.next_id = self.next_id.max(1);
        while self.guids.elements.contains_key(&self.next_id) {
            self.next_id = self.next_id.wrapping_add(1).max(1);
        }
        let id = self.next_id;

        self.next_id = self.next_id.wrapping_add(1).max(1);

        self.guids.register_new_element(id);

        id
    }

    #[cfg(test)]
    pub(crate) fn set_next_id(&mut self, next_id: u64) {
        self.next_id = next_id;
    }

    fn deterministic_guid_seed(&self) -> u64 {
        let counts = format!(
            "v{}:n{}:w{}:r{}:o{}:f{}",
            self.version,
            self.next_id,
            self.walls.len(),
            self.rooms.len(),
            self.openings.len(),
            self.fixtures.len()
        );
        super::guid::fnv1a_seed(&[b"trazo-project", self.name.as_bytes(), counts.as_bytes()])
    }

    /// Returns the project's stable [`super::guid::Guid`], falling back to a
    /// deterministic GUID if the project has not been persisted or populated yet.
    pub fn project_guid(&self) -> super::guid::Guid {
        if !self.guids.project.is_nil() {
            return self.guids.project;
        }
        super::guid::Guid::seeded(self.deterministic_guid_seed(), 0)
    }

    /// Returns the stable [`super::guid::Guid`] of element `id`, if registered.
    pub fn guid_of(&self, id: u64) -> Option<super::guid::Guid> {
        self.guids.element_guid(id)
    }

    /// Returns the 22-character buildingSMART IFC `GlobalId` of element `id`.
    #[allow(dead_code)]
    pub fn ifc_global_id_of(&self, id: u64) -> Option<String> {
        self.guid_of(id).map(super::guid::Guid::to_ifc_global_id)
    }

    /// Finds the numeric element `id` owning `guid`, if any.
    #[allow(dead_code)]
    pub fn id_by_guid(&self, guid: super::guid::Guid) -> Option<u64> {
        self.guids.find_element_id(guid)
    }

    /// Resolves either a numeric id string or a UUID / 22-char IFC `GlobalId`.
    pub fn resolve_element_ref(&self, raw: &str) -> Option<u64> {
        self.guids.resolve_element_ref(raw)
    }

    /// Ensures the project itself and every live or inactive-floor entity,
    /// layer, view, sheet and resource has a stable, non-nil [`super::guid::Guid`].
    ///
    /// Already-assigned GUIDs are preserved untouched; missing ones (e.g. when
    /// opening legacy files) are populated deterministically without warnings.
    pub fn ensure_all_guids(&mut self) {
        let seed = if !self.guids.project.is_nil() {
            let raw = self.guids.project.as_u128();
            (raw as u64) ^ ((raw >> 64) as u64)
        } else {
            let s = self.deterministic_guid_seed();
            self.guids.project = super::guid::Guid::seeded(s, 0);
            s
        };

        for w in &self.walls {
            self.guids.ensure_element(w.id, seed);
        }
        for r in &self.rooms {
            self.guids.ensure_element(r.id, seed);
        }
        for o in &self.openings {
            self.guids.ensure_element(o.id, seed);
        }
        if let Some(t) = &self.terrain {
            self.guids.ensure_element(t.id, seed);
        }
        for l in &self.lots {
            self.guids.ensure_element(l.id, seed);
        }
        for f in &self.fixtures {
            self.guids.ensure_element(f.id, seed);
        }
        for d in &self.drawings {
            self.guids.ensure_element(d.id, seed);
        }
        for g in &self.groups {
            self.guids.ensure_element(g.id, seed);
        }
        for c in &self.constraints {
            self.guids.ensure_element(c.id, seed);
        }
        for dim in &self.dimensions {
            self.guids.ensure_element(dim.id, seed);
        }
        for n in &self.notes {
            self.guids.ensure_element(n.id, seed);
        }
        for m in &self.markups {
            self.guids.ensure_element(m.id, seed);
        }
        for circ in &self.circulations {
            self.guids.ensure_element(circ.id, seed);
        }
        for cond in &self.conduits {
            self.guids.ensure_element(cond.id, seed);
        }
        for run in &self.runs {
            self.guids.ensure_element(run.id, seed);
        }
        for fi in &self.family_instances {
            self.guids.ensure_element(fi.id, seed);
        }
        for b in &self.structure.beams {
            self.guids.ensure_element(b.id, seed);
        }
        for s in &self.structure.slabs {
            self.guids.ensure_element(s.id, seed);
        }
        for bb in &self.structure.balance_beams {
            self.guids.ensure_element(bb.id, seed);
        }
        for wf in &self.structure.wall_foundations {
            self.guids.ensure_element(wf.id, seed);
        }
        for roof in &self.structure.roofs {
            self.guids.ensure_element(roof.id, seed);
        }
        for cant in &self.structure.cantilevers {
            self.guids.ensure_element(cant.id(), seed);
        }

        // Inactive multi-storey floor contents + floor levels themselves.
        for floor in &self.floors.levels {
            self.guids.ensure_element(floor.id, seed);
            for w in &floor.data.walls {
                self.guids.ensure_element(w.id, seed);
            }
            for r in &floor.data.rooms {
                self.guids.ensure_element(r.id, seed);
            }
            for o in &floor.data.openings {
                self.guids.ensure_element(o.id, seed);
            }
            for f in &floor.data.fixtures {
                self.guids.ensure_element(f.id, seed);
            }
            for d in &floor.data.drawings {
                self.guids.ensure_element(d.id, seed);
            }
            for dim in &floor.data.dimensions {
                self.guids.ensure_element(dim.id, seed);
            }
            for n in &floor.data.notes {
                self.guids.ensure_element(n.id, seed);
            }
            for m in &floor.data.markups {
                self.guids.ensure_element(m.id, seed);
            }
            for circ in &floor.data.circulations {
                self.guids.ensure_element(circ.id, seed);
            }
            for cond in &floor.data.conduits {
                self.guids.ensure_element(cond.id, seed);
            }
            for run in &floor.data.runs {
                self.guids.ensure_element(run.id, seed);
            }
            for fi in &floor.data.family_instances {
                self.guids.ensure_element(fi.id, seed);
            }
            for b in &floor.data.beams {
                self.guids.ensure_element(b.id, seed);
            }
            for bb in &floor.data.balance_beams {
                self.guids.ensure_element(bb.id, seed);
            }
            for wf in &floor.data.wall_foundations {
                self.guids.ensure_element(wf.id, seed);
            }
            for roof in &floor.data.roofs {
                self.guids.ensure_element(roof.id, seed);
            }
            for s in &floor.data.slabs {
                self.guids.ensure_element(s.id, seed);
            }
        }

        // Secondary namespaces (layers, views, sheets, library/blocks/references/materials).
        for layer in &self.layers {
            self.guids.ensure_layer(layer.id, seed);
        }
        for sec in &self.views.sections {
            self.guids.ensure_view(format!("sec:{}", sec.id), seed);
        }
        for elv in &self.views.elevations {
            self.guids.ensure_view(format!("elv:{}", elv.id), seed);
        }
        for det in &self.views.details {
            self.guids.ensure_view(format!("det:{}", det.id), seed);
        }
        for sheet in &self.sheet_set.sheets {
            self.guids.ensure_sheet(sheet.id, seed);
        }
        for item in &self.library {
            self.guids.ensure_resource(format!("lib:{}", item.id), seed);
        }
        for blk in &self.blocks {
            self.guids.ensure_resource(format!("blk:{}", blk.id), seed);
        }
        for ins in &self.block_instances {
            self.guids.ensure_resource(format!("ins:{}", ins.id), seed);
        }
        for und in &self.underlays {
            self.guids.ensure_resource(format!("und:{}", und.id), seed);
        }
        for xref in &self.xrefs {
            self.guids.ensure_resource(format!("xrf:{}", xref.id), seed);
        }
        self.guids
            .ensure_resource(format!("mat:{}", self.masonry.name), seed);
    }

    pub fn add_wall(&mut self, start: Point, end: Point) -> Option<u64> {
        if start.distance(end) < 0.24 {
            return None;
        }

        if !self.point_inside_buildable_limit(start)
            || !self.point_inside_buildable_limit(end)
            || !self.point_inside_buildable_limit(start.lerp(end, 0.5))
        {
            return None;
        }

        let id = self.id();

        self.walls.push(Wall {
            id,
            start,
            end,
            masonry: Some(self.masonry.clone()),
            assembly: None,
            role: Default::default(),
            layer_id: self.active_layer_id,
            height_m: None,
            height_end_m: None,
            shape: Default::default(),
            framing: None,
        });

        Some(id)
    }

    /// Stretches of `start`-`end` (as distances from `start`) not already
    /// covered by a straight wall running on the same line.
    fn uncovered_stretches(&self, start: Point, end: Point) -> Vec<(f64, f64)> {
        let len = start.distance(end);
        let mut covered: Vec<(f64, f64)> = self
            .walls
            .iter()
            .filter(|wall| !wall.is_arc())
            .filter_map(|wall| is_collinear_and_overlapping(start, end, wall.start, wall.end))
            .map(|(from, to)| (from.max(0.0), to.min(len)))
            .filter(|(from, to)| to > from)
            .collect();
        covered.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut stretches = Vec::new();
        let mut cursor = 0.0;
        for (from, to) in covered {
            if from > cursor + 0.05 {
                stretches.push((cursor, from));
            }
            cursor = f64::max(cursor, to);
        }
        if cursor < len - 0.05 {
            stretches.push((cursor, len));
        }
        stretches
    }

    /// Whether straight walls already run along the whole of `start`-`end`,
    /// so drawing a wall there would only double them.
    pub fn segment_already_walled(&self, start: Point, end: Point) -> bool {
        start.distance(end) >= 0.24 && self.uncovered_stretches(start, end).is_empty()
    }

    /// Like [`Self::add_wall_connected`], returning a descriptive error when
    /// the wall would overlap/invade an existing wall, cut through an opening,
    /// collide with a floor fixture, or leave the buildable limit.
    pub fn add_wall_connected_checked(&mut self, start: Point, end: Point) -> Result<u64, String> {
        let len = start.distance(end);
        if len < 0.24 {
            return Err(
                "A parede deve caber dentro do terreno e ter pelo menos 0,25 m.".to_owned(),
            );
        }
        let stretches = self.uncovered_stretches(start, end);
        if stretches.is_empty() {
            return Err("Já existe parede em todo esse trecho; nada foi duplicado.".to_owned());
        }
        let thickness = self.masonry.thickness();
        let dir = end.minus(start).scaled(1.0 / len);
        let at = |d: f64| start.translated(dir.scaled(d)).rounded();
        let pieces: Vec<(Point, Point)> =
            if stretches.len() == 1 && stretches[0].0 < 0.05 && stretches[0].1 > len - 0.05 {
                vec![(start, end)]
            } else {
                stretches
                    .into_iter()
                    .map(|(from, to)| {
                        let piece_start = if from < 0.05 { start } else { at(from) };
                        let piece_end = if to > len - 0.05 { end } else { at(to) };
                        (piece_start, piece_end)
                    })
                    .filter(|(a, b)| a.distance(*b) >= 0.24)
                    .collect()
            };
        if pieces.is_empty() {
            return Err("Já existe parede em todo esse trecho; nada foi duplicado.".to_owned());
        }
        for &(piece_start, piece_end) in &pieces {
            if !self.point_inside_buildable_limit(piece_start)
                || !self.point_inside_buildable_limit(piece_end)
                || !self.point_inside_buildable_limit(piece_start.lerp(piece_end, 0.5))
            {
                return Err(
                    "A parede deve caber dentro do terreno e ter pelo menos 0,25 m.".to_owned(),
                );
            }
            self.check_wall_placement(
                piece_start,
                piece_end,
                thickness,
                &[],
                &[],
                super::collision::WallJoining::Drawn,
            )
            .map_err(|conflict| conflict.message)?;
        }
        let mut first = None;
        for (piece_start, piece_end) in pieces {
            if let Some(id) = self.add_wall_piece_connected(piece_start, piece_end) {
                first.get_or_insert(id);
            }
        }
        first.ok_or_else(|| {
            "A parede deve caber dentro do terreno e ter pelo menos 0,25 m.".to_owned()
        })
    }

    /// Adds a wall from `start` to `end` and automatically splits existing
    /// straight walls at T-junctions and X-crossings (when safe with respect to
    /// existing openings), so enclosed rooms and shared-wall topology update
    /// seamlessly as the user sketches. Where a straight wall already runs on
    /// the same line only the missing stretches are built, so walls are never
    /// doubled; returns the first new wall, or `None` when nothing was missing
    /// or a collision would occur. Test-only shorthand: the app uses
    /// [`Self::add_wall_connected_checked`] so the reason reaches the user.
    #[cfg(test)]
    pub fn add_wall_connected(&mut self, start: Point, end: Point) -> Option<u64> {
        self.add_wall_connected_checked(start, end).ok()
    }

    fn add_wall_piece_connected(&mut self, start: Point, end: Point) -> Option<u64> {
        let new_id = self.add_wall(start, end)?;

        // 1. T-junctions: split any existing straight wall whose interior holds `start` or `end`.
        let existing_ids: Vec<u64> = self
            .walls
            .iter()
            .filter(|w| w.id != new_id && !w.is_arc())
            .map(|w| w.id)
            .collect();
        for host_id in existing_ids {
            for &tip in &[start, end] {
                let Some(host) = self.walls.iter().find(|w| w.id == host_id) else {
                    continue;
                };
                if host.start.near(tip, JOIN_TOLERANCE) || host.end.near(tip, JOIN_TOLERANCE) {
                    continue;
                }
                let (proj, t) =
                    super::geometry::nearest_point_on_segment(tip, host.start, host.end);
                if t > 0.0 && t < 1.0 && proj.distance(tip) <= JOIN_TOLERANCE {
                    let _ = self.split_wall_at(host_id, proj.rounded());
                }
            }
        }

        // 2. X-crossings: split both existing straight walls and the new wall at interior intersections.
        let mut new_wall_cuts: Vec<Point> = Vec::new();
        let candidate_ids: Vec<u64> = self
            .walls
            .iter()
            .filter(|w| w.id != new_id && !w.is_arc())
            .map(|w| w.id)
            .collect();
        for host_id in candidate_ids {
            let Some(host) = self.walls.iter().find(|w| w.id == host_id) else {
                continue;
            };
            let Some((ix, t, u)) =
                super::geometry::line_intersection(start, end, host.start, host.end)
            else {
                continue;
            };
            if t <= 0.0 || t >= 1.0 || u <= 0.0 || u >= 1.0 {
                continue;
            }
            if ix.near(start, 0.15)
                || ix.near(end, 0.15)
                || ix.near(host.start, 0.15)
                || ix.near(host.end, 0.15)
            {
                continue;
            }
            let ix_r = ix.rounded();
            if self.split_wall_at(host_id, ix_r).is_some() {
                new_wall_cuts.push(ix_r);
            }
        }
        if !new_wall_cuts.is_empty() {
            new_wall_cuts.sort_by(|a, b| start.distance(*a).total_cmp(&start.distance(*b)));
            let mut active_id = new_id;
            for cut in new_wall_cuts {
                if let Some(next_id) = self.split_wall_at(active_id, cut) {
                    active_id = next_id;
                }
            }
        }

        Some(new_id)
    }

    pub fn split_wall_at(&mut self, wall_id: u64, split_point: Point) -> Option<u64> {
        let wall_idx = self.walls.iter().position(|w| w.id == wall_id)?;
        // Arc walls (T-22) are not cut into straight pieces.
        if self.walls[wall_idx].is_arc() {
            return None;
        }

        let old_start = self.walls[wall_idx].start;
        let old_end = self.walls[wall_idx].end;
        let total_len = old_start.distance(old_end);
        let split_dist = old_start.distance(split_point);

        if split_dist < 0.15 || (total_len - split_dist) < 0.15 {
            return None;
        }

        // Verify that the split point does not cut through any opening on this wall
        for opening in &self.openings {
            if opening.wall_id == wall_id {
                let center_dist = opening.t * total_len;
                let half_w = opening.width() / 2.0;
                let op_start = center_dist - half_w;
                let op_end = center_dist + half_w;
                // If split point falls within the opening's footprint (with 0.04m safety margin), reject split!
                if split_dist > (op_start - 0.04) && split_dist < (op_end + 0.04) {
                    return None;
                }
            }
        }

        // A sloped top stays continuous across the cut (#145).
        let t = (split_dist / total_len).clamp(0.0, 1.0);
        let storey = self.wall_height;
        let first = self.walls[wall_idx].piece_heights(storey, 0.0, t);
        let second = self.walls[wall_idx].piece_heights(storey, t, 1.0);
        self.walls[wall_idx].end = split_point;
        (
            self.walls[wall_idx].height_m,
            self.walls[wall_idx].height_end_m,
        ) = first;

        // Each piece keeps its own stretch of the profile; the cut ends join.
        let whole = self.walls[wall_idx].shape.clone();
        self.walls[wall_idx].shape = whole.piece(0.0, split_dist, total_len);
        let shape = whole.piece(split_dist, total_len, total_len);

        let new_id = self.id();
        let built_with = self.walls[wall_idx].masonry.clone();
        let assembly = self.walls[wall_idx].assembly.clone();
        let role = self.walls[wall_idx].role;
        let layer_id = self.walls[wall_idx].layer_id;
        let framing = self.walls[wall_idx].framing.clone();

        self.walls.push(Wall {
            id: new_id,
            start: split_point,
            end: old_end,
            masonry: built_with,
            assembly,
            role,
            layer_id,
            height_m: second.0,
            height_end_m: second.1,
            shape,
            framing,
        });

        for room in &mut self.rooms {
            if let Some(pos) = room.wall_ids.iter().position(|&id| id == wall_id) {
                room.wall_ids.insert(pos + 1, new_id);
            }
        }

        let seg2_len = total_len - split_dist;
        for opening in &mut self.openings {
            if opening.wall_id == wall_id {
                let center_dist = opening.t * total_len;
                if center_dist >= split_dist {
                    // Belongs to the second segment
                    opening.wall_id = new_id;
                    let rel_center = center_dist - split_dist;
                    let margin_t = (opening.width() / 2.0 + 0.04) / seg2_len;
                    opening.t = (rel_center / seg2_len).clamp(margin_t, 1.0 - margin_t);
                } else {
                    // Belongs to the first segment
                    let margin_t = (opening.width() / 2.0 + 0.04) / split_dist;
                    opening.t = (center_dist / split_dist).clamp(margin_t, 1.0 - margin_t);
                }
            }
        }

        Some(new_id)
    }

    fn find_or_create_edge_walls(&mut self, start: Point, end: Point) -> Option<Vec<u64>> {
        let len = start.distance(end);

        if len < 0.24 {
            return None;
        }

        let mut split_occurred = true;

        while split_occurred {
            split_occurred = false;

            for i in 0..self.walls.len() {
                let wall = &self.walls[i];

                let wall_id = wall.id;

                let (w_start, w_end) = (wall.start, wall.end);

                if let Some((w_min, w_max)) =
                    is_collinear_and_overlapping(start, end, w_start, w_end)
                {
                    if w_min < -0.05 && w_max > 0.05 && self.split_wall_at(wall_id, start).is_some()
                    {
                        split_occurred = true;

                        break;
                    }

                    if w_min < len - 0.05
                        && w_max > len + 0.05
                        && self.split_wall_at(wall_id, end).is_some()
                    {
                        split_occurred = true;

                        break;
                    }
                }
            }
        }

        let dir = end.minus(start).scaled(1.0 / len);

        let mut sub_walls: Vec<(f64, f64, u64)> = Vec::new();

        for wall in &self.walls {
            if let Some((w_min, w_max)) =
                is_collinear_and_overlapping(start, end, wall.start, wall.end)
                && w_min >= -0.05
                && w_max <= len + 0.05
            {
                sub_walls.push((w_min.max(0.0), w_max.min(len), wall.id));
            }
        }

        sub_walls.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut result_ids = Vec::new();

        let mut cursor = 0.0;

        for (w_start_t, w_end_t, wall_id) in sub_walls {
            if w_start_t > cursor + 0.05 {
                let gap_p1 = Point::new(start.x + cursor * dir.x, start.y + cursor * dir.y);

                let gap_p2 = Point::new(start.x + w_start_t * dir.x, start.y + w_start_t * dir.y);

                if let Some(new_id) = self.add_wall(gap_p1, gap_p2) {
                    result_ids.push(new_id);
                }
            }

            if !result_ids.contains(&wall_id) {
                result_ids.push(wall_id);
            }

            cursor = cursor.max(w_end_t);
        }

        if cursor < len - 0.05 {
            let gap_p1 = Point::new(start.x + cursor * dir.x, start.y + cursor * dir.y);

            let gap_p2 = end;

            if let Some(new_id) = self.add_wall(gap_p1, gap_p2) {
                result_ids.push(new_id);
            }
        }

        if result_ids.is_empty() {
            let id = self.add_wall(start, end)?;

            result_ids.push(id);
        }

        Some(result_ids)
    }

    pub fn deduplicate_walls(&mut self) {
        let mut i = 0;

        while i < self.walls.len() {
            let mut j = i + 1;

            while j < self.walls.len() {
                let w1 = &self.walls[i];

                let w2 = &self.walls[j];

                let same_dir = w1.start.distance(w2.start) < 0.02 && w1.end.distance(w2.end) < 0.02;
                let opposite_dir =
                    w1.start.distance(w2.end) < 0.02 && w1.end.distance(w2.start) < 0.02;
                let duplicate = same_dir || opposite_dir;

                if duplicate {
                    let keep_id = w1.id;
                    let remove_id = w2.id;

                    for room in &mut self.rooms {
                        for wid in &mut room.wall_ids {
                            if *wid == remove_id {
                                *wid = keep_id;
                            }
                        }
                    }

                    for opening in &mut self.openings {
                        if opening.wall_id == remove_id {
                            opening.wall_id = keep_id;
                            if opposite_dir {
                                opening.t = (1.0 - opening.t).clamp(0.01, 0.99);
                            }
                        }
                    }

                    // Remove overlapping or exact duplicate openings on keep_id
                    let mut op_idx = 0;
                    while op_idx < self.openings.len() {
                        if self.openings[op_idx].wall_id == keep_id {
                            let op1_kind = self.openings[op_idx].kind;
                            let op1_t = self.openings[op_idx].t;
                            let is_dup = self.openings.iter().enumerate().any(|(k, op2)| {
                                k != op_idx
                                    && op2.wall_id == keep_id
                                    && op2.kind == op1_kind
                                    && (op2.t - op1_t).abs() < 0.04
                            });
                            if is_dup {
                                self.openings.remove(op_idx);
                                continue;
                            }
                        }
                        op_idx += 1;
                    }

                    self.walls.remove(j);
                } else {
                    j += 1;
                }
            }

            i += 1;
        }
    }

    pub fn validate_and_repair(&mut self) -> Result<Vec<String>, String> {
        for markup in self
            .markups
            .iter()
            .chain(self.floors.levels.iter().flat_map(|f| &f.data.markups))
        {
            markup.validate()?;
        }
        let mut warnings = Vec::new();

        // 1. Validate coordinates
        if self
            .walls
            .iter()
            .any(|wall| !wall.start.is_finite() || !wall.end.is_finite())
        {
            return Err("O projeto contém coordenadas inválidas em paredes.".to_owned());
        }
        self.normalize_precision();
        self.ensure_default_layers();

        let mut discard_terrain = false;
        if let Some(terrain) = &mut self.terrain {
            if !terrain.min.is_finite() || !terrain.max.is_finite() {
                return Err("O projeto contém coordenadas inválidas no terreno.".to_owned());
            }
            if terrain.min.x >= terrain.max.x || terrain.min.y >= terrain.max.y {
                let x0 = terrain.min.x.min(terrain.max.x);
                let x1 = terrain.min.x.max(terrain.max.x);
                let y0 = terrain.min.y.min(terrain.max.y);
                let y1 = terrain.min.y.max(terrain.max.y);
                if (x1 - x0) < 0.25 || (y1 - y0) < 0.25 {
                    warnings
                        .push("Terreno com medidas nulas ou inválidas foi removido.".to_owned());
                    discard_terrain = true;
                } else {
                    terrain.min = Point::new(x0, y0);
                    terrain.max = Point::new(x1, y1);
                    warnings.push("Limites do terreno foram normalizados.".to_owned());
                }
            }
            if !discard_terrain
                && terrain.vertices.len() >= 3
                && (!super::geometry::polygon_is_simple(&terrain.vertices)
                    || terrain.vertices.iter().any(|point| !point.is_finite()))
            {
                terrain.vertices.clear();
                self.lots.clear();
                warnings.push(
                    "Divisa irregular inválida foi substituída pelos limites retangulares."
                        .to_owned(),
                );
            }
        }
        if discard_terrain {
            self.terrain = None;
            self.lots.clear();
        }
        if self.setbacks.validate().is_err() {
            self.setbacks = super::setbacks::Setbacks::default();
            warnings.push("Recuos inválidos foram restaurados para zero.".to_owned());
        }

        // 2. Referential integrity
        let existing_walls: std::collections::HashSet<u64> =
            self.walls.iter().map(|w| w.id).collect();

        let orig_openings = self.openings.len();
        self.openings
            .retain(|op| existing_walls.contains(&op.wall_id) && op.t.is_finite());
        if self.openings.len() < orig_openings {
            warnings.push(format!(
                "{} aberturas com paredes inexistentes foram removidas.",
                orig_openings - self.openings.len()
            ));
        }

        for op in &mut self.openings {
            op.t = op.t.clamp(0.01, 0.99);
            if let Some(w) = op.width
                && (!w.is_finite() || w <= 0.0)
            {
                op.width = None;
            }
        }

        let orig_rooms = self.rooms.len();
        self.rooms.retain_mut(|room| {
            room.wall_ids.retain(|id| existing_walls.contains(id));
            room.wall_ids.len() >= 3
        });
        if self.rooms.len() < orig_rooms {
            warnings.push(format!(
                "{} cômodos com paredes ausentes foram removidos.",
                orig_rooms - self.rooms.len()
            ));
        }

        // 3. Ensure next_id validity
        let mut max_id = 0u64;
        for w in &self.walls {
            max_id = max_id.max(w.id);
        }
        for r in &self.rooms {
            max_id = max_id.max(r.id);
        }
        for o in &self.openings {
            max_id = max_id.max(o.id);
        }
        if let Some(t) = &self.terrain {
            max_id = max_id.max(t.id);
        }
        self.lots.retain(|lot| {
            lot.vertices.len() >= 3
                && lot.vertices.iter().all(|point| point.is_finite())
                && super::geometry::polygon_is_simple(&lot.vertices)
                && super::geometry::polygon_area(&lot.vertices) >= 0.25
        });
        for lot in &self.lots {
            max_id = max_id.max(lot.id);
        }
        let orig_fixtures = self.fixtures.len();
        self.fixtures.retain(|fixture| {
            fixture.center.x.is_finite()
                && fixture.center.y.is_finite()
                && fixtures::valid_size(fixture.kind, fixture.width, fixture.depth)
                && fixture
                    .structural_load_kn
                    .is_none_or(|load| load.is_finite() && (0.1..=2_000.0).contains(&load))
        });
        if self.fixtures.len() < orig_fixtures {
            warnings.push(format!(
                "{} objetos com medidas inválidas foram removidos.",
                orig_fixtures - self.fixtures.len()
            ));
        }
        for fixture in &mut self.fixtures {
            fixture.quarter_turns %= 4;
            if matches!(
                fixture.kind,
                FixtureKind::WaterTank | FixtureKind::HeavyEquipment
            ) && fixture.structural_load_kn.is_none()
            {
                fixture.structural_load_kn = fixture.kind.default_structural_load_kn();
            }
            max_id = max_id.max(fixture.id);
        }
        let (dropped, highest) = self.repair_drawings();
        if dropped > 0 {
            warnings.push(format!("{dropped} desenhos inválidos foram removidos."));
        }
        max_id = max_id.max(highest);
        for constraint in &self.constraints {
            max_id = max_id.max(constraint.id);
        }
        for group in &self.groups {
            max_id = max_id.max(group.id);
        }
        for conduit in &self.conduits {
            max_id = max_id.max(conduit.id);
        }
        let orig_runs = self.runs.len();
        self.runs.retain(|r| {
            r.start.is_finite()
                && r.end.is_finite()
                && r.offset_m.is_finite()
                && r.end_offset_m.is_none_or(f64::is_finite)
        });
        if self.runs.len() < orig_runs {
            warnings.push(format!(
                "{} trechos lineares com coordenadas inválidas foram removidos.",
                orig_runs - self.runs.len()
            ));
        }
        for run in &self.runs {
            max_id = max_id.max(run.id);
        }
        for fi in &self.family_instances {
            max_id = max_id.max(fi.id);
        }
        for beam in &self.structure.beams {
            max_id = max_id.max(beam.id);
        }
        for slab in &self.structure.slabs {
            max_id = max_id.max(slab.id);
        }
        macro_rules! include_ids {
            ($($items:expr),+ $(,)?) => {
                $(for item in $items {
                    max_id = max_id.max(item.id);
                })+
            };
        }
        include_ids!(
            &self.dimensions,
            &self.notes,
            &self.markups,
            &self.circulations,
            &self.structure.balance_beams,
            &self.structure.wall_foundations,
            &self.structure.roofs,
            // These take their ids from the same counter: a separator's id
            // sits in its rooms' `wall_ids`, so a new wall reusing it would
            // join those rooms.
            &self.room_separators,
            &self.shafts,
            &self.skeleton_roofs,
            &self.slab_falls,
            &self.shape_edits,
        );
        for cantilever in &self.structure.cantilevers {
            max_id = max_id.max(cantilever.id());
        }
        // Inactive floors still own their element IDs. Reusing one after loading
        // corrupts references when that floor is activated later.
        for floor in &self.floors.levels {
            max_id = max_id.max(floor.id);
            include_ids!(
                &floor.data.walls,
                &floor.data.rooms,
                &floor.data.openings,
                &floor.data.fixtures,
                &floor.data.drawings,
                &floor.data.dimensions,
                &floor.data.notes,
                &floor.data.markups,
                &floor.data.circulations,
                &floor.data.conduits,
                &floor.data.runs,
                &floor.data.family_instances,
                &floor.data.beams,
                &floor.data.slabs,
                &floor.data.balance_beams,
                &floor.data.wall_foundations,
                &floor.data.roofs,
                &floor.data.room_separators,
            );
        }
        if self.next_id <= max_id {
            self.next_id = max_id.checked_add(1).unwrap_or(1);
        }

        // 4. Deduplicate shared walls
        let orig_walls = self.walls.len();
        self.deduplicate_walls();
        if self.walls.len() < orig_walls {
            warnings.push(format!(
                "{} paredes duplicadas foram unificadas.",
                orig_walls - self.walls.len()
            ));
        }

        // 5. Groups, constraints and conduits only name elements that exist.
        let loose = self.prune_conduits() + self.prune_structure();
        if loose > 0 {
            warnings.push(format!(
                "{loose} eletrodutos ou vigas sem as duas pontas foram removidos."
            ));
        }
        let dissolved = self.prune_groups();
        if dissolved > 0 {
            warnings.push(format!(
                "{dissolved} grupos sem elementos suficientes foram desfeitos."
            ));
        }
        self.graphics.sanitize();
        self.prune_linework();
        self.prune_phasing();
        self.prune_parameters();
        self.prune_pinned();
        let dropped = self.prune_constraints();
        if dropped > 0 {
            warnings.push(format!(
                "{dropped} restrições sem os elementos que ligavam foram removidas."
            ));
        }
        let conflicting = self.repair_constraints();
        if conflicting > 0 {
            warnings.push(format!(
                "{conflicting} restrições impossíveis de manter foram removidas."
            ));
        }

        self.ensure_all_guids();
        Ok(warnings)
    }

    /// Keeps every stored length to the resolution of `geometry`, so files
    /// hold "3.47" rather than the noise of float arithmetic (or of the
    /// single-precision files of older versions).
    pub fn normalize_precision(&mut self) {
        for wall in &mut self.walls {
            wall.start = wall.start.rounded();
            wall.end = wall.end.rounded();
        }
        if let Some(terrain) = &mut self.terrain {
            terrain.min = terrain.min.rounded();
            terrain.max = terrain.max.rounded();
            for point in &mut terrain.vertices {
                *point = point.rounded();
            }
        }
        for lot in &mut self.lots {
            for point in &mut lot.vertices {
                *point = point.rounded();
            }
        }
        for opening in &mut self.openings {
            // Positions along a wall are fractions: a micro-unit is a
            // micrometre per metre of wall.
            opening.t = (opening.t * 1e6).round() / 1e6;
            opening.width = opening.width.map(round_to_resolution);
            opening.height = opening.height.map(round_to_resolution);
            opening.sill = opening.sill.map(round_to_resolution);
        }
        for fixture in &mut self.fixtures {
            fixture.center = fixture.center.rounded();
            fixture.width = round_to_resolution(fixture.width);
            fixture.depth = round_to_resolution(fixture.depth);
        }
        self.wall_height = round_to_resolution(self.wall_height);
        for drawing in &mut self.drawings {
            drawing
                .shape
                .for_each_point(|point| *point = point.rounded());
        }
    }

    pub fn add_room(
        &mut self,

        first: Point,

        second: Point,

        name: impl Into<String>,
    ) -> Option<u64> {
        let name = name.into().trim().to_owned();

        if name.is_empty() {
            return None;
        }

        let min = Point::new(first.x.min(second.x), first.y.min(second.y));

        let max = Point::new(first.x.max(second.x), first.y.max(second.y));

        if max.x - min.x < 0.5 || max.y - min.y < 0.5 {
            return None;
        }

        let corners = [min, Point::new(max.x, min.y), max, Point::new(min.x, max.y)];
        self.add_polygon_room(&corners, &name).ok()
    }

    pub fn room_polygon(&self, room: &Room) -> Option<Vec<Point>> {
        if let Some(frozen) = &room.frozen_outline {
            return Some(frozen.clone());
        }
        let mut segments: Vec<(Point, Point)> = self
            .walls
            .iter()
            .filter(|wall| room.wall_ids.contains(&wall.id))
            .map(|w| (w.start, w.end))
            .collect();
        // Separation lines bound rooms like walls of no thickness (T-25).
        segments.extend(
            self.room_separators
                .iter()
                .filter(|s| room.wall_ids.contains(&s.id))
                .map(|s| (s.start, s.end)),
        );

        if segments.len() < 3 {
            return None;
        }

        let mut polygon = Vec::with_capacity(segments.len());

        let first = segments.remove(0);

        polygon.push(first.0);

        let mut current_tip = first.1;

        while !segments.is_empty() {
            if let Some(pos) = segments
                .iter()
                .position(|s| s.0.distance(current_tip) < 0.05)
            {
                let matched = segments.remove(pos);

                polygon.push(current_tip);

                current_tip = matched.1;
            } else {
                let pos = segments
                    .iter()
                    .position(|s| s.1.distance(current_tip) < 0.05)?;
                let matched = segments.remove(pos);

                polygon.push(current_tip);

                current_tip = matched.0;
            }
        }

        if current_tip.distance(polygon[0]) < 0.05 {
            Some(polygon)
        } else {
            None
        }
    }

    /// A room's ceiling height: the mean height of its walls, which a tall
    /// or sloping wall raises, or the open floor's ceiling height when it
    /// has none, m.
    pub fn room_ceiling_height_m(&self, room: &Room) -> f64 {
        let default_h = self
            .active_floor()
            .map(|f| f.ceiling_height_m)
            .unwrap_or(self.wall_height);
        let heights: Vec<f64> = room
            .wall_ids
            .iter()
            .filter_map(|id| self.walls.iter().find(|w| w.id == *id))
            .map(|wall| wall.mean_height(default_h))
            .collect();
        if heights.is_empty() {
            default_h
        } else {
            heights.iter().sum::<f64>() / heights.len() as f64
        }
    }

    pub fn room_area(&self, room: &Room) -> Option<f64> {
        if let Some(poly) = self.room_polygon(room) {
            let area = super::geometry::polygon_area(&poly);

            if area > 0.01 {
                return Some(area);
            }
        }

        None
    }

    pub fn add_opening(&mut self, wall_id: u64, kind: OpeningKind, t: f64) -> Option<u64> {
        self.add_opening_sized(wall_id, kind, t, None)
    }

    /// Inserts an opening centred at `t` along the wall, `width` wide (the
    /// kind's usual width when `None`). The rules are those of resizing: 8 cm
    /// of wall at each end and 10 cm between openings, measured with the
    /// real widths, so an opening that could be widened to a size can also
    /// be inserted at it.
    pub fn add_opening_sized(
        &mut self,
        wall_id: u64,
        kind: OpeningKind,
        t: f64,
        width: Option<f64>,
    ) -> Option<u64> {
        let size = width.unwrap_or_else(|| kind.width());
        if !size.is_finite() || size < kind.min_width() - 1e-4 || size > kind.max_width() + 1e-4 {
            return None;
        }
        let wall = self.walls.iter().find(|wall| wall.id == wall_id)?;
        let length = wall.length();

        if length < size + 0.16 {
            return None;
        }

        let half = size / (2.0 * length);

        let t = t.clamp(half + 0.08 / length, 1.0 - half - 0.08 / length);

        if self.openings.iter().any(|opening| {
            opening.wall_id == wall_id
                && ((opening.t - t).abs() * length) < (opening.width() + size) / 2.0 + 0.10
        }) {
            return None;
        }

        let id = self.id();
        self.openings.push(Opening {
            id,
            wall_id,
            kind,
            t,
            width: width.map(|_| size),
            flip_side: false,
            flip_hinge: false,
            height: None,
            sill: None,
            door_type: None,
            window_type: None,
            window_open_graphic: false,
        });
        Some(id)
    }

    /// Sets the height and, for windows, the sill of an opening.
    pub fn set_opening_heights(
        &mut self,
        id: u64,
        height: Option<f64>,
        sill: Option<f64>,
    ) -> Result<(), String> {
        let opening = self
            .openings
            .iter_mut()
            .find(|opening| opening.id == id)
            .ok_or("Abertura não encontrada.")?;
        if let Some(height) = height {
            if !height.is_finite() || !(0.3..=3.5).contains(&height) {
                return Err("A altura deve estar entre 0,30 e 3,50 m.".to_owned());
            }
            opening.height = Some(height);
        }
        if let Some(sill) = sill {
            if opening.kind != OpeningKind::Window {
                return Err("Só janelas têm peitoril.".to_owned());
            }
            if !sill.is_finite() || !(0.0..=2.5).contains(&sill) {
                return Err("O peitoril deve estar entre 0 e 2,50 m.".to_owned());
            }
            opening.sill = Some(sill);
        }
        Ok(())
    }

    /// Turns a door the other way: to the other side of the wall (`side`)
    /// and/or with its hinge on the other jamb (`hinge`).
    pub fn flip_opening(&mut self, id: u64, side: bool, hinge: bool) -> bool {
        let Some(opening) = self.openings.iter_mut().find(|opening| opening.id == id) else {
            return false;
        };
        if side {
            opening.flip_side = !opening.flip_side;
        }
        if hinge {
            opening.flip_hinge = !opening.flip_hinge;
        }
        true
    }

    /// Makes a door swing towards the side of its wall where `point` is.
    #[allow(dead_code)]
    pub fn swing_towards(&mut self, id: u64, point: Point) {
        let Some(wall_id) = self
            .openings
            .iter()
            .find(|opening| opening.id == id)
            .map(|opening| opening.wall_id)
        else {
            return;
        };
        let Some(wall) = self.walls.iter().find(|wall| wall.id == wall_id) else {
            return;
        };
        let length = wall.length().max(1e-4);
        let (dx, dy) = (
            (wall.end.x - wall.start.x) / length,
            (wall.end.y - wall.start.y) / length,
        );
        // The leaf swings along (-dy, dx) unless flipped.
        let side = (point.x - wall.start.x) * -dy + (point.y - wall.start.y) * dx;
        if let Some(opening) = self.openings.iter_mut().find(|opening| opening.id == id) {
            opening.flip_side = side < 0.0;
        }
    }

    pub fn nearest_opening(&self, point: Point, max_distance: f64) -> Option<u64> {
        self.openings
            .iter()
            .filter_map(|op| {
                let wall = self.walls.iter().find(|w| w.id == op.wall_id)?;
                let center = Point::new(
                    wall.start.x + (wall.end.x - wall.start.x) * op.t,
                    wall.start.y + (wall.end.y - wall.start.y) * op.t,
                );
                // Measured to the opening's stretch of wall, so a long open
                // span is picked near it rather than metres away.
                let half = op.width() / 2.0 / wall.length().max(1e-4);
                let (from, to) = (op.t - half, op.t + half);
                let along = |t: f64| {
                    Point::new(
                        wall.start.x + (wall.end.x - wall.start.x) * t,
                        wall.start.y + (wall.end.y - wall.start.y) * t,
                    )
                };
                let (_, t) = nearest_point_on_segment(point, along(from), along(to));
                let closest = along(from + (to - from) * t);
                let dist = point.distance(closest);
                let hit_radius = (op.width() / 2.0).min(0.45).max(max_distance);
                (dist <= hit_radius).then_some((op.id, point.distance(center)))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    pub fn delete_opening(&mut self, id: u64) -> bool {
        let len_before = self.openings.len();
        self.openings.retain(|op| op.id != id);
        self.openings.len() < len_before
    }

    pub fn validate_opening_width(&self, id: u64, new_width: f64) -> Result<(), String> {
        let op = self
            .openings
            .iter()
            .find(|o| o.id == id)
            .ok_or_else(|| "Abertura não encontrada.".to_owned())?;
        let kind = op.kind;
        if !new_width.is_finite() || new_width < kind.min_width() || new_width > kind.max_width() {
            return Err(format!(
                "Valor fora dos limites permitidos: a largura para {} deve estar entre {:.2} m e {:.2} m.",
                kind.label().to_lowercase(),
                kind.min_width(),
                kind.max_width()
            )
            .decimal_commas());
        }
        let wall = self
            .walls
            .iter()
            .find(|w| w.id == op.wall_id)
            .ok_or_else(|| "Parede associada não encontrada.".to_owned())?;
        let wall_len = wall.length();

        if wall_len < new_width + 0.16 {
            return Err("Abertura maior que a parede disponível.".to_owned());
        }

        let half_t = new_width / (2.0 * wall_len);
        let min_t = half_t + 0.08 / wall_len;
        let max_t = 1.0 - half_t - 0.08 / wall_len;
        let cur_t = op.t.clamp(min_t, max_t);

        for other in &self.openings {
            if other.id != id && other.wall_id == op.wall_id {
                let dist_along_wall = (other.t - cur_t).abs() * wall_len;
                let min_dist = (other.width() + new_width) / 2.0 + 0.10;
                if dist_along_wall < min_dist {
                    return Err(
                        "A nova largura sobrepõe outra abertura na mesma parede.".to_owned()
                    );
                }
            }
        }
        Ok(())
    }

    pub fn update_opening_width(&mut self, id: u64, new_width: f64) -> Result<(), String> {
        self.validate_opening_width(id, new_width)?;
        let op_idx = self
            .openings
            .iter()
            .position(|o| o.id == id)
            .ok_or("Abertura não encontrada.")?;
        let wall_id = self.openings[op_idx].wall_id;
        let wall = self
            .walls
            .iter()
            .find(|w| w.id == wall_id)
            .ok_or("Parede da abertura não encontrada.")?;
        let wall_len = wall.length();

        let half_t = new_width / (2.0 * wall_len);
        let min_t = half_t + 0.08 / wall_len;
        let max_t = 1.0 - half_t - 0.08 / wall_len;
        let cur_t = self.openings[op_idx].t.clamp(min_t, max_t);

        self.openings[op_idx].width = Some(new_width);
        self.openings[op_idx].t = cur_t;
        Ok(())
    }

    pub fn move_opening_along_wall(&mut self, id: u64, target_point: Point) -> bool {
        let Some(op_idx) = self.openings.iter().position(|o| o.id == id) else {
            return false;
        };
        let wall_id = self.openings[op_idx].wall_id;
        let Some(wall) = self.walls.iter().find(|w| w.id == wall_id) else {
            return false;
        };
        let wall_len = wall.length();
        let op_width = self.openings[op_idx].width();

        let (_, raw_t) = nearest_point_on_segment(target_point, wall.start, wall.end);
        let half_t = op_width / (2.0 * wall_len);
        let min_t = half_t + 0.08 / wall_len;
        let max_t = 1.0 - half_t - 0.08 / wall_len;
        if min_t >= max_t {
            return false;
        }
        let clamped_t = raw_t.clamp(min_t, max_t);

        for other in &self.openings {
            if other.id != id && other.wall_id == wall_id {
                let dist_along = (other.t - clamped_t).abs() * wall_len;
                let min_dist = (other.width() + op_width) / 2.0 + 0.10;
                if dist_along < min_dist {
                    return false;
                }
            }
        }

        self.openings[op_idx].t = clamped_t;
        true
    }

    /// Moves opening `id` so its near jamb sits at `offset_m` from the wall's
    /// start (`from_start == true`) or end (`from_start == false`), checking
    /// wall limits and overlaps with sibling openings.
    pub fn set_opening_jamb_offset(
        &mut self,
        id: u64,
        from_start: bool,
        offset_m: f64,
    ) -> Result<(), String> {
        if !offset_m.is_finite() || offset_m < 0.0 {
            return Err("A distância da boneca não pode ser negativa.".to_owned());
        }
        let op_idx = self
            .openings
            .iter()
            .position(|o| o.id == id)
            .ok_or("Abertura não encontrada.")?;
        let opening = self.openings[op_idx].clone();
        let wall = self
            .walls
            .iter()
            .find(|w| w.id == opening.wall_id)
            .ok_or("Parede da abertura não encontrada.")?;
        let wall_len = wall.length();
        let half_w = opening.width() * 0.5;
        let max_offset = wall_len - opening.width();
        let tol = super::geometry::POINT_TOLERANCE;
        if max_offset < -tol || offset_m > max_offset + tol {
            return Err(format!(
                "A distância máxima para esta parede é {}.",
                super::geometry::format_meters(max_offset.max(0.0))
            ));
        }
        let clamped_off = offset_m.clamp(0.0, max_offset.max(0.0));
        let center_dist = if from_start {
            clamped_off + half_w
        } else {
            wall_len - clamped_off - half_w
        };
        let new_t = (center_dist / wall_len.max(1e-6)).clamp(0.0, 1.0);
        for other in &self.openings {
            if other.wall_id == opening.wall_id && other.id != id {
                let dist_along = (other.t - new_t).abs() * wall_len;
                let min_dist = (opening.width() + other.width()) * 0.5 + 0.05;
                if dist_along + tol < min_dist {
                    return Err("A nova posição sobrepõe outra abertura nesta parede.".to_owned());
                }
            }
        }
        self.openings[op_idx].t = new_t;
        Ok(())
    }

    pub fn resize_wall_length(&mut self, id: u64, new_length: f64) -> Result<(), String> {
        if !new_length.is_finite() || new_length < 0.25 || new_length > 1000.0 {
            return Err("O comprimento deve estar entre 0,25 m e 1.000 m.".to_owned());
        }
        let wall_idx = self
            .walls
            .iter()
            .position(|w| w.id == id)
            .ok_or("Parede não encontrada.")?;

        let old_start = self.walls[wall_idx].start;
        let old_end = self.walls[wall_idx].end;
        let old_length = old_start.distance(old_end);
        if old_length < 1e-4 {
            return Err("Parede inválida.".to_owned());
        }

        let dir = Point::new(
            (old_end.x - old_start.x) / old_length,
            (old_end.y - old_start.y) / old_length,
        );
        let new_end = Point::new(
            old_start.x + dir.x * new_length,
            old_start.y + dir.y * new_length,
        )
        .rounded();

        let mut tx = self.clone();
        let end_join_allowed = !tx.walls[wall_idx].join_disallowed(false);
        let mut affected_walls = vec![id];
        let mut resized_walls = vec![(id, old_length, false, true)];

        tx.walls[wall_idx].end = new_end;
        if end_join_allowed {
            for other in &mut tx.walls {
                if other.id == id {
                    continue;
                }
                let start_joined =
                    other.start.near(old_end, JOIN_TOLERANCE) && !other.join_disallowed(true);
                let end_joined =
                    other.end.near(old_end, JOIN_TOLERANCE) && !other.join_disallowed(false);
                if !start_joined && !end_joined {
                    continue;
                }
                let other_old_len = other.length();
                if start_joined {
                    other.start = new_end;
                }
                if end_joined {
                    other.end = new_end;
                }
                if other.length() < 0.25 - super::geometry::POINT_TOLERANCE {
                    return Err(
                        "Alterar o comprimento reduziria uma parede ligada para menos de 0,25 m."
                            .to_owned(),
                    );
                }
                affected_walls.push(other.id);
                if start_joined != end_joined {
                    resized_walls.push((other.id, other_old_len, start_joined, end_joined));
                }
            }
        }

        for (wall_id, prev_len, start_moved, end_moved) in resized_walls {
            let Some(wall) = tx.walls.iter().find(|w| w.id == wall_id) else {
                continue;
            };
            let next_len = wall.length();
            if next_len <= super::geometry::POINT_TOLERANCE {
                continue;
            }
            for op in tx.openings.iter_mut().filter(|o| o.wall_id == wall_id) {
                if !start_moved && end_moved {
                    op.t = (op.t * prev_len) / next_len;
                } else if start_moved && !end_moved {
                    op.t = 1.0 - ((1.0 - op.t) * prev_len) / next_len;
                }
            }
        }

        tx.revalidate_openings_on_walls(&affected_walls)?;
        tx.validate_affected_rooms(&affected_walls)?;
        if !tx.content_inside_buildable_limit() {
            return Err("O novo comprimento ultrapassa o limite de implantação.".to_owned());
        }
        tx.validate_moved_walls(&affected_walls, &[])
            .map_err(|conflict| conflict.message)?;
        *self = tx;
        Ok(())
    }

    pub fn rename_room(&mut self, id: u64, name: &str) -> Result<bool, String> {
        let room_idx = self
            .rooms
            .iter()
            .position(|r| r.id == id)
            .ok_or("Cômodo não encontrado.")?;
        let trimmed = name.trim();
        if self.rooms[room_idx].name != trimmed {
            self.rooms[room_idx].name = trimmed.to_owned();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn nearest_wall(&self, point: Point, max_distance: f64) -> Option<(u64, f64)> {
        let eval = |wall: &Wall| {
            let (proj, t) = nearest_point_on_segment(point, wall.start, wall.end);
            let distance = proj.distance(point);
            (distance <= max_distance).then_some((wall.id, t, distance))
        };
        if self.walls.len() >= 16 {
            let spatial = self.cached_spatial_index();
            return spatial
                .wall_candidates_near(point, max_distance)
                .into_iter()
                .filter_map(|i| self.walls.get(i).and_then(eval))
                .min_by(|a, b| a.2.total_cmp(&b.2))
                .map(|(id, t, _)| (id, t));
        }
        self.walls
            .iter()
            .filter_map(eval)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(id, t, _)| (id, t))
    }

    pub fn room_bounds(&self, room: &Room) -> Option<(Point, Point)> {
        let walls: Vec<_> = self
            .walls
            .iter()
            .filter(|wall| room.wall_ids.contains(&wall.id))
            .collect();

        if walls.is_empty() {
            return None;
        }

        let min = Point::new(
            walls
                .iter()
                .map(|wall| wall.start.x.min(wall.end.x))
                .fold(f64::INFINITY, f64::min),
            walls
                .iter()
                .map(|wall| wall.start.y.min(wall.end.y))
                .fold(f64::INFINITY, f64::min),
        );

        let max = Point::new(
            walls
                .iter()
                .map(|wall| wall.start.x.max(wall.end.x))
                .fold(f64::NEG_INFINITY, f64::max),
            walls
                .iter()
                .map(|wall| wall.start.y.max(wall.end.y))
                .fold(f64::NEG_INFINITY, f64::max),
        );

        Some((min, max))
    }

    pub fn room_centroid(&self, room: &Room) -> Option<Point> {
        if let Some(poly) = self.room_polygon(room) {
            Some(crate::domain::geometry::polygon_centroid(&poly))
        } else if let Some((min, max)) = self.room_bounds(room) {
            Some(min.midpoint(max))
        } else {
            None
        }
    }

    pub fn room_at(&self, point: Point) -> Option<u64> {
        let hit = |room: &Room| {
            if let Some(poly) = self.room_polygon(room) {
                if super::geometry::polygon_contains_point(&poly, point) {
                    return Some(room.id);
                }
            } else if let Some((min, max)) = self.room_bounds(room)
                && point.x > min.x
                && point.x < max.x
                && point.y > min.y
                && point.y < max.y
            {
                return Some(room.id);
            }
            None
        };
        if self.rooms.len() >= 16 {
            let spatial = self.cached_spatial_index();
            return spatial
                .room_candidates_at(point)
                .into_iter()
                .rev()
                .filter_map(|i| self.rooms.get(i))
                .find_map(hit);
        }
        self.rooms.iter().rev().find_map(hit)
    }

    pub fn delete_room(&mut self, id: u64) -> bool {
        let Some(index) = self.rooms.iter().position(|room| room.id == id) else {
            return false;
        };

        let room_to_delete = self.rooms.remove(index);

        let deleted_wall_ids = room_to_delete.wall_ids;

        let mut walls_to_remove = Vec::new();

        for wall_id in deleted_wall_ids {
            let used_by_other = self.rooms.iter().any(|r| r.wall_ids.contains(&wall_id));

            if !used_by_other {
                walls_to_remove.push(wall_id);
            }
        }

        self.walls
            .retain(|wall| !walls_to_remove.contains(&wall.id));

        self.openings
            .retain(|opening| !walls_to_remove.contains(&opening.wall_id));

        true
    }

    pub fn delete_wall(&mut self, id: u64) {
        self.walls.retain(|wall| wall.id != id);

        self.openings.retain(|opening| opening.wall_id != id);

        self.rooms.retain(|room| !room.wall_ids.contains(&id));
    }

    pub fn move_room(&mut self, id: u64, delta: Point) -> bool {
        let Some(room) = self.rooms.iter().find(|room| room.id == id) else {
            return false;
        };

        let wall_ids = room.wall_ids.clone();

        let is_shared = self
            .rooms
            .iter()
            .any(|r| r.id != id && r.wall_ids.iter().any(|w| wall_ids.contains(w)));

        if is_shared {
            return false;
        }

        let delta = self
            .room_bounds(room)
            .map(|(min, max)| self.clamp_delta_to_terrain(min, max, delta))
            .unwrap_or(delta);

        for wall in &mut self.walls {
            if wall_ids.contains(&wall.id) {
                wall.start = wall.start.translated(delta);

                wall.end = wall.end.translated(delta);
            }
        }

        true
    }

    pub(crate) fn clamp_delta_to_terrain(&self, min: Point, max: Point, delta: Point) -> Point {
        let Some(terrain) = &self.terrain else {
            return delta;
        };

        let (min, max) = (
            Point::new(min.x.min(max.x), min.y.min(max.y)),
            Point::new(min.x.max(max.x), min.y.max(max.y)),
        );

        if max.x - min.x > terrain.width() + 0.001 || max.y - min.y > terrain.height() + 0.001 {
            return delta;
        }

        let max_origin_x = (terrain.max.x - (max.x - min.x)).max(terrain.min.x);

        let max_origin_y = (terrain.max.y - (max.y - min.y)).max(terrain.min.y);

        Point::new(
            (min.x + delta.x).clamp(terrain.min.x, max_origin_x) - min.x,
            (min.y + delta.y).clamp(terrain.min.y, max_origin_y) - min.y,
        )
    }

    pub fn bounds(&self) -> Option<(Point, Point)> {
        let has_visible_underlay = self.underlays.iter().any(|u| u.visible);
        if self.walls.is_empty()
            && self.fixtures.is_empty()
            && self.drawings.is_empty()
            && self.terrain.is_none()
            && !has_visible_underlay
            && !self.markups.iter().any(|m| self.markup_shown(m))
        {
            return None;
        }

        let mut min = self
            .terrain
            .as_ref()
            .map(|t| t.min)
            .unwrap_or(Point::new(f64::INFINITY, f64::INFINITY));

        let mut max = self
            .terrain
            .as_ref()
            .map(|t| t.max)
            .unwrap_or(Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY));

        if let Some((content_min, content_max)) = self.content_bounds() {
            min.x = min.x.min(content_min.x);

            min.y = min.y.min(content_min.y);

            max.x = max.x.max(content_max.x);

            max.y = max.y.max(content_max.y);
        }

        // Display/export framing includes chairs and mirrors; terrain fitting
        // above continues to use the nominal physical content dimensions.
        for fixture in &self.fixtures {
            if fixture.kind.is_electrical() || fixture.kind.is_structural() {
                continue;
            }
            let (low, high) = fixture.visual_bounds();
            min.x = min.x.min(low.x);
            min.y = min.y.min(low.y);
            max.x = max.x.max(high.x);
            max.y = max.y.max(high.y);
        }

        for underlay in &self.underlays {
            if !underlay.visible {
                continue;
            }
            let (u_min, u_max) = underlay.bounds();
            min.x = min.x.min(u_min.x);
            min.y = min.y.min(u_min.y);
            max.x = max.x.max(u_max.x);
            max.y = max.y.max(u_max.y);
        }

        for m in &self.markups {
            if self.markup_shown(m) {
                let (a, b) = m.bounds();
                min = Point::new(min.x.min(a.x), min.y.min(a.y));
                max = Point::new(max.x.max(b.x), max.y.max(b.y));
            }
        }

        // Texts, the north arrow and other symbols placed off the lot (the
        // street name in front of it) must not be cut off the export.
        if self.category_visible(super::layers::LayerCategory::Annotations) {
            const PAD: f64 = 0.5;
            for note in self.notes.iter().filter(|note| self.is_note_visible(note)) {
                let mut points = vec![note.position];
                if let super::notes::NoteKind::Callout { target } = note.kind {
                    points.push(target);
                }
                for p in points.into_iter().filter(|p| p.is_finite()) {
                    min = Point::new(min.x.min(p.x - PAD), min.y.min(p.y - PAD));
                    max = Point::new(max.x.max(p.x + PAD), max.y.max(p.y + PAD));
                }
            }
        }
        Some((min, max))
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn framing_includes_texts_placed_off_the_lot() {
        let mut project = Project::default();
        project.set_terrain(Point::new(0.0, 0.0), Point::new(10.0, 20.0));
        let (_, before) = project.bounds().unwrap();
        project
            .add_note(
                Point::new(5.0, 21.0),
                "RUA",
                super::super::notes::NoteKind::Text,
            )
            .unwrap();
        let (min, max) = project.bounds().unwrap();
        assert!(max.y >= 21.5 && max.y > before.y, "{max:?}");
        assert!(min.x <= 0.0 && min.y <= 0.0);
    }

    #[test]
    fn loaded_ids_include_notes_and_inactive_floor_contents() {
        let mut project = Project::default();
        project.add_wall(Point::new(0.0, 0.0), Point::new(2.0, 0.0));
        project.notes.push(
            serde_json::from_value(serde_json::json!({
                "id": 80, "position": {"x": 0.0, "y": 0.0}, "text": "Nota", "kind": {"kind": "text"}
            }))
            .unwrap(),
        );
        project.next_id = 1;
        project.validate_and_repair().unwrap();
        assert!(project.id() > 80);

        let mut wall = project.walls[0].clone();
        wall.id = 900;
        project
            .floors
            .levels
            .push(super::super::floors::FloorLevel {
                id: 100,
                name: "Superior".to_owned(),
                elevation_m: 3.0,
                ceiling_height_m: 2.8,
                slab_thickness_m: 0.15,
                data: super::super::floors::FloorPlanData {
                    walls: vec![wall],
                    ..Default::default()
                },
            });
        project.next_id = 1;
        project.validate_and_repair().unwrap();
        assert!(project.id() > 900);

        // Room separators share the counter and sit in their rooms' wall
        // lists, here and on the floors not being edited.
        let separator = super::super::room_separators::RoomSeparator {
            id: 1500,
            start: Point::new(0.0, 0.0),
            end: Point::new(0.0, 2.0),
        };
        project.room_separators.push(separator);
        project.next_id = 1;
        project.validate_and_repair().unwrap();
        assert!(project.id() > 1500);
        project.room_separators.clear();
        project.floors.levels[0].data.room_separators.push(
            super::super::room_separators::RoomSeparator {
                id: 1600,
                ..separator
            },
        );
        project.next_id = 1;
        project.validate_and_repair().unwrap();
        assert!(project.id() > 1600);
    }

    #[test]
    fn imported_maximum_ids_wrap_without_panics_or_reusing_guids() {
        let mut project = Project::default();
        project.add_wall(Point::new(0.0, 0.0), Point::new(2.0, 0.0));
        let first_guid = project.guid_of(1);
        project.next_id = u64::MAX;
        assert_eq!(project.id(), u64::MAX);
        assert_eq!(project.id(), 2);
        assert_eq!(project.guid_of(1), first_guid);

        project.walls[0].id = u64::MAX;
        project.validate_and_repair().unwrap();
        let id = project.id();
        assert_ne!(id, 1);
        assert_ne!(id, u64::MAX);
    }

    #[test]

    fn terrain_keeps_exact_area_when_resized_and_moved() {
        let mut project = Project::default();

        let id = project
            .set_terrain(Point::new(0.0, 0.0), Point::new(5.0, 10.0))
            .unwrap();

        assert_eq!(project.terrain.as_ref().unwrap().area(), 50.0);

        assert_eq!(
            project.bounds(),
            Some((Point::new(0.0, 0.0), Point::new(5.0, 10.0)))
        );

        assert!(project.resize_terrain(50.0, 50.0));

        assert_eq!(project.terrain.as_ref().unwrap().area(), 2500.0);

        project.move_terrain(id, Point::new(3.0, 4.0));

        assert_eq!(
            project.bounds(),
            Some((Point::new(3.0, 4.0), Point::new(53.0, 54.0)))
        );

        assert!(project.delete_terrain(id));

        assert_eq!(project.bounds(), None);
    }

    #[test]

    fn existing_room_can_be_centered_inside_terrain() {
        let mut project = Project::default();

        project.add_room(Point::new(-20.0, 2.0), Point::new(-10.0, 10.0), "Garagem");

        project.set_terrain(Point::new(0.0, 0.0), Point::new(10.0, 50.0));

        assert!(!project.content_inside_terrain());

        assert!(project.content_fits_terrain());

        assert!(project.center_content_on_terrain());

        assert_eq!(
            project.content_bounds(),
            Some((Point::new(0.0, 21.0), Point::new(10.0, 29.0)))
        );

        assert!(project.content_inside_terrain());
    }

    #[test]

    fn new_rooms_and_moves_stay_within_terrain() {
        let mut project = Project::default();

        let terrain_id = project
            .set_terrain(Point::new(0.0, 0.0), Point::new(10.0, 50.0))
            .unwrap();

        assert!(
            project
                .add_room(Point::new(11.0, 1.0), Point::new(15.0, 5.0), "Fora")
                .is_none()
        );

        let room_id = project
            .add_room(Point::new(1.0, 1.0), Point::new(5.0, 5.0), "Dentro")
            .unwrap();

        project.move_room(room_id, Point::new(20.0, 0.0));

        assert_eq!(
            project.content_bounds(),
            Some((Point::new(6.0, 1.0), Point::new(10.0, 5.0)))
        );

        project.move_terrain(terrain_id, Point::new(3.0, 2.0));

        assert_eq!(
            project.content_bounds(),
            Some((Point::new(9.0, 3.0), Point::new(13.0, 7.0)))
        );

        assert!(project.content_inside_terrain());
    }

    #[test]

    fn room_creates_four_walls_and_connected_move() {
        let mut project = Project::default();

        let room_id = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Quarto")
            .unwrap();

        let first_wall = project
            .rooms
            .iter()
            .find(|room| room.id == room_id)
            .unwrap()
            .wall_ids[0];

        project.move_wall(first_wall, Point::new(0.0, 0.25));

        assert_eq!(project.walls.len(), 4);

        assert_eq!(project.walls[1].start.y, 0.25);

        assert_eq!(project.walls[3].end.y, 0.25);
    }

    #[test]

    fn openings_are_inserted_at_their_own_width_and_respect_real_widths() {
        let mut project = Project::default();
        // A 1 m wall takes a 0.70 m door, though not the usual 0.90 m one.
        let short = project
            .add_wall(Point::new(0.0, 0.0), Point::new(1.0, 0.0))
            .unwrap();
        assert!(project.add_opening(short, OpeningKind::Door, 0.5).is_none());
        let door = project
            .add_opening_sized(short, OpeningKind::Door, 0.5, Some(0.7))
            .unwrap();
        let width = project
            .openings
            .iter()
            .find(|o| o.id == door)
            .unwrap()
            .width();
        assert!((width - 0.7).abs() < 1e-6);
        assert!(
            project
                .add_opening_sized(short, OpeningKind::Door, 0.5, Some(3.0))
                .is_none()
        );

        // A 9 m open span blocks a door anywhere on it.
        let long = project
            .add_wall(Point::new(0.0, 5.0), Point::new(10.0, 5.0))
            .unwrap();
        project
            .add_opening_sized(long, OpeningKind::Gap, 0.5, Some(9.0))
            .unwrap();
        assert!(project.add_opening(long, OpeningKind::Door, 0.2).is_none());
    }

    #[test]
    fn openings_cannot_overlap() {
        let mut project = Project::default();

        let wall = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();

        assert!(project.add_opening(wall, OpeningKind::Door, 0.5).is_some());

        assert!(
            project
                .add_opening(wall, OpeningKind::Window, 0.5)
                .is_none()
        );
    }

    #[test]

    fn moving_and_deleting_room_updates_its_walls_and_openings() {
        let mut project = Project::default();

        let room_id = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Meu quarto")
            .unwrap();

        let wall_id = project.rooms[0].wall_ids[0];

        project
            .add_opening(wall_id, OpeningKind::Door, 0.5)
            .unwrap();

        assert_eq!(project.room_at(Point::new(2.0, 1.0)), Some(room_id));

        project.move_room(room_id, Point::new(1.0, 0.5));

        assert_eq!(project.room_at(Point::new(2.0, 1.0)), Some(room_id));

        assert_eq!(project.walls[0].start, Point::new(1.0, 0.5));

        assert!(project.delete_room(room_id));

        assert!(project.rooms.is_empty());

        assert!(project.walls.is_empty());

        assert!(project.openings.is_empty());
    }

    #[test]
    fn adjacent_rooms_share_walls_without_duplication() {
        let mut project = Project::default();
        let r1 = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        assert_eq!(project.walls.len(), 4);

        let r2 = project
            .add_room(Point::new(4.0, 0.0), Point::new(8.0, 3.0), "Quarto")
            .unwrap();
        // The shared wall at x = 4.0 is reused, so total walls is 7 instead of 8!
        assert_eq!(project.walls.len(), 7);

        let r1_walls = &project.rooms.iter().find(|r| r.id == r1).unwrap().wall_ids;
        let r2_walls = &project.rooms.iter().find(|r| r.id == r2).unwrap().wall_ids;
        let shared: Vec<_> = r1_walls.iter().filter(|w| r2_walls.contains(w)).collect();
        assert_eq!(shared.len(), 1);
    }

    #[test]
    fn deleting_room_preserves_shared_wall_and_openings() {
        let mut project = Project::default();
        let r1 = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let r2 = project
            .add_room(Point::new(4.0, 0.0), Point::new(8.0, 3.0), "Quarto")
            .unwrap();
        assert_eq!(project.walls.len(), 7);

        let r1_walls = project
            .rooms
            .iter()
            .find(|r| r.id == r1)
            .unwrap()
            .wall_ids
            .clone();
        let r2_walls = project
            .rooms
            .iter()
            .find(|r| r.id == r2)
            .unwrap()
            .wall_ids
            .clone();
        let shared_wall_id = *r1_walls.iter().find(|w| r2_walls.contains(w)).unwrap();

        // Add a door to the shared wall
        let door_id = project
            .add_opening(shared_wall_id, OpeningKind::Door, 0.5)
            .unwrap();

        // Delete Room 1
        assert!(project.delete_room(r1));
        assert_eq!(project.rooms.len(), 1);
        // Shared wall is preserved in Room 2!
        assert!(project.walls.iter().any(|w| w.id == shared_wall_id));
        assert_eq!(project.walls.len(), 4);
        // Door is preserved!
        assert!(project.openings.iter().any(|o| o.id == door_id));
    }

    #[test]
    fn moving_connected_wall_respects_terrain_bounds_for_all_affected_points() {
        let mut project = Project::default();
        project.set_terrain(Point::new(0.0, 0.0), Point::new(10.0, 10.0));
        let _r = project
            .add_room(Point::new(1.0, 1.0), Point::new(5.0, 5.0), "Quarto")
            .unwrap();

        let top_wall = project.rooms[0].wall_ids[2];
        // Try to move top wall far up beyond terrain (y + 20)
        project.move_wall(top_wall, Point::new(0.0, 20.0));

        // All walls must stay within terrain bounds (y <= 10.0)
        for wall in &project.walls {
            assert!(wall.start.y <= 10.001);
            assert!(wall.end.y <= 10.001);
        }
    }

    #[test]
    fn room_polygon_and_area_are_calculated_correctly() {
        let mut project = Project::default();
        let _r = project
            .add_room(Point::new(1.0, 2.0), Point::new(5.0, 6.0), "Estudo")
            .unwrap();
        let room = &project.rooms[0];
        let poly = project.room_polygon(room).unwrap();
        assert_eq!(poly.len(), 4);
        assert!((project.room_area(room).unwrap() - 16.0).abs() < 1e-3);
    }

    #[test]
    fn split_wall_rejects_cutting_through_door_and_preserves_intact() {
        let mut project = Project::default();
        let wall_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(5.0, 0.0))
            .unwrap();
        let _door = project
            .add_opening(wall_id, OpeningKind::Door, 0.5)
            .unwrap();

        // Attempting to split at x = 2.5m (cuts through the door!)
        let split_res = project.split_wall_at(wall_id, Point::new(2.5, 0.0));
        assert!(split_res.is_none());
        assert_eq!(project.walls.len(), 1);

        // Splitting safely away from the door at x = 0.5m
        let safe_split = project.split_wall_at(wall_id, Point::new(0.5, 0.0));
        assert!(safe_split.is_some());
        assert_eq!(project.walls.len(), 2);
    }

    #[test]
    fn deduplicate_walls_inverts_t_when_directions_are_opposite() {
        let mut project = Project::default();
        let w1 = project.id();
        project.walls.push(Wall {
            id: w1,
            start: Point::new(0.0, 0.0),
            end: Point::new(10.0, 0.0),
            masonry: None,
            assembly: None,
            role: Default::default(),
            layer_id: None,
            height_m: None,
            height_end_m: None,
            shape: Default::default(),
            framing: None,
        });
        let w2 = project.id();
        project.walls.push(Wall {
            id: w2,
            start: Point::new(10.0, 0.0),
            end: Point::new(0.0, 0.0),
            masonry: None,
            assembly: None,
            role: Default::default(),
            layer_id: None,
            height_m: None,
            height_end_m: None,
            shape: Default::default(),
            framing: None,
        });

        // Opening on w2 at t = 0.20 (physically at x = 8.0m)
        let op_id = project.id();
        project.openings.push(Opening {
            id: op_id,
            wall_id: w2,
            kind: OpeningKind::Door,
            t: 0.20,
            width: None,
            flip_side: false,
            flip_hinge: false,
            height: None,
            sill: None,
            door_type: None,
            window_type: None,
            window_open_graphic: false,
        });

        project.deduplicate_walls();
        assert_eq!(project.walls.len(), 1);
        assert_eq!(project.openings.len(), 1);
        assert_eq!(project.openings[0].wall_id, w1);
        // t must now be 1.0 - 0.20 = 0.80, keeping physical x = 8.0m!
        assert!((project.openings[0].t - 0.80).abs() < 1e-3);
    }

    #[test]
    fn opening_kind_limits_and_validation() {
        let mut project = Project::default();
        let w_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(3.0, 0.0))
            .unwrap();
        let door_id = project.add_opening(w_id, OpeningKind::Door, 0.3).unwrap();

        // 1. Kind limits
        assert_eq!(OpeningKind::Door.min_width(), 0.60);
        assert_eq!(OpeningKind::Door.max_width(), 2.00);
        assert_eq!(OpeningKind::Window.min_width(), 0.40);
        assert_eq!(OpeningKind::Window.max_width(), 4.00);

        // 2. Reject smaller than min_width
        let err_too_small = project.update_opening_width(door_id, 0.50);
        assert!(err_too_small.is_err());
        assert!(
            err_too_small
                .unwrap_err()
                .contains("Valor fora dos limites")
        );

        // 3. Reject larger than max_width
        let err_too_large = project.update_opening_width(door_id, 2.50);
        assert!(err_too_large.is_err());
        assert!(
            err_too_large
                .unwrap_err()
                .contains("Valor fora dos limites")
        );

        // 4. Reject larger than wall length (minus margins)
        // Wall is 3.0m, wall_len < 2.90 + 0.16 => 3.0 < 3.06
        let err_wall_too_short = project.update_opening_width(door_id, 1.95);
        // Door max is 2.00. 1.95 is <= max_width, but 1.95 + 0.16 = 2.11 <= 3.0, so 1.95 fits!
        assert!(err_wall_too_short.is_ok());

        // Now test on a short wall of 1.0m:
        let short_w = project
            .add_wall(Point::new(10.0, 0.0), Point::new(11.0, 0.0))
            .unwrap();
        let short_door = project.id();
        project.openings.push(Opening {
            id: short_door,
            wall_id: short_w,
            kind: OpeningKind::Door,
            t: 0.5,
            width: Some(0.70),
            flip_side: false,
            flip_hinge: false,
            height: None,
            sill: None,
            door_type: None,
            window_type: None,
            window_open_graphic: false,
        });
        // 0.90 + 0.16 = 1.06 > 1.00 => should fail with wall too short / abertura maior que a parede
        let err_short = project.update_opening_width(short_door, 0.90);
        assert!(err_short.is_err());
        assert!(
            err_short
                .unwrap_err()
                .contains("Abertura maior que a parede")
        );

        // 5. Reject collision / overlap with another opening on same wall.
        // The door is still 1.95 m wide; inserting is checked against real
        // widths, so narrow it first to make room for the window.
        project.update_opening_width(door_id, 0.90).unwrap();
        let _op2_id = project.add_opening(w_id, OpeningKind::Window, 0.8).unwrap();
        // Expanding door to collide with op2
        let err_overlap = project.update_opening_width(door_id, 1.80);
        assert!(err_overlap.is_err());
        assert!(err_overlap.unwrap_err().contains("sobrepõe outra abertura"));
    }
}
