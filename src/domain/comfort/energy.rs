//! Residential energy use estimate and photovoltaic offset (#134).
//!
//! Bottom-up monthly and annual estimate combining four residential end uses:
//! 1. **Appliances** (*eletrodomésticos*): detected from plan fixtures (`Fridge`,
//!    `Washer`, `TvStand`, `Desk`, `OutletSpecific`) plus PROCEL/EPE Brazilian
//!    baseline household loads.
//! 2. **Lighting** (*iluminação*): derived directly from the Lumen Method room
//!    lighting model (`electrical::lighting::lighting_report`, #125) and daily
//!    usage hours per room class.
//! 3. **Water heating** (*aquecimento de água*): synchronized with
//!    `project.plumbing.heater` (#119) — electric shower (seasonal temperature
//!    factor by bioclimatic zone), instantaneous gas heater (reporting LPG kg,
//!    P13 cylinders and cost alongside negligible electrical draw), or solar
//!    thermal collector + electric auxiliary backup.
//! 4. **Space cooling / HVAC** (*climatização*): optional inverter split AC units
//!    modulated month-by-month by NBR 15220 bioclimatic zone cooling demand.
//!
//! Integrates the 12-month rooftop PV generation profile from
//! `electrical::photovoltaic::photovoltaic_report` (#126) with ANEEL REN 1000 /
//! Lei 14.300 credit banking and availability cost (30/50/100 kWh/month) to
//! compute net billed kWh, PV offset %, annual bill savings (BRL), EUI
//! [kWh/(m²·year)] and avoided CO₂ emissions (MCTI SIN factor).

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::domain::{
    comfort::thermal::DEFAULT_FALLBACK_BIOCLIMATIC_ZONE,
    electrical::{
        RoomClass,
        lighting::{DEFAULT_LAMP_EFFICACY_LM_W, lighting_report},
        photovoltaic::{MONTHS, photovoltaic_report},
    },
    fixtures::FixtureKind,
    model::Project,
    plumbing::{Heater, hot_water::HOT_PER_PERSON_L},
};

/// Average Brazilian SIN grid emission factor (MCTI reference), kg CO₂ per kWh.
pub const SIN_CO2_KG_PER_KWH: f64 = 0.075;
/// LPG lower heating value, kWh per kg (matches `plumbing::hot_water`).
const LPG_KWH_PER_KG: f64 = 12.8;
/// Gas heater thermal efficiency (matches `plumbing::hot_water`).
const GAS_EFFICIENCY: f64 = 0.80;

fn default_shower_minutes() -> f64 {
    10.0
}
fn default_ac_hours() -> f64 {
    6.0
}
fn default_tariff() -> f64 {
    0.85
}
fn default_lpg_price() -> f64 {
    115.0
}
fn default_true() -> bool {
    true
}

/// Household energy consumption behaviour profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageProfile {
    /// Uso racional / econômico (×0,75 nas cargas variáveis).
    Economic,
    /// Família padrão brasileira (×1,00).
    #[default]
    Standard,
    /// Uso intenso / home office integral (×1,30).
    Comfort,
}

impl UsageProfile {
    pub const ALL: [Self; 3] = [Self::Economic, Self::Standard, Self::Comfort];

    pub fn label(self) -> &'static str {
        match self {
            Self::Economic => "Econômico (×0,75)",
            Self::Standard => "Padrão residencial (×1,00)",
            Self::Comfort => "Intenso / home office (×1,30)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Economic => "economico",
            Self::Standard => "padrao",
            Self::Comfort => "intenso",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "economico" | "econômico" | "economic" | "baixo" => Some(Self::Economic),
            "padrao" | "padrão" | "standard" | "medio" | "médio" => Some(Self::Standard),
            "intenso" | "conforto" | "comfort" | "alto" => Some(Self::Comfort),
            _ => None,
        }
    }

    pub fn factor(self) -> f64 {
        match self {
            Self::Economic => 0.75,
            Self::Standard => 1.00,
            Self::Comfort => 1.30,
        }
    }
}

/// Persisted energy-use simulation settings (#134).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnergySettings {
    #[serde(default)]
    pub profile: UsageProfile,
    /// Override number of residents; `None` uses `plumbing.residents` or 2 per bedroom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residents_override: Option<u32>,
    /// Daily hot shower duration per resident, minutes (`2..=30`, default `10`).
    #[serde(default = "default_shower_minutes")]
    pub shower_minutes_per_person_day: f64,
    /// Number of inverter split air-conditioning units (`0..=12`, default `0`).
    #[serde(default)]
    pub ac_units: u32,
    /// Average daily AC runtime per unit during cooling season, hours (`0.5..=24`, default `6`).
    #[serde(default = "default_ac_hours")]
    pub ac_hours_per_day: f64,
    /// Electricity tariff in R$/kWh (default `0.85`).
    #[serde(default = "default_tariff")]
    pub tariff_brl_kwh: f64,
    /// Price of a 13 kg LPG gas cylinder (P13) in R$ (default `115.0`).
    #[serde(default = "default_lpg_price")]
    pub lpg_price_brl_per_13kg: f64,
    /// Include rooftop photovoltaic offset from #126 in the energy balance.
    #[serde(default = "default_true")]
    pub include_pv_offset: bool,
}

impl Default for EnergySettings {
    fn default() -> Self {
        Self {
            profile: UsageProfile::Standard,
            residents_override: None,
            shower_minutes_per_person_day: default_shower_minutes(),
            ac_units: 0,
            ac_hours_per_day: default_ac_hours(),
            tariff_brl_kwh: default_tariff(),
            lpg_price_brl_per_13kg: default_lpg_price(),
            include_pv_offset: true,
        }
    }
}

impl EnergySettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn sanitized(self) -> Self {
        let residents_override = self.residents_override.map(|r| r.clamp(1, 20));
        let shower_minutes_per_person_day = if self.shower_minutes_per_person_day.is_finite() {
            self.shower_minutes_per_person_day.clamp(2.0, 30.0)
        } else {
            default_shower_minutes()
        };
        let ac_units = self.ac_units.min(12);
        let ac_hours_per_day = if self.ac_hours_per_day.is_finite() {
            self.ac_hours_per_day.clamp(0.5, 24.0)
        } else {
            default_ac_hours()
        };
        let tariff_brl_kwh = if self.tariff_brl_kwh.is_finite() {
            self.tariff_brl_kwh.clamp(0.20, 4.00)
        } else {
            default_tariff()
        };
        let lpg_price_brl_per_13kg = if self.lpg_price_brl_per_13kg.is_finite() {
            self.lpg_price_brl_per_13kg.clamp(40.0, 400.0)
        } else {
            default_lpg_price()
        };
        Self {
            residents_override,
            shower_minutes_per_person_day,
            ac_units,
            ac_hours_per_day,
            tariff_brl_kwh,
            lpg_price_brl_per_13kg,
            ..self
        }
    }
}

/// One itemized electrical appliance or end-use line.
#[derive(Clone, Debug, PartialEq)]
pub struct EnergyLineItem {
    pub category: String,
    pub name: String,
    pub quantity: u32,
    pub monthly_kwh: f64,
    pub annual_kwh: f64,
    pub source: String,
}

/// Monthly energy balance (Jan–Dec) with ANEEL credit banking.
#[derive(Clone, Debug, PartialEq)]
pub struct EnergyMonthBalance {
    pub month: String,
    pub days: u32,
    pub appliances_kwh: f64,
    pub lighting_kwh: f64,
    pub water_heating_kwh: f64,
    pub hvac_kwh: f64,
    pub total_consumption_kwh: f64,
    pub pv_generation_kwh: f64,
    pub credits_used_kwh: f64,
    pub credit_bank_end_kwh: f64,
    pub net_billed_kwh: f64,
    pub bill_without_pv_brl: f64,
    pub bill_with_pv_brl: f64,
}

/// Complete residential energy estimate & photovoltaic offset report (#134).
#[derive(Clone, Debug, PartialEq)]
pub struct EnergyReport {
    pub city_label: String,
    pub bioclimatic_zone: u8,
    pub residents: u32,
    pub floor_area_m2: f64,
    pub heater: Heater,
    pub profile: UsageProfile,
    pub tariff_brl_kwh: f64,
    pub availability_cost_kwh_month: f64,
    /// Annual totals by end use (kWh/year).
    pub annual_appliances_kwh: f64,
    pub annual_lighting_kwh: f64,
    pub annual_water_heating_kwh: f64,
    pub annual_hvac_kwh: f64,
    pub annual_consumption_kwh: f64,
    pub mean_monthly_consumption_kwh: f64,
    /// Water-heating LPG data (non-zero when `heater == Heater::Gas`).
    pub monthly_lpg_kg: f64,
    pub monthly_lpg_cylinders_p13: f64,
    pub annual_lpg_cost_brl: f64,
    /// Photovoltaic system integration (#126).
    pub include_pv_offset: bool,
    pub pv_enabled_in_electrical: bool,
    pub pv_installed_kwp: f64,
    pub pv_modules: usize,
    pub pv_roof_limited: bool,
    pub annual_pv_generation_kwh: f64,
    pub annual_pv_offset_kwh: f64,
    /// Percentage of total consumption offset by PV (`0..=100`).
    pub pv_offset_pct: f64,
    pub annual_billed_kwh_with_pv: f64,
    /// Financial & environmental summary.
    pub annual_bill_without_pv_brl: f64,
    pub annual_bill_with_pv_brl: f64,
    pub annual_savings_brl: f64,
    pub avoided_co2_kg_year: f64,
    /// Energy Use Intensity `kWh / (m²·year)` (pre-PV gross electricity).
    pub eui_kwh_m2_year: f64,
    /// Net EUI after PV generation `kWh / (m²·year)`.
    pub net_eui_kwh_m2_year: f64,
    /// Indicative residential efficiency band (`A`..=`E`).
    pub efficiency_band: &'static str,
    pub items: Vec<EnergyLineItem>,
    pub months: Vec<EnergyMonthBalance>,
    pub notes: Vec<String>,
}

/// Resolves household resident count (`settings` → `plumbing.residents` → 2 per bedroom → 3).
fn resolve_residents(project: &Project, settings: EnergySettings) -> u32 {
    if let Some(r) = settings.residents_override {
        return r.max(1);
    }
    if let Some(r) = project.plumbing.residents {
        return r.max(1);
    }
    let bedrooms = project
        .rooms
        .iter()
        .filter(|r| {
            let n = r.display_name().to_lowercase();
            ["quarto", "dormitório", "dormitorio", "suíte", "suite"]
                .iter()
                .any(|kw| n.contains(kw))
        })
        .count() as u32;
    if bedrooms > 0 {
        (bedrooms * 2).max(2)
    } else {
        3
    }
}

/// Seasonal lighting multiplier (Jan..Dec, Southern Hemisphere daylight variation).
const LIGHTING_SEASON: [f64; 12] = [
    0.94, 0.96, 0.99, 1.02, 1.06, 1.08, 1.07, 1.04, 1.00, 0.97, 0.94, 0.93,
];

/// Monthly shower cold-water delta-T / power duty factor by bioclimatic zone.
fn shower_season_factors(zb: u8) -> [f64; 12] {
    if zb <= 2 {
        // Cold South: higher winter water heating demand.
        [
            0.72, 0.74, 0.80, 0.88, 0.98, 1.08, 1.10, 1.04, 0.95, 0.86, 0.78, 0.72,
        ]
    } else if zb <= 6 {
        // Temperate / Central Brazil.
        [
            0.65, 0.66, 0.70, 0.78, 0.88, 0.95, 0.96, 0.90, 0.82, 0.74, 0.68, 0.65,
        ]
    } else {
        // Hot North/Northeast/Coast: milder shower power year-round.
        [
            0.52, 0.52, 0.54, 0.56, 0.60, 0.64, 0.64, 0.60, 0.56, 0.54, 0.52, 0.52,
        ]
    }
}

/// Monthly air-conditioning seasonal load factor by bioclimatic zone (`0.0..=1.0`).
fn hvac_season_factors(zb: u8) -> [f64; 12] {
    if zb <= 2 {
        [
            0.75, 0.70, 0.45, 0.15, 0.0, 0.0, 0.0, 0.0, 0.10, 0.25, 0.50, 0.70,
        ]
    } else if zb <= 4 {
        [
            0.90, 0.85, 0.70, 0.40, 0.15, 0.05, 0.05, 0.15, 0.35, 0.60, 0.75, 0.85,
        ]
    } else if zb <= 6 {
        [
            0.95, 0.95, 0.85, 0.60, 0.35, 0.20, 0.20, 0.35, 0.60, 0.80, 0.90, 0.95,
        ]
    } else {
        // ZB 7 & ZB 8: hot year-round.
        [
            1.00, 1.00, 0.95, 0.90, 0.80, 0.75, 0.75, 0.85, 0.95, 1.00, 1.00, 1.00,
        ]
    }
}

/// Daily lighting hours by [`RoomClass`] (Brazilian residential PROCEL averages).
fn room_lighting_hours_per_day(class: RoomClass) -> f64 {
    match class {
        RoomClass::Living => 4.0,
        RoomClass::KitchenService => 3.5,
        RoomClass::Bathroom => 1.5,
        RoomClass::Balcony => 1.5,
        RoomClass::Other => 1.0,
    }
}

/// Efficiency band from annual gross electricity EUI `kWh/(m²·year)`.
fn efficiency_band(eui: f64) -> &'static str {
    if eui <= 25.0 {
        "A (muito eficiente)"
    } else if eui <= 40.0 {
        "B (eficiente)"
    } else if eui <= 60.0 {
        "C (padrão)"
    } else if eui <= 85.0 {
        "D (elevado)"
    } else {
        "E (muito elevado)"
    }
}

/// Computes the complete residential energy use estimate and PV offset report (#134).
pub fn energy_report(project: &Project) -> EnergyReport {
    let settings = project.comfort.energy.sanitized();
    let zb = project
        .codes
        .site
        .bioclimatic_zone
        .filter(|z| (1..=8).contains(z))
        .unwrap_or(DEFAULT_FALLBACK_BIOCLIMATIC_ZONE);
    let residents = resolve_residents(project, settings);
    let profile_factor = settings.profile.factor();
    let heater = project.plumbing.heater;

    let floor_area_m2: f64 = project
        .rooms
        .iter()
        .filter_map(|r| project.room_usable_area(r).or_else(|| project.room_area(r)))
        .sum::<f64>()
        .max(15.0);

    let mut items = Vec::new();
    let mut notes = Vec::new();

    // -------------------------------------------------------------------------
    // 1. Lighting (from #125 Lumen Method report)
    // -------------------------------------------------------------------------
    let light_rep = lighting_report(project);
    let efficacy = light_rep
        .settings
        .lamp_efficacy_lm_w
        .max(DEFAULT_LAMP_EFFICACY_LM_W * 0.4);
    let mut base_lighting_kwh_day = 0.0;
    let mut total_lighting_w = 0.0;
    let mut lighting_from_model = false;

    if !light_rep.rooms.is_empty() {
        for r in &light_rep.rooms {
            let watts = if r.luminaires > 0 && r.installed_lumens > 0.0 {
                lighting_from_model = true;
                r.installed_lumens / efficacy
            } else {
                (r.required_lumens / efficacy).max(r.area_m2 * 4.5)
            };
            total_lighting_w += watts;
            let hours =
                room_lighting_hours_per_day(RoomClass::from_name(&r.room_name)) * profile_factor;
            base_lighting_kwh_day += (watts * hours) / 1000.0;
        }
    } else {
        total_lighting_w = floor_area_m2 * 5.0;
        base_lighting_kwh_day = (total_lighting_w * 3.0 * profile_factor) / 1000.0;
    }

    let lighting_monthly_avg = base_lighting_kwh_day * 30.4167;
    items.push(EnergyLineItem {
        category: "Iluminação".to_owned(),
        name: format!("Iluminação LED ({:.0} W estimados)", total_lighting_w),
        quantity: light_rep.rooms.len().max(1) as u32,
        monthly_kwh: lighting_monthly_avg,
        annual_kwh: lighting_monthly_avg * 12.0,
        source: if lighting_from_model {
            "Luminárias do modelo (NBR ISO/CIE 8995-1, #125)".to_owned()
        } else {
            "Fluxo recomendado por cômodo (LED 90 lm/W)".to_owned()
        },
    });

    // -------------------------------------------------------------------------
    // 2. Appliances (detected from fixtures + Brazilian PROCEL baseline)
    // -------------------------------------------------------------------------
    let count_fixture = |kind: FixtureKind| -> u32 {
        project.fixtures.iter().filter(|f| f.kind == kind).count() as u32
    };
    let fridges = count_fixture(FixtureKind::Fridge);
    let washers = count_fixture(FixtureKind::Washer);
    let tvs = count_fixture(FixtureKind::TvStand);
    let desks = count_fixture(FixtureKind::Desk);
    let showers_count = count_fixture(FixtureKind::Shower);
    let tues = count_fixture(FixtureKind::OutletSpecific);

    let eff_fridges = fridges.max(1);
    let fridge_m = f64::from(eff_fridges) * 45.0;
    items.push(EnergyLineItem {
        category: "Eletrodomésticos".to_owned(),
        name: "Geladeira frost-free (PROCEL A)".to_owned(),
        quantity: eff_fridges,
        monthly_kwh: fridge_m,
        annual_kwh: fridge_m * 12.0,
        source: if fridges > 0 {
            "Detectada na planta".to_owned()
        } else {
            "Base residencial PROCEL".to_owned()
        },
    });

    let eff_washers = washers.max(1);
    let washer_m = (f64::from(residents) * 3.5 * profile_factor).max(8.0) * f64::from(eff_washers);
    items.push(EnergyLineItem {
        category: "Eletrodomésticos".to_owned(),
        name: "Máquina de lavar roupa".to_owned(),
        quantity: eff_washers,
        monthly_kwh: washer_m,
        annual_kwh: washer_m * 12.0,
        source: if washers > 0 {
            "Detectada na planta".to_owned()
        } else {
            "Base residencial PROCEL".to_owned()
        },
    });

    let eff_tvs = tvs.max(1);
    let tv_m = f64::from(eff_tvs) * 22.0 * profile_factor;
    items.push(EnergyLineItem {
        category: "Eletrodomésticos".to_owned(),
        name: "TV e eletrônicos de sala".to_owned(),
        quantity: eff_tvs,
        monthly_kwh: tv_m,
        annual_kwh: tv_m * 12.0,
        source: if tvs > 0 {
            "Detectada na planta".to_owned()
        } else {
            "Base residencial PROCEL".to_owned()
        },
    });

    if desks > 0 {
        let pc_m = f64::from(desks) * 18.0 * profile_factor;
        items.push(EnergyLineItem {
            category: "Eletrodomésticos".to_owned(),
            name: "Computador / home office".to_owned(),
            quantity: desks,
            monthly_kwh: pc_m,
            annual_kwh: pc_m * 12.0,
            source: "Escrivaninha detectada na planta".to_owned(),
        });
    }

    let kitchen_small_m = 28.0 * profile_factor;
    items.push(EnergyLineItem {
        category: "Eletrodomésticos".to_owned(),
        name: "Micro-ondas e eletroportáteis de cozinha".to_owned(),
        quantity: 1,
        monthly_kwh: kitchen_small_m,
        annual_kwh: kitchen_small_m * 12.0,
        source: "Base residencial PROCEL".to_owned(),
    });

    let misc_m = 12.0 + 10.0 * profile_factor;
    items.push(EnergyLineItem {
        category: "Eletrodomésticos".to_owned(),
        name: "Roteador Wi-Fi, carregadores, ferro e aspirador".to_owned(),
        quantity: 1,
        monthly_kwh: misc_m,
        annual_kwh: misc_m * 12.0,
        source: "Base residencial PROCEL".to_owned(),
    });

    // Extra specific-use outlets beyond showers (e.g., electric oven, dishwasher, dryer).
    let extra_tues = tues.saturating_sub(showers_count.max(1));
    if extra_tues > 0 {
        let tue_m = f64::from(extra_tues) * 24.0 * profile_factor;
        items.push(EnergyLineItem {
            category: "Eletrodomésticos".to_owned(),
            name: "Equipamentos TUE adicionais (forno/lava-louças)".to_owned(),
            quantity: extra_tues,
            monthly_kwh: tue_m,
            annual_kwh: tue_m * 12.0,
            source: "Tomadas TUE no projeto elétrico".to_owned(),
        });
    }

    let base_appliances_monthly: f64 = items
        .iter()
        .filter(|i| i.category == "Eletrodomésticos")
        .map(|i| i.monthly_kwh)
        .sum();

    // -------------------------------------------------------------------------
    // 3. Water heating (synced with `project.plumbing.heater`, #119)
    // -------------------------------------------------------------------------
    let pv_rep = photovoltaic_report(project);
    let shower_season = shower_season_factors(zb);
    let shower_nom_kw = if project.electrical.specific_voltage_v < 170.0 {
        5.5
    } else {
        7.5
    };
    let daily_hot_l = f64::from(residents) * HOT_PER_PERSON_L;
    // Reference daily thermal energy for 20 K rise: L * 4.186 kJ/(L·K) * 20 K / 3600 = kWh_th/day.
    let daily_thermal_kwh = daily_hot_l * 4.186 * 20.0 / 3600.0;

    let mut monthly_water_elec = [0.0_f64; 12];
    let mut annual_lpg_kg = 0.0;

    for m in 0..12 {
        let days = f64::from(MONTHS[m].1);
        match heater {
            Heater::ElectricShower => {
                let hours_day =
                    f64::from(residents) * (settings.shower_minutes_per_person_day / 60.0);
                monthly_water_elec[m] = shower_nom_kw * shower_season[m] * hours_day * days;
            }
            Heater::Gas => {
                // Tiny electric consumption for electronic ignition / forced exhaust fan.
                monthly_water_elec[m] = 2.0;
                let thermal_m = daily_thermal_kwh * (shower_season[m] / 0.80) * days;
                annual_lpg_kg += thermal_m / (GAS_EFFICIENCY * LPG_KWH_PER_KG);
            }
            Heater::Solar => {
                // Solar thermal fraction driven by local monthly HSP; remainder is electric backup.
                let hsp = pv_rep.months.get(m).map_or(4.5, |pm| pm.hsp_kwh_m2_day);
                let solar_frac = (0.45 + 0.075 * hsp).clamp(0.55, 0.86);
                let thermal_m = daily_thermal_kwh * (shower_season[m] / 0.80) * days;
                monthly_water_elec[m] = thermal_m * (1.0 - solar_frac);
            }
        }
    }

    let annual_water_kwh: f64 = monthly_water_elec.iter().sum();
    let monthly_lpg_kg = annual_lpg_kg / 12.0;
    let monthly_lpg_cylinders = monthly_lpg_kg / 13.0;
    let annual_lpg_cost_brl = (annual_lpg_kg / 13.0) * settings.lpg_price_brl_per_13kg;

    items.push(EnergyLineItem {
        category: "Aquecimento de água".to_owned(),
        name: match heater {
            Heater::ElectricShower => format!(
                "Chuveiro elétrico ({:.1} kW, {} morador(es) × {:.0} min/dia)",
                shower_nom_kw, residents, settings.shower_minutes_per_person_day
            ),
            Heater::Gas => format!(
                "Aquecedor a gás ({:.1} kg GLP/mês ≈ {:.1} botijão P13/mês)",
                monthly_lpg_kg, monthly_lpg_cylinders
            ),
            Heater::Solar => format!(
                "Aquecedor solar + apoio elétrico ({} morador(es))",
                residents
            ),
        },
        quantity: residents,
        monthly_kwh: annual_water_kwh / 12.0,
        annual_kwh: annual_water_kwh,
        source: format!("Hidráulica (#119 · {})", heater.label()),
    });

    // -------------------------------------------------------------------------
    // 4. Space Cooling / HVAC (seasonal by bioclimatic zone)
    // -------------------------------------------------------------------------
    let hvac_season = hvac_season_factors(zb);
    let mut monthly_hvac = [0.0_f64; 12];
    if settings.ac_units > 0 {
        // Typical 9000–12000 BTU inverter split: ~0.65 kW average draw while cycling.
        let kw_per_unit = 0.65;
        for m in 0..12 {
            let days = f64::from(MONTHS[m].1);
            monthly_hvac[m] = f64::from(settings.ac_units)
                * kw_per_unit
                * settings.ac_hours_per_day
                * hvac_season[m]
                * days;
        }
        let annual_hvac: f64 = monthly_hvac.iter().sum();
        items.push(EnergyLineItem {
            category: "Climatização".to_owned(),
            name: format!(
                "Ar-condicionado inverter ({} un. × {:.1} h/dia na estação quente)",
                settings.ac_units, settings.ac_hours_per_day
            ),
            quantity: settings.ac_units,
            monthly_kwh: annual_hvac / 12.0,
            annual_kwh: annual_hvac,
            source: format!("Sazonalidade ZB {zb} (NBR 15220)"),
        });
    }

    // -------------------------------------------------------------------------
    // 5. 12-Month Consumption vs Photovoltaic Offset (ANEEL credit banking)
    // -------------------------------------------------------------------------
    let pv_enabled_in_electrical = project.electrical.pv.enabled;
    let pv_roof_limited = pv_rep.modules_placed < pv_rep.modules_required;
    let avail_cost = pv_rep.availability_cost_kwh;

    let mut monthly_cons = [(0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64); 12];
    let mut pre_annual_cons = 0.0_f64;
    for m in 0..12 {
        let days = f64::from(MONTHS[m].1);
        let app_m = base_appliances_monthly * (days / 30.4167);
        let light_m = base_lighting_kwh_day * LIGHTING_SEASON[m] * days;
        let water_m = monthly_water_elec[m];
        let hvac_m = monthly_hvac[m];
        pre_annual_cons += app_m + light_m + water_m + hvac_m;
        monthly_cons[m] = (app_m, light_m, water_m, hvac_m);
    }

    // Monthly PV generation: use placed roof array generation when a roof is modelled
    // (`modules_placed > 0`); when no roof is modelled yet, size the theoretical PV array
    // against this report's bottom-up monthly consumption (minus ANEEL availability cost).
    let pr = pv_rep.settings.performance_ratio.clamp(0.60, 0.88);
    let mod_wp = pv_rep.settings.module_wp.clamp(250.0, 800.0);
    let target_frac = (pv_rep.settings.target_offset_pct / 100.0).clamp(0.10, 1.0);
    let theoretical_kwp = {
        let monthly_avg = pre_annual_cons / 12.0;
        let target_m = ((monthly_avg - avail_cost).max(monthly_avg * 0.25)) * target_frac;
        let daily_target = target_m / 30.4167;
        let kwp = daily_target / (pv_rep.mean_hsp_kwh_m2_day * pr).max(0.1);
        let mods = ((kwp * 1000.0) / mod_wp).ceil().max(1.0);
        mods * mod_wp / 1000.0
    };
    let theoretical_modules = ((theoretical_kwp * 1000.0) / mod_wp).round().max(1.0) as usize;

    let mut monthly_pv = [0.0_f64; 12];
    if settings.include_pv_offset {
        for m in 0..12 {
            let days = f64::from(MONTHS[m].1);
            let hsp = pv_rep.months.get(m).map_or(4.2, |pm| pm.hsp_kwh_m2_day);
            monthly_pv[m] = if pv_rep.modules_placed > 0 {
                pv_rep.months.get(m).map_or(0.0, |pm| pm.generation_kwh)
            } else {
                theoretical_kwp * hsp * pr * days
            };
        }
    }

    // Two-year pass for steady-state ANEEL credit banking (Dec surplus carries into Jan).
    let mut credit_bank = 0.0_f64;
    let mut months = Vec::with_capacity(12);
    for pass in 0..2 {
        if pass == 1 {
            months.clear();
        }
        for m in 0..12 {
            let (app_m, light_m, water_m, hvac_m) = monthly_cons[m];
            let cons = app_m + light_m + water_m + hvac_m;
            let pv_gen = monthly_pv[m];
            let bill_no_pv = cons.max(avail_cost) * settings.tariff_brl_kwh;

            let (credits_used, net_billed) = if settings.include_pv_offset && pv_gen > 0.0 {
                if pv_gen >= cons {
                    let surplus = pv_gen - cons;
                    // Credit bank capped at 60 months of surplus (ANEEL rule), practically <= 2x annual.
                    credit_bank = (credit_bank + surplus).min(cons * 24.0);
                    (0.0, avail_cost)
                } else {
                    let deficit = cons - pv_gen;
                    // Can offset down to availability cost.
                    let offsettable = (deficit - avail_cost).max(0.0);
                    let used = credit_bank.min(offsettable);
                    credit_bank -= used;
                    let billed = (deficit - used).max(avail_cost);
                    (used, billed)
                }
            } else {
                (0.0, cons.max(avail_cost))
            };
            let bill_with_pv = net_billed * settings.tariff_brl_kwh;

            if pass == 1 {
                months.push(EnergyMonthBalance {
                    month: MONTHS[m].0.to_owned(),
                    days: MONTHS[m].1,
                    appliances_kwh: app_m,
                    lighting_kwh: light_m,
                    water_heating_kwh: water_m,
                    hvac_kwh: hvac_m,
                    total_consumption_kwh: cons,
                    pv_generation_kwh: pv_gen,
                    credits_used_kwh: credits_used,
                    credit_bank_end_kwh: credit_bank,
                    net_billed_kwh: net_billed,
                    bill_without_pv_brl: bill_no_pv,
                    bill_with_pv_brl: bill_with_pv,
                });
            }
        }
    }

    let annual_appliances_kwh: f64 = months.iter().map(|m| m.appliances_kwh).sum();
    let annual_lighting_kwh: f64 = months.iter().map(|m| m.lighting_kwh).sum();
    let annual_water_heating_kwh: f64 = months.iter().map(|m| m.water_heating_kwh).sum();
    let annual_hvac_kwh: f64 = months.iter().map(|m| m.hvac_kwh).sum();
    let annual_consumption_kwh =
        annual_appliances_kwh + annual_lighting_kwh + annual_water_heating_kwh + annual_hvac_kwh;
    let annual_pv_generation_kwh: f64 = months.iter().map(|m| m.pv_generation_kwh).sum();
    let annual_billed_kwh_with_pv: f64 = months.iter().map(|m| m.net_billed_kwh).sum();
    let annual_bill_without_pv_brl: f64 = months.iter().map(|m| m.bill_without_pv_brl).sum();
    let annual_bill_with_pv_brl: f64 = months.iter().map(|m| m.bill_with_pv_brl).sum();
    let annual_savings_brl = (annual_bill_without_pv_brl - annual_bill_with_pv_brl).max(0.0);

    let annual_pv_offset_kwh = (annual_consumption_kwh - annual_billed_kwh_with_pv).max(0.0);
    let pv_offset_pct = if annual_consumption_kwh > 1e-6 && settings.include_pv_offset {
        (annual_pv_offset_kwh / annual_consumption_kwh * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let avoided_co2_kg_year = annual_pv_generation_kwh * SIN_CO2_KG_PER_KWH;

    let eui = annual_consumption_kwh / floor_area_m2;
    let net_eui = (annual_consumption_kwh - annual_pv_generation_kwh).max(0.0) / floor_area_m2;

    if heater == Heater::ElectricShower {
        notes.push(
            "Chuveiro elétrico representa parcela relevante do consumo; trocar para aquecedor solar reduz drasticamente o consumo elétrico de água quente."
                .to_owned(),
        );
    } else if heater == Heater::Gas {
        notes.push(format!(
            "Aquecimento a gás desloca o consumo para GLP (~{:.1} kg/mês ≈ R$ {:.0}/ano), mantendo o consumo elétrico mais baixo.",
            monthly_lpg_kg, annual_lpg_cost_brl
        ));
    }
    if settings.include_pv_offset && pv_rep.modules_placed == 0 {
        notes.push(
            "Nenhum telhado modelado para alocação física de placas: a compensação fotovoltaica usa o sistema pré-dimensionado teórico da cidade (adicione um telhado para validar a área real)."
                .to_owned(),
        );
    } else if settings.include_pv_offset && pv_roof_limited {
        notes.push(format!(
            "Telhado comportou {} de {} módulos desejados ({:.2} kWp instalados) — compensação limitada pela área útil de cobertura.",
            pv_rep.modules_placed, pv_rep.modules_required, pv_rep.installed_kwp
        ));
    }
    notes.push(format!(
        "Custo de disponibilidade ANEEL aplicado: {:.0} kWh/mês. Tarifa considerada: R$ {:.2}/kWh.",
        avail_cost, settings.tariff_brl_kwh
    ));

    EnergyReport {
        city_label: pv_rep.city_label,
        bioclimatic_zone: zb,
        residents,
        floor_area_m2,
        heater,
        profile: settings.profile,
        tariff_brl_kwh: settings.tariff_brl_kwh,
        availability_cost_kwh_month: avail_cost,
        annual_appliances_kwh,
        annual_lighting_kwh,
        annual_water_heating_kwh,
        annual_hvac_kwh,
        annual_consumption_kwh,
        mean_monthly_consumption_kwh: annual_consumption_kwh / 12.0,
        monthly_lpg_kg,
        monthly_lpg_cylinders_p13: monthly_lpg_cylinders,
        annual_lpg_cost_brl,
        include_pv_offset: settings.include_pv_offset,
        pv_enabled_in_electrical,
        pv_installed_kwp: if pv_rep.modules_placed > 0 {
            pv_rep.installed_kwp
        } else {
            theoretical_kwp
        },
        pv_modules: if pv_rep.modules_placed > 0 {
            pv_rep.modules_placed
        } else {
            theoretical_modules
        },
        pv_roof_limited,
        annual_pv_generation_kwh,
        annual_pv_offset_kwh,
        pv_offset_pct,
        annual_billed_kwh_with_pv,
        annual_bill_without_pv_brl,
        annual_bill_with_pv_brl,
        annual_savings_brl,
        avoided_co2_kg_year,
        eui_kwh_m2_year: eui,
        net_eui_kwh_m2_year: net_eui,
        efficiency_band: efficiency_band(eui),
        items,
        months,
        notes,
    }
}

/// Exports the 12-month energy balance to UTF-8 CSV (semicolon separated).
pub fn energy_csv(report: &EnergyReport) -> String {
    let mut out = String::from(
        "Mes;Eletrodomesticos (kWh);Iluminacao (kWh);Agua Quente (kWh);Climatizacao (kWh);Consumo Total (kWh);Geracao FV (kWh);Faturado com FV (kWh);Conta sem FV (R$);Conta com FV (R$)\n",
    );
    for m in &report.months {
        let _ = writeln!(
            out,
            "{};{:.1};{:.1};{:.1};{:.1};{:.1};{:.1};{:.1};{:.2};{:.2}",
            m.month,
            m.appliances_kwh,
            m.lighting_kwh,
            m.water_heating_kwh,
            m.hvac_kwh,
            m.total_consumption_kwh,
            m.pv_generation_kwh,
            m.net_billed_kwh,
            m.bill_without_pv_brl,
            m.bill_with_pv_brl,
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        geometry::Point,
        roof::{Roof, RoofSide},
    };

    #[test]
    fn energy_estimate_breaks_down_appliances_lighting_water_heating_and_pv_offset() {
        let mut project = Project::default();
        project.apply_site_preset("sao_paulo_sp").unwrap();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala")
            .unwrap();
        project
            .add_room(Point::new(5.0, 0.0), Point::new(8.5, 4.0), "Quarto 1")
            .unwrap();
        project
            .add_room(Point::new(0.0, 4.0), Point::new(4.0, 7.0), "Cozinha")
            .unwrap();
        project
            .add_room(Point::new(4.0, 4.0), Point::new(6.0, 7.0), "Banheiro")
            .unwrap();
        project.structure.roofs.push(Roof::new(
            Point::new(0.0, 0.0),
            Point::new(8.5, 7.0),
            RoofSide::South,
            4.2,
            2.8,
        ));
        project.electrical.pv.enabled = true;

        let electric = energy_report(&project);
        assert_eq!(electric.months.len(), 12);
        assert!(electric.annual_appliances_kwh > 1000.0);
        assert!(electric.annual_lighting_kwh > 100.0);
        assert!(electric.annual_water_heating_kwh > 400.0);
        assert!(electric.annual_pv_generation_kwh > 1500.0);
        assert!(electric.pv_offset_pct > 50.0);
        assert!(electric.annual_savings_brl > 500.0);
        assert!(electric.avoided_co2_kg_year > 100.0);

        // Switching to solar water heater sharply lowers electrical water-heating kWh.
        project.plumbing.heater = Heater::Solar;
        let solar = energy_report(&project);
        assert!(
            solar.annual_water_heating_kwh < electric.annual_water_heating_kwh * 0.65,
            "solar water ({}) should beat electric shower ({})",
            solar.annual_water_heating_kwh,
            electric.annual_water_heating_kwh
        );

        // Switching to gas heater shifts water heating to LPG cylinders and minimal electric draw.
        project.plumbing.heater = Heater::Gas;
        let gas = energy_report(&project);
        assert!(gas.annual_water_heating_kwh < 40.0);
        assert!(gas.monthly_lpg_kg > 5.0);
        assert!(gas.annual_lpg_cost_brl > 300.0);
    }

    #[test]
    fn adding_ac_increases_summer_hvac_consumption_in_hot_zones() {
        let mut project = Project::default();
        project.apply_site_preset("recife_pe").unwrap(); // ZB 8
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 4.0), "Quarto")
            .unwrap();
        let no_ac = energy_report(&project);
        assert!((no_ac.annual_hvac_kwh).abs() < 1e-6);

        project.comfort.energy.ac_units = 2;
        project.comfort.energy.ac_hours_per_day = 8.0;
        let with_ac = energy_report(&project);
        assert!(with_ac.annual_hvac_kwh > 2500.0);
        assert!(with_ac.annual_consumption_kwh > no_ac.annual_consumption_kwh + 2500.0);
    }
}
