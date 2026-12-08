//! CAD layers with colour, line weight (mm), line type, visibility and lock.

use serde::{Deserialize, Serialize};

use super::{
    drawing::Drawing,
    model::{Project, Wall},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineType {
    #[default]
    Solid,
    Dashed,
    DashDot,
    Dotted,
}

impl LineType {
    pub const ALL: [LineType; 4] = [
        LineType::Solid,
        LineType::Dashed,
        LineType::DashDot,
        LineType::Dotted,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LineType::Solid => "Contínua",
            LineType::Dashed => "Tracejada",
            LineType::DashDot => "Traço-ponto",
            LineType::Dotted => "Pontilhada",
        }
    }

    pub fn svg_dasharray(self) -> Option<&'static str> {
        match self {
            LineType::Solid => None,
            LineType::Dashed => Some("10 6"),
            LineType::DashDot => Some("16 5 3 5"),
            LineType::Dotted => Some("2 5"),
        }
    }

    #[allow(dead_code)]
    pub fn svg_dasharray_mm(self) -> Option<&'static str> {
        match self {
            LineType::Solid => None,
            LineType::Dashed => Some("2.5 1.5"),
            LineType::DashDot => Some("4.0 1.2 0.8 1.2"),
            LineType::Dotted => Some("0.5 1.2"),
        }
    }

    pub fn screen_dash_gap(self) -> Option<(f32, f32)> {
        match self {
            LineType::Solid => None,
            LineType::Dashed => Some((8.0, 5.0)),
            LineType::DashDot => Some((12.0, 4.0)),
            LineType::Dotted => Some((2.0, 4.0)),
        }
    }
}

/// Built-in semantic layer categories used as defaults for architectural items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerCategory {
    Terrain,
    Walls,
    Openings,
    Rooms,
    Fixtures,
    Drawings,
    Dimensions,
    Annotations,
    /// Electrical devices: outlets, switches, lights, panel.
    Electrical,
    /// Columns, beams, slabs and footings (the formwork plan).
    Structure,
    /// Water, sewage, rain and gas (#96).
    Plumbing,
}

/// High-level filter groups for organizing CAD layers in the layer manager.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayerGroup {
    #[default]
    All,
    Architecture,
    Documentation,
    Engineering,
    Custom,
}

impl LayerGroup {
    pub const ALL: [LayerGroup; 5] = [
        LayerGroup::All,
        LayerGroup::Architecture,
        LayerGroup::Documentation,
        LayerGroup::Engineering,
        LayerGroup::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Todas",
            Self::Architecture => "Arquitetura",
            Self::Documentation => "Documentação",
            Self::Engineering => "Engenharia",
            Self::Custom => "Personalizadas",
        }
    }

    pub fn matches(self, layer: &Layer) -> bool {
        match self {
            Self::All => true,
            Self::Architecture => matches!(
                layer.category,
                Some(
                    LayerCategory::Terrain
                        | LayerCategory::Walls
                        | LayerCategory::Openings
                        | LayerCategory::Rooms
                        | LayerCategory::Fixtures
                )
            ),
            Self::Documentation => matches!(
                layer.category,
                Some(
                    LayerCategory::Drawings
                        | LayerCategory::Dimensions
                        | LayerCategory::Annotations
                )
            ),
            Self::Engineering => matches!(
                layer.category,
                Some(
                    LayerCategory::Electrical | LayerCategory::Structure | LayerCategory::Plumbing
                )
            ),
            Self::Custom => layer.category.is_none(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: u64,
    pub name: String,
    pub color: [u8; 3],
    /// Technical pen weight in millimetres (e.g. 0.13, 0.18, 0.25, 0.35, 0.50).
    pub line_weight_mm: f64,
    #[serde(default)]
    pub line_type: LineType,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<LayerCategory>,
}

fn default_true() -> bool {
    true
}

impl Layer {
    pub fn hex_color(&self) -> String {
        let [r, g, b] = self.color;
        format!("#{r:02x}{g:02x}{b:02x}")
    }

    pub fn screen_stroke_width(&self) -> f32 {
        (self.line_weight_mm as f32 * 6.5).clamp(0.8, 4.5)
    }
}

/// Standard architectural layers aligned with Brazilian CAD practice.
pub fn default_layers() -> Vec<Layer> {
    vec![
        Layer {
            id: 1,
            name: "Terreno".to_owned(),
            color: [94, 139, 191],
            line_weight_mm: 0.25,
            line_type: LineType::DashDot,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Terrain),
        },
        Layer {
            id: 2,
            name: "Paredes".to_owned(),
            color: [29, 40, 54],
            line_weight_mm: 0.35,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Walls),
        },
        Layer {
            id: 3,
            name: "Aberturas".to_owned(),
            color: [40, 120, 210],
            line_weight_mm: 0.20,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Openings),
        },
        Layer {
            id: 4,
            name: "Cômodos".to_owned(),
            color: [142, 174, 212],
            line_weight_mm: 0.15,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Rooms),
        },
        Layer {
            id: 5,
            name: "Mobiliário".to_owned(),
            color: [59, 78, 99],
            line_weight_mm: 0.18,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Fixtures),
        },
        Layer {
            id: 6,
            name: "Desenho 2D".to_owned(),
            color: [28, 43, 60],
            line_weight_mm: 0.20,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Drawings),
        },
        Layer {
            id: 7,
            name: "Cotas".to_owned(),
            color: [98, 116, 137],
            line_weight_mm: 0.13,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Dimensions),
        },
        Layer {
            id: 8,
            name: "Anotações".to_owned(),
            color: [28, 43, 60],
            line_weight_mm: 0.18,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Annotations),
        },
        Layer {
            id: 9,
            name: "Instalações elétricas".to_owned(),
            color: [200, 40, 40],
            line_weight_mm: 0.18,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Electrical),
        },
        Layer {
            id: 10,
            name: "Estrutura".to_owned(),
            color: [0, 105, 92],
            line_weight_mm: 0.25,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Structure),
        },
        Layer {
            id: 11,
            name: "Instalações hidrossanitárias".to_owned(),
            color: [31, 111, 209],
            line_weight_mm: 0.25,
            line_type: LineType::Solid,
            visible: true,
            locked: false,
            category: Some(LayerCategory::Plumbing),
        },
    ]
}

impl Project {
    pub fn ensure_default_layers(&mut self) {
        if self.layers.is_empty() {
            self.layers = default_layers();
            return;
        }
        let defaults = default_layers();
        for def in defaults {
            if let Some(cat) = def.category
                && !self.layers.iter().any(|l| l.category == Some(cat))
            {
                let id = self.layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
                let mut layer = def;
                layer.id = id;
                self.layers.push(layer);
            }
        }
    }

    pub fn layer(&self, id: u64) -> Option<&Layer> {
        self.layers.iter().find(|layer| layer.id == id)
    }

    pub fn layer_for_category(&self, category: LayerCategory) -> Option<&Layer> {
        self.layers
            .iter()
            .find(|layer| layer.category == Some(category))
    }

    pub fn category_visible(&self, category: LayerCategory) -> bool {
        self.layer_for_category(category)
            .map(|layer| layer.visible)
            .unwrap_or(true)
    }

    /// The layer category a fixture belongs to: electrical devices have a
    /// layer of their own, so the electrical plan shows on its own.
    pub fn fixture_category(fixture: &super::fixtures::Fixture) -> LayerCategory {
        if fixture.kind.is_electrical() {
            LayerCategory::Electrical
        } else if fixture.kind.is_structural() {
            LayerCategory::Structure
        } else {
            LayerCategory::Fixtures
        }
    }

    pub fn category_locked(&self, category: LayerCategory) -> bool {
        self.layer_for_category(category)
            .map(|layer| layer.locked)
            .unwrap_or(false)
    }

    pub fn effective_wall_layer(&self, wall: &Wall) -> Option<&Layer> {
        wall.layer_id
            .and_then(|id| self.layer(id))
            .or_else(|| self.layer_for_category(LayerCategory::Walls))
    }

    pub fn effective_drawing_layer(&self, drawing: &Drawing) -> Option<&Layer> {
        drawing
            .layer_id
            .and_then(|id| self.layer(id))
            .or_else(|| self.layer_for_category(LayerCategory::Drawings))
    }

    pub fn is_wall_visible(&self, wall: &Wall) -> bool {
        self.effective_wall_layer(wall)
            .map(|layer| layer.visible)
            .unwrap_or(true)
    }

    pub fn is_wall_locked(&self, wall: &Wall) -> bool {
        self.effective_wall_layer(wall)
            .map(|layer| layer.locked)
            .unwrap_or(false)
    }

    pub fn is_drawing_visible(&self, drawing: &Drawing) -> bool {
        self.effective_drawing_layer(drawing)
            .map(|layer| layer.visible)
            .unwrap_or(true)
    }

    pub fn effective_note_layer(&self, note: &super::notes::AnnotationNote) -> Option<&Layer> {
        note.layer_id
            .and_then(|id| self.layer(id))
            .or_else(|| self.layer_for_category(LayerCategory::Annotations))
    }

    /// Whether a text, callout or symbol shows: the layer it was placed on
    /// rules, as for walls and drawings, so hiding that layer hides it.
    pub fn is_note_visible(&self, note: &super::notes::AnnotationNote) -> bool {
        self.effective_note_layer(note)
            .map(|layer| layer.visible)
            .unwrap_or(true)
    }

    pub fn is_drawing_locked(&self, drawing: &Drawing) -> bool {
        self.effective_drawing_layer(drawing)
            .map(|layer| layer.locked)
            .unwrap_or(false)
    }

    pub fn add_layer(
        &mut self,
        name: &str,
        color: [u8; 3],
        line_weight_mm: f64,
        line_type: LineType,
    ) -> Result<u64, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Informe um nome para a camada.".to_owned());
        }
        if !line_weight_mm.is_finite() || !(0.05..=2.0).contains(&line_weight_mm) {
            return Err("A espessura da linha deve ficar entre 0,05 mm e 2,00 mm.".to_owned());
        }
        if self
            .layers
            .iter()
            .any(|l| l.name.eq_ignore_ascii_case(name))
        {
            return Err(format!("Já existe uma camada chamada \"{name}\"."));
        }
        let id = self.layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
        self.layers.push(Layer {
            id,
            name: name.to_owned(),
            color,
            line_weight_mm,
            line_type,
            visible: true,
            locked: false,
            category: None,
        });
        Ok(id)
    }

    pub fn update_layer(
        &mut self,
        id: u64,
        name: &str,
        color: [u8; 3],
        line_weight_mm: f64,
        line_type: LineType,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Informe um nome para a camada.".to_owned());
        }
        if !line_weight_mm.is_finite() || !(0.05..=2.0).contains(&line_weight_mm) {
            return Err("A espessura da linha deve ficar entre 0,05 mm e 2,00 mm.".to_owned());
        }
        let layer = self
            .layers
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or("Camada não encontrada.")?;
        layer.name = name.to_owned();
        layer.color = color;
        layer.line_weight_mm = line_weight_mm;
        layer.line_type = line_type;
        Ok(())
    }

    pub fn toggle_layer_visibility(&mut self, id: u64) -> bool {
        if let Some(layer) = self.layers.iter_mut().find(|l| l.id == id) {
            layer.visible = !layer.visible;
            return true;
        }
        false
    }

    pub fn toggle_layer_lock(&mut self, id: u64) -> bool {
        if let Some(layer) = self.layers.iter_mut().find(|l| l.id == id) {
            layer.locked = !layer.locked;
            return true;
        }
        false
    }

    pub fn delete_layer(&mut self, id: u64) -> Result<(), String> {
        let Some(pos) = self.layers.iter().position(|l| l.id == id) else {
            return Err("Camada não encontrada.".to_owned());
        };
        if self.layers[pos].category.is_some() {
            return Err("As camadas padrão do projeto não podem ser excluídas.".to_owned());
        }
        self.layers.remove(pos);
        for wall in &mut self.walls {
            if wall.layer_id == Some(id) {
                wall.layer_id = None;
            }
        }
        for drawing in &mut self.drawings {
            if drawing.layer_id == Some(id) {
                drawing.layer_id = None;
            }
        }
        // Left pointing at the deleted id, notes and runs would be adopted by
        // the next layer made, which takes the same id (the highest plus one).
        for note in &mut self.notes {
            if note.layer_id == Some(id) {
                note.layer_id = None;
            }
        }
        for run in &mut self.runs {
            if run.layer_id == Some(id) {
                run.layer_id = None;
            }
        }
        if self.active_layer_id == Some(id) {
            self.active_layer_id = None;
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn set_wall_layer(&mut self, wall_id: u64, layer_id: Option<u64>) -> Result<(), String> {
        if let Some(lid) = layer_id
            && self.layer(lid).is_none()
        {
            return Err("Camada não encontrada.".to_owned());
        }
        let wall = self
            .walls
            .iter_mut()
            .find(|w| w.id == wall_id)
            .ok_or("Parede não encontrada.")?;
        wall.layer_id = layer_id;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn set_drawing_layer(
        &mut self,
        drawing_id: u64,
        layer_id: Option<u64>,
    ) -> Result<(), String> {
        if let Some(lid) = layer_id
            && self.layer(lid).is_none()
        {
            return Err("Camada não encontrada.".to_owned());
        }
        let drawing = self
            .drawings
            .iter_mut()
            .find(|d| d.id == drawing_id)
            .ok_or("Desenho não encontrado.")?;
        drawing.layer_id = layer_id;
        Ok(())
    }

    /// Resolves the effective layer ID of an architectural or CAD element.
    pub fn layer_id_of_element(&self, element: super::element::Element) -> Option<u64> {
        use super::element::Element;
        let fallback_cat = match element {
            Element::Wall(id) => {
                if let Some(lid) = self
                    .walls
                    .iter()
                    .find(|w| w.id == id)
                    .and_then(|w| w.layer_id)
                {
                    return Some(lid);
                }
                LayerCategory::Walls
            }
            Element::Drawing(id) => {
                if let Some(lid) = self
                    .drawings
                    .iter()
                    .find(|d| d.id == id)
                    .and_then(|d| d.layer_id)
                {
                    return Some(lid);
                }
                LayerCategory::Drawings
            }
            Element::Room(_) => LayerCategory::Rooms,
            Element::Opening(_) => LayerCategory::Openings,
            Element::Terrain(_) => LayerCategory::Terrain,
            Element::Fixture(id) => {
                if let Some(f) = self.fixtures.iter().find(|f| f.id == id) {
                    if f.kind.is_electrical() {
                        LayerCategory::Electrical
                    } else if f.kind.is_structural() {
                        LayerCategory::Structure
                    } else {
                        LayerCategory::Fixtures
                    }
                } else {
                    LayerCategory::Fixtures
                }
            }
            Element::Run(id) => {
                if let Some(run) = self.runs.iter().find(|r| r.id == id) {
                    use super::runs::RunKind;
                    match run.kind {
                        RunKind::Beam | RunKind::StripFooting => LayerCategory::Structure,
                        RunKind::Pipe | RunKind::Duct => LayerCategory::Plumbing,
                        _ => LayerCategory::Electrical,
                    }
                } else {
                    LayerCategory::Plumbing
                }
            }
        };
        self.layers
            .iter()
            .find(|l| l.category == Some(fallback_cat))
            .map(|l| l.id)
    }

    /// Isolates `layer_id` (shows it and hides every other layer); returns how many layers were hidden.
    pub fn isolate_layer(&mut self, layer_id: u64) -> Result<usize, String> {
        if self.layer(layer_id).is_none() {
            return Err("Camada não encontrada.".to_owned());
        }
        let mut hidden = 0usize;
        for layer in &mut self.layers {
            if layer.id == layer_id {
                layer.visible = true;
            } else if layer.visible {
                layer.visible = false;
                hidden += 1;
            }
        }
        Ok(hidden)
    }

    /// Hides `layer_id`.
    pub fn hide_layer(&mut self, layer_id: u64) -> Result<(), String> {
        let layer = self
            .layers
            .iter_mut()
            .find(|l| l.id == layer_id)
            .ok_or_else(|| "Camada não encontrada.".to_owned())?;
        layer.visible = false;
        Ok(())
    }

    /// Makes every layer in the project visible; returns how many were previously hidden.
    pub fn show_all_layers(&mut self) -> usize {
        let mut restored = 0usize;
        for layer in &mut self.layers {
            if !layer.visible {
                layer.visible = true;
                restored += 1;
            }
        }
        restored
    }

    /// Sets the active layer assigned to newly created entities (`None` = semantic default).
    pub fn set_active_layer(&mut self, layer_id: Option<u64>) -> Result<(), String> {
        if let Some(lid) = layer_id
            && self.layer(lid).is_none()
        {
            return Err("Camada não encontrada.".to_owned());
        }
        self.active_layer_id = layer_id;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{drawing::Shape, geometry::Point};

    #[test]
    fn default_layers_support_visibility_lock_custom_layers_and_assignment() {
        let mut project = Project::default();
        assert_eq!(project.layers.len(), 11);
        assert!(project.category_visible(LayerCategory::Walls));
        assert!(!project.category_locked(LayerCategory::Walls));

        // Add a custom layer and assign a drawing and wall to it.
        let electric = project
            .add_layer("Elétrica", [210, 60, 45], 0.25, LineType::Dashed)
            .unwrap();
        assert!(
            project
                .add_layer("Elétrica", [0, 0, 0], 0.2, LineType::Solid)
                .is_err()
        );
        assert!(
            project
                .add_layer("Vazia", [0, 0, 0], 5.0, LineType::Solid)
                .is_err()
        );

        let wall_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let draw_id = project
            .add_drawing(Shape::Line {
                start: Point::new(0.0, 1.0),
                end: Point::new(3.0, 1.0),
            })
            .unwrap();

        project.set_wall_layer(wall_id, Some(electric)).unwrap();
        project.set_drawing_layer(draw_id, Some(electric)).unwrap();
        assert!(project.is_wall_visible(&project.walls[0]));
        assert!(!project.is_drawing_locked(&project.drawings[0]));

        project.toggle_layer_visibility(electric);
        project.toggle_layer_lock(electric);
        assert!(!project.is_wall_visible(&project.walls[0]));
        assert!(project.is_drawing_locked(&project.drawings[0]));

        // Built-in layers cannot be deleted; custom layers clean up references on deletion.
        assert!(project.delete_layer(1).is_err());
        project.delete_layer(electric).unwrap();
        assert_eq!(project.walls[0].layer_id, None);
        assert_eq!(project.drawings[0].layer_id, None);
        assert!(project.is_wall_visible(&project.walls[0]));
    }

    #[test]
    fn notes_on_a_deleted_layer_are_not_adopted_by_the_next_one() {
        use crate::domain::notes::NoteKind;
        let mut project = Project::default();
        let site = project
            .add_layer("Obra", [0, 0, 0], 0.2, LineType::Solid)
            .unwrap();
        project.active_layer_id = Some(site);
        project
            .add_note(Point::new(1.0, 1.0), "Local da escada", NoteKind::Text)
            .unwrap();

        project.delete_layer(site).unwrap();
        // The next layer takes the same id; hiding it must not hide the note.
        let next = project
            .add_layer("Rascunho", [0, 0, 0], 0.2, LineType::Solid)
            .unwrap();
        assert_eq!(next, site);
        project.toggle_layer_visibility(next);

        assert_eq!(project.notes[0].layer_id, None);
        assert!(project.is_note_visible(&project.notes[0]));
    }

    #[test]
    fn layer_isolate_hide_show_all_active_and_group_filters_work() {
        use crate::domain::element::Element;
        let mut project = Project::default();
        let wall_id = project
            .add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0))
            .unwrap();
        let wall_layer = project.layer_id_of_element(Element::Wall(wall_id)).unwrap();

        let hidden = project.isolate_layer(wall_layer).unwrap();
        assert_eq!(hidden, project.layers.len() - 1);
        assert!(project.layer(wall_layer).unwrap().visible);
        assert!(!project.category_visible(LayerCategory::Dimensions));

        let restored = project.show_all_layers();
        assert_eq!(restored, hidden);
        assert!(project.category_visible(LayerCategory::Dimensions));

        project.hide_layer(wall_layer).unwrap();
        assert!(!project.layer(wall_layer).unwrap().visible);
        project.show_all_layers();

        let custom = project
            .add_layer(
                "Mobiliário Sob Medida",
                [120, 80, 40],
                0.20,
                LineType::Solid,
            )
            .unwrap();
        project.set_active_layer(Some(custom)).unwrap();
        assert_eq!(project.active_layer_id, Some(custom));
        assert!(LayerGroup::Custom.matches(project.layer(custom).unwrap()));
        assert!(!LayerGroup::Architecture.matches(project.layer(custom).unwrap()));
        assert!(LayerGroup::Architecture.matches(project.layer(wall_layer).unwrap()));
        assert!(project.set_active_layer(Some(99_999)).is_err());
    }
}
