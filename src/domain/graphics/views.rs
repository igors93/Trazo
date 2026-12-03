//! Plan views with their own visibility and graphics (`VV`), view filters
//! and view templates (T-14). A view shows one floor at a scale and detail
//! level; per category, per element and per filter it can hide, recolour,
//! change the pen or pattern, fade (halftone) or make transparent. A view
//! that follows a template takes the template's values for every group the
//! template includes, so changing the template changes every view (and
//! every sheet) that uses it.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{ProjectGraphics, StyleCategory, ViewFilter, ViewRange};
use crate::domain::{element::Element, geometry::Point, model::Project, sheet::DrawingScale};

/// How many filters a project may have.
pub const MAX_FILTERS: usize = 64;

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailLevel {
    Low,
    #[default]
    Medium,
    High,
}

impl DetailLevel {
    pub const ALL: [DetailLevel; 3] = [DetailLevel::Low, DetailLevel::Medium, DetailLevel::High];

    pub fn label(self) -> &'static str {
        match self {
            DetailLevel::Low => "Baixo",
            DetailLevel::Medium => "Médio",
            DetailLevel::High => "Alto",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_lowercase().as_str() {
            "baixo" | "low" => Some(DetailLevel::Low),
            "medio" | "médio" | "medium" => Some(DetailLevel::Medium),
            "alto" | "high" => Some(DetailLevel::High),
            _ => None,
        }
    }
}

/// How something is drawn differently in a view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pen: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub halftone: bool,
    /// 0 (opaque) to 100 (invisible fill).
    #[serde(skip_serializing_if = "is_zero")]
    pub transparency: u8,
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

fn is_floor_plan(kind: &PlanViewKind) -> bool {
    *kind == PlanViewKind::FloorPlan
}

impl GraphicOverride {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `self` with what `over` sets laid on top.
    pub fn merged(&self, over: &GraphicOverride) -> GraphicOverride {
        GraphicOverride {
            color: over.color.or(self.color),
            pen: over.pen.or(self.pen),
            pattern: over.pattern.clone().or_else(|| self.pattern.clone()),
            halftone: self.halftone || over.halftone,
            transparency: self.transparency.max(over.transparency),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CategoryVisibility {
    pub category: StyleCategory,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, flatten)]
    pub graphics: GraphicOverride,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ElementVisibility {
    pub element: Element,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, flatten)]
    pub graphics: GraphicOverride,
}

/// The `VV` table of a view or template.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisibilityGraphics {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<CategoryVisibility>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<ElementVisibility>,
}

impl VisibilityGraphics {
    pub fn category(&self, category: StyleCategory) -> Option<&CategoryVisibility> {
        self.categories
            .iter()
            .find(|entry| entry.category == category)
    }

    /// Sets a category's visibility and graphics (all default removes it).
    pub fn set_category(
        &mut self,
        category: StyleCategory,
        visible: bool,
        graphics: GraphicOverride,
    ) {
        self.categories.retain(|entry| entry.category != category);
        if !visible || !graphics.is_empty() {
            self.categories.push(CategoryVisibility {
                category,
                visible,
                graphics,
            });
        }
    }

    pub fn set_element(&mut self, element: Element, visible: bool, graphics: GraphicOverride) {
        self.elements.retain(|entry| entry.element != element);
        if !visible || !graphics.is_empty() {
            self.elements.push(ElementVisibility {
                element,
                visible,
                graphics,
            });
        }
    }
}

/// A filter as one view uses it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterUse {
    pub filter_id: u64,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, flatten)]
    pub graphics: GraphicOverride,
}

/// Which groups of settings a template governs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TemplateIncludes {
    pub scale: bool,
    pub detail: bool,
    pub visibility: bool,
    pub view_range: bool,
    pub filters: bool,
    /// The phase filter (T-16).
    pub phase: bool,
}

impl Default for TemplateIncludes {
    fn default() -> Self {
        Self {
            scale: true,
            detail: true,
            visibility: true,
            view_range: true,
            filters: true,
            phase: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewTemplate {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub includes: TemplateIncludes,
    #[serde(default)]
    pub scale: DrawingScale,
    #[serde(default)]
    pub detail: DetailLevel,
    #[serde(default)]
    pub view_range: ViewRange,
    #[serde(default)]
    pub visibility: VisibilityGraphics,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FilterUse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_filter: Option<crate::domain::phasing::PhaseFilter>,
}

/// What a plan view shows (T-15).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanViewKind {
    /// The floor plan, cut at 1,20 m looking down.
    #[default]
    FloorPlan,
    /// The reflected ceiling plan, cut at 2,30 m looking up.
    CeilingPlan,
}

impl PlanViewKind {
    pub fn label(self) -> &'static str {
        match self {
            PlanViewKind::FloorPlan => "Planta baixa",
            PlanViewKind::CeilingPlan => "Forro refletido",
        }
    }
}

/// How a view is duplicated (`DP`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuplicateMode {
    /// A copy without dimensions and annotations.
    Plain,
    /// A copy with them.
    WithAnnotations,
    /// A crop of the same view: it keeps following its parent's graphics.
    Dependent,
}

/// A named plan view of a floor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanView {
    pub id: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "is_floor_plan")]
    pub kind: PlanViewKind,
    /// A dependent view's parent: its graphics, scale and template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    /// The part of the plan the view shows (corners, metres).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[Point; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_id: Option<u64>,
    #[serde(default)]
    pub scale: DrawingScale,
    #[serde(default)]
    pub detail: DetailLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_range: Option<ViewRange>,
    #[serde(default)]
    pub visibility: VisibilityGraphics,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FilterUse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<u64>,
    /// The phase the view looks at (the last when `None`) and its filter (T-16).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_filter: Option<crate::domain::phasing::PhaseFilter>,
    /// The design options the view shows (the primary when a set is missing).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<crate::domain::phasing::OptionChoice>,
}

/// A view's settings once its template has been applied.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectiveView {
    pub scale: DrawingScale,
    pub detail: DetailLevel,
    pub view_range: Option<ViewRange>,
    pub visibility: VisibilityGraphics,
    pub filters: Vec<FilterUse>,
    pub phase_filter: Option<crate::domain::phasing::PhaseFilter>,
}

/// What a view hides and how it draws the rest, ready to paint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedView {
    /// The crop of the view on the plan, when it has one (T-15).
    pub crop: Option<[Point; 2]>,
    pub hidden: HashSet<Element>,
    pub hidden_categories: Vec<StyleCategory>,
    pub elements: Vec<(Element, GraphicOverride)>,
    pub categories: Vec<(StyleCategory, GraphicOverride)>,
}

impl ResolvedView {
    /// How `element` (of `category`) is drawn: its own override, else its
    /// filter's, laid over its category's.
    pub fn override_for(
        &self,
        element: Element,
        category: StyleCategory,
    ) -> Option<GraphicOverride> {
        let base = self
            .categories
            .iter()
            .find(|(cat, _)| *cat == category)
            .map(|(_, graphics)| graphics.clone());
        let own = self
            .elements
            .iter()
            .find(|(el, _)| *el == element)
            .map(|(_, graphics)| graphics.clone());
        match (base, own) {
            (Some(base), Some(own)) => Some(base.merged(&own)),
            (base, own) => own.or(base),
        }
        .filter(|graphics| !graphics.is_empty())
    }

    pub fn category_override(&self, category: StyleCategory) -> Option<&GraphicOverride> {
        self.categories
            .iter()
            .find(|(cat, _)| *cat == category)
            .map(|(_, graphics)| graphics)
            .filter(|graphics| !graphics.is_empty())
    }
}

/// Where a `VV` change goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsTarget {
    View(u64),
    Template(u64),
}

impl ProjectGraphics {
    fn next_view_id(&self) -> u64 {
        self.views
            .iter()
            .map(|view| view.id)
            .chain(self.templates.iter().map(|template| template.id))
            .max()
            .unwrap_or(0)
            + 1
    }

    pub fn view(&self, id: u64) -> Option<&PlanView> {
        self.views.iter().find(|view| view.id == id)
    }

    pub fn template(&self, id: u64) -> Option<&ViewTemplate> {
        self.templates.iter().find(|template| template.id == id)
    }

    /// A new plan view of `floor_id` at `scale`; returns its id.
    pub fn add_view(
        &mut self,
        name: &str,
        floor_id: Option<u64>,
        scale: DrawingScale,
    ) -> Result<u64, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Dê um nome à vista.".to_owned());
        }
        if self.views.len() >= 256 {
            return Err("O projeto já tem 256 vistas.".to_owned());
        }
        let id = self.next_view_id();
        self.views.push(PlanView {
            id,
            name: name.to_owned(),
            kind: PlanViewKind::FloorPlan,
            parent: None,
            crop: None,
            floor_id,
            scale,
            detail: DetailLevel::Medium,
            view_range: None,
            visibility: VisibilityGraphics::default(),
            filters: Vec::new(),
            template_id: None,
            phase: None,
            phase_filter: None,
            options: Vec::new(),
        });
        Ok(id)
    }

    /// Removes view `id` and the views dependent on it.
    pub fn remove_view(&mut self, id: u64) -> bool {
        let before = self.views.len();
        self.views
            .retain(|view| view.id != id && view.parent != Some(id));
        if self
            .active_view
            .is_some_and(|active| self.view(active).is_none())
        {
            self.active_view = None;
        }
        self.views.len() < before
    }

    /// Makes view `id` a floor plan or a reflected ceiling plan.
    pub fn set_view_kind(&mut self, id: u64, kind: PlanViewKind) -> Result<(), String> {
        let view = self
            .views
            .iter_mut()
            .find(|view| view.id == id)
            .ok_or("Vista não encontrada.")?;
        view.kind = kind;
        Ok(())
    }

    /// Updates view `id`'s sheet export scale.
    pub fn set_view_scale(&mut self, id: u64, scale: DrawingScale) -> Result<(), String> {
        let view = self
            .views
            .iter_mut()
            .find(|view| view.id == id)
            .ok_or("Vista não encontrada.")?;
        view.scale = scale;
        Ok(())
    }

    /// Duplicates view `id` (`DP`); returns the new view's id.
    pub fn duplicate_view(
        &mut self,
        id: u64,
        mode: DuplicateMode,
        name: Option<&str>,
    ) -> Result<u64, String> {
        let source = self.view(id).ok_or("Vista não encontrada.")?.clone();
        if mode == DuplicateMode::Dependent && source.parent.is_some() {
            return Err(
                "Uma vista dependente não tem dependentes; duplique a vista principal.".to_owned(),
            );
        }
        let suffix = match mode {
            DuplicateMode::Plain => "cópia",
            DuplicateMode::WithAnnotations => "cópia com anotações",
            DuplicateMode::Dependent => "dependente",
        };
        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{} — {suffix}", source.name));
        let new_id = self.add_view(&name, source.floor_id, source.scale)?;
        let Some(view) = self.views.iter_mut().find(|view| view.id == new_id) else {
            return Err("Vista não encontrada.".to_owned());
        };
        view.kind = source.kind;
        match mode {
            DuplicateMode::Dependent => {
                view.parent = Some(id);
                view.crop = source.crop;
            }
            DuplicateMode::Plain | DuplicateMode::WithAnnotations => {
                view.detail = source.detail;
                view.view_range = source.view_range;
                view.visibility = source.visibility.clone();
                view.filters = source.filters.clone();
                view.template_id = source.template_id;
                view.crop = source.crop;
                view.phase = source.phase;
                view.phase_filter = source.phase_filter;
                view.options = source.options.clone();
                if mode == DuplicateMode::Plain {
                    for category in [StyleCategory::Dimensions, StyleCategory::Annotations] {
                        view.visibility
                            .set_category(category, false, GraphicOverride::default());
                    }
                }
            }
        }
        Ok(new_id)
    }

    /// Crops view `id` to the rectangle between `a` and `b` (or uncrops).
    pub fn set_view_crop(&mut self, id: u64, crop: Option<(Point, Point)>) -> Result<(), String> {
        let crop = match crop {
            Some((a, b)) => {
                if !a.is_finite() || !b.is_finite() {
                    return Err("Recorte inválido.".to_owned());
                }
                let min = Point::new(a.x.min(b.x), a.y.min(b.y));
                let max = Point::new(a.x.max(b.x), a.y.max(b.y));
                if max.x - min.x < 0.5 || max.y - min.y < 0.5 {
                    return Err("O recorte precisa de pelo menos 0,5 × 0,5 m.".to_owned());
                }
                Some([min, max])
            }
            None => None,
        };
        let view = self
            .views
            .iter_mut()
            .find(|view| view.id == id)
            .ok_or("Vista não encontrada.")?;
        view.crop = crop;
        Ok(())
    }

    /// A named template copied from view `view_id`'s current settings.
    pub fn template_from_view(&mut self, view_id: u64, name: &str) -> Result<u64, String> {
        let effective = self
            .effective_view(view_id)
            .ok_or("Vista não encontrada.")?;
        let name = name.trim();
        if name.is_empty() {
            return Err("Dê um nome ao modelo de vista.".to_owned());
        }
        let id = self.next_view_id();
        self.templates.push(ViewTemplate {
            id,
            name: name.to_owned(),
            includes: TemplateIncludes::default(),
            scale: effective.scale,
            detail: effective.detail,
            view_range: effective.view_range.unwrap_or(self.view_range),
            visibility: effective.visibility,
            filters: effective.filters,
            phase_filter: effective.phase_filter,
        });
        Ok(id)
    }

    pub fn remove_template(&mut self, id: u64) -> bool {
        let before = self.templates.len();
        self.templates.retain(|template| template.id != id);
        for view in &mut self.views {
            if view.template_id == Some(id) {
                view.template_id = None;
            }
        }
        self.templates.len() < before
    }

    /// Links view `view_id` to template `template` (or frees it).
    pub fn set_view_template(&mut self, view_id: u64, template: Option<u64>) -> Result<(), String> {
        if let Some(id) = template
            && self.template(id).is_none()
        {
            return Err("Modelo de vista não encontrado.".to_owned());
        }
        let view = self
            .views
            .iter_mut()
            .find(|view| view.id == view_id)
            .ok_or("Vista não encontrada.")?;
        view.template_id = template;
        Ok(())
    }

    /// The settings view `id` really uses, its template applied; a
    /// dependent view uses its parent's.
    pub fn effective_view(&self, id: u64) -> Option<EffectiveView> {
        let own = self.view(id)?;
        let view = match own.parent.and_then(|parent| self.view(parent)) {
            Some(parent) if parent.parent.is_none() => parent,
            _ => own,
        };
        let mut out = EffectiveView {
            scale: view.scale,
            detail: view.detail,
            view_range: view.view_range,
            visibility: view.visibility.clone(),
            filters: view.filters.clone(),
            phase_filter: view.phase_filter,
        };
        if let Some(template) = view.template_id.and_then(|id| self.template(id)) {
            let includes = template.includes;
            if includes.scale {
                out.scale = template.scale;
            }
            if includes.detail {
                out.detail = template.detail;
            }
            if includes.view_range {
                out.view_range = Some(template.view_range);
            }
            if includes.visibility {
                // The template's categories; the view keeps its own elements.
                out.visibility.categories = template.visibility.categories.clone();
            }
            if includes.filters {
                out.filters = template.filters.clone();
            }
            if includes.phase && template.phase_filter.is_some() {
                out.phase_filter = template.phase_filter;
            }
        }
        Some(out)
    }

    fn target_visibility(
        &mut self,
        target: GraphicsTarget,
    ) -> Result<&mut VisibilityGraphics, String> {
        match target {
            GraphicsTarget::View(id) => self
                .views
                .iter_mut()
                .find(|view| view.id == id)
                .map(|view| &mut view.visibility)
                .ok_or("Vista não encontrada.".to_owned()),
            GraphicsTarget::Template(id) => self
                .templates
                .iter_mut()
                .find(|template| template.id == id)
                .map(|template| &mut template.visibility)
                .ok_or("Modelo de vista não encontrado.".to_owned()),
        }
    }

    fn target_filters(&mut self, target: GraphicsTarget) -> Result<&mut Vec<FilterUse>, String> {
        match target {
            GraphicsTarget::View(id) => self
                .views
                .iter_mut()
                .find(|view| view.id == id)
                .map(|view| &mut view.filters)
                .ok_or("Vista não encontrada.".to_owned()),
            GraphicsTarget::Template(id) => self
                .templates
                .iter_mut()
                .find(|template| template.id == id)
                .map(|template| &mut template.filters)
                .ok_or("Modelo de vista não encontrado.".to_owned()),
        }
    }

    fn check_override(&self, graphics: &GraphicOverride) -> Result<(), String> {
        if graphics
            .pen
            .is_some_and(|pen| usize::from(pen) > super::PEN_COUNT)
        {
            return Err("As penas vão de 0 a 16.".to_owned());
        }
        if graphics.transparency > 100 {
            return Err("A transparência vai de 0 a 100 %.".to_owned());
        }
        if let Some(name) = &graphics.pattern
            && self.pattern(name).is_none()
        {
            return Err(format!("Padrão de linha \"{name}\" não existe."));
        }
        Ok(())
    }

    /// `VV` for a category of a view or template.
    pub fn set_category_graphics(
        &mut self,
        target: GraphicsTarget,
        category: StyleCategory,
        visible: bool,
        graphics: GraphicOverride,
    ) -> Result<(), String> {
        self.check_override(&graphics)?;
        self.target_visibility(target)?
            .set_category(category, visible, graphics);
        Ok(())
    }

    /// `VV` for one element of a view (hidden in it, or drawn its own way).
    pub fn set_element_graphics(
        &mut self,
        view_id: u64,
        element: Element,
        visible: bool,
        graphics: GraphicOverride,
    ) -> Result<(), String> {
        self.check_override(&graphics)?;
        self.target_visibility(GraphicsTarget::View(view_id))?
            .set_element(element, visible, graphics);
        Ok(())
    }

    /// A new filter; returns its id.
    pub fn add_filter(&mut self, filter: ViewFilter) -> Result<u64, String> {
        if self.filters.len() >= MAX_FILTERS {
            return Err("O projeto já tem 64 filtros de vista.".to_owned());
        }
        if filter.name.trim().is_empty() {
            return Err("Dê um nome ao filtro.".to_owned());
        }
        if filter.rules.is_empty() && filter.categories.is_empty() {
            return Err("O filtro precisa de uma categoria ou de uma regra.".to_owned());
        }
        let id = self.filters.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        self.filters.push(ViewFilter { id, ..filter });
        Ok(id)
    }

    pub fn remove_filter(&mut self, id: u64) -> bool {
        let before = self.filters.len();
        self.filters.retain(|filter| filter.id != id);
        for view in &mut self.views {
            view.filters.retain(|used| used.filter_id != id);
        }
        for template in &mut self.templates {
            template.filters.retain(|used| used.filter_id != id);
        }
        self.filters.len() < before
    }

    /// Applies filter `filter_id` in a view or template: hide what passes,
    /// or draw it with `graphics`; `None` takes the filter off.
    pub fn set_filter_use(
        &mut self,
        target: GraphicsTarget,
        filter_id: u64,
        usage: Option<(bool, GraphicOverride)>,
    ) -> Result<(), String> {
        if !self.filters.iter().any(|filter| filter.id == filter_id) {
            return Err("Filtro não encontrado.".to_owned());
        }
        if let Some((_, graphics)) = &usage {
            self.check_override(graphics)?;
        }
        let uses = self.target_filters(target)?;
        uses.retain(|used| used.filter_id != filter_id);
        if let Some((visible, graphics)) = usage {
            uses.push(FilterUse {
                filter_id,
                visible,
                graphics,
            });
        }
        Ok(())
    }
}

impl Project {
    /// What view `id` hides and how it draws the rest.
    pub fn resolve_view(&self, id: u64) -> Option<ResolvedView> {
        let effective = self.graphics.effective_view(id)?;
        let mut out = ResolvedView {
            crop: self.graphics.view(id).and_then(|view| view.crop),
            ..ResolvedView::default()
        };
        for entry in &effective.visibility.categories {
            if entry.visible {
                if !entry.graphics.is_empty() {
                    out.categories
                        .push((entry.category, entry.graphics.clone()));
                }
            } else {
                out.hidden_categories.push(entry.category);
            }
        }
        let elements = self.elements();
        for element in &elements {
            if out
                .hidden_categories
                .contains(&self.element_style_category(*element))
            {
                out.hidden.insert(*element);
            }
        }
        // Phases and design options come before the filters (T-16).
        if self.phasing.is_active() {
            let view = self.graphics.view(id);
            let phase = view
                .and_then(|view| view.phase)
                .unwrap_or_else(|| self.phasing.last());
            let filter = effective.phase_filter.unwrap_or_default();
            let (hidden, overrides) = self.phase_graphics(phase, filter);
            out.hidden.extend(hidden);
            out.elements.extend(overrides);
            let choices = view.map(|view| view.options.clone()).unwrap_or_default();
            out.hidden.extend(self.hidden_by_options(&choices));
        }
        // Filters, in order: hide what passes, or draw it their way.
        for used in &effective.filters {
            let Some(filter) = self
                .graphics
                .filters
                .iter()
                .find(|f| f.id == used.filter_id)
            else {
                continue;
            };
            for element in &elements {
                if !self.element_matches_filter(*element, filter) {
                    continue;
                }
                if !used.visible {
                    out.hidden.insert(*element);
                } else if !used.graphics.is_empty() {
                    match out.elements.iter_mut().find(|(el, _)| el == element) {
                        Some((_, graphics)) => *graphics = graphics.merged(&used.graphics),
                        None => out.elements.push((*element, used.graphics.clone())),
                    }
                }
            }
        }
        // The element's own setting comes last and wins.
        for entry in &effective.visibility.elements {
            if !entry.visible {
                out.hidden.insert(entry.element);
            } else {
                out.hidden.remove(&entry.element);
                if !entry.graphics.is_empty() {
                    match out.elements.iter_mut().find(|(el, _)| *el == entry.element) {
                        Some((_, graphics)) => *graphics = graphics.merged(&entry.graphics),
                        None => out.elements.push((entry.element, entry.graphics.clone())),
                    }
                }
            }
        }
        Some(out)
    }

    /// A copy without `hidden` (walls take their doors and windows along;
    /// rooms stay when their walls are hidden, only their fill goes).
    pub fn without_elements(&self, hidden: &HashSet<Element>) -> Project {
        let mut out = self.clone();
        if hidden.is_empty() {
            return out;
        }
        out.walls
            .retain(|wall| !hidden.contains(&Element::Wall(wall.id)));
        let walls: HashSet<u64> = out.walls.iter().map(|wall| wall.id).collect();
        out.openings.retain(|opening| {
            !hidden.contains(&Element::Opening(opening.id)) && walls.contains(&opening.wall_id)
        });
        out.rooms
            .retain(|room| !hidden.contains(&Element::Room(room.id)));
        out.fixtures
            .retain(|fixture| !hidden.contains(&Element::Fixture(fixture.id)));
        out.drawings
            .retain(|drawing| !hidden.contains(&Element::Drawing(drawing.id)));
        if let Some(terrain) = &out.terrain
            && hidden.contains(&Element::Terrain(terrain.id))
        {
            out.terrain = None;
        }
        out
    }

    /// The project as plan view `id` shows it: its floor active, its scale on
    /// the sheet, its view range, without what it hides, and with its
    /// graphics ready for the sheet writer.
    pub fn for_plan_view(&self, id: u64) -> Option<Project> {
        let view = self.graphics.view(id)?.clone();
        let effective = self.graphics.effective_view(id)?;
        // The view's floor first: its filters judge that floor's elements.
        let mut base = self.clone();
        if let Some(floor) = view.floor_id
            && base.floors.active_floor_id != Some(floor)
            && base.floors.levels.iter().any(|level| level.id == floor)
        {
            base.switch_floor(floor).ok()?;
        }
        let resolved = base.resolve_view(id)?;
        let mut out = base.without_elements(&resolved.hidden);
        out.sheet.scale = effective.scale;
        if let Some(range) = effective.view_range {
            out.graphics.view_range = range;
            out.graphics.floor_ranges.clear();
        }
        // The reflected ceiling plan (T-15).
        if view.kind == PlanViewKind::CeilingPlan {
            let range = effective
                .view_range
                .unwrap_or_else(super::ViewRange::ceiling);
            out = out.ceiling_display(&range);
        }
        out.graphics.rendering = Some(resolved);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;
    use crate::domain::graphics::filters::{FilterOp, FilterRule};

    fn house() -> Project {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project
    }

    #[test]
    fn categories_filters_and_elements_hide_and_recolour_in_that_order() {
        let mut project = house();
        let view = project
            .graphics
            .add_view("Planta de layout", None, DrawingScale::S1_50)
            .unwrap();
        let wall = Element::Wall(project.walls[0].id);
        let room = Element::Room(project.rooms[0].id);

        // Hiding the rooms category hides the room.
        project
            .graphics
            .set_category_graphics(
                GraphicsTarget::View(view),
                StyleCategory::Rooms,
                false,
                GraphicOverride::default(),
            )
            .unwrap();
        let resolved = project.resolve_view(view).unwrap();
        assert!(resolved.hidden.contains(&room));
        assert!(!resolved.hidden.contains(&wall));

        // A filter paints every wall longer than 3,5 m blue.
        let long = project
            .graphics
            .add_filter(ViewFilter {
                id: 0,
                name: "Paredes longas".to_owned(),
                categories: vec![StyleCategory::Walls],
                rules: vec![FilterRule {
                    parameter: "Comprimento".to_owned(),
                    op: FilterOp::Greater,
                    value: "3,5".to_owned(),
                }],
            })
            .unwrap();
        let blue = GraphicOverride {
            color: Some([40, 120, 210]),
            ..GraphicOverride::default()
        };
        project
            .graphics
            .set_filter_use(GraphicsTarget::View(view), long, Some((true, blue.clone())))
            .unwrap();
        let resolved = project.resolve_view(view).unwrap();
        let four_metres = project
            .walls
            .iter()
            .find(|w| (w.length() - 4.0).abs() < 1e-6)
            .map(|w| Element::Wall(w.id))
            .unwrap();
        let three_metres = project
            .walls
            .iter()
            .find(|w| (w.length() - 3.0).abs() < 1e-6)
            .map(|w| Element::Wall(w.id))
            .unwrap();
        assert_eq!(
            resolved
                .override_for(four_metres, StyleCategory::Walls)
                .and_then(|g| g.color),
            Some([40, 120, 210])
        );
        assert!(
            resolved
                .override_for(three_metres, StyleCategory::Walls)
                .is_none()
        );

        // The element's own setting wins: shown again, halftone.
        project
            .graphics
            .set_category_graphics(
                GraphicsTarget::View(view),
                StyleCategory::Rooms,
                true,
                GraphicOverride::default(),
            )
            .unwrap();
        project
            .graphics
            .set_element_graphics(view, wall, false, GraphicOverride::default())
            .unwrap();
        let shown = project.for_plan_view(view).unwrap();
        assert_eq!(shown.walls.len(), 3);
        assert!(shown.graphics.rendering.is_some());

        assert!(project.graphics.remove_filter(long));
        assert!(project.graphics.view(view).unwrap().filters.is_empty());
    }

    #[test]
    fn changing_a_template_changes_every_view_that_uses_it() {
        let mut project = house();
        let first = project
            .graphics
            .add_view("Térreo", None, DrawingScale::S1_50)
            .unwrap();
        let second = project
            .graphics
            .add_view("Térreo — layout", None, DrawingScale::S1_100)
            .unwrap();
        let template = project
            .graphics
            .template_from_view(first, "Executivo 1:50")
            .unwrap();
        project
            .graphics
            .set_view_template(second, Some(template))
            .unwrap();
        assert_eq!(
            project.graphics.effective_view(second).unwrap().scale,
            DrawingScale::S1_50
        );
        // Fixtures hidden in the template are hidden in the linked view.
        project
            .graphics
            .set_category_graphics(
                GraphicsTarget::Template(template),
                StyleCategory::Fixtures,
                false,
                GraphicOverride::default(),
            )
            .unwrap();
        let effective = project.graphics.effective_view(second).unwrap();
        assert!(
            effective
                .visibility
                .category(StyleCategory::Fixtures)
                .is_some_and(|entry| !entry.visible)
        );
        // The first view is not linked: unchanged.
        assert!(
            project
                .graphics
                .effective_view(first)
                .unwrap()
                .visibility
                .categories
                .is_empty()
        );
        // A template without the scale group leaves the view's own scale.
        project.graphics.templates[0].includes.scale = false;
        assert_eq!(
            project.graphics.effective_view(second).unwrap().scale,
            DrawingScale::S1_100
        );
        assert!(project.graphics.remove_template(template));
        assert_eq!(project.graphics.view(second).unwrap().template_id, None);
    }

    #[test]
    fn duplicates_copy_the_view_and_dependents_follow_their_parent_with_their_own_crop() {
        let mut project = house();
        let main = project
            .graphics
            .add_view("Térreo", None, DrawingScale::S1_50)
            .unwrap();
        project
            .graphics
            .set_category_graphics(
                GraphicsTarget::View(main),
                StyleCategory::Fixtures,
                false,
                GraphicOverride::default(),
            )
            .unwrap();
        // Without annotations: dimensions and notes hidden in the copy.
        let plain = project
            .graphics
            .duplicate_view(main, DuplicateMode::Plain, None)
            .unwrap();
        let copy = project.graphics.view(plain).unwrap();
        assert!(copy.name.contains("cópia"));
        assert!(
            copy.visibility
                .category(StyleCategory::Dimensions)
                .is_some_and(|c| !c.visible)
        );
        assert!(
            copy.visibility
                .category(StyleCategory::Fixtures)
                .is_some_and(|c| !c.visible)
        );
        let annotated = project
            .graphics
            .duplicate_view(main, DuplicateMode::WithAnnotations, Some("Com cotas"))
            .unwrap();
        assert!(
            project
                .graphics
                .view(annotated)
                .unwrap()
                .visibility
                .category(StyleCategory::Dimensions)
                .is_none()
        );

        // A dependent view keeps following the parent and has its own crop.
        let left = project
            .graphics
            .duplicate_view(main, DuplicateMode::Dependent, Some("Térreo — parte 1"))
            .unwrap();
        project
            .graphics
            .set_view_crop(left, Some((Point::new(0.0, 0.0), Point::new(2.0, 3.0))))
            .unwrap();
        project
            .graphics
            .set_category_graphics(
                GraphicsTarget::View(main),
                StyleCategory::Rooms,
                false,
                GraphicOverride::default(),
            )
            .unwrap();
        let effective = project.graphics.effective_view(left).unwrap();
        assert!(
            effective
                .visibility
                .category(StyleCategory::Rooms)
                .is_some_and(|c| !c.visible)
        );
        let resolved = project.resolve_view(left).unwrap();
        assert_eq!(
            resolved.crop,
            Some([Point::new(0.0, 0.0), Point::new(2.0, 3.0)])
        );
        assert!(
            project
                .graphics
                .duplicate_view(left, DuplicateMode::Dependent, None)
                .is_err()
        );
        assert!(
            project
                .graphics
                .set_view_crop(left, Some((Point::new(0.0, 0.0), Point::new(0.1, 0.1))))
                .is_err()
        );

        // A ceiling plan view draws the reflected ceiling plan.
        project
            .graphics
            .set_view_kind(plain, PlanViewKind::CeilingPlan)
            .unwrap();
        let ceiling = project.for_plan_view(plain).unwrap();
        assert_eq!(
            ceiling.graphics.view_range,
            crate::domain::graphics::ViewRange::ceiling()
        );

        // Removing the parent removes its dependents.
        assert!(project.graphics.remove_view(main));
        assert!(project.graphics.view(left).is_none());
    }
}
