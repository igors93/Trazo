//! Texts, technical notes, leader callouts and architectural symbols (north
//! arrow, floor level marks, slope arrows and entry arrows).

use serde::{Deserialize, Serialize};

use super::{
    geometry::{Point, distance_to_segment},
    model::Project,
};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "symbol", rename_all = "snake_case")]
pub enum TechnicalSymbol {
    NorthArrow,
    LevelMark { elevation_m: f64 },
    SlopeArrow { percent: f64 },
    EntryArrow,
}

impl TechnicalSymbol {
    pub fn label(self) -> &'static str {
        match self {
            TechnicalSymbol::NorthArrow => "Símbolo de Norte",
            TechnicalSymbol::LevelMark { .. } => "Cota de nível",
            TechnicalSymbol::SlopeArrow { .. } => "Caimento de piso",
            TechnicalSymbol::EntryArrow => "Seta de acesso",
        }
    }

    pub fn display_text(self) -> String {
        match self {
            TechnicalSymbol::NorthArrow => "N".to_owned(),
            TechnicalSymbol::LevelMark { elevation_m } => format_elevation(elevation_m),
            TechnicalSymbol::SlopeArrow { percent } => format!("i = {:.1}%", percent)
                .replace(".0%", "%")
                .replace('.', ","),
            TechnicalSymbol::EntryArrow => "ACESSO".to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
}

impl TextAlignment {
    pub const ALL: [TextAlignment; 3] = [
        TextAlignment::Left,
        TextAlignment::Center,
        TextAlignment::Right,
    ];

    pub fn is_left(&self) -> bool {
        *self == Self::Left
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Esquerda",
            Self::Center => "Centro",
            Self::Right => "Direita",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NoteKind {
    Text,
    Note,
    Callout {
        target: Point,
    },
    Symbol(TechnicalSymbol),
    /// Placeable multi-column table directly on the 2D floor plan.
    Table,
    /// Auto-generated Technical Symbology & Hatch Legend block.
    Legend,
}

impl NoteKind {
    pub fn label(self) -> &'static str {
        match self {
            NoteKind::Text => "Texto",
            NoteKind::Note => "Nota",
            NoteKind::Callout { .. } => "Chamada",
            NoteKind::Symbol(sym) => sym.label(),
            NoteKind::Table => "Tabela",
            NoteKind::Legend => "Legenda",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnnotationNote {
    pub id: u64,
    pub position: Point,
    pub text: String,
    pub kind: NoteKind,
    #[serde(default = "default_font_size")]
    pub font_size: f64,
    #[serde(default)]
    pub rotation_deg: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<u64>,
    /// Multi-line horizontal text alignment (`Left`, `Center`, `Right`).
    #[serde(default, skip_serializing_if = "TextAlignment::is_left")]
    pub align: TextAlignment,
    /// Draw a rectangular border box around technical text notes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bordered: bool,
    /// Optional storey ID making `LevelMark` auto-sync with that floor's elevation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_floor_id: Option<u64>,
    /// Table rows (row 0 = header) when `kind == NoteKind::Table`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub table_rows: Vec<Vec<String>>,
}

fn default_font_size() -> f64 {
    12.0
}

/// A callout's leader, as on construction sheets: from the place it points
/// at to a short horizontal shoulder that ends `gap` beside the text, on the
/// side the place is on. `text` is the text's left and right edge and
/// `middle` the height of its first line, all in one frame (canvas pixels,
/// sheet millimetres or plan metres).
pub fn leader_path(
    place: (f64, f64),
    text: (f64, f64),
    middle: f64,
    gap: f64,
    shoulder: f64,
) -> [(f64, f64); 3] {
    let (left, right) = text;
    let (end, knee) = if place.0 <= (left + right) / 2.0 {
        (left - gap, left - gap - shoulder)
    } else {
        (right + gap, right + gap + shoulder)
    };
    [place, (knee, middle), (end, middle)]
}

pub fn format_elevation(elevation_m: f64) -> String {
    if elevation_m.abs() < 0.0005 {
        "±0,00".to_owned()
    } else if elevation_m > 0.0 {
        format!("+{elevation_m:.2}").replace('.', ",")
    } else {
        format!("{elevation_m:.2}").replace('.', ",")
    }
}

/// Formats an azimuth angle (0° = North, clockwise) as a surveyor quadrant bearing
/// such as `N 45°00' E` or `S 12°30' W`.
pub fn format_quadrant_bearing(azimuth_deg: f64) -> String {
    let az = azimuth_deg.rem_euclid(360.0);
    let (ns, ew, angle) = if az <= 90.0 {
        ('N', 'E', az)
    } else if az <= 180.0 {
        ('S', 'E', 180.0 - az)
    } else if az <= 270.0 {
        ('S', 'W', az - 180.0)
    } else {
        ('N', 'W', 360.0 - az)
    };
    let total_min = (angle * 60.0).round() as u32;
    let deg = total_min / 60;
    let min = total_min % 60;
    format!("{ns} {deg:02}°{min:02}' {ew}")
}

impl Project {
    pub fn add_note(&mut self, position: Point, text: &str, kind: NoteKind) -> Result<u64, String> {
        if !position.is_finite() {
            return Err("Posição da anotação inválida.".to_owned());
        }
        let content = match kind {
            NoteKind::Symbol(sym) if text.trim().is_empty() => sym.display_text(),
            NoteKind::Legend if text.trim().is_empty() => "LEGENDA TÉCNICA".to_owned(),
            NoteKind::Table if text.trim().is_empty() => "TABELA".to_owned(),
            _ => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    return Err("Digite um texto para a anotação.".to_owned());
                }
                trimmed.to_owned()
            }
        };
        if let NoteKind::Callout { target } = kind
            && !target.is_finite()
        {
            return Err("Alvo da chamada inválido.".to_owned());
        }
        let id = self.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        self.notes.push(AnnotationNote {
            id,
            position: position.rounded(),
            text: content,
            kind,
            font_size: default_font_size(),
            rotation_deg: 0.0,
            layer_id: self.active_layer_id,
            align: TextAlignment::Left,
            bordered: false,
            linked_floor_id: None,
            table_rows: Vec::new(),
        });
        Ok(id)
    }

    /// Resolves live display text for an annotation note, syncing associative
    /// `LevelMark`s with their linked storey elevation when configured.
    pub fn effective_note_text(&self, note: &AnnotationNote) -> String {
        if matches!(
            note.kind,
            NoteKind::Symbol(TechnicalSymbol::LevelMark { .. })
        ) && let Some(floor_id) = note.linked_floor_id
            && let Some(floor) = self.floors.levels.iter().find(|f| f.id == floor_id)
        {
            return format_elevation(floor.elevation_m);
        }
        self.note_text(note).into_owned()
    }

    /// Adds an associative level mark linked to `floor_id` (or the active floor).
    pub fn add_level_mark_for_floor(
        &mut self,
        position: Point,
        floor_id: Option<u64>,
    ) -> Result<u64, String> {
        let resolved_id = floor_id.or(self.floors.active_floor_id);
        let elevation_m = resolved_id
            .and_then(|fid| self.floors.levels.iter().find(|f| f.id == fid))
            .map(|f| f.elevation_m)
            .unwrap_or(0.0);
        let id = self.add_note(
            position,
            "",
            NoteKind::Symbol(TechnicalSymbol::LevelMark { elevation_m }),
        )?;
        if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
            note.linked_floor_id = resolved_id;
        }
        Ok(id)
    }

    /// Places a bordered multi-column table directly on the 2D floor plan.
    pub fn add_table_note(
        &mut self,
        position: Point,
        title: &str,
        rows: Vec<Vec<String>>,
    ) -> Result<u64, String> {
        if rows.is_empty() {
            return Err("A tabela precisa de pelo menos uma linha.".to_owned());
        }
        let id = self.add_note(position, title, NoteKind::Table)?;
        if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
            note.table_rows = rows;
            note.bordered = true;
        }
        Ok(id)
    }

    /// Places an auto-generated Technical Symbology & Hatch Legend on the plan.
    pub fn add_legend_note(&mut self, position: Point, title: &str) -> Result<u64, String> {
        let id = self.add_note(position, title, NoteKind::Legend)?;
        if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
            note.bordered = true;
        }
        Ok(id)
    }

    /// Updates multi-line text alignment, border box, and optional font size.
    pub fn update_note_style(
        &mut self,
        id: u64,
        align: TextAlignment,
        bordered: bool,
        font_size: Option<f64>,
    ) -> Result<(), String> {
        let note = self
            .notes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or("Anotação não encontrada.")?;
        note.align = align;
        note.bordered = bordered;
        if let Some(fs) = font_size {
            note.font_size = fs.clamp(6.0, 72.0);
        }
        Ok(())
    }

    /// Derives live Technical Symbology & Hatch Legend entries `(label, rgb_swatch)`
    /// from the walls, openings, room fills/hatches, and symbols currently in the project.
    pub fn legend_entries(&self) -> Vec<(String, [u8; 3])> {
        let mut entries = Vec::new();
        if !self.walls.is_empty() {
            let has_ext = self
                .walls
                .iter()
                .any(|w| w.role == super::wall_layers::WallRole::Exterior);
            if has_ext {
                entries.push(("Parede externa (envoltória)".to_owned(), [29, 40, 54]));
            }
            entries.push(("Alvenaria / vedação interna".to_owned(), [64, 78, 96]));
        }
        if self.openings.iter().any(|o| o.kind.is_door()) {
            entries.push(("Portas e acessos".to_owned(), [45, 55, 72]));
        }
        if self
            .openings
            .iter()
            .any(|o| o.kind == super::model::OpeningKind::Window)
        {
            entries.push(("Janelas e esquadrias".to_owned(), [40, 120, 210]));
        }
        for room in &self.rooms {
            if let Some(fill) = &room.fill
                && let Some(bg) = fill.background
            {
                let label = format!("Piso / Zona: {}", room.display_name());
                if !entries.iter().any(|(l, _)| l == &label) {
                    entries.push((label, bg));
                }
            } else if let Some(hatch) = &room.hatch {
                let label = format!("Hachura: {}", hatch.pattern.label());
                if !entries.iter().any(|(l, _)| l == &label) {
                    entries.push((label, hatch.color));
                }
            }
        }
        if entries.is_empty() {
            entries.push(("Planta baixa arquitetônica".to_owned(), [29, 40, 54]));
        }
        entries
    }

    /// Annotates every edge of the terrain/lot boundary with its bearing (azimuth)
    /// and formatted length along the edge.
    pub fn annotate_lot_edges(&mut self) -> Result<Vec<u64>, String> {
        let outline = self
            .terrain
            .as_ref()
            .map(|t| t.outline())
            .ok_or("Defina o terreno antes de anotar as divisas.")?;
        if outline.len() < 3 {
            return Err("O terreno precisa de pelo menos 3 vértices.".to_owned());
        }
        let mut created = Vec::new();
        let n = outline.len();
        for i in 0..n {
            let a = outline[i];
            let b = outline[(i + 1) % n];
            let len = a.distance(b);
            if len < 0.05 {
                continue;
            }
            let dx = b.x - a.x;
            // Plan Y points south (down); azimuth 0° = North (-Y), clockwise toward East (+X).
            let dy_north = -(b.y - a.y);
            let azimuth_deg = dx.atan2(dy_north).to_degrees().rem_euclid(360.0);
            let bearing = format_quadrant_bearing(azimuth_deg);
            let len_txt = self.units.format_length(len);
            let label = format!("{len_txt} ({bearing})");
            let mid = a.midpoint(b);
            let mut rot_deg = (b.y - a.y).atan2(dx).to_degrees();
            if rot_deg > 90.0 {
                rot_deg -= 180.0;
            } else if rot_deg < -90.0 {
                rot_deg += 180.0;
            }
            if let Ok(id) = self.add_note(mid, &label, NoteKind::Text) {
                if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
                    note.rotation_deg = rot_deg;
                    note.align = TextAlignment::Center;
                    note.font_size = 10.5;
                }
                created.push(id);
            }
        }
        Ok(created)
    }

    pub fn update_note_text(&mut self, id: u64, text: &str) -> Result<(), String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("O texto não pode ficar vazio.".to_owned());
        }
        let note = self
            .notes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or("Anotação não encontrada.")?;
        note.text = trimmed.to_owned();
        Ok(())
    }

    pub fn move_note(&mut self, id: u64, delta: Point) -> bool {
        let Some(note) = self.notes.iter_mut().find(|n| n.id == id) else {
            return false;
        };
        note.position = note.position.translated(delta).rounded();
        if let NoteKind::Callout { target } = &mut note.kind {
            *target = target.translated(delta).rounded();
        }
        true
    }

    pub fn delete_note(&mut self, id: u64) -> bool {
        let before = self.notes.len();
        self.notes.retain(|n| n.id != id);
        self.notes.len() < before
    }

    #[allow(dead_code)]
    pub fn note_at(&self, point: Point, tolerance: f64) -> Option<u64> {
        self.notes.iter().rev().find_map(|note| {
            let near_pos = note.position.distance(point) <= tolerance.max(0.35);
            let near_leader = match note.kind {
                NoteKind::Callout { target } => {
                    distance_to_segment(point, note.position, target) <= tolerance
                }
                _ => false,
            };
            (near_pos || near_leader).then_some(note.id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leader_ends_in_a_shoulder_on_the_side_of_the_place() {
        // Text from x 10 to 30, first line at y 5.
        let below_left = leader_path((4.0, 20.0), (10.0, 30.0), 5.0, 1.0, 3.0);
        assert_eq!(below_left, [(4.0, 20.0), (6.0, 5.0), (9.0, 5.0)]);

        let right = leader_path((40.0, 9.0), (10.0, 30.0), 5.0, 1.0, 3.0);
        assert_eq!(right, [(40.0, 9.0), (34.0, 5.0), (31.0, 5.0)]);
    }

    #[test]
    fn notes_callouts_and_technical_symbols_are_created_edited_moved_and_deleted() {
        assert_eq!(format_elevation(0.0), "±0,00");
        assert_eq!(format_elevation(0.15), "+0,15");
        assert_eq!(format_elevation(-0.05), "-0,05");

        let mut project = Project::default();
        let text_id = project
            .add_note(Point::new(1.0, 1.0), "Piso porcelanato", NoteKind::Text)
            .unwrap();
        let callout_id = project
            .add_note(
                Point::new(3.0, 2.0),
                "Ralo linear",
                NoteKind::Callout {
                    target: Point::new(2.0, 2.0),
                },
            )
            .unwrap();
        let level_id = project
            .add_note(
                Point::new(4.0, 4.0),
                "",
                NoteKind::Symbol(TechnicalSymbol::LevelMark { elevation_m: 0.15 }),
            )
            .unwrap();
        let slope_id = project
            .add_note(
                Point::new(5.0, 4.0),
                "",
                NoteKind::Symbol(TechnicalSymbol::SlopeArrow { percent: 1.5 }),
            )
            .unwrap();

        assert_eq!(
            project
                .notes
                .iter()
                .find(|n| n.id == level_id)
                .unwrap()
                .text,
            "+0,15"
        );
        assert_eq!(
            project
                .notes
                .iter()
                .find(|n| n.id == slope_id)
                .unwrap()
                .text,
            "i = 1,5%"
        );

        assert_eq!(
            project.note_at(Point::new(2.5, 2.0), 0.15),
            Some(callout_id)
        );
        project
            .update_note_text(text_id, "Porcelanato acetinado")
            .unwrap();
        assert!(project.move_note(callout_id, Point::new(0.5, 0.0)));
        assert!(project.delete_note(text_id));
        assert_eq!(project.notes.len(), 3);
    }

    #[test]
    fn associative_level_marks_tables_legends_styles_and_lot_edges_work() {
        let mut project = Project::default();
        project.set_terrain(Point::new(0.0, 0.0), Point::new(10.0, 20.0));
        project
            .add_room(Point::new(1.0, 1.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();

        // Multi-line styled note.
        let n_id = project
            .add_note(Point::new(2.0, 2.0), "Linha 1\nLinha 2", NoteKind::Text)
            .unwrap();
        project
            .update_note_style(n_id, TextAlignment::Center, true, Some(14.0))
            .unwrap();
        let styled = project.notes.iter().find(|n| n.id == n_id).unwrap();
        assert_eq!(styled.align, TextAlignment::Center);
        assert!(styled.bordered);

        // Associative LevelMark synced to floor elevation.
        project.ensure_default_floor();
        let floor_id = project.floors.active_floor_id.unwrap();
        let lvl_id = project
            .add_level_mark_for_floor(Point::new(3.0, 3.0), Some(floor_id))
            .unwrap();
        project.floors.levels[0].elevation_m = 3.15;
        let lvl_note = project.notes.iter().find(|n| n.id == lvl_id).unwrap();
        assert_eq!(project.effective_note_text(lvl_note), "+3,15");

        // On-plan Table and auto Legend.
        let t_id = project
            .add_table_note(
                Point::new(6.0, 2.0),
                "QUADRO",
                vec![
                    vec!["Item".to_owned(), "Qtd".to_owned()],
                    vec!["P1".to_owned(), "2".to_owned()],
                ],
            )
            .unwrap();
        let l_id = project
            .add_legend_note(Point::new(6.0, 6.0), "LEGENDA")
            .unwrap();
        assert!(!project.legend_entries().is_empty());
        assert!(
            project
                .notes
                .iter()
                .any(|n| n.id == t_id && n.kind == NoteKind::Table)
        );
        assert!(
            project
                .notes
                .iter()
                .any(|n| n.id == l_id && n.kind == NoteKind::Legend)
        );

        // Lot edge bearing & length annotations.
        let lot_ids = project.annotate_lot_edges().unwrap();
        assert_eq!(lot_ids.len(), 4);
        assert_eq!(format_quadrant_bearing(45.0), "N 45°00' E");
        assert_eq!(format_quadrant_bearing(225.0), "S 45°00' W");
    }
}
