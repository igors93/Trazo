//! Geometry used by the project model and the editor, plus display/input
//! unit settings, User Coordinate System (UCS) transforms, and geometric
//! tolerances.

use serde::{Deserialize, Serialize};

pub use trazo_geometry::{
    EPSILON, POINT_TOLERANCE, Point, cdt, distance_to_segment, interior_box, line_intersection,
    nearest_point_on_segment, polygon_area, polygon_centroid, polygon_contains_point,
    polygon_is_simple, polygon_perimeter, round_to_resolution, simplify_polygon,
    triangulate_polygon,
};

pub const GRID_METERS: f64 = 0.25;
pub const WALL_THICKNESS_METERS: f64 = 0.12;

/// Wall ends closer than this are joined (a centimetre).
pub const JOIN_TOLERANCE: f64 = 0.01;

pub fn format_meters(value: f64) -> String {
    format!("{value:.2} m").replace('.', ",")
}

/// Architectural display and input length unit.
///
/// The model always stores metres internally in `f64`; `LengthUnit` controls
/// how lengths, areas, rulers, and coordinates are presented and typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LengthUnit {
    Millimetres,
    Centimetres,
    #[default]
    Metres,
    Inches,
    Feet,
}

impl LengthUnit {
    pub const ALL: [LengthUnit; 5] = [
        LengthUnit::Millimetres,
        LengthUnit::Centimetres,
        LengthUnit::Metres,
        LengthUnit::Inches,
        LengthUnit::Feet,
    ];

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Millimetres => "mm",
            Self::Centimetres => "cm",
            Self::Metres => "m",
            Self::Inches => "in",
            Self::Feet => "ft",
        }
    }

    #[allow(dead_code)]
    pub fn area_symbol(self) -> &'static str {
        match self {
            Self::Millimetres | Self::Centimetres | Self::Metres => "m²",
            Self::Inches | Self::Feet => "ft²",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Millimetres => "Milímetros (mm)",
            Self::Centimetres => "Centímetros (cm)",
            Self::Metres => "Metros (m)",
            Self::Inches => "Polegadas (in)",
            Self::Feet => "Pés (ft)",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mm" | "millimetres" | "millimeters" | "milimetros" | "milímetros" => {
                Some(Self::Millimetres)
            }
            "cm" | "centimetres" | "centimeters" | "centimetros" | "centímetros" => {
                Some(Self::Centimetres)
            }
            "m" | "metres" | "meters" | "metros" => Some(Self::Metres),
            "in" | "inch" | "inches" | "pol" | "polegadas" | "\"" => Some(Self::Inches),
            "ft" | "foot" | "feet" | "pe" | "pes" | "pés" | "'" => Some(Self::Feet),
            _ => None,
        }
    }

    /// Metres per one unit of `self`.
    pub fn metres_per_unit(self) -> f64 {
        match self {
            Self::Millimetres => 0.001,
            Self::Centimetres => 0.01,
            Self::Metres => 1.0,
            Self::Inches => 0.0254,
            Self::Feet => 0.3048,
        }
    }

    pub fn convert_from_metres(self, metres: f64) -> f64 {
        metres / self.metres_per_unit()
    }

    pub fn to_metres(self, value: f64) -> f64 {
        value * self.metres_per_unit()
    }

    pub fn default_precision(self) -> u8 {
        match self {
            Self::Millimetres => 0,
            Self::Centimetres => 1,
            Self::Metres | Self::Inches | Self::Feet => 2,
        }
    }

    pub fn uses_imperial(self) -> bool {
        matches!(self, Self::Inches | Self::Feet)
    }
}

fn default_precision() -> u8 {
    2
}

fn default_snap_tolerance_m() -> f64 {
    0.01
}

fn default_join_tolerance_m() -> f64 {
    JOIN_TOLERANCE
}

/// Project-level display units, User Coordinate System (UCS), and geometric
/// tolerances.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnitSettings {
    pub length: LengthUnit,
    #[serde(default = "default_precision")]
    pub precision: u8,
    /// Local UCS origin in world plan metres (Y-down internal frame).
    pub ucs_origin: Point,
    /// Local UCS counter-clockwise rotation angle in degrees.
    pub ucs_angle_deg: f64,
    /// Minimum snap proximity tolerance in metres (default 0.01 m = 10 mm).
    #[serde(default = "default_snap_tolerance_m")]
    pub snap_tolerance_m: f64,
    /// Wall/endpoint join tolerance in metres (default 0.01 m = 10 mm).
    #[serde(default = "default_join_tolerance_m")]
    pub join_tolerance_m: f64,
}

impl Default for UnitSettings {
    fn default() -> Self {
        Self {
            length: LengthUnit::Metres,
            precision: default_precision(),
            ucs_origin: Point::ORIGIN,
            ucs_angle_deg: 0.0,
            snap_tolerance_m: default_snap_tolerance_m(),
            join_tolerance_m: default_join_tolerance_m(),
        }
    }
}

impl UnitSettings {
    pub fn is_default(&self) -> bool {
        self.length == LengthUnit::Metres
            && self.precision == default_precision()
            && self.ucs_origin.near(Point::ORIGIN, EPSILON)
            && self.ucs_angle_deg.abs() < EPSILON
            && (self.snap_tolerance_m - default_snap_tolerance_m()).abs() < EPSILON
            && (self.join_tolerance_m - default_join_tolerance_m()).abs() < EPSILON
    }

    pub fn has_custom_ucs(&self) -> bool {
        !self.ucs_origin.near(Point::ORIGIN, EPSILON) || self.ucs_angle_deg.abs() >= EPSILON
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.precision > 4 {
            return Err("A precisão decimal vai de 0 a 4 casas.".to_owned());
        }
        if !self.ucs_origin.is_finite() || !self.ucs_angle_deg.is_finite() {
            return Err("Origem ou ângulo do sistema de coordenadas inválido.".to_owned());
        }
        if !self.snap_tolerance_m.is_finite() || !(0.001..=0.50).contains(&self.snap_tolerance_m) {
            return Err("A tolerância de captura vai de 1 mm a 500 mm.".to_owned());
        }
        if !self.join_tolerance_m.is_finite() || !(0.001..=0.10).contains(&self.join_tolerance_m) {
            return Err("A tolerância geométrica de união vai de 1 mm a 100 mm.".to_owned());
        }
        Ok(())
    }

    /// Formats a length in metres as a number in the active unit (no unit suffix).
    pub fn format_number(&self, metres: f64) -> String {
        let converted = self.length.convert_from_metres(metres);
        let clean = if converted.abs() < 10f64.powi(-(i32::from(self.precision) + 1)) {
            0.0
        } else {
            converted
        };
        let p = usize::from(self.precision.min(4));
        let formatted = format!("{clean:.p$}");
        if self.length.uses_imperial() {
            formatted
        } else {
            formatted.replace('.', ",")
        }
    }

    /// Formats a length in metres with the active unit suffix (e.g. `3,50 m`, `350,0 cm`).
    pub fn format_length(&self, metres: f64) -> String {
        format!("{} {}", self.format_number(metres), self.length.symbol())
    }

    /// Formats an area in square metres (`m²` for metric, `ft²` for imperial).
    #[allow(dead_code)]
    pub fn format_area(&self, sq_metres: f64) -> String {
        const SQ_FT_PER_SQ_M: f64 = 10.763_910_416_709_722;
        let value = if self.length.uses_imperial() {
            sq_metres * SQ_FT_PER_SQ_M
        } else {
            sq_metres
        };
        let clean = if value.abs() < 0.005 { 0.0 } else { value };
        let formatted = format!("{clean:.2}");
        if self.length.uses_imperial() {
            format!("{formatted} {}", self.length.area_symbol())
        } else {
            format!(
                "{} {}",
                formatted.replace('.', ","),
                self.length.area_symbol()
            )
        }
    }

    /// Converts a world plan point (metres, Y-down) into UCS coordinates (metres, Y-up).
    pub fn world_to_ucs(&self, world: Point) -> Point {
        let dx = world.x - self.ucs_origin.x;
        let dy_up = -(world.y - self.ucs_origin.y);
        if self.ucs_angle_deg.abs() < EPSILON {
            return Point::new(dx, dy_up);
        }
        let (sin, cos) = self.ucs_angle_deg.to_radians().sin_cos();
        Point::new(dx * cos + dy_up * sin, -dx * sin + dy_up * cos)
    }

    /// Converts UCS coordinates (metres, Y-up) back into world plan metres (Y-down).
    pub fn ucs_to_world(&self, ucs_x: f64, ucs_y_up: f64) -> Point {
        let (dx, dy_up) = if self.ucs_angle_deg.abs() < EPSILON {
            (ucs_x, ucs_y_up)
        } else {
            let (sin, cos) = self.ucs_angle_deg.to_radians().sin_cos();
            (ucs_x * cos - ucs_y_up * sin, ucs_x * sin + ucs_y_up * cos)
        };
        Point::new(self.ucs_origin.x + dx, self.ucs_origin.y - dy_up)
    }

    /// Formats a world point as UCS `X ...  Y ... <unit>` for the status bar.
    pub fn format_coords(&self, world: Point) -> String {
        let ucs = self.world_to_ucs(world);
        format!(
            "X {}  Y {} {}",
            self.format_number(ucs.x),
            self.format_number(ucs.y),
            self.length.symbol()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_unit_conversions_and_formatting_round_trip() {
        for unit in LengthUnit::ALL {
            let back = unit.to_metres(unit.convert_from_metres(2.5));
            assert!((back - 2.5).abs() < 1e-9, "{unit:?}: {back}");
            assert_eq!(LengthUnit::from_key(unit.symbol()), Some(unit));
        }
        let cm = UnitSettings {
            length: LengthUnit::Centimetres,
            precision: 1,
            ..Default::default()
        };
        assert_eq!(cm.format_length(1.25), "125,0 cm");
        let mm = UnitSettings {
            length: LengthUnit::Millimetres,
            precision: 0,
            ..Default::default()
        };
        assert_eq!(mm.format_length(1.25), "1250 mm");
        let ft = UnitSettings {
            length: LengthUnit::Feet,
            precision: 2,
            ..Default::default()
        };
        assert_eq!(ft.format_length(0.3048), "1.00 ft");
    }

    #[test]
    fn ucs_transforms_round_trip_with_origin_and_rotation() {
        let settings = UnitSettings {
            ucs_origin: Point::new(2.0, -3.0),
            ucs_angle_deg: 90.0,
            ..Default::default()
        };
        assert!(settings.has_custom_ucs());
        let world = Point::new(5.0, -7.0);
        let ucs = settings.world_to_ucs(world);
        assert!((ucs.x - 4.0).abs() < 1e-9);
        assert!((ucs.y - -3.0).abs() < 1e-9);
        let back = settings.ucs_to_world(ucs.x, ucs.y);
        assert!(back.near(world, 1e-9));
    }

    #[test]
    fn unit_settings_validation_rejects_out_of_range_tolerances() {
        let mut s = UnitSettings::default();
        assert!(s.validate().is_ok());
        s.snap_tolerance_m = 0.0001;
        assert!(s.validate().is_err());
        s.snap_tolerance_m = 0.01;
        s.join_tolerance_m = 0.5;
        assert!(s.validate().is_err());
    }
}
