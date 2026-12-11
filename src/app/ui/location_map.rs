//! "Local da obra" (T-30): an offline map of the bundled Brazilian cities
//! (latitude and longitude, no internet) to pick the site, which feeds the
//! site climate, the georeference (SIRGAS 2000 / UTM) and true north.

use eframe::egui::{self, Color32, Pos2, RichText, Sense, Stroke, Vec2};

use super::super::{DocDialog, FloorPlanApp, theme::*};
use super::icons::Icon;
use super::widgets::primary_button;
use crate::domain::{
    codes::data::builtin_site_presets,
    georef::{CityGeoreference, Crs},
};

impl FloorPlanApp {
    pub(super) fn location_map_dialog(&mut self, ctx: &egui::Context) {
        if self.active_doc_dialog != DocDialog::LocationMap {
            return;
        }
        let mut close = false;
        let mut picked: Option<String> = None;
        // A city picked while the georeference holds the person's own
        // coordinates: replace them only if they say so (review 9.2).
        let pending = self
            .pending_city_georeference
            .as_ref()
            .and_then(|id| builtin_site_presets().iter().find(|p| &p.id == id));
        let mut replace: Option<bool> = None;
        let presets = builtin_site_presets();
        let current = (
            self.project.codes.site.latitude,
            self.project.codes.site.longitude,
        );
        let response = egui::Modal::new(egui::Id::unique("location_map_dialog"))
            .frame(super::dialogs::dialog_frame())
            .backdrop_color(super::dialogs::backdrop())
            .show(ctx, |ui| {
                ui.set_width(560.0);
                super::dialogs::dialog_title(
                    ui,
                    Icon::Terrain,
                    "Local da obra (mapa offline)",
                    "Clique numa cidade para usar a latitude e a longitude dela: o clima do local, o georreferenciamento SIRGAS 2000 / UTM e o norte verdadeiro seguem.",
                );
                let (rect, response) = ui.allocate_exact_size(Vec2::new(540.0, 420.0), Sense::click());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 4.0, Color32::from_rgb(242, 247, 252));
                // Brazil spans about 5,3° N to 33,8° S and 74° W to 34,8° W.
                let (lat0, lat1, lon0, lon1) = (6.0, -34.5, -75.0, -33.5);
                let to_screen = |lat: f64, lon: f64| {
                    Pos2::new(
                        rect.left() + ((lon - lon0) / (lon1 - lon0)) as f32 * rect.width(),
                        rect.top() + ((lat - lat0) / (lat1 - lat0)) as f32 * rect.height(),
                    )
                };
                for k in [0.0, -10.0, -20.0, -30.0] {
                    let a = to_screen(k, lon0);
                    let b = to_screen(k, lon1);
                    painter.line_segment([a, b], Stroke::new(0.5, BORDER));
                    painter.text(a + Vec2::new(4.0, -2.0), egui::Align2::LEFT_BOTTOM, format!("{}°", k), egui::FontId::proportional(9.0), FAINT);
                }
                for zone in 18..=25 {
                    let lon = zone as f64 * 6.0 - 186.0;
                    let a = to_screen(lat0, lon);
                    let b = to_screen(lat1, lon);
                    painter.line_segment([a, b], Stroke::new(0.5, ACCENT_SOFT));
                    painter.text(a + Vec2::new(2.0, 2.0), egui::Align2::LEFT_TOP, format!("{zone}"), egui::FontId::proportional(9.0), FAINT);
                }
                let mut nearest: Option<(f32, &str)> = None;
                for p in presets {
                    let at = to_screen(p.latitude, p.longitude);
                    painter.circle_filled(at, 3.0, ACCENT);
                    if let Some(hover) = response.hover_pos() {
                        let d = hover.distance(at);
                        if d < 12.0 && nearest.is_none_or(|(best, _)| d < best) {
                            nearest = Some((d, &p.id));
                        }
                    }
                }
                if let (Some(lat), Some(lon)) = current {
                    let at = to_screen(lat, lon);
                    painter.circle_stroke(at, 7.0, Stroke::new(2.0, DANGER));
                }
                if let Some((_, id)) = nearest
                    && let Some(p) = presets.iter().find(|p| p.id == id)
                {
                    let at = to_screen(p.latitude, p.longitude);
                    painter.text(at + Vec2::new(6.0, -6.0), egui::Align2::LEFT_BOTTOM, format!("{} – {}", p.city, p.state_uf), egui::FontId::proportional(11.0), TEXT);
                    if response.clicked() {
                        picked = Some(p.id.clone());
                    }
                }
                if let (Some(lat), Some(lon)) = current {
                    ui.label(RichText::new(format!("Local atual: {lat:.4}°, {lon:.4}° — {}", Crs::utm_for(lat, lon).label())).size(12.0).color(TEXT_2));
                }
                if let Some(city) = pending {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "O georreferenciamento tem coordenadas ou levantamento próprios. Trocar pelas coordenadas de {}?",
                            city.city
                        ))
                        .size(12.0)
                        .color(WARNING),
                    );
                    ui.horizontal(|ui| {
                        if ui.button(format!("Usar {}", city.city)).clicked() {
                            replace = Some(true);
                        }
                        if ui.button("Manter o meu").clicked() {
                            replace = Some(false);
                        }
                    });
                }
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Fechar").clicked() {
                        close = true;
                    }
                });
            });
        if let (Some(city), Some(choice)) = (pending, replace) {
            self.pending_city_georeference = None;
            if choice {
                let previous = self.project.clone();
                self.project.georeference_city(city, true, true);
                self.record_change(previous);
                self.message = format!("Georreferenciamento trocado para {}.", city.city);
            } else {
                self.message = "Georreferenciamento próprio mantido.".to_owned();
            }
        }
        if let Some(id) = picked {
            let previous = self.project.clone();
            match self.project.apply_site_preset(&id) {
                Ok(p) => {
                    let city = p.city.clone();
                    let georeference = self.project.georeference_city(p, true, false);
                    self.record_change(previous);
                    self.pending_city_georeference = None;
                    self.message = if georeference == CityGeoreference::KeptCustom {
                        self.pending_city_georeference = Some(id);
                        format!(
                            "Local da obra: {city}. Clima atualizado; o georreferenciamento tem coordenadas próprias e foi mantido."
                        )
                    } else {
                        format!("Local da obra: {city}. Clima e georreferenciamento atualizados.")
                    };
                }
                Err(e) => self.message = e,
            }
        }
        if close || response.should_close() {
            self.active_doc_dialog = DocDialog::None;
        }
    }
}
