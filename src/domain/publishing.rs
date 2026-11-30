//! Print sets and the publisher (T-20): named sets of sheets, each with the
//! formats it goes out in and the pattern its files are named by
//! (`{NumeroPrancha}_{NomePrancha}_R{Revisao}_{Data}`), plus the package
//! items of the whole work (memorial, quantities spreadsheet). Presets go
//! in and out as XML. Exports can also be limited to a region of the plan.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::{element::Element, geometry::Point, model::Project, sheet_set::SheetItem};

/// The default file name pattern.
pub const DEFAULT_NAMING: &str = "{NumeroPrancha}_{NomePrancha}_R{Revisao}_{Data}";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishFormat {
    /// Vector PDF of each sheet.
    Pdf,
    /// Archival PDF/A-2b of each sheet (XMP, sRGB output intent).
    PdfA,
    Svg,
    /// The plan of each sheet's floor as DXF.
    Dxf,
    /// The construction quantities as `.xlsx` (once per package).
    QuantitiesXlsx,
    /// The technical memorial as PDF (once per package).
    Memorial,
}

impl PublishFormat {
    pub const ALL: [PublishFormat; 6] = [
        PublishFormat::Pdf,
        PublishFormat::PdfA,
        PublishFormat::Svg,
        PublishFormat::Dxf,
        PublishFormat::QuantitiesXlsx,
        PublishFormat::Memorial,
    ];

    pub fn key(self) -> &'static str {
        match self {
            PublishFormat::Pdf => "pdf",
            PublishFormat::PdfA => "pdfa",
            PublishFormat::Svg => "svg",
            PublishFormat::Dxf => "dxf",
            PublishFormat::QuantitiesXlsx => "quantitativos_xlsx",
            PublishFormat::Memorial => "memorial",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PublishFormat::Pdf => "PDF",
            PublishFormat::PdfA => "PDF/A-2b",
            PublishFormat::Svg => "SVG",
            PublishFormat::Dxf => "DXF",
            PublishFormat::QuantitiesXlsx => "Quantitativos (XLSX)",
            PublishFormat::Memorial => "Memorial (PDF)",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.trim().to_lowercase();
        Self::ALL.into_iter().find(|format| format.key() == key)
    }

    /// Whether the format makes one file per sheet (else one per package).
    pub fn per_sheet(self) -> bool {
        matches!(
            self,
            PublishFormat::Pdf | PublishFormat::PdfA | PublishFormat::Svg | PublishFormat::Dxf
        )
    }

    pub fn extension(self) -> &'static str {
        match self {
            PublishFormat::Pdf | PublishFormat::PdfA | PublishFormat::Memorial => "pdf",
            PublishFormat::Svg => "svg",
            PublishFormat::Dxf => "dxf",
            PublishFormat::QuantitiesXlsx => "xlsx",
        }
    }
}

/// How the sheets are coloured on paper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    #[default]
    Color,
    Grayscale,
    BlackWhite,
}

impl ColorMode {
    pub fn key(self) -> &'static str {
        match self {
            ColorMode::Color => "cor",
            ColorMode::Grayscale => "cinza",
            ColorMode::BlackWhite => "preto_branco",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_lowercase().as_str() {
            "cor" | "color" => Some(ColorMode::Color),
            "cinza" | "escala_de_cinza" | "grayscale" => Some(ColorMode::Grayscale),
            "preto_branco" | "pb" | "black_white" => Some(ColorMode::BlackWhite),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrintSet {
    pub id: u64,
    pub name: String,
    /// Sheets of the set (ids in the sheet set); empty means every sheet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sheets: Vec<u64>,
    pub formats: Vec<PublishFormat>,
    #[serde(default = "default_naming")]
    pub naming: String,
    #[serde(default)]
    pub color: ColorMode,
}

fn default_naming() -> String {
    DEFAULT_NAMING.to_owned()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Publishing {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<PrintSet>,
}

impl Publishing {
    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }

    pub fn add_set(&mut self, mut set: PrintSet) -> Result<u64, String> {
        if set.name.trim().is_empty() {
            return Err("Dê um nome ao conjunto de impressão.".to_owned());
        }
        if set.formats.is_empty() {
            return Err("Escolha pelo menos um formato.".to_owned());
        }
        validate_naming(&set.naming)?;
        if self.sets.len() >= 64 {
            return Err("O projeto já tem 64 conjuntos de impressão.".to_owned());
        }
        set.id = self.sets.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let id = set.id;
        self.sets.push(set);
        Ok(id)
    }

    pub fn remove_set(&mut self, id: u64) -> bool {
        let before = self.sets.len();
        self.sets.retain(|set| set.id != id);
        self.sets.len() < before
    }
}

const TOKENS: [&str; 6] = [
    "NumeroPrancha",
    "CodigoPrancha",
    "NomePrancha",
    "Revisao",
    "Data",
    "Projeto",
];

/// Refuses patterns with unknown tokens or that name nothing.
pub fn validate_naming(pattern: &str) -> Result<(), String> {
    if pattern.trim().is_empty() {
        return Err("O padrão de nome está vazio.".to_owned());
    }
    let mut rest = pattern;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let end = after
            .find('}')
            .ok_or("Falta fechar uma chave } no padrão de nome.")?;
        let token = &after[..end];
        if !TOKENS.contains(&token) {
            return Err(format!(
                "Token desconhecido {{{token}}}; use {}.",
                TOKENS.map(|t| format!("{{{t}}}")).join(", ")
            ));
        }
        rest = &after[end + 1..];
    }
    Ok(())
}

/// A file name safe on Windows, Linux and macOS.
pub fn safe_file_name(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_owned();
    if trimmed.is_empty() {
        "arquivo".to_owned()
    } else {
        trimmed.chars().take(120).collect()
    }
}

/// The file name of `sheet` by `pattern` (without extension).
pub fn sheet_file_name(pattern: &str, project: &Project, sheet: &SheetItem, date: &str) -> String {
    let revision = sheet
        .latest_revision_code()
        .trim_start_matches(['R', 'r'])
        .to_owned();
    let title = if sheet.title.trim().is_empty() {
        sheet.content.label().to_owned()
    } else {
        sheet.title.trim().to_owned()
    };
    let filled = pattern
        .replace("{NumeroPrancha}", &sheet.number)
        .replace("{CodigoPrancha}", &sheet.code)
        .replace("{NomePrancha}", &title)
        .replace("{Revisao}", &revision)
        .replace("{Data}", date)
        .replace("{Projeto}", &project.name);
    safe_file_name(&filled)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The print sets as an XML preset file.
pub fn presets_xml(sets: &[PrintSet]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<conjuntos_impressao versao=\"1\">\n",
    );
    for set in sets {
        let sheets: Vec<String> = set.sheets.iter().map(u64::to_string).collect();
        let formats: Vec<&str> = set.formats.iter().map(|f| f.key()).collect();
        let _ = writeln!(
            out,
            "  <conjunto nome=\"{}\" pranchas=\"{}\" formatos=\"{}\" nome_arquivo=\"{}\" cor=\"{}\"/>",
            escape(&set.name),
            sheets.join(","),
            formats.join(","),
            escape(&set.naming),
            set.color.key()
        );
    }
    out.push_str("</conjuntos_impressao>\n");
    out
}

/// Reads print sets from an XML preset file.
pub fn parse_presets_xml(xml: &str) -> Result<Vec<PrintSet>, String> {
    let root = super::codes::xml::parse_xml_root(xml)?;
    if root.tag != "conjuntos_impressao" {
        return Err("O arquivo não é um preset de conjuntos de impressão do Trazo.".to_owned());
    }
    let mut sets = Vec::new();
    for node in root.children.iter().filter(|node| node.tag == "conjunto") {
        let attr = |key: &str| node.attrs.get(key).cloned().unwrap_or_default();
        let formats = attr("formatos")
            .split(',')
            .filter(|f| !f.trim().is_empty())
            .map(|f| PublishFormat::from_key(f).ok_or(format!("Formato desconhecido: {f}.")))
            .collect::<Result<Vec<_>, _>>()?;
        let sheets = attr("pranchas")
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .map(|s| {
                s.trim()
                    .parse::<u64>()
                    .map_err(|_| format!("Prancha inválida: {s}."))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let naming = {
            let raw = attr("nome_arquivo");
            if raw.trim().is_empty() {
                default_naming()
            } else {
                raw
            }
        };
        validate_naming(&naming)?;
        sets.push(PrintSet {
            id: 0,
            name: attr("nome"),
            sheets,
            formats,
            naming,
            color: ColorMode::from_key(&attr("cor")).unwrap_or_default(),
        });
    }
    if sets.is_empty() {
        return Err("Nenhum <conjunto> no preset.".to_owned());
    }
    Ok(sets)
}

/// Recolours every `#rrggbb` of an SVG for grey or black-and-white paper
/// (white stays white).
pub fn recolor_svg(svg: &str, mode: ColorMode) -> String {
    if mode == ColorMode::Color {
        return svg.to_owned();
    }
    let bytes = svg.as_bytes();
    let mut out = String::with_capacity(svg.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#'
            && i + 7 <= bytes.len()
            && bytes[i + 1..i + 7].iter().all(u8::is_ascii_hexdigit)
            && !bytes.get(i + 7).is_some_and(u8::is_ascii_hexdigit)
        {
            let hex = &svg[i + 1..i + 7];
            let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or(0);
            let (r, g, b) = (channel(0), channel(2), channel(4));
            let luma =
                (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)).round() as u8;
            let value = match mode {
                ColorMode::Grayscale => luma,
                _ => {
                    if (r, g, b) == (255, 255, 255) || luma > 245 {
                        255
                    } else {
                        0
                    }
                }
            };
            let _ = write!(out, "#{value:02x}{value:02x}{value:02x}");
            i += 7;
        } else {
            let ch = svg[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

impl Project {
    /// The project limited to the rectangle between `a` and `b`: elements
    /// that touch it stay, the rest goes (`ExportRegion`).
    pub fn cropped_to(&self, a: Point, b: Point) -> Project {
        let low = Point::new(a.x.min(b.x), a.y.min(b.y));
        let high = Point::new(a.x.max(b.x), a.y.max(b.y));
        let outside: std::collections::HashSet<Element> = self
            .elements()
            .into_iter()
            .filter(|element| !matches!(element, Element::Terrain(_)))
            .filter(|element| {
                !self.element_crosses_box(*element, low, high)
                    && !self.element_in_window(*element, low, high)
            })
            .collect();
        self.without_elements(&outside)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sheet_set::SheetContent;

    #[test]
    fn file_names_follow_the_tokens_and_stay_safe() {
        let mut project = Project::default();
        project.name = "Casa".to_owned();
        let base = project.sheet.clone();
        let id = project
            .sheet_set
            .add_sheet("Planta / térreo", SheetContent::FloorPlan, &base);
        let sheet = project
            .sheet_set
            .sheets
            .iter()
            .find(|s| s.id == id)
            .unwrap()
            .clone();
        let name = sheet_file_name(DEFAULT_NAMING, &project, &sheet, "2026-11-30");
        assert!(name.ends_with("_Planta - térreo_R00_2026-11-30"), "{name}");
        assert!(!name.contains('/'));
        assert!(validate_naming("{Projeto}-{CodigoPrancha}").is_ok());
        assert!(validate_naming("{Nada}").is_err());
        assert!(validate_naming("{Data").is_err());
    }

    #[test]
    fn presets_round_trip_as_xml_and_sets_validate() {
        let set = PrintSet {
            id: 1,
            name: "Prefeitura & obra".to_owned(),
            sheets: vec![2, 3],
            formats: vec![
                PublishFormat::PdfA,
                PublishFormat::Dxf,
                PublishFormat::Memorial,
            ],
            naming: DEFAULT_NAMING.to_owned(),
            color: ColorMode::Grayscale,
        };
        let xml = presets_xml(std::slice::from_ref(&set));
        let back = parse_presets_xml(&xml).unwrap();
        assert_eq!(back[0].name, set.name);
        assert_eq!(back[0].formats, set.formats);
        assert_eq!(back[0].sheets, set.sheets);
        assert_eq!(back[0].color, ColorMode::Grayscale);
        assert!(parse_presets_xml("<outro/>").is_err());
        let mut publishing = Publishing::default();
        assert!(
            publishing
                .add_set(PrintSet {
                    formats: Vec::new(),
                    ..set.clone()
                })
                .is_err()
        );
        assert_eq!(publishing.add_set(set).unwrap(), 1);
    }

    #[test]
    fn colour_modes_turn_colours_grey_or_black_and_keep_white() {
        let svg = "<rect fill=\"#2878d2\" stroke=\"#ffffff\"/><text fill=\"#1d2836\">#abc</text>";
        let grey = recolor_svg(svg, ColorMode::Grayscale);
        assert!(grey.contains("fill=\"#") && !grey.contains("#2878d2"));
        assert!(grey.contains("#ffffff"));
        let bw = recolor_svg(svg, ColorMode::BlackWhite);
        assert!(bw.contains("fill=\"#000000\"") && bw.contains("stroke=\"#ffffff\""));
        assert!(bw.contains(">#abc<"));
        assert_eq!(recolor_svg(svg, ColorMode::Color), svg);
    }

    #[test]
    fn a_region_keeps_what_touches_it() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project
            .add_room(Point::new(10.0, 0.0), Point::new(13.0, 3.0), "Edícula")
            .unwrap();
        let cropped = project.cropped_to(Point::new(-1.0, -1.0), Point::new(5.0, 4.0));
        assert_eq!(cropped.rooms.len(), 1);
        assert_eq!(cropped.walls.len(), 4);
    }
}
