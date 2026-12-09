//! Custom parameters and project information (T-17).
//!
//! A custom parameter has a GUID (so the same parameter means the same in
//! every project and file that shares it), a name, a kind (text, integer,
//! number, length, area, volume, angle, yes/no), a scope (each element, or
//! each type: every wall of the same block, every door of the same size)
//! and the categories it applies to. Its values are edited in the
//! properties, filtered in views (T-14), listed in schedules (T-18) and
//! shown in tags (`{param:Código SINAPI}` in a note).
//!
//! Definitions travel in `.trazoparams` dictionaries (JSON, versioned, to
//! keep in Git or share between offices), and Revit shared parameter files
//! (`.txt`) can be read. Project information (work, client, address, the
//! city permit number, author, CREA/CAU, date and revision) fills the title
//! blocks of every sheet and the technical memorial.

use serde::{Deserialize, Serialize};

use super::{
    element::Element,
    graphics::{StyleCategory, filters::ParamValue},
    guid::Guid,
    model::Project,
};

/// How many custom parameters a project may have.
pub const MAX_PARAMETERS: usize = 256;
/// The dictionary format name and version.
pub const DICTIONARY_FORMAT: &str = "trazoparams";
pub const DICTIONARY_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    Text,
    Integer,
    Number,
    Length,
    Area,
    Volume,
    Angle,
    YesNo,
}

impl ParamKind {
    pub const ALL: [ParamKind; 8] = [
        ParamKind::Text,
        ParamKind::Integer,
        ParamKind::Number,
        ParamKind::Length,
        ParamKind::Area,
        ParamKind::Volume,
        ParamKind::Angle,
        ParamKind::YesNo,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ParamKind::Text => "Texto",
            ParamKind::Integer => "Inteiro",
            ParamKind::Number => "Número",
            ParamKind::Length => "Comprimento (m)",
            ParamKind::Area => "Área (m²)",
            ParamKind::Volume => "Volume (m³)",
            ParamKind::Angle => "Ângulo (°)",
            ParamKind::YesNo => "Sim/não",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ParamKind::Text => "texto",
            ParamKind::Integer => "inteiro",
            ParamKind::Number => "numero",
            ParamKind::Length => "comprimento",
            ParamKind::Area => "area",
            ParamKind::Volume => "volume",
            ParamKind::Angle => "angulo",
            ParamKind::YesNo => "sim_nao",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|kind| kind.key() == key || kind.label().to_lowercase() == key)
    }

    /// Revit's shared-parameter data types.
    fn from_revit(data_type: &str) -> Self {
        match data_type.trim().to_uppercase().as_str() {
            "INTEGER" => ParamKind::Integer,
            "NUMBER" | "CURRENCY" => ParamKind::Number,
            "LENGTH" => ParamKind::Length,
            "AREA" => ParamKind::Area,
            "VOLUME" => ParamKind::Volume,
            "ANGLE" => ParamKind::Angle,
            "YESNO" => ParamKind::YesNo,
            _ => ParamKind::Text,
        }
    }

    /// Reads a value typed by a person as this kind.
    pub fn parse(self, raw: &str) -> Result<ParamValue, String> {
        let text = raw.trim();
        match self {
            ParamKind::Text => Ok(ParamValue::Text(text.to_owned())),
            ParamKind::YesNo => match text.to_lowercase().as_str() {
                "sim" | "s" | "true" | "1" | "yes" => Ok(ParamValue::Bool(true)),
                "não" | "nao" | "n" | "false" | "0" | "no" => Ok(ParamValue::Bool(false)),
                _ => Err(format!("\"{text}\" não é sim nem não.")),
            },
            _ => {
                let number = super::graphics::filters::parse_number(text)
                    .ok_or(format!("\"{text}\" não é um número."))?;
                if self == ParamKind::Integer && number.fract() != 0.0 {
                    return Err(format!("\"{text}\" não é um número inteiro."));
                }
                if matches!(
                    self,
                    ParamKind::Length | ParamKind::Area | ParamKind::Volume
                ) && number < 0.0
                {
                    return Err("Medidas não podem ser negativas.".to_owned());
                }
                Ok(ParamValue::Number(number))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamScope {
    /// Each element has its own value.
    #[default]
    Instance,
    /// Every element of the same type shares the value.
    Type,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParameterDef {
    /// UUID (8-4-4-4-12), the parameter's identity across projects.
    pub guid: String,
    pub name: String,
    pub kind: ParamKind,
    #[serde(default)]
    pub scope: ParamScope,
    /// The categories it applies to; empty means all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<StyleCategory>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Optional formula expression dynamically bound to native element metrics
    /// (e.g. `Comprimento * Altura * Espessura`, `Largura * Altura`, `Camadas`)
    /// and other numeric custom parameters (Phase 5.1).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub formula: String,
}

/// Summary row in the centralized multi-storey Type Catalog (Phase 5.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeCatalogEntry {
    pub type_key: String,
    pub category: StyleCategory,
    pub instance_count: usize,
    pub floors_count: usize,
}

impl ParameterDef {
    pub fn applies_to(&self, category: StyleCategory) -> bool {
        self.categories.is_empty() || self.categories.contains(&category)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstanceValue {
    pub element: Element,
    pub guid: String,
    pub value: ParamValue,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeValue {
    /// The type the value belongs to (`Paredes: Bloco cerâmico 14`).
    pub type_key: String,
    pub guid: String,
    pub value: ParamValue,
}

/// An external IFC property set (e.g. from Eberick, TQS, Revit or ArchiCAD)
/// preserved by element GUID for lossless IFC round-trip (T-44).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalPropertySet {
    pub name: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub properties: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectParameters {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub definitions: Vec<ParameterDef>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub instance_values: Vec<InstanceValue>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub type_values: Vec<TypeValue>,
    /// External IFC Psets (Eberick/TQS/Revit/etc.) keyed by element UUID string (T-44).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub external_psets: std::collections::BTreeMap<String, Vec<ExternalPropertySet>>,
}

/// A `.trazoparams` dictionary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dictionary {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub parameters: Vec<ParameterDef>,
}

/// What importing a dictionary did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MergeSummary {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// The work's data, shown in every title block and in the memorial.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectInformation {
    /// The work (*obra*), e.g. "Casa da família Souza".
    pub work: String,
    pub client: String,
    pub address: String,
    /// The city hall's process number (*nº do processo na prefeitura*).
    pub permit_number: String,
    pub author: String,
    /// CREA or CAU registration of the responsible professional.
    pub registration: String,
    pub date: String,
    pub revision: String,
}

impl ProjectInformation {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn fold(text: &str) -> String {
    text.trim().to_lowercase()
}

impl ProjectParameters {
    pub fn is_empty(&self) -> bool {
        self.definitions.is_empty() && self.external_psets.is_empty()
    }

    pub fn by_name(&self, name: &str) -> Option<&ParameterDef> {
        let wanted = fold(name);
        self.definitions
            .iter()
            .find(|def| fold(&def.name) == wanted)
    }

    pub fn by_guid(&self, guid: &str) -> Option<&ParameterDef> {
        let wanted = guid.trim().to_lowercase();
        self.definitions
            .iter()
            .find(|def| def.guid.to_lowercase() == wanted)
    }

    /// Adds a definition (a new GUID when `guid` is empty); returns its GUID.
    pub fn define(&mut self, mut def: ParameterDef) -> Result<String, String> {
        def.name = def.name.trim().to_owned();
        if def.name.is_empty() || def.name.chars().count() > 64 {
            return Err("Dê ao parâmetro um nome de 1 a 64 letras.".to_owned());
        }
        if self.definitions.len() >= MAX_PARAMETERS {
            return Err("O projeto já tem 256 parâmetros.".to_owned());
        }
        if super::graphics::filters::BUILTIN_PARAMETERS
            .iter()
            .any(|builtin| fold(builtin) == fold(&def.name))
        {
            return Err(format!(
                "\"{}\" já é um parâmetro do Trazo; escolha outro nome.",
                def.name
            ));
        }
        if self.by_name(&def.name).is_some() {
            return Err(format!("Já existe um parâmetro \"{}\".", def.name));
        }
        def.guid = if def.guid.trim().is_empty() {
            Guid::new().to_uuid_string()
        } else {
            Guid::parse(&def.guid)
                .map(Guid::to_uuid_string)
                .ok_or(format!("GUID inválido: {}.", def.guid))?
        };
        if self.by_guid(&def.guid).is_some() {
            return Err("Já existe um parâmetro com esse GUID.".to_owned());
        }
        let guid = def.guid.clone();
        self.definitions.push(def);
        Ok(guid)
    }

    /// Removes a definition and its values.
    pub fn remove(&mut self, guid: &str) -> bool {
        let before = self.definitions.len();
        self.definitions.retain(|def| def.guid != guid);
        self.instance_values.retain(|value| value.guid != guid);
        self.type_values.retain(|value| value.guid != guid);
        self.definitions.len() < before
    }

    /// Removes definitions with no value anywhere; returns how many.
    pub fn purge_unused(&mut self) -> usize {
        let used = |guid: &str| {
            self.instance_values.iter().any(|v| v.guid == guid)
                || self.type_values.iter().any(|v| v.guid == guid)
        };
        let keep: Vec<bool> = self.definitions.iter().map(|def| used(&def.guid)).collect();
        let before = self.definitions.len();
        let mut flags = keep.into_iter();
        self.definitions.retain(|_| flags.next().unwrap_or(true));
        before - self.definitions.len()
    }

    /// The dictionary of these definitions, as `.trazoparams` JSON.
    pub fn dictionary_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&Dictionary {
            format: DICTIONARY_FORMAT.to_owned(),
            version: DICTIONARY_VERSION,
            parameters: self.definitions.clone(),
        })
        .map_err(|error| error.to_string())
    }

    /// Merges a dictionary: new GUIDs are added, known GUIDs updated (name,
    /// kind, scope, categories); a different parameter with a name already
    /// taken is skipped.
    pub fn merge(&mut self, dictionary: &Dictionary) -> Result<MergeSummary, String> {
        if dictionary.format != DICTIONARY_FORMAT {
            return Err("O arquivo não é um dicionário .trazoparams.".to_owned());
        }
        if dictionary.version > DICTIONARY_VERSION {
            return Err(format!(
                "Dicionário da versão {}, mais nova que esta ({DICTIONARY_VERSION}); atualize o Trazo.",
                dictionary.version
            ));
        }
        let mut summary = MergeSummary::default();
        for def in &dictionary.parameters {
            let Some(guid) = Guid::parse(&def.guid).map(Guid::to_uuid_string) else {
                summary.skipped += 1;
                continue;
            };
            if let Some(existing) = self.definitions.iter_mut().find(|d| d.guid == guid) {
                existing.name = def.name.trim().to_owned();
                existing.kind = def.kind;
                existing.scope = def.scope;
                existing.categories = def.categories.clone();
                existing.group = def.group.clone();
                existing.description = def.description.clone();
                existing.formula = def.formula.clone();
                summary.updated += 1;
            } else if self
                .define(ParameterDef {
                    guid: guid.clone(),
                    ..def.clone()
                })
                .is_ok()
            {
                summary.added += 1;
            } else {
                summary.skipped += 1;
            }
        }
        Ok(summary)
    }
}

/// Reads a `.trazoparams` dictionary.
pub fn parse_dictionary(json: &str) -> Result<Dictionary, String> {
    serde_json::from_str(json).map_err(|error| format!("Dicionário inválido: {error}"))
}

/// Reads a Revit shared parameter file (`*PARAM` lines, tab separated:
/// GUID, NAME, DATATYPE, DATACATEGORY, GROUP id...), with the group names
/// from its `GROUP` lines.
pub fn parse_revit_shared_parameters(text: &str) -> Result<Dictionary, String> {
    let mut groups: Vec<(String, String)> = Vec::new();
    let mut parameters = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.first().copied() {
            Some("GROUP") if fields.len() >= 3 => {
                groups.push((fields[1].trim().to_owned(), fields[2].trim().to_owned()));
            }
            Some("PARAM") if fields.len() >= 6 => {
                let group = groups
                    .iter()
                    .find(|(id, _)| id == fields[5].trim())
                    .map(|(_, name)| name.clone())
                    .unwrap_or_default();
                parameters.push(ParameterDef {
                    guid: fields[1].trim().to_owned(),
                    name: fields[2].trim().to_owned(),
                    kind: ParamKind::from_revit(fields[3]),
                    scope: ParamScope::Instance,
                    categories: Vec::new(),
                    group,
                    description: fields
                        .get(7)
                        .map(|d| d.trim().to_owned())
                        .unwrap_or_default(),
                    formula: String::new(),
                });
            }
            _ => {}
        }
    }
    if parameters.is_empty() {
        return Err(
            "Nenhuma linha PARAM encontrada no arquivo de parâmetros compartilhados.".to_owned(),
        );
    }
    Ok(Dictionary {
        format: DICTIONARY_FORMAT.to_owned(),
        version: DICTIONARY_VERSION,
        parameters,
    })
}

impl Project {
    /// The type an element belongs to, for type parameters.
    pub fn element_type_key(&self, element: Element) -> Option<String> {
        let category = self.element_style_category(element).label();
        let name = match element {
            Element::Wall(id) => self
                .walls
                .iter()
                .find(|wall| wall.id == id)
                .map(|wall| wall.masonry.as_ref().unwrap_or(&self.masonry).name.clone()),
            Element::Opening(id) => self.openings.iter().find(|o| o.id == id).map(|opening| {
                format!(
                    "{} {:.0}x{:.0}",
                    opening.kind.label(),
                    opening.width() * 100.0,
                    opening.height().unwrap_or(0.0) * 100.0
                )
            }),
            Element::Fixture(id) => self
                .fixtures
                .iter()
                .find(|f| f.id == id)
                .map(|fixture| fixture.kind.label().to_owned()),
            Element::Room(id) => self
                .rooms
                .iter()
                .find(|room| room.id == id)
                .map(|room| room.display_name().to_owned()),
            Element::Drawing(id) => self.drawing(id).map(|d| d.shape.label().to_owned()),
            Element::Run(id) => self
                .runs
                .iter()
                .find(|r| r.id == id)
                .map(|r| format!("{} ({})", r.kind.label(), r.type_name)),
            Element::Terrain(_) => Some("Terreno".to_owned()),
        }?;
        Some(format!("{category}: {name}"))
    }

    /// A custom parameter's value on `element` (formula-driven, instance, or type).
    pub fn custom_parameter_value(&self, element: Element, name: &str) -> Option<ParamValue> {
        self.custom_parameter_value_depth(element, name, 0)
    }

    fn custom_parameter_value_depth(
        &self,
        element: Element,
        name: &str,
        depth: usize,
    ) -> Option<ParamValue> {
        let def = self.parameters.by_name(name)?;
        if !def.applies_to(self.element_style_category(element)) {
            return None;
        }
        if !def.formula.trim().is_empty() && depth < 4 {
            let val = super::schedules::custom::evaluate(&def.formula, &|var| {
                self.resolve_param_formula_var(element, var, depth + 1)
            })
            .ok()?;
            return Some(ParamValue::Number(val));
        }
        match def.scope {
            ParamScope::Instance => self
                .parameters
                .instance_values
                .iter()
                .find(|v| v.element == element && v.guid == def.guid)
                .map(|v| v.value.clone()),
            ParamScope::Type => {
                let key = self.element_type_key(element)?;
                self.parameters
                    .type_values
                    .iter()
                    .find(|v| v.type_key == key && v.guid == def.guid)
                    .map(|v| v.value.clone())
            }
        }
    }

    /// Resolves native geometry/assembly variables (and other custom parameters)
    /// for formula-driven parameters bound to walls, openings, rooms, and columns.
    fn resolve_param_formula_var(
        &self,
        element: Element,
        var: &str,
        depth: usize,
    ) -> Result<f64, String> {
        let key = var
            .trim()
            .to_lowercase()
            .replace(['á', 'à', 'â', 'ã'], "a")
            .replace(['é', 'ê'], "e")
            .replace('í', "i")
            .replace(['ó', 'ô', 'õ'], "o")
            .replace('ú', "u")
            .replace('ç', "c")
            .replace([' ', '_', '-'], "");
        match element {
            Element::Wall(id) => {
                if let Some(w) = self.walls.iter().find(|w| w.id == id) {
                    let len = w.length();
                    let thick = w.thickness();
                    let h = w.height_m.unwrap_or(self.wall_height);
                    let layers = w
                        .assembly
                        .as_ref()
                        .map(|a| a.layers.len() as f64)
                        .unwrap_or(1.0);
                    match key.as_str() {
                        "comprimento" | "length" | "l" => return Ok(len),
                        "espessura" | "thickness" | "e" => return Ok(thick),
                        "altura" | "height" | "pedireito" | "h" => return Ok(h),
                        "area" => return Ok(len * h),
                        "volume" => return Ok(len * h * thick),
                        "camadas" | "layers" => return Ok(layers),
                        _ => {}
                    }
                }
            }
            Element::Opening(id) => {
                if let Some(o) = self.openings.iter().find(|o| o.id == id) {
                    let w = o.width();
                    let h = o.height().unwrap_or(2.10);
                    let sill = o.sill();
                    match key.as_str() {
                        "largura" | "width" | "w" => return Ok(w),
                        "altura" | "height" | "h" => return Ok(h),
                        "peitoril" | "sill" => return Ok(sill),
                        "area" => return Ok(w * h),
                        "perimetro" | "perimeter" => return Ok(2.0 * (w + h)),
                        _ => {}
                    }
                }
            }
            Element::Fixture(id) => {
                if let Some(f) = self.fixtures.iter().find(|f| f.id == id) {
                    match key.as_str() {
                        "largura" | "width" | "w" => return Ok(f.width),
                        "profundidade" | "depth" | "d" => return Ok(f.depth),
                        "area" => return Ok(f.width * f.depth),
                        "perimetro" | "perimeter" => return Ok(2.0 * (f.width + f.depth)),
                        "altura" | "height" => return Ok(self.wall_height),
                        _ => {}
                    }
                }
            }
            Element::Room(id) => {
                if let Some(r) = self.rooms.iter().find(|r| r.id == id) {
                    match key.as_str() {
                        "area" => {
                            if let Some(a) = self.room_area(r) {
                                return Ok(a);
                            }
                        }
                        "perimetro" | "perimeter" => {
                            if let Some(p) = self.room_usable_perimeter(r) {
                                return Ok(p);
                            }
                        }
                        "altura" | "pedireito" | "height" => return Ok(self.wall_height),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if let Some(ParamValue::Number(n)) = self.custom_parameter_value_depth(element, var, depth)
        {
            return Ok(n);
        }
        Err(format!("Variável '{var}' não disponível neste elemento."))
    }

    /// Collects the centralized Type Catalog across EVERY storey (active + inactive
    /// floors) so Type Properties edits immediately show multi-storey scope.
    pub fn type_catalog(&self) -> Vec<TypeCatalogEntry> {
        use std::collections::{BTreeMap, BTreeSet};
        let mut counts: BTreeMap<String, (StyleCategory, usize, BTreeSet<u64>)> = BTreeMap::new();
        let active_floor = self.floors.active_floor_id.unwrap_or(0);
        let mut record = |key: String, cat: StyleCategory, floor_id: u64| {
            let entry = counts
                .entry(key)
                .or_insert_with(|| (cat, 0, BTreeSet::new()));
            entry.1 += 1;
            entry.2.insert(floor_id);
        };

        // Active floor
        for elem in self.elements() {
            if let Some(key) = self.element_type_key(elem) {
                record(key, self.element_style_category(elem), active_floor);
            }
        }
        // Inactive floors
        for level in &self.floors.levels {
            if Some(level.id) == self.floors.active_floor_id {
                continue;
            }
            for w in &level.data.walls {
                let mname = w.masonry.as_ref().unwrap_or(&self.masonry).name.as_str();
                record(
                    format!("{}: {mname}", StyleCategory::Walls.label()),
                    StyleCategory::Walls,
                    level.id,
                );
            }
            for o in &level.data.openings {
                record(
                    format!(
                        "{}: {} {:.0}x{:.0}",
                        StyleCategory::Openings.label(),
                        o.kind.label(),
                        o.width() * 100.0,
                        o.height().unwrap_or(0.0) * 100.0
                    ),
                    StyleCategory::Openings,
                    level.id,
                );
            }
            for f in &level.data.fixtures {
                record(
                    format!("{}: {}", StyleCategory::Fixtures.label(), f.kind.label()),
                    StyleCategory::Fixtures,
                    level.id,
                );
            }
            for r in &level.data.rooms {
                record(
                    format!("{}: {}", StyleCategory::Rooms.label(), r.display_name()),
                    StyleCategory::Rooms,
                    level.id,
                );
            }
        }

        counts
            .into_iter()
            .map(
                |(type_key, (category, instance_count, floors))| TypeCatalogEntry {
                    type_key,
                    category,
                    instance_count,
                    floors_count: floors.len().max(1),
                },
            )
            .collect()
    }

    /// Reads a type-scoped parameter value directly by `type_key` for the Type Catalog UI.
    pub fn type_catalog_value(&self, type_key: &str, guid: &str) -> Option<&ParamValue> {
        self.parameters
            .type_values
            .iter()
            .find(|v| v.type_key == type_key && v.guid == guid)
            .map(|v| &v.value)
    }

    /// Sets (or clears) a type-scoped parameter by `type_key`, updating every matching
    /// element across all storeys. Returns the number of instances affected.
    pub fn set_type_catalog_parameter(
        &mut self,
        type_key: &str,
        param_name: &str,
        raw: &str,
    ) -> Result<usize, String> {
        let def = self
            .parameters
            .by_name(param_name)
            .ok_or_else(|| format!("Parâmetro \"{param_name}\" não existe."))?
            .clone();
        if def.scope != ParamScope::Type {
            return Err(format!(
                "\"{}\" é parâmetro de instância; o Catálogo de Tipos edita parâmetros de tipo.",
                def.name
            ));
        }
        let clear = raw.trim().is_empty();
        let value = if clear {
            None
        } else {
            Some(def.kind.parse(raw)?)
        };
        self.parameters
            .type_values
            .retain(|v| !(v.type_key == type_key && v.guid == def.guid));
        if let Some(value) = value {
            self.parameters.type_values.push(TypeValue {
                type_key: type_key.to_owned(),
                guid: def.guid,
                value,
            });
        }
        let affected = self
            .type_catalog()
            .into_iter()
            .find(|e| e.type_key == type_key)
            .map(|e| e.instance_count)
            .unwrap_or(0);
        Ok(affected)
    }

    /// Sets (or, with an empty text, clears) parameter `name` on `element`
    /// — on all its type when the parameter is a type parameter.
    pub fn set_custom_parameter(
        &mut self,
        element: Element,
        name: &str,
        raw: &str,
    ) -> Result<(), String> {
        let def = self
            .parameters
            .by_name(name)
            .ok_or(format!("Parâmetro \"{name}\" não existe."))?
            .clone();
        if !self.element_exists(element) {
            return Err("Elemento não encontrado.".to_owned());
        }
        if !def.applies_to(self.element_style_category(element)) {
            return Err(format!(
                "O parâmetro \"{}\" não vale para {}.",
                def.name,
                self.element_style_category(element).label().to_lowercase()
            ));
        }
        let clear = raw.trim().is_empty();
        let value = if clear {
            None
        } else {
            Some(def.kind.parse(raw)?)
        };
        match def.scope {
            ParamScope::Instance => {
                self.parameters
                    .instance_values
                    .retain(|v| !(v.element == element && v.guid == def.guid));
                if let Some(value) = value {
                    self.parameters.instance_values.push(InstanceValue {
                        element,
                        guid: def.guid,
                        value,
                    });
                }
            }
            ParamScope::Type => {
                let key = self.element_type_key(element).ok_or("Elemento sem tipo.")?;
                self.parameters
                    .type_values
                    .retain(|v| !(v.type_key == key && v.guid == def.guid));
                if let Some(value) = value {
                    self.parameters.type_values.push(TypeValue {
                        type_key: key,
                        guid: def.guid,
                        value,
                    });
                }
            }
        }
        Ok(())
    }

    /// Every custom parameter that applies to `element`, with its value.
    pub fn custom_parameters_of(
        &self,
        element: Element,
    ) -> Vec<(ParameterDef, Option<ParamValue>)> {
        let category = self.element_style_category(element);
        self.parameters
            .definitions
            .iter()
            .filter(|def| def.applies_to(category))
            .map(|def| (def.clone(), self.custom_parameter_value(element, &def.name)))
            .collect()
    }

    /// The values as CSV: element id; element GUID; parameter; value.
    pub fn parameter_values_csv(&self) -> String {
        let mut out = String::from("elemento_id;elemento_guid;parametro;guid_parametro;valor\n");
        for value in &self.parameters.instance_values {
            let Some(def) = self.parameters.by_guid(&value.guid) else {
                continue;
            };
            let guid = self
                .guids
                .element_guid(value.element.id())
                .map(Guid::to_uuid_string)
                .unwrap_or_default();
            out.push_str(&format!(
                "{};{};{};{};{}\n",
                value.element.id(),
                guid,
                def.name.replace(';', ","),
                def.guid,
                value.value.as_text().replace(';', ",")
            ));
        }
        out
    }

    /// Reads values back from CSV (id or GUID of the element; parameter by
    /// name or GUID); returns how many were set.
    pub fn import_parameter_values_csv(&mut self, csv: &str) -> Result<usize, String> {
        let mut count = 0;
        for (index, line) in csv.lines().enumerate() {
            let fields: Vec<&str> = line.split(';').map(str::trim).collect();
            if index == 0 && fields.first().is_some_and(|f| f.starts_with("elemento")) {
                continue;
            }
            if fields.len() < 3 || line.trim().is_empty() {
                continue;
            }
            let element_id = if fields.len() >= 5 && !fields[1].is_empty() {
                Guid::parse(fields[1]).and_then(|guid| self.guids.find_element_id(guid))
            } else {
                self.guids.resolve_element_ref(fields[0])
            };
            let Some(element) = element_id.and_then(|id| {
                self.elements()
                    .into_iter()
                    .find(|element| element.id() == id)
            }) else {
                return Err(format!("Linha {}: elemento não encontrado.", index + 1));
            };
            let (name, value) = if fields.len() >= 5 {
                let name = self
                    .parameters
                    .by_guid(fields[3])
                    .map(|def| def.name.clone())
                    .unwrap_or_else(|| fields[2].to_owned());
                (name, fields[4])
            } else {
                (fields[1].to_owned(), fields[2])
            };
            self.set_custom_parameter(element, &name, value)
                .map_err(|error| format!("Linha {}: {error}", index + 1))?;
            count += 1;
        }
        Ok(count)
    }

    /// Sets the project information and writes it into every title block.
    pub fn set_project_information(&mut self, info: ProjectInformation) {
        if !info.work.trim().is_empty() {
            self.name = info.work.trim().to_owned();
        }
        let fill = |block: &mut super::sheet::TitleBlock| {
            block.client = info.client.clone();
            block.address = info.address.clone();
            block.author = info.author.clone();
            block.registration = info.registration.clone();
            block.date = info.date.clone();
            if !info.revision.trim().is_empty() {
                block.revision = info.revision.clone();
            }
            block.permit_number = info.permit_number.clone();
        };
        fill(&mut self.sheet.title_block);
        for sheet in &mut self.sheet_set.sheets {
            fill(&mut sheet.layout.title_block);
        }
        self.info = info;
    }

    /// Drops values of elements that are gone.
    pub fn prune_parameters(&mut self) {
        if self.parameters.instance_values.is_empty() {
            return;
        }
        let existing: std::collections::HashSet<Element> = self.elements().into_iter().collect();
        self.parameters
            .instance_values
            .retain(|value| existing.contains(&value.element));
    }

    /// A note's text with its `{param:Name}` tags filled from the element
    /// it points at (a callout's target) or stands on.
    pub fn note_text<'a>(
        &self,
        note: &'a super::notes::AnnotationNote,
    ) -> std::borrow::Cow<'a, str> {
        if !note.text.contains("{param:") {
            return std::borrow::Cow::Borrowed(&note.text);
        }
        let at = match note.kind {
            super::notes::NoteKind::Callout { target } => target,
            _ => note.position,
        };
        let element = self
            .nearest_opening(at, 0.6)
            .map(Element::Opening)
            .or_else(|| {
                self.fixtures
                    .iter()
                    .find(|fixture| {
                        let (low, high) = fixture.bounds();
                        at.x >= low.x && at.x <= high.x && at.y >= low.y && at.y <= high.y
                    })
                    .map(|fixture| Element::Fixture(fixture.id))
            })
            .or_else(|| self.nearest_wall(at, 0.6).map(|(id, _)| Element::Wall(id)))
            .or_else(|| self.room_at(at).map(Element::Room));
        std::borrow::Cow::Owned(self.fill_parameter_tags(&note.text, element))
    }

    /// `{param:Name}` in a text replaced by `element`'s value.
    pub fn fill_parameter_tags(&self, text: &str, element: Option<Element>) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("{param:") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 7..];
            let Some(end) = after.find('}') else {
                out.push_str(&rest[start..]);
                return out;
            };
            let name = &after[..end];
            let value = element
                .and_then(|element| self.element_parameter(element, name))
                .map(|value| value.as_text())
                .unwrap_or_else(|| "—".to_owned());
            out.push_str(&value);
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    fn house_with_parameters() -> Project {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project
            .parameters
            .define(ParameterDef {
                guid: String::new(),
                name: "Código SINAPI".to_owned(),
                kind: ParamKind::Text,
                scope: ParamScope::Type,
                categories: vec![StyleCategory::Walls],
                group: "Orçamento".to_owned(),
                description: String::new(),
                formula: String::new(),
            })
            .unwrap();
        project
            .parameters
            .define(ParameterDef {
                guid: String::new(),
                name: "Resistência ao fogo".to_owned(),
                kind: ParamKind::Integer,
                scope: ParamScope::Instance,
                categories: Vec::new(),
                group: String::new(),
                description: String::new(),
                formula: String::new(),
            })
            .unwrap();
        project
    }

    #[test]
    fn type_values_are_shared_and_instance_values_are_each_elements() {
        let mut project = house_with_parameters();
        let walls: Vec<Element> = project.walls.iter().map(|w| Element::Wall(w.id)).collect();
        project
            .set_custom_parameter(walls[0], "Código SINAPI", "87495")
            .unwrap();
        // Every wall of the same block shares the type value.
        assert_eq!(
            project.element_parameter(walls[2], "código sinapi"),
            Some(ParamValue::Text("87495".to_owned()))
        );
        project
            .set_custom_parameter(walls[1], "Resistência ao fogo", "60")
            .unwrap();
        assert_eq!(
            project.element_parameter(walls[1], "Resistência ao fogo"),
            Some(ParamValue::Number(60.0))
        );
        assert_eq!(
            project.element_parameter(walls[0], "Resistência ao fogo"),
            None
        );
        assert!(
            project
                .set_custom_parameter(walls[1], "Resistência ao fogo", "6,5")
                .is_err()
        );
        let room = Element::Room(project.rooms[0].id);
        assert!(
            project
                .set_custom_parameter(room, "Código SINAPI", "1")
                .is_err()
        );
        // A view filter reads custom parameters too.
        let filter = crate::domain::graphics::ViewFilter {
            id: 1,
            name: "Com resistência".to_owned(),
            categories: Vec::new(),
            rules: vec![crate::domain::graphics::FilterRule {
                parameter: "Resistência ao fogo".to_owned(),
                op: crate::domain::graphics::FilterOp::GreaterOrEqual,
                value: "30".to_owned(),
            }],
        };
        assert!(project.element_matches_filter(walls[1], &filter));
        assert!(!project.element_matches_filter(walls[0], &filter));
        // Tags show the value.
        assert_eq!(
            project.fill_parameter_tags("RF {param:Resistência ao fogo} min", Some(walls[1])),
            "RF 60 min"
        );
        // Names of Trazo's own parameters are taken.
        assert!(
            project
                .parameters
                .define(ParameterDef {
                    guid: String::new(),
                    name: "Material".to_owned(),
                    kind: ParamKind::Text,
                    scope: ParamScope::Instance,
                    categories: Vec::new(),
                    group: String::new(),
                    description: String::new(),
                    formula: String::new(),
                })
                .is_err()
        );
    }

    #[test]
    fn dictionaries_round_trip_merge_and_purge() {
        let mut project = house_with_parameters();
        let json = project.parameters.dictionary_json().unwrap();
        let dictionary = parse_dictionary(&json).unwrap();
        assert_eq!(dictionary.parameters.len(), 2);
        let mut other = ProjectParameters::default();
        let summary = other.merge(&dictionary).unwrap();
        assert_eq!(summary.added, 2);
        // The same GUIDs mean the same parameters.
        assert_eq!(
            other.definitions[0].guid,
            project.parameters.definitions[0].guid
        );
        let again = other.merge(&dictionary).unwrap();
        assert_eq!((again.added, again.updated), (0, 2));
        assert!(
            other
                .merge(&Dictionary {
                    format: "outro".to_owned(),
                    version: 1,
                    parameters: Vec::new(),
                })
                .is_err()
        );
        // Unused definitions go.
        assert_eq!(project.parameters.purge_unused(), 2);

        let revit = "# This is a Revit shared parameter file.\n*META\tVERSION\tMINVERSION\nMETA\t2\t1\n*GROUP\tID\tNAME\nGROUP\t1\tIdentity\n*PARAM\tGUID\tNAME\tDATATYPE\tDATACATEGORY\tGROUP\tVISIBLE\tDESCRIPTION\tUSERMODIFIABLE\nPARAM\t3f6c1b2a-1d2e-4f50-8a9b-0c1d2e3f4a5b\tFire Rating\tINTEGER\t\t1\t1\tMinutes\t1\n";
        let shared = parse_revit_shared_parameters(revit).unwrap();
        assert_eq!(shared.parameters[0].name, "Fire Rating");
        assert_eq!(shared.parameters[0].kind, ParamKind::Integer);
        assert_eq!(shared.parameters[0].group, "Identity");
        assert!(parse_revit_shared_parameters("nada").is_err());
    }

    #[test]
    fn values_travel_as_csv_and_project_information_fills_the_title_blocks() {
        let mut project = house_with_parameters();
        let wall = Element::Wall(project.walls[0].id);
        project
            .set_custom_parameter(wall, "Resistência ao fogo", "90")
            .unwrap();
        let csv = project.parameter_values_csv();
        assert!(csv.contains(";Resistência ao fogo;"));
        project
            .set_custom_parameter(wall, "Resistência ao fogo", "")
            .unwrap();
        assert_eq!(project.import_parameter_values_csv(&csv).unwrap(), 1);
        assert_eq!(
            project.element_parameter(wall, "Resistência ao fogo"),
            Some(ParamValue::Number(90.0))
        );

        project.set_project_information(ProjectInformation {
            work: "Casa da família".to_owned(),
            client: "Maria".to_owned(),
            permit_number: "2026/1234".to_owned(),
            registration: "CAU A12345-6".to_owned(),
            ..ProjectInformation::default()
        });
        assert_eq!(project.name, "Casa da família");
        assert_eq!(project.sheet.title_block.permit_number, "2026/1234");
        assert_eq!(project.sheet.title_block.client, "Maria");
    }

    #[test]
    fn csv_import_uses_element_guid_before_conflicting_numeric_id() {
        let mut project = house_with_parameters();
        let first = Element::Wall(project.walls[0].id);
        let second = Element::Wall(project.walls[1].id);
        let second_guid = project.guid_of(second.id()).unwrap().to_uuid_string();
        let parameter_guid = project
            .parameters
            .by_name("Resistência ao fogo")
            .unwrap()
            .guid
            .clone();
        let header = "elemento_id;elemento_guid;parametro;guid_parametro;valor\n";
        let csv = format!(
            "{header}{};{second_guid};Resistência ao fogo;{parameter_guid};75\n",
            first.id()
        );
        assert_eq!(project.import_parameter_values_csv(&csv).unwrap(), 1);
        assert_eq!(
            project.element_parameter(first, "Resistência ao fogo"),
            None
        );
        assert_eq!(
            project.element_parameter(second, "Resistência ao fogo"),
            Some(ParamValue::Number(75.0))
        );

        let missing_guid = Guid::NIL.to_uuid_string();
        let bad_csv = format!(
            "{header}{};{missing_guid};Resistência ao fogo;{parameter_guid};90\n",
            first.id()
        );
        assert!(project.import_parameter_values_csv(&bad_csv).is_err());
        assert_eq!(
            project.element_parameter(first, "Resistência ao fogo"),
            None
        );
    }

    #[test]
    fn formula_parameters_bind_to_walls_openings_and_type_catalog_spans_floors() {
        let mut project = house_with_parameters();
        let wall_id = project.walls[0].id;
        let door_id = project
            .add_opening_sized(
                wall_id,
                crate::domain::model::OpeningKind::Door,
                0.5,
                Some(0.90),
            )
            .unwrap();
        // Formula-driven wall concrete/masonry volume parameter
        project
            .parameters
            .define(ParameterDef {
                guid: String::new(),
                name: "Volume Calculado".to_owned(),
                kind: ParamKind::Volume,
                scope: ParamScope::Instance,
                categories: vec![StyleCategory::Walls],
                group: "Quantitativo".to_owned(),
                description: String::new(),
                formula: "Comprimento * Altura * Espessura".to_owned(),
            })
            .unwrap();
        // Formula-driven opening area parameter
        project
            .parameters
            .define(ParameterDef {
                guid: String::new(),
                name: "Area Vao".to_owned(),
                kind: ParamKind::Area,
                scope: ParamScope::Instance,
                categories: vec![StyleCategory::Openings],
                group: "Esquadrias".to_owned(),
                description: String::new(),
                formula: "Largura * Altura".to_owned(),
            })
            .unwrap();

        let wall_vol =
            match project.custom_parameter_value(Element::Wall(wall_id), "Volume Calculado") {
                Some(ParamValue::Number(v)) => v,
                other => panic!("expected computed volume, got {other:?}"),
            };
        let expected_vol = project.walls[0].length()
            * project.walls[0].height_m.unwrap_or(project.wall_height)
            * project.walls[0].thickness();
        assert!((wall_vol - expected_vol).abs() < 1e-4);

        let door_area = match project.custom_parameter_value(Element::Opening(door_id), "Area Vao")
        {
            Some(ParamValue::Number(a)) => a,
            other => panic!("expected opening area, got {other:?}"),
        };
        assert!((door_area - 0.90 * 2.10).abs() < 1e-2);

        // Multi-storey Type Catalog spans active + inactive floors and updates all instances at once
        let _ground = project.ensure_default_floor();
        let _upper = project.add_floor("1º Pavimento", true, true);
        let catalog = project.type_catalog();
        let wall_entry = catalog
            .iter()
            .find(|e| e.category == StyleCategory::Walls)
            .expect("wall type entry");
        assert_eq!(wall_entry.floors_count, 2);
        assert_eq!(wall_entry.instance_count, 8);

        let affected = project
            .set_type_catalog_parameter(&wall_entry.type_key, "Código SINAPI", "103324")
            .unwrap();
        assert_eq!(affected, 8);
        let upper_wall = Element::Wall(project.walls[0].id);
        assert_eq!(
            project.custom_parameter_value(upper_wall, "Código SINAPI"),
            Some(ParamValue::Text("103324".to_owned()))
        );
    }
}
