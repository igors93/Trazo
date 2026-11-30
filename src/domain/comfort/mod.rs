//! Comfort and building performance simulations (Section G / Milestone M8):
//! - `#130` Sun path and shadows on the lot (`solar`)

pub mod solar;

use serde::{Deserialize, Serialize};

use solar::SolarSettings;

/// Persisted comfort & performance simulation settings for a [`crate::domain::model::Project`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComfortSettings {
    /// Sun path & shadow study configuration (#130).
    #[serde(default, skip_serializing_if = "SolarSettings::is_default")]
    pub solar: SolarSettings,
}

impl ComfortSettings {
    pub fn is_default(&self) -> bool {
        self.solar.is_default()
    }
}
