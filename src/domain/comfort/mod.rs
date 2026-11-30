//! Comfort and building performance simulations (Section G / Milestone M8):
//! - `#130` Sun path and shadows on the lot (`solar`)
//! - `#131` Thermal performance — NBR 15575 simplified method & NBR 15220 (`thermal`)
//! - `#132` Natural lighting and ventilation ratios per room (`daylight`)
//! - `#133` Acoustic estimate of walls and floors — NBR 15575-3 / 15575-4 (`acoustic`)
//! - `#134` Residential energy use estimate & photovoltaic offset (`energy`)

pub mod acoustic;
pub mod daylight;
pub mod energy;
pub mod solar;
pub mod thermal;

use serde::{Deserialize, Serialize};

use acoustic::AcousticSettings;
use daylight::DaylightSettings;
use energy::EnergySettings;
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
    /// Natural lighting & ventilation ratio overlay settings (#132).
    #[serde(default, skip_serializing_if = "DaylightSettings::is_default")]
    pub daylight: DaylightSettings,
    /// NBR 15575-3 / 15575-4 acoustic estimate settings (#133).
    #[serde(default, skip_serializing_if = "AcousticSettings::is_default")]
    pub acoustic: AcousticSettings,
    /// Residential energy consumption & PV offset settings (#134).
    #[serde(default, skip_serializing_if = "EnergySettings::is_default")]
    pub energy: EnergySettings,
}

impl ComfortSettings {
    pub fn is_default(&self) -> bool {
        self.solar.is_default()
            && self.thermal.is_default()
            && self.daylight.is_default()
            && self.acoustic.is_default()
            && self.energy.is_default()
    }
}
