//! Line patterns (T-13): dashes, spaces, dots and text measured in paper
//! millimetres (`--- AF ---` for cold water, `--- ESG ---` for sewage),
//! and zigzag or wave lines. A pattern is written as a short spec,
//! `traço 6; espaço 1; texto AF; espaço 1`, and drawn into SVG along any
//! polyline.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// Height of a pattern's text on paper, in millimetres.
pub const TEXT_HEIGHT_MM: f64 = 1.8;
/// Width of one character of pattern text, in millimetres.
const CHAR_WIDTH_MM: f64 = TEXT_HEIGHT_MM * 0.62;
/// A dot is drawn as a dash this long.
const DOT_MM: f64 = 0.1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum PatternSegment {
    Dash { mm: f64 },
    Space { mm: f64 },
    Dot,
    Text { text: String },
}

impl PatternSegment {
    fn length(&self) -> f64 {
        match self {
            PatternSegment::Dash { mm } | PatternSegment::Space { mm } => *mm,
            PatternSegment::Dot => DOT_MM,
            PatternSegment::Text { text } => text.chars().count() as f64 * CHAR_WIDTH_MM + 0.4,
        }
    }
}

/// How the line itself runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternShape {
    #[default]
    Straight,
    Zigzag,
    Wave,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinePattern {
    pub name: String,
    #[serde(default)]
    pub segments: Vec<PatternSegment>,
    #[serde(default)]
    pub shape: PatternShape,
    /// Half the height of a zigzag or wave, and its repeat (mm on paper).
    #[serde(default = "default_amplitude")]
    pub amplitude_mm: f64,
}

fn default_amplitude() -> f64 {
    0.8
}

fn pattern(name: &str, spec: &str) -> LinePattern {
    LinePattern::parse_spec(name, spec).unwrap_or_else(|_| LinePattern::solid(name))
}

/// The patterns every project has.
pub fn builtin_patterns() -> Vec<LinePattern> {
    let mut list = vec![
        LinePattern::solid("Contínua"),
        pattern("Tracejada", "traço 2,5; espaço 1,5"),
        pattern("Traço-ponto", "traço 4; espaço 1,2; ponto; espaço 1,2"),
        pattern("Pontilhada", "ponto; espaço 1,2"),
        pattern("Oculta", "traço 1,5; espaço 0,8"),
        pattern("Eixo", "traço 6; espaço 1; traço 1; espaço 1"),
        pattern("Projeção", "traço 3; espaço 1,5"),
        pattern("Água fria", "traço 6; espaço 1; texto AF; espaço 1"),
        pattern("Água quente", "traço 6; espaço 1; texto AQ; espaço 1"),
        pattern("Esgoto", "traço 6; espaço 1; texto ESG; espaço 1"),
        pattern("Águas pluviais", "traço 6; espaço 1; texto AP; espaço 1"),
        pattern("Gás", "traço 6; espaço 1; texto GÁS; espaço 1"),
        pattern("Elétrica", "traço 6; espaço 1; texto EL; espaço 1"),
    ];
    let mut zigzag = LinePattern::solid("Zigue-zague");
    zigzag.shape = PatternShape::Zigzag;
    let mut wave = LinePattern::solid("Ondas");
    wave.shape = PatternShape::Wave;
    list.extend([zigzag, wave]);
    list
}

fn number(text: &str) -> Result<f64, String> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0 && *value <= 100.0)
        .ok_or(format!(
            "Medida inválida no padrão: \"{}\" (use mm, ex.: 2,5).",
            text.trim()
        ))
}

impl LinePattern {
    pub fn solid(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            segments: Vec::new(),
            shape: PatternShape::Straight,
            amplitude_mm: default_amplitude(),
        }
    }

    /// Reads `traço 6; espaço 1; ponto; texto AF` (also `dash`, `space`,
    /// `dot`, `text`, and `zigue-zague` / `ondas` for the line's shape).
    pub fn parse_spec(name: &str, spec: &str) -> Result<Self, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err("Dê ao padrão um nome de 1 a 40 letras.".to_owned());
        }
        let mut out = Self::solid(name);
        for part in spec
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            let lower = part.to_lowercase();
            let (word, rest) = lower.split_once(' ').unwrap_or((lower.as_str(), ""));
            let original_rest = part.split_once(' ').map(|(_, rest)| rest).unwrap_or("");
            match word {
                "traço" | "traco" | "dash" => out
                    .segments
                    .push(PatternSegment::Dash { mm: number(rest)? }),
                "espaço" | "espaco" | "space" => out
                    .segments
                    .push(PatternSegment::Space { mm: number(rest)? }),
                "ponto" | "dot" => out.segments.push(PatternSegment::Dot),
                "texto" | "text" => {
                    let text = original_rest.trim();
                    if text.is_empty() || text.chars().count() > 8 {
                        return Err("O texto do padrão deve ter de 1 a 8 letras.".to_owned());
                    }
                    out.segments.push(PatternSegment::Text {
                        text: text.to_owned(),
                    });
                }
                "zigue-zague" | "zigzag" => {
                    out.shape = PatternShape::Zigzag;
                    if !rest.trim().is_empty() {
                        out.amplitude_mm = number(rest)?;
                    }
                }
                "ondas" | "onda" | "wave" => {
                    out.shape = PatternShape::Wave;
                    if !rest.trim().is_empty() {
                        out.amplitude_mm = number(rest)?;
                    }
                }
                "contínua" | "continua" | "solid" => {}
                _ => {
                    return Err(format!(
                        "Parte do padrão não reconhecida: \"{part}\". Use traço, espaço, ponto, texto, zigue-zague ou ondas."
                    ));
                }
            }
        }
        if out.segments.len() > 16 {
            return Err("Um padrão tem no máximo 16 partes.".to_owned());
        }
        let draws = out
            .segments
            .iter()
            .any(|segment| !matches!(segment, PatternSegment::Space { .. }));
        if !out.segments.is_empty() && !draws {
            return Err("Um padrão só de espaços não desenha nada.".to_owned());
        }
        Ok(out)
    }

    /// The spec the pattern can be read back from.
    pub fn spec(&self) -> String {
        let mut parts: Vec<String> = self
            .segments
            .iter()
            .map(|segment| match segment {
                PatternSegment::Dash { mm } => format!("traço {}", decimal(*mm)),
                PatternSegment::Space { mm } => format!("espaço {}", decimal(*mm)),
                PatternSegment::Dot => "ponto".to_owned(),
                PatternSegment::Text { text } => format!("texto {text}"),
            })
            .collect();
        match self.shape {
            PatternShape::Straight => {}
            PatternShape::Zigzag => {
                parts.push(format!("zigue-zague {}", decimal(self.amplitude_mm)))
            }
            PatternShape::Wave => parts.push(format!("ondas {}", decimal(self.amplitude_mm))),
        }
        if parts.is_empty() {
            "contínua".to_owned()
        } else {
            parts.join("; ")
        }
    }

    /// One repeat of the pattern on paper, in millimetres.
    pub fn period_mm(&self) -> f64 {
        self.segments.iter().map(PatternSegment::length).sum()
    }

    pub fn has_text(&self) -> bool {
        self.segments
            .iter()
            .any(|segment| matches!(segment, PatternSegment::Text { .. }))
    }

    /// The SVG `stroke-dasharray` of a straight pattern without text
    /// (texts leave a gap); `None` for a continuous line.
    pub fn dasharray(&self) -> Option<String> {
        if self.segments.is_empty() {
            return None;
        }
        let mut values: Vec<f64> = Vec::new();
        for segment in &self.segments {
            let (length, drawn) = match segment {
                PatternSegment::Dash { mm } => (*mm, true),
                PatternSegment::Dot => (DOT_MM, true),
                PatternSegment::Space { mm } => (*mm, false),
                PatternSegment::Text { .. } => (segment.length(), false),
            };
            // SVG alternates dash and gap: merge runs of the same kind.
            let expects_dash = values.len().is_multiple_of(2);
            if drawn == expects_dash {
                values.push(length);
            } else if let Some(last) = values.last_mut() {
                *last += length;
            } else {
                // Starts with a gap: an empty dash first.
                values.extend([0.0, length]);
            }
        }
        if !values.len().is_multiple_of(2) {
            values.push(0.0);
        }
        Some(
            values
                .iter()
                .map(|value| format!("{value:.2}"))
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    /// The pattern drawn along `points` (paper millimetres) as SVG.
    pub fn svg_along(
        &self,
        points: &[(f64, f64)],
        width_mm: f64,
        color: &str,
        font_family: &str,
    ) -> String {
        let mut svg = String::new();
        if points.len() < 2 {
            return svg;
        }
        let path = Path::new(points);
        let line = match self.shape {
            PatternShape::Straight => points.to_vec(),
            PatternShape::Zigzag | PatternShape::Wave => path.wiggle(self.shape, self.amplitude_mm),
        };
        if !self.has_text() || self.shape != PatternShape::Straight {
            let dash = self
                .dasharray()
                .filter(|_| self.shape == PatternShape::Straight)
                .map(|dash| format!(" stroke-dasharray=\"{dash}\""))
                .unwrap_or_default();
            let _ = writeln!(
                svg,
                "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{width_mm:.2}\" stroke-linejoin=\"round\"{dash}/>",
                polyline_points(&line)
            );
            return svg;
        }
        // Dashes as pieces of the path, texts upright along it.
        let period = self.period_mm().max(0.5);
        let total = path.length();
        let mut at = 0.0;
        'outer: while at < total {
            for segment in &self.segments {
                let length = segment.length();
                let end = (at + length).min(total);
                match segment {
                    PatternSegment::Dash { .. } | PatternSegment::Dot => {
                        let piece = path.slice(at, end);
                        if piece.len() >= 2 {
                            let _ = writeln!(
                                svg,
                                "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{width_mm:.2}\" stroke-linecap=\"round\"/>",
                                polyline_points(&piece)
                            );
                        }
                    }
                    PatternSegment::Text { text } if at + length <= total => {
                        let ((x, y), angle) = path.at(at + length * 0.5);
                        let upright = if angle > 90.0 || angle < -90.0 {
                            angle + 180.0
                        } else {
                            angle
                        };
                        let _ = writeln!(
                            svg,
                            "<text transform=\"translate({x:.2} {y:.2}) rotate({upright:.2})\" font-family=\"{font_family}\" font-size=\"{TEXT_HEIGHT_MM:.2}\" fill=\"{color}\" text-anchor=\"middle\" dominant-baseline=\"central\">{}</text>",
                            escape(text)
                        );
                    }
                    _ => {}
                }
                at += length;
                if at >= total {
                    break 'outer;
                }
            }
            if period <= 0.0 {
                break;
            }
        }
        svg
    }
}

fn decimal(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    text.replace('.', ",")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn polyline_points(points: &[(f64, f64)]) -> String {
    points
        .iter()
        .map(|(x, y)| format!("{x:.2},{y:.2}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A polyline measured along its length.
struct Path {
    points: Vec<(f64, f64)>,
    /// Distance from the start to each point.
    stations: Vec<f64>,
}

impl Path {
    fn new(points: &[(f64, f64)]) -> Self {
        let mut stations = vec![0.0];
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let last = stations.last().copied().unwrap_or(0.0);
            stations.push(last + ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt());
        }
        Self {
            points: points.to_vec(),
            stations,
        }
    }

    fn length(&self) -> f64 {
        self.stations.last().copied().unwrap_or(0.0)
    }

    /// The point at distance `d` and the direction there, in degrees.
    fn at(&self, d: f64) -> ((f64, f64), f64) {
        let d = d.clamp(0.0, self.length());
        let index = self
            .stations
            .windows(2)
            .position(|pair| d <= pair[1])
            .unwrap_or(self.points.len().saturating_sub(2));
        let (a, b) = (
            self.points[index],
            self.points[(index + 1).min(self.points.len() - 1)],
        );
        let span = (self.stations[(index + 1).min(self.stations.len() - 1)] - self.stations[index])
            .max(1e-9);
        let t = ((d - self.stations[index]) / span).clamp(0.0, 1.0);
        let angle = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
        ((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), angle)
    }

    /// The part of the path between distances `from` and `to`.
    fn slice(&self, from: f64, to: f64) -> Vec<(f64, f64)> {
        if to <= from {
            let (point, _) = self.at(from);
            return vec![point, point];
        }
        let mut out = vec![self.at(from).0];
        for (point, station) in self.points.iter().zip(&self.stations) {
            if *station > from && *station < to {
                out.push(*point);
            }
        }
        out.push(self.at(to).0);
        out
    }

    /// A zigzag or wave following the path, `amplitude` either side.
    fn wiggle(&self, shape: PatternShape, amplitude: f64) -> Vec<(f64, f64)> {
        let amplitude = amplitude.clamp(0.1, 10.0);
        let step = amplitude
            * if shape == PatternShape::Wave {
                0.5
            } else {
                1.0
            };
        let total = self.length();
        let count = ((total / step).ceil() as usize).clamp(1, 20_000);
        (0..=count)
            .map(|i| {
                let d = total * i as f64 / count as f64;
                let ((x, y), angle) = self.at(d);
                let side = match shape {
                    PatternShape::Wave => (d / (amplitude * 2.0) * std::f64::consts::TAU).sin(),
                    _ => {
                        if i == 0 || i == count {
                            0.0
                        } else if i % 2 == 0 {
                            -1.0
                        } else {
                            1.0
                        }
                    }
                };
                let normal = (angle + 90.0).to_radians();
                (
                    x + normal.cos() * amplitude * side,
                    y + normal.sin() * amplitude * side,
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_read_their_spec_and_draw_dashes_and_upright_text() {
        let cold = builtin_patterns()
            .into_iter()
            .find(|pattern| pattern.name == "Água fria")
            .unwrap();
        assert!(cold.has_text());
        assert_eq!(cold.spec(), "traço 6; espaço 1; texto AF; espaço 1");
        let again = LinePattern::parse_spec("Água fria", &cold.spec()).unwrap();
        assert_eq!(again, cold);

        // Along a 40 mm line drawn right to left the text stays upright.
        let svg = cold.svg_along(&[(40.0, 0.0), (0.0, 0.0)], 0.25, "#1d2836", "Arial");
        assert!(svg.matches(">AF</text>").count() >= 3, "{svg}");
        assert!(svg.contains("rotate(0.00)") || svg.contains("rotate(360.00)"));
        assert!(svg.contains("<polyline"));

        let dashed = LinePattern::parse_spec("Tracejada", "traço 2,5; espaço 1,5").unwrap();
        assert_eq!(dashed.dasharray().as_deref(), Some("2.50 1.50"));
        let axis = LinePattern::parse_spec("Eixo", "espaço 1; traço 6; ponto").unwrap();
        assert_eq!(axis.dasharray().as_deref(), Some("0.00 1.00 6.10 0.00"));
        assert_eq!(LinePattern::solid("Contínua").dasharray(), None);

        let zigzag = LinePattern::parse_spec("Isolamento", "zigue-zague 1,2").unwrap();
        assert_eq!(zigzag.shape, PatternShape::Zigzag);
        let drawn = zigzag.svg_along(&[(0.0, 0.0), (10.0, 0.0)], 0.18, "#000", "Arial");
        assert!(
            drawn.contains("-1.20") || drawn.contains(",1.20"),
            "{drawn}"
        );

        assert!(LinePattern::parse_spec("X", "traço abc").is_err());
        assert!(LinePattern::parse_spec("X", "espaço 2").is_err());
        assert!(LinePattern::parse_spec("", "traço 2").is_err());
        assert!(LinePattern::parse_spec("X", "vírgula 2").is_err());
    }
}
