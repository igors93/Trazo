//! First-class persistent Structural Axes / Grid Lines (`1, 2, 3…` / `A, B, C…`):
//! numbered/lettered head bubbles, exact intersection queries for OSNAP,
//! column locking when axes move, and automatic inter-axis associative dimensions.

use serde::{Deserialize, Serialize};

use super::{
    dimensions::{DimensionAnchor, DimensionKind},
    fixtures::FixtureKind,
    geometry::{Point, distance_to_segment, line_intersection},
    model::Project,
};

fn default_true() -> bool {
    true
}

/// A persistent architectural / structural reference grid line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructuralAxis {
    pub id: u64,
    /// Short head-bubble identifier (e.g. `"1"`, `"2"`, `"A"`, `"B"`).
    pub label: String,
    pub start: Point,
    pub end: Point,
    #[serde(default = "default_true")]
    pub bubble_start: bool,
    #[serde(default = "default_true")]
    pub bubble_end: bool,
    /// When true, columns aligned on this axis stay locked and move with it.
    #[serde(default = "default_true")]
    pub lock_columns: bool,
}

impl StructuralAxis {
    pub fn is_vertical(&self) -> bool {
        (self.start.x - self.end.x).abs() <= 0.02 && (self.start.y - self.end.y).abs() > 0.10
    }

    pub fn is_horizontal(&self) -> bool {
        (self.start.y - self.end.y).abs() <= 0.02 && (self.start.x - self.end.x).abs() > 0.10
    }

    pub fn length(&self) -> f64 {
        self.start.distance(self.end)
    }
}

/// Zero-based alphabetic grid label (`0 -> "A"`, `25 -> "Z"`, `26 -> "AA"`).
pub fn letter_label(mut index: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// Zero-based numeric grid label (`0 -> "1"`, `1 -> "2"`, …).
pub fn number_label(index: usize) -> String {
    (index + 1).to_string()
}

/// Clusters sorted coordinates within `tolerance` into sorted representative averages.
fn cluster_coords(mut values: Vec<f64>, tolerance: f64) -> Vec<f64> {
    if values.is_empty() {
        return Vec::new();
    }
    values.sort_by(f64::total_cmp);
    let mut clusters: Vec<(f64, usize)> = Vec::new();
    for v in values {
        if let Some(last) = clusters.last_mut() {
            let mean = last.0 / last.1 as f64;
            if (v - mean).abs() <= tolerance {
                last.0 += v;
                last.1 += 1;
                continue;
            }
        }
        clusters.push((v, 1));
    }
    clusters
        .into_iter()
        .map(|(sum, count)| (sum / count as f64 * 1000.0).round() / 1000.0)
        .collect()
}

impl Project {
    /// Adds a persistent structural axis line with head bubbles.
    pub fn add_structural_axis(
        &mut self,
        label: &str,
        start: Point,
        end: Point,
    ) -> Result<u64, String> {
        let label = label.trim().to_owned();
        if label.is_empty() {
            return Err("Informe o identificador do eixo (ex.: 1, A).".to_owned());
        }
        if !start.is_finite() || !end.is_finite() {
            return Err("O eixo estrutural precisa ter pelo menos 0,50 m.".to_owned());
        }
        let id = self.structural_axes.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        let axis = StructuralAxis {
            id,
            label,
            start: start.rounded(),
            end: end.rounded(),
            bubble_start: true,
            bubble_end: true,
            lock_columns: true,
        };
        if axis.length() < 0.50 {
            return Err("O eixo estrutural precisa ter pelo menos 0,50 m.".to_owned());
        }
        self.structural_axes.push(axis);
        Ok(id)
    }

    pub fn delete_structural_axis(&mut self, id: u64) -> bool {
        let before = self.structural_axes.len();
        self.structural_axes.retain(|a| a.id != id);
        self.structural_axes.len() < before
    }

    /// Moves a structural axis by `delta`; when `lock_columns` is enabled on the axis,
    /// structural columns sitting on the axis line follow the perpendicular shift.
    /// Returns the number of locked columns moved alongside the axis.
    pub fn move_structural_axis(&mut self, id: u64, delta: Point) -> Result<usize, String> {
        let axis = self
            .structural_axes
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or("Eixo estrutural não encontrado.")?;
        let Some(dir) = axis.end.minus(axis.start).normalized() else {
            return Err("Eixo sem comprimento.".to_owned());
        };
        let normal = Point::new(-dir.y, dir.x);
        let perp_shift = normal.scaled(delta.dot(normal));
        let mut moved_columns = 0usize;
        if axis.lock_columns && perp_shift.length() > 1e-6 {
            for fixture in &mut self.fixtures {
                if fixture.kind == FixtureKind::Column
                    && distance_to_segment(fixture.center, axis.start, axis.end) <= 0.12
                {
                    fixture.center = fixture.center.translated(perp_shift).rounded();
                    moved_columns += 1;
                }
            }
        }
        if let Some(slot) = self.structural_axes.iter_mut().find(|a| a.id == id) {
            slot.start = slot.start.translated(delta).rounded();
            slot.end = slot.end.translated(delta).rounded();
        }
        Ok(moved_columns)
    }

    /// Auto-generates persistent numbered vertical (`1, 2, 3…`) and lettered
    /// horizontal (`A, B, C…`) structural axes from existing structural columns
    /// (falling back to wall endpoints when no columns exist).
    /// Returns the total number of axes created.
    pub fn generate_structural_axes(&mut self, margin_m: f64) -> usize {
        let mut pts: Vec<Point> = self
            .fixtures
            .iter()
            .filter(|f| f.kind == FixtureKind::Column)
            .map(|f| f.center)
            .collect();
        if pts.is_empty() {
            for w in &self.walls {
                pts.push(w.start);
                pts.push(w.end);
            }
        }
        if pts.is_empty() {
            return 0;
        }
        let xs = cluster_coords(pts.iter().map(|p| p.x).collect(), 0.15);
        let ys = cluster_coords(pts.iter().map(|p| p.y).collect(), 0.15);
        if xs.is_empty() || ys.is_empty() {
            return 0;
        }
        let margin = margin_m.abs().clamp(0.4, 5.0);
        let min_x = xs.first().copied().unwrap_or(0.0) - margin;
        let max_x = xs.last().copied().unwrap_or(0.0) + margin;
        let min_y = ys.first().copied().unwrap_or(0.0) - margin;
        let max_y = ys.last().copied().unwrap_or(0.0) + margin;

        self.structural_axes.clear();
        let mut added = 0usize;
        for (i, &x) in xs.iter().enumerate() {
            if self
                .add_structural_axis(&number_label(i), Point::new(x, min_y), Point::new(x, max_y))
                .is_ok()
            {
                added += 1;
            }
        }
        for (i, &y) in ys.iter().enumerate() {
            if self
                .add_structural_axis(&letter_label(i), Point::new(min_x, y), Point::new(max_x, y))
                .is_ok()
            {
                added += 1;
            }
        }
        added
    }

    /// Computes exact intersection points between pairs of structural axes
    /// (used for OSNAP Intersection snapping and column grid placement).
    pub fn structural_axis_intersections(&self) -> Vec<(Point, u64, u64)> {
        let mut out = Vec::new();
        let n = self.structural_axes.len();
        for i in 0..n {
            let a = &self.structural_axes[i];
            for j in (i + 1)..n {
                let b = &self.structural_axes[j];
                if let Some((pt, t, u)) = line_intersection(a.start, a.end, b.start, b.end)
                    && (-1e-4..=1.0 + 1e-4).contains(&t)
                    && (-1e-4..=1.0 + 1e-4).contains(&u)
                    && pt.is_finite()
                {
                    out.push((pt.rounded(), a.id, b.id));
                }
            }
        }
        out
    }

    /// Generates associative inter-axis dimensions between consecutive vertical
    /// axes and consecutive horizontal axes.
    pub fn generate_axis_dimensions(&mut self, offset_m: f64) -> usize {
        let mut verticals: Vec<(u64, f64)> = self
            .structural_axes
            .iter()
            .filter(|a| a.is_vertical())
            .map(|a| (a.id, (a.start.x + a.end.x) * 0.5))
            .collect();
        verticals.sort_by(|a, b| a.1.total_cmp(&b.1));

        let mut horizontals: Vec<(u64, f64)> = self
            .structural_axes
            .iter()
            .filter(|a| a.is_horizontal())
            .map(|a| (a.id, (a.start.y + a.end.y) * 0.5))
            .collect();
        horizontals.sort_by(|a, b| a.1.total_cmp(&b.1));

        let mut added = 0usize;
        let off = offset_m.abs().max(0.25);
        for pair in verticals.windows(2) {
            let a = DimensionAnchor::StructuralAxis {
                axis_id: pair[0].0,
                at_end: false,
            };
            let b = DimensionAnchor::StructuralAxis {
                axis_id: pair[1].0,
                at_end: false,
            };
            let exists = self.dimensions.iter().any(|d| {
                matches!(
                    d.kind,
                    DimensionKind::Aligned { a: da, b: db, .. } if (da == a && db == b) || (da == b && db == a)
                )
            });
            if !exists
                && self
                    .add_dimension(DimensionKind::Aligned { a, b, offset: -off })
                    .is_ok()
            {
                added += 1;
            }
        }
        for pair in horizontals.windows(2) {
            let a = DimensionAnchor::StructuralAxis {
                axis_id: pair[0].0,
                at_end: false,
            };
            let b = DimensionAnchor::StructuralAxis {
                axis_id: pair[1].0,
                at_end: false,
            };
            let exists = self.dimensions.iter().any(|d| {
                matches!(
                    d.kind,
                    DimensionKind::Aligned { a: da, b: db, .. } if (da == a && db == b) || (da == b && db == a)
                )
            });
            if !exists
                && self
                    .add_dimension(DimensionKind::Aligned { a, b, offset: off })
                    .is_ok()
            {
                added += 1;
            }
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_axes_generate_intersect_lock_columns_and_dimension() {
        assert_eq!(letter_label(0), "A");
        assert_eq!(letter_label(25), "Z");
        assert_eq!(letter_label(26), "AA");
        assert_eq!(number_label(0), "1");

        let mut project = Project::default();
        // Place a 2x2 grid of columns at (0,0), (4,0), (0,3), (4,3).
        for &(x, y) in &[(0.0, 0.0), (4.0, 0.0), (0.0, 3.0), (4.0, 3.0)] {
            project
                .add_fixture(FixtureKind::Column, Point::new(x, y), 0.25, 0.25, 0)
                .unwrap();
        }
        let count = project.generate_structural_axes(1.0);
        assert_eq!(count, 4); // 1, 2 and A, B
        assert_eq!(project.structural_axes[0].label, "1");
        assert_eq!(project.structural_axes[1].label, "2");
        assert_eq!(project.structural_axes[2].label, "A");
        assert_eq!(project.structural_axes[3].label, "B");

        // 2 vertical x 2 horizontal = 4 exact intersections matching columns.
        let hits = project.structural_axis_intersections();
        assert_eq!(hits.len(), 4);

        // Automatic inter-axis dimensions (1-2 = 400 cm, A-B = 300 cm).
        let dim_count = project.generate_axis_dimensions(0.35);
        assert_eq!(dim_count, 2);

        // Moving axis "2" by +0.50 m in X moves both columns on X=4.0 to X=4.5!
        let axis2_id = project.structural_axes[1].id;
        let moved_cols = project
            .move_structural_axis(axis2_id, Point::new(0.50, 0.0))
            .unwrap();
        assert_eq!(moved_cols, 2);
        let max_col_x = project
            .fixtures
            .iter()
            .map(|f| f.center.x)
            .fold(0.0_f64, f64::max);
        assert!((max_col_x - 4.5).abs() < 1e-6);

        // JSON round-trip preserves structural axes.
        let json = serde_json::to_string(&project).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.structural_axes.len(), 4);
    }
}
