use std::fmt::Write as _;

use crate::domain::{
    annotations::{frame_of, frame_types},
    geometry::{Point, format_meters},
    label_layout::{Area, label_spot},
    model::Project,
};

use super::escaped;

#[derive(Clone, Copy)]
pub(super) struct LabelBox {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl LabelBox {
    fn centered(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x: x - width / 2.0,
            y: y - height / 2.0,
            width,
            height,
        }
    }

    fn area(self) -> Area {
        Area::from_corners(
            (self.x, self.y),
            (self.x + self.width, self.y + self.height),
        )
    }

    fn from_area(area: Area) -> Self {
        Self {
            x: area.min_x,
            y: area.min_y,
            width: area.width(),
            height: area.height(),
        }
    }

    fn intersects(self, other: Self, gap: f64) -> bool {
        self.x < other.x + other.width + gap
            && self.x + self.width + gap > other.x
            && self.y < other.y + other.height + gap
            && self.y + self.height + gap > other.y
    }
}

fn estimated_text_width(value: &str, font_size: f64) -> f64 {
    value
        .chars()
        .map(|ch| {
            let ratio = if ch.is_whitespace() {
                0.36
            } else if ch.is_uppercase() {
                0.78
            } else if ch.is_ascii_digit() {
                0.66
            } else if ch.is_ascii_punctuation() {
                0.48
            } else {
                0.68
            };
            ratio * font_size
        })
        .sum::<f64>()
        + 2.0
}

/// Conservative advance for the Arial/sans-serif text on physical sheets.
/// Millimetre padding for a particular label is added by its caller.
pub(super) fn sheet_text_width(value: &str, font_size: f64) -> f64 {
    let width: f64 = value
        .chars()
        .map(|ch| match ch {
            ' ' | '\t' => 0.34,
            'i' | 'l' | 'I' | 'j' | '!' | '\'' | '|' | ':' | ';' | '.' | ',' => 0.37,
            'w' | 'm' | 'W' | 'M' | '@' | '%' | '—' => 1.04,
            '0'..='9' => 0.61,
            'a'..='z' => 0.66,
            'A'..='Z' => 0.82,
            _ if ch.is_ascii() => 0.72,
            _ => 1.12,
        })
        .sum();
    width * font_size
}

fn wrap_sheet_label(value: &str, width: f64, font: f64) -> Option<Vec<String>> {
    let mut lines = vec![String::new()];
    for word in value.split_whitespace() {
        let word_width = sheet_text_width(word, font);
        if word_width > width {
            return None;
        }
        let current = lines.last_mut()?;
        if current.is_empty() {
            current.push_str(word);
        } else if sheet_text_width(current, font) + word_width + font * 0.34 <= width {
            current.push(' ');
            current.push_str(word);
        } else if lines.len() < 3 {
            lines.push(word.to_owned());
        } else {
            return None;
        }
    }
    lines.first().filter(|line| !line.is_empty())?;
    Some(lines)
}

struct SheetRoomLabel {
    space: Area,
    name: Vec<String>,
    font: f64,
    details: Vec<(String, &'static str)>,
}

fn place_sheet_room_label(
    name: &str,
    inner: Area,
    details: &[(String, &'static str)],
    obstacles: &[Area],
) -> Option<SheetRoomLabel> {
    const PAD_X: f64 = 0.6;
    const PAD_Y: f64 = 0.4;
    const FONTS: [f64; 4] = [2.75, 2.45, 2.15, 1.85];
    let inner_width = inner.width() - 2.0 * PAD_X;
    let local: Vec<_> = obstacles
        .iter()
        .filter(|area| inner.intersects(area, 0.6))
        .collect();
    let blocked = |box_at: Area| local.iter().any(|area| box_at.intersects(area, 0.55));
    for font in FONTS {
        let full_width = sheet_text_width(name, font);
        for wrap_width in [inner_width, inner_width.min(full_width * 0.65)] {
            let Some(lines) = wrap_sheet_label(name, wrap_width, font) else {
                continue;
            };
            let name_w = lines.iter().fold(0.0_f64, |width, line| {
                width.max(sheet_text_width(line, font))
            });
            for detail_count in (0..=details.len()).rev() {
                let show = &details[..detail_count];
                let detail_width = show.iter().fold(0.0_f64, |width, (line, _)| {
                    width.max(sheet_text_width(line, font * 0.78))
                });
                let width = name_w.max(detail_width) + 2.0 * PAD_X;
                let height = font * (lines.len() as f64 * 1.22 + show.len() as f64) + 2.0 * PAD_Y;
                if width > inner.width() || height > inner.height() {
                    continue;
                }
                if let Some(center) = label_spot(inner, (width, height), &blocked) {
                    return Some(SheetRoomLabel {
                        space: Area::centered(center, (width, height)),
                        name: lines,
                        font,
                        details: show.to_vec(),
                    });
                }
            }
        }
    }
    None
}

#[derive(Default)]
pub(super) struct SheetRoomLabels {
    pub(super) occupied: Vec<Area>,
    pub(super) unplaced: Vec<((f64, f64), String)>,
}

/// Write room labels without crossing walls, door swings, furniture or an
/// earlier label. The existing room schedule retains full names and areas
/// for rooms that have no free space at a legible size.
pub(super) fn write_sheet_room_labels(
    svg: &mut String,
    project: &Project,
    obstacle_source: &Project,
    point: &impl Fn(Point) -> (f64, f64),
    paper: Area,
    mm_per_m: f64,
    reserved: &[Area],
) -> SheetRoomLabels {
    let mut occupied: Vec<Area> = obstacle_source
        .label_obstacles()
        .into_iter()
        .map(|(low, high)| Area::from_corners(point(low), point(high)))
        .collect();
    occupied.extend_from_slice(reserved);
    let mut labels = SheetRoomLabels::default();
    let daylight = project
        .comfort
        .daylight
        .show_ratios_on_plan
        .then(|| crate::domain::comfort::daylight::daylight_ventilation_report(project));
    let has_schedule = project.schedules.include_on_sheet && project.schedules.show_rooms_schedule;
    for room in &project.rooms {
        let Some((anchor, width, height)) = project.room_label_anchor(room) else {
            continue;
        };
        let half = Point::new(width / 2.0, height / 2.0);
        let room_box =
            Area::from_corners(point(anchor.minus(half)), point(anchor.translated(half)));
        if !room_box.intersects(&paper, 0.0) {
            continue;
        }
        let thickness = project
            .walls
            .iter()
            .filter(|wall| room.wall_ids.contains(&wall.id))
            .map(|wall| wall.thickness())
            .fold(project.masonry.thickness(), f64::max);
        let wall_clearance = (thickness * mm_per_m * 0.5 + 0.3).max(0.6);
        let inner = Area {
            min_x: (room_box.min_x + wall_clearance).max(paper.min_x),
            min_y: (room_box.min_y + wall_clearance).max(paper.min_y),
            max_x: (room_box.max_x - wall_clearance).min(paper.max_x),
            max_y: (room_box.max_y - wall_clearance).min(paper.max_y),
        };
        let mut details = Vec::new();
        if let Some(row) = daylight
            .as_ref()
            .and_then(|report| report.rooms.iter().find(|r| r.room_id == room.id))
        {
            let color = match row.overall {
                crate::domain::verdict::Light::Green => "#1b5e20",
                crate::domain::verdict::Light::Yellow => "#b45309",
                crate::domain::verdict::Light::Red => "#b71c1c",
            };
            details.push((row.plan_badge_text(), color));
        }
        if !has_schedule && let Some(area) = project.room_area(room) {
            details.push((format!("{area:.2} m²").replace('.', ","), "#3b4e63"));
        }
        let name = room.display_name();
        let Some(label) = place_sheet_room_label(name, inner, &details, &occupied) else {
            if !has_schedule {
                let anchor = point(anchor);
                let anchor = (
                    anchor.0.clamp(paper.min_x, paper.max_x),
                    anchor.1.clamp(paper.min_y, paper.max_y),
                );
                labels.unplaced.push((anchor, name.to_owned()));
            }
            continue;
        };
        let x = label.space.center().0;
        let mut y = label.space.min_y + 0.4 + label.font;
        let Area {
            min_x,
            min_y,
            max_x,
            max_y,
        } = label.space;
        let _ = writeln!(
            svg,
            "<g data-room-label=\"{}\" data-label-bounds=\"{min_x:.2},{min_y:.2},{max_x:.2},{max_y:.2}\" font-family=\"Arial, sans-serif\" text-anchor=\"middle\">",
            room.id
        );
        for line in &label.name {
            let _ = writeln!(
                svg,
                "<text x=\"{x:.2}\" y=\"{y:.2}\" font-size=\"{:.2}\" font-weight=\"700\" fill=\"#1d2836\">{}</text>",
                label.font,
                escaped(line)
            );
            y += label.font * 1.22;
        }
        for (line, color) in &label.details {
            let _ = writeln!(
                svg,
                "<text x=\"{x:.2}\" y=\"{y:.2}\" font-size=\"{:.2}\" fill=\"{color}\">{}</text>",
                label.font * 0.78,
                escaped(line)
            );
            y += label.font;
        }
        svg.push_str("</g>\n");
        occupied.push(label.space);
        labels.occupied.push(label.space);
    }
    labels
}

pub(super) fn fit_export_text(
    value: &str,
    max_width: f64,
    preferred: u32,
    minimum: u32,
    truncate: bool,
) -> Option<(String, f64)> {
    for size in (minimum..=preferred).rev() {
        if estimated_text_width(value, size as f64) <= max_width {
            return Some((value.to_owned(), size as f64));
        }
    }
    if !truncate {
        return None;
    }
    let chars: Vec<char> = value.chars().collect();
    for count in (0..chars.len()).rev() {
        let candidate = format!("{}…", chars[..count].iter().collect::<String>().trim_end());
        if estimated_text_width(&candidate, minimum as f64) <= max_width {
            return Some((candidate, minimum as f64));
        }
    }
    None
}

pub(super) fn write_room_labels(
    svg: &mut String,
    project: &Project,
    point: &impl Fn(Point) -> (f64, f64),
    wall_width: f64,
) -> Vec<LabelBox> {
    let mut occupied: Vec<LabelBox> = Vec::new();
    let furniture: Vec<Area> = project
        .label_obstacles()
        .into_iter()
        .map(|(low, high)| Area::from_corners(point(low), point(high)))
        .collect();
    for room in &project.rooms {
        let Some((anchor, width, height)) = project.room_label_anchor(room) else {
            continue;
        };
        let half = Point::new(width / 2.0, height / 2.0);
        let (x, y) = point(anchor.minus(half));
        let (right, bottom) = point(anchor.translated(half));
        let padding = wall_width / 2.0 + 8.0;
        let inner = LabelBox {
            x: x + padding,
            y: y + padding,
            width: right - x - padding * 2.0,
            height: bottom - y - padding * 2.0,
        };
        if inner.width <= 0.0 || inner.height <= 0.0 {
            continue;
        }
        let display_name = room
            .display_name()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let Some((name, name_size)) = fit_export_text(&display_name, inner.width, 20, 10, true)
        else {
            continue;
        };
        let dimensions = match project.room_bounds(room) {
            Some((min, max)) if project.room_is_rectangle(room) => format!(
                "{} × {}",
                format_meters(max.x - min.x),
                format_meters(max.y - min.y)
            ),
            _ => project
                .room_area(room)
                .map(|area| format!("{area:.2} m²").replace('.', ","))
                .unwrap_or_default(),
        };
        let measure = fit_export_text(&dimensions, inner.width, 14, 10, false)
            .filter(|(_, size)| name_size * 1.2 + 4.0 + size * 1.2 <= inner.height);
        let block_height =
            name_size * 1.2 + measure.as_ref().map_or(0.0, |(_, size)| 4.0 + size * 1.2);
        if block_height > inner.height {
            continue;
        }
        let block_width = estimated_text_width(&name, name_size).max(
            measure
                .as_ref()
                .map_or(0.0, |(text, size)| estimated_text_width(text, *size)),
        );
        // The same placement as on screen: the free spot nearest the middle,
        // clear of furniture and door swings; the name alone when both lines
        // do not fit; else the middle over a translucent halo.
        let taken = |block: Area| {
            occupied
                .iter()
                .any(|other| other.area().intersects(&block, 4.0))
        };
        let blocked =
            |block: Area| taken(block) || furniture.iter().any(|item| item.intersects(&block, 3.0));
        let full = (block_width, block_height);
        let name_only = (estimated_text_width(&name, name_size), name_size * 1.2);
        let (center, measure, size, halo) =
            if let Some(spot) = label_spot(inner.area(), full, &blocked) {
                (spot, measure, full, false)
            } else if let Some(spot) = measure
                .is_some()
                .then(|| label_spot(inner.area(), name_only, &blocked))
                .flatten()
            {
                (spot, None, name_only, false)
            } else {
                (inner.area().center(), measure, full, true)
            };
        let block_area = Area::centered(center, size);
        if taken(block_area) {
            continue;
        }
        let block = LabelBox::from_area(block_area);
        let clip_id = format!("room-label-{}", room.id);
        let _ = writeln!(
            svg,
            "<defs><clipPath id=\"{clip_id}\"><rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\"/></clipPath></defs><g clip-path=\"url(#{clip_id})\">",
            inner.x, inner.y, inner.width, inner.height
        );
        if halo
            && furniture
                .iter()
                .any(|item| item.intersects(&block_area, 0.0))
        {
            let _ = writeln!(
                svg,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"3\" fill=\"#eef5fd\" fill-opacity=\"0.72\"/>",
                block.x - 4.0,
                block.y - 1.0,
                block.width + 8.0,
                block.height + 2.0
            );
        }
        let name_y = block.y + name_size;
        let center_x = center.0;
        let _ = writeln!(
            svg,
            "<text x=\"{center_x:.1}\" y=\"{name_y:.1}\" text-anchor=\"middle\" font-family=\"Arial, sans-serif\" font-size=\"{name_size:.1}\" font-weight=\"700\" fill=\"#1c2b3c\">{}</text>",
            escaped(&name)
        );
        if let Some((measure, measure_size)) = measure {
            let measure_y = block.y + name_size * 1.2 + 4.0 + measure_size;
            let _ = writeln!(
                svg,
                "<text x=\"{center_x:.1}\" y=\"{measure_y:.1}\" text-anchor=\"middle\" font-family=\"Arial, sans-serif\" font-size=\"{measure_size:.1}\" fill=\"#627489\">{measure}</text>"
            );
        }
        svg.push_str("</g>\n");
        occupied.push(block);
    }
    occupied
}

/// Door and window type tags ("P1 80/210") beside each opening, on the
/// side a door does not swing to, or past its leaf when that side is taken.
pub(super) fn write_frame_tags(
    svg: &mut String,
    project: &Project,
    point: &impl Fn(Point) -> (f64, f64),
    pixels_per_meter: f64,
    occupied: &mut Vec<LabelBox>,
) {
    let types = frame_types(project);
    let font_size = 12.0;
    for opening in &project.openings {
        let (Some(frame), Some(wall)) = (
            frame_of(&types, opening),
            project.walls.iter().find(|wall| wall.id == opening.wall_id),
        ) else {
            continue;
        };
        let tag = frame.tag();
        let width = estimated_text_width(&tag, font_size) + 6.0;
        let height = font_size * 1.2 + 2.0;
        let a = point(wall.start);
        let b = point(wall.end);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = (dx * dx + dy * dy).sqrt().max(1e-4);
        let mut normal = (-dy / length, dx / length);
        if opening.kind.is_door() && !opening.flip_side {
            normal = (-normal.0, -normal.1);
        }
        let center = (a.0 + dx * opening.t, a.1 + dy * opening.t);
        let leaf = if opening.kind.is_door() {
            opening.width() * pixels_per_meter
        } else {
            0.0
        };
        let along = (dx / length, dy / length);
        let across = normal.0.abs() * width / 2.0 + normal.1.abs() * height / 2.0;
        let lengthwise = along.0.abs() * width / 2.0 + along.1.abs() * height / 2.0;
        let slide = opening.width() * pixels_per_meter / 2.0 + lengthwise + 4.0;
        let candidate = |side: f64, beyond: f64, shift: f64| {
            let offset = wall.thickness() * pixels_per_meter / 2.0 + beyond + 5.0 + across;
            LabelBox::centered(
                center.0 + normal.0 * offset * side + along.0 * shift,
                center.1 + normal.1 * offset * side + along.1 * shift,
                width,
                height,
            )
        };
        let candidates = [
            candidate(1.0, 0.0, 0.0),
            candidate(-1.0, leaf, 0.0),
            candidate(1.0, 0.0, slide),
            candidate(1.0, 0.0, -slide),
            candidate(-1.0, 0.0, slide),
            candidate(-1.0, 0.0, -slide),
        ];
        let Some(rect) = candidates
            .into_iter()
            .find(|rect| !occupied.iter().any(|other| other.intersects(*rect, 3.0)))
        else {
            continue;
        };
        let _ = writeln!(
            svg,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{width:.1}\" height=\"{height:.1}\" rx=\"3\" fill=\"#ffffff\" fill-opacity=\"0.9\" stroke=\"#a9c7ec\" stroke-width=\"0.8\"/><text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-family=\"Arial, sans-serif\" font-size=\"{font_size:.1}\" font-weight=\"700\" fill=\"#1659b0\">{}</text>",
            rect.x,
            rect.y,
            rect.x + width / 2.0,
            rect.y + height / 2.0 + font_size * 0.35,
            escaped(&tag)
        );
        occupied.push(rect);
    }
}

pub(super) fn write_wall_labels(
    svg: &mut String,
    project: &Project,
    point: &impl Fn(Point) -> (f64, f64),
    pixels_per_meter: f64,
    wall_width: f64,
    occupied: &mut Vec<LabelBox>,
) {
    let room_boxes: Vec<_> = project
        .rooms
        .iter()
        .filter_map(|room| {
            let (min, max) = project.room_bounds(room)?;
            let (x, y) = point(min);
            let (right, bottom) = point(max);
            Some(LabelBox {
                x,
                y,
                width: right - x,
                height: bottom - y,
            })
        })
        .collect();
    for wall in &project.walls {
        if project
            .rooms
            .iter()
            .any(|room| room.wall_ids.contains(&wall.id))
            || wall.length() * pixels_per_meter < 24.0
        {
            continue;
        }
        let label = format_meters(wall.length());
        let font_size = 13.0;
        let width = estimated_text_width(&label, font_size) + 16.0;
        let height = font_size * 1.2 + 8.0;
        let a = point(wall.start);
        let b = point(wall.end);
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let length = (dx * dx + dy * dy).sqrt();
        let normal = (-dy / length, dx / length);
        let clearance =
            wall_width / 2.0 + normal.0.abs() * width / 2.0 + normal.1.abs() * height / 2.0 + 5.0;
        let mut placed = false;
        for fraction in [0.5, 0.35, 0.65] {
            for side in [1.0, -1.0] {
                let center = (
                    a.0 + dx * fraction + normal.0 * clearance * side,
                    a.1 + dy * fraction + normal.1 * clearance * side,
                );
                let rect = LabelBox::centered(center.0, center.1, width, height);
                if room_boxes.iter().any(|room| room.intersects(rect, 2.0))
                    || occupied.iter().any(|other| other.intersects(rect, 4.0))
                {
                    continue;
                }
                let _ = writeln!(
                    svg,
                    "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{width:.1}\" height=\"{height:.1}\" rx=\"4\" fill=\"#ffffff\" stroke=\"#dce6f1\"/><text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-family=\"Arial, sans-serif\" font-size=\"{font_size:.1}\" fill=\"#3b4e63\">{label}</text>",
                    rect.x,
                    rect.y,
                    center.0,
                    center.1 + font_size * 0.35
                );
                occupied.push(rect);
                placed = true;
                break;
            }
            if placed {
                break;
            }
        }
    }
}

#[cfg(test)]
mod sheet_tests {
    use super::*;

    #[test]
    fn a_narrow_room_label_wraps_below_a_reserved_box() {
        let room = Area::from_corners((0.0, 0.0), (25.0, 26.0));
        let reserved = Area::from_corners((0.0, 0.0), (25.0, 15.0));
        let name = "Banheiro Gourmet M";
        let label = place_sheet_room_label(name, room, &[], &[reserved]).unwrap();
        assert!(label.name.len() > 1);
        assert_eq!(label.name.join(" "), name);
        assert!(!label.space.intersects(&reserved, 0.55));
        assert!(label.space.min_x >= room.min_x && label.space.max_x <= room.max_x);
        assert!(label.space.min_y >= room.min_y && label.space.max_y <= room.max_y);
    }

    #[test]
    fn a_blocked_room_without_a_schedule_supplies_its_full_name_to_the_callouts() {
        let mut project = Project::default();
        let name = "Banheiro Gourmet F";
        project
            .add_room(Point::ORIGIN, Point::new(2.5, 2.5), name)
            .unwrap();
        project.schedules.show_rooms_schedule = false;
        let point = |p: Point| (p.x * 10.0, p.y * 10.0);
        let paper = Area::from_corners((0.0, 0.0), (100.0, 100.0));
        let object = Area::from_corners((0.0, 0.0), (25.0, 25.0));
        let mut svg = String::new();
        let labels =
            write_sheet_room_labels(&mut svg, &project, &project, &point, paper, 10.0, &[object]);
        assert!(labels.occupied.is_empty());
        assert_eq!(labels.unplaced, [((12.5, 12.5), name.to_owned())]);
        assert!(svg.is_empty());
    }
}
