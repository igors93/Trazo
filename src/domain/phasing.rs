//! Construction phases and design options (T-16): the reform of a house
//! that already exists.
//!
//! Phases run in order (by default *Existente* → *Construção nova*); every
//! element is created in one phase and may be demolished in a later one
//! (a door or window follows its wall unless it has its own phases). A view
//! looks at one phase through a phase filter and draws each element by its
//! status, in the Brazilian reform convention: what stays in grey, what is
//! demolished dashed in yellow, what is built in red. The quantities split
//! demolition from new work, and the structure is judged on the finished
//! house: what is demolished carries nothing.
//!
//! Design options are alternatives for part of the project (kitchen with an
//! island or a peninsula): each option holds its own elements, one is the
//! primary, the screen and each view show the chosen one, and *Aceitar
//! principal* keeps the primary and deletes the others.

use std::{borrow::Cow, collections::HashSet};

use serde::{Deserialize, Serialize};

use super::{element::Element, geometry::polygon_area, graphics::GraphicOverride, model::Project};

/// The yellow of what is demolished, the red of what is built and the grey
/// of what stays (NBR 6492 reform drawings).
pub const DEMOLISH_COLOR: [u8; 3] = [214, 160, 0];
pub const NEW_COLOR: [u8; 3] = [198, 40, 40];
pub const EXISTING_COLOR: [u8; 3] = [120, 128, 138];
/// Rubble takes this much more room than the wall it came from.
pub const RUBBLE_SWELL: f64 = 1.3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phase {
    pub id: u64,
    pub name: String,
}

/// When an element appears and, maybe, goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElementPhase {
    pub element: Element,
    pub created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demolished: Option<u64>,
}

/// What a view shows of the phases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseFilter {
    /// Existing in grey, demolished dashed yellow, new in red.
    #[default]
    ShowAll,
    /// The house as it is before the works.
    Existing,
    /// What stays in grey, what goes dashed in yellow.
    Demolition,
    /// What stays in grey, what is built in red.
    NewConstruction,
    /// The finished house, all in one colour.
    Final,
}

impl PhaseFilter {
    pub const ALL: [PhaseFilter; 5] = [
        PhaseFilter::ShowAll,
        PhaseFilter::Existing,
        PhaseFilter::Demolition,
        PhaseFilter::NewConstruction,
        PhaseFilter::Final,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PhaseFilter::ShowAll => "Mostrar tudo",
            PhaseFilter::Existing => "Existente",
            PhaseFilter::Demolition => "Demolição",
            PhaseFilter::NewConstruction => "Construção nova",
            PhaseFilter::Final => "Final",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            PhaseFilter::ShowAll => "tudo",
            PhaseFilter::Existing => "existente",
            PhaseFilter::Demolition => "demolicao",
            PhaseFilter::NewConstruction => "construcao_nova",
            PhaseFilter::Final => "final",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|filter| filter.key() == key || filter.label().to_lowercase() == key)
    }
}

/// An element's status as seen from one phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseStatus {
    /// Built before and still standing.
    Existing,
    /// Built before, demolished in this phase.
    Demolished,
    /// Built in this phase.
    New,
    /// Built and demolished in this phase (a shoring, a temporary wall).
    Temporary,
    /// Built in a later phase.
    Future,
    /// Demolished in an earlier phase.
    Gone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DesignOption {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptionSet {
    pub id: u64,
    pub name: String,
    pub options: Vec<DesignOption>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionMembership {
    pub element: Element,
    pub set: u64,
    pub option: u64,
}

/// Which option of a set a view (or the screen) shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionChoice {
    pub set: u64,
    pub option: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phasing {
    pub phases: Vec<Phase>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<ElementPhase>,
    /// The phase new elements are created in and the screen looks at.
    pub current: u64,
    /// What the screen shows of the phases.
    pub filter: PhaseFilter,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub option_sets: Vec<OptionSet>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub memberships: Vec<OptionMembership>,
    /// The options the screen shows (the primary when a set is missing).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shown_options: Vec<OptionChoice>,
}

impl Default for Phasing {
    fn default() -> Self {
        Self {
            phases: vec![
                Phase {
                    id: 1,
                    name: "Existente".to_owned(),
                },
                Phase {
                    id: 2,
                    name: "Construção nova".to_owned(),
                },
            ],
            elements: Vec::new(),
            current: 2,
            filter: PhaseFilter::ShowAll,
            option_sets: Vec::new(),
            memberships: Vec::new(),
            shown_options: Vec::new(),
        }
    }
}

/// Demolition against new work, for the budget and the rubble.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PhaseQuantities {
    pub demolished_wall_area_m2: f64,
    pub demolished_wall_volume_m3: f64,
    pub rubble_m3: f64,
    pub new_wall_area_m2: f64,
    pub new_wall_volume_m3: f64,
    pub kept_wall_area_m2: f64,
    pub demolished_openings: usize,
    pub new_openings: usize,
}

/// One option of a set, measured.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionSummary {
    pub option: u64,
    pub name: String,
    pub primary: bool,
    pub elements: usize,
    pub room_area_m2: f64,
    pub wall_area_m2: f64,
    pub cost_brl: f64,
}

impl Phasing {
    /// Phasing changes the drawings only once something is existing or
    /// demolished, or there are design options.
    pub fn is_active(&self) -> bool {
        !self.elements.is_empty() || !self.option_sets.is_empty()
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn index(&self, phase: u64) -> Option<usize> {
        self.phases.iter().position(|p| p.id == phase)
    }

    pub fn phase_name(&self, phase: u64) -> &str {
        self.phases
            .iter()
            .find(|p| p.id == phase)
            .map(|p| p.name.as_str())
            .unwrap_or("?")
    }

    /// The last phase: the finished house.
    pub fn last(&self) -> u64 {
        self.phases.last().map(|p| p.id).unwrap_or(self.current)
    }

    pub fn add_phase(&mut self, name: &str) -> Result<u64, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Dê um nome à fase.".to_owned());
        }
        if self.phases.len() >= 32 {
            return Err("O projeto já tem 32 fases.".to_owned());
        }
        let id = self.phases.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        self.phases.push(Phase {
            id,
            name: name.to_owned(),
        });
        Ok(id)
    }

    pub fn rename_phase(&mut self, id: u64, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Dê um nome à fase.".to_owned());
        }
        let phase = self
            .phases
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or("Fase não encontrada.")?;
        phase.name = name.to_owned();
        Ok(())
    }

    pub fn set_current(&mut self, id: u64) -> Result<(), String> {
        if self.index(id).is_none() {
            return Err("Fase não encontrada.".to_owned());
        }
        self.current = id;
        Ok(())
    }

    /// Option membership of `element`, if it belongs to an option.
    pub fn membership(&self, element: Element) -> Option<&OptionMembership> {
        self.memberships.iter().find(|m| m.element == element)
    }

    /// The option of `set` that is shown when `choices` say nothing: the
    /// primary.
    pub fn chosen_option(&self, set: u64, choices: &[OptionChoice]) -> Option<u64> {
        choices
            .iter()
            .find(|choice| choice.set == set)
            .map(|choice| choice.option)
            .or_else(|| {
                self.option_sets
                    .iter()
                    .find(|s| s.id == set)
                    .and_then(|s| s.options.iter().find(|o| o.primary).or(s.options.first()))
                    .map(|o| o.id)
            })
    }

    pub fn add_option_set(&mut self, name: &str, options: &[&str]) -> Result<u64, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Dê um nome ao conjunto de opções.".to_owned());
        }
        if options.len() < 2 {
            return Err("Um conjunto tem pelo menos duas opções.".to_owned());
        }
        let id = self.option_sets.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let options = options
            .iter()
            .enumerate()
            .map(|(index, option)| DesignOption {
                id: index as u64 + 1,
                name: option.trim().to_owned(),
                primary: index == 0,
            })
            .collect();
        self.option_sets.push(OptionSet {
            id,
            name: name.to_owned(),
            options,
        });
        Ok(id)
    }

    pub fn set_primary(&mut self, set: u64, option: u64) -> Result<(), String> {
        let set = self
            .option_sets
            .iter_mut()
            .find(|s| s.id == set)
            .ok_or("Conjunto de opções não encontrado.")?;
        if !set.options.iter().any(|o| o.id == option) {
            return Err("Opção não encontrada.".to_owned());
        }
        for candidate in &mut set.options {
            candidate.primary = candidate.id == option;
        }
        Ok(())
    }
}

fn wall_side_area(project: &Project, wall_id: u64) -> (f64, f64) {
    let Some(wall) = project.walls.iter().find(|wall| wall.id == wall_id) else {
        return (0.0, 0.0);
    };
    let height = wall.height_m.unwrap_or(project.wall_height);
    let openings: f64 = project
        .openings
        .iter()
        .filter(|opening| opening.wall_id == wall_id)
        .map(|opening| opening.width() * opening.height().unwrap_or(height).min(height))
        .sum();
    let area = (wall.length() * height - openings).max(0.0);
    (area, area * wall.thickness())
}

impl Project {
    /// When `element` is created and demolished (an opening follows its wall).
    pub fn element_phase(&self, element: Element) -> ElementPhase {
        let phasing = &self.phasing;
        if let Some(own) = phasing.elements.iter().find(|e| e.element == element) {
            return *own;
        }
        if let Element::Opening(id) = element
            && let Some(opening) = self.openings.iter().find(|o| o.id == id)
            && let Some(host) = phasing
                .elements
                .iter()
                .find(|e| e.element == Element::Wall(opening.wall_id))
        {
            return ElementPhase { element, ..*host };
        }
        ElementPhase {
            element,
            created: phasing.last(),
            demolished: None,
        }
    }

    /// The status of `element` seen from `phase`.
    pub fn phase_status(&self, element: Element, phase: u64) -> PhaseStatus {
        let phasing = &self.phasing;
        let entry = self.element_phase(element);
        let at = phasing.index(phase).unwrap_or(phasing.phases.len());
        let created = phasing.index(entry.created).unwrap_or(phasing.phases.len());
        let demolished = entry.demolished.and_then(|d| phasing.index(d));
        if created > at {
            return PhaseStatus::Future;
        }
        match demolished {
            Some(d) if d < at => PhaseStatus::Gone,
            Some(d) if d == at && created == at => PhaseStatus::Temporary,
            Some(d) if d == at => PhaseStatus::Demolished,
            _ if created == at => PhaseStatus::New,
            _ => PhaseStatus::Existing,
        }
    }

    /// Sets `element`'s phases; refuses a demolition before the creation.
    pub fn set_element_phase(
        &mut self,
        element: Element,
        created: u64,
        demolished: Option<u64>,
    ) -> Result<(), String> {
        if !self.element_exists(element) {
            return Err("Elemento não encontrado.".to_owned());
        }
        let phasing = &self.phasing;
        let c = phasing
            .index(created)
            .ok_or("Fase de criação não encontrada.")?;
        if let Some(d) = demolished {
            let d = phasing
                .index(d)
                .ok_or("Fase de demolição não encontrada.")?;
            if d < c {
                return Err("A demolição não pode vir antes da construção.".to_owned());
            }
        }
        let last = phasing.last();
        self.phasing.elements.retain(|e| e.element != element);
        if created != last || demolished.is_some() {
            self.phasing.elements.push(ElementPhase {
                element,
                created,
                demolished,
            });
        }
        Ok(())
    }

    /// Marks `elements` as existing before the works (the first phase).
    pub fn mark_existing(&mut self, elements: &[Element]) -> Result<usize, String> {
        let first = self
            .phasing
            .phases
            .first()
            .map(|p| p.id)
            .ok_or("Sem fases.")?;
        for element in elements {
            let demolished = self.element_phase(*element).demolished;
            self.set_element_phase(*element, first, demolished)?;
        }
        Ok(elements.len())
    }

    /// `DW`: demolishes `elements` in the current phase (they must exist
    /// before it).
    pub fn demolish(&mut self, elements: &[Element]) -> Result<usize, String> {
        let current = self.phasing.current;
        let mut count = 0;
        for element in elements {
            let entry = self.element_phase(*element);
            let created = self.phasing.index(entry.created).unwrap_or(0);
            let now = self.phasing.index(current).unwrap_or(0);
            if created > now {
                return Err(
                    "Só se demole o que já existe: marque o elemento como existente antes."
                        .to_owned(),
                );
            }
            self.set_element_phase(*element, entry.created, Some(current))?;
            count += 1;
        }
        Ok(count)
    }

    /// What a view at `phase` with `filter` hides and how it draws the rest.
    pub fn phase_graphics(
        &self,
        phase: u64,
        filter: PhaseFilter,
    ) -> (HashSet<Element>, Vec<(Element, GraphicOverride)>) {
        let mut hidden = HashSet::new();
        let mut overrides = Vec::new();
        if !self.phasing.is_active() {
            return (hidden, overrides);
        }
        let grey = GraphicOverride {
            color: Some(EXISTING_COLOR),
            halftone: true,
            ..GraphicOverride::default()
        };
        let yellow = GraphicOverride {
            color: Some(DEMOLISH_COLOR),
            pattern: Some("Tracejada".to_owned()),
            ..GraphicOverride::default()
        };
        let red = GraphicOverride {
            color: Some(NEW_COLOR),
            ..GraphicOverride::default()
        };
        for element in self.elements() {
            let status = self.phase_status(element, phase);
            let shown = match (filter, status) {
                (_, PhaseStatus::Future | PhaseStatus::Gone) => None,
                (PhaseFilter::ShowAll, PhaseStatus::Existing) => Some(Some(grey.clone())),
                (PhaseFilter::ShowAll, PhaseStatus::Demolished | PhaseStatus::Temporary) => {
                    Some(Some(yellow.clone()))
                }
                (PhaseFilter::ShowAll, PhaseStatus::New) => Some(Some(red.clone())),
                (PhaseFilter::Existing, PhaseStatus::Existing | PhaseStatus::Demolished) => {
                    Some(None)
                }
                (PhaseFilter::Existing, _) => None,
                (PhaseFilter::Demolition, PhaseStatus::Existing) => Some(Some(grey.clone())),
                (PhaseFilter::Demolition, PhaseStatus::Demolished | PhaseStatus::Temporary) => {
                    Some(Some(yellow.clone()))
                }
                (PhaseFilter::Demolition, PhaseStatus::New) => None,
                (PhaseFilter::NewConstruction, PhaseStatus::Existing) => Some(Some(grey.clone())),
                (PhaseFilter::NewConstruction, PhaseStatus::New) => Some(Some(red.clone())),
                (PhaseFilter::NewConstruction, _) => None,
                (PhaseFilter::Final, PhaseStatus::Existing | PhaseStatus::New) => Some(None),
                (PhaseFilter::Final, _) => None,
            };
            match shown {
                None => {
                    hidden.insert(element);
                }
                Some(Some(graphics)) => overrides.push((element, graphics)),
                Some(None) => {}
            }
        }
        (hidden, overrides)
    }

    /// The elements of design options not chosen by `choices`.
    pub fn hidden_by_options(&self, choices: &[OptionChoice]) -> HashSet<Element> {
        self.phasing
            .memberships
            .iter()
            .filter(|m| self.phasing.chosen_option(m.set, choices) != Some(m.option))
            .map(|m| m.element)
            .collect()
    }

    /// The finished house: what is demolished or only in options not chosen
    /// is gone. The structure and the safety checks are judged on it.
    pub fn final_state(&self) -> Cow<'_, Project> {
        if !self.phasing.is_active() {
            return Cow::Borrowed(self);
        }
        let last = self.phasing.last();
        let mut gone: HashSet<Element> = self
            .elements()
            .into_iter()
            .filter(|element| {
                matches!(
                    self.phase_status(*element, last),
                    PhaseStatus::Gone | PhaseStatus::Demolished | PhaseStatus::Temporary
                )
            })
            .collect();
        gone.extend(self.hidden_by_options(&self.phasing.shown_options));
        if gone.is_empty() {
            return Cow::Borrowed(self);
        }
        Cow::Owned(self.without_elements(&gone))
    }

    /// Demolition against new work.
    pub fn phase_quantities(&self) -> PhaseQuantities {
        let mut out = PhaseQuantities::default();
        let last = self.phasing.last();
        for wall in &self.walls {
            let element = Element::Wall(wall.id);
            let entry = self.element_phase(element);
            let (area, volume) = wall_side_area(self, wall.id);
            let first = self.phasing.phases.first().map(|p| p.id);
            if entry.demolished.is_some() {
                out.demolished_wall_area_m2 += area;
                out.demolished_wall_volume_m3 += volume;
            } else if Some(entry.created) == first && entry.created != last {
                out.kept_wall_area_m2 += area;
            } else {
                out.new_wall_area_m2 += area;
                out.new_wall_volume_m3 += volume;
            }
        }
        for opening in &self.openings {
            let entry = self.element_phase(Element::Opening(opening.id));
            let first = self.phasing.phases.first().map(|p| p.id);
            if entry.demolished.is_some() {
                out.demolished_openings += 1;
            } else if Some(entry.created) != first || entry.created == last {
                out.new_openings += 1;
            }
        }
        out.rubble_m3 = out.demolished_wall_volume_m3 * RUBBLE_SWELL;
        out
    }

    /// Puts `elements` in option `option` of `set`.
    pub fn assign_to_option(
        &mut self,
        elements: &[Element],
        set: u64,
        option: u64,
    ) -> Result<(), String> {
        let exists = self
            .phasing
            .option_sets
            .iter()
            .find(|s| s.id == set)
            .is_some_and(|s| s.options.iter().any(|o| o.id == option));
        if !exists {
            return Err("Opção de projeto não encontrada.".to_owned());
        }
        for element in elements {
            if !self.element_exists(*element) {
                return Err("Elemento não encontrado.".to_owned());
            }
            self.phasing.memberships.retain(|m| m.element != *element);
            self.phasing.memberships.push(OptionMembership {
                element: *element,
                set,
                option,
            });
        }
        Ok(())
    }

    /// Each option of `set` measured: its rooms' area, its walls and the
    /// cost of the project built with it.
    pub fn compare_options(&self, set: u64) -> Result<Vec<OptionSummary>, String> {
        let options = self
            .phasing
            .option_sets
            .iter()
            .find(|s| s.id == set)
            .ok_or("Conjunto de opções não encontrado.")?
            .options
            .clone();
        let mut out = Vec::new();
        for option in options {
            let mut choices = self.phasing.shown_options.clone();
            choices.retain(|choice| choice.set != set);
            choices.push(OptionChoice {
                set,
                option: option.id,
            });
            let variant = self.without_elements(&self.hidden_by_options(&choices));
            let members: Vec<Element> = self
                .phasing
                .memberships
                .iter()
                .filter(|m| m.set == set && m.option == option.id)
                .map(|m| m.element)
                .collect();
            let room_area_m2 = members
                .iter()
                .filter_map(|element| match element {
                    Element::Room(id) => variant
                        .rooms
                        .iter()
                        .find(|room| room.id == *id)
                        .and_then(|room| variant.room_polygon(room))
                        .map(|poly| polygon_area(&poly)),
                    _ => None,
                })
                .sum();
            let wall_area_m2 = members
                .iter()
                .filter_map(|element| match element {
                    Element::Wall(id) => Some(wall_side_area(&variant, *id).0),
                    _ => None,
                })
                .sum();
            out.push(OptionSummary {
                option: option.id,
                name: option.name.clone(),
                primary: option.primary,
                elements: members.len(),
                room_area_m2,
                wall_area_m2,
                cost_brl: variant.cost_estimate().grand_total_brl,
            });
        }
        Ok(out)
    }

    /// *Aceitar principal*: keeps the primary option's elements in the main
    /// model, deletes the other options' and removes the set.
    pub fn accept_primary(&mut self, set: u64) -> Result<usize, String> {
        let primary = self
            .phasing
            .option_sets
            .iter()
            .find(|s| s.id == set)
            .ok_or("Conjunto de opções não encontrado.")?
            .options
            .iter()
            .find(|o| o.primary)
            .map(|o| o.id)
            .ok_or("O conjunto não tem opção principal.")?;
        let discarded: Vec<Element> = self
            .phasing
            .memberships
            .iter()
            .filter(|m| m.set == set && m.option != primary)
            .map(|m| m.element)
            .collect();
        let deleted = self.delete_elements(&discarded);
        self.phasing.memberships.retain(|m| m.set != set);
        self.phasing.option_sets.retain(|s| s.id != set);
        self.phasing
            .shown_options
            .retain(|choice| choice.set != set);
        Ok(deleted)
    }

    /// The reform sheets: the house as it is, what to demolish and build,
    /// and the finished house; a plan view and a sheet of the set each.
    pub fn generate_reform_sheets(&mut self) -> Result<Vec<u64>, String> {
        if !self.phasing.is_active() {
            return Err(
                "Marque primeiro o que já existe (fase Existente) e o que será demolido."
                    .to_owned(),
            );
        }
        let floor = self.floors.active_floor_id;
        let scale = self.sheet.scale;
        let last = self.phasing.last();
        let mut sheets = Vec::new();
        for (name, filter) in [
            ("Reforma — existente", PhaseFilter::Existing),
            ("Reforma — demolir e construir", PhaseFilter::ShowAll),
            ("Reforma — final", PhaseFilter::Final),
        ] {
            let view = self.graphics.add_view(name, floor, scale)?;
            if let Some(entry) = self.graphics.views.iter_mut().find(|v| v.id == view) {
                entry.phase = Some(last);
                entry.phase_filter = Some(filter);
            }
            let base = self.sheet.clone();
            sheets.push(self.sheet_set.add_sheet(
                name,
                super::sheet_set::SheetContent::PlanView { id: view },
                &base,
            ));
        }
        Ok(sheets)
    }

    /// Drops phases and option memberships of elements that are gone.
    pub fn prune_phasing(&mut self) {
        let existing: HashSet<Element> = self.elements().into_iter().collect();
        self.phasing
            .elements
            .retain(|entry| existing.contains(&entry.element));
        self.phasing
            .memberships
            .retain(|m| existing.contains(&m.element));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;
    use crate::domain::model::OpeningKind;

    fn reform() -> (Project, u64, u64, u64) {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let existing: Vec<Element> = project.elements();
        project.mark_existing(&existing).unwrap();
        let old = project.rooms[0].wall_ids[0];
        let partition = project
            .add_wall(Point::new(2.0, 0.0), Point::new(2.0, 3.0))
            .unwrap();
        let door = project.add_opening(old, OpeningKind::Door, 0.5).unwrap();
        (project, old, partition, door)
    }

    #[test]
    fn statuses_follow_the_phases_and_openings_follow_their_wall() {
        let (mut project, old, partition, door) = reform();
        let existing = project.phasing.phases[0].id;
        let new = project.phasing.phases[1].id;
        assert_eq!(
            project.phase_status(Element::Wall(old), new),
            PhaseStatus::Existing
        );
        assert_eq!(
            project.phase_status(Element::Wall(partition), new),
            PhaseStatus::New
        );
        assert_eq!(
            project.phase_status(Element::Wall(partition), existing),
            PhaseStatus::Future
        );
        // The door follows the existing wall.
        assert_eq!(
            project.phase_status(Element::Opening(door), new),
            PhaseStatus::Existing
        );

        project.demolish(&[Element::Wall(old)]).unwrap();
        assert_eq!(
            project.phase_status(Element::Wall(old), new),
            PhaseStatus::Demolished
        );
        assert!(project.demolish(&[Element::Wall(partition)]).is_ok());
        assert_eq!(
            project.phase_status(Element::Wall(partition), new),
            PhaseStatus::Temporary
        );
        assert!(
            project
                .set_element_phase(Element::Wall(old), new, Some(existing))
                .is_err()
        );
    }

    #[test]
    fn phase_filters_draw_the_reform_in_grey_yellow_and_red() {
        let (mut project, old, partition, _) = reform();
        let new = project.phasing.last();
        project.demolish(&[Element::Wall(old)]).unwrap();
        let (hidden, overrides) = project.phase_graphics(new, PhaseFilter::ShowAll);
        assert!(hidden.is_empty());
        let colour = |element: Element| {
            overrides
                .iter()
                .find(|(e, _)| *e == element)
                .and_then(|(_, g)| g.color)
        };
        assert_eq!(colour(Element::Wall(old)), Some(DEMOLISH_COLOR));
        assert_eq!(colour(Element::Wall(partition)), Some(NEW_COLOR));
        // The final plan: no demolished wall, all in one colour.
        let (hidden, overrides) = project.phase_graphics(new, PhaseFilter::Final);
        assert!(hidden.contains(&Element::Wall(old)));
        assert!(overrides.is_empty());
        // As it is: no new partition.
        let (hidden, _) = project.phase_graphics(new, PhaseFilter::Existing);
        assert!(hidden.contains(&Element::Wall(partition)));
        assert!(!hidden.contains(&Element::Wall(old)));

        // The structure is judged on the finished house.
        let finished = project.final_state();
        assert!(!finished.walls.iter().any(|wall| wall.id == old));
        let quantities = project.phase_quantities();
        assert!(quantities.demolished_wall_area_m2 > 0.0);
        assert!(quantities.new_wall_area_m2 > 0.0);
        assert!(
            (quantities.rubble_m3 - quantities.demolished_wall_volume_m3 * RUBBLE_SWELL).abs()
                < 1e-9
        );
        // A project without phases draws as always.
        assert!(
            Project::default()
                .phase_graphics(new, PhaseFilter::ShowAll)
                .1
                .is_empty()
        );
    }

    #[test]
    fn design_options_show_the_chosen_one_and_accepting_keeps_the_primary() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(6.0, 4.0), "Cozinha")
            .unwrap();
        let island = project
            .add_wall(Point::new(2.0, 1.5), Point::new(4.0, 1.5))
            .unwrap();
        let peninsula = project
            .add_wall(Point::new(6.0, 2.0), Point::new(4.0, 2.0))
            .unwrap();
        let set = project
            .phasing
            .add_option_set("Layout cozinha", &["Ilha", "Península"])
            .unwrap();
        project
            .assign_to_option(&[Element::Wall(island)], set, 1)
            .unwrap();
        project
            .assign_to_option(&[Element::Wall(peninsula)], set, 2)
            .unwrap();
        let hidden = project.hidden_by_options(&[]);
        assert!(hidden.contains(&Element::Wall(peninsula)));
        assert!(!hidden.contains(&Element::Wall(island)));
        let hidden = project.hidden_by_options(&[OptionChoice { set, option: 2 }]);
        assert!(hidden.contains(&Element::Wall(island)));
        let summary = project.compare_options(set).unwrap();
        assert_eq!(summary.len(), 2);
        assert!(summary.iter().all(|option| option.wall_area_m2 > 0.0));

        project.phasing.set_primary(set, 2).unwrap();
        assert_eq!(project.accept_primary(set).unwrap(), 1);
        assert!(project.walls.iter().any(|wall| wall.id == peninsula));
        assert!(!project.walls.iter().any(|wall| wall.id == island));
        assert!(project.phasing.option_sets.is_empty());
    }

    #[test]
    fn a_reform_makes_existing_demolish_and_final_sheets() {
        let (mut project, old, _, _) = reform();
        assert!(Project::default().generate_reform_sheets().is_err());
        project.demolish(&[Element::Wall(old)]).unwrap();
        let sheets = project.generate_reform_sheets().unwrap();
        assert_eq!(sheets.len(), 3);
        let item = |index: usize| {
            project
                .sheet_set
                .sheets
                .iter()
                .find(|sheet| sheet.id == sheets[index])
                .unwrap()
                .clone()
        };
        let yellow = "#d6a000";
        let demolish = crate::io::export::sheet::scaled_sheet_item_svg(&project, &item(1));
        assert!(demolish.contains(yellow));
        let finished = crate::io::export::sheet::scaled_sheet_item_svg(&project, &item(2));
        assert!(!finished.contains(yellow));
    }
}
