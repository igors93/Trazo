//! AutoCAD / Revit `.pat` hatch patterns (T-19): read, write, draw clipped
//! inside any polygon, and make one from lines drawn on the plan (Pattern
//! Maker).
//!
//! A pattern is a list of line families, one per line of the file:
//! `angle, x-origin, y-origin, delta-x, delta-y [, dash, gap, ...]`. Lines of
//! a family run at `angle` through the origin and repeat every `delta-y`
//! across them, each shifted `delta-x` along; dashes are positive, gaps
//! negative, dots zero. Numbers are millimetres (the metric `acadiso.pat`):
//! a model pattern draws them at that size in the building, a drafting
//! pattern at that size on paper.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::geometry::{EPSILON, Point};

/// Most segments one hatch draws, to keep huge areas cheap.
const MAX_SEGMENTS: usize = 20_000;
/// Most lines of one family across a polygon.
const MAX_LINES: i64 = 2_000;
/// The scale drafting patterns are drawn for (1:50).
pub const DRAFTING_SCALE: f64 = 50.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatKind {
    /// Sizes on paper (mm): the hatch keeps its look at any scale.
    #[default]
    Drafting,
    /// Sizes in the building (mm): tiles, blocks, planks.
    Model,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatFamily {
    pub angle_deg: f64,
    pub origin: [f64; 2],
    pub delta: [f64; 2],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dashes: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatPattern {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub kind: PatKind,
    pub families: Vec<PatFamily>,
}

fn number(text: &str, line: usize) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or(format!(
            "Linha {line}: número inválido \"{}\".",
            text.trim()
        ))
}

/// Reads every pattern of a `.pat` file.
pub fn parse_pat(text: &str) -> Result<Vec<PatPattern>, String> {
    let mut patterns: Vec<PatPattern> = Vec::new();
    let mut kind = PatKind::Drafting;
    for (index, raw) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix(';') {
            let lower = comment.to_lowercase();
            if lower.contains("%type=model") {
                kind = PatKind::Model;
            } else if lower.contains("%type=drafting") {
                kind = PatKind::Drafting;
            }
            if let Some(last) = patterns.last_mut()
                && last.families.is_empty()
                && lower.contains("%type=")
            {
                last.kind = kind;
            }
            continue;
        }
        if let Some(header) = line.strip_prefix('*') {
            let (name, description) = header.split_once(',').unwrap_or((header, ""));
            let name = name.trim();
            if name.is_empty() {
                return Err(format!("Linha {line_number}: padrão sem nome."));
            }
            patterns.push(PatPattern {
                name: name.to_owned(),
                description: description.trim().to_owned(),
                kind,
                families: Vec::new(),
            });
            continue;
        }
        let Some(pattern) = patterns.last_mut() else {
            return Err(format!("Linha {line_number}: linha antes de um *NOME."));
        };
        let values: Vec<f64> = line
            .split(',')
            .map(|part| number(part, line_number))
            .collect::<Result<_, _>>()?;
        if values.len() < 5 {
            return Err(format!(
                "Linha {line_number}: uma família pede ângulo, origem x, y e deslocamento x, y."
            ));
        }
        if values.len() > 5 + 32 {
            return Err(format!("Linha {line_number}: traços demais."));
        }
        pattern.families.push(PatFamily {
            angle_deg: values[0],
            origin: [values[1], values[2]],
            delta: [values[3], values[4]],
            dashes: values[5..].to_vec(),
        });
    }
    patterns.retain(|pattern| !pattern.families.is_empty());
    if patterns.is_empty() {
        return Err("Nenhum padrão encontrado no arquivo .pat.".to_owned());
    }
    for pattern in &patterns {
        for family in &pattern.families {
            if family.delta[1].abs() < 1e-6 {
                return Err(format!(
                    "O padrão {} tem uma família sem espaçamento entre linhas.",
                    pattern.name
                ));
            }
        }
    }
    Ok(patterns)
}

fn trim_number(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

/// Writes patterns as a `.pat` file.
pub fn write_pat(patterns: &[PatPattern]) -> String {
    let mut out = String::new();
    for pattern in patterns {
        let _ = writeln!(
            out,
            "*{}, {}",
            pattern.name.replace(',', " "),
            pattern.description.replace(',', " ")
        );
        let _ = writeln!(
            out,
            ";%TYPE={}",
            match pattern.kind {
                PatKind::Drafting => "DRAFTING",
                PatKind::Model => "MODEL",
            }
        );
        for family in &pattern.families {
            let mut fields = vec![
                trim_number(family.angle_deg),
                trim_number(family.origin[0]),
                trim_number(family.origin[1]),
                trim_number(family.delta[0]),
                trim_number(family.delta[1]),
            ];
            fields.extend(family.dashes.iter().map(|d| trim_number(*d)));
            let _ = writeln!(out, "{}", fields.join(", "));
        }
    }
    out
}

/// The pattern's millimetres as metres in the building.
pub fn unit_metres(kind: PatKind, scale: f64) -> f64 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    match kind {
        PatKind::Model => 0.001 * scale,
        PatKind::Drafting => 0.001 * DRAFTING_SCALE * scale,
    }
}

/// The hatch of `pattern` inside `poly` (plan metres), turned by
/// `angle_deg` and sized by `unit` metres per pattern unit.
pub fn pat_segments(
    poly: &[Point],
    pattern: &PatPattern,
    unit: f64,
    angle_deg: f64,
) -> Vec<(Point, Point)> {
    let mut out = Vec::new();
    if poly.len() < 3 || !unit.is_finite() || unit <= 0.0 {
        return out;
    }
    // Patterns count Y upwards and the plan downwards: work flipped.
    let flip = |p: Point| Point::new(p.x, -p.y);
    let flipped: Vec<Point> = poly.iter().map(|p| flip(*p)).collect();
    for family in &pattern.families {
        family_segments(&flipped, family, unit, angle_deg, &mut out);
        if out.len() >= MAX_SEGMENTS {
            out.truncate(MAX_SEGMENTS);
            break;
        }
    }
    out.into_iter().map(|(a, b)| (flip(a), flip(b))).collect()
}

fn family_segments(
    poly: &[Point],
    family: &PatFamily,
    unit: f64,
    turn_deg: f64,
    out: &mut Vec<(Point, Point)>,
) {
    let theta = (family.angle_deg + turn_deg).to_radians();
    let (sin, cos) = theta.sin_cos();
    let origin = {
        let (ts, tc) = turn_deg.to_radians().sin_cos();
        let (x, y) = (family.origin[0] * unit, family.origin[1] * unit);
        Point::new(x * tc - y * ts, x * ts + y * tc)
    };
    let dx = family.delta[0] * unit;
    let dy = family.delta[1] * unit;
    if dy.abs() < EPSILON {
        return;
    }
    // Into the family's frame: lines are horizontal there.
    let local = |p: Point| {
        let d = p.minus(origin);
        Point::new(d.x * cos + d.y * sin, -d.x * sin + d.y * cos)
    };
    let world =
        |x: f64, y: f64| Point::new(origin.x + x * cos - y * sin, origin.y + x * sin + y * cos);
    let rotated: Vec<Point> = poly.iter().map(|p| local(*p)).collect();
    let (min_y, max_y) = rotated
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.y), hi.max(p.y))
        });
    let k0 = (min_y / dy).min(max_y / dy).floor() as i64;
    let k1 = (min_y / dy).max(max_y / dy).ceil() as i64;
    if k1 - k0 > MAX_LINES {
        return;
    }
    let dashes: Vec<f64> = family.dashes.iter().map(|d| d * unit).collect();
    let period: f64 = dashes.iter().map(|d| d.abs()).sum();
    let n = rotated.len();
    for k in k0..=k1 {
        let y = k as f64 * dy;
        let mut xs = Vec::new();
        for i in 0..n {
            let a = rotated[i];
            let b = rotated[(i + 1) % n];
            if (a.y <= y && b.y > y) || (b.y <= y && a.y > y) {
                let t = (y - a.y) / (b.y - a.y);
                xs.push(a.x + t * (b.x - a.x));
            }
        }
        xs.sort_by(f64::total_cmp);
        let shift = k as f64 * dx;
        for span in xs.as_chunks::<2>().0 {
            let (x0, x1) = (span[0], span[1]);
            if x1 - x0 <= 1e-6 {
                continue;
            }
            if dashes.is_empty() || period <= EPSILON {
                out.push((world(x0, y), world(x1, y)));
                continue;
            }
            // Dashes from the line's phase, clipped to the span.
            let first = ((x0 - shift) / period).floor() as i64;
            let last = ((x1 - shift) / period).ceil() as i64;
            if last - first > 4_000 {
                continue;
            }
            for m in first..=last {
                let mut at = shift + m as f64 * period;
                for dash in &dashes {
                    let length = dash.abs();
                    if *dash >= 0.0 {
                        let (a, b) = (at.max(x0), (at + length).min(x1));
                        if *dash == 0.0 && at >= x0 && at <= x1 {
                            let dot = unit.max(0.002);
                            out.push((world(at, y), world(at + dot, y)));
                        } else if b > a {
                            out.push((world(a, y), world(b, y)));
                        }
                    }
                    at += length;
                }
                if out.len() >= MAX_SEGMENTS {
                    return;
                }
            }
        }
    }
}

/// Pattern Maker: lines drawn inside a tile from `low` to `high` (plan
/// metres) become a model pattern repeating that tile. Horizontal,
/// vertical and 45° lines on a square tile repeat exactly.
pub fn pattern_from_lines(
    name: &str,
    lines: &[(Point, Point)],
    low: Point,
    high: Point,
) -> Result<PatPattern, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Dê um nome ao padrão.".to_owned());
    }
    let width = (high.x - low.x).abs();
    let height = (high.y - low.y).abs();
    if width < 0.01 || height < 0.01 {
        return Err("O quadro do padrão precisa de largura e altura.".to_owned());
    }
    let mm = |metres: f64| metres * 1000.0;
    let mut families = Vec::new();
    for (a, b) in lines {
        let length = a.distance(*b);
        if length < 1e-4 {
            continue;
        }
        // The plan's Y grows downwards; patterns count angles upwards.
        let (sx, sy) = (a.x - low.x, high.y - a.y);
        let (ex, ey) = (b.x - low.x, high.y - b.y);
        let angle = (ey - sy).atan2(ex - sx).to_degrees().rem_euclid(360.0);
        let theta = angle.to_radians();
        let (sin, cos) = theta.sin_cos();
        // Lattice step across the lines and the matching step along them.
        let horizontal = sin.abs() < 1e-6;
        let vertical = cos.abs() < 1e-6;
        let (along_period, offset_x, offset_y) = if horizontal {
            (width, 0.0, height)
        } else if vertical {
            (height, 0.0, width)
        } else {
            // A diagonal repeats every tile corner to corner.
            let step = (width * width + height * height).sqrt();
            let across = (width * height) / step;
            (step, width * cos + height * sin - step, across)
        };
        let dash = length.min(along_period);
        let gap = (along_period - dash).max(0.0);
        families.push(PatFamily {
            angle_deg: (angle * 1e6).round() / 1e6,
            origin: [mm(sx), mm(sy)],
            delta: [mm(offset_x), mm(offset_y)],
            dashes: if gap > 1e-6 {
                vec![mm(dash), -mm(gap)]
            } else {
                Vec::new()
            },
        });
    }
    if families.is_empty() {
        return Err("Selecione linhas desenhadas dentro do quadro do padrão.".to_owned());
    }
    Ok(PatPattern {
        name: name.to_owned(),
        description: "Feito no Trazo (Pattern Maker)".to_owned(),
        kind: PatKind::Model,
        families,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSI31: &str = "*ANSI31, ANSI Iron, Brick, Stone masonry\n;%TYPE=DRAFTING\n45, 0,0, 0,3.175\n*BRICK, Brick or masonry-type surface\n;%TYPE=MODEL\n0, 0,0, 0,100\n90, 0,0, 100,100, 100,-100\n";

    fn square(side: f64) -> Vec<Point> {
        vec![
            Point::new(0.0, 0.0),
            Point::new(side, 0.0),
            Point::new(side, side),
            Point::new(0.0, side),
        ]
    }

    #[test]
    fn pat_files_read_write_and_round_trip() {
        let patterns = parse_pat(ANSI31).unwrap();
        assert_eq!(patterns.len(), 2);
        assert_eq!(patterns[0].name, "ANSI31");
        assert_eq!(patterns[0].kind, PatKind::Drafting);
        assert_eq!(patterns[1].kind, PatKind::Model);
        assert_eq!(patterns[1].families[1].dashes, vec![100.0, -100.0]);
        let again = parse_pat(&write_pat(&patterns)).unwrap();
        assert_eq!(again, patterns);
        assert!(parse_pat("45, 0,0, 0,3").is_err());
        assert!(parse_pat("*X\n45, 0,0, 0,0\n").is_err());
        assert!(parse_pat("*X\n45, a,0, 0,3\n").is_err());
    }

    #[test]
    fn hatches_are_clipped_inside_and_dashes_leave_gaps() {
        let patterns = parse_pat(ANSI31).unwrap();
        let room = square(2.0);
        // Model brick: 100 mm courses on a 2 m square → 19 inner courses.
        let brick = pat_segments(&room, &patterns[1], unit_metres(PatKind::Model, 1.0), 0.0);
        assert!(!brick.is_empty());
        for (a, b) in &brick {
            for p in [a, b] {
                assert!(p.x >= -1e-9 && p.x <= 2.0 + 1e-9 && p.y >= -1e-9 && p.y <= 2.0 + 1e-9);
            }
        }
        let vertical: Vec<_> = brick
            .iter()
            .filter(|(a, b)| (a.x - b.x).abs() < 1e-9)
            .collect();
        assert!(vertical.iter().all(|(a, b)| a.distance(*b) <= 0.1 + 1e-9));
        // Drafting ANSI31 at 1:50: 3,175 mm on paper → 0,159 m apart.
        let ansi = pat_segments(
            &room,
            &patterns[0],
            unit_metres(PatKind::Drafting, 1.0),
            0.0,
        );
        assert!(ansi.len() > 10 && ansi.len() < 40, "{}", ansi.len());
    }

    #[test]
    fn the_pattern_maker_repeats_a_tile() {
        // A 30 cm tile with a horizontal and a vertical joint: a grid.
        let low = Point::new(0.0, 0.0);
        let high = Point::new(0.3, 0.3);
        let pattern = pattern_from_lines(
            "Piso 30",
            &[
                (Point::new(0.0, 0.3), Point::new(0.3, 0.3)),
                (Point::new(0.0, 0.0), Point::new(0.0, 0.3)),
            ],
            low,
            high,
        )
        .unwrap();
        assert_eq!(pattern.families.len(), 2);
        assert_eq!(pattern.families[0].delta, [0.0, 300.0]);
        let segments = pat_segments(
            &square(1.2),
            &pattern,
            unit_metres(PatKind::Model, 1.0),
            0.0,
        );
        let horizontal = segments
            .iter()
            .filter(|(a, b)| (a.y - b.y).abs() < 1e-9)
            .count();
        assert!(horizontal >= 3, "{horizontal}");
        assert!(pattern_from_lines("", &[], low, high).is_err());
        assert!(pattern_from_lines("X", &[], low, high).is_err());
        let text = write_pat(&[pattern]);
        assert!(text.starts_with("*Piso 30,"));
    }
}
