//! Sun path and ground shadow simulation on the lot (#130).
//!
//! Uses Spencer's (1971) Fourier series for solar declination and the Equation
//! of Time combined with East-North-Up (ENU) solar unit vectors so azimuth and
//! altitude remain exact at every latitude (including the Equator and Tropics).
//!
//! North direction resolves automatically from:
//! 1. an explicit comfort override (`north_override_deg`),
//! 2. georeferenced true north (`Project::true_north_deg()`, T-30),
//! 3. any placed `NorthArrow` symbol note (`rotation_deg`), or
//! 4. default plan-top = True North (`0°`).

use crate::domain::decimal::DecimalCommas;
use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::domain::{
    geometry::{self, Point},
    model::{Project, Wall},
    notes::{NoteKind, TechnicalSymbol},
    roof::Roof,
};

/// Default fallback latitude (São Paulo, SP) used only when neither site
/// climate nor georeference provides coordinates.
pub const DEFAULT_FALLBACK_LATITUDE_DEG: f64 = -23.5505;
/// Default fallback longitude (São Paulo, SP).
pub const DEFAULT_FALLBACK_LONGITUDE_DEG: f64 = -46.6333;
/// Cap on horizontal shadow throw per metre of obstacle height at grazing sun angles.
const MAX_THROW_PER_M: f64 = 15.0;
/// Minimum solar altitude (degrees) for casting plan shadows.
const MIN_SHADOW_ALTITUDE_DEG: f64 = 0.5;

fn default_month() -> u8 {
    6
}
fn default_day() -> u8 {
    21
}
fn default_hour() -> f64 {
    9.0
}
fn default_true() -> bool {
    true
}

/// Persisted solar & shadow study settings (#130).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SolarSettings {
    /// Draw projected shadows on the plan canvas and exported sheets.
    #[serde(default)]
    pub show_shadows_on_plan: bool,
    /// Calendar month `1..=12` (default: June = 6).
    #[serde(default = "default_month")]
    pub month: u8,
    /// Calendar day `1..=31` (default: 21).
    #[serde(default = "default_day")]
    pub day: u8,
    /// Local hour in decimal hours `0.0..=24.0` (default: 9.0 = 09:00).
    #[serde(default = "default_hour")]
    pub hour: f64,
    /// When `true`, `hour` is treated directly as Apparent Solar Time (12:00 = solar noon).
    /// When `false` and longitude is known, converts local civil clock time using the
    /// local time-zone meridian and Equation of Time.
    #[serde(default)]
    pub use_solar_time: bool,
    /// Optional explicit override for True North bearing on the plan (degrees clockwise
    /// from plan top). When `None`, resolves from georeferencing or the North Arrow note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub north_override_deg: Option<f64>,
    /// Show the compact solar info badge on the canvas when shadows are visible.
    #[serde(default = "default_true")]
    pub show_sun_badge: bool,
}

impl Default for SolarSettings {
    fn default() -> Self {
        Self {
            show_shadows_on_plan: false,
            month: default_month(),
            day: default_day(),
            hour: default_hour(),
            use_solar_time: false,
            north_override_deg: None,
            show_sun_badge: true,
        }
    }
}

impl SolarSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn sanitized(self) -> Self {
        let month = self.month.clamp(1, 12);
        let day = self.day.clamp(1, days_in_month(month));
        let hour = if self.hour.is_finite() {
            self.hour.clamp(0.0, 24.0)
        } else {
            default_hour()
        };
        let north_override_deg = self
            .north_override_deg
            .filter(|v| v.is_finite())
            .map(|v| v.rem_euclid(360.0));
        Self {
            month,
            day,
            hour,
            north_override_deg,
            ..self
        }
    }
}

/// Where the project's True North orientation came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NorthSource {
    Override,
    Georeference,
    NorthArrowNote,
    DefaultTopNorth,
}

impl NorthSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Override => "Ajuste manual no estudo solar",
            Self::Georeference => "Georreferenciamento (norte verdadeiro)",
            Self::NorthArrowNote => "Seta Norte na planta",
            Self::DefaultTopNorth => "Padrão (topo da planta = Norte)",
        }
    }
}

/// Where the project's geographic coordinates came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationSource {
    SiteClimate,
    Georeference,
    DefaultFallback,
}

impl LocationSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::SiteClimate => "Local e clima do projeto",
            Self::Georeference => "Georreferenciamento SIRGAS 2000",
            Self::DefaultFallback => "Padrão conservador (São Paulo/SP — defina o local da obra)",
        }
    }
}

/// Solar position at a specific date, time and geographic location.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolarPosition {
    pub month: u8,
    pub day: u8,
    pub day_of_year: u16,
    pub hour_local: f64,
    pub solar_time_h: f64,
    pub declination_deg: f64,
    pub equation_of_time_min: f64,
    pub hour_angle_deg: f64,
    /// Elevation angle above the horizon, degrees (`-90..=90`).
    pub altitude_deg: f64,
    /// True azimuth clockwise from True North (`0° = N, 90° = E, 180° = S, 270° = W`).
    pub azimuth_deg: f64,
    pub above_horizon: bool,
}

/// Daily sun-path curve for a given date.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SunPathCurve {
    pub label: String,
    pub month: u8,
    pub day: u8,
    pub sunrise_h: Option<f64>,
    pub sunset_h: Option<f64>,
    pub solar_noon_h: f64,
    pub noon_altitude_deg: f64,
    pub day_length_h: f64,
    /// Sampled positions above the horizon (30-minute intervals plus exact hours).
    pub points: Vec<SolarPosition>,
}

/// One projected shadow polygon in Trazo plan coordinates (metres).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadowPolygon {
    pub source_kind: String,
    pub source_id: Option<u64>,
    pub source_label: String,
    pub height_m: f64,
    pub polygon: Vec<Point>,
}

/// Direct-sun exposure summary for one exterior wall segment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FacadeExposure {
    pub wall_id: u64,
    /// Outward normal true azimuth, degrees clockwise from True North.
    pub orientation_deg: f64,
    pub cardinal: String,
    pub length_m: f64,
    pub direct_sun_now: bool,
    /// Angle between sun ray and outward wall normal (`< 90°` means sunlit).
    pub incidence_angle_deg: Option<f64>,
    pub sun_hours_jun21: f64,
    pub sun_hours_dec21: f64,
}

/// Key solstice/equinox reference moment summary (M8 done-when check).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyMomentSummary {
    pub label: String,
    pub month: u8,
    pub day: u8,
    pub hour: f64,
    pub altitude_deg: f64,
    pub azimuth_deg: f64,
    pub cardinal: String,
    pub above_horizon: bool,
    pub shadow_throw_per_m: f64,
    pub total_shadow_area_m2: f64,
    pub lot_shaded_m2: Option<f64>,
    pub lot_shaded_pct: Option<f64>,
}

/// Complete sun path and lot shadow study report (#130).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SolarStudyReport {
    pub latitude_deg: f64,
    pub longitude_deg: Option<f64>,
    pub utc_offset_h: f64,
    pub use_solar_time: bool,
    pub location_label: String,
    pub location_source: LocationSource,
    /// Bearing of True North on the plan (degrees clockwise from plan top `-Y`).
    pub north_plan_bearing_deg: f64,
    pub north_source: NorthSource,
    pub position: SolarPosition,
    /// Unit vector on plan pointing *towards* the sun.
    pub sun_dir_plan: Point,
    /// Unit vector on plan in the shadow cast direction (`-sun_dir_plan`).
    pub shadow_dir_plan: Point,
    /// Horizontal shadow throw in metres per metre of height (`1 / tan(alt)`).
    pub shadow_throw_per_m: f64,
    pub day_curve: SunPathCurve,
    pub jun21_curve: SunPathCurve,
    pub equinox_curve: SunPathCurve,
    pub dec21_curve: SunPathCurve,
    pub shadows: Vec<ShadowPolygon>,
    pub total_shadow_area_m2: f64,
    pub lot_area_m2: Option<f64>,
    pub lot_shaded_area_m2: Option<f64>,
    pub lot_shaded_pct: Option<f64>,
    pub facades: Vec<FacadeExposure>,
    pub key_moments: Vec<KeyMomentSummary>,
}

/// Number of days in a standard non-leap calendar month (`1..=12`).
pub fn days_in_month(month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28,
        _ => 30,
    }
}

/// Day of the year `1..=365` in a standard non-leap year.
pub fn day_of_year(month: u8, day: u8) -> u16 {
    const CUMULATIVE: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let m = month.clamp(1, 12);
    let d = day.clamp(1, days_in_month(m));
    CUMULATIVE[(m - 1) as usize] + u16::from(d)
}

/// Standard civil UTC offset (hours) inferred from longitude, matching Brazilian
/// legal time zones (UTC-3 Brasília, UTC-4 Amazonas, UTC-5 Acre).
pub fn utc_offset_for_longitude(lon_deg: f64) -> f64 {
    if (-75.0..=-34.0).contains(&lon_deg) {
        if lon_deg >= -52.5 {
            -3.0
        } else if lon_deg >= -67.5 {
            -4.0
        } else {
            -5.0
        }
    } else {
        (lon_deg / 15.0).round().clamp(-12.0, 14.0)
    }
}

/// States on Brasília time (UTC-3).
const UF_BRASILIA_TIME: [&str; 21] = [
    "AL", "AP", "BA", "CE", "DF", "ES", "GO", "MA", "MG", "PA", "PB", "PE", "PI", "PR", "RJ", "RN",
    "RS", "SC", "SE", "SP", "TO",
];

/// Legal UTC offset (hours) of a site in Brazil from its state, which is how
/// the time zones are drawn; longitude alone puts western Paraná, Santa
/// Catarina, Rio Grande do Sul and Pará an hour behind. Falls back to
/// [`utc_offset_for_longitude`] without a known state.
pub fn utc_offset_for_site(state_uf: Option<&str>, lon_deg: f64) -> f64 {
    let uf = state_uf.map(|uf| uf.trim().to_ascii_uppercase());
    match uf.as_deref() {
        Some("AC") => -5.0,
        // The far south-west of Amazonas keeps Acre's time.
        Some("AM") if lon_deg < -67.5 => -5.0,
        Some("AM" | "MT" | "MS" | "RO" | "RR") => -4.0,
        // The ocean islands (Fernando de Noronha, Trindade) are on UTC-2.
        Some(uf) if UF_BRASILIA_TIME.contains(&uf) && lon_deg > -34.0 => -2.0,
        Some(uf) if UF_BRASILIA_TIME.contains(&uf) => -3.0,
        _ => utc_offset_for_longitude(lon_deg),
    }
}

/// Human-readable Portuguese cardinal direction for a true azimuth (`0° = N`).
pub fn cardinal_direction(azimuth_deg: f64) -> &'static str {
    let a = azimuth_deg.rem_euclid(360.0);
    if !(22.5..337.5).contains(&a) {
        "N"
    } else if a < 67.5 {
        "NE"
    } else if a < 112.5 {
        "L"
    } else if a < 157.5 {
        "SE"
    } else if a < 202.5 {
        "S"
    } else if a < 247.5 {
        "SO"
    } else if a < 292.5 {
        "O"
    } else {
        "NO"
    }
}

/// Formats a decimal hour (e.g. `9.5`) as `"09:30"`.
pub fn format_hour(hour: f64) -> String {
    let clamped = hour.clamp(0.0, 24.0);
    let total_min = (clamped * 60.0).round() as u32;
    let h = (total_min / 60).min(24);
    let m = if h == 24 { 0 } else { total_min % 60 };
    format!("{h:02}:{m:02}")
}

/// Formats a date `(day, month)` in Brazilian Portuguese (e.g. `"21/06"`).
pub fn format_date_short(day: u8, month: u8) -> String {
    format!("{:02}/{:02}", day.clamp(1, 31), month.clamp(1, 12))
}

/// Computes the solar position at `(month, day, hour_local)` for `latitude_deg`.
///
/// If `longitude_deg` is `Some(lon)` and `use_solar_time` is `false`, converts
/// local civil time using `utc_offset_h` and Spencer's Equation of Time.
/// Otherwise treats `hour_local` directly as Apparent Solar Time (12:00 = solar noon).
pub fn solar_position(
    latitude_deg: f64,
    longitude_deg: Option<f64>,
    utc_offset_h: f64,
    use_solar_time: bool,
    month: u8,
    day: u8,
    hour_local: f64,
) -> SolarPosition {
    let m = month.clamp(1, 12);
    let d = day.clamp(1, days_in_month(m));
    let doy = day_of_year(m, d);
    let h = hour_local.clamp(0.0, 24.0);

    // Fractional year γ (radians), Spencer (1971).
    let gamma = (2.0 * PI / 365.0) * (f64::from(doy) - 1.0 + (h - 12.0) / 24.0);
    let decl_rad = 0.006_918 - 0.399_912 * gamma.cos() + 0.070_257 * gamma.sin()
        - 0.006_758 * (2.0 * gamma).cos()
        + 0.000_907 * (2.0 * gamma).sin()
        - 0.002_697 * (3.0 * gamma).cos()
        + 0.001_480 * (3.0 * gamma).sin();
    let eot_min = 229.18
        * (0.000_075 + 0.001_868 * gamma.cos()
            - 0.032_077 * gamma.sin()
            - 0.014_615 * (2.0 * gamma).cos()
            - 0.040_849 * (2.0 * gamma).sin());

    let solar_time_h = match (use_solar_time, longitude_deg) {
        (false, Some(lon)) => {
            let std_meridian = 15.0 * utc_offset_h;
            let time_offset_min = eot_min + 4.0 * (lon - std_meridian);
            (h + time_offset_min / 60.0).rem_euclid(24.0)
        }
        _ => h,
    };

    let hour_angle_deg = (solar_time_h - 12.0) * 15.0;
    let omega = hour_angle_deg.to_radians();
    let phi = latitude_deg.clamp(-89.99, 89.99).to_radians();

    // Solar unit vector in local East-North-Up (ENU) coordinates.
    let east = -decl_rad.cos() * omega.sin();
    let north = phi.cos() * decl_rad.sin() - phi.sin() * decl_rad.cos() * omega.cos();
    let up =
        (phi.sin() * decl_rad.sin() + phi.cos() * decl_rad.cos() * omega.cos()).clamp(-1.0, 1.0);

    let altitude_deg = up.asin().to_degrees();
    let azimuth_deg = if east.hypot(north) < 1e-12 {
        0.0
    } else {
        east.atan2(north).to_degrees().rem_euclid(360.0)
    };

    SolarPosition {
        month: m,
        day: d,
        day_of_year: doy,
        hour_local: h,
        solar_time_h,
        declination_deg: decl_rad.to_degrees(),
        equation_of_time_min: eot_min,
        hour_angle_deg,
        altitude_deg,
        azimuth_deg,
        above_horizon: altitude_deg > 0.0,
    }
}

/// Computes the daily sun-path curve for a date, including sunrise, sunset,
/// solar noon and sampled sky positions every 30 minutes.
pub fn sun_path_curve(
    label: &str,
    latitude_deg: f64,
    longitude_deg: Option<f64>,
    utc_offset_h: f64,
    use_solar_time: bool,
    month: u8,
    day: u8,
) -> SunPathCurve {
    let m = month.clamp(1, 12);
    let d = day.clamp(1, days_in_month(m));

    // Noon position gives declination & EoT for sunrise/sunset calculation.
    let ref_noon = solar_position(latitude_deg, longitude_deg, utc_offset_h, true, m, d, 12.0);
    let phi = latitude_deg.clamp(-89.99, 89.99).to_radians();
    let decl = ref_noon.declination_deg.to_radians();
    // Standard geometric sunrise/sunset (including -0.833° refraction + solar disc radius).
    let zenith_rad = 90.833_f64.to_radians();
    let cos_ha = (zenith_rad.cos() - phi.sin() * decl.sin()) / (phi.cos() * decl.cos()).max(1e-9);

    let clock_shift_h = match (use_solar_time, longitude_deg) {
        (false, Some(lon)) => {
            let std_meridian = 15.0 * utc_offset_h;
            -(ref_noon.equation_of_time_min + 4.0 * (lon - std_meridian)) / 60.0
        }
        _ => 0.0,
    };
    let solar_noon_h = (12.0 + clock_shift_h).clamp(0.0, 24.0);
    let noon_pos = solar_position(
        latitude_deg,
        longitude_deg,
        utc_offset_h,
        use_solar_time,
        m,
        d,
        solar_noon_h,
    );

    let (sunrise_h, sunset_h, day_length_h) = if cos_ha < -1.0 {
        // Midnight sun
        (Some(0.0), Some(24.0), 24.0)
    } else if cos_ha > 1.0 {
        // Polar night
        (None, None, 0.0)
    } else {
        let ha_hours = cos_ha.acos().to_degrees() / 15.0;
        let sr = (solar_noon_h - ha_hours).clamp(0.0, 24.0);
        let ss = (solar_noon_h + ha_hours).clamp(0.0, 24.0);
        (Some(sr), Some(ss), (2.0 * ha_hours).clamp(0.0, 24.0))
    };

    let mut points = Vec::new();
    for half in 0..=48 {
        let hour = f64::from(half) * 0.5;
        let pos = solar_position(
            latitude_deg,
            longitude_deg,
            utc_offset_h,
            use_solar_time,
            m,
            d,
            hour,
        );
        if pos.above_horizon {
            points.push(pos);
        }
    }

    SunPathCurve {
        label: label.to_owned(),
        month: m,
        day: d,
        sunrise_h,
        sunset_h,
        solar_noon_h,
        noon_altitude_deg: noon_pos.altitude_deg,
        day_length_h,
        points,
    }
}

/// Resolves the project's True North plan bearing (degrees clockwise from plan top `-Y`)
/// and reports where that value came from.
pub fn resolve_north_plan_bearing(project: &Project) -> (f64, NorthSource) {
    if let Some(deg) = project.comfort.solar.north_override_deg
        && deg.is_finite()
    {
        return (deg.rem_euclid(360.0), NorthSource::Override);
    }
    if project.geo_site().is_some() {
        // `true_north_deg()` is added to plan bearing to yield true azimuth, so True North
        // sits at plan bearing `-true_north_deg()`.
        let bearing = (-project.true_north_deg()).rem_euclid(360.0);
        return (bearing, NorthSource::Georeference);
    }
    if let Some(note) = project
        .notes
        .iter()
        .find(|n| matches!(n.kind, NoteKind::Symbol(TechnicalSymbol::NorthArrow)))
    {
        let bearing = note.rotation_deg.rem_euclid(360.0);
        return (bearing, NorthSource::NorthArrowNote);
    }
    (0.0, NorthSource::DefaultTopNorth)
}

/// Where a north arrow symbol points, in degrees clockwise from the plan's
/// top (review 9.1): the project's north when it is set by hand or by the
/// georeference, so every arrow agrees with the sun; otherwise the arrow's
/// own rotation, which is what the sun follows then.
pub fn north_arrow_bearing(project: &Project, note: &crate::domain::notes::AnnotationNote) -> f64 {
    match resolve_north_plan_bearing(project) {
        (bearing, NorthSource::Override | NorthSource::Georeference) => bearing,
        _ if note.rotation_deg.is_finite() => note.rotation_deg.rem_euclid(360.0),
        _ => 0.0,
    }
}

/// Resolves latitude, optional longitude, human-readable location label and source.
pub fn resolve_site_location(project: &Project) -> (f64, Option<f64>, String, LocationSource) {
    let site = &project.codes.site;
    if let Some(lat) = site.latitude
        && lat.is_finite()
    {
        let lon = site.longitude.filter(|v| v.is_finite());
        let label = site
            .location_label()
            .unwrap_or_else(|| format!("Lat. {:.2}°", lat).decimal_commas());
        return (lat, lon, label, LocationSource::SiteClimate);
    }
    if let Some(geo) = project.geo_site() {
        let spot = geo.spot(geo.base_internal, 0.0);
        let label = if geo.name.trim().is_empty() {
            format!("SIRGAS ({:.2}°, {:.2}°)", spot.lat, spot.lon).replace('.', ",")
        } else {
            geo.name.clone()
        };
        return (
            spot.lat,
            Some(spot.lon),
            label,
            LocationSource::Georeference,
        );
    }
    (
        DEFAULT_FALLBACK_LATITUDE_DEG,
        Some(DEFAULT_FALLBACK_LONGITUDE_DEG),
        "São Paulo / SP (padrão)".to_owned(),
        LocationSource::DefaultFallback,
    )
}

/// Converts a true azimuth (`0° = N, 90° = E`) to a unit direction vector in Trazo
/// plan coordinates (`+X` right, `-Y` plan top) given True North's plan bearing.
pub fn true_azimuth_to_plan_dir(true_azimuth_deg: f64, north_plan_bearing_deg: f64) -> Point {
    let plan_bearing_rad = (north_plan_bearing_deg + true_azimuth_deg).to_radians();
    Point::new(plan_bearing_rad.sin(), -plan_bearing_rad.cos())
}

/// Converts a plan direction vector (`+X` right, `-Y` top) into true azimuth
/// (`0° = N, 90° = E`) given True North's plan bearing.
pub fn plan_dir_to_true_azimuth(dir: Point, north_plan_bearing_deg: f64) -> f64 {
    let plan_bearing = dir.x.atan2(-dir.y).to_degrees();
    (plan_bearing - north_plan_bearing_deg).rem_euclid(360.0)
}

/// Computes the 2D convex hull of `points` via Andrew's monotone chain (CCW order).
fn convex_hull(points: &[Point]) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut pts: Vec<Point> = points.iter().copied().filter(|p| p.is_finite()).collect();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    if pts.len() < 3 {
        return pts;
    }

    let cross =
        |o: Point, a: Point, b: Point| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);

    let mut lower = Vec::with_capacity(pts.len());
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 1e-12
        {
            lower.pop();
        }
        lower.push(p);
    }

    let mut upper = Vec::with_capacity(pts.len());
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 1e-12
        {
            upper.pop();
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Projects a 3D point `(p, z)` onto the `z = 0` ground plane along the sun ray.
#[inline]
fn project_to_ground(p: Point, z_m: f64, shadow_dir: Point, throw_per_m: f64) -> Point {
    let shift = z_m.max(0.0) * throw_per_m;
    Point::new(p.x + shadow_dir.x * shift, p.y + shadow_dir.y * shift)
}

/// Four plan corners of a wall segment's footprint.
fn wall_corners(wall: &Wall) -> Option<[Point; 4]> {
    let dx = wall.end.x - wall.start.x;
    let dy = wall.end.y - wall.start.y;
    let len = dx.hypot(dy);
    if len < 1e-6 {
        return None;
    }
    let half_t = wall.thickness() * 0.5;
    let nx = -dy / len * half_t;
    let ny = dx / len * half_t;
    Some([
        Point::new(wall.start.x + nx, wall.start.y + ny),
        Point::new(wall.end.x + nx, wall.end.y + ny),
        Point::new(wall.end.x - nx, wall.end.y - ny),
        Point::new(wall.start.x - nx, wall.start.y - ny),
    ])
}

/// Casts ground shadow of a single wall (elevated by `base_z_m`).
fn wall_shadow(
    wall: &Wall,
    base_z_m: f64,
    default_height_m: f64,
    shadow_dir: Point,
    throw_per_m: f64,
) -> Option<ShadowPolygon> {
    let corners = wall_corners(wall)?;
    let (h0, h1) = wall.heights(default_height_m);
    let h_start = base_z_m + h0;
    let h_end = base_z_m + h1;
    let heights = [h_start, h_end, h_end, h_start];
    let max_h = h_start.max(h_end);
    if max_h <= 1e-4 {
        return None;
    }
    let mut pts = Vec::with_capacity(8);
    for (i, &c) in corners.iter().enumerate() {
        pts.push(project_to_ground(c, base_z_m, shadow_dir, throw_per_m));
        pts.push(project_to_ground(c, heights[i], shadow_dir, throw_per_m));
    }
    let poly = convex_hull(&pts);
    if poly.len() < 3 || geometry::polygon_area(&poly) < 1e-4 {
        return None;
    }
    Some(ShadowPolygon {
        source_kind: "parede".to_owned(),
        source_id: Some(wall.id),
        source_label: format!("Parede #{}", wall.id),
        height_m: max_h,
        polygon: poly,
    })
}

/// Casts ground shadow of a pitched timber `Roof` including eaves overhang and ridge height.
fn roof_shadow(
    roof: &Roof,
    base_z_m: f64,
    shadow_dir: Point,
    throw_per_m: f64,
) -> Option<ShadowPolygon> {
    let ov = roof.overhang_m.max(0.0);
    let min_x = roof.min.x - ov;
    let max_x = roof.max.x + ov;
    let min_y = roof.min.y - ov;
    let max_y = roof.max.y + ov;
    let cx = (roof.min.x + roof.max.x) * 0.5;
    let cy = (roof.min.y + roof.max.y) * 0.5;

    let sample_pts = [
        Point::new(min_x, min_y),
        Point::new(max_x, min_y),
        Point::new(max_x, max_y),
        Point::new(min_x, max_y),
        Point::new(cx, min_y),
        Point::new(cx, max_y),
        Point::new(min_x, cy),
        Point::new(max_x, cy),
        Point::new(cx, cy),
    ];
    let mut projected = Vec::with_capacity(sample_pts.len() * 2);
    let mut max_h = 0.0_f64;
    for &p in &sample_pts {
        let clamped = Point::new(
            p.x.clamp(roof.min.x, roof.max.x),
            p.y.clamp(roof.min.y, roof.max.y),
        );
        let z = base_z_m + roof.height_at(clamped).max(roof.low_m);
        max_h = max_h.max(z);
        projected.push(project_to_ground(p, base_z_m, shadow_dir, throw_per_m));
        projected.push(project_to_ground(p, z, shadow_dir, throw_per_m));
    }
    let poly = convex_hull(&projected);
    if poly.len() < 3 || geometry::polygon_area(&poly) < 1e-4 {
        return None;
    }
    Some(ShadowPolygon {
        source_kind: "cobertura".to_owned(),
        source_id: Some(roof.id),
        source_label: format!("Telhado #{}", roof.id),
        height_m: max_h,
        polygon: poly,
    })
}

/// Geometry and metadata of an extruded polygon volume casting a ground shadow.
struct ExtrudedShadowVolume<'a> {
    outline: &'a [Point],
    top_outline: Option<&'a [Point]>,
    base_z_m: f64,
    top_z_m: f64,
    source_kind: &'a str,
    source_id: Option<u64>,
    source_label: String,
}

/// Casts ground shadow of a closed polygon volume (room ceiling, skeleton roof, mass).
fn extruded_polygon_shadow(
    volume: ExtrudedShadowVolume<'_>,
    shadow_dir: Point,
    throw_per_m: f64,
) -> Option<ShadowPolygon> {
    if volume.outline.len() < 3 || volume.top_z_m <= 1e-4 {
        return None;
    }
    let top_pts = volume.top_outline.unwrap_or(volume.outline);
    let mut pts = Vec::with_capacity(volume.outline.len() + top_pts.len());
    for &p in volume.outline {
        pts.push(project_to_ground(
            p,
            volume.base_z_m,
            shadow_dir,
            throw_per_m,
        ));
    }
    for &p in top_pts {
        pts.push(project_to_ground(
            p,
            volume.top_z_m,
            shadow_dir,
            throw_per_m,
        ));
    }
    let poly = convex_hull(&pts);
    if poly.len() < 3 || geometry::polygon_area(&poly) < 1e-4 {
        return None;
    }
    Some(ShadowPolygon {
        source_kind: volume.source_kind.to_owned(),
        source_id: volume.source_id,
        source_label: volume.source_label,
        height_m: volume.top_z_m,
        polygon: poly,
    })
}

/// Collects every ground shadow polygon cast by the project at `(shadow_dir, throw_per_m)`.
pub fn build_shadow_polygons(
    project: &Project,
    shadow_dir: Point,
    throw_per_m: f64,
) -> Vec<ShadowPolygon> {
    let mut shadows = Vec::new();
    let active_base_z = project
        .active_floor()
        .map(|f| f.elevation_m.max(0.0))
        .unwrap_or(0.0);
    let active_ceiling = project
        .active_floor()
        .map(|f| f.ceiling_height_m)
        .unwrap_or(project.wall_height);

    // 1. Active storey walls & enclosed rooms (so the building volume casts a solid shadow).
    for wall in &project.walls {
        if let Some(s) = wall_shadow(wall, active_base_z, active_ceiling, shadow_dir, throw_per_m) {
            shadows.push(s);
        }
    }
    for room in &project.rooms {
        if let Some(poly) = project.room_polygon(room)
            && let Some(s) = extruded_polygon_shadow(
                ExtrudedShadowVolume {
                    outline: &poly,
                    top_outline: None,
                    base_z_m: active_base_z,
                    top_z_m: active_base_z + active_ceiling,
                    source_kind: "pavimento",
                    source_id: Some(room.id),
                    source_label: room.display_name().to_owned(),
                },
                shadow_dir,
                throw_per_m,
            )
        {
            shadows.push(s);
        }
    }

    // 2. Other storeys in multi-storey projects (`project.floors`).
    let active_floor_id = project.floors.active_floor_id;
    for floor in &project.floors.levels {
        if Some(floor.id) == active_floor_id {
            continue;
        }
        let base_z = floor.elevation_m.max(0.0);
        let h = floor.ceiling_height_m.max(0.5);
        for wall in &floor.data.walls {
            if let Some(s) = wall_shadow(wall, base_z, h, shadow_dir, throw_per_m) {
                shadows.push(s);
            }
        }
        for roof in &floor.data.roofs {
            if let Some(s) = roof_shadow(roof, base_z, shadow_dir, throw_per_m) {
                shadows.push(s);
            }
        }
    }

    // 3. Timber roofs (`project.structure.roofs`).
    for roof in &project.structure.roofs {
        if let Some(s) = roof_shadow(roof, active_base_z, shadow_dir, throw_per_m) {
            shadows.push(s);
        }
    }

    // 4. Free-form straight-skeleton roofs (`project.skeleton_roofs`).
    for sroof in &project.skeleton_roofs {
        let base_z = active_base_z + sroof.eave_m.max(active_ceiling);
        let span = sroof
            .outline
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.x), hi.max(p.x))
            });
        let ridge_rise = ((span.1 - span.0).max(0.0) * 0.5) * (sroof.pitch_percent / 100.0);
        if let Some(s) = extruded_polygon_shadow(
            ExtrudedShadowVolume {
                outline: &sroof.outline,
                top_outline: None,
                base_z_m: active_base_z,
                top_z_m: base_z + ridge_rise,
                source_kind: "cobertura",
                source_id: Some(sroof.id),
                source_label: format!("Cobertura livre #{}", sroof.id),
            },
            shadow_dir,
            throw_per_m,
        ) {
            shadows.push(s);
        }
    }

    // 5. Conceptual masses (`project.masses`).
    for mass in &project.masses {
        let top_outline = mass.top.as_deref();
        if let Some(s) = extruded_polygon_shadow(
            ExtrudedShadowVolume {
                outline: &mass.outline,
                top_outline,
                base_z_m: mass.base_m.max(0.0),
                top_z_m: mass.base_m.max(0.0) + mass.height_m.max(0.5),
                source_kind: "massa",
                source_id: Some(mass.id),
                source_label: if mass.name.is_empty() {
                    format!("Massa #{}", mass.id)
                } else {
                    mass.name.clone()
                },
            },
            shadow_dir,
            throw_per_m,
        ) {
            shadows.push(s);
        }
    }

    shadows
}

/// Computes the non-overlapping union area of `shadows` and, when a lot outline is
/// provided, the exact shadowed area inside the lot (m²), using an adaptive grid
/// over the combined bounding box (never double-counts overlapping shadows and
/// handles concave lots cleanly).
fn shadow_areas(shadows: &[ShadowPolygon], lot_outline: Option<&[Point]>) -> (f64, Option<f64>) {
    if shadows.is_empty() {
        return (0.0, lot_outline.map(|_| 0.0));
    }

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    let mut bboxes: Vec<(f64, f64, f64, f64)> = Vec::with_capacity(shadows.len());
    for s in shadows {
        let mut sx0 = f64::INFINITY;
        let mut sx1 = f64::NEG_INFINITY;
        let mut sy0 = f64::INFINITY;
        let mut sy1 = f64::NEG_INFINITY;
        for &p in &s.polygon {
            sx0 = sx0.min(p.x);
            sx1 = sx1.max(p.x);
            sy0 = sy0.min(p.y);
            sy1 = sy1.max(p.y);
        }
        min_x = min_x.min(sx0);
        max_x = max_x.max(sx1);
        min_y = min_y.min(sy0);
        max_y = max_y.max(sy1);
        bboxes.push((sx0, sx1, sy0, sy1));
    }

    let width = max_x - min_x;
    let height = max_y - min_y;
    if !width.is_finite() || !height.is_finite() || width < 1e-4 || height < 1e-4 {
        return (0.0, lot_outline.map(|_| 0.0));
    }

    // Target ~80x80 grid (~6,400 samples max), fast (<0.5 ms) and ~1% accuracy.
    let target_step = (width.max(height) / 80.0).clamp(0.08, 0.75);
    let nx = (width / target_step).ceil().clamp(8.0, 96.0) as usize;
    let ny = (height / target_step).ceil().clamp(8.0, 96.0) as usize;
    let dx = width / nx as f64;
    let dy = height / ny as f64;
    let cell_area = dx * dy;

    let mut total_hits = 0usize;
    let mut lot_hits = 0usize;

    for iy in 0..ny {
        let y = min_y + (iy as f64 + 0.5) * dy;
        for ix in 0..nx {
            let x = min_x + (ix as f64 + 0.5) * dx;
            let p = Point::new(x, y);
            let in_shadow = shadows.iter().zip(&bboxes).any(|(s, &(x0, x1, y0, y1))| {
                x >= x0
                    && x <= x1
                    && y >= y0
                    && y <= y1
                    && geometry::polygon_contains_point(&s.polygon, p)
            });
            if in_shadow {
                total_hits += 1;
                if let Some(lot) = lot_outline
                    && geometry::polygon_contains_point(lot, p)
                {
                    lot_hits += 1;
                }
            }
        }
    }

    let total_area = total_hits as f64 * cell_area;
    let lot_area = lot_outline.map(|_| lot_hits as f64 * cell_area);
    (total_area, lot_area)
}

/// Returns the outward unit normal of an exterior wall (pointing away from its
/// adjacent room interior), or `None` if the wall is an interior partition between
/// two rooms.
fn exterior_wall_outward_normal(project: &Project, wall: &Wall) -> Option<Point> {
    let dx = wall.end.x - wall.start.x;
    let dy = wall.end.y - wall.start.y;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        return None;
    }
    let mid = Point::new(
        (wall.start.x + wall.end.x) * 0.5,
        (wall.start.y + wall.end.y) * 0.5,
    );
    let n1 = Point::new(-dy / len, dx / len);
    let n2 = Point::new(dy / len, -dx / len);
    let probe = wall.thickness() * 0.5 + 0.15;
    let p1 = Point::new(mid.x + n1.x * probe, mid.y + n1.y * probe);
    let p2 = Point::new(mid.x + n2.x * probe, mid.y + n2.y * probe);

    let in1 = project.room_at(p1).is_some();
    let in2 = project.room_at(p2).is_some();
    match (in1, in2) {
        (true, false) => Some(n2),
        (false, true) => Some(n1),
        (false, false) => Some(n1), // freestanding exterior wall
        (true, true) => None,       // interior partition between two rooms
    }
}

/// Evaluates direct-sun incidence and solstice sun hours on each exterior facade wall.
fn facade_exposures(
    project: &Project,
    north_plan_bearing_deg: f64,
    current_pos: SolarPosition,
    jun21: &SunPathCurve,
    dec21: &SunPathCurve,
) -> Vec<FacadeExposure> {
    let mut out = Vec::new();
    for wall in &project.walls {
        let Some(normal_plan) = exterior_wall_outward_normal(project, wall) else {
            continue;
        };
        let orient_deg = plan_dir_to_true_azimuth(normal_plan, north_plan_bearing_deg);
        let cardinal = cardinal_direction(orient_deg);
        let length_m = wall.start.distance(wall.end);

        let incidence = |pos: SolarPosition| -> Option<f64> {
            if !pos.above_horizon {
                return None;
            }
            let alt = pos.altitude_deg.to_radians();
            let d_az = (pos.azimuth_deg - orient_deg).to_radians();
            let cos_theta = (alt.cos() * d_az.cos()).clamp(-1.0, 1.0);
            if cos_theta > 0.0 {
                Some(cos_theta.acos().to_degrees())
            } else {
                None
            }
        };

        let inc_now = incidence(current_pos);
        // Curves are sampled every 0.5 h -> each sunlit sample represents 0.5 h.
        let sun_hours = |curve: &SunPathCurve| -> f64 {
            curve
                .points
                .iter()
                .filter(|&&p| incidence(p).is_some())
                .count() as f64
                * 0.5
        };

        out.push(FacadeExposure {
            wall_id: wall.id,
            orientation_deg: orient_deg,
            cardinal: cardinal.to_owned(),
            length_m,
            direct_sun_now: inc_now.is_some(),
            incidence_angle_deg: inc_now,
            sun_hours_jun21: sun_hours(jun21),
            sun_hours_dec21: sun_hours(dec21),
        });
    }
    out
}

/// Extracts the lot outline polygon from `project.terrain` or the first `property_line`.
pub fn lot_outline(project: &Project) -> Option<Vec<Point>> {
    if let Some(terrain) = &project.terrain {
        let outline = terrain.outline();
        if outline.len() >= 3 {
            return Some(outline);
        }
    }
    project
        .property_lines
        .first()
        .filter(|pl| pl.vertices.len() >= 3)
        .map(|pl| pl.vertices.clone())
}

/// Computes the complete sun path and lot shadow study for `project` (#130).
pub fn solar_study_report(project: &Project) -> SolarStudyReport {
    solar_study_at(project, project.comfort.solar)
}

/// Computes the sun path and lot shadow study for an explicit [`SolarSettings`] snapshot.
pub fn solar_study_at(project: &Project, settings: SolarSettings) -> SolarStudyReport {
    let settings = settings.sanitized();
    let (latitude_deg, longitude_deg, location_label, location_source) =
        resolve_site_location(project);
    let utc_offset_h = longitude_deg.map_or(-3.0, |lon| {
        utc_offset_for_site(project.codes.site.state_uf.as_deref(), lon)
    });
    let (north_plan_bearing_deg, north_source) = resolve_north_plan_bearing(project);

    let position = solar_position(
        latitude_deg,
        longitude_deg,
        utc_offset_h,
        settings.use_solar_time,
        settings.month,
        settings.day,
        settings.hour,
    );

    let sun_dir_plan = true_azimuth_to_plan_dir(position.azimuth_deg, north_plan_bearing_deg);
    let shadow_dir_plan = Point::new(-sun_dir_plan.x, -sun_dir_plan.y);
    let shadow_throw_per_m = if position.altitude_deg >= MIN_SHADOW_ALTITUDE_DEG {
        (1.0 / position.altitude_deg.to_radians().tan()).min(MAX_THROW_PER_M)
    } else {
        0.0
    };

    let lot = lot_outline(project);
    let lot_area_m2 = lot
        .as_deref()
        .map(geometry::polygon_area)
        .filter(|a| *a > 1e-4);

    let shadows = if shadow_throw_per_m > 0.0 {
        build_shadow_polygons(project, shadow_dir_plan, shadow_throw_per_m)
    } else {
        Vec::new()
    };
    let (total_shadow_area_m2, lot_shaded_area_m2) = shadow_areas(&shadows, lot.as_deref());
    let lot_shaded_pct = match (lot_shaded_area_m2, lot_area_m2) {
        (Some(shaded), Some(total)) if total > 1e-4 => {
            Some((shaded / total * 100.0).clamp(0.0, 100.0))
        }
        _ => None,
    };

    let day_curve = sun_path_curve(
        &format!(
            "Data selecionada ({})",
            format_date_short(settings.day, settings.month)
        ),
        latitude_deg,
        longitude_deg,
        utc_offset_h,
        settings.use_solar_time,
        settings.month,
        settings.day,
    );
    let jun21_curve = sun_path_curve(
        "Solstício de inverno (21/06)",
        latitude_deg,
        longitude_deg,
        utc_offset_h,
        settings.use_solar_time,
        6,
        21,
    );
    let equinox_curve = sun_path_curve(
        "Equinócio (21/03 · 23/09)",
        latitude_deg,
        longitude_deg,
        utc_offset_h,
        settings.use_solar_time,
        3,
        21,
    );
    let dec21_curve = sun_path_curve(
        "Solstício de verão (21/12)",
        latitude_deg,
        longitude_deg,
        utc_offset_h,
        settings.use_solar_time,
        12,
        21,
    );

    let facades = facade_exposures(
        project,
        north_plan_bearing_deg,
        position,
        &jun21_curve,
        &dec21_curve,
    );

    // The 4 milestone reference moments: 21 Jun & 21 Dec at 09:00 and 15:00.
    let mut key_moments = Vec::with_capacity(4);
    for (label, month, day, hour) in [
        ("21 Jun · 09:00", 6, 21, 9.0),
        ("21 Jun · 15:00", 6, 21, 15.0),
        ("21 Dez · 09:00", 12, 21, 9.0),
        ("21 Dez · 15:00", 12, 21, 15.0),
    ] {
        let pos = solar_position(
            latitude_deg,
            longitude_deg,
            utc_offset_h,
            settings.use_solar_time,
            month,
            day,
            hour,
        );
        let sdir = true_azimuth_to_plan_dir(pos.azimuth_deg, north_plan_bearing_deg);
        let shdir = Point::new(-sdir.x, -sdir.y);
        let throw = if pos.altitude_deg >= MIN_SHADOW_ALTITUDE_DEG {
            (1.0 / pos.altitude_deg.to_radians().tan()).min(MAX_THROW_PER_M)
        } else {
            0.0
        };
        let sh_polys = if throw > 0.0 {
            build_shadow_polygons(project, shdir, throw)
        } else {
            Vec::new()
        };
        let (tot_sh, lot_sh) = shadow_areas(&sh_polys, lot.as_deref());
        let lot_pct = match (lot_sh, lot_area_m2) {
            (Some(s), Some(a)) if a > 1e-4 => Some((s / a * 100.0).clamp(0.0, 100.0)),
            _ => None,
        };
        key_moments.push(KeyMomentSummary {
            label: label.to_owned(),
            month,
            day,
            hour,
            altitude_deg: pos.altitude_deg,
            azimuth_deg: pos.azimuth_deg,
            cardinal: cardinal_direction(pos.azimuth_deg).to_owned(),
            above_horizon: pos.above_horizon,
            shadow_throw_per_m: throw,
            total_shadow_area_m2: tot_sh,
            lot_shaded_m2: lot_sh,
            lot_shaded_pct: lot_pct,
        });
    }

    SolarStudyReport {
        latitude_deg,
        longitude_deg,
        utc_offset_h,
        use_solar_time: settings.use_solar_time,
        location_label,
        location_source,
        north_plan_bearing_deg,
        north_source,
        position,
        sun_dir_plan,
        shadow_dir_plan,
        shadow_throw_per_m,
        day_curve,
        jun21_curve,
        equinox_curve,
        dec21_curve,
        shadows,
        total_shadow_area_m2,
        lot_area_m2,
        lot_shaded_area_m2,
        lot_shaded_pct,
        facades,
        key_moments,
    }
}

/// One facade or roof surface cell in the 3D solar insolation heatmap (Phase 6.6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfaceInsolationCell {
    pub id: String,
    pub label: String,
    pub surface_kind: String,
    pub area_m2: f64,
    pub azimuth_deg: f64,
    pub tilt_deg: f64,
    pub daily_kwh_m2: f64,
    pub peak_w_m2: f64,
    pub heat_norm: f32,
    pub world_center: Point,
}

/// Integrated clear-sky 3D facade & roof solar insolation heatmap (Phase 6.6).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InsolationHeatmapReport {
    pub latitude_deg: f64,
    pub month: u8,
    pub day: u8,
    pub cells: Vec<SurfaceInsolationCell>,
    pub max_daily_kwh_m2: f64,
    pub roof_avg_kwh_m2: f64,
    pub facade_avg_kwh_m2: f64,
    pub summary: String,
}

/// Natural cross-ventilation airflow vector inside a room (Phase 6.6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AirflowVector {
    pub room_id: u64,
    pub room_name: String,
    pub from: Point,
    pub to: Point,
    pub is_cross_ventilation: bool,
    pub effective_ach: f64,
    pub summary: String,
}

/// Computes hourly integrated clear-sky solar insolation (`kWh/m²/dia`) on every
/// exterior wall facade and every roof plane in `project` (Phase 6.6).
pub fn build_insolation_heatmap(project: &Project) -> InsolationHeatmapReport {
    let settings = project.comfort.solar.sanitized();
    let (latitude_deg, longitude_deg, _, _) = resolve_site_location(project);
    let utc_offset_h = longitude_deg.map_or(-3.0, |lon| {
        utc_offset_for_site(project.codes.site.state_uf.as_deref(), lon)
    });
    let (north_bearing, _) = resolve_north_plan_bearing(project);

    // Precompute hourly solar direction unit vectors (East, North, Up) and DNI/DHI.
    let mut sun_samples: Vec<([f64; 3], f64, f64)> = Vec::new();
    for h_idx in 5..=19 {
        let hour = f64::from(h_idx) + 0.5;
        let pos = solar_position(
            latitude_deg,
            longitude_deg,
            utc_offset_h,
            settings.use_solar_time,
            settings.month,
            settings.day,
            hour,
        );
        if pos.altitude_deg <= 2.0 {
            continue;
        }
        let alt = pos.altitude_deg.to_radians();
        let az = pos.azimuth_deg.to_radians();
        let sx = alt.cos() * az.sin(); // East
        let sy = alt.cos() * az.cos(); // North
        let sz = alt.sin(); // Up
        // Meinel clear-sky direct normal irradiance + diffuse sky fraction.
        let air_mass =
            (1.0 / (sz + 0.15 * (pos.altitude_deg + 3.885).powf(-1.253))).clamp(1.0, 12.0);
        let dni = 1361.0 * 0.7_f64.powf(air_mass.powf(0.678));
        let dhi = 0.12 * dni * sz;
        sun_samples.push(([sx, sy, sz], dni, dhi));
    }

    let integrate_surface = |azimuth_deg: f64, tilt_deg: f64| -> (f64, f64) {
        let tilt = tilt_deg.to_radians();
        let az = azimuth_deg.to_radians();
        let nx = tilt.sin() * az.sin();
        let ny = tilt.sin() * az.cos();
        let nz = tilt.cos();
        let svf = 0.5 * (1.0 + tilt.cos());
        let mut daily_wh = 0.0_f64;
        let mut peak_w = 0.0_f64;
        for &(s, dni, dhi) in &sun_samples {
            let cos_inc = (s[0] * nx + s[1] * ny + s[2] * nz).max(0.0);
            let total_w = dni * cos_inc + dhi * svf;
            daily_wh += total_w; // 1-hour step
            peak_w = peak_w.max(total_w);
        }
        (daily_wh / 1000.0, peak_w)
    };

    let mut cells: Vec<SurfaceInsolationCell> = Vec::new();

    // 1. Exterior wall facades (walls bounding at most 1 room).
    let centroid = if project.walls.is_empty() {
        Point::ORIGIN
    } else {
        let n = project.walls.len() as f64;
        let (sx, sy) = project.walls.iter().fold((0.0, 0.0), |(ax, ay), w| {
            let mid = w.start.midpoint(w.end);
            (ax + mid.x, ay + mid.y)
        });
        Point::new(sx / n, sy / n)
    };

    for wall in &project.walls {
        let adjacent_rooms = project
            .rooms
            .iter()
            .filter(|r| r.wall_ids.contains(&wall.id))
            .count();
        if adjacent_rooms > 1 {
            continue;
        }
        let len = wall.length();
        if len < 0.25 {
            continue;
        }
        let mid = wall.start.midpoint(wall.end);
        let dx = wall.end.x - wall.start.x;
        let dy = wall.end.y - wall.start.y;
        let mut normal = Point::new(-dy / len, dx / len);
        // Ensure outward normal points away from building centroid.
        let away = Point::new(mid.x - centroid.x, mid.y - centroid.y);
        if normal.x * away.x + normal.y * away.y < 0.0 {
            normal = Point::new(-normal.x, -normal.y);
        }
        let az_deg = plan_dir_to_true_azimuth(normal, north_bearing);
        let area = len * wall.mean_height(project.wall_height);
        let (daily_kwh, peak_w) = integrate_surface(az_deg, 90.0);
        cells.push(SurfaceInsolationCell {
            id: format!("wall-{}", wall.id),
            label: format!("Fachada #{} ({})", wall.id, cardinal_direction(az_deg)),
            surface_kind: "fachada".to_owned(),
            area_m2: area,
            azimuth_deg: az_deg,
            tilt_deg: 90.0,
            daily_kwh_m2: daily_kwh,
            peak_w_m2: peak_w,
            heat_norm: 0.0,
            world_center: mid,
        });
    }

    // 2. Roof planes (or horizontal slab roof fallback when rooms exist without Roof).
    for (idx, roof) in project.structure.roofs.iter().enumerate() {
        let w = (roof.max.x - roof.min.x).abs();
        let d = (roof.max.y - roof.min.y).abs();
        let area = (w * d).max(0.1);
        let rise = (roof.high_m - roof.low_m).abs();
        let run = (w.min(d) * 0.5).max(0.5);
        let tilt_deg = (rise / run).atan().to_degrees().clamp(0.0, 60.0);
        let az_deg = match roof.high_side {
            crate::domain::roof::RoofSide::North => (180.0 + north_bearing).rem_euclid(360.0),
            crate::domain::roof::RoofSide::East => (270.0 + north_bearing).rem_euclid(360.0),
            crate::domain::roof::RoofSide::South => (0.0 + north_bearing).rem_euclid(360.0),
            crate::domain::roof::RoofSide::West => (90.0 + north_bearing).rem_euclid(360.0),
        };
        let (daily_kwh, peak_w) = integrate_surface(az_deg, tilt_deg);
        cells.push(SurfaceInsolationCell {
            id: format!("roof-{}", idx + 1),
            label: format!(
                "Telhado #{} ({} · {:.0}°)",
                idx + 1,
                cardinal_direction(az_deg),
                tilt_deg
            ),
            surface_kind: "cobertura".to_owned(),
            area_m2: area,
            azimuth_deg: az_deg,
            tilt_deg,
            daily_kwh_m2: daily_kwh,
            peak_w_m2: peak_w,
            heat_norm: 0.0,
            world_center: roof.min.midpoint(roof.max),
        });
    }
    if project.structure.roofs.is_empty() && !project.rooms.is_empty() {
        let total_area: f64 = project
            .rooms
            .iter()
            .filter_map(|r| project.room_area(r))
            .sum();
        let (daily_kwh, peak_w) = integrate_surface(0.0, 0.0);
        cells.push(SurfaceInsolationCell {
            id: "roof-flat".to_owned(),
            label: "Cobertura plana (Laje)".to_owned(),
            surface_kind: "cobertura".to_owned(),
            area_m2: total_area.max(1.0),
            azimuth_deg: 0.0,
            tilt_deg: 0.0,
            daily_kwh_m2: daily_kwh,
            peak_w_m2: peak_w,
            heat_norm: 0.0,
            world_center: centroid,
        });
    }

    let max_daily = cells.iter().map(|c| c.daily_kwh_m2).fold(0.0_f64, f64::max);
    for c in &mut cells {
        c.heat_norm = if max_daily > 1e-4 {
            (c.daily_kwh_m2 / max_daily).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
    }

    let avg_of = |kind: &str| -> f64 {
        let matching: Vec<f64> = cells
            .iter()
            .filter(|c| c.surface_kind == kind)
            .map(|c| c.daily_kwh_m2)
            .collect();
        if matching.is_empty() {
            0.0
        } else {
            matching.iter().sum::<f64>() / matching.len() as f64
        }
    };
    let roof_avg = avg_of("cobertura");
    let facade_avg = avg_of("fachada");
    let summary = format!(
        "Insolação 3D ({}): {} superfície(s) · Cobertura média {:.2} kWh/m²·dia · Fachadas média {:.2} kWh/m²·dia · Pico {:.2} kWh/m²·dia.",
        format_date_short(settings.day, settings.month),
        cells.len(),
        roof_avg,
        facade_avg,
        max_daily
    )
    .decimal_commas();

    InsolationHeatmapReport {
        latitude_deg,
        month: settings.month,
        day: settings.day,
        cells,
        max_daily_kwh_m2: max_daily,
        roof_avg_kwh_m2: roof_avg,
        facade_avg_kwh_m2: facade_avg,
        summary,
    }
}

/// Computes natural cross-ventilation airflow vectors across rooms based on
/// operable windows and doors on distinct room walls (Phase 6.6).
pub fn build_cross_ventilation_airflow(project: &Project) -> Vec<AirflowVector> {
    let mut vectors = Vec::new();
    for room in &project.rooms {
        let mut opening_pts: Vec<(Point, f64, bool)> = Vec::new();
        for op in &project.openings {
            if !room.wall_ids.contains(&op.wall_id) {
                continue;
            }
            let Some(wall) = project.walls.iter().find(|w| w.id == op.wall_id) else {
                continue;
            };
            let pt = wall.point_at(op.t);
            let angle = (wall.end.y - wall.start.y)
                .atan2(wall.end.x - wall.start.x)
                .rem_euclid(PI);
            let is_win = matches!(op.kind, crate::domain::model::OpeningKind::Window);
            opening_pts.push((pt, angle, is_win));
        }

        if opening_pts.len() >= 2 {
            // Pick the pair of openings maximizing distance across the room.
            let mut best = (0usize, 1usize, -1.0_f64);
            for i in 0..opening_pts.len() {
                for j in (i + 1)..opening_pts.len() {
                    let d = opening_pts[i].0.distance(opening_pts[j].0);
                    if d > best.2 {
                        best = (i, j, d);
                    }
                }
            }
            let (p_a, ang_a, _) = opening_pts[best.0];
            let (p_b, ang_b, _) = opening_pts[best.1];
            let ang_diff = (ang_a - ang_b).abs();
            let distinct_sides = best.2 > 1.2 || (ang_diff > 0.35 && ang_diff < PI - 0.35);
            let ach = if distinct_sides { 6.5 } else { 2.4 };
            vectors.push(AirflowVector {
                room_id: room.id,
                room_name: room.display_name().to_owned(),
                from: p_a,
                to: p_b,
                is_cross_ventilation: distinct_sides,
                effective_ach: ach,
                summary: if distinct_sides {
                    format!("Ventilação cruzada ativa (~{ach:.1} ren/h)")
                } else {
                    format!("Ventilação unilateral (~{ach:.1} ren/h)")
                },
            });
        } else if let Some((p_a, _, _)) = opening_pts.first().copied() {
            let poly = project
                .room_usable_polygon(room)
                .or_else(|| project.room_polygon(room))
                .unwrap_or_default();
            if !poly.is_empty() {
                let n = poly.len() as f64;
                let center = Point::new(
                    poly.iter().map(|p| p.x).sum::<f64>() / n,
                    poly.iter().map(|p| p.y).sum::<f64>() / n,
                );
                vectors.push(AirflowVector {
                    room_id: room.id,
                    room_name: room.display_name().to_owned(),
                    from: p_a,
                    to: center,
                    is_cross_ventilation: false,
                    effective_ach: 1.5,
                    summary: "Ventilação unilateral (1 abertura · ~1,5 ren/h)".to_owned(),
                });
            }
        }
    }
    vectors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        georef::{Crs, GeoSite, to_grid},
        roof::RoofSide,
    };

    #[test]
    fn legal_time_follows_the_state_not_only_the_longitude() {
        // Western Paraná and Rio Grande do Sul are on Brasília time, Mato
        // Grosso do Sul at the same longitude is not.
        assert_eq!(utc_offset_for_site(Some("PR"), -54.59), -3.0); // Foz do Iguaçu
        assert_eq!(utc_offset_for_site(Some("rs"), -57.09), -3.0); // Uruguaiana
        assert_eq!(utc_offset_for_site(Some("PA"), -54.71), -3.0); // Santarém
        assert_eq!(utc_offset_for_site(Some("MS"), -54.62), -4.0); // Campo Grande
        assert_eq!(utc_offset_for_site(Some("AM"), -60.02), -4.0); // Manaus
        assert_eq!(utc_offset_for_site(Some("AM"), -69.94), -5.0); // Tabatinga
        assert_eq!(utc_offset_for_site(Some("AC"), -67.81), -5.0); // Rio Branco
        assert_eq!(utc_offset_for_site(Some("PE"), -34.88), -3.0); // Recife
        assert_eq!(utc_offset_for_site(Some("PE"), -32.42), -2.0); // Noronha
        assert_eq!(
            utc_offset_for_site(None, -54.59),
            utc_offset_for_longitude(-54.59)
        );
    }

    #[test]
    fn solar_position_hits_known_equinox_and_solstice_altitudes() {
        // Equator on March 21 solar noon: sun nearly overhead (~90°).
        let eq = solar_position(0.0, None, 0.0, true, 3, 21, 12.0);
        assert!(
            eq.altitude_deg > 88.5,
            "equator equinox alt = {}",
            eq.altitude_deg
        );

        // São Paulo (-23.55°) on June 21 solar noon: altitude ≈ 90° - (23.55° + 23.44°) = 43.0° due North.
        let sp_jun = solar_position(-23.55, None, -3.0, true, 6, 21, 12.0);
        assert!(
            (sp_jun.altitude_deg - 43.0).abs() < 0.5,
            "SP Jun 21 noon alt = {}",
            sp_jun.altitude_deg
        );
        assert!(
            sp_jun.azimuth_deg < 2.0 || sp_jun.azimuth_deg > 358.0,
            "SP Jun 21 noon az = {}",
            sp_jun.azimuth_deg
        );

        // São Paulo (-23.55°) on Dec 21 solar noon: sun nearly overhead (~89.9°).
        let sp_dec = solar_position(-23.55, None, -3.0, true, 12, 21, 12.0);
        assert!(
            sp_dec.altitude_deg > 89.0,
            "SP Dec 21 noon alt = {}",
            sp_dec.altitude_deg
        );

        // Morning is East (0..180), afternoon is West (180..360).
        let am = solar_position(-23.55, None, -3.0, true, 6, 21, 9.0);
        let pm = solar_position(-23.55, None, -3.0, true, 6, 21, 15.0);
        assert!(
            (20.0..90.0).contains(&am.azimuth_deg),
            "am az = {}",
            am.azimuth_deg
        );
        assert!(
            (270.0..340.0).contains(&pm.azimuth_deg),
            "pm az = {}",
            pm.azimuth_deg
        );
        assert!((am.altitude_deg - pm.altitude_deg).abs() < 0.5);
    }

    #[test]
    fn north_arrow_and_georeference_rotate_shadow_direction() {
        let mut project = Project::default();
        project
            .add_room(Point::new(4.0, 4.0), Point::new(8.0, 8.0), "Sala")
            .unwrap();
        project.set_terrain(Point::new(0.0, 0.0), Point::new(14.0, 14.0));
        project.comfort.solar.month = 6;
        project.comfort.solar.day = 21;
        project.comfort.solar.hour = 12.0;
        project.comfort.solar.use_solar_time = true;

        // Default: plan top = North -> Jun 21 noon sun in North (-Y) casts shadow South (+Y).
        let base = solar_study_report(&project);
        assert_eq!(base.north_source, NorthSource::DefaultTopNorth);
        assert!(
            base.shadow_dir_plan.y > 0.99,
            "shadow_dir = {:?}",
            base.shadow_dir_plan
        );

        // Add rotated NorthArrow note pointing East (+90° clockwise from plan top).
        let note_id = project
            .add_note(
                Point::new(1.0, 1.0),
                "N",
                NoteKind::Symbol(TechnicalSymbol::NorthArrow),
            )
            .unwrap();
        project
            .notes
            .iter_mut()
            .find(|n| n.id == note_id)
            .unwrap()
            .rotation_deg = 90.0;
        let rotated = solar_study_report(&project);
        assert_eq!(rotated.north_source, NorthSource::NorthArrowNote);
        assert!((rotated.north_plan_bearing_deg - 90.0).abs() < 1e-6);
        // Sun is in True North (+X on plan), so shadow falls West (-X on plan).
        assert!(
            rotated.shadow_dir_plan.x < -0.99,
            "rotated shadow_dir = {:?}",
            rotated.shadow_dir_plan
        );

        // Georeferencing overrides NorthArrow with true north.
        let crs = Crs::utm_for(-23.5505, -46.6333);
        let (e, n) = to_grid(crs, -23.5505, -46.6333);
        project.georeference.sites.push(GeoSite {
            name: "SP".to_owned(),
            crs,
            base_internal: Point::ORIGIN,
            base_east: e,
            base_north: n,
            base_level: 760.0,
            grid_rotation_deg: 30.0,
            survey: None,
        });
        let geo = solar_study_report(&project);
        assert_eq!(geo.north_source, NorthSource::Georeference);
        assert!((geo.north_plan_bearing_deg - 30.0).abs() < 2.0);
    }

    #[test]
    fn shadows_on_lot_cover_june21_and_december21_at_9h_and_15h() {
        let mut project = Project::default();
        project.apply_site_preset("curitiba_pr").unwrap();
        project.set_terrain(Point::new(0.0, 0.0), Point::new(15.0, 20.0));
        project
            .add_room(Point::new(4.0, 6.0), Point::new(10.0, 12.0), "Sala")
            .unwrap();
        project.structure.roofs.push(Roof::new(
            Point::new(4.0, 6.0),
            Point::new(10.0, 12.0),
            RoofSide::North,
            4.2,
            2.8,
        ));
        project.comfort.solar.show_shadows_on_plan = true;

        let report = solar_study_report(&project);
        assert_eq!(report.location_source, LocationSource::SiteClimate);
        assert_eq!(report.key_moments.len(), 4);
        for km in &report.key_moments {
            assert!(km.above_horizon, "{} should be above horizon", km.label);
            assert!(
                km.total_shadow_area_m2 > 36.0,
                "{} shadow area {} should exceed footprint",
                km.label,
                km.total_shadow_area_m2
            );
            let pct = km.lot_shaded_pct.expect("lot shaded percentage");
            assert!((5.0..=100.0).contains(&pct), "{} lot pct = {pct}", km.label);
        }
        // In Curitiba (Southern Hemisphere), winter solstice 21 Jun casts longer shadows than 21 Dec.
        assert!(
            report.key_moments[0].shadow_throw_per_m > report.key_moments[2].shadow_throw_per_m
        );
        assert!(!report.facades.is_empty());

        // 3D insolation heatmap & cross-ventilation airflow indicators (Phase 6.6).
        let heatmap = build_insolation_heatmap(&project);
        assert!(heatmap.cells.len() >= 5);
        assert!(heatmap.roof_avg_kwh_m2 > 1.0);
        assert!(heatmap.facade_avg_kwh_m2 > 0.5);

        let w0 = project.walls[0].id;
        let w2 = project.walls[2].id;
        project
            .add_opening(w0, crate::domain::model::OpeningKind::Window, 0.5)
            .unwrap();
        project
            .add_opening(w2, crate::domain::model::OpeningKind::Window, 0.5)
            .unwrap();
        let airflow = build_cross_ventilation_airflow(&project);
        assert_eq!(airflow.len(), 1);
        assert!(airflow[0].is_cross_ventilation);
        assert!(airflow[0].effective_ach > 5.0);
    }
}
