//! Procedural curtain walls (T-23): a wall made of a grid of panels held by
//! mullions instead of masonry. The grid runs along the wall and up it by a
//! rule (fixed distance, flexible with a maximum spacing, or a uniform
//! number of parts); grid lines can be removed to merge panels; each panel
//! is glass, opaque, a door or empty; corner mullions appear where two
//! curtain walls meet. Everything is computed from a few numbers, so a
//! glazed façade is one element, not thousands of loose pieces, and its
//! glass area and metres of mullion come out on their own.

use serde::{Deserialize, Serialize};

use super::{
    geometry::JOIN_TOLERANCE,
    model::{Project, Wall},
};

/// How grid lines are spaced along one direction.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "regra", rename_all = "snake_case")]
pub enum GridRule {
    /// Every `spacing_m` from the start; the remainder goes at the end.
    Fixed { spacing_m: f64 },
    /// Equal parts no wider than `max_m`.
    Flexible { max_m: f64 },
    /// `count` equal parts.
    Uniform { count: u32 },
}

impl GridRule {
    /// The grid line positions strictly inside `0..length`.
    pub fn positions(self, length: f64) -> Vec<f64> {
        if !length.is_finite() || length <= 0.0 {
            return Vec::new();
        }
        let parts = match self {
            GridRule::Fixed { spacing_m } => {
                if !spacing_m.is_finite() || spacing_m <= 0.05 {
                    return Vec::new();
                }
                let mut out = Vec::new();
                let mut at = spacing_m;
                while at < length - 1e-6 && out.len() < 500 {
                    out.push(at);
                    at += spacing_m;
                }
                return out;
            }
            GridRule::Flexible { max_m } => {
                if !max_m.is_finite() || max_m <= 0.05 {
                    return Vec::new();
                }
                ((length / max_m) - 1e-9).ceil().max(1.0) as u32
            }
            GridRule::Uniform { count } => count.clamp(1, 500),
        };
        (1..parts)
            .map(|i| length * f64::from(i) / f64::from(parts))
            .collect()
    }

    pub fn validate(self) -> Result<(), String> {
        match self {
            GridRule::Fixed { spacing_m } | GridRule::Flexible { max_m: spacing_m } => {
                if !spacing_m.is_finite() || !(0.1..=20.0).contains(&spacing_m) {
                    return Err("O espaçamento da grade vai de 0,10 m a 20 m.".to_owned());
                }
            }
            GridRule::Uniform { count } => {
                if !(1..=200).contains(&count) {
                    return Err("A grade uniforme tem de 1 a 200 partes.".to_owned());
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelKind {
    #[default]
    Glass,
    Opaque,
    Door,
    Empty,
}

impl PanelKind {
    pub fn label(self) -> &'static str {
        match self {
            PanelKind::Glass => "Vidro",
            PanelKind::Opaque => "Opaco",
            PanelKind::Door => "Porta",
            PanelKind::Empty => "Vazio",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_lowercase().as_str() {
            "vidro" | "glass" => Some(PanelKind::Glass),
            "opaco" | "opaque" => Some(PanelKind::Opaque),
            "porta" | "door" => Some(PanelKind::Door),
            "vazio" | "empty" => Some(PanelKind::Empty),
            _ => None,
        }
    }
}

/// One panel of the grid with its own kind.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PanelOverride {
    pub column: usize,
    pub row: usize,
    pub kind: PanelKind,
}

/// How two curtain walls meet at a corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurtainJoin {
    /// One mullion runs through, the other stops against it.
    #[default]
    Butt,
    /// Both mullions are cut on the bisector.
    Mitre,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurtainSpec {
    pub vertical: GridRule,
    pub horizontal: GridRule,
    /// Mullion section across the wall and through it, metres.
    pub mullion_width_m: f64,
    pub mullion_depth_m: f64,
    #[serde(default = "yes")]
    pub corner_mullions: bool,
    #[serde(default)]
    pub panel: PanelKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<PanelOverride>,
    /// Vertical / horizontal grid lines taken out (their panels merge).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_vertical: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_horizontal: Vec<usize>,
    #[serde(default)]
    pub join: CurtainJoin,
}

fn yes() -> bool {
    true
}

impl Default for CurtainSpec {
    fn default() -> Self {
        Self {
            vertical: GridRule::Flexible { max_m: 1.2 },
            horizontal: GridRule::Fixed { spacing_m: 2.2 },
            mullion_width_m: 0.05,
            mullion_depth_m: 0.10,
            corner_mullions: true,
            panel: PanelKind::Glass,
            overrides: Vec::new(),
            removed_vertical: Vec::new(),
            removed_horizontal: Vec::new(),
            join: CurtainJoin::Butt,
        }
    }
}

/// A panel of the computed grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurtainPanel {
    pub column: usize,
    pub row: usize,
    /// Along the wall and up it, metres.
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    pub kind: PanelKind,
}

impl CurtainPanel {
    pub fn area(&self) -> f64 {
        (self.x1 - self.x0) * (self.y1 - self.y0)
    }
}

/// The grid of a curtain wall and what it takes to build.
#[derive(Clone, Debug, PartialEq)]
pub struct CurtainLayout {
    /// Vertical grid lines along the wall (without the two ends).
    pub columns: Vec<f64>,
    /// Horizontal grid lines up the wall (without bottom and top).
    pub rows: Vec<f64>,
    pub panels: Vec<CurtainPanel>,
    pub glass_m2: f64,
    pub opaque_m2: f64,
    pub doors: usize,
    /// Metres of mullion and transom, ends and corners included.
    pub mullion_m: f64,
    pub corner_mullions: usize,
}

impl CurtainSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.vertical.validate()?;
        self.horizontal.validate()?;
        for size in [self.mullion_width_m, self.mullion_depth_m] {
            if !size.is_finite() || !(0.01..=0.5).contains(&size) {
                return Err("Os montantes têm de 1 cm a 50 cm.".to_owned());
            }
        }
        Ok(())
    }

    /// The grid on a wall `length` long and `height` high.
    pub fn layout(&self, length: f64, height: f64, corners: usize) -> CurtainLayout {
        let keep = |lines: Vec<f64>, removed: &[usize]| -> Vec<f64> {
            lines
                .into_iter()
                .enumerate()
                .filter(|(index, _)| !removed.contains(index))
                .map(|(_, at)| at)
                .collect()
        };
        let columns = keep(self.vertical.positions(length), &self.removed_vertical);
        let rows = keep(self.horizontal.positions(height), &self.removed_horizontal);
        let xs: Vec<f64> = std::iter::once(0.0)
            .chain(columns.iter().copied())
            .chain(std::iter::once(length))
            .collect();
        let ys: Vec<f64> = std::iter::once(0.0)
            .chain(rows.iter().copied())
            .chain(std::iter::once(height))
            .collect();
        let mut panels = Vec::new();
        for (column, pair) in xs.windows(2).enumerate() {
            for (row, band) in ys.windows(2).enumerate() {
                let kind = self
                    .overrides
                    .iter()
                    .find(|o| o.column == column && o.row == row)
                    .map(|o| o.kind)
                    .unwrap_or(self.panel);
                panels.push(CurtainPanel {
                    column,
                    row,
                    x0: pair[0],
                    x1: pair[1],
                    y0: band[0],
                    y1: band[1],
                    kind,
                });
            }
        }
        let area = |kind: PanelKind| {
            panels
                .iter()
                .filter(|p| p.kind == kind)
                .map(CurtainPanel::area)
                .sum::<f64>()
        };
        // Doors span from the floor: a door panel replaces the panels above it
        // only in its own row here; it counts once.
        let doors = panels.iter().filter(|p| p.kind == PanelKind::Door).count();
        let mullion_m = (columns.len() + 2) as f64 * height
            + (rows.len() + 2) as f64 * length
            + corners as f64 * height;
        CurtainLayout {
            glass_m2: area(PanelKind::Glass),
            opaque_m2: area(PanelKind::Opaque),
            doors,
            mullion_m,
            corner_mullions: corners,
            columns,
            rows,
            panels,
        }
    }
}

impl Project {
    /// The curtain walls meeting this one at its ends (each corner counted
    /// once, on the wall with the smaller id).
    fn curtain_corners(&self, wall: &Wall) -> usize {
        let Some(spec) = &wall.shape.curtain else {
            return 0;
        };
        if !spec.corner_mullions {
            return 0;
        }
        [wall.start, wall.end]
            .iter()
            .filter(|end| {
                self.walls.iter().any(|other| {
                    other.id != wall.id
                        && other.shape.curtain.is_some()
                        && other.id > wall.id
                        && (other.start.near(**end, JOIN_TOLERANCE)
                            || other.end.near(**end, JOIN_TOLERANCE))
                })
            })
            .count()
    }

    /// The grid of curtain wall `id`.
    pub fn curtain_layout(&self, id: u64) -> Option<CurtainLayout> {
        let wall = self.walls.iter().find(|w| w.id == id)?;
        let spec = wall.shape.curtain.as_ref()?;
        Some(spec.layout(
            wall.true_length(),
            wall.mean_height(self.wall_height),
            self.curtain_corners(wall),
        ))
    }

    /// Makes wall `id` a curtain wall (or masonry again, `None`).
    pub fn set_curtain(&mut self, id: u64, spec: Option<CurtainSpec>) -> Result<(), String> {
        if let Some(spec) = &spec {
            spec.validate()?;
        }
        let wall = self
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or("Parede não encontrada.")?;
        wall.shape.curtain = spec;
        Ok(())
    }

    /// Sets one panel's kind (`None` back to the wall's default).
    pub fn set_curtain_panel(
        &mut self,
        id: u64,
        column: usize,
        row: usize,
        kind: Option<PanelKind>,
    ) -> Result<(), String> {
        let layout = self
            .curtain_layout(id)
            .ok_or("A parede não é uma fachada cortina.")?;
        if !layout
            .panels
            .iter()
            .any(|p| p.column == column && p.row == row)
        {
            return Err(format!("Não há painel na coluna {column}, linha {row}."));
        }
        let wall = self
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .ok_or("Parede não encontrada.")?;
        let Some(spec) = wall.shape.curtain.as_mut() else {
            return Err("A parede não é uma fachada cortina.".to_owned());
        };
        spec.overrides
            .retain(|o| !(o.column == column && o.row == row));
        if let Some(kind) = kind {
            spec.overrides.push(PanelOverride { column, row, kind });
        }
        Ok(())
    }

    /// Every curtain wall's glass, opaque panels, doors and mullion metres.
    pub fn curtain_takeoff(&self) -> Vec<(u64, CurtainLayout)> {
        self.walls
            .iter()
            .filter(|w| w.shape.curtain.is_some())
            .filter_map(|w| self.curtain_layout(w.id).map(|layout| (w.id, layout)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn grid_rules_space_the_lines() {
        assert_eq!(
            GridRule::Fixed { spacing_m: 1.5 }.positions(4.0),
            vec![1.5, 3.0]
        );
        assert_eq!(
            GridRule::Uniform { count: 4 }.positions(4.0),
            vec![1.0, 2.0, 3.0]
        );
        // 5 m with panels up to 1,2 m: five equal parts of 1 m.
        assert_eq!(
            GridRule::Flexible { max_m: 1.2 }.positions(5.0),
            vec![1.0, 2.0, 3.0, 4.0]
        );
        assert!(GridRule::Uniform { count: 0 }.validate().is_err());
    }

    #[test]
    fn a_glazed_facade_with_a_door_is_one_element_and_counts_its_glass() {
        let mut project = Project::default();
        let id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(6.0, 0.0))
            .unwrap();
        let spec = CurtainSpec {
            vertical: GridRule::Uniform { count: 4 },
            horizontal: GridRule::Uniform { count: 2 },
            ..CurtainSpec::default()
        };
        project.set_curtain(id, Some(spec)).unwrap();
        let layout = project.curtain_layout(id).unwrap();
        assert_eq!(layout.panels.len(), 8);
        let total = 6.0 * project.wall_height;
        assert!((layout.glass_m2 - total).abs() < 1e-9);
        // A door in the bottom of the second bay.
        project
            .set_curtain_panel(id, 1, 0, Some(PanelKind::Door))
            .unwrap();
        let layout = project.curtain_layout(id).unwrap();
        assert_eq!(layout.doors, 1);
        assert!(layout.glass_m2 < total);
        // Taking a vertical line out merges two bays.
        if let Some(spec) = project
            .walls
            .iter_mut()
            .find(|w| w.id == id)
            .and_then(|w| w.shape.curtain.as_mut())
        {
            spec.removed_vertical.push(0);
        }
        assert_eq!(project.curtain_layout(id).unwrap().panels.len(), 6);
        // Mullions: 3 inner + 2 ends up, 1 inner + 2 edges along (no corner).
        let h = project.wall_height;
        let layout = project.curtain_layout(id).unwrap();
        assert!((layout.mullion_m - ((2 + 2) as f64 * h + 3.0 * 6.0)).abs() < 1e-9);
        assert!(
            project
                .set_curtain_panel(id, 9, 9, Some(PanelKind::Opaque))
                .is_err()
        );

        // A second curtain wall at the corner adds one corner mullion.
        let other = project
            .add_wall(Point::new(6.0, 0.0), Point::new(6.0, 4.0))
            .unwrap();
        project
            .set_curtain(other, Some(CurtainSpec::default()))
            .unwrap();
        assert_eq!(project.curtain_layout(id).unwrap().corner_mullions, 1);
        assert_eq!(project.curtain_takeoff().len(), 2);
    }
}
