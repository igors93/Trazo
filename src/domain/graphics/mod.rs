//! Professional graphic hierarchy of the documentation (T-13): line weights
//! by scale (pens 1–16), object styles (cut and projection pen, pattern and
//! colour by category and subcategory), line patterns with text, the plan's
//! view range (top, cut plane, bottom and view depth) and linework
//! overrides on single elements of the view. Plan views carry their own
//! visibility and graphics (`VV`), view filters and view templates (T-14).

pub mod ceiling;
pub mod filters;
pub mod patterns;
pub mod pens;
pub mod view_range;
pub mod views;

use serde::{Deserialize, Serialize};

pub use ceiling::{BackgroundGrid, TraceReference};
pub use filters::{FilterOp, FilterRule, ViewFilter};
pub use patterns::{LinePattern, PatternShape, builtin_patterns};
pub use pens::{PEN_COUNT, PenTable, SCALE_COLUMNS, column_for, column_label};
pub use view_range::{FloorViewRange, RangeZone, ViewRange};
pub use views::{
    DetailLevel, DuplicateMode, GraphicOverride, GraphicsTarget, PlanView, PlanViewKind,
    ResolvedView, ViewTemplate,
};

use super::{
    doc_style::DocStyle,
    element::Element,
    fixtures::{Fixture, FixtureKind},
    model::{Opening, OpeningKind, Project},
    sheet::DrawingScale,
};

/// What an object style applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleCategory {
    Walls,
    Openings,
    Rooms,
    Hatches,
    Fixtures,
    Drawings,
    Dimensions,
    Annotations,
    Structure,
    Electrical,
    Plumbing,
    Terrain,
    Stairs,
}

/// Which of an object's two pens a line uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PenUse {
    /// The element is cut by the plane of the view.
    Cut,
    /// The element is seen beyond the plane.
    Projection,
}

impl StyleCategory {
    pub const ALL: [StyleCategory; 13] = [
        StyleCategory::Walls,
        StyleCategory::Openings,
        StyleCategory::Rooms,
        StyleCategory::Hatches,
        StyleCategory::Fixtures,
        StyleCategory::Drawings,
        StyleCategory::Dimensions,
        StyleCategory::Annotations,
        StyleCategory::Structure,
        StyleCategory::Electrical,
        StyleCategory::Plumbing,
        StyleCategory::Terrain,
        StyleCategory::Stairs,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StyleCategory::Walls => "Paredes",
            StyleCategory::Openings => "Esquadrias",
            StyleCategory::Rooms => "Cômodos",
            StyleCategory::Hatches => "Hachuras",
            StyleCategory::Fixtures => "Mobiliário e louças",
            StyleCategory::Drawings => "Desenhos",
            StyleCategory::Dimensions => "Cotas",
            StyleCategory::Annotations => "Anotações",
            StyleCategory::Structure => "Estrutura",
            StyleCategory::Electrical => "Elétrica",
            StyleCategory::Plumbing => "Hidrossanitário",
            StyleCategory::Terrain => "Terreno",
            StyleCategory::Stairs => "Escadas e rampas",
        }
    }

    /// The machine key used by MCP (`paredes`, `esquadrias`...).
    pub fn key(self) -> &'static str {
        match self {
            StyleCategory::Walls => "paredes",
            StyleCategory::Openings => "esquadrias",
            StyleCategory::Rooms => "comodos",
            StyleCategory::Hatches => "hachuras",
            StyleCategory::Fixtures => "mobiliario",
            StyleCategory::Drawings => "desenhos",
            StyleCategory::Dimensions => "cotas",
            StyleCategory::Annotations => "anotacoes",
            StyleCategory::Structure => "estrutura",
            StyleCategory::Electrical => "eletrica",
            StyleCategory::Plumbing => "hidrossanitario",
            StyleCategory::Terrain => "terreno",
            StyleCategory::Stairs => "escadas",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|category| category.key() == key || category.label().to_lowercase() == key)
    }

    /// The default (cut, projection) pens.
    pub fn default_pens(self) -> (u8, u8) {
        match self {
            StyleCategory::Walls => (5, 3),
            StyleCategory::Openings => (3, 3),
            StyleCategory::Rooms | StyleCategory::Hatches => (1, 1),
            StyleCategory::Fixtures | StyleCategory::Drawings => (2, 2),
            StyleCategory::Dimensions | StyleCategory::Annotations => (1, 1),
            StyleCategory::Structure => (6, 3),
            StyleCategory::Electrical => (2, 2),
            StyleCategory::Plumbing => (3, 3),
            StyleCategory::Terrain => (3, 3),
            StyleCategory::Stairs => (3, 2),
        }
    }
}

/// An object style set by the person: only what they changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObjectStyle {
    pub category: StyleCategory,
    /// E.g. `"Vidro"`, `"Batente"`; `None` styles the whole category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subcategory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_pen: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_pen: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

/// One element drawn differently in the documentation (`LW`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Linework {
    pub element: Element,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pen: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// `<Linha invisível>`: the element's lines are not drawn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invisible: bool,
}

/// The project's graphic settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectGraphics {
    #[serde(skip_serializing_if = "PenTable::is_default")]
    pub pens: PenTable,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<ObjectStyle>,
    /// Patterns the person made; the built-in ones are always there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<LinePattern>,
    #[serde(skip_serializing_if = "is_default_range")]
    pub view_range: ViewRange,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub floor_ranges: Vec<FloorViewRange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub linework: Vec<Linework>,
    /// Named plan views with their own `VV`, filters and template (T-14).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<PlanView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<ViewTemplate>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<ViewFilter>,
    /// The plan view shown on screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_view: Option<u64>,
    /// The background grid: spacing, sub-grid, angle and origin (T-15).
    #[serde(skip_serializing_if = "BackgroundGrid::is_default")]
    pub grid: BackgroundGrid,
    /// Another floor shown under the plan to draw over it (T-15).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<TraceReference>,
    /// What the view being drawn hides and recolours; only set on the copy
    /// a sheet is drawn from, never saved.
    #[serde(skip)]
    pub rendering: Option<ResolvedView>,
}

fn is_default_range(range: &ViewRange) -> bool {
    *range == ViewRange::default()
}

fn check_pen(pen: u8) -> Result<(), String> {
    if usize::from(pen) > PEN_COUNT {
        return Err("As penas vão de 0 (linha fina) a 16.".to_owned());
    }
    Ok(())
}

impl ProjectGraphics {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The style set for `category` (and `subcategory`, falling back to the
    /// whole category).
    pub fn style(
        &self,
        category: StyleCategory,
        subcategory: Option<&str>,
    ) -> Option<&ObjectStyle> {
        let wanted = subcategory.map(str::to_lowercase);
        wanted
            .as_ref()
            .and_then(|sub| {
                self.styles.iter().find(|style| {
                    style.category == category
                        && style.subcategory.as_deref().map(str::to_lowercase).as_ref() == Some(sub)
                })
            })
            .or_else(|| {
                self.styles
                    .iter()
                    .find(|style| style.category == category && style.subcategory.is_none())
            })
    }

    /// The pen number `category` uses for `which`.
    pub fn pen_of(&self, category: StyleCategory, which: PenUse) -> u8 {
        let (cut, projection) = category.default_pens();
        let style = self.style(category, None);
        match which {
            PenUse::Cut => style.and_then(|s| s.cut_pen).unwrap_or(cut),
            PenUse::Projection => style.and_then(|s| s.projection_pen).unwrap_or(projection),
        }
    }

    /// Width (mm) of `category`'s `which` line at `scale`. When the person
    /// set no pen, the documentation style's width (`reference_mm`, the
    /// 1:50 width) follows the pen table's change between scales; a pen
    /// chosen in the object styles prints at its own width.
    pub fn pen_mm(
        &self,
        category: StyleCategory,
        which: PenUse,
        scale: DrawingScale,
        reference_mm: f64,
    ) -> f64 {
        let denominator = scale.denominator();
        let style = self.style(category, None);
        let chosen = match which {
            PenUse::Cut => style.and_then(|s| s.cut_pen),
            PenUse::Projection => style.and_then(|s| s.projection_pen),
        };
        if let Some(pen) = chosen {
            return self.pens.width(pen, denominator);
        }
        let pen = self.pen_of(category, which);
        let reference = self.pens.reference(pen).max(1e-6);
        let width = reference_mm * self.pens.width(pen, denominator) / reference;
        (width * 1000.0).round() / 1000.0
    }

    /// The documentation style with its pens resolved for `scale`: the
    /// same plan printed at 1:50 and 1:100 follows the pen table.
    pub fn scaled_doc_style(&self, doc: &DocStyle, scale: DrawingScale) -> DocStyle {
        let mut out = doc.clone();
        out.wall_pen_mm = self.pen_mm(StyleCategory::Walls, PenUse::Cut, scale, doc.wall_pen_mm);
        out.opening_pen_mm = self.pen_mm(
            StyleCategory::Openings,
            PenUse::Projection,
            scale,
            doc.opening_pen_mm,
        );
        out.dimension_pen_mm = self.pen_mm(
            StyleCategory::Dimensions,
            PenUse::Projection,
            scale,
            doc.dimension_pen_mm,
        );
        out.hatch_pen_mm = self.pen_mm(
            StyleCategory::Hatches,
            PenUse::Projection,
            scale,
            doc.hatch_pen_mm,
        );
        out
    }

    /// Sets (or, with every field empty, clears) a category's style.
    pub fn set_style(&mut self, style: ObjectStyle) -> Result<(), String> {
        for pen in [style.cut_pen, style.projection_pen].into_iter().flatten() {
            check_pen(pen)?;
        }
        if let Some(name) = &style.pattern
            && self.pattern(name).is_none()
        {
            return Err(format!("Padrão de linha \"{name}\" não existe."));
        }
        let subcategory = style
            .subcategory
            .as_ref()
            .map(|sub| sub.trim().to_owned())
            .filter(|sub| !sub.is_empty());
        let same = |other: &ObjectStyle| {
            other.category == style.category
                && other.subcategory.as_deref().map(str::to_lowercase)
                    == subcategory.as_deref().map(str::to_lowercase)
        };
        self.styles.retain(|other| !same(other));
        let empty = style.cut_pen.is_none()
            && style.projection_pen.is_none()
            && style.pattern.is_none()
            && style.color.is_none();
        if !empty {
            self.styles.push(ObjectStyle {
                subcategory,
                ..style
            });
        }
        Ok(())
    }

    /// Every pattern: the built-in ones, then the person's.
    pub fn all_patterns(&self) -> Vec<LinePattern> {
        let mut list = builtin_patterns();
        list.extend(self.patterns.iter().cloned());
        list
    }

    /// The pattern called `name` (the person's override a built-in one).
    pub fn pattern(&self, name: &str) -> Option<LinePattern> {
        let wanted = name.trim().to_lowercase();
        self.patterns
            .iter()
            .find(|pattern| pattern.name.to_lowercase() == wanted)
            .cloned()
            .or_else(|| {
                builtin_patterns()
                    .into_iter()
                    .find(|pattern| pattern.name.to_lowercase() == wanted)
            })
    }

    /// Adds or replaces one of the person's patterns.
    pub fn save_pattern(&mut self, pattern: LinePattern) -> Result<(), String> {
        if self.patterns.len() >= 64
            && !self
                .patterns
                .iter()
                .any(|other| other.name.eq_ignore_ascii_case(&pattern.name))
        {
            return Err("O projeto já tem 64 padrões de linha.".to_owned());
        }
        self.patterns
            .retain(|other| !other.name.eq_ignore_ascii_case(&pattern.name));
        self.patterns.push(pattern);
        Ok(())
    }

    /// Removes one of the person's patterns (and the styles that used it).
    pub fn remove_pattern(&mut self, name: &str) -> bool {
        let before = self.patterns.len();
        self.patterns
            .retain(|pattern| !pattern.name.eq_ignore_ascii_case(name));
        let removed = self.patterns.len() < before;
        if removed && self.pattern(name).is_none() {
            for style in &mut self.styles {
                if style
                    .pattern
                    .as_deref()
                    .is_some_and(|used| used.eq_ignore_ascii_case(name))
                {
                    style.pattern = None;
                }
            }
            for line in &mut self.linework {
                if line
                    .pattern
                    .as_deref()
                    .is_some_and(|used| used.eq_ignore_ascii_case(name))
                {
                    line.pattern = None;
                }
            }
        }
        removed
    }

    /// The view range of floor `floor_id` (the project's when it has none).
    pub fn view_range_for(&self, floor_id: Option<u64>) -> ViewRange {
        floor_id
            .and_then(|id| self.floor_ranges.iter().find(|range| range.floor_id == id))
            .map(|range| range.range)
            .unwrap_or(self.view_range)
    }

    /// Sets the view range of a floor, or of the whole project.
    pub fn set_view_range(
        &mut self,
        floor_id: Option<u64>,
        range: ViewRange,
    ) -> Result<(), String> {
        range.validate()?;
        match floor_id {
            Some(id) => {
                self.floor_ranges.retain(|entry| entry.floor_id != id);
                if range != self.view_range {
                    self.floor_ranges.push(FloorViewRange {
                        floor_id: id,
                        range,
                    });
                }
            }
            None => self.view_range = range,
        }
        Ok(())
    }

    pub fn linework_for(&self, element: Element) -> Option<&Linework> {
        self.linework.iter().find(|line| line.element == element)
    }

    /// Draws `element` with its own pen, pattern or not at all.
    pub fn set_linework(&mut self, line: Linework) -> Result<(), String> {
        if let Some(pen) = line.pen {
            check_pen(pen)?;
        }
        if let Some(name) = &line.pattern
            && self.pattern(name).is_none()
        {
            return Err(format!("Padrão de linha \"{name}\" não existe."));
        }
        self.linework.retain(|other| other.element != line.element);
        if line.pen.is_some() || line.pattern.is_some() || line.invisible {
            self.linework.push(line);
        }
        Ok(())
    }

    pub fn clear_linework(&mut self, element: Element) -> bool {
        let before = self.linework.len();
        self.linework.retain(|line| line.element != element);
        self.linework.len() < before
    }

    /// A file read from disk keeps a sane pen table.
    pub fn sanitize(&mut self) {
        self.pens = std::mem::take(&mut self.pens).sanitized();
        if self.grid.validate().is_err() {
            self.grid = BackgroundGrid::default();
        }
        if self.view_range.validate().is_err() {
            self.view_range = ViewRange::default();
        }
        self.floor_ranges
            .retain(|entry| entry.range.validate().is_ok());
    }
}

/// How high a fixture stands, when its kind is not on the floor: the
/// water tank over the slab, lights on the wall or ceiling, footings and
/// pile caps under the floor. `None` stands on the floor up to its height.
pub fn fixture_extent(kind: FixtureKind, storey_m: f64) -> Option<(f64, f64)> {
    match kind {
        FixtureKind::WaterTank => Some((storey_m, storey_m + 1.0)),
        FixtureKind::WallLight => Some((1.90, 2.10)),
        FixtureKind::CeilingLight => Some((storey_m - 0.05, storey_m)),
        FixtureKind::Footing => Some((-1.0, -0.20)),
        FixtureKind::PileCap => Some((-1.2, -0.40)),
        FixtureKind::Column => Some((0.0, storey_m)),
        _ => None,
    }
}

impl Project {
    /// The view range of the floor being drawn.
    pub fn active_view_range(&self) -> ViewRange {
        self.graphics.view_range_for(self.floors.active_floor_id)
    }

    /// Where an opening falls in the active view range: a window whose sill
    /// is above the cut plane is seen above it (drawn dashed).
    pub fn opening_range_zone(&self, opening: &Opening) -> RangeZone {
        let range = self.active_view_range();
        match opening.kind {
            OpeningKind::Window => {
                let sill = opening.sill();
                let head = sill + opening.height().unwrap_or(1.0);
                range.classify(sill, head)
            }
            _ => range.classify(0.0, opening.height().unwrap_or(self.wall_height)),
        }
    }

    /// Where a fixture falls in the active view range.
    pub fn fixture_range_zone(&self, fixture: &Fixture) -> RangeZone {
        let range = self.active_view_range();
        match fixture_extent(fixture.kind, self.wall_height) {
            Some((low, high)) => range.classify(low, high),
            None => range.classify(0.0, 0.0_f64.max(range.cut_m.min(0.9))),
        }
    }

    /// Drops linework of elements that are gone.
    pub fn prune_linework(&mut self) -> usize {
        let before = self.graphics.linework.len();
        let alive: Vec<bool> = self
            .graphics
            .linework
            .iter()
            .map(|line| self.element_exists(line.element))
            .collect();
        let mut flags = alive.into_iter();
        self.graphics
            .linework
            .retain(|_| flags.next().unwrap_or(false));
        let mut gone = before - self.graphics.linework.len();
        // View settings of elements that are gone go too (T-14).
        let existing: std::collections::HashSet<Element> = self.elements().into_iter().collect();
        for view in &mut self.graphics.views {
            let count = view.visibility.elements.len();
            view.visibility
                .elements
                .retain(|entry| existing.contains(&entry.element));
            gone += count - view.visibility.elements.len();
        }
        if self
            .graphics
            .active_view
            .is_some_and(|id| self.graphics.view(id).is_none())
        {
            self.graphics.active_view = None;
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn scaled_styles_follow_the_pen_table_and_chosen_pens_print_at_their_width() {
        let graphics = ProjectGraphics::default();
        let doc = DocStyle::default();
        // At 1:50 the documentation style is untouched.
        let at_50 = graphics.scaled_doc_style(&doc, DrawingScale::S1_50);
        assert_eq!(at_50.wall_pen_mm, doc.wall_pen_mm);
        assert_eq!(at_50.opening_pen_mm, doc.opening_pen_mm);
        // At 1:100 every pen is thinner, by the table.
        let at_100 = graphics.scaled_doc_style(&doc, DrawingScale::S1_100);
        assert!(at_100.wall_pen_mm < doc.wall_pen_mm);
        assert_eq!(at_100.wall_pen_mm, graphics.pens.width(5, 100.0));

        let mut chosen = ProjectGraphics::default();
        chosen
            .set_style(ObjectStyle {
                category: StyleCategory::Walls,
                subcategory: None,
                cut_pen: Some(7),
                projection_pen: None,
                pattern: None,
                color: None,
            })
            .unwrap();
        assert_eq!(
            chosen
                .scaled_doc_style(&doc, DrawingScale::S1_100)
                .wall_pen_mm,
            chosen.pens.width(7, 100.0)
        );
        assert_eq!(chosen.pen_of(StyleCategory::Walls, PenUse::Cut), 7);
        assert!(
            chosen
                .set_style(ObjectStyle {
                    category: StyleCategory::Walls,
                    subcategory: None,
                    cut_pen: Some(30),
                    projection_pen: None,
                    pattern: None,
                    color: None,
                })
                .is_err()
        );
        // Clearing every field removes the style.
        chosen
            .set_style(ObjectStyle {
                category: StyleCategory::Walls,
                subcategory: None,
                cut_pen: None,
                projection_pen: None,
                pattern: None,
                color: None,
            })
            .unwrap();
        assert!(chosen.is_default());
        assert_eq!(
            StyleCategory::from_key("Esquadrias"),
            Some(StyleCategory::Openings)
        );
    }

    #[test]
    fn high_windows_and_the_water_tank_are_above_the_cut_and_linework_is_kept_per_element() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Banheiro")
            .unwrap();
        let wall = project.rooms[0].wall_ids[0];
        let window = project.add_opening(wall, OpeningKind::Window, 0.5).unwrap();
        let low = project
            .openings
            .iter()
            .find(|o| o.id == window)
            .unwrap()
            .clone();
        assert_eq!(project.opening_range_zone(&low), RangeZone::Cut);
        let mut high = low.clone();
        high.sill = Some(1.60);
        high.height = Some(0.50);
        assert_eq!(project.opening_range_zone(&high), RangeZone::Above);

        // Raising the cut plane to 1,70 m cuts the high window too.
        project
            .graphics
            .set_view_range(
                None,
                ViewRange {
                    cut_m: 1.70,
                    ..ViewRange::default()
                },
            )
            .unwrap();
        assert_eq!(project.opening_range_zone(&high), RangeZone::Cut);

        let mut tank = Fixture {
            id: 0,
            kind: FixtureKind::WaterTank,
            center: Point::new(2.0, 1.5),
            width: 1.0,
            depth: 1.0,
            quarter_turns: 0,
            angle_rad: 0.0,
            electrical: None,
            structural_load_kn: None,
            pile: None,
        };
        assert_eq!(project.fixture_range_zone(&tank), RangeZone::Above);
        tank.kind = FixtureKind::Footing;
        assert_eq!(project.fixture_range_zone(&tank), RangeZone::Depth);
        tank.kind = FixtureKind::Counter;
        assert_eq!(project.fixture_range_zone(&tank), RangeZone::Below);

        project
            .graphics
            .set_linework(Linework {
                element: Element::Opening(window),
                pen: None,
                pattern: Some("Oculta".to_owned()),
                invisible: false,
            })
            .unwrap();
        assert!(
            project
                .graphics
                .linework_for(Element::Opening(window))
                .is_some()
        );
        assert!(
            project
                .graphics
                .set_linework(Linework {
                    element: Element::Opening(window),
                    pen: None,
                    pattern: Some("Inexistente".to_owned()),
                    invisible: false,
                })
                .is_err()
        );
        project.delete_elements(&[Element::Opening(window)]);
        assert_eq!(project.prune_linework(), 1);
    }
}
