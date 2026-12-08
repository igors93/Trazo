//! Terrain commands: creating the lot from typed dimensions, centring the
//! plan on it, subdividing it and detecting enclosed rooms.

use super::{FloorPlanApp, Selection};
use crate::domain::decimal::DecimalCommas;
use crate::domain::geometry::Point;

impl FloorPlanApp {
    pub(super) fn create_terrain_from_dimensions(&mut self) {
        let Some((width, height)) = self.terrain_dimensions() else {
            self.message = "Informe medidas válidas de pelo menos 0,25 m.".to_owned();
            return;
        };
        if !width.is_finite() || !height.is_finite() || width < 0.25 || height < 0.25 {
            self.message = "Informe medidas de pelo menos 0,25 m.".to_owned();
            return;
        }
        if let Some(terrain) = &self.project.terrain
            && (terrain.width() - width).abs() < 1e-4
            && (terrain.height() - height).abs() < 1e-4
        {
            return;
        }
        let previous = self.project.clone();
        let existing = self.project.terrain.as_ref().map(|terrain| terrain.id);
        let id = if let Some(id) = existing {
            self.project.resize_terrain(width, height);
            id
        } else {
            let origin = self
                .project
                .content_bounds()
                .map(|(min, max)| {
                    Point::new(
                        (min.x + max.x - width) / 2.0,
                        (min.y + max.y - height) / 2.0,
                    )
                })
                .unwrap_or(Point::new(0.0, 0.0));
            let Some(id) = self
                .project
                .set_terrain(origin, Point::new(origin.x + width, origin.y + height))
            else {
                return;
            };
            id
        };
        if !self.record_change(previous) {
            return;
        }
        self.set_selection(Some(Selection::Terrain(id)));
        self.fit_view_requested();
        self.message = format!(
            "Terreno {}: {:.2} m².",
            if existing.is_some() {
                "atualizado"
            } else {
                "criado"
            },
            width * height
        )
        .decimal_commas();
        if !self.project.content_inside_terrain() {
            self.message
                .push_str(" Há paredes fora do terreno; use Centralizar planta.");
        }
    }

    pub(super) fn center_content_on_terrain(&mut self) {
        let previous = self.project.clone();
        if self.project.center_content_on_terrain() {
            if !self.record_change(previous) {
                return;
            }
            self.fit_view_requested();
            self.message = "Planta centralizada no terreno.".to_owned();
        } else {
            self.message = "A planta precisa caber no terreno para ser centralizada.".to_owned();
        }
    }

    pub(super) fn detect_enclosed_rooms(&mut self) {
        let previous = self.project.clone();
        let count = self.project.create_rooms_from_enclosed_walls();
        if count > 0 {
            self.record_change(previous);
            self.message = format!(
                "{} {} detectado{} automaticamente.",
                count,
                if count == 1 { "ambiente" } else { "ambientes" },
                if count == 1 { "" } else { "s" }
            );
        } else {
            self.message = "Nenhum novo ambiente fechado foi encontrado.".to_owned();
        }
    }

    pub(super) fn subdivide_terrain(&mut self, vertical: bool) {
        let Some(terrain) = &self.project.terrain else {
            self.message = "Defina o terreno antes de desmembrar.".to_owned();
            return;
        };
        let margin = terrain.width().max(terrain.height()) + 1.0;
        let (a, b) = if vertical {
            let x = (terrain.min.x + terrain.max.x) / 2.0;
            (
                Point::new(x, terrain.min.y - margin),
                Point::new(x, terrain.max.y + margin),
            )
        } else {
            let y = (terrain.min.y + terrain.max.y) / 2.0;
            (
                Point::new(terrain.min.x - margin, y),
                Point::new(terrain.max.x + margin, y),
            )
        };
        let previous = self.project.clone();
        match self.project.subdivide_terrain(a, b) {
            Ok(_) => {
                self.record_change(previous);
                self.message =
                    "Terreno desmembrado em dois lotes com áreas conservadas.".to_owned();
            }
            Err(error) => self.message = error,
        }
    }

    pub(super) fn terrain_dimensions(&self) -> Option<(f64, f64)> {
        let parse = |value: &str| value.trim().replace(',', ".").parse::<f64>().ok();
        let (width, height) = (
            parse(&self.terrain_width_text)?,
            parse(&self.terrain_height_text)?,
        );
        (width.is_finite()
            && height.is_finite()
            && width >= 0.25
            && height >= 0.25
            && width <= 10000.0
            && height <= 10000.0)
            .then_some((width, height))
    }

    /// Imports a CSV or DXF topographic survey into `project.toposolid` with undo (4.4).
    #[allow(dead_code)]
    pub(super) fn import_topography_survey(&mut self, path: &std::path::Path) {
        let Ok(raw) = std::fs::read_to_string(path) else {
            self.message = format!("Não foi possível ler {}.", path.display());
            return;
        };
        let is_dxf = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("dxf"));
        let points = if is_dxf {
            crate::domain::toposolid::read_dxf(&raw)
        } else {
            crate::domain::toposolid::read_csv(&raw)
        };
        let points = match points {
            Ok(pts) => pts,
            Err(err) => {
                self.message = err;
                return;
            }
        };
        let previous = self.project.clone();
        let ref_m = points.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let topo = crate::domain::toposolid::Toposolid {
            points,
            interval_m: 0.5,
            major_every: 5,
            reference_m: if ref_m.is_finite() { ref_m } else { 0.0 },
            pads: Vec::new(),
        };
        let count = topo.points.len();
        self.project.toposolid = Some(topo);
        self.record_change(previous);
        self.view3d.invalidate_scene();
        self.message = format!("Levantamento topográfico importado ({count} pontos cotados).");
    }

    /// Adds a leveled building pad over the current building footprint and computes
    /// cut/fill earthwork volumes (*corte e aterro*) (4.4).
    #[allow(dead_code)]
    pub(super) fn add_building_pad_from_footprint(&mut self, elevation_m: f64) {
        let Some((min, max)) = self.project.content_bounds() else {
            self.message = "Desenhe paredes ou ambientes antes de gerar o platô.".to_owned();
            return;
        };
        let previous = self.project.clone();
        let Some(topo) = self.project.toposolid.as_mut() else {
            self.message =
                "Importe ou crie o terreno 3D (Toposolid) antes de lançar o platô.".to_owned();
            return;
        };
        let pad = crate::domain::toposolid::BuildingPad {
            id: 0,
            name: "Platô Edificação".to_owned(),
            outline: vec![
                Point::new(min.x - 0.5, min.y - 0.5),
                Point::new(max.x + 0.5, min.y - 0.5),
                Point::new(max.x + 0.5, max.y + 0.5),
                Point::new(min.x - 0.5, max.y + 0.5),
            ],
            elevation_m,
            retaining_wall: true,
            retaining_thickness_m: 0.25,
        };
        match topo.add_pad(pad).and_then(|_| topo.earthworks()) {
            Ok(ew) => {
                self.record_change(previous);
                self.view3d.invalidate_scene();
                self.message = format!(
                    "Platô criado (cota {:.2} m): corte {:.1} m³, aterro {:.1} m³, saldo {:+.1} m³.",
                    elevation_m, ew.cut_m3, ew.fill_m3, ew.net_m3
                )
                .decimal_commas();
            }
            Err(err) => self.message = err,
        }
    }
}
