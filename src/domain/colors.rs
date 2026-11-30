//! Named colours (T-19): the 148 CSS colours, a selection of RAL Classic
//! (approximate sRGB, for the screen and the PDF; the paint comes from the
//! RAL card) and the person's own table, imported from CSV.

use serde::{Deserialize, Serialize};

const CSS_CSV: &str = include_str!("../../data/colors/css.csv");
const RAL_CSV: &str = include_str!("../../data/colors/ral-classic.csv");

/// Where a named colour comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorSource {
    Css,
    Ral,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NamedColor {
    /// `RAL 7035`, `lightgray` or the person's name.
    pub code: String,
    #[serde(default)]
    pub name: String,
    pub rgb: [u8; 3],
    pub source: ColorSource,
}

impl NamedColor {
    pub fn hex(&self) -> String {
        let [r, g, b] = self.rgb;
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

/// `#d7d7d7` or `d7d7d7` → the colour.
pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

fn read_table(csv: &str, source: ColorSource) -> Vec<NamedColor> {
    csv.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(';').map(str::trim).collect();
            let (code, name, hex) = match fields.as_slice() {
                [code, hex] => (*code, "", *hex),
                [code, name, hex, ..] => (*code, *name, *hex),
                _ => return None,
            };
            Some(NamedColor {
                code: code.to_owned(),
                name: name.to_owned(),
                rgb: parse_hex(hex)?,
                source,
            })
        })
        .collect()
}

/// Every built-in colour: RAL first, then CSS.
pub fn builtin_colors() -> Vec<NamedColor> {
    let mut list = read_table(RAL_CSV, ColorSource::Ral);
    list.extend(read_table(CSS_CSV, ColorSource::Css));
    list
}

/// Reads the person's colour table: `name;#rrggbb` or `code;name;#rrggbb`.
pub fn parse_custom_colors(csv: &str) -> Result<Vec<NamedColor>, String> {
    let list = read_table(csv, ColorSource::Custom);
    if list.is_empty() {
        return Err("Nenhuma cor lida: use linhas nome;#rrggbb ou código;nome;#rrggbb.".to_owned());
    }
    if list.len() > 512 {
        return Err("A tabela tem mais de 512 cores.".to_owned());
    }
    Ok(list)
}

fn fold(text: &str) -> String {
    text.trim().to_lowercase().replace([' ', '-', '_'], "")
}

/// `RAL 7035`, `ral7035`, `lightgray`, a custom name or `#d7d7d7`.
pub fn resolve_color(text: &str, custom: &[NamedColor]) -> Option<[u8; 3]> {
    if let Some(rgb) = parse_hex(text) {
        return Some(rgb);
    }
    let wanted = fold(text);
    custom
        .iter()
        .cloned()
        .chain(builtin_colors())
        .find(|color| {
            fold(&color.code) == wanted || (!color.name.is_empty() && fold(&color.name) == wanted)
        })
        .map(|color| color.rgb)
}

/// Colours whose code or name contains `query`.
pub fn search_colors(query: &str, custom: &[NamedColor]) -> Vec<NamedColor> {
    let wanted = fold(query);
    custom
        .iter()
        .cloned()
        .chain(builtin_colors())
        .filter(|color| {
            wanted.is_empty()
                || fold(&color.code).contains(&wanted)
                || fold(&color.name).contains(&wanted)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_ral_and_custom_colours_resolve_by_code_name_or_hex() {
        let builtin = builtin_colors();
        assert_eq!(
            builtin
                .iter()
                .filter(|c| c.source == ColorSource::Css)
                .count(),
            148
        );
        assert!(
            builtin
                .iter()
                .filter(|c| c.source == ColorSource::Ral)
                .count()
                >= 60
        );
        assert_eq!(resolve_color("RAL 7035", &[]), Some([0xd7, 0xd7, 0xd7]));
        assert_eq!(resolve_color("ral7035", &[]), Some([0xd7, 0xd7, 0xd7]));
        assert_eq!(
            resolve_color("rebeccapurple", &[]),
            Some([0x66, 0x33, 0x99])
        );
        assert_eq!(resolve_color("#0a0b0c", &[]), Some([10, 11, 12]));
        assert_eq!(resolve_color("Cinza claro", &[]), Some([0xd7, 0xd7, 0xd7]));
        assert_eq!(resolve_color("nada", &[]), None);
        let custom =
            parse_custom_colors("Terracota da casa;#c0603a\nVerde porta;V-1;#2e7d32\n").unwrap();
        assert_eq!(custom.len(), 2);
        assert_eq!(
            resolve_color("terracota da casa", &custom),
            Some([0xc0, 0x60, 0x3a])
        );
        assert_eq!(resolve_color("V-1", &custom), Some([0x2e, 0x7d, 0x32]));
        assert!(parse_custom_colors("sem cor").is_err());
        assert!(
            search_colors("azul", &[])
                .iter()
                .any(|c| c.code == "RAL 5015")
        );
    }
}
