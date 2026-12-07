//! Text layout in physical millimetres for scaled exports.

use std::fmt::Write as _;

use crate::domain::label_layout::{Area, label_spot};

use super::super::{escaped, labels::sheet_text_width};

pub(super) fn wrap(value: &str, width: f64, size: f64) -> Vec<String> {
    let mut result = Vec::new();
    for paragraph in value.split('\n') {
        if paragraph.trim().is_empty() {
            result.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let joined = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if sheet_text_width(&joined, size) <= width {
                line = joined;
                continue;
            }
            if !line.is_empty() {
                result.push(std::mem::take(&mut line));
            }
            if sheet_text_width(word, size) <= width {
                line.push_str(word);
                continue;
            }
            for character in word.chars() {
                line.push(character);
                if line.chars().count() > 1 && sheet_text_width(&line, size) > width {
                    line.pop();
                    result.push(std::mem::take(&mut line));
                    line.push(character);
                }
            }
        }
        result.push(line);
    }
    result
}

pub(super) fn fitting_size(value: &str, size: f64, width: f64) -> f64 {
    let estimated = sheet_text_width(value, size).max(0.1);
    size * (width.max(0.1) / estimated).min(1.0)
}

#[derive(Clone, Copy)]
pub(in crate::io::export) struct Style<'a> {
    pub font: &'a str,
    pub size: f64,
    pub color: &'a str,
    pub bold: bool,
}

impl Style<'_> {
    pub(super) fn write(self, svg: &mut String, at: (f64, f64), value: &str) {
        let (x, y) = at;
        let weight = if self.bold { 700 } else { 400 };
        let _ = writeln!(
            svg,
            "<text x=\"{x:.2}\" y=\"{y:.2}\" font-family=\"{}\" font-size=\"{:.2}\" font-weight=\"{weight}\" fill=\"{}\">{}</text>",
            self.font,
            self.size,
            self.color,
            escaped(value)
        );
    }

    pub(super) fn fitted(self, value: &str, width: f64) -> Self {
        Self {
            size: fitting_size(value, self.size, width),
            ..self
        }
    }
}

pub(in crate::io::export) struct PlanLabels {
    bounds: Area,
    geometry: Vec<Area>,
    occupied: Vec<Area>,
    deferred: Vec<String>,
}

impl PlanLabels {
    pub(super) fn new(bounds: Area, geometry: Vec<Area>) -> Self {
        Self {
            bounds,
            geometry,
            occupied: Vec::new(),
            deferred: Vec::new(),
        }
    }

    pub(in crate::io::export) fn occupied(&self) -> &[Area] {
        &self.occupied
    }

    pub(in crate::io::export) fn reserve(&mut self, boxes: impl IntoIterator<Item = Area>) {
        self.occupied.extend(boxes);
    }

    pub(super) fn contains(&self, point: (f64, f64)) -> bool {
        (self.bounds.min_x..=self.bounds.max_x).contains(&point.0)
            && (self.bounds.min_y..=self.bounds.max_y).contains(&point.1)
    }

    fn find_box(&self, preferred: (f64, f64), size: (f64, f64)) -> Option<Area> {
        const GAP: f64 = 0.55;
        let area = self.bounds;
        if size.0 > area.width() || size.1 > area.height() {
            return None;
        }
        let center = (
            preferred
                .0
                .clamp(area.min_x + size.0 / 2.0, area.max_x - size.0 / 2.0),
            preferred
                .1
                .clamp(area.min_y + size.1 / 2.0, area.max_y - size.1 / 2.0),
        );
        let blocked = |candidate: Area| {
            candidate.min_x < area.min_x
                || candidate.min_y < area.min_y
                || candidate.max_x > area.max_x
                || candidate.max_y > area.max_y
                || self
                    .geometry
                    .iter()
                    .chain(&self.occupied)
                    .any(|other| other.intersects(&candidate, GAP))
        };
        let initial = Area::centered(center, size);
        if !blocked(initial) {
            return Some(initial);
        }
        for distance in [2.0, 3.5, 5.0, 8.0, 13.0, 21.0] {
            for step in 0..16 {
                let angle = std::f64::consts::TAU * f64::from(step) / 16.0;
                let (sin, cos) = angle.sin_cos();
                let candidate =
                    Area::centered((center.0 + distance * cos, center.1 + distance * sin), size);
                if !blocked(candidate) {
                    return Some(candidate);
                }
            }
        }
        label_spot(area, size, &blocked).map(|point| Area::centered(point, size))
    }

    /// Keeps the original anchor and draws a leader if a text block must move.
    pub(in crate::io::export) fn write(
        &mut self,
        svg: &mut String,
        anchor: (f64, f64),
        leader_to: Option<(f64, f64)>,
        value: &str,
        style: Style<'_>,
    ) {
        if value.trim().is_empty() {
            return;
        }
        let max_width = (self.bounds.width() * 0.38).clamp(2.0, 56.0);
        for size in [style.size, (style.size * 0.84).max(1.5), 1.5] {
            let lines = wrap(value, max_width, size);
            let step = 1.23 * size;
            let width = lines
                .iter()
                .map(|line| sheet_text_width(line, size))
                .fold(0.0, f64::max);
            let height = step * lines.len() as f64;
            let preferred = (anchor.0 + width / 2.0, anchor.1 - size + height / 2.0);
            let Some(rect) = self.find_box(preferred, (width + 1.0, height + 0.6)) else {
                continue;
            };
            let moved = (rect.center().0 - preferred.0).hypot(rect.center().1 - preferred.1) > 1.3;
            if let Some(target) = leader_to {
                // A callout: an open circle on the place and a leader to a
                // short shoulder beside the first line. A place under the
                // text itself needs neither.
                let near = 0.6;
                let under_text = (rect.min_x - near..=rect.max_x + near).contains(&target.0)
                    && (rect.min_y - near..=rect.max_y + near).contains(&target.1);
                if !under_text {
                    let middle = rect.min_y + 0.3 + size * 0.65;
                    let [_, (kx, ky), (ex, ey)] = crate::domain::notes::leader_path(
                        target,
                        (rect.min_x, rect.max_x),
                        middle,
                        0.0,
                        1.2,
                    );
                    let _ = writeln!(
                        svg,
                        "<polyline points=\"{:.2},{:.2} {kx:.2},{ky:.2} {ex:.2},{ey:.2}\" fill=\"none\" stroke=\"#627489\" stroke-width=\"0.16\"/><circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"0.45\" fill=\"#ffffff\" stroke=\"#627489\" stroke-width=\"0.16\"/>",
                        target.0, target.1, target.0, target.1
                    );
                }
            } else if moved {
                let end = (
                    anchor.0.clamp(rect.min_x, rect.max_x),
                    anchor.1.clamp(rect.min_y, rect.max_y),
                );
                let _ = writeln!(
                    svg,
                    "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#627489\" stroke-width=\"0.16\"/>",
                    anchor.0, anchor.1, end.0, end.1
                );
            }
            let _ = writeln!(svg, "<g data-sheet-note=\"true\">");
            for (index, line) in lines.iter().enumerate() {
                Style { size, ..style }.write(
                    svg,
                    (
                        rect.min_x + 0.5,
                        rect.min_y + size + 0.3 + index as f64 * step,
                    ),
                    line,
                );
            }
            svg.push_str("</g>\n");
            self.occupied.push(rect);
            return;
        }
        let marker = format!("R{}", self.deferred.len() + 1);
        let size = 1.5;
        let width = sheet_text_width(&marker, size);
        if let Some(rect) = self.find_box(anchor, (width + 1.0, size + 0.6)) {
            Style {
                size,
                bold: true,
                ..style
            }
            .write(svg, (rect.min_x + 0.5, rect.max_y - 0.4), &marker);
            self.occupied.push(rect);
        }
        self.deferred.push(format!("{marker} · {value}"));
    }

    pub(in crate::io::export) fn write_centered(
        &mut self,
        svg: &mut String,
        anchor: (f64, f64),
        value: &str,
        style: Style<'_>,
    ) {
        let width = sheet_text_width(value, style.size).min(56.0);
        self.write(svg, (anchor.0 - width / 2.0, anchor.1), None, value, style);
    }

    pub(super) fn write_vertical(
        &mut self,
        svg: &mut String,
        anchor: (f64, f64),
        value: &str,
        style: Style<'_>,
    ) {
        let width = sheet_text_width(value, style.size);
        let preferred = (anchor.0 - style.size * 0.45, anchor.1);
        let Some(rect) = self.find_box(preferred, (style.size + 0.9, width + 1.0)) else {
            self.write_centered(svg, anchor, value, style);
            return;
        };
        let (x, y) = rect.center();
        if (x - preferred.0).hypot(y - preferred.1) > 1.3 {
            let _ = writeln!(
                svg,
                "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{y:.2}\" stroke=\"#627489\" stroke-width=\"0.16\"/>",
                anchor.0,
                anchor.1,
                x + style.size * 0.6
            );
        }
        let _ = writeln!(svg, "<g transform=\"rotate(-90 {x:.2} {y:.2})\">");
        style.write(svg, (x - width / 2.0, y + style.size * 0.32), value);
        svg.push_str("</g>\n");
        self.occupied.push(rect);
    }

    pub(super) fn deferred(&self) -> &[String] {
        &self.deferred
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_words_and_multiline_text_fit_in_a_narrow_cell() {
        let lines = wrap(
            "Descrição muito-longa-sem-espaços\nSegunda linha",
            12.0,
            2.0,
        );
        assert!(lines.len() > 3);
        assert!(lines.iter().all(|line| sheet_text_width(line, 2.0) <= 12.0));
        assert!(lines.join("").contains("muito-longa-sem-espaços"));
    }

    #[test]
    fn automatic_note_positions_are_inside_print_area_and_clear_of_obstacles() {
        let area = Area::from_corners((10.0, 10.0), (86.0, 72.0));
        let obstacle = Area::from_corners((45.0, 17.0), (87.0, 53.0));
        let mut labels = PlanLabels::new(area, vec![obstacle]);
        let mut svg = String::new();
        let style = Style {
            size: 2.5,
            color: "#222222",
            bold: false,
            font: "Arial",
        };
        labels.write(&mut svg, (83.5, 33.0), None, "Colocar na área livre", style);
        labels.write(&mut svg, (83.5, 33.0), None, "Segunda anotação", style);
        let boxes = labels.occupied();
        assert_eq!(boxes.len(), 2);
        assert!(
            boxes
                .iter()
                .all(|b| b.max_x <= area.max_x && !b.intersects(&obstacle, 0.4))
        );
        assert!(!boxes[0].intersects(&boxes[1], 0.4));
        assert!(svg.contains("<line"));
    }
}
