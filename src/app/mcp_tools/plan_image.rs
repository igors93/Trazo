//! `imagem_da_planta`: the plan as a PNG, whole or cropped to a region,
//! an element or a review mark, with what an assistant needs to match what
//! it sees to the model: the project, floor and revision it shows, the
//! image's bounds on the plan, the transform from pixels to metres and the
//! elements in it with their pixel positions, optionally labelled on the
//! image by id.

use serde_json::{Value, json};

use super::{flag, from_model, number, round, text, to_model, xy};
use crate::app::FloorPlanApp;
use crate::domain::{element::Element, geometry::Point};
use crate::io::export;
use crate::mcp::ToolOutput;

/// The most elements an image lists.
const MAX_LISTED: usize = 300;

/// Every element of the open floor with the point it is found at: a
/// room's centre, a wall's midpoint, an opening's centre, an object's.
fn anchors(project: &crate::domain::model::Project) -> Vec<(Element, Point)> {
    let mut list = Vec::new();
    for room in &project.rooms {
        if let Some(centre) = project.room_centroid(room) {
            list.push((Element::Room(room.id), centre));
        }
    }
    for wall in &project.walls {
        list.push((Element::Wall(wall.id), wall.start.lerp(wall.end, 0.5)));
    }
    for opening in &project.openings {
        if let Some(wall) = project.walls.iter().find(|w| w.id == opening.wall_id) {
            list.push((Element::Opening(opening.id), wall.point_at(opening.t)));
        }
    }
    for fixture in &project.fixtures {
        list.push((Element::Fixture(fixture.id), fixture.center));
    }
    list
}

impl FloorPlanApp {
    /// The plan bounds (model coordinates) of `element` on the open floor.
    fn element_bounds(&self, element: Element) -> Option<(Point, Point)> {
        let project = &self.project;
        let span = |points: &[Point]| {
            let min = Point::new(
                points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
                points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
            );
            let max = Point::new(
                points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max),
                points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
            );
            (min, max)
        };
        match element {
            Element::Room(id) => project
                .rooms
                .iter()
                .find(|room| room.id == id)
                .and_then(|room| project.room_bounds(room)),
            Element::Wall(id) => project
                .walls
                .iter()
                .find(|wall| wall.id == id)
                .map(|wall| span(&[wall.start, wall.end])),
            Element::Opening(id) => {
                let opening = project.openings.iter().find(|o| o.id == id)?;
                let wall = project.walls.iter().find(|w| w.id == opening.wall_id)?;
                let half = opening.width() / 2.0 / wall.length().max(1e-6);
                Some(span(&[
                    wall.point_at((opening.t - half).max(0.0)),
                    wall.point_at((opening.t + half).min(1.0)),
                ]))
            }
            Element::Fixture(id) => project
                .fixtures
                .iter()
                .find(|fixture| fixture.id == id)
                .map(|fixture| fixture.bounds()),
            _ => None,
        }
    }

    /// The region `args` asks to crop to (model coordinates), if any.
    fn image_frame(&self, args: &Value) -> Result<Option<(Point, Point)>, String> {
        let margin = number(args, "margem_m")?.unwrap_or(1.0);
        if !(0.0..=50.0).contains(&margin) {
            return Err("'margem_m' deve ficar entre 0 e 50 m.".to_owned());
        }
        let grow = |(min, max): (Point, Point)| {
            (
                Point::new(min.x - margin, min.y - margin),
                Point::new(max.x + margin, max.y + margin),
            )
        };
        let asked = [
            args.get("regiao").is_some(),
            args.get("alvo_guid").is_some() || args.get("alvo_id").is_some(),
            args.get("marcacao_id").is_some(),
        ];
        if asked.iter().filter(|asked| **asked).count() > 1 {
            return Err(
                "Recorte por uma coisa só: 'regiao', 'alvo_guid'/'alvo_id' ou 'marcacao_id'."
                    .to_owned(),
            );
        }
        if let Some(region) = args.get("regiao") {
            let read = |key: &str| {
                number(region, key)?.ok_or_else(|| {
                    format!("Informe 'regiao.{key}' (metros, Y para cima): x1, y1, x2, y2.")
                })
            };
            let (a, b) = (
                to_model(read("x1")?, read("y1")?),
                to_model(read("x2")?, read("y2")?),
            );
            let min = Point::new(a.x.min(b.x), a.y.min(b.y));
            let max = Point::new(a.x.max(b.x), a.y.max(b.y));
            if max.x - min.x < 0.1 || max.y - min.y < 0.1 {
                return Err("A região precisa de pelo menos 10 cm de cada lado.".to_owned());
            }
            return Ok(Some((min, max)));
        }
        if asked[1] {
            let id = match text(args, "alvo_guid") {
                Some(raw) => self
                    .project
                    .resolve_element_ref(&raw)
                    .ok_or_else(|| format!("Nenhum elemento tem o GUID '{raw}'."))?,
                None => super::element_id(args, "alvo_id")?,
            };
            let element = self.find_element(id).map_err(|_| {
                format!(
                    "O elemento {id} não está no pavimento ativo; ative o pavimento dele antes."
                )
            })?;
            let bounds = self
                .element_bounds(element)
                .ok_or_else(|| format!("O elemento {id} não tem extensão na planta."))?;
            return Ok(Some(grow(bounds)));
        }
        if args.get("marcacao_id").is_some() {
            let id = super::element_id(args, "marcacao_id")?;
            let markup = self
                .project
                .markups
                .iter()
                .find(|markup| markup.id == id)
                .ok_or_else(|| format!("Não há marcação M{id} neste pavimento."))?;
            return Ok(Some(grow(markup.bounds())));
        }
        Ok(None)
    }

    pub(super) fn tool_plan_image(&mut self, args: &Value) -> Result<ToolOutput, String> {
        let side = number(args, "tamanho_max")?
            .unwrap_or(1024.0)
            .clamp(256.0, 2048.0);
        let discipline = match text(args, "disciplina") {
            Some(raw) => crate::domain::discipline::Discipline::from_key(&raw).ok_or(
                "'disciplina' deve ser tudo, arquitetura, eletrica, hidraulica, estrutura ou fundacoes.",
            )?,
            None => self.discipline,
        };
        let view = if discipline == self.discipline {
            self.active_export_view()
        } else {
            export::ExportView::for_discipline(&self.project, discipline)
        };
        let frame = self.image_frame(args)?;
        let mut preview_project = self.project.clone();
        preview_project.markup_settings.export = args
            .get("incluir_marcacoes")
            .map(|_| flag(args, "incluir_marcacoes"))
            .unwrap_or(true);
        let inside = |point: Point| {
            frame.is_none_or(|(min, max)| {
                point.x >= min.x && point.x <= max.x && point.y >= min.y && point.y <= max.y
            })
        };
        let all = anchors(&self.project);
        let labels: Vec<(Point, String)> = if flag(args, "referencias") {
            all.iter()
                .filter(|(_, at)| inside(*at))
                .map(|(element, at)| (*at, format!("#{}", element.id())))
                .collect()
        } else {
            Vec::new()
        };
        let (png, placed) =
            export::png_preview_framed(&preview_project, &view, side as u32, frame, &labels)?;
        let (width, height) = (f64::from(placed.width_px), f64::from(placed.height_px));
        let visible: Vec<Value> = all
            .iter()
            .filter_map(|(element, at)| {
                let (px, py) = placed.pixel(*at);
                ((0.0..=width).contains(&px) && (0.0..=height).contains(&py)).then(|| {
                    let mut value = super::receipts::element_json(&self.project, *element);
                    if let Value::Object(map) = &mut value {
                        let (x, y) = from_model(*at);
                        map.insert("x".to_owned(), json!(round(x)));
                        map.insert("y".to_owned(), json!(round(y)));
                        map.insert("px".to_owned(), json!(px.round()));
                        map.insert("py".to_owned(), json!(py.round()));
                    }
                    value
                })
            })
            .collect();
        let shown = visible.len();
        let listed = shown.min(MAX_LISTED);
        let top_left = placed.plan_point(0.0, 0.0);
        let bottom_right = placed.plan_point(width, height);
        let (origin_x, origin_y) = from_model(top_left);
        let data = json!({
            "contexto": self.edit_context(),
            "imagem": {
                "largura_px": placed.width_px,
                "altura_px": placed.height_px,
                "disciplina": discipline.key(),
                "recorte": frame.is_some(),
                "referencias": !labels.is_empty(),
            },
            "limites": {
                "min": xy(Point::new(top_left.x, bottom_right.y)),
                "max": xy(Point::new(bottom_right.x, top_left.y)),
            },
            "transformacao": {
                "px_por_m": (placed.pixels_per_meter * 1000.0).round() / 1000.0,
                "origem": { "x": round(origin_x), "y": round(origin_y) },
                "formula": "x = origem.x + px / px_por_m; y = origem.y - py / px_por_m (metros, Y para cima; pixel (0,0) no canto superior esquerdo)",
            },
            "elementos": visible.into_iter().take(MAX_LISTED).collect::<Vec<_>>(),
            "elementos_omitidos": shown - listed,
        });
        let text = format!(
            "Imagem da planta \"{}\" (vista {}{}) com {} cômodos, {} paredes e {} aberturas; {} elemento(s) visíveis listados com posição em pixels{}.",
            self.project.name,
            discipline.label().to_lowercase(),
            if frame.is_some() { ", recortada" } else { "" },
            self.project.rooms.len(),
            self.project.walls.len(),
            self.project.openings.len(),
            listed,
            if labels.is_empty() {
                ""
            } else {
                "; rótulos #id desenhados na imagem"
            }
        );
        Ok(ToolOutput::ok(text).with_image(png).with_structured(data))
    }
}
