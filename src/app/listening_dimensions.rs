//! Listening dimensions on the plan (T-12): the dimensions of the
//! selection light up, clicking one's value opens a field where a new
//! value moves what it measures (the other side stays), and the magnetic
//! drafting guides with their ruler can be turned on and off.

use eframe::egui::{self, Pos2, Rect};

use super::{FloorPlanApp, canvas::ViewTransform, theme};
use crate::domain::{
    dimensions::{ResolvedDimension, listening::DimensionEnd},
    geometry::{Point, format_meters},
    layers::LayerCategory,
};

/// A dimension's value being typed in place.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DimensionEdit {
    pub id: u64,
    pub text: String,
    /// Where the value sits on the plan, to keep the field over it.
    pub at: Point,
    pub focused: bool,
}

/// Where a linear dimension's value is drawn, on the plan.
pub(super) fn dimension_label_anchor(resolved: &ResolvedDimension) -> Option<Point> {
    match resolved {
        ResolvedDimension::Linear { dim_p1, dim_p2, .. } => Some(dim_p1.midpoint(*dim_p2)),
        ResolvedDimension::Angular { .. } => None,
    }
}

/// "3,50", "3.5 m", "350cm" → metres.
pub(super) fn parse_metres(text: &str) -> Option<f64> {
    let cleaned = text.trim().to_lowercase().replace(',', ".");
    let (number, factor) = if let Some(cm) = cleaned.strip_suffix("cm") {
        (cm.trim().to_owned(), 0.01)
    } else if let Some(m) = cleaned.strip_suffix('m') {
        (m.trim().to_owned(), 1.0)
    } else {
        (cleaned, 1.0)
    };
    number
        .parse::<f64>()
        .ok()
        .map(|value| value * factor)
        .filter(|value| value.is_finite() && *value > 0.0)
}

impl FloorPlanApp {
    /// The dimensions that measure the selection.
    pub(super) fn linked_dimensions(&self) -> Vec<u64> {
        let selected = self.selected();
        if selected.is_empty() {
            return Vec::new();
        }
        self.project.dimensions_of(&selected)
    }

    /// The linear dimension among `among` whose value is under `position`.
    pub(super) fn dimension_value_at(
        &self,
        view: ViewTransform,
        position: Pos2,
        among: &[u64],
    ) -> Option<(u64, Point)> {
        if among.is_empty()
            || !self.show_dimensions
            || !self.project.category_visible(LayerCategory::Dimensions)
        {
            return None;
        }
        self.project
            .dimensions
            .iter()
            .filter(|dim| dim.visible && among.contains(&dim.id))
            .find_map(|dim| {
                let resolved = self.project.resolve_dimension(dim)?;
                let anchor = dimension_label_anchor(&resolved)?;
                let centre = view.to_screen(anchor) + egui::vec2(0.0, -9.0);
                let width = resolved.label().chars().count() as f32 * 6.6 + 12.0;
                Rect::from_center_size(centre, egui::vec2(width, 18.0))
                    .contains(position)
                    .then_some((dim.id, anchor))
            })
    }

    /// Opens the field to type dimension `id`'s value.
    pub(super) fn begin_dimension_edit(&mut self, id: u64, at: Point) {
        let Some(dim) = self.project.dimensions.iter().find(|dim| dim.id == id) else {
            return;
        };
        if let Some(locked) = dim.locked {
            self.message = format!(
                "Cota travada em {} m: destrave-a (Lock) nas cotas associativas para digitar outro valor.",
                format_meters(locked)
            );
            return;
        }
        let Some(value) = self.project.dimension_value(id) else {
            return;
        };
        self.dimension_edit = Some(DimensionEdit {
            id,
            text: format_meters(value),
            at,
            focused: false,
        });
        self.message =
            "Digite o novo valor da cota em metros e tecle Enter (Esc cancela); o outro lado fica parado."
                .to_owned();
    }

    /// The field over a dimension's value while it is typed.
    pub(super) fn dimension_edit_field(&mut self, ctx: &egui::Context, view: ViewTransform) {
        let Some(edit) = &mut self.dimension_edit else {
            return;
        };
        let centre = view.to_screen(edit.at) + egui::vec2(0.0, -9.0);
        let mut apply = false;
        let mut cancel = false;
        egui::Area::new(egui::Id::unique("listening_dimension_field"))
            .fixed_pos(centre - egui::vec2(40.0, 12.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::same(2))
                    .show(ui, |ui| {
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut edit.text)
                                .desired_width(72.0)
                                .font(theme::regular(12.0)),
                        );
                        if !edit.focused {
                            response.request_focus();
                            edit.focused = true;
                        }
                        let (enter, escape) = ui.input(|input| {
                            (
                                input.key_pressed(egui::Key::Enter),
                                input.key_pressed(egui::Key::Escape),
                            )
                        });
                        if escape {
                            cancel = true;
                        } else if response.lost_focus() {
                            if enter {
                                apply = true;
                            } else {
                                cancel = true;
                            }
                        }
                    });
            });
        if apply {
            self.apply_dimension_edit();
        } else if cancel {
            self.dimension_edit = None;
        }
    }

    /// Moves what the dimension being typed measures to the typed value.
    pub(super) fn apply_dimension_edit(&mut self) {
        let Some(edit) = self.dimension_edit.take() else {
            return;
        };
        let Some(value) = parse_metres(&edit.text) else {
            self.message = "Valor inválido: digite metros, por exemplo 3,50.".to_owned();
            return;
        };
        let previous = self.project.clone();
        match self
            .project
            .set_dimension_value(edit.id, value, DimensionEnd::Auto)
        {
            Ok(()) if self.project != previous => {
                if self.record_change(previous) {
                    self.message = format!("Cota ajustada para {} m.", format_meters(value));
                    self.sync_inspector_fields();
                }
            }
            Ok(()) => self.message = "A cota já tinha esse valor.".to_owned(),
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
        }
    }

    /// Thin lines (`TL`): every line on the plan one pixel wide, to judge a
    /// dense drawing; the sheets keep their pens (T-13).
    pub(super) fn toggle_thin_lines(&mut self) {
        self.thin_lines = !self.thin_lines;
        self.message = if self.thin_lines {
            "Linhas finas na tela: todas as linhas com 1 px (as pranchas mantêm as penas)."
        } else {
            "Linhas finas desligadas: a tela volta às espessuras."
        }
        .to_owned();
    }

    /// The magnetic drafting guides and the ruler while drawing (F9).
    pub(super) fn toggle_angle_guides(&mut self) {
        self.angle_guides_enabled = !self.angle_guides_enabled;
        self.message = if self.angle_guides_enabled {
            "Guias angulares ligadas: 5°/15°/30°/45°/90°, paralelas e perpendiculares, com régua."
        } else {
            "Guias angulares desligadas."
        }
        .to_owned();
    }

    /// Makes the linear dimensions of the selection an `EQ` chain.
    pub(super) fn equalize_linked_dimensions(&mut self) {
        let linked: Vec<u64> = self
            .linked_dimensions()
            .into_iter()
            .filter(|id| {
                self.project.dimensions.iter().any(|dim| {
                    dim.id == *id
                        && matches!(
                            dim.kind,
                            crate::domain::dimensions::DimensionKind::External { .. }
                                | crate::domain::dimensions::DimensionKind::Aligned { .. }
                        )
                })
            })
            .collect();
        let previous = self.project.clone();
        match self.project.set_dimensions_equal(&linked) {
            Ok(_) => {
                if self.record_change(previous) {
                    self.message = format!(
                        "{} cota(s) em partes iguais (EQ); elas se mantêm assim nas próximas edições.",
                        linked.len()
                    );
                }
            }
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_metres;

    #[test]
    fn typed_dimension_values_accept_comma_metres_and_centimetres() {
        assert_eq!(parse_metres("3,50"), Some(3.5));
        assert_eq!(parse_metres(" 3.5 m "), Some(3.5));
        assert!((parse_metres("350cm").unwrap() - 3.5).abs() < 1e-12);
        assert_eq!(parse_metres("abc"), None);
        assert_eq!(parse_metres("-2"), None);
    }
}

/// Where the next shape of `layer` will go, to thin what follows.
pub(super) fn next_shape_index(ctx: &egui::Context, layer: egui::LayerId) -> usize {
    ctx.graphics_mut(|graphics| graphics.entry(layer).next_idx().0)
}

/// Makes every line painted on `layer` since `first` at most 1 px wide.
pub(super) fn thin_shapes_since(ctx: &egui::Context, layer: egui::LayerId, first: usize) {
    fn thin(shape: &mut egui::Shape) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter_mut().for_each(thin),
            egui::Shape::LineSegment { stroke, .. } => stroke.width = stroke.width.min(1.0),
            egui::Shape::Path(path) => path.stroke.width = path.stroke.width.min(1.0),
            egui::Shape::Rect(rect) => rect.stroke.width = rect.stroke.width.min(1.0),
            egui::Shape::Circle(circle) => circle.stroke.width = circle.stroke.width.min(1.0),
            egui::Shape::Ellipse(ellipse) => ellipse.stroke.width = ellipse.stroke.width.min(1.0),
            egui::Shape::QuadraticBezier(curve) => curve.stroke.width = curve.stroke.width.min(1.0),
            egui::Shape::CubicBezier(curve) => curve.stroke.width = curve.stroke.width.min(1.0),
            _ => {}
        }
    }
    ctx.graphics_mut(|graphics| {
        let list = graphics.entry(layer);
        let end = list.next_idx().0;
        for index in first..end {
            list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                thin(&mut clipped.shape)
            });
        }
    });
}
