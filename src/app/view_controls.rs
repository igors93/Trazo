//! The plan view on screen (T-14): the active plan view's `VV` and filters
//! hide what they hide, the temporary hide and isolate (`HH`, `HI`, `HR`)
//! leave the project untouched, and reveal hidden (`RH`) shows everything
//! with the hidden elements outlined. A small bar at the foot of the plan
//! picks the view and holds the four controls.

use std::{borrow::Cow, collections::HashSet};

use eframe::egui::{self, Rect, Stroke};

use super::{FloorPlanApp, canvas::ViewTransform, theme};
use crate::domain::{element::Element, model::Project};

/// What is hidden on screen only, until reset.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct TemporaryView {
    pub hidden: HashSet<Element>,
    /// When set, only these (and what they need) show.
    pub isolated: Option<HashSet<Element>>,
}

impl TemporaryView {
    pub fn is_active(&self) -> bool {
        !self.hidden.is_empty() || self.isolated.is_some()
    }
}

/// `elements` plus what they need to show: a room's walls, a wall's doors
/// and windows.
fn with_dependents(project: &Project, elements: &[Element]) -> HashSet<Element> {
    let mut out: HashSet<Element> = elements.iter().copied().collect();
    for element in elements {
        match element {
            Element::Room(id) => {
                if let Some(room) = project.rooms.iter().find(|room| room.id == *id) {
                    out.extend(room.wall_ids.iter().map(|wall| Element::Wall(*wall)));
                }
            }
            Element::Wall(id) => {
                out.extend(
                    project
                        .openings
                        .iter()
                        .filter(|opening| opening.wall_id == *id)
                        .map(|opening| Element::Opening(opening.id)),
                );
            }
            _ => {}
        }
    }
    let walls: Vec<u64> = out
        .iter()
        .filter_map(|element| match element {
            Element::Wall(id) => Some(*id),
            _ => None,
        })
        .collect();
    out.extend(
        project
            .openings
            .iter()
            .filter(|opening| walls.contains(&opening.wall_id))
            .map(|opening| Element::Opening(opening.id)),
    );
    out
}

impl FloorPlanApp {
    /// Everything the screen leaves out: the active view's hidden elements
    /// and the temporary hide or isolate (none while revealing).
    pub(super) fn hidden_on_screen(&self) -> HashSet<Element> {
        if self.reveal_hidden {
            return HashSet::new();
        }
        let mut hidden = self
            .project
            .graphics
            .active_view
            .and_then(|id| self.project.resolve_view(id))
            .map(|resolved| resolved.hidden)
            .unwrap_or_default();
        hidden.extend(self.temporary_view.hidden.iter().copied());
        if self.project.graphics.active_view.is_none() && self.project.phasing.is_active() {
            let phasing = &self.project.phasing;
            hidden.extend(
                self.project
                    .phase_graphics(phasing.current, phasing.filter)
                    .0,
            );
            hidden.extend(self.project.hidden_by_options(&phasing.shown_options));
        }
        if let Some(kept) = &self.temporary_view.isolated {
            hidden.extend(
                self.project
                    .elements()
                    .into_iter()
                    .filter(|element| !kept.contains(element)),
            );
        }
        hidden
    }

    /// The project as the screen shows it, without what is hidden; a
    /// reflected ceiling plan view shows the ceiling (T-15).
    pub(super) fn apply_screen_hiding<'a>(&self, shown: Cow<'a, Project>) -> Cow<'a, Project> {
        let hidden = self.hidden_on_screen();
        let ceiling = self
            .project
            .graphics
            .active_view
            .and_then(|id| self.project.graphics.view(id))
            .is_some_and(|view| view.kind == crate::domain::graphics::PlanViewKind::CeilingPlan);
        let mut out = if hidden.is_empty() {
            shown
        } else {
            Cow::Owned(shown.without_elements(&hidden))
        };
        if ceiling {
            let range = self
                .project
                .graphics
                .active_view
                .and_then(|id| self.project.graphics.effective_view(id))
                .and_then(|effective| effective.view_range)
                .unwrap_or_else(crate::domain::graphics::ViewRange::ceiling);
            out = Cow::Owned(out.ceiling_display(&range));
        }
        out
    }

    /// `HH`: hides the selection on screen, until `HR`.
    pub(super) fn temporary_hide(&mut self) {
        let selected = self.selected();
        if selected.is_empty() {
            self.message = "Selecione o que ocultar temporariamente (HH).".to_owned();
            return;
        }
        self.temporary_view.hidden.extend(selected.iter().copied());
        self.set_selection(None);
        self.message = format!(
            "{} elemento(s) ocultos só na tela; HR mostra de novo (o projeto não muda).",
            selected.len()
        );
    }

    /// `HI`: shows only the selection (with its walls, doors and windows).
    pub(super) fn temporary_isolate(&mut self) {
        let selected = self.selected();
        if selected.is_empty() {
            self.message = "Selecione o que isolar (HI).".to_owned();
            return;
        }
        self.temporary_view.isolated = Some(with_dependents(&self.project, &selected));
        self.message = "Só a seleção na tela; HR mostra tudo de novo.".to_owned();
    }

    /// `HR`: undoes the temporary hide and isolate (and ends `GE`).
    pub(super) fn temporary_reset(&mut self) {
        self.temporary_view = TemporaryView::default();
        self.editing_group = None;
        self.message = "Ocultar/isolar temporário desfeito.".to_owned();
    }

    /// `RH`: shows the hidden elements, outlined, to bring them back.
    pub(super) fn toggle_reveal_hidden(&mut self) {
        self.reveal_hidden = !self.reveal_hidden;
        self.message = if self.reveal_hidden {
            "Revelando ocultos (contorno magenta); selecione e use Mostrar na vista para trazê-los de volta."
        } else {
            "Ocultos escondidos de novo."
        }
        .to_owned();
    }

    /// Brings the selection back in the active view (and the temporary one).
    pub(super) fn unhide_selection(&mut self) {
        let selected = self.selected();
        for element in &selected {
            self.temporary_view.hidden.remove(element);
        }
        let Some(view) = self.project.graphics.active_view else {
            return;
        };
        let previous = self.project.clone();
        let mut changed = false;
        for element in selected {
            let current = self
                .project
                .graphics
                .view(view)
                .and_then(|v| v.visibility.elements.iter().find(|e| e.element == element))
                .cloned();
            if let Some(entry) = current
                && !entry.visible
            {
                changed |= self
                    .project
                    .graphics
                    .set_element_graphics(view, element, true, entry.graphics)
                    .is_ok();
            }
        }
        if changed && self.record_change(previous) {
            self.message = "Elementos mostrados de novo na vista.".to_owned();
        }
    }

    /// Hides the selection in the active view for good (saved).
    pub(super) fn hide_selection_in_view(&mut self) {
        let Some(view) = self.project.graphics.active_view else {
            self.message = "Ative uma vista de planta para ocultar nela.".to_owned();
            return;
        };
        let selected = self.selected();
        if selected.is_empty() {
            return;
        }
        let previous = self.project.clone();
        for element in &selected {
            let _ = self.project.graphics.set_element_graphics(
                view,
                *element,
                false,
                Default::default(),
            );
        }
        if self.record_change(previous) {
            self.set_selection(None);
            self.message = format!("{} elemento(s) ocultos nesta vista.", selected.len());
        }
    }

    /// Shows plan view `id` (or the plain plan, `None`): its floor comes up.
    pub(super) fn activate_plan_view(&mut self, id: Option<u64>) -> Result<String, String> {
        let floor = match id {
            Some(id) => {
                let view = self
                    .project
                    .graphics
                    .view(id)
                    .ok_or("Vista não encontrada.")?;
                view.floor_id
            }
            None => None,
        };
        self.project.graphics.active_view = id;
        if let Some(floor) = floor
            && self.project.floors.active_floor_id != Some(floor)
            && self
                .project
                .floors
                .levels
                .iter()
                .any(|level| level.id == floor)
        {
            self.project.switch_floor(floor)?;
            self.active_tab_floor_id = Some(floor);
            self.set_selection(None);
        }
        self.mark_edited_outside_history();
        Ok(match id {
            Some(id) => format!(
                "Vista \"{}\" na tela.",
                self.project
                    .graphics
                    .view(id)
                    .map(|view| view.name.clone())
                    .unwrap_or_default()
            ),
            None => "Planta sem vista: tudo visível.".to_owned(),
        })
    }

    /// While revealing, the elements hidden in the view are outlined.
    pub(super) fn paint_revealed_hidden(&self, painter: &egui::Painter, view: ViewTransform) {
        if !self.reveal_hidden {
            return;
        }
        let mut hidden = self
            .project
            .graphics
            .active_view
            .and_then(|id| self.project.resolve_view(id))
            .map(|resolved| resolved.hidden)
            .unwrap_or_default();
        hidden.extend(self.temporary_view.hidden.iter().copied());
        let magenta = egui::Color32::from_rgb(200, 40, 160);
        for element in hidden {
            let Some(outline) = self.project.element_outline(element) else {
                continue;
            };
            let points: Vec<egui::Pos2> =
                outline.iter().map(|point| view.to_screen(*point)).collect();
            if points.len() >= 2 {
                painter.add(egui::Shape::closed_line(points, Stroke::new(1.6, magenta)));
            }
        }
        painter.rect_stroke(
            view.rect.shrink(2.0),
            0.0,
            Stroke::new(3.0, magenta),
            egui::StrokeKind::Inside,
        );
    }

    /// The bar at the foot of the plan: the view, `HH`, `HI`, `HR`, `RH`.
    pub(super) fn view_control_bar(&mut self, ui: &egui::Ui, rect: Rect) {
        let names: Vec<(u64, String)> = self
            .project
            .graphics
            .views
            .iter()
            .map(|view| (view.id, view.name.clone()))
            .collect();
        let active = self.project.graphics.active_view;
        let mut pick: Option<Option<u64>> = None;
        let mut command: Option<&str> = None;
        // Anchored by its bottom edge just above the scale bar's plate, so
        // the two never overlap whatever the bar's height.
        egui::Area::new(egui::Id::unique("trazo_view_control_bar"))
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(
                rect.left_bottom()
                    + egui::vec2(10.0, -(super::canvas::overlay::SCALE_BAR_TOP + 6.0)),
            )
            .order(egui::Order::Middle)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::symmetric(6, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let label = active
                                .and_then(|id| names.iter().find(|(v, _)| *v == id))
                                .map(|(_, name)| name.clone())
                                .unwrap_or_else(|| {
                                    crate::i18n::tr("Planta (sem vista)").to_owned()
                                });
                            egui::ComboBox::from_id_salt("active_plan_view")
                                .width(150.0)
                                .selected_text(egui::RichText::new(label).size(11.5))
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(
                                            active.is_none(),
                                            crate::i18n::tr("Planta (sem vista)"),
                                        )
                                        .clicked()
                                    {
                                        pick = Some(None);
                                    }
                                    for (id, name) in &names {
                                        if ui.selectable_label(active == Some(*id), name).clicked()
                                        {
                                            pick = Some(Some(*id));
                                        }
                                    }
                                });
                            if self.editing_group.is_some()
                                && ui
                                    .small_button(
                                        egui::RichText::new(crate::i18n::tr("Excluir do grupo"))
                                            .size(11.0),
                                    )
                                    .on_hover_text(
                                        "Tira o membro selecionado do grupo em edição (GE)",
                                    )
                                    .clicked()
                            {
                                command = Some("EX");
                            }
                            for (code, tip) in [
                                ("HH", "Ocultar a seleção só na tela"),
                                ("HI", "Isolar a seleção só na tela"),
                                ("HR", "Desfazer ocultar/isolar temporário"),
                                ("RH", "Revelar elementos ocultos"),
                                ("VV", "Visibilidade/gráficos da vista"),
                            ] {
                                let on = match code {
                                    "HR" => self.temporary_view.is_active(),
                                    "RH" => self.reveal_hidden,
                                    _ => false,
                                };
                                let text =
                                    egui::RichText::new(code).size(11.0).strong().color(if on {
                                        theme::ACCENT_TEXT
                                    } else {
                                        theme::TEXT_2
                                    });
                                if ui.small_button(text).on_hover_text(tip).clicked() {
                                    command = Some(code);
                                }
                            }
                        });
                    });
            });
        if let Some(choice) = pick {
            match self.activate_plan_view(choice) {
                Ok(message) | Err(message) => self.message = message,
            }
        }
        match command {
            Some("EX") => self.exclude_selection_from_group(),
            Some("HH") => self.temporary_hide(),
            Some("HI") => self.temporary_isolate(),
            Some("HR") => self.temporary_reset(),
            Some("RH") => self.toggle_reveal_hidden(),
            Some("VV") => self.active_doc_dialog = super::DocDialog::Graphics,
            _ => {}
        }
    }

    /// The detail callout whose tag is under `position`.
    pub(super) fn detail_tag_at(&self, view: ViewTransform, position: egui::Pos2) -> Option<u64> {
        self.project
            .views
            .details
            .iter()
            .filter(|detail| detail.show_in_plan)
            .find_map(|detail| {
                let centre = view.to_screen(detail.center);
                let r = (detail.radius as f32 * view.scale).max(16.0);
                let tag = self.project.detail_tag(detail);
                let width = tag.chars().count() as f32 * 6.6 + 10.0;
                Rect::from_center_size(centre + egui::vec2(0.0, -r - 10.0), egui::vec2(width, 16.0))
                    .contains(position)
                    .then_some(detail.id)
            })
    }

    /// Opens the views with the detail that was clicked.
    pub(super) fn open_detail(&mut self, id: u64) {
        if let Some(detail) = self.project.views.details.iter().find(|d| d.id == id) {
            let tag = self.project.detail_tag(detail);
            self.message = match self.project.detail_reference(detail) {
                Some(_) => format!(
                    "Detalhe {tag} em {}: exporte ou ajuste em Vistas.",
                    detail.scale.label()
                ),
                None => format!(
                    "Detalhe {tag} em {}: ainda sem prancha; adicione uma em Conjunto de pranchas.",
                    detail.scale.label()
                ),
            };
        }
        self.active_doc_dialog = super::DocDialog::Views;
    }

    /// The phase colours on screen (T-16): each wall's footprint washed in
    /// grey, yellow (dashed outline) or red by its status.
    pub(super) fn paint_phase_colours(&self, painter: &egui::Painter, view: ViewTransform) {
        if !self.project.phasing.is_active() {
            return;
        }
        let overrides = match self.project.graphics.active_view {
            Some(id) => self
                .project
                .resolve_view(id)
                .map(|resolved| resolved.elements)
                .unwrap_or_default(),
            None => {
                let phasing = &self.project.phasing;
                self.project
                    .phase_graphics(phasing.current, phasing.filter)
                    .1
            }
        };
        let hidden = self.hidden_on_screen();
        for (element, graphics) in overrides {
            let (Element::Wall(id), Some([r, g, b])) = (element, graphics.color) else {
                continue;
            };
            if hidden.contains(&element) {
                continue;
            }
            let Some(wall) = self.project.walls.iter().find(|wall| wall.id == id) else {
                continue;
            };
            let Some(dir) = wall.end.minus(wall.start).normalized() else {
                continue;
            };
            let half = wall.thickness() * 0.5;
            let n = crate::domain::geometry::Point::new(-dir.y, dir.x).scaled(half);
            let corners: Vec<egui::Pos2> = [
                wall.start.translated(n),
                wall.end.translated(n),
                wall.end.translated(n.scaled(-1.0)),
                wall.start.translated(n.scaled(-1.0)),
            ]
            .iter()
            .map(|corner| view.to_screen(*corner))
            .collect();
            let alpha = if graphics.halftone { 70 } else { 150 };
            let colour = egui::Color32::from_rgba_unmultiplied(r, g, b, alpha);
            painter.add(egui::Shape::convex_polygon(
                corners.clone(),
                colour,
                Stroke::NONE,
            ));
            if graphics.pattern.is_some() {
                let mut ring = corners;
                if let Some(first) = ring.first().copied() {
                    ring.push(first);
                }
                painter.extend(egui::Shape::dashed_line(
                    &ring,
                    Stroke::new(1.4, egui::Color32::from_rgb(r, g, b)),
                    5.0,
                    3.0,
                ));
            }
        }
    }

    /// Pinned elements carry a small pin on the plan (T-21).
    pub(super) fn paint_pins(&self, painter: &egui::Painter, view: ViewTransform) {
        for element in &self.project.pinned {
            let Some(outline) = self.project.element_outline(*element) else {
                continue;
            };
            let n = outline.len().max(1) as f64;
            let centre = outline
                .iter()
                .fold(crate::domain::geometry::Point::new(0.0, 0.0), |acc, p| {
                    acc.translated(*p)
                });
            let at = view.to_screen(crate::domain::geometry::Point::new(
                centre.x / n,
                centre.y / n,
            ));
            painter.circle(
                at + egui::vec2(0.0, -6.0),
                4.0,
                theme::ACCENT,
                Stroke::new(1.0, egui::Color32::WHITE),
            );
            painter.line_segment(
                [at + egui::vec2(0.0, -2.0), at + egui::vec2(0.0, 4.0)],
                Stroke::new(1.6, theme::ACCENT),
            );
        }
    }

    /// The minimap (T-21): the whole plan small in a corner, the visible
    /// part framed; a click or drag there moves the view.
    pub(super) fn minimap(&mut self, ui: &egui::Ui, rect: Rect) {
        if !self.show_minimap {
            return;
        }
        let Some((low, high)) = self.project.content_bounds() else {
            return;
        };
        let size = egui::vec2(168.0, 112.0);
        let corner = rect.right_bottom() - egui::vec2(size.x + 12.0, size.y + 58.0);
        let span_x = (high.x - low.x).max(1.0);
        let span_y = (high.y - low.y).max(1.0);
        let fit = ((size.x as f64 - 12.0) / span_x).min((size.y as f64 - 12.0) / span_y);
        let mut target = None;
        egui::Area::new(egui::Id::unique("trazo_minimap"))
            .fixed_pos(corner)
            .order(egui::Order::Middle)
            .show(ui.ctx(), |ui| {
                let (area, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
                let painter = ui.painter_at(area);
                painter.rect(
                    area,
                    4.0,
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 235),
                    Stroke::new(1.0, theme::BORDER),
                    egui::StrokeKind::Inside,
                );
                let origin = area.center();
                let middle = low.midpoint(high);
                let to_mini = |p: crate::domain::geometry::Point| {
                    origin
                        + egui::vec2(
                            ((p.x - middle.x) * fit) as f32,
                            ((p.y - middle.y) * fit) as f32,
                        )
                };
                for wall in &self.project.walls {
                    painter.line_segment(
                        [to_mini(wall.start), to_mini(wall.end)],
                        Stroke::new(1.2, theme::TEXT_2),
                    );
                }
                let view = ViewTransform {
                    rect,
                    scale: self.scale,
                    pan: self.pan,
                };
                let seen = egui::Rect::from_two_pos(
                    to_mini(view.to_world(rect.left_top())),
                    to_mini(view.to_world(rect.right_bottom())),
                );
                painter.rect_stroke(
                    seen.intersect(area),
                    0.0,
                    Stroke::new(1.4, theme::ACCENT),
                    egui::StrokeKind::Middle,
                );
                if (response.clicked() || response.dragged())
                    && let Some(pointer) = response.interact_pointer_pos()
                {
                    let offset = pointer - origin;
                    target = Some(crate::domain::geometry::Point::new(
                        middle.x + f64::from(offset.x) / fit,
                        middle.y + f64::from(offset.y) / fit,
                    ));
                }
            });
        if let Some(point) = target {
            self.pan = egui::vec2(
                -(point.x * f64::from(self.scale)) as f32,
                -(point.y * f64::from(self.scale)) as f32,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn isolating_a_room_keeps_its_walls_doors_and_windows() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Quarto")
            .unwrap();
        let wall = project.rooms[0].wall_ids[0];
        let door = project
            .add_opening(wall, crate::domain::model::OpeningKind::Door, 0.5)
            .unwrap();
        let kept = with_dependents(&project, &[Element::Room(project.rooms[0].id)]);
        assert!(kept.contains(&Element::Wall(wall)));
        assert!(kept.contains(&Element::Opening(door)));
        assert_eq!(kept.len(), 1 + 4 + 1);
    }
}
