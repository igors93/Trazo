//! The options bar of the drawing tools: how many points are placed,
//! polygon sides, arc/circle creation modes and how to finish.

use eframe::egui::{self, Ui};

use super::{caption, chip, divider, toggle_pill};
use crate::app::FloorPlanApp;
use crate::app::tools::{ArcMode, CircleMode, DrawKind};

impl FloorPlanApp {
    pub(super) fn draw_options(&mut self, ui: &mut Ui, kind: DrawKind) {
        let placed = self.draw_points.len();
        chip(
            ui,
            &match placed {
                0 => "nenhum ponto".to_owned(),
                1 => "1 ponto".to_owned(),
                count => format!("{count} pontos"),
            },
        );
        if kind == DrawKind::Polygon {
            divider(ui);
            caption(ui, "Lados");
            ui.add(egui::DragValue::new(&mut self.polygon_sides).range(3..=64));
        } else if kind == DrawKind::Arc {
            divider(ui);
            for mode in ArcMode::ALL {
                if toggle_pill(ui, mode.label(), self.arc_mode == mode, mode.hint()).clicked() {
                    self.arc_mode = mode;
                    self.draw_points.clear();
                }
            }
        } else if kind == DrawKind::Circle {
            divider(ui);
            for mode in CircleMode::ALL {
                if toggle_pill(ui, mode.label(), self.circle_mode == mode, mode.hint()).clicked() {
                    self.circle_mode = mode;
                    self.draw_points.clear();
                }
            }
        }
        divider(ui);
        caption(
            ui,
            match kind {
                DrawKind::Polyline | DrawKind::Spline => {
                    "Enter ou duplo clique termina · 1º ponto fecha · Backspace desfaz"
                }
                DrawKind::Line => "Continua do último ponto · Esc encerra · Backspace desfaz",
                DrawKind::Point => "Clique para marcar coordenadas · Esc encerra",
                DrawKind::ConstructionLine => {
                    "Clique em dois pontos para traçar referência construtiva infinita · Esc encerra"
                }
                _ => "Backspace desfaz o último ponto · Esc cancela",
            },
        );
    }
}
