//! Point coordinates, vector operations and storage precision.

use serde::{Deserialize, Serialize};

/// Below this two values are numerically equal (a nanometre).
pub const EPSILON: f64 = 1e-9;
/// Stored coordinates are kept to a hundredth of a millimetre, which also
/// wipes out the noise of older single-precision files.
pub(super) const STEPS_PER_METRE: f64 = 100_000.0;
/// Points closer than this are the same point on a drawing (half a millimetre).
pub const POINT_TOLERANCE: f64 = 5e-4;

/// `value` rounded to the stored resolution.
pub fn round_to_resolution(value: f64) -> f64 {
    // Dividing by a whole number gives the double nearest the decimal value
    // (4.12 and not 4.120000000000001).
    let scaled = value * STEPS_PER_METRE;
    // At this magnitude adjacent finite floats are already much farther apart
    // than the stored resolution. Scaling must not turn a finite value into ∞.
    let rounded = if scaled.is_finite() {
        scaled.round() / STEPS_PER_METRE
    } else {
        value
    };
    // Avoid "-0" in files and on screen.
    if rounded == 0.0 { 0.0 } else { rounded }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const ORIGIN: Self = Self { x: 0.0, y: 0.0 };

    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn distance(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    /// Whether `other` is within `tolerance` metres.
    pub fn near(self, other: Self, tolerance: f64) -> bool {
        self.distance(other) <= tolerance
    }

    pub fn snapped_to(self, step: f64) -> Self {
        Self::new(
            (self.x / step).round() * step,
            (self.y / step).round() * step,
        )
    }

    pub fn translated(self, delta: Self) -> Self {
        Self::new(self.x + delta.x, self.y + delta.y)
    }

    pub fn minus(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y)
    }

    pub fn scaled(self, factor: f64) -> Self {
        Self::new(self.x * factor, self.y * factor)
    }

    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    /// The z component of the cross product of the two vectors.
    pub fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }

    pub fn length(self) -> f64 {
        self.x.hypot(self.y)
    }

    /// The unit vector in this direction, or `None` for a null vector.
    pub fn normalized(self) -> Option<Self> {
        let length = self.length();
        (length > EPSILON).then(|| self.scaled(1.0 / length))
    }

    /// The point a fraction `t` of the way to `other`.
    pub fn lerp(self, other: Self, t: f64) -> Self {
        Self::new(
            self.x + (other.x - self.x) * t,
            self.y + (other.y - self.y) * t,
        )
    }

    pub fn midpoint(self, other: Self) -> Self {
        self.lerp(other, 0.5)
    }

    /// Rounded to the stored resolution.
    pub fn rounded(self) -> Self {
        Self::new(round_to_resolution(self.x), round_to_resolution(self.y))
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}
