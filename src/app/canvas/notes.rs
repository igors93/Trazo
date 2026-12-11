//! Texts, leaders and technical symbols placed on the plan.

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke};

use crate::app::theme;
use crate::domain::model::Project;

use super::ViewTransform;

/// A property line: long dash, short dash.
pub(super) fn dash_dot(painter: &Painter, points: &[Pos2], stroke: Stroke) {
    painter.extend(Shape::dashed_line_with_offset(
        points,
        stroke,
        &[14.0, 2.5],
        &[4.0, 4.0],
        0.0,
    ));
}

/// Radius, in pixels, of the open circle on the place a callout points at.
const LEADER_CIRCLE: f32 = 3.5;

/// A callout's leader, as on construction sheets: an open circle on the
/// place, and a line from it to a short shoulder beside the text.
fn paint_leader(painter: &Painter, place: Pos2, text: Rect) {
    use crate::domain::notes::leader_path;
    let stroke = Stroke::new(1.0, theme::TEXT_2);
    if !text.expand(LEADER_CIRCLE).contains(place) {
        let path = leader_path(
            (f64::from(place.x), f64::from(place.y)),
            (f64::from(text.left()), f64::from(text.right())),
            f64::from(text.center().y),
            3.0,
            10.0,
        );
        painter.line(
            path.iter()
                .map(|&(x, y)| Pos2::new(x as f32, y as f32))
                .collect(),
            stroke,
        );
    }
    // White inside, so the line under it and any hatch stay out of the circle.
    painter.circle(place, LEADER_CIRCLE, theme::CANVAS, stroke);
}

pub(super) fn paint_notes(painter: &Painter, view: ViewTransform, project: &Project) {
    use crate::domain::notes::{NoteKind, TechnicalSymbol};
    let ink = Stroke::new(1.2, theme::TEXT);
    for note in project
        .notes
        .iter()
        .filter(|note| project.is_note_visible(note))
    {
        let pos = view.to_screen(note.position);
        let font = theme::regular((note.font_size as f32).clamp(9.0, 22.0));
        match note.kind {
            NoteKind::Text if note.rotation_deg.is_finite() && note.rotation_deg.abs() > 1e-6 => {
                // Turned clockwise about the left-centre insertion point, as
                // in the SVG/PDF export: egui turns about the galley's top-left
                // corner, so that corner is turned about `pos` first.
                let galley =
                    painter.layout_no_wrap(project.note_text(note).into_owned(), font, theme::TEXT);
                let angle = note.rotation_deg.to_radians() as f32;
                let (sin, cos) = angle.sin_cos();
                let half = galley.size().y * 0.5;
                let top_left = pos + egui::vec2(half * sin, -half * cos);
                painter.add(
                    egui::epaint::TextShape::new(top_left, galley, theme::TEXT).with_angle(angle),
                );
            }
            NoteKind::Text => {
                let content = project.effective_note_text(note);
                let align = match note.align {
                    crate::domain::notes::TextAlignment::Left => egui::Align2::LEFT_CENTER,
                    crate::domain::notes::TextAlignment::Center => egui::Align2::CENTER_CENTER,
                    crate::domain::notes::TextAlignment::Right => egui::Align2::RIGHT_CENTER,
                };
                if note.bordered || content.contains('\n') {
                    let galley = painter.layout(content, font, theme::TEXT, f32::INFINITY);
                    let size = galley.size();
                    let min_x = match note.align {
                        crate::domain::notes::TextAlignment::Left => pos.x,
                        crate::domain::notes::TextAlignment::Center => pos.x - size.x * 0.5,
                        crate::domain::notes::TextAlignment::Right => pos.x - size.x,
                    };
                    let rect = Rect::from_min_size(
                        Pos2::new(min_x, pos.y - size.y * 0.5),
                        size + egui::vec2(10.0, 6.0),
                    );
                    if note.bordered {
                        painter.rect(
                            rect,
                            2.5,
                            Color32::from_rgba_unmultiplied(255, 255, 255, 236),
                            Stroke::new(1.0, theme::BORDER_STRONG),
                            egui::StrokeKind::Inside,
                        );
                    }
                    painter.galley(rect.min + egui::vec2(5.0, 3.0), galley, theme::TEXT);
                } else {
                    painter.text(pos, align, &content, font, theme::TEXT);
                }
            }
            NoteKind::Note => {
                let galley = painter.layout(
                    project.effective_note_text(note),
                    font,
                    theme::TEXT,
                    f32::INFINITY,
                );
                let box_rect = Rect::from_min_size(pos, galley.size() + egui::vec2(10.0, 6.0));
                painter.rect(
                    box_rect,
                    3.0,
                    Color32::from_rgba_unmultiplied(255, 253, 242, 240),
                    Stroke::new(1.0, theme::BORDER_STRONG),
                    egui::StrokeKind::Inside,
                );
                painter.galley(box_rect.min + egui::vec2(5.0, 3.0), galley, theme::TEXT);
            }
            NoteKind::Table => {
                let title = project.effective_note_text(note);
                let col_count = note
                    .table_rows
                    .iter()
                    .map(Vec::len)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let col_w = 88.0_f32;
                let row_h = 18.0_f32;
                let total_w = col_w * col_count as f32;
                let total_h = row_h * (note.table_rows.len() as f32 + 1.0);
                let rect = Rect::from_min_size(pos, egui::vec2(total_w, total_h));
                painter.rect(
                    rect,
                    2.0,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 245),
                    Stroke::new(1.1, theme::WALL),
                    egui::StrokeKind::Inside,
                );
                // Title header band.
                let title_rect = Rect::from_min_size(pos, egui::vec2(total_w, row_h));
                painter.rect_filled(title_rect, 0.0, theme::PANEL_ALT);
                painter.text(
                    title_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    title,
                    theme::strong(10.5),
                    theme::TEXT,
                );
                for (r_idx, row) in note.table_rows.iter().enumerate() {
                    let y = pos.y + row_h * (r_idx as f32 + 1.0);
                    painter.line_segment(
                        [Pos2::new(pos.x, y), Pos2::new(pos.x + total_w, y)],
                        Stroke::new(0.8, theme::BORDER_STRONG),
                    );
                    for (c_idx, cell) in row.iter().enumerate() {
                        let x = pos.x + col_w * c_idx as f32;
                        if c_idx > 0 {
                            painter.line_segment(
                                [Pos2::new(x, y), Pos2::new(x, y + row_h)],
                                Stroke::new(0.8, theme::BORDER_STRONG),
                            );
                        }
                        let cell_font = if r_idx == 0 {
                            theme::strong(9.5)
                        } else {
                            theme::regular(9.5)
                        };
                        painter.text(
                            Pos2::new(x + 4.0, y + row_h * 0.5),
                            egui::Align2::LEFT_CENTER,
                            cell,
                            cell_font,
                            theme::TEXT,
                        );
                    }
                }
            }
            NoteKind::Legend => {
                let entries = project.legend_entries();
                let row_h = 17.0_f32;
                let total_w = 195.0_f32;
                let total_h = row_h * (entries.len() as f32 + 1.2);
                let rect = Rect::from_min_size(pos, egui::vec2(total_w, total_h));
                painter.rect(
                    rect,
                    2.5,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 245),
                    Stroke::new(1.1, theme::WALL),
                    egui::StrokeKind::Inside,
                );
                let header = Rect::from_min_size(pos, egui::vec2(total_w, row_h));
                painter.rect_filled(header, 0.0, theme::PANEL_ALT);
                painter.text(
                    header.center(),
                    egui::Align2::CENTER_CENTER,
                    project.effective_note_text(note),
                    theme::strong(10.5),
                    theme::TEXT,
                );
                for (idx, (label, [r, g, b])) in entries.iter().enumerate() {
                    let y = pos.y + row_h * (idx as f32 + 1.15);
                    let swatch = Rect::from_min_size(
                        Pos2::new(pos.x + 6.0, y + 3.0),
                        egui::vec2(14.0, 10.0),
                    );
                    painter.rect(
                        swatch,
                        1.5,
                        Color32::from_rgb(*r, *g, *b),
                        Stroke::new(0.7, theme::WALL),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        Pos2::new(pos.x + 26.0, y + 8.0),
                        egui::Align2::LEFT_CENTER,
                        label,
                        theme::regular(9.5),
                        theme::TEXT,
                    );
                }
            }
            NoteKind::Callout { target } => {
                let galley =
                    painter.layout_no_wrap(project.note_text(note).into_owned(), font, theme::TEXT);
                let text = Rect::from_min_size(
                    pos - egui::vec2(0.0, galley.size().y * 0.5),
                    galley.size(),
                );
                paint_leader(painter, view.to_screen(target), text);
                painter.galley(text.min, galley, theme::TEXT);
            }
            NoteKind::Symbol(TechnicalSymbol::LevelMark { .. }) => {
                painter.circle(pos, 7.0, Color32::WHITE, ink);
                painter.line_segment(
                    [pos + egui::vec2(-10.0, 0.0), pos + egui::vec2(10.0, 0.0)],
                    ink,
                );
                painter.line_segment(
                    [pos + egui::vec2(0.0, -10.0), pos + egui::vec2(0.0, 10.0)],
                    ink,
                );
                painter.text(
                    pos + egui::vec2(12.0, -2.0),
                    egui::Align2::LEFT_CENTER,
                    project.effective_note_text(note),
                    theme::strong(11.0),
                    theme::TEXT,
                );
            }
            NoteKind::Symbol(TechnicalSymbol::SlopeArrow { .. }) => {
                let tip = pos + egui::vec2(32.0, 0.0);
                painter.line_segment([pos, tip], ink);
                painter.line_segment([tip, tip + egui::vec2(-6.0, -4.0)], ink);
                painter.line_segment([tip, tip + egui::vec2(-6.0, 4.0)], ink);
                painter.text(
                    pos + egui::vec2(16.0, -9.0),
                    egui::Align2::CENTER_CENTER,
                    project.note_text(note).as_ref(),
                    theme::regular(10.5),
                    theme::TEXT_2,
                );
            }
            NoteKind::Symbol(TechnicalSymbol::NorthArrow) => {
                // Turned to where north is, as the sun takes it (review 9.1).
                let bearing =
                    crate::domain::comfort::solar::north_arrow_bearing(project, note) as f32;
                let (sin, cos) = bearing.to_radians().sin_cos();
                let turn = |x: f32, y: f32| pos + egui::vec2(x * cos - y * sin, x * sin + y * cos);
                painter.circle(pos, 11.0, Color32::WHITE, ink);
                painter.add(Shape::convex_polygon(
                    vec![turn(0.0, -9.0), turn(5.0, 6.0), turn(-5.0, 6.0)],
                    theme::WALL,
                    Stroke::NONE,
                ));
                painter.text(
                    turn(0.0, -17.0),
                    egui::Align2::CENTER_CENTER,
                    project.note_text(note).as_ref(),
                    theme::strong(11.0),
                    theme::TEXT,
                );
            }
            NoteKind::Symbol(TechnicalSymbol::EntryArrow) => {
                painter.add(Shape::convex_polygon(
                    vec![
                        pos + egui::vec2(0.0, -8.0),
                        pos + egui::vec2(7.0, 5.0),
                        pos + egui::vec2(-7.0, 5.0),
                    ],
                    theme::ACCENT,
                    Stroke::NONE,
                ));
                painter.text(
                    pos + egui::vec2(0.0, 14.0),
                    egui::Align2::CENTER_CENTER,
                    project.note_text(note).as_ref(),
                    theme::strong(10.0),
                    theme::ACCENT_TEXT,
                );
            }
        }
    }
}
