//! View range of a plan (T-13): four planes measured from the floor level.
//! What the cut plane crosses is drawn cut (poché, the cut pen); what lies
//! between the cut and the top is projection seen from below, dashed (high
//! windows, wall cabinets, the water tank, eaves); what lies between the
//! cut and the bottom is plain projection; what lies between the bottom
//! and the view depth is faded (halftone); anything else is not drawn.

use serde::{Deserialize, Serialize};

/// Planes may sit this far from the level, in metres.
const LIMIT_M: f64 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewRange {
    /// Top of the range: nothing above it shows.
    pub top_m: f64,
    /// The cut plane (1,20 m by Brazilian practice).
    pub cut_m: f64,
    /// Bottom of the primary range: the floor.
    pub bottom_m: f64,
    /// View depth: below the floor, down to here, things show faded.
    pub depth_m: f64,
}

impl Default for ViewRange {
    fn default() -> Self {
        Self {
            top_m: 3.30,
            cut_m: 1.20,
            bottom_m: 0.0,
            depth_m: -0.30,
        }
    }
}

/// Where an element falls in the view range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangeZone {
    /// Above the cut, below the top: projection drawn dashed.
    Above,
    /// Crossed by the cut plane: drawn cut.
    Cut,
    /// Below the cut, above the bottom: plain projection.
    Below,
    /// Below the bottom, above the view depth: faded.
    Depth,
    /// Outside the range: not drawn.
    Hidden,
}

impl RangeZone {
    pub fn label(self) -> &'static str {
        match self {
            RangeZone::Above => "acima do corte (tracejado)",
            RangeZone::Cut => "cortado",
            RangeZone::Below => "em projeção",
            RangeZone::Depth => "abaixo do piso (esmaecido)",
            RangeZone::Hidden => "fora do intervalo",
        }
    }
}

impl ViewRange {
    /// The reflected ceiling plan's range: cut at 2,30 m looking up.
    pub fn ceiling() -> Self {
        Self {
            top_m: 3.60,
            cut_m: 2.30,
            bottom_m: 2.30,
            depth_m: 2.30,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let planes = [self.top_m, self.cut_m, self.bottom_m, self.depth_m];
        if planes
            .iter()
            .any(|plane| !plane.is_finite() || plane.abs() > LIMIT_M)
        {
            return Err("Os planos da vista devem ficar a até 50 m do piso.".to_owned());
        }
        if !(self.depth_m <= self.bottom_m
            && self.bottom_m <= self.cut_m
            && self.cut_m <= self.top_m)
        {
            return Err(
                "A ordem dos planos é: profundidade ≤ inferior ≤ corte ≤ superior.".to_owned(),
            );
        }
        Ok(())
    }

    /// Where an element from `z_min` to `z_max` (metres above the level)
    /// falls.
    pub fn classify(&self, z_min: f64, z_max: f64) -> RangeZone {
        let (low, high) = if z_min <= z_max {
            (z_min, z_max)
        } else {
            (z_max, z_min)
        };
        if low <= self.cut_m && high >= self.cut_m {
            RangeZone::Cut
        } else if low > self.cut_m {
            if low <= self.top_m {
                RangeZone::Above
            } else {
                RangeZone::Hidden
            }
        } else if high >= self.bottom_m {
            RangeZone::Below
        } else if high >= self.depth_m {
            RangeZone::Depth
        } else {
            RangeZone::Hidden
        }
    }
}

/// A floor's own view range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorViewRange {
    pub floor_id: u64,
    pub range: ViewRange,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cut_plane_sorts_what_is_cut_seen_dashed_faded_or_hidden() {
        let range = ViewRange::default();
        range.validate().unwrap();
        // A door and a 1,10 m sill window are cut.
        assert_eq!(range.classify(0.0, 2.10), RangeZone::Cut);
        assert_eq!(range.classify(1.10, 2.10), RangeZone::Cut);
        // A bathroom window with a 1,60 m sill is above the cut: dashed.
        assert_eq!(range.classify(1.60, 2.10), RangeZone::Above);
        // A counter is seen below the cut; a footing faded; a deep pile not.
        assert_eq!(range.classify(0.0, 0.90), RangeZone::Below);
        assert_eq!(range.classify(-1.0, -0.20), RangeZone::Depth);
        assert_eq!(range.classify(-3.0, -1.0), RangeZone::Hidden);
        // The water tank over the slab is above the cut, under the top.
        assert_eq!(range.classify(2.80, 3.80), RangeZone::Above);
        assert_eq!(range.classify(4.0, 5.0), RangeZone::Hidden);

        let ceiling = ViewRange::ceiling();
        ceiling.validate().unwrap();
        assert_eq!(ceiling.classify(2.75, 2.80), RangeZone::Above);

        let wrong = ViewRange {
            cut_m: 3.0,
            top_m: 2.0,
            ..ViewRange::default()
        };
        assert!(wrong.validate().is_err());
        assert!(
            ViewRange {
                top_m: f64::NAN,
                ..ViewRange::default()
            }
            .validate()
            .is_err()
        );
    }
}
