//! Line weights (T-13): sixteen pens whose width on paper depends on the
//! drawing scale, plus pen 0, the hairline. A plan printed at 1:50 and at
//! 1:100 uses the same pens; each prints at the width its scale asks for.

use serde::{Deserialize, Serialize};

/// How many numbered pens there are (1 to 16; 0 is the hairline).
pub const PEN_COUNT: usize = 16;
/// The scales a pen has its own width for (denominators).
pub const SCALE_COLUMNS: [f64; 8] = [10.0, 20.0, 25.0, 50.0, 75.0, 100.0, 200.0, 500.0];
/// The column the reference widths belong to (1:50).
pub const REFERENCE_COLUMN: usize = 3;
/// Pen 0: the thinnest line a printer draws, at every scale.
pub const HAIRLINE_MM: f64 = 0.05;
/// No pen is drawn thinner or wider than this, in millimetres.
const MIN_MM: f64 = 0.05;
const MAX_MM: f64 = 10.0;

/// The widths at 1:50 (ISO 128 / NBR 8403 series, extended to 16 pens).
const BASE_MM: [f64; PEN_COUNT] = [
    0.13, 0.18, 0.20, 0.25, 0.35, 0.50, 0.70, 1.00, 1.20, 1.40, 1.70, 2.00, 2.40, 2.80, 3.20, 4.00,
];
/// How much wider (larger scales) or thinner (smaller scales) each column is.
const SCALE_FACTORS: [f64; 8] = [2.0, 1.4, 1.25, 1.0, 0.85, 0.71, 0.5, 0.35];

/// Width in millimetres of every pen at every scale column.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PenTable {
    pub widths: Vec<[f64; 8]>,
}

impl Default for PenTable {
    fn default() -> Self {
        let widths = BASE_MM
            .iter()
            .map(|base| {
                let mut row = [0.0; 8];
                for (cell, factor) in row.iter_mut().zip(SCALE_FACTORS) {
                    *cell = ((base * factor * 100.0).round() / 100.0).max(0.09);
                }
                row
            })
            .collect();
        Self { widths }
    }
}

/// "1:50", "1:100"... for a scale column.
pub fn column_label(column: usize) -> String {
    format!(
        "1:{:.0}",
        SCALE_COLUMNS[column.min(SCALE_COLUMNS.len() - 1)]
    )
}

/// The column whose scale is nearest `denominator` (compared in ratio).
pub fn column_for(denominator: f64) -> usize {
    let target = if denominator.is_finite() && denominator > 0.0 {
        denominator.ln()
    } else {
        50f64.ln()
    };
    SCALE_COLUMNS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (a.ln() - target).abs().total_cmp(&(b.ln() - target).abs()))
        .map(|(index, _)| index)
        .unwrap_or(REFERENCE_COLUMN)
}

impl PenTable {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Width of `pen` (0 to 16) at the scale `1:denominator`, in mm.
    pub fn width(&self, pen: u8, denominator: f64) -> f64 {
        if pen == 0 {
            return HAIRLINE_MM;
        }
        let row = usize::from(pen.min(PEN_COUNT as u8)) - 1;
        self.widths
            .get(row)
            .map(|row| row[column_for(denominator)])
            .unwrap_or(HAIRLINE_MM)
    }

    /// Width of `pen` at the reference scale 1:50.
    pub fn reference(&self, pen: u8) -> f64 {
        self.width(pen, SCALE_COLUMNS[REFERENCE_COLUMN])
    }

    /// Sets `pen`'s width at scale column `column`.
    pub fn set(&mut self, pen: u8, column: usize, mm: f64) -> Result<(), String> {
        if pen == 0 || usize::from(pen) > PEN_COUNT {
            return Err("As penas vão de 1 a 16 (a 0 é a linha fina, fixa).".to_owned());
        }
        if column >= SCALE_COLUMNS.len() {
            return Err("Escala da tabela de penas inválida.".to_owned());
        }
        if !mm.is_finite() || !(MIN_MM..=MAX_MM).contains(&mm) {
            return Err("A espessura da pena deve ficar entre 0,05 mm e 10 mm.".to_owned());
        }
        if self.widths.len() != PEN_COUNT {
            *self = Self::default();
        }
        self.widths[usize::from(pen) - 1][column] = (mm * 1000.0).round() / 1000.0;
        Ok(())
    }

    /// A table read from a file keeps 16 pens of sane widths.
    pub fn sanitized(mut self) -> Self {
        if self.widths.len() != PEN_COUNT {
            return Self::default();
        }
        for row in &mut self.widths {
            for cell in row.iter_mut() {
                if !cell.is_finite() {
                    *cell = 0.25;
                }
                *cell = cell.clamp(MIN_MM, MAX_MM);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pens_print_thinner_at_smaller_scales_and_match_abnt_at_1_50() {
        let pens = PenTable::default();
        // The ABNT preset's widths are pens 1, 3 and 5 at 1:50.
        assert_eq!(pens.width(5, 50.0), 0.35);
        assert_eq!(pens.width(3, 50.0), 0.20);
        assert_eq!(pens.width(1, 50.0), 0.13);
        assert!(pens.width(5, 100.0) < pens.width(5, 50.0));
        assert!(pens.width(5, 20.0) > pens.width(5, 50.0));
        assert_eq!(pens.width(0, 100.0), HAIRLINE_MM);
        // 1:60 reads the 1:50 column, 1:150 the 1:100 or 1:200 one.
        assert_eq!(column_for(60.0), 3);
        assert_eq!(column_for(1000.0), 7);
        assert_eq!(column_label(5), "1:100");

        let mut edited = pens.clone();
        edited.set(5, column_for(100.0), 0.5).unwrap();
        assert_eq!(edited.width(5, 100.0), 0.5);
        assert!(edited.set(17, 0, 0.3).is_err());
        assert!(edited.set(2, 0, f64::NAN).is_err());
        assert!(!edited.is_default());
        let damaged = PenTable {
            widths: vec![[0.2; 8]],
        }
        .sanitized();
        assert!(damaged.is_default());
    }
}
