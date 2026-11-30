//! Comfort and building performance simulations (Section G / Milestone M8):
//! - `#130` Sun path and shadows on the lot (`solar`)
//! - `#131` Thermal performance — NBR 15575 simplified method & NBR 15220 (`thermal`)

pub mod solar;
pub mod thermal;

use serde::{Deserialize, Serialize};

use solar::SolarSettings;
use thermal::ThermalSettings;

/// Persisted comfort & performance simulation settings for a [`crate::domain::model::Project`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComfortSettings {
    /// Sun path & shadow study configuration (#130).
    #[serde(default, skip_serializing_if = "SolarSettings::is_default")]
    pub solar: SolarSettings,
    /// NBR 15575 / NBR 15220 thermal performance settings (#131).
    #[serde(default, skip_serializing_if = "ThermalSettings::is_default")]
    pub thermal: ThermalSettings,
}

impl ComfortSettings {
    pub fn is_default(&self) -> bool {
        self.solar.is_default() && self.thermal.is_default()
    }
}
