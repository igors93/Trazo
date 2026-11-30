//! 3D terrain (`Toposolid`) and property lines (T-29).
//!
//! A toposolid is shaped by spot elevations — typed, read from a CSV
//! survey or from the points, lines, polylines and 3D faces of a DXF — over
//! the exact constrained Delaunay mesh of T-24/T-25. It gives contour lines
//! for the plan (every interval, a heavier one every few), the height at any
//! point and the ground profile cut by a section. Property lines keep the
//! lot as recorded in the deed (*matrícula*): the azimuth, bearing (*rumo*)
//! and length of every side, the area and perimeter, the closure error of a
//! description typed side by side, and the ABNT dash-dot line.

use serde::{Deserialize, Serialize};

use super::{
    geometry::{Point, cdt, polygon_area, polygon_perimeter},
    model::Project,
    roof::{MarkStyle, PlanMark},
};

/// A surveyed point.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpotElevation {
    pub at: Point,
    /// Site level, metres.
    pub z: f64,
}

fn default_interval() -> f64 {
    0.5
}
fn default_major() -> usize {
    5
}

/// The terrain solid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Toposolid {
    pub points: Vec<SpotElevation>,
    /// Contour interval, metres.
    #[serde(default = "default_interval")]
    pub interval_m: f64,
    /// Every how many contours a heavier one.
    #[serde(default = "default_major")]
    pub major_every: usize,
    /// Site level of the project's ±0,00.
    #[serde(default)]
    pub reference_m: f64,
}

/// The triangulated surface.
#[derive(Clone, Debug, Default)]
pub struct TerrainMesh {
    pub triangles: Vec<[(Point, f64); 3]>,
    pub lowest_m: f64,
    pub highest_m: f64,
    pub area_m2: f64,
}

/// A contour segment and whether it is a major one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContourSegment {
    pub a: Point,
    pub b: Point,
    pub level_m: f64,
    pub major: bool,
}

/// Convex hull (counter-clockwise, Andrew's monotone chain).
fn hull(points: &[Point]) -> Vec<Point> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| a.distance(*b) < 1e-6);
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: Point, a: Point, b: Point| a.minus(o).cross(b.minus(o));
    let mut lower: Vec<Point> = Vec::new();
    for p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], *p) <= 0.0 {
            lower.pop();
        }
        lower.push(*p);
    }
    let mut upper: Vec<Point> = Vec::new();
    for p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], *p) <= 0.0 {
            upper.pop();
        }
        upper.push(*p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

impl Toposolid {
    pub fn check(&self) -> Result<(), String> {
        if self.points.len() < 3 {
            return Err("O terreno precisa de pelo menos 3 pontos cotados.".to_owned());
        }
        if self
            .points
            .iter()
            .any(|p| !p.at.is_finite() || !p.z.is_finite())
        {
            return Err("Ponto cotado inválido.".to_owned());
        }
        if !(0.05..=50.0).contains(&self.interval_m) {
            return Err("A equidistância das curvas deve ficar entre 0,05 e 50 m.".to_owned());
        }
        Ok(())
    }

    /// The surface over the hull of the points.
    pub fn mesh(&self) -> Result<TerrainMesh, String> {
        self.check()?;
        let plan: Vec<Point> = self.points.iter().map(|p| p.at).collect();
        let outline = hull(&plan);
        if outline.len() < 3 || polygon_area(&outline) < 1e-6 {
            return Err("Os pontos cotados estão todos alinhados.".to_owned());
        }
        let mesh = cdt::triangulate(&outline, &[], &plan, &[])?;
        let z = |q: Point| {
            self.points
                .iter()
                .min_by(|a, b| a.at.distance(q).total_cmp(&b.at.distance(q)))
                .map_or(0.0, |p| p.z)
        };
        let mut out = TerrainMesh {
            lowest_m: f64::INFINITY,
            highest_m: f64::NEG_INFINITY,
            ..TerrainMesh::default()
        };
        for t in &mesh.triangles {
            let corners = [
                (mesh.points[t[0]], z(mesh.points[t[0]])),
                (mesh.points[t[1]], z(mesh.points[t[1]])),
                (mesh.points[t[2]], z(mesh.points[t[2]])),
            ];
            for (_, h) in corners {
                out.lowest_m = out.lowest_m.min(h);
                out.highest_m = out.highest_m.max(h);
            }
            let (a, b, c) = (corners[0].0, corners[1].0, corners[2].0);
            out.area_m2 += (b.minus(a).cross(c.minus(a)) * 0.5).abs();
            out.triangles.push(corners);
        }
        Ok(out)
    }

    /// Contour segments (marching triangles).
    pub fn contours(&self, mesh: &TerrainMesh) -> Vec<ContourSegment> {
        let step = self.interval_m.max(0.05);
        let first = (mesh.lowest_m / step).ceil() as i64;
        let last = (mesh.highest_m / step).floor() as i64;
        let mut out = Vec::new();
        if last - first > 2000 {
            return out;
        }
        for k in first..=last {
            let level = k as f64 * step;
            for t in &mesh.triangles {
                let mut hits = Vec::new();
                // A corner exactly on the level counts as just above it.
                let lift = |z: f64| {
                    if (z - level).abs() < 1e-9 {
                        level + 1e-9
                    } else {
                        z
                    }
                };
                for i in 0..3 {
                    let (pa, za) = t[i];
                    let (pb, zb) = t[(i + 1) % 3];
                    let (za, zb) = (lift(za), lift(zb));
                    if (za - level) * (zb - level) < 0.0 {
                        let f = (level - za) / (zb - za);
                        hits.push(pa.lerp(pb, f));
                    }
                }
                if hits.len() >= 2 && hits[0].distance(hits[1]) > 1e-6 {
                    out.push(ContourSegment {
                        a: hits[0],
                        b: hits[1],
                        level_m: level,
                        major: self.major_every > 0 && k.rem_euclid(self.major_every as i64) == 0,
                    });
                }
            }
        }
        out
    }

    /// Ground level over `p`, if inside the surveyed area.
    pub fn height_at(mesh: &TerrainMesh, p: Point) -> Option<f64> {
        mesh.triangles.iter().find_map(|t| {
            let [(a, za), (b, zb), (c, zc)] = *t;
            let det = b.minus(a).cross(c.minus(a));
            if det.abs() < 1e-12 {
                return None;
            }
            let u = p.minus(a).cross(c.minus(a)) / det;
            let v = b.minus(a).cross(p.minus(a)) / det;
            (u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9)
                .then_some(za + u * (zb - za) + v * (zc - za))
        })
    }

    /// Ground profile from `a` to `b`: (distance along, level), every 10 cm.
    pub fn profile(mesh: &TerrainMesh, a: Point, b: Point) -> Vec<(f64, f64)> {
        let length = a.distance(b);
        let steps = ((length / 0.1).ceil() as usize).clamp(2, 4000);
        (0..=steps)
            .filter_map(|i| {
                let d = length * i as f64 / steps as f64;
                Self::height_at(mesh, a.lerp(b, i as f64 / steps as f64)).map(|z| (d, z))
            })
            .collect()
    }
}

/// Reads a CSV survey: `x;y;z` or `x,y,z` per line (a header and other
/// columns before the three numbers are skipped).
pub fn read_csv(text: &str) -> Result<Vec<SpotElevation>, String> {
    let mut out = Vec::new();
    for line in text.lines() {
        // With semicolons the comma is the decimal mark.
        let fields: Vec<f64> = if line.contains(';') {
            line.split(';')
                .filter_map(|f| f.trim().replace(',', ".").parse::<f64>().ok())
                .collect()
        } else {
            line.split([',', '\t', ' '])
                .filter(|f| !f.trim().is_empty())
                .filter_map(|f| f.trim().parse::<f64>().ok())
                .collect()
        };
        if fields.len() >= 3 {
            let n = fields.len();
            out.push(SpotElevation {
                at: Point::new(fields[n - 3], -fields[n - 2]),
                z: fields[n - 1],
            });
        }
    }
    if out.len() < 3 {
        return Err("O CSV precisa de pelo menos 3 linhas com x, y e z.".to_owned());
    }
    Ok(out)
}

/// Reads the 3D points of a DXF: POINT, LINE, 3DFACE, POLYLINE vertices
/// and LWPOLYLINE vertices at their elevation (contour lines).
pub fn read_dxf(text: &str) -> Result<Vec<SpotElevation>, String> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out: Vec<SpotElevation> = Vec::new();
    let mut i = 0;
    let mut entity = String::new();
    let mut elevation = 0.0;
    let mut pending: [Option<f64>; 3] = [None; 3];
    let mut pending_alt: [[Option<f64>; 3]; 3] = [[None; 3]; 3];
    let flush = |out: &mut Vec<SpotElevation>, x: Option<f64>, y: Option<f64>, z: Option<f64>| {
        if let (Some(x), Some(y), Some(z)) = (x, y, z) {
            out.push(SpotElevation {
                at: Point::new(x, -y),
                z,
            });
        }
    };
    while i + 1 < lines.len() {
        let code: i32 = lines[i].parse().unwrap_or(-1);
        let value = lines[i + 1];
        i += 2;
        match code {
            0 => {
                if entity == "LWPOLYLINE" {
                    flush(&mut out, pending[0], pending[1], Some(elevation));
                } else {
                    flush(&mut out, pending[0], pending[1], pending[2]);
                }
                for alt in pending_alt {
                    flush(&mut out, alt[0], alt[1], alt[2]);
                }
                entity = value.to_uppercase();
                elevation = 0.0;
                pending = [None; 3];
                pending_alt = [[None; 3]; 3];
            }
            38 => elevation = value.parse().unwrap_or(0.0),
            10 | 20 | 30 => {
                let v = value.parse().ok();
                let k = ((code - 10) / 10) as usize;
                if entity == "LWPOLYLINE" && code == 10 && pending[0].is_some() {
                    flush(&mut out, pending[0], pending[1], Some(elevation));
                    pending = [None; 3];
                }
                if matches!(
                    entity.as_str(),
                    "POINT" | "LINE" | "3DFACE" | "VERTEX" | "LWPOLYLINE"
                ) {
                    pending[k] = v;
                }
            }
            11 | 21 | 31 | 12 | 22 | 32 | 13 | 23 | 33 => {
                if matches!(entity.as_str(), "LINE" | "3DFACE") {
                    let slot = (code % 10 - 1) as usize;
                    let k = ((code / 10) - 1) as usize;
                    pending_alt[slot][k] = value.parse().ok();
                }
            }
            _ => {}
        }
    }
    let mut unique: Vec<SpotElevation> = Vec::new();
    for p in out {
        if !unique.iter().any(|q| q.at.distance(p.at) < 0.01) {
            unique.push(p);
        }
        if unique.len() >= 5000 {
            break;
        }
    }
    if unique.len() < 3 {
        return Err("O DXF não tem pontos 3D suficientes (pontos, linhas, faces 3D ou curvas com elevação).".to_owned());
    }
    Ok(unique)
}

/// A property line (lot boundary) as recorded in the deed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PropertyLine {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    pub vertices: Vec<Point>,
    /// Gap between the last point of a side-by-side description and the
    /// first, metres (0 when drawn).
    #[serde(default)]
    pub closure_error_m: f64,
}

/// One side of a property line.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundarySide {
    pub from: Point,
    pub to: Point,
    pub length_m: f64,
    pub azimuth_deg: f64,
    pub bearing: String,
}

/// Azimuth of `a → b` from north, clockwise, degrees; north is the top of
/// the plan (smaller y) turned by `north_deg`.
pub fn azimuth(a: Point, b: Point, north_deg: f64) -> f64 {
    let d = b.minus(a);
    // Plan y grows south: east = +x, north = -y.
    let az = d.x.atan2(-d.y).to_degrees() + north_deg;
    az.rem_euclid(360.0)
}

/// Degrees as `45°30'15"`.
pub fn dms(deg: f64) -> String {
    let total = (deg.abs() * 3600.0).round() as i64;
    format!(
        "{}°{:02}'{:02}\"",
        total / 3600,
        (total / 60) % 60,
        total % 60
    )
}

/// The quadrant bearing (*rumo*) of an azimuth: `N 45°00'00" E`.
pub fn bearing(az: f64) -> String {
    let az = az.rem_euclid(360.0);
    let (ns, ew, angle) = if az <= 90.0 {
        ("N", "E", az)
    } else if az <= 180.0 {
        ("S", "E", 180.0 - az)
    } else if az <= 270.0 {
        ("S", "W", az - 180.0)
    } else {
        ("N", "W", 360.0 - az)
    };
    format!("{ns} {} {ew}", dms(angle))
}

/// Parses an azimuth (`123.5`, `123°30'`) or a bearing (`N 45°30' E`,
/// `S45-30-00W`), degrees.
pub fn parse_direction(text: &str) -> Result<f64, String> {
    let t = text
        .trim()
        .to_uppercase()
        .replace(['º', '°'], " ")
        .replace(['\'', '"', '-', '′', '″'], " ");
    let first = t.chars().next().ok_or("Direção vazia.")?;
    let last = t.chars().last().ok_or("Direção vazia.")?;
    let numbers: Vec<f64> = t
        .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.replace(',', ".").parse().ok())
        .collect();
    let angle = numbers.first().copied().ok_or("Direção sem número.")?
        + numbers.get(1).copied().unwrap_or(0.0) / 60.0
        + numbers.get(2).copied().unwrap_or(0.0) / 3600.0;
    let quadrant = matches!(first, 'N' | 'S') && matches!(last, 'E' | 'W' | 'L' | 'O');
    if !quadrant {
        return Ok(angle.rem_euclid(360.0));
    }
    if angle > 90.0 {
        return Err("Num rumo o ângulo vai de 0 a 90°.".to_owned());
    }
    let east = matches!(last, 'E' | 'L');
    Ok(match (first, east) {
        ('N', true) => angle,
        ('S', true) => 180.0 - angle,
        ('S', false) => 180.0 + angle,
        _ => (360.0 - angle).rem_euclid(360.0),
    })
}

impl PropertyLine {
    pub fn sides(&self, north_deg: f64) -> Vec<BoundarySide> {
        let n = self.vertices.len();
        (0..n)
            .map(|i| {
                let (a, b) = (self.vertices[i], self.vertices[(i + 1) % n]);
                let az = azimuth(a, b, north_deg);
                BoundarySide {
                    from: a,
                    to: b,
                    length_m: a.distance(b),
                    azimuth_deg: az,
                    bearing: bearing(az),
                }
            })
            .collect()
    }

    pub fn area_m2(&self) -> f64 {
        polygon_area(&self.vertices)
    }

    pub fn perimeter_m(&self) -> f64 {
        polygon_perimeter(&self.vertices)
    }

    /// From `start`, side by side: (azimuth, length). The last side should
    /// end at `start`; the gap is kept as the closure error.
    pub fn from_traverse(
        start: Point,
        sides: &[(f64, f64)],
        north_deg: f64,
    ) -> Result<PropertyLine, String> {
        if sides.len() < 3 {
            return Err("O memorial precisa de pelo menos 3 lados.".to_owned());
        }
        let mut vertices = vec![start];
        let mut at = start;
        for (az, length) in sides {
            if !(length.is_finite() && *length > 0.0) {
                return Err("Lado com comprimento inválido.".to_owned());
            }
            let a = (az - north_deg).to_radians();
            at = Point::new(at.x + length * a.sin(), at.y - length * a.cos());
            vertices.push(at);
        }
        let closure = at.distance(start);
        vertices.pop();
        Ok(PropertyLine {
            id: 0,
            name: String::new(),
            vertices,
            closure_error_m: closure,
        })
    }
}

impl Project {
    /// Degrees added to a plan bearing (clockwise from the plan's top) to
    /// get the true azimuth: 0 until the project is georeferenced (T-30).
    pub fn true_north_deg(&self) -> f64 {
        self.geo_site()
            .map_or(0.0, super::georef::GeoSite::true_north_correction)
    }

    /// Contours (major ones as ridges), property lines (dash-dot, as eaves
    /// style is solid) of the site.
    pub fn site_marks(&self) -> Vec<PlanMark> {
        let mut out = Vec::new();
        if let Some(topo) = &self.toposolid
            && let Ok(mesh) = topo.mesh()
        {
            for c in topo.contours(&mesh) {
                out.push(PlanMark {
                    a: c.a,
                    b: c.b,
                    style: if c.major {
                        MarkStyle::Hip
                    } else {
                        MarkStyle::Wall
                    },
                });
            }
        }
        out
    }

    /// Ground profile under a section line, relative to the project's
    /// ±0,00.
    pub fn terrain_profile(&self, a: Point, b: Point) -> Vec<(f64, f64)> {
        let Some(topo) = &self.toposolid else {
            return Vec::new();
        };
        let Ok(mesh) = topo.mesh() else {
            return Vec::new();
        };
        Toposolid::profile(&mesh, a, b)
            .into_iter()
            .map(|(d, z)| (d, z - topo.reference_m))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slope() -> Toposolid {
        // A plane rising 1 m per 10 m to the east (x), 20 × 20 m.
        let mut points = Vec::new();
        for i in 0..=4 {
            for j in 0..=4 {
                let (x, y) = (i as f64 * 5.0, j as f64 * 5.0);
                points.push(SpotElevation {
                    at: Point::new(x, y),
                    z: 100.0 + x / 10.0,
                });
            }
        }
        Toposolid {
            points,
            interval_m: 0.5,
            major_every: 2,
            reference_m: 100.0,
        }
    }

    #[test]
    fn a_survey_gives_contours_heights_and_a_section_profile() {
        let topo = slope();
        let mesh = topo.mesh().unwrap();
        assert!((mesh.area_m2 - 400.0).abs() < 1e-6);
        let contours = topo.contours(&mesh);
        let levels: std::collections::BTreeSet<i64> = contours
            .iter()
            .map(|c| (c.level_m * 10.0).round() as i64)
            .collect();
        // 100,5 to 101,5 cross the slope and 102 runs along its high edge;
        // 100, at the low edge, counts as just above the ground there.
        assert_eq!(levels.len(), 4, "{levels:?}");
        assert!(
            contours
                .iter()
                .all(|c| (c.a.x - (c.level_m - 100.0) * 10.0).abs() < 1e-6)
        );
        assert!(contours.iter().any(|c| c.major));
        let h = Toposolid::height_at(&mesh, Point::new(7.5, 3.0)).unwrap();
        assert!((h - 100.75).abs() < 1e-9);
        let mut project = Project::default();
        project.toposolid = Some(topo);
        let profile = project.terrain_profile(Point::new(0.0, 10.0), Point::new(20.0, 10.0));
        assert!((profile.first().unwrap().1).abs() < 1e-9);
        assert!((profile.last().unwrap().1 - 2.0).abs() < 1e-9);
        assert!(!project.site_marks().is_empty());
    }

    #[test]
    fn csv_and_dxf_surveys_are_read() {
        let csv = "ponto;x;y;z\n1;0;0;10\n2;10;0;11\n3;10;10;12\n4;0;10;10,5\n";
        let pts = read_csv(csv).unwrap();
        assert_eq!(pts.len(), 4);
        assert!((pts[3].z - 10.5).abs() < 1e-12);
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nPOINT\n8\n0\n10\n0\n20\n0\n30\n5\n0\nPOINT\n10\n10\n20\n0\n30\n6\n0\nLWPOLYLINE\n38\n7\n10\n0\n20\n10\n10\n10\n20\n10\n0\nENDSEC\n0\nEOF\n";
        let pts = read_dxf(dxf).unwrap();
        assert_eq!(pts.len(), 4, "{pts:?}");
        assert!(
            pts.iter()
                .any(|p| p.z == 7.0 && (p.at.y + 10.0).abs() < 1e-9)
        );
    }

    #[test]
    fn bearings_azimuths_and_a_traverse_close() {
        assert_eq!(bearing(45.0), "N 45°00'00\" E");
        assert_eq!(bearing(135.5), "S 44°30'00\" E");
        assert_eq!(bearing(300.0), "N 60°00'00\" W");
        assert!((parse_direction("S 44°30' E").unwrap() - 135.5).abs() < 1e-9);
        assert!((parse_direction("N60-00-00W").unwrap() - 300.0).abs() < 1e-9);
        assert!((parse_direction("123°30'").unwrap() - 123.5).abs() < 1e-9);
        // A 12 × 30 m lot described side by side.
        let lot = PropertyLine::from_traverse(
            Point::new(0.0, 0.0),
            &[(90.0, 12.0), (180.0, 30.0), (270.0, 12.0), (0.0, 30.0)],
            0.0,
        )
        .unwrap();
        assert!(lot.closure_error_m < 1e-9);
        assert!((lot.area_m2() - 360.0).abs() < 1e-9);
        assert!((lot.perimeter_m() - 84.0).abs() < 1e-9);
        let sides = lot.sides(0.0);
        assert!((sides[0].azimuth_deg - 90.0).abs() < 1e-9);
        assert_eq!(sides[1].bearing, "S 0°00'00\" E");
        let open = PropertyLine::from_traverse(
            Point::new(0.0, 0.0),
            &[(90.0, 12.0), (180.0, 30.0), (270.0, 12.0), (0.0, 29.9)],
            0.0,
        )
        .unwrap();
        assert!((open.closure_error_m - 0.1).abs() < 1e-9);
    }
}
