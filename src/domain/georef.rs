//! Georeferencing (T-30): SIRGAS 2000 geographic and UTM (zones 17 to 25,
//! north and south, EPSG:31971–31985) on the GRS80 ellipsoid, WGS84, and a
//! clean three-point model per named site — the internal origin (the plan's
//! 0,0), the project base point (a plan point with its shared E, N and
//! level) and an optional survey point to check against — with the grid
//! rotation of the plan, true north worked out from the meridian
//! convergence at the site, spot coordinates and conversion internal ↔
//! shared ↔ geographic.
//!
//! The projection is the Transverse Mercator in Krüger's series (third
//! order in n), around a millimetre anywhere in a 6° zone, written here so
//! Trazo needs no projection library. SIRGAS 2000 and WGS84 (G1762) agree
//! to a few centimetres; Trazo treats them as the same, as IBGE does for
//! drawing work.

use serde::{Deserialize, Serialize};

use super::{
    geometry::Point,
    model::Project,
    roof::{MarkStyle, PlanMark},
};

/// GRS80 semi-major axis, metres.
const A: f64 = 6_378_137.0;
/// GRS80 flattening.
const F: f64 = 1.0 / 298.257_222_101;
const K0: f64 = 0.9996;
const FALSE_EASTING: f64 = 500_000.0;
const FALSE_NORTHING_SOUTH: f64 = 10_000_000.0;

/// A coordinate reference system Trazo can convert.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "crs", rename_all = "snake_case")]
pub enum Crs {
    /// SIRGAS 2000 / UTM zone `zone` (17–25), south or north.
    Utm { zone: u8, south: bool },
}

impl Crs {
    /// The EPSG code.
    pub fn epsg(self) -> u32 {
        match self {
            Crs::Utm { zone, south } => {
                if south {
                    31960 + zone as u32
                } else {
                    31954 + zone as u32
                }
            }
        }
    }

    /// From an EPSG code (31971–31976 north, 31977–31985 south).
    pub fn from_epsg(code: u32) -> Option<Crs> {
        match code {
            31971..=31976 => Some(Crs::Utm {
                zone: (code - 31954) as u8,
                south: false,
            }),
            31977..=31985 => Some(Crs::Utm {
                zone: (code - 31960) as u8,
                south: true,
            }),
            _ => None,
        }
    }

    /// The zone of a longitude, south of the equator when `lat < 0`.
    pub fn utm_for(lat: f64, lon: f64) -> Crs {
        Crs::Utm {
            zone: (((lon + 180.0) / 6.0).floor() as i32 + 1).clamp(1, 60) as u8,
            south: lat < 0.0,
        }
    }

    pub fn label(self) -> String {
        match self {
            Crs::Utm { zone, south } => format!(
                "SIRGAS 2000 / UTM {zone}{} (EPSG:{})",
                if south { "S" } else { "N" },
                self.epsg()
            ),
        }
    }

    fn central_meridian(self) -> f64 {
        match self {
            Crs::Utm { zone, .. } => zone as f64 * 6.0 - 183.0,
        }
    }

    fn false_northing(self) -> f64 {
        match self {
            Crs::Utm { south: true, .. } => FALSE_NORTHING_SOUTH,
            Crs::Utm { south: false, .. } => 0.0,
        }
    }
}

struct Series {
    big_a: f64,
    alpha: [f64; 3],
    beta: [f64; 3],
    delta: [f64; 3],
    e2n: f64,
}

fn series() -> Series {
    let n = F / (2.0 - F);
    let (n2, n3) = (n * n, n * n * n);
    Series {
        big_a: A / (1.0 + n) * (1.0 + n2 / 4.0 + n2 * n2 / 64.0),
        alpha: [
            n / 2.0 - 2.0 * n2 / 3.0 + 5.0 * n3 / 16.0,
            13.0 * n2 / 48.0 - 3.0 * n3 / 5.0,
            61.0 * n3 / 240.0,
        ],
        beta: [
            n / 2.0 - 2.0 * n2 / 3.0 + 37.0 * n3 / 96.0,
            n2 / 48.0 + n3 / 15.0,
            17.0 * n3 / 480.0,
        ],
        delta: [
            2.0 * n - 2.0 * n2 / 3.0 - 2.0 * n3,
            7.0 * n2 / 3.0 - 8.0 * n3 / 5.0,
            56.0 * n3 / 15.0,
        ],
        e2n: 2.0 * n.sqrt() / (1.0 + n),
    }
}

/// Geographic (degrees) to grid (E, N) in `crs`.
pub fn to_grid(crs: Crs, lat: f64, lon: f64) -> (f64, f64) {
    let s = series();
    let phi = lat.to_radians();
    let dl = (lon - crs.central_meridian()).to_radians();
    let t = (phi.sin().atanh() - s.e2n * (s.e2n * phi.sin()).atanh()).sinh();
    let xi = (t / dl.cos()).atan();
    let eta = (dl.sin() / (1.0 + t * t).sqrt()).atanh();
    let mut e = eta;
    let mut n = xi;
    for (j, a) in s.alpha.iter().enumerate() {
        let k = 2.0 * (j + 1) as f64;
        e += a * (k * xi).cos() * (k * eta).sinh();
        n += a * (k * xi).sin() * (k * eta).cosh();
    }
    (
        FALSE_EASTING + K0 * s.big_a * e,
        crs.false_northing() + K0 * s.big_a * n,
    )
}

/// Grid (E, N) in `crs` to geographic (degrees).
pub fn to_geographic(crs: Crs, east: f64, north: f64) -> (f64, f64) {
    let s = series();
    let xi = (north - crs.false_northing()) / (K0 * s.big_a);
    let eta = (east - FALSE_EASTING) / (K0 * s.big_a);
    let mut xi1 = xi;
    let mut eta1 = eta;
    for (j, b) in s.beta.iter().enumerate() {
        let k = 2.0 * (j + 1) as f64;
        xi1 -= b * (k * xi).sin() * (k * eta).cosh();
        eta1 -= b * (k * xi).cos() * (k * eta).sinh();
    }
    let chi = (xi1.sin() / eta1.cosh()).asin();
    let mut phi = chi;
    for (j, d) in s.delta.iter().enumerate() {
        phi += d * (2.0 * (j + 1) as f64 * chi).sin();
    }
    let lon = crs.central_meridian() + (eta1.sinh() / xi1.cos()).atan().to_degrees();
    (phi.to_degrees(), lon)
}

/// A named site: the project base point and its shared coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeoSite {
    pub name: String,
    pub crs: Crs,
    /// The project base point on the plan, metres.
    pub base_internal: Point,
    /// Its shared (grid) easting, northing and level, metres.
    pub base_east: f64,
    pub base_north: f64,
    #[serde(default)]
    pub base_level: f64,
    /// Angle from the plan's top to grid north, degrees clockwise.
    #[serde(default)]
    pub grid_rotation_deg: f64,
    /// A survey point: plan position and its known E, N, level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub survey: Option<(Point, f64, f64, f64)>,
}

/// The project's georeference: named sites, one active.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Georeference {
    #[serde(default)]
    pub sites: Vec<GeoSite>,
    #[serde(default)]
    pub active: usize,
    /// Spot coordinate annotations on the plan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spots: Vec<Point>,
}

impl Georeference {
    pub fn is_empty(&self) -> bool {
        self.sites.is_empty() && self.spots.is_empty()
    }

    pub fn site(&self) -> Option<&GeoSite> {
        self.sites.get(self.active).or(self.sites.first())
    }
}

/// Spot coordinates of a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotCoordinates {
    pub east: f64,
    pub north: f64,
    pub level: f64,
    pub lat: f64,
    pub lon: f64,
}

impl GeoSite {
    /// Plan point to shared (E, N).
    pub fn to_shared(&self, p: Point) -> (f64, f64) {
        // Plan y grows south: project frame (east, north) = (x, -y).
        let (x, y) = (p.x - self.base_internal.x, -(p.y - self.base_internal.y));
        let t = (-self.grid_rotation_deg).to_radians();
        // Grid north sits `grid_rotation_deg` clockwise of the plan's top,
        // so project vectors turn counter-clockwise by that angle.
        let (s, c) = (-t).sin_cos();
        (
            self.base_east + x * c - y * s,
            self.base_north + x * s + y * c,
        )
    }

    /// Shared (E, N) to plan point.
    pub fn to_internal(&self, east: f64, north: f64) -> Point {
        let (de, dn) = (east - self.base_east, north - self.base_north);
        let t = self.grid_rotation_deg.to_radians();
        let (s, c) = (-t).sin_cos();
        let (x, y) = (de * c - dn * s, de * s + dn * c);
        Point::new(self.base_internal.x + x, self.base_internal.y - y)
    }

    /// Spot coordinates of plan point `p` at `elevation` above ±0,00.
    pub fn spot(&self, p: Point, elevation: f64) -> SpotCoordinates {
        let (east, north) = self.to_shared(p);
        let (lat, lon) = to_geographic(self.crs, east, north);
        SpotCoordinates {
            east,
            north,
            level: self.base_level + elevation,
            lat,
            lon,
        }
    }

    /// Degrees to add to a plan bearing (clockwise from the plan's top) to
    /// get the true azimuth at the base point: grid rotation plus the
    /// meridian convergence.
    pub fn true_north_correction(&self) -> f64 {
        let (lat, lon) = to_geographic(self.crs, self.base_east, self.base_north);
        let (e1, n1) = to_grid(self.crs, lat + 1e-4, lon);
        // Grid azimuth of true north (clockwise from grid north).
        let grid_az = (e1 - self.base_east)
            .atan2(n1 - self.base_north)
            .to_degrees();
        // A plan bearing β is a grid azimuth β − rotation… seen from true
        // north, a further −grid_az.
        let correction = -self.grid_rotation_deg - grid_az;
        (correction + 180.0).rem_euclid(360.0) - 180.0
    }

    /// The survey point's misfit: plan position converted vs its known
    /// E, N, metres.
    pub fn survey_misfit(&self) -> Option<f64> {
        let (p, e, n, _) = self.survey?;
        let (pe, pn) = self.to_shared(p);
        Some(((pe - e).powi(2) + (pn - n).powi(2)).sqrt())
    }
}

/// What picking a city did to the georeference (review 9.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CityGeoreference {
    /// There is no georeference, and none was asked for.
    Absent,
    /// A georeference was made at the city.
    Created,
    /// The georeference made from an earlier city moved to this one.
    Moved,
    /// The georeference holds the person's own coordinates or survey and
    /// was kept; it is replaced only when they choose to.
    KeptCustom,
}

impl CityGeoreference {
    /// A sentence for the status line about the georeference, or nothing.
    pub fn note(self) -> &'static str {
        match self {
            Self::Absent | Self::Created => "",
            Self::Moved => " O georreferenciamento acompanhou a cidade.",
            Self::KeptCustom => {
                " O georreferenciamento tem coordenadas próprias e foi mantido; troque-o em Local da obra se quiser."
            }
        }
    }
}

/// Whether `site` is one a city pick made: no survey, and its base point
/// at a bundled city's own coordinates.
fn site_from_city(site: &GeoSite) -> bool {
    site.survey.is_none()
        && super::codes::data::builtin_site_presets()
            .iter()
            .any(|city| {
                let crs = Crs::utm_for(city.latitude, city.longitude);
                let (east, north) = to_grid(crs, city.latitude, city.longitude);
                crs == site.crs && (east - site.base_east).hypot(north - site.base_north) < 1.0
            })
}

impl Project {
    /// Points the active georeference at `city` (review 9.2), so the site
    /// climate, the UTM coordinates and true north name the same place. A
    /// georeference made from an earlier city follows; one with the
    /// person's own coordinates or survey is kept unless `replace_custom`.
    /// With none, one is made only when `create`. The base point stays
    /// where it is on the plan, and so does the plan's grid rotation.
    pub fn georeference_city(
        &mut self,
        city: &super::codes::SitePreset,
        create: bool,
        replace_custom: bool,
    ) -> CityGeoreference {
        let crs = Crs::utm_for(city.latitude, city.longitude);
        let (east, north) = to_grid(crs, city.latitude, city.longitude);
        let active = self
            .georeference
            .active
            .min(self.georeference.sites.len().saturating_sub(1));
        let Some(site) = self.georeference.sites.get_mut(active) else {
            if !create {
                return CityGeoreference::Absent;
            }
            self.georeference.sites.push(GeoSite {
                name: city.city.clone(),
                crs,
                base_internal: Point::ORIGIN,
                base_east: east,
                base_north: north,
                base_level: city.altitude_m,
                grid_rotation_deg: 0.0,
                survey: None,
            });
            self.georeference.active = 0;
            return CityGeoreference::Created;
        };
        if !replace_custom && !site_from_city(site) {
            return CityGeoreference::KeptCustom;
        }
        site.name.clone_from(&city.city);
        site.crs = crs;
        site.base_east = east;
        site.base_north = north;
        site.base_level = city.altitude_m;
        site.survey = None;
        CityGeoreference::Moved
    }
}

impl Project {
    /// The active georeferenced site, if any.
    pub fn geo_site(&self) -> Option<&GeoSite> {
        self.georeference.site()
    }

    /// Spot coordinate marks: a cross at each spot.
    pub fn spot_marks(&self) -> Vec<PlanMark> {
        let mut out = Vec::new();
        if self.geo_site().is_none() {
            return out;
        }
        for p in &self.georeference.spots {
            let h = 0.15;
            out.push(PlanMark {
                a: Point::new(p.x - h, p.y),
                b: Point::new(p.x + h, p.y),
                style: MarkStyle::Arrow,
            });
            out.push(PlanMark {
                a: Point::new(p.x, p.y - h),
                b: Point::new(p.x, p.y + h),
                style: MarkStyle::Arrow,
            });
        }
        out
    }

    /// Spot coordinate labels: `E 333 444,123 · N 7 394 555,321`.
    pub fn spot_labels(&self) -> Vec<(Point, String)> {
        let Some(site) = self.geo_site() else {
            return Vec::new();
        };
        let fmt = |v: f64| {
            let whole = format!("{:.3}", v).replace('.', ",");
            let (int, frac) = whole.split_once(',').unwrap_or((&whole, ""));
            let mut grouped = String::new();
            for (i, ch) in int.chars().rev().enumerate() {
                if i > 0 && i % 3 == 0 && ch != '-' {
                    grouped.push(' ');
                }
                grouped.push(ch);
            }
            format!("{},{frac}", grouped.chars().rev().collect::<String>())
        };
        self.georeference
            .spots
            .iter()
            .map(|p| {
                let s = site.spot(*p, 0.0);
                (*p, format!("E {} · N {}", fmt(s.east), fmt(s.north)))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_city_moves_the_georeference_made_from_the_first() {
        let city = |id: &str| {
            crate::domain::codes::data::builtin_site_presets()
                .iter()
                .find(|p| p.id == id)
                .unwrap()
        };
        let at = |project: &Project| {
            let site = project.geo_site().unwrap();
            let spot = site.spot(site.base_internal, 0.0);
            (spot.lat, spot.lon)
        };
        let mut project = Project::default();
        let curitiba = city("curitiba_pr");
        project.apply_site_preset("curitiba_pr").unwrap();
        assert_eq!(
            project.georeference_city(curitiba, false, false),
            CityGeoreference::Absent
        );
        assert_eq!(
            project.georeference_city(curitiba, true, false),
            CityGeoreference::Created
        );
        project.georeference.sites[0].grid_rotation_deg = 12.0;

        // A second city: the georeference made from the first follows it,
        // as the climate does; it used to stay in Curitiba.
        let recife = city("recife_pe");
        project.apply_site_preset("recife_pe").unwrap();
        assert_eq!(
            project.georeference_city(recife, true, false),
            CityGeoreference::Moved
        );
        let (lat, lon) = at(&project);
        assert!((lat - recife.latitude).abs() < 1e-6 && (lon - recife.longitude).abs() < 1e-6);
        let site = project.geo_site().unwrap();
        assert_eq!(
            (site.name.as_str(), site.grid_rotation_deg),
            ("Recife", 12.0)
        );

        // The person's own survey stays unless they choose to replace it.
        project.georeference.sites[0].survey = Some((Point::ORIGIN, 1.0, 2.0, 3.0));
        let manaus = city("manaus_am");
        assert_eq!(
            project.georeference_city(manaus, true, false),
            CityGeoreference::KeptCustom
        );
        assert!((at(&project).0 - recife.latitude).abs() < 1e-6);
        assert_eq!(
            project.georeference_city(manaus, true, true),
            CityGeoreference::Moved
        );
        assert!((at(&project).0 - manaus.latitude).abs() < 1e-6);
    }

    #[test]
    fn utm_round_trips_to_the_millimetre_and_hits_known_values() {
        let crs = Crs::from_epsg(31983).unwrap();
        assert_eq!(
            crs,
            Crs::Utm {
                zone: 23,
                south: true
            }
        );
        assert_eq!(crs.epsg(), 31983);
        assert_eq!(
            Crs::from_epsg(31975),
            Some(Crs::Utm {
                zone: 21,
                south: false
            })
        );
        // On the central meridian at the equator.
        let (e, n) = to_grid(crs, 0.0, -45.0);
        assert!((e - 500_000.0).abs() < 1e-6 && (n - 10_000_000.0).abs() < 1e-6);
        // One degree south on the central meridian: k0 × 110 574,39 m of
        // meridian arc.
        let (_, n) = to_grid(crs, -1.0, -45.0);
        assert!((10_000_000.0 - n - K0 * 110_574.39).abs() < 0.05, "{n}");
        // Round trips anywhere in the zone, to the millimetre.
        for (lat, lon) in [
            (-23.5505, -46.6333),
            (-15.79, -47.88),
            (-30.0, -42.1),
            (-5.0, -47.9),
        ] {
            let c = Crs::utm_for(lat, lon);
            let (e, n) = to_grid(c, lat, lon);
            let (la, lo) = to_geographic(c, e, n);
            let (e2, n2) = to_grid(c, la, lo);
            assert!(
                (e - e2).abs() < 1e-3 && (n - n2).abs() < 1e-3,
                "{lat} {lon}"
            );
            assert!((la - lat).abs() < 1e-8 && (lo - lon).abs() < 1e-8);
        }
        assert_eq!(
            Crs::utm_for(-23.55, -46.63),
            Crs::Utm {
                zone: 23,
                south: true
            }
        );
    }

    #[test]
    fn a_rotated_site_converts_both_ways_and_finds_true_north() {
        let crs = Crs::Utm {
            zone: 23,
            south: true,
        };
        let (e0, n0) = to_grid(crs, -23.5505, -46.6333);
        let site = GeoSite {
            name: "Lote".to_owned(),
            crs,
            base_internal: Point::new(2.0, 3.0),
            base_east: e0,
            base_north: n0,
            base_level: 760.0,
            grid_rotation_deg: 30.0,
            survey: None,
        };
        // The base point is its own shared coordinates.
        let (e, n) = site.to_shared(Point::new(2.0, 3.0));
        assert!((e - e0).abs() < 1e-9 && (n - n0).abs() < 1e-9);
        // 10 m up the plan goes 30° west of grid north.
        let (e, n) = site.to_shared(Point::new(2.0, -7.0));
        assert!(
            (e - (e0 - 5.0)).abs() < 1e-9
                && (n - (n0 + 10.0 * 30f64.to_radians().cos())).abs() < 1e-9,
            "{e} {n}"
        );
        let back = site.to_internal(e, n);
        assert!(back.distance(Point::new(2.0, -7.0)) < 1e-9);
        // West of the central meridian in the south, grid north leans east
        // of true north; the correction stays near the grid rotation.
        let c = site.true_north_correction();
        assert!((c + 30.0).abs() < 2.0, "{c}");
        let spot = site.spot(Point::new(2.0, 3.0), 1.0);
        assert!((spot.lat + 23.5505).abs() < 1e-8 && (spot.level - 761.0).abs() < 1e-12);
    }
}
