//! "Famílias" (T-27): the catalogue and the project's families, their
//! parameters and types, a rotatable 3D preview and the favourites.

use eframe::egui::{self, Color32, Pos2, RichText, Sense, Stroke, Vec2};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::{primary_button, secondary_button};
use crate::domain::families::{Detail, Family, catalog, project as family_project};

/// What the editor shows, kept in egui's memory.
#[derive(Clone, Debug, Default)]
struct EditorState {
    selected: String,
    type_name: String,
    values: Vec<(String, f64)>,
    yaw: f32,
    pitch: f32,
}

impl FloorPlanApp {
    pub(super) fn families_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::Families {
            return;
        }
        let id = egui::Id::unique("family_editor_state");
        let mut state: EditorState =
            ctx.data_mut(|d| d.get_temp::<EditorState>(id))
                .unwrap_or(EditorState {
                    yaw: 0.6,
                    pitch: 0.45,
                    ..EditorState::default()
                });
        let mut all: Vec<Family> = self.project.families.clone();
        for f in catalog::families() {
            if !all.iter().any(|g| g.name.eq_ignore_ascii_case(&f.name)) {
                all.push(f);
            }
        }
        let favourites = family_project::favourites();
        if state.selected.is_empty() {
            state.selected = all.first().map(|f| f.name.clone()).unwrap_or_default();
        }
        let mut close = false;
        let mut copy_to_project = false;
        let mut toggle_favourite = None;
        let response = egui::Modal::new(egui::Id::unique("families_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(760.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::Layers,
                    "Famílias paramétricas",
                    "Janelas, portas, móveis, louças e peças com parâmetros, tipos e fórmulas. Mude um valor e veja a peça mudar; insira pelo assistente (MCP) ou copie para o projeto para editar.",
                );
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(230.0);
                        egui::ScrollArea::vertical().id_salt("family_list").max_height(380.0).show(ui, |ui| {
                            let mut sorted = all.clone();
                            sorted.sort_by_key(|f| (!favourites.iter().any(|n| n.eq_ignore_ascii_case(&f.name)), f.category.label(), f.name.clone()));
                            for f in &sorted {
                                let fav = favourites.iter().any(|n| n.eq_ignore_ascii_case(&f.name));
                                let label = format!("{}{}", if fav { "★ " } else { "" }, f.name);
                                let chosen = f.name == state.selected;
                                if ui
                                    .selectable_label(chosen, RichText::new(label).size(12.0))
                                    .on_hover_text(format!("{} — {}", f.category.label(), f.description))
                                    .clicked()
                                    && !chosen
                                {
                                    state.selected = f.name.clone();
                                    state.type_name.clear();
                                    state.values.clear();
                                }
                            }
                        });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        let Some(family) = all.iter().find(|f| f.name == state.selected) else {
                            return;
                        };
                        ui.label(RichText::new(&family.name).strong().size(14.0).color(TEXT));
                        ui.label(RichText::new(family.category.label()).size(11.0).color(MUTED));
                        if !family.types.is_empty() {
                            egui::ComboBox::from_label("Tipo")
                                .selected_text(if state.type_name.is_empty() { family.types[0].name.clone() } else { state.type_name.clone() })
                                .show_ui(ui, |ui| {
                                    for t in &family.types {
                                        ui.selectable_value(&mut state.type_name, t.name.clone(), &t.name);
                                    }
                                });
                        }
                        let evaluated = family.evaluate(&state.type_name, &state.values, Detail::Fine, &|n| self.project.family_definition(n));
                        egui::Grid::new("family_params").striped(true).num_columns(2).show(ui, |ui| {
                            for p in &family.parameters {
                                ui.label(RichText::new(&p.name).size(12.0));
                                let current = evaluated
                                    .as_ref()
                                    .ok()
                                    .and_then(|e| e.values.get(&p.name).copied())
                                    .unwrap_or(p.default);
                                if p.instance && p.formula.is_none() {
                                    let mut v = current;
                                    if ui.add(egui::DragValue::new(&mut v).speed(10.0).suffix(" mm")).changed() {
                                        state.values.retain(|(n, _)| n != &p.name);
                                        state.values.push((p.name.clone(), v));
                                    }
                                } else {
                                    let how = match &p.formula {
                                        Some(f) => format!("{current:.0} = {f}"),
                                        None => format!("{current:.0} (tipo)"),
                                    };
                                    ui.label(RichText::new(how).size(11.0).color(TEXT_2));
                                }
                                ui.end_row();
                            }
                        });
                        let (rect, drag) = ui.allocate_exact_size(Vec2::new(480.0, 260.0), Sense::drag());
                        if drag.dragged() {
                            state.yaw += drag.drag_delta().x * 0.01;
                            state.pitch = (state.pitch + drag.drag_delta().y * 0.01).clamp(-1.4, 1.4);
                        }
                        let painter = ui.painter_at(rect);
                        painter.rect_filled(rect, 4.0, Color32::from_rgb(245, 249, 253));
                        match &evaluated {
                            Ok(ev) => {
                                let tris: Vec<_> = ev.triangles().copied().collect();
                                let (cy, sy) = (state.yaw.cos() as f64, state.yaw.sin() as f64);
                                let (cp, sp) = (state.pitch.cos() as f64, state.pitch.sin() as f64);
                                let project = |p: [f64; 3]| {
                                    let x = p[0] * cy - p[1] * sy;
                                    let y = p[0] * sy + p[1] * cy;
                                    (x, p[2] * cp - y * sp)
                                };
                                let pts: Vec<(f64, f64)> = tris.iter().flat_map(|t| t.iter().map(|p| project(*p))).collect();
                                if let (Some(minx), Some(maxx), Some(miny), Some(maxy)) = (
                                    pts.iter().map(|p| p.0).reduce(f64::min),
                                    pts.iter().map(|p| p.0).reduce(f64::max),
                                    pts.iter().map(|p| p.1).reduce(f64::min),
                                    pts.iter().map(|p| p.1).reduce(f64::max),
                                ) {
                                    let scale = ((rect.width() as f64 - 30.0) / (maxx - minx).max(1.0))
                                        .min((rect.height() as f64 - 30.0) / (maxy - miny).max(1.0));
                                    let centre = rect.center();
                                    let to_screen = |q: (f64, f64)| {
                                        Pos2::new(
                                            centre.x + ((q.0 - (minx + maxx) / 2.0) * scale) as f32,
                                            centre.y - ((q.1 - (miny + maxy) / 2.0) * scale) as f32,
                                        )
                                    };
                                    let stroke = Stroke::new(0.6, ACCENT);
                                    for t in &tris {
                                        let s: Vec<Pos2> = t.iter().map(|p| to_screen(project(*p))).collect();
                                        painter.line_segment([s[0], s[1]], stroke);
                                        painter.line_segment([s[1], s[2]], stroke);
                                        painter.line_segment([s[2], s[0]], stroke);
                                    }
                                }
                                painter.text(
                                    rect.left_bottom() + Vec2::new(8.0, -8.0),
                                    egui::Align2::LEFT_BOTTOM,
                                    format!("{} triângulos · arraste para girar", tris.len()),
                                    egui::FontId::proportional(10.0),
                                    MUTED,
                                );
                            }
                            Err(e) => {
                                painter.text(rect.center(), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(12.0), DANGER);
                            }
                        }
                        ui.horizontal(|ui| {
                            let fav = favourites.iter().any(|n| n.eq_ignore_ascii_case(&family.name));
                            if secondary_button(ui, if fav { "Tirar dos favoritos" } else { "Favoritar" }).clicked() {
                                toggle_favourite = Some((family.name.clone(), !fav));
                            }
                            if secondary_button(ui, "Copiar para o projeto").clicked() {
                                copy_to_project = true;
                            }
                        });
                    });
                });
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Fechar").clicked() {
                        close = true;
                    }
                });
            });
        if let Some((name, fav)) = toggle_favourite {
            self.message = match family_project::set_favourite(&name, fav) {
                Ok(_) => format!("{name}: favoritos atualizados."),
                Err(e) => e,
            };
        }
        if copy_to_project
            && let Some(family) = all.iter().find(|f| f.name == state.selected).cloned()
        {
            let previous = self.project.clone();
            self.project
                .families
                .retain(|f| !f.name.eq_ignore_ascii_case(&family.name));
            self.project.families.push(family);
            self.record_change(previous);
            self.message =
                "Família copiada para o projeto: edite pelo assistente (MCP familias).".to_owned();
        }
        ctx.data_mut(|d| d.insert_temp(id, state));
        if close || response.should_close() {
            self.active_doc_dialog = DocDialog::None;
        }
    }
}
