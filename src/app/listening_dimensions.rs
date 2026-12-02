//! Listening dimensions on the plan (T-12): the dimensions of the
//! selection light up, clicking one's value opens a field where a new
//! value moves what it measures (the other side stays), and the magnetic
//! drafting guides with their ruler can be turned on and off.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

use super::{FloorPlanApp, Selection, canvas::ViewTransform, theme};
use crate::domain::{
    dimensions::{ResolvedDimension, listening::DimensionEnd},
    geometry::{POINT_TOLERANCE, Point, format_meters},
    layers::LayerCategory,
};

/// What an automatic temporary listening dimension measures and edits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TempDimTarget {
    OpeningJamb {
        id: u64,
        from_start: bool,
    },
    WallLength {
        id: u64,
    },
    WallOffset {
        id: u64,
        /// Unit normal pointing from the reference wall toward the selected wall.
        normal: Point,
        current: f64,
    },
}

/// An automatic temporary dimension shown on the plan for the selected element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TempDimension {
    pub target: TempDimTarget,
    pub p1: Point,
    pub p2: Point,
    pub w1: Point,
    pub w2: Point,
    pub value: f64,
}

impl TempDimension {
    pub(super) fn anchor(&self) -> Point {
        self.p1.midpoint(self.p2)
    }

    pub(super) fn label(&self) -> String {
        format_meters(self.value)
    }

    pub(super) fn pill_rect(&self, view: ViewTransform) -> Rect {
        let centre = view.to_screen(self.anchor());
        let width = (self.label().chars().count() as f32 * 6.8 + 14.0).max(46.0);
        Rect::from_center_size(centre, vec2(width, 19.0))
    }
}

/// An automatic temporary dimension being typed in place.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TempDimensionEdit {
    pub target: TempDimTarget,
    pub text: String,
    pub at: Point,
    pub focused: bool,
}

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
                "Cota travada em {}: destrave-a (Lock) nas cotas associativas para digitar outro valor.",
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

    /// Computes automatic temporary listening dimensions for the current single
    /// selection (wall offsets/length or opening jamb distances *bonecas*), even
    /// when no persistent `DimensionEntity` exists yet.
    pub(super) fn temporary_dimensions(&self) -> Vec<TempDimension> {
        if !self.selection_extra.is_empty()
            || self.item_drag.is_some()
            || self.vertex_drag.is_some()
        {
            return Vec::new();
        }
        let Some(sel) = self.selection else {
            return Vec::new();
        };
        let mut out = Vec::new();
        match sel {
            Selection::Opening(id) => {
                let Some(opening) = self.project.openings.iter().find(|o| o.id == id) else {
                    return out;
                };
                let Some(wall) = self.project.walls.iter().find(|w| w.id == opening.wall_id) else {
                    return out;
                };
                if wall.is_arc() {
                    return out;
                }
                let len = wall.length();
                if len < 0.25 {
                    return out;
                }
                let Some(dir) = wall.end.minus(wall.start).normalized() else {
                    return out;
                };
                // Place temporary dimension line opposite the door swing so it stays clear of arcs.
                let base_normal = Point::new(-dir.y, dir.x);
                let side_sign = if opening.kind.is_door() && !opening.flip_side {
                    -1.0
                } else {
                    1.0
                };
                let offset = base_normal.scaled(side_sign * (wall.thickness() * 0.5 + 0.35));
                let center_d = opening.t * len;
                let half_w = opening.width() * 0.5;
                let left_d = (center_d - half_w).max(0.0);
                let right_d = (len - (center_d + half_w)).max(0.0);
                let left_jamb = wall.start.translated(dir.scaled(left_d));
                let right_jamb = wall.start.translated(dir.scaled(len - right_d));

                if left_d >= 0.01 {
                    out.push(TempDimension {
                        target: TempDimTarget::OpeningJamb {
                            id,
                            from_start: true,
                        },
                        w1: wall.start,
                        w2: left_jamb,
                        p1: wall.start.translated(offset),
                        p2: left_jamb.translated(offset),
                        value: left_d,
                    });
                }
                if right_d >= 0.01 {
                    out.push(TempDimension {
                        target: TempDimTarget::OpeningJamb {
                            id,
                            from_start: false,
                        },
                        w1: right_jamb,
                        w2: wall.end,
                        p1: right_jamb.translated(offset),
                        p2: wall.end.translated(offset),
                        value: right_d,
                    });
                }
            }
            Selection::Wall(id) => {
                let Some(wall) = self.project.walls.iter().find(|w| w.id == id) else {
                    return out;
                };
                if wall.is_arc() {
                    return out;
                }
                let len = wall.length();
                if len < 0.25 {
                    return out;
                }
                let Some(dir) = wall.end.minus(wall.start).normalized() else {
                    return out;
                };
                let normal = Point::new(-dir.y, dir.x);
                let mut best_pos: Option<(f64, Point, Point)> = None;
                let mut best_neg: Option<(f64, Point, Point)> = None;
                for other in &self.project.walls {
                    if other.id == id || other.is_arc() || !self.project.is_wall_visible(other) {
                        continue;
                    }
                    let Some(odir) = other.end.minus(other.start).normalized() else {
                        continue;
                    };
                    if dir.dot(odir).abs() < 0.995 {
                        continue;
                    }
                    // Signed perpendicular distance from `wall` to `other`.
                    let signed = other.start.minus(wall.start).dot(normal);
                    let abs_d = signed.abs();
                    if abs_d <= wall.thickness().max(0.15) || abs_d > 15.0 {
                        continue;
                    }
                    let oa = other.start.minus(wall.start).dot(dir);
                    let ob = other.end.minus(wall.start).dot(dir);
                    let o_min = oa.min(ob);
                    let o_max = oa.max(ob);
                    let ov_min = o_min.max(0.0);
                    let ov_max = o_max.min(len);
                    if ov_max - ov_min < 0.05 {
                        continue;
                    }
                    let mid_along = (ov_min + ov_max) * 0.5;
                    let on_wall = wall.start.translated(dir.scaled(mid_along));
                    let on_other = on_wall.translated(normal.scaled(signed));
                    if signed > 0.0 {
                        if best_pos.is_none_or(|(d, _, _)| abs_d < d) {
                            best_pos = Some((abs_d, on_wall, on_other));
                        }
                    } else if best_neg.is_none_or(|(d, _, _)| abs_d < d) {
                        best_neg = Some((abs_d, on_wall, on_other));
                    }
                }
                if let Some((dist, on_wall, on_other)) = best_pos {
                    out.push(TempDimension {
                        target: TempDimTarget::WallOffset {
                            id,
                            normal: normal.scaled(-1.0),
                            current: dist,
                        },
                        w1: on_other,
                        w2: on_wall,
                        p1: on_other,
                        p2: on_wall,
                        value: dist,
                    });
                }
                if let Some((dist, on_wall, on_other)) = best_neg {
                    out.push(TempDimension {
                        target: TempDimTarget::WallOffset {
                            id,
                            normal,
                            current: dist,
                        },
                        w1: on_other,
                        w2: on_wall,
                        p1: on_other,
                        p2: on_wall,
                        value: dist,
                    });
                }
                if out.is_empty() {
                    let offset = normal.scaled(wall.thickness() * 0.5 + 0.40);
                    out.push(TempDimension {
                        target: TempDimTarget::WallLength { id },
                        w1: wall.start,
                        w2: wall.end,
                        p1: wall.start.translated(offset),
                        p2: wall.end.translated(offset),
                        value: len,
                    });
                }
            }
            _ => {}
        }
        out
    }

    /// Paints automatic temporary listening dimensions on the canvas.
    pub(super) fn paint_temporary_dimensions(
        &self,
        painter: &egui::Painter,
        view: ViewTransform,
        pointer: Option<Pos2>,
    ) {
        let dims = self.temporary_dimensions();
        if dims.is_empty() {
            return;
        }
        let line_color = theme::ACCENT;
        let witness_stroke = Stroke::new(0.9, theme::ACCENT.gamma_multiply(0.55));
        let dim_stroke = Stroke::new(1.2, line_color);
        for dim in &dims {
            let p1 = view.to_screen(dim.p1);
            let p2 = view.to_screen(dim.p2);
            if p1.distance(p2) < 18.0 {
                continue;
            }
            let w1 = view.to_screen(dim.w1);
            let w2 = view.to_screen(dim.w2);
            if w1.distance(p1) > 2.0 {
                painter.extend(Shape::dashed_line(&[w1, p1], witness_stroke, 3.0, 2.5));
            }
            if w2.distance(p2) > 2.0 {
                painter.extend(Shape::dashed_line(&[w2, p2], witness_stroke, 3.0, 2.5));
            }
            painter.line_segment([p1, p2], dim_stroke);
            // Architectural diagonal ticks at both ends.
            let dir = (p2 - p1).normalized();
            let perp = vec2(-dir.y, dir.x);
            let tick = (dir + perp).normalized() * 4.5;
            for pt in [p1, p2] {
                painter.line_segment([pt - tick, pt + tick], Stroke::new(1.5, line_color));
            }

            let pill = dim.pill_rect(view);
            let hovered = pointer.is_some_and(|p| pill.contains(p));
            let fill = if hovered {
                theme::ACCENT_SOFT
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 242)
            };
            let border = if hovered {
                theme::ACCENT
            } else {
                theme::ACCENT_RING
            };
            painter.rect(
                pill,
                4.0,
                fill,
                Stroke::new(if hovered { 1.4 } else { 1.0 }, border),
                StrokeKind::Inside,
            );
            let galley = painter.layout_no_wrap(dim.label(), theme::strong(11.0), theme::ACCENT_TEXT);
            painter.galley(
                pill.center() - galley.size() * 0.5,
                galley,
                theme::ACCENT_TEXT,
            );
        }
    }

    /// Returns the temporary listening dimension whose clickable pill contains `position`.
    pub(super) fn temp_dimension_at(
        &self,
        view: ViewTransform,
        position: Pos2,
    ) -> Option<TempDimension> {
        self.temporary_dimensions()
            .into_iter()
            .find(|dim| dim.pill_rect(view).contains(position))
    }

    /// Opens the inline field to edit a temporary listening dimension.
    pub(super) fn begin_temp_dimension_edit(&mut self, dim: TempDimension) {
        self.dimension_edit = None;
        self.temp_dimension_edit = Some(TempDimensionEdit {
            target: dim.target,
            text: format!("{:.2}", dim.value).replace('.', ","),
            at: dim.anchor(),
            focused: false,
        });
        self.message =
            "Digite a nova medida em metros e tecle Enter (Esc cancela).".to_owned();
    }

    /// Renders the inline numeric input over a clicked temporary dimension pill.
    pub(super) fn temp_dimension_edit_field(&mut self, ctx: &egui::Context, view: ViewTransform) {
        let Some(edit) = &mut self.temp_dimension_edit else {
            return;
        };
        let centre = view.to_screen(edit.at);
        let mut apply = false;
        let mut cancel = false;
        egui::Area::new(egui::Id::unique("temp_listening_dimension_field"))
            .fixed_pos(centre - vec2(42.0, 12.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::same(2))
                    .show(ui, |ui| {
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut edit.text)
                                .desired_width(76.0)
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
            self.apply_temp_dimension_edit();
        } else if cancel {
            self.temp_dimension_edit = None;
        }
    }

    /// Applies the typed value of a temporary listening dimension cleanly within Undo history.
    pub(super) fn apply_temp_dimension_edit(&mut self) {
        let Some(edit) = self.temp_dimension_edit.take() else {
            return;
        };
        let allow_zero = matches!(edit.target, TempDimTarget::OpeningJamb { .. });
        let value = parse_metres(&edit.text).or_else(|| {
            if allow_zero {
                let cleaned = edit.text.trim().replace(',', ".");
                cleaned
                    .strip_suffix('m')
                    .unwrap_or(&cleaned)
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v == 0.0)
            } else {
                None
            }
        });
        let Some(value) = value else {
            self.message = "Valor inválido: digite metros, por exemplo 0,15 ou 3,50.".to_owned();
            return;
        };
        let previous = self.project.clone();
        let outcome = match edit.target {
            TempDimTarget::OpeningJamb { id, from_start } => {
                self.project.set_opening_jamb_offset(id, from_start, value)
            }
            TempDimTarget::WallLength { id } => self.project.resize_wall_length(id, value),
            TempDimTarget::WallOffset {
                id,
                normal,
                current,
            } => {
                let shift = value - current;
                if shift.abs() <= POINT_TOLERANCE {
                    Ok(())
                } else {
                    self.project.move_wall_checked(id, normal.scaled(shift))
                }
            }
        };
        match outcome {
            Ok(()) if self.project != previous => {
                if self.record_change(previous) {
                    self.message = format!("Medida ajustada para {}.", format_meters(value));
                    self.sync_inspector_fields();
                }
            }
            Ok(()) => self.message = "O elemento já estava nessa medida.".to_owned(),
            Err(error) => {
                self.project = previous;
                self.message = error;
            }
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
                    self.message = format!("Cota ajustada para {}.", format_meters(value));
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

#[cfg(test)]
mod tests {
    use super::parse_metres;
    use crate::domain::geometry::Point;

    #[test]
    fn typed_dimension_values_accept_comma_metres_and_centimetres() {
        assert_eq!(parse_metres("3,50"), Some(3.5));
        assert_eq!(parse_metres(" 3.5 m "), Some(3.5));
        assert!((parse_metres("350cm").unwrap() - 3.5).abs() < 1e-12);
        assert_eq!(parse_metres("abc"), None);
        assert_eq!(parse_metres("-2"), None);
    }

    #[test]
    fn automatic_temporary_dimensions_move_opening_boneca_and_parallel_wall() {
        let ctx = eframe::egui::Context::default();
        let mut app = crate::app::FloorPlanApp::new(&ctx);
        let Some(w1) = app
            .project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
        else {
            assert!(false, "w1 created");
            return;
        };
        let Some(w2) = app
            .project
            .add_wall(Point::new(0.0, 3.0), Point::new(4.0, 3.0))
        else {
            assert!(false, "w2 created");
            return;
        };
        let Some(door) = app.project.add_opening_sized(
            w1,
            crate::domain::model::OpeningKind::Door,
            0.5,
            Some(0.80),
        ) else {
            assert!(false, "door created");
            return;
        };

        // Selecting the door produces left and right boneca temporary dimensions.
        app.set_selection(Some(super::Selection::Opening(door)));
        let dims = app.temporary_dimensions();
        assert_eq!(dims.len(), 2);
        let left = dims[0];
        assert!((left.value - 1.60).abs() < 1e-4);
        app.begin_temp_dimension_edit(left);
        if let Some(edit) = &mut app.temp_dimension_edit {
            edit.text = "0,15".to_owned();
        }
        app.apply_temp_dimension_edit();
        let updated = app.temporary_dimensions();
        assert!((updated[0].value - 0.15).abs() < 1e-4);

        // Selecting parallel wall w2 shows perpendicular distance 3.00 m to w1, and editing shifts w2 to 3.50 m.
        app.set_selection(Some(super::Selection::Wall(w2)));
        let wall_dims = app.temporary_dimensions();
        assert_eq!(wall_dims.len(), 1);
        assert!((wall_dims[0].value - 3.0).abs() < 1e-4);
        app.begin_temp_dimension_edit(wall_dims[0]);
        if let Some(edit) = &mut app.temp_dimension_edit {
            edit.text = "3,50".to_owned();
        }
        app.apply_temp_dimension_edit();
        if let Some(w) = app.project.walls.iter().find(|w| w.id == w2) {
            assert!((w.start.y - 3.5).abs() < 1e-4);
        }
    }
}
