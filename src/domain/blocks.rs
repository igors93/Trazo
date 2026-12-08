//! Reusable user-authored CAD blocks with structured attributes (#43).
//!
//! A `BlockDefinition` captures any selection of walls, fixtures and drawings
//! normalized around an insertion anchor together with named attributes
//! (code, manufacturer, finish, power, notes). Blocks can live inside a
//! project or in the user's shared personal library and be inserted multiple
//! times with independent per-instance attribute values.

use serde::{Deserialize, Serialize};

use super::{
    element::Element,
    geometry::Point,
    model::{Fragment, Project},
    transform::Transform,
};

/// A named attribute schema attached to a reusable block definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockAttribute {
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub default_value: String,
}

impl BlockAttribute {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        default_value: impl Into<String>,
    ) -> Self {
        let key = key.into().trim().to_uppercase();
        let label_raw = label.into();
        let label = if label_raw.trim().is_empty() {
            key.clone()
        } else {
            label_raw.trim().to_owned()
        };
        Self {
            key,
            label,
            default_value: default_value.into().trim().to_owned(),
        }
    }
}

/// Reusable CAD block definition containing normalized geometry and attributes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockDefinition {
    pub id: u64,
    pub name: String,
    #[serde(default = "default_block_category")]
    pub category: String,
    #[serde(default)]
    pub description: String,
    pub fragment: Fragment,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<BlockAttribute>,
    /// Optional named visibility states for dynamic blocks (e.g. "Padrão", "Simplificado").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visibility_states: Vec<String>,
}

fn default_block_category() -> String {
    "Blocos".to_owned()
}

impl BlockDefinition {
    /// Returns the `(width, height)` span of the block's geometry in metres.
    pub fn size_m(&self) -> (f64, f64) {
        self.fragment
            .bounds()
            .map(|(min, max)| ((max.x - min.x).abs(), (max.y - min.y).abs()))
            .unwrap_or((0.0, 0.0))
    }

    pub fn element_count(&self) -> usize {
        self.fragment.walls.len()
            + self.fragment.openings.len()
            + self.fragment.fixtures.len()
            + self.fragment.drawings.len()
    }
}

fn default_scale_one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    (*v - 1.0).abs() < 1e-6
}

fn is_zero_deg(v: &f64) -> bool {
    v.abs() < 1e-6
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// A placed instance of a `BlockDefinition` inside a project, with its own
/// attribute values, dynamic parameters (stretch, flip, rotation, visibility),
/// and references to the inserted elements.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockInstance {
    pub id: u64,
    pub block_id: u64,
    pub block_name: String,
    pub origin: Point,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<Element>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<(String, String)>,
    /// Parametric X stretch factor (1.0 = original width).
    #[serde(default = "default_scale_one", skip_serializing_if = "is_one")]
    pub scale_x: f64,
    /// Parametric Y stretch factor (1.0 = original depth).
    #[serde(default = "default_scale_one", skip_serializing_if = "is_one")]
    pub scale_y: f64,
    /// Rotation angle in degrees around `origin`.
    #[serde(default, skip_serializing_if = "is_zero_deg")]
    pub rotation_deg: f64,
    /// Mirror horizontally across local Y axis.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_x: bool,
    /// Mirror vertically across local X axis.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_y: bool,
    /// Active visibility state name (empty = default).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub visibility_state: String,
}

impl BlockInstance {
    #[allow(dead_code)]
    pub fn attribute_value(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}

impl Project {
    /// Creates a reusable `BlockDefinition` from the given project elements,
    /// normalizing their coordinates so the block's centre sits at `(0, 0)`.
    pub fn define_block_from_elements(
        &mut self,
        name: &str,
        category: &str,
        description: &str,
        elements: &[Element],
        attributes: Vec<BlockAttribute>,
    ) -> Result<BlockDefinition, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Informe um nome para o bloco.".to_owned());
        }
        let mut fragment = self.fragment(elements);
        if fragment.is_empty() {
            return Err(
                "Selecione ao menos uma parede, móvel ou desenho para criar o bloco.".to_owned(),
            );
        }
        if let Some(center) = fragment.center() {
            let _ = fragment.transform(&Transform::Translate(Point::new(-center.x, -center.y)));
        }
        let id = self.blocks.iter().map(|b| b.id).max().unwrap_or(0) + 1;
        let block = BlockDefinition {
            id,
            name: trimmed.to_owned(),
            category: if category.trim().is_empty() {
                default_block_category()
            } else {
                category.trim().to_owned()
            },
            description: description.trim().to_owned(),
            fragment,
            attributes: attributes
                .into_iter()
                .filter(|a| !a.key.trim().is_empty())
                .collect(),
            visibility_states: Vec::new(),
        };
        self.blocks.push(block.clone());
        Ok(block)
    }

    /// Inserts a `BlockDefinition` (either project-local or from the shared
    /// personal library) at `position`, grouping its inserted elements and
    /// recording a `BlockInstance` with per-instance attribute values.
    pub fn insert_block(
        &mut self,
        block: &BlockDefinition,
        position: Point,
        overrides: &[(String, String)],
    ) -> Result<u64, String> {
        if block.fragment.is_empty() {
            return Err("O bloco selecionado não possui geometria.".to_owned());
        }
        let moved = block
            .fragment
            .transformed(&Transform::Translate(position))?;
        let members = self.insert_fragment(&moved)?;
        if members.len() >= 2 {
            let _ = self.group_elements(&members, &block.name);
        }

        // Resolve final attributes: start from definition defaults, apply overrides.
        let mut resolved: Vec<(String, String)> = block
            .attributes
            .iter()
            .map(|attr| {
                let value = overrides
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&attr.key))
                    .map(|(_, v)| v.trim().to_owned())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| attr.default_value.clone());
                (attr.key.clone(), value)
            })
            .collect();
        for (k, v) in overrides {
            let key = k.trim().to_uppercase();
            if !key.is_empty() && !resolved.iter().any(|(rk, _)| rk.eq_ignore_ascii_case(&key)) {
                resolved.push((key, v.trim().to_owned()));
            }
        }

        let id = self.block_instances.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        let default_state = block.visibility_states.first().cloned().unwrap_or_default();
        self.block_instances.push(BlockInstance {
            id,
            block_id: block.id,
            block_name: block.name.clone(),
            origin: position.rounded(),
            members,
            attributes: resolved,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
            visibility_state: default_state,
        });
        Ok(id)
    }

    /// Applies a `BlockInstance`'s dynamic transform (non-uniform stretch X/Y,
    /// flip X/Y, rotation, translation to `origin`) to a normalized fragment.
    fn materialize_block_fragment(
        fragment: &Fragment,
        origin: Point,
        scale_x: f64,
        scale_y: f64,
        rotation_deg: f64,
        flip_x: bool,
        flip_y: bool,
    ) -> Result<Fragment, String> {
        let mut out = fragment.clone();
        let sx = scale_x.clamp(0.1, 20.0);
        let sy = scale_y.clamp(0.1, 20.0);
        // Apply non-uniform stretch + flips in local normalized coordinates around (0, 0).
        if (sx - 1.0).abs() > 1e-6 || (sy - 1.0).abs() > 1e-6 || flip_x || flip_y {
            let fx = if flip_x { -sx } else { sx };
            let fy = if flip_y { -sy } else { sy };
            let map_pt = |p: Point| Point::new(p.x * fx, p.y * fy).rounded();
            for wall in &mut out.walls {
                wall.start = map_pt(wall.start);
                wall.end = map_pt(wall.end);
            }
            for fixture in &mut out.fixtures {
                fixture.center = map_pt(fixture.center);
                fixture.width = (fixture.width * sx).max(0.05);
                fixture.depth = (fixture.depth * sy).max(0.05);
            }
            for drawing in &mut out.drawings {
                match &mut drawing.shape {
                    super::drawing::Shape::Line { start, end } => {
                        *start = map_pt(*start);
                        *end = map_pt(*end);
                    }
                    super::drawing::Shape::Polyline { points, .. }
                    | super::drawing::Shape::Spline { points, .. } => {
                        for p in points.iter_mut() {
                            *p = map_pt(*p);
                        }
                    }
                    super::drawing::Shape::Circle { center, radius } => {
                        *center = map_pt(*center);
                        *radius = (*radius * (sx + sy) * 0.5).max(1e-3);
                    }
                    super::drawing::Shape::Arc { center, radius, .. } => {
                        *center = map_pt(*center);
                        *radius = (*radius * (sx + sy) * 0.5).max(1e-3);
                    }
                    super::drawing::Shape::Ellipse { center, rx, ry, .. } => {
                        *center = map_pt(*center);
                        *rx = (*rx * sx).max(1e-3);
                        *ry = (*ry * sy).max(1e-3);
                    }
                    super::drawing::Shape::PointMarker { position } => {
                        *position = map_pt(*position);
                    }
                    super::drawing::Shape::ConstructionLine { origin: o, .. } => {
                        *o = map_pt(*o);
                    }
                }
            }
        }
        if rotation_deg.abs() > 1e-6 {
            out = out.transformed(&Transform::rotate_degrees(Point::ORIGIN, rotation_deg))?;
        }
        out.transformed(&Transform::Translate(origin))
    }

    /// Rebuilds one placed block instance's live elements from its `BlockDefinition`
    /// and its current dynamic parameters (stretch, flip, rotation, origin).
    pub fn rebuild_block_instance(&mut self, instance_id: u64) -> Result<(), String> {
        let instance = self
            .block_instances
            .iter()
            .find(|i| i.id == instance_id)
            .cloned()
            .ok_or_else(|| "Instância de bloco não encontrada.".to_owned())?;
        let def = self
            .blocks
            .iter()
            .find(|b| b.id == instance.block_id)
            .cloned()
            .ok_or_else(|| "Definição do bloco não encontrada no projeto.".to_owned())?;
        let moved = Self::materialize_block_fragment(
            &def.fragment,
            instance.origin,
            instance.scale_x,
            instance.scale_y,
            instance.rotation_deg,
            instance.flip_x,
            instance.flip_y,
        )?;
        let mut tx = self.clone();
        // Remove old members of this instance before re-inserting updated geometry.
        for member in &instance.members {
            match *member {
                Element::Wall(id) => {
                    tx.delete_wall(id);
                }
                Element::Fixture(id) => {
                    tx.delete_fixture(id);
                }
                Element::Drawing(id) => {
                    tx.delete_drawing(id);
                }
                Element::Opening(id) => {
                    tx.delete_opening(id);
                }
                _ => {}
            }
        }
        let new_members = tx.insert_fragment(&moved)?;
        if new_members.len() >= 2 {
            let _ = tx.group_elements(&new_members, &def.name);
        }
        if let Some(inst) = tx.block_instances.iter_mut().find(|i| i.id == instance_id) {
            inst.members = new_members;
            inst.block_name = def.name;
        }
        *self = tx;
        Ok(())
    }

    /// Updates dynamic block parameters (stretch X/Y, rotation, flip X/Y, visibility state)
    /// on a placed instance and immediately rebuilds its live geometry.
    #[allow(clippy::too_many_arguments)]
    pub fn set_block_instance_dynamic(
        &mut self,
        instance_id: u64,
        scale_x: f64,
        scale_y: f64,
        rotation_deg: f64,
        flip_x: bool,
        flip_y: bool,
        visibility_state: Option<&str>,
    ) -> Result<(), String> {
        if !scale_x.is_finite()
            || !scale_y.is_finite()
            || !rotation_deg.is_finite()
            || !(0.1..=20.0).contains(&scale_x)
            || !(0.1..=20.0).contains(&scale_y)
        {
            return Err("Parâmetros dinâmicos fora dos limites válidos.".to_owned());
        }
        let inst = self
            .block_instances
            .iter_mut()
            .find(|i| i.id == instance_id)
            .ok_or_else(|| "Instância de bloco não encontrada.".to_owned())?;
        inst.scale_x = (scale_x * 100.0).round() / 100.0;
        inst.scale_y = (scale_y * 100.0).round() / 100.0;
        inst.rotation_deg = rotation_deg.rem_euclid(360.0);
        inst.flip_x = flip_x;
        inst.flip_y = flip_y;
        if let Some(state) = visibility_state {
            inst.visibility_state = state.trim().to_owned();
        }
        self.rebuild_block_instance(instance_id)
    }

    /// Replaces a `BlockDefinition`'s geometry (normalized around `(0, 0)`) and
    /// optionally propagates the updated geometry to every placed instance of that block.
    pub fn update_block_definition(
        &mut self,
        block_id: u64,
        mut fragment: Fragment,
        propagate: bool,
    ) -> Result<usize, String> {
        if fragment.is_empty() {
            return Err("A definição do bloco precisa conter ao menos um elemento.".to_owned());
        }
        if let Some(center) = fragment.center() {
            let _ = fragment.transform(&Transform::Translate(Point::new(-center.x, -center.y)));
        }
        let Some(def) = self.blocks.iter_mut().find(|b| b.id == block_id) else {
            return Err("Definição de bloco não encontrada.".to_owned());
        };
        def.fragment = fragment;
        if !propagate {
            return Ok(0);
        }
        let instance_ids: Vec<u64> = self
            .block_instances
            .iter()
            .filter(|i| i.block_id == block_id)
            .map(|i| i.id)
            .collect();
        let mut updated = 0usize;
        for id in instance_ids {
            if self.rebuild_block_instance(id).is_ok() {
                updated += 1;
            }
        }
        Ok(updated)
    }

    /// In-place Block Editor commit: captures the live edited members of `instance_id`,
    /// updates its `BlockDefinition`, and propagates the changes to all instances.
    pub fn capture_block_edit_from_instance(&mut self, instance_id: u64) -> Result<usize, String> {
        let instance = self
            .block_instances
            .iter()
            .find(|i| i.id == instance_id)
            .cloned()
            .ok_or_else(|| "Instância de bloco não encontrada.".to_owned())?;
        let fragment = self.fragment(&instance.members);
        if fragment.is_empty() {
            return Err("A instância não possui elementos editáveis restantes.".to_owned());
        }
        self.update_block_definition(instance.block_id, fragment, true)
    }

    /// Resolves a block attribute or dynamic property for any element belonging to
    /// a placed `BlockInstance` (used by custom schedules and formula columns).
    pub fn block_instance_parameter(
        &self,
        element: Element,
        name: &str,
    ) -> Option<super::graphics::filters::ParamValue> {
        use super::graphics::filters::ParamValue;
        let inst = self
            .block_instances
            .iter()
            .find(|i| i.members.contains(&element))?;
        let low = name.trim().to_lowercase();
        if low == "bloco" || low == "block" {
            return Some(ParamValue::Text(inst.block_name.clone()));
        }
        if low == "estado" || low == "visibilidade" || low == "visibility" {
            return Some(ParamValue::Text(inst.visibility_state.clone()));
        }
        if low == "escala_x" || low == "stretch_x" {
            return Some(ParamValue::Number(inst.scale_x));
        }
        if low == "escala_y" || low == "stretch_y" {
            return Some(ParamValue::Number(inst.scale_y));
        }
        let val = inst.attribute_value(name)?;
        if let Ok(num) = val.trim().replace(',', ".").parse::<f64>()
            && num.is_finite()
        {
            Some(ParamValue::Number(num))
        } else {
            Some(ParamValue::Text(val.to_owned()))
        }
    }

    /// Extracts all placed block instances and their structured attributes into a
    /// schedule table ready for sheets, CSV/XLSX export, or on-plan tables.
    pub fn block_attribute_schedule(&self) -> super::schedules::ScheduleTable {
        let mut attr_keys: Vec<String> = Vec::new();
        for inst in &self.block_instances {
            for (k, _) in &inst.attributes {
                if !attr_keys
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(k))
                {
                    attr_keys.push(k.clone());
                }
            }
        }
        let mut headers = vec!["Bloco".to_owned(), "Estado".to_owned(), "Escala".to_owned()];
        headers.extend(attr_keys.iter().cloned());

        let mut rows = Vec::new();
        for inst in &self.block_instances {
            let mut row = vec![
                inst.block_name.clone(),
                if inst.visibility_state.is_empty() {
                    "Padrão".to_owned()
                } else {
                    inst.visibility_state.clone()
                },
                format!("{:.2}×{:.2}", inst.scale_x, inst.scale_y).replace('.', ","),
            ];
            for key in &attr_keys {
                row.push(
                    inst.attribute_value(key)
                        .filter(|v| !v.is_empty())
                        .unwrap_or("—")
                        .to_owned(),
                );
            }
            rows.push(row);
        }
        let total = rows.len();
        super::schedules::ScheduleTable {
            title: "Quadro de Blocos e Atributos".to_owned(),
            headers,
            rows,
            footer: Some(vec![format!("Total: {total} instância(s)")]),
        }
    }

    /// Updates (or adds) an attribute value on an existing placed block instance.
    #[allow(dead_code)]
    pub fn set_block_instance_attribute(
        &mut self,
        instance_id: u64,
        key: &str,
        value: &str,
    ) -> Result<(), String> {
        let key = key.trim().to_uppercase();
        if key.is_empty() {
            return Err("Chave do atributo não pode estar vazia.".to_owned());
        }
        let instance = self
            .block_instances
            .iter_mut()
            .find(|i| i.id == instance_id)
            .ok_or_else(|| "Instância de bloco não encontrada.".to_owned())?;
        if let Some((_, existing)) = instance
            .attributes
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(&key))
        {
            *existing = value.trim().to_owned();
        } else {
            instance.attributes.push((key, value.trim().to_owned()));
        }
        Ok(())
    }

    pub fn remove_block_definition(&mut self, block_id: u64) -> bool {
        let before = self.blocks.len();
        self.blocks.retain(|b| b.id != block_id);
        self.blocks.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixtures::FixtureKind;

    #[test]
    fn defines_reusable_block_with_attributes_and_inserts_independent_instances() {
        let mut project = Project::default();
        let (w1, d1) = FixtureKind::Washbasin.default_size();
        let f1 = project
            .add_fixture(FixtureKind::Washbasin, Point::new(2.0, 2.0), w1, d1, 0)
            .unwrap();
        let (w2, d2) = FixtureKind::Toilet.default_size();
        let f2 = project
            .add_fixture(FixtureKind::Toilet, Point::new(2.8, 2.0), w2, d2, 0)
            .unwrap();

        let block = project
            .define_block_from_elements(
                "Kit Lavabo",
                "Banheiro",
                "Lavatório + bacia",
                &[Element::Fixture(f1), Element::Fixture(f2)],
                vec![
                    BlockAttribute::new("CODIGO", "Código", "LAV-01"),
                    BlockAttribute::new("FABRICANTE", "Fabricante", "Deca"),
                ],
            )
            .unwrap();
        assert_eq!(block.element_count(), 2);
        let (w, h) = block.size_m();
        assert!(w > 0.5 && h > 0.3);

        // Insert two instances at different locations with different attribute values.
        let i1 = project
            .insert_block(
                &block,
                Point::new(6.0, 3.0),
                &[("CODIGO".to_owned(), "LAV-A".to_owned())],
            )
            .unwrap();
        let i2 = project
            .insert_block(
                &block,
                Point::new(10.0, 3.0),
                &[
                    ("CODIGO".to_owned(), "LAV-B".to_owned()),
                    ("FABRICANTE".to_owned(), "Roca".to_owned()),
                ],
            )
            .unwrap();

        assert_eq!(project.fixtures.len(), 6);
        assert_eq!(project.block_instances.len(), 2);
        assert_eq!(
            project.block_instances[0].attribute_value("CODIGO"),
            Some("LAV-A")
        );
        assert_eq!(
            project.block_instances[0].attribute_value("FABRICANTE"),
            Some("Deca")
        );
        assert_eq!(
            project.block_instances[1].attribute_value("FABRICANTE"),
            Some("Roca")
        );

        project
            .set_block_instance_attribute(i1, "OBSERVACAO", "Padrão acessível")
            .unwrap();
        assert_eq!(
            project
                .block_instances
                .iter()
                .find(|i| i.id == i1)
                .unwrap()
                .attribute_value("OBSERVACAO"),
            Some("Padrão acessível")
        );
        assert_ne!(i1, i2);

        // Round-trip via JSON.
        let json = serde_json::to_string(&project).unwrap();
        let loaded: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.blocks.len(), 1);
        assert_eq!(loaded.block_instances.len(), 2);
    }

    #[test]
    fn dynamic_block_stretch_flip_propagation_and_schedule_extraction() {
        let mut project = Project::default();
        let l1 = project
            .add_drawing(super::super::drawing::Shape::Line {
                start: Point::new(0.0, 0.0),
                end: Point::new(1.0, 0.0),
            })
            .unwrap();
        let def = project
            .define_block_from_elements(
                "Bancada Dinâmica",
                "Cozinha",
                "Comprimento ajustável",
                &[Element::Drawing(l1)],
                vec![
                    BlockAttribute::new("CODIGO", "Código", "B-01"),
                    BlockAttribute::new("PRECO", "Preço", "1250"),
                ],
            )
            .unwrap();
        let i1 = project
            .insert_block(
                &def,
                Point::new(3.0, 2.0),
                &[("CODIGO".to_owned(), "B-A".to_owned())],
            )
            .unwrap();
        let i2 = project
            .insert_block(
                &def,
                Point::new(6.0, 2.0),
                &[("CODIGO".to_owned(), "B-B".to_owned())],
            )
            .unwrap();

        // Stretch instance 1 by 2x in X and rotate 90°
        project
            .set_block_instance_dynamic(i1, 2.0, 1.0, 90.0, false, false, Some("Detalhado"))
            .unwrap();
        let inst1 = project.block_instances.iter().find(|i| i.id == i1).unwrap();
        assert!((inst1.scale_x - 2.0).abs() < 1e-6);
        assert_eq!(inst1.visibility_state, "Detalhado");
        let Some(Element::Drawing(d1_id)) = inst1.members.first().copied() else {
            panic!("expected drawing member");
        };
        assert!((project.drawing(d1_id).unwrap().shape.length() - 2.0).abs() < 1e-3);

        // Edit definition once and propagate to ALL instances (both i1 and i2 update!)
        let new_line = project
            .add_drawing(super::super::drawing::Shape::Line {
                start: Point::new(0.0, 0.0),
                end: Point::new(1.5, 0.0),
            })
            .unwrap();
        let frag = project.fragment(&[Element::Drawing(new_line)]);
        let updated = project.update_block_definition(def.id, frag, true).unwrap();
        assert_eq!(updated, 2);
        // i1 kept scale_x = 2.0 => length 1.5 * 2.0 = 3.0 m!
        let inst1_after = project.block_instances.iter().find(|i| i.id == i1).unwrap();
        let Some(Element::Drawing(d1_new)) = inst1_after.members.first().copied() else {
            panic!("expected updated drawing");
        };
        assert!((project.drawing(d1_new).unwrap().shape.length() - 3.0).abs() < 1e-2);
        // i2 has scale_x = 1.0 => length 1.5 m!
        let inst2_after = project.block_instances.iter().find(|i| i.id == i2).unwrap();
        let Some(Element::Drawing(d2_new)) = inst2_after.members.first().copied() else {
            panic!("expected updated drawing");
        };
        assert!((project.drawing(d2_new).unwrap().shape.length() - 1.5).abs() < 1e-2);

        // Custom schedule resolves block attributes & numeric values from block members
        assert_eq!(
            project.block_instance_parameter(Element::Drawing(d1_new), "CODIGO"),
            Some(super::super::graphics::filters::ParamValue::Text(
                "B-A".to_owned()
            ))
        );
        assert_eq!(
            project.block_instance_parameter(Element::Drawing(d1_new), "PRECO"),
            Some(super::super::graphics::filters::ParamValue::Number(1250.0))
        );

        // Attribute extraction schedule
        let table = project.block_attribute_schedule();
        assert_eq!(table.rows.len(), 2);
        assert!(table.headers.contains(&"CODIGO".to_owned()));
        assert!(table.headers.contains(&"PRECO".to_owned()));
    }
}
