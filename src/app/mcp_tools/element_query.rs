//! `consultar_elementos`: finds the element a person refers to ("the
//! kitchen window", "the door between the living room and the hallway",
//! "this door") on every floor, by type, GUID, id, name, adjoining rooms
//! and the captured selection. Each result carries its GUID, local id,
//! floor, relationships, current properties and why it matched; several
//! results mean the reference is ambiguous and are returned as candidates.
//!
//! The query reads the committed plan: a drag in progress on screen is
//! neither committed nor read, and inactive floors are read from a copy
//! switched to them, the way `obter_marcacoes` reads markups.

use std::borrow::Cow;

use serde_json::{Map, Value, json};

use super::receipts::{element_type, properties_json};
use super::targeted_edit::{EditError, check_fields, strict_bool, strict_count, strict_text};
use super::xy;
use crate::app::FloorPlanApp;
use crate::domain::{
    element::Element,
    guid::Guid,
    model::{OpeningKind, Project, Room},
};
use crate::mcp::ToolOutput;

const QUERY_FIELDS: [&str; 10] = [
    "projeto_id",
    "pavimento_id",
    "tipo",
    "guid",
    "id",
    "nome",
    "comodos",
    "selecao",
    "limite",
    "dry_run",
];

/// The kinds `tipo` accepts, in the singular.
pub(super) const KIND_NAMES: [&str; 10] = [
    "comodo",
    "parede",
    "abertura",
    "porta",
    "janela",
    "porta_vai_e_vem",
    "vao_livre",
    "portao",
    "objeto",
    "todos",
];

const DEFAULT_LIMIT: u64 = 50;
const MAX_LIMIT: u64 = 500;

/// Which elements a query asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum KindFilter {
    Room,
    Wall,
    Openings(&'static [OpeningKind]),
    Fixture,
}

const ALL_OPENINGS: &[OpeningKind] = &[
    OpeningKind::Door,
    OpeningKind::Window,
    OpeningKind::SaloonDoor,
    OpeningKind::Gap,
    OpeningKind::Gate,
];

impl KindFilter {
    /// `tipo` as given (singular or plural, with or without accents);
    /// `Ok(None)` for every kind.
    pub(super) fn parse(raw: &str) -> Result<Option<Self>, ()> {
        let key = fold(raw).replace(['-', ' '], "_");
        let key = key.strip_suffix('s').unwrap_or(&key);
        Ok(Some(match key {
            "comodo" => Self::Room,
            "parede" => Self::Wall,
            "abertura" => Self::Openings(ALL_OPENINGS),
            // A swing door; "portao" asks for gates.
            "porta" => Self::Openings(&[OpeningKind::Door, OpeningKind::SaloonDoor]),
            "janela" => Self::Openings(&[OpeningKind::Window]),
            "porta_vai_e_vem" => Self::Openings(&[OpeningKind::SaloonDoor]),
            "vao_livre" | "vao" => Self::Openings(&[OpeningKind::Gap]),
            "portao" | "portoe" => Self::Openings(&[OpeningKind::Gate]),
            "objeto" => Self::Fixture,
            "todo" | "tudo" => return Ok(None),
            _ => return Err(()),
        }))
    }

    pub(super) fn accepts(self, project: &Project, element: Element) -> bool {
        match (self, element) {
            (Self::Room, Element::Room(_))
            | (Self::Wall, Element::Wall(_))
            | (Self::Fixture, Element::Fixture(_)) => true,
            (Self::Openings(kinds), Element::Opening(id)) => project
                .openings
                .iter()
                .find(|opening| opening.id == id)
                .is_some_and(|opening| kinds.contains(&opening.kind)),
            _ => false,
        }
    }
}

/// Lower case without accents, for matching names as people type them.
pub(super) fn fold(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// What a query filters on.
#[derive(Clone, Debug, Default)]
pub(super) struct Filters {
    pub kind: Option<KindFilter>,
    pub guid: Option<Guid>,
    pub id: Option<u64>,
    /// Folded; matched against the element's own name or its rooms.
    pub name: Option<String>,
    /// Folded; every one must be a room the element adjoins.
    pub rooms: Vec<String>,
    pub selection: bool,
}

/// One floor of the plan, as the query reads it.
pub(super) struct FloorView<'a> {
    pub project: Cow<'a, Project>,
    pub id: Option<u64>,
    pub name: String,
    pub active: bool,
}

impl<'a> FloorView<'a> {
    fn new(project: Cow<'a, Project>, active: bool) -> Self {
        let id = project.floors.active_floor_id;
        let name = project
            .active_floor()
            .map_or_else(|| "Térreo".to_owned(), |floor| floor.name.clone());
        Self {
            project,
            id,
            name,
            active,
        }
    }
}

/// An element that matched, with why.
pub(super) struct Candidate {
    pub element: Element,
    pub floor: usize,
    pub reasons: Vec<String>,
}

/// The rooms whose outline includes wall `wall_id`.
fn rooms_of_wall(project: &Project, wall_id: u64) -> Vec<&Room> {
    project
        .rooms
        .iter()
        .filter(|room| room.wall_ids.contains(&wall_id))
        .collect()
}

/// The rooms an element adjoins: a wall's rooms, an opening's wall's
/// rooms, the room a fixture stands in.
fn rooms_of(project: &Project, element: Element) -> Vec<&Room> {
    match element {
        Element::Wall(id) => rooms_of_wall(project, id),
        Element::Opening(id) => project
            .openings
            .iter()
            .find(|opening| opening.id == id)
            .map(|opening| rooms_of_wall(project, opening.wall_id))
            .unwrap_or_default(),
        Element::Fixture(id) => project
            .fixtures
            .iter()
            .find(|fixture| fixture.id == id)
            .and_then(|fixture| project.room_at(fixture.center))
            .and_then(|room| project.rooms.iter().find(|r| r.id == room))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn room_ref(project: &Project, room: &Room) -> Value {
    json!({
        "guid": project.guid_of(room.id).map(|guid| guid.to_uuid_string()),
        "id": room.id,
        "nome": room.display_name(),
    })
}

fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Filters {
    /// Why `element` on `floor` matches, or `None` when it does not.
    fn reasons(
        &self,
        app: &FloorPlanApp,
        floor: &FloorView,
        frame_codes: &dyn Fn(u64) -> Option<String>,
        element: Element,
    ) -> Option<Vec<String>> {
        let project = floor.project.as_ref();
        let mut reasons = Vec::new();
        if let Some(kind) = self.kind {
            if !kind.accepts(project, element) {
                return None;
            }
            reasons.push(format!("tipo {}", element_type(project, element)));
        }
        if let Some(guid) = self.guid {
            if project.guid_of(element.id()) != Some(guid) {
                return None;
            }
            reasons.push("GUID informado".to_owned());
        }
        if let Some(id) = self.id {
            if element.id() != id {
                return None;
            }
            reasons.push(format!("id {id}"));
        }
        if self.selection {
            if !(floor.active && app.is_selected(element)) {
                return None;
            }
            reasons.push(format!(
                "selecionado na tela ({})",
                app.selection_origin.key()
            ));
        }
        let rooms = rooms_of(project, element);
        if let Some(name) = &self.name {
            let own = match element {
                Element::Room(id) => project
                    .rooms
                    .iter()
                    .find(|room| room.id == id)
                    .map(|room| room.display_name().to_owned()),
                Element::Fixture(id) => project
                    .fixtures
                    .iter()
                    .find(|fixture| fixture.id == id)
                    .map(|fixture| fixture.kind.label().to_owned()),
                Element::Opening(id) => frame_codes(id),
                _ => None,
            };
            if let Some(own) = own.filter(|own| fold(own).contains(name.as_str())) {
                reasons.push(format!("nome \"{own}\""));
            } else {
                let matching: Vec<&str> = rooms
                    .iter()
                    .map(|room| room.display_name())
                    .filter(|room| fold(room).contains(name.as_str()))
                    .collect();
                if matching.is_empty() {
                    return None;
                }
                reasons.push(match element {
                    Element::Fixture(_) => format!("dentro do cômodo {}", quoted(&matching)),
                    _ => format!("junto ao cômodo {}", quoted(&matching)),
                });
            }
        }
        if !self.rooms.is_empty() {
            let mut matched = Vec::new();
            if let Element::Room(id) = element {
                let room = project.rooms.iter().find(|room| room.id == id)?;
                if !self
                    .rooms
                    .iter()
                    .any(|wanted| fold(room.display_name()).contains(wanted.as_str()))
                {
                    return None;
                }
                matched.push(room.display_name());
            } else {
                for wanted in &self.rooms {
                    let room = rooms
                        .iter()
                        .find(|room| fold(room.display_name()).contains(wanted.as_str()))?;
                    matched.push(room.display_name());
                }
            }
            reasons.push(if matched.len() > 1 {
                format!("entre os cômodos {}", quoted(&matched))
            } else {
                format!("cômodo {}", quoted(&matched))
            });
        }
        if self.kind.is_none()
            && self.guid.is_none()
            && self.id.is_none()
            && !self.selection
            && self.name.is_none()
            && self.rooms.is_empty()
        {
            reasons.push("sem filtros".to_owned());
        }
        Some(reasons)
    }
}

impl FloorPlanApp {
    /// The floors a query reads: `wanted` alone, or the active floor first
    /// and then every other one. Reads the committed plan, leaving a drag
    /// in progress alone.
    pub(super) fn query_floors(
        &self,
        wanted: Option<u64>,
    ) -> Result<Vec<FloorView<'_>>, EditError> {
        let base = self.drag_initial_project.as_ref().unwrap_or(&self.project);
        let active = base.floors.active_floor_id;
        let view = FloorView::new;
        let switched = |id: u64| -> Result<Project, EditError> {
            let mut project = base.clone();
            project.switch_floor(id).map_err(|message| {
                EditError::refused("valor_invalido", message, Some("pavimento_id"), json!({}))
            })?;
            Ok(project)
        };
        if let Some(id) = wanted {
            if Some(id) == active {
                return Ok(vec![view(Cow::Borrowed(base), true)]);
            }
            if !base.floors.levels.iter().any(|level| level.id == id) {
                return Err(EditError::refused(
                    "valor_invalido",
                    format!("Não existe pavimento com id {id}."),
                    Some("pavimento_id"),
                    json!({ "aceitos": self.floors_json() }),
                ));
            }
            return Ok(vec![view(Cow::Owned(switched(id)?), false)]);
        }
        let mut floors = vec![view(Cow::Borrowed(base), true)];
        for level in &base.floors.levels {
            if Some(level.id) != active {
                floors.push(view(Cow::Owned(switched(level.id)?), false));
            }
        }
        Ok(floors)
    }

    /// Every floor by id, name and level, for answers.
    pub(super) fn floors_json(&self) -> Value {
        Value::Array(
            self.project
                .floors
                .levels
                .iter()
                .map(|floor| {
                    json!({
                        "id": floor.id,
                        "nome": floor.name,
                        "nivel_m": super::round(floor.elevation_m),
                        "ativo": Some(floor.id) == self.project.floors.active_floor_id,
                    })
                })
                .collect(),
        )
    }

    /// The elements on `floors` that match `filters`, the active floor's
    /// first.
    pub(super) fn query_candidates(
        &self,
        floors: &[FloorView],
        filters: &Filters,
    ) -> Vec<Candidate> {
        let mut found = Vec::new();
        for (index, floor) in floors.iter().enumerate() {
            let project = floor.project.as_ref();
            let frames = crate::domain::annotations::frame_types(project);
            let frame_codes = |id: u64| {
                project
                    .openings
                    .iter()
                    .find(|opening| opening.id == id)
                    .and_then(|opening| crate::domain::annotations::frame_of(&frames, opening))
                    .map(|frame| frame.code.clone())
            };
            let elements = project
                .rooms
                .iter()
                .map(|room| Element::Room(room.id))
                .chain(project.walls.iter().map(|wall| Element::Wall(wall.id)))
                .chain(project.openings.iter().map(|o| Element::Opening(o.id)))
                .chain(project.fixtures.iter().map(|f| Element::Fixture(f.id)));
            for element in elements {
                if let Some(reasons) = filters.reasons(self, floor, &frame_codes, element) {
                    found.push(Candidate {
                        element,
                        floor: index,
                        reasons,
                    });
                }
            }
        }
        found
    }

    /// A candidate as the assistant reads it.
    pub(super) fn candidate_json(&self, floors: &[FloorView], candidate: &Candidate) -> Value {
        let floor = &floors[candidate.floor];
        let project = floor.project.as_ref();
        let element = candidate.element;
        let id = element.id();
        let rooms: Vec<Value> = rooms_of(project, element)
            .into_iter()
            .map(|room| room_ref(project, room))
            .collect();
        let element_ref = |element: Element| super::receipts::element_json(project, element);
        let (name, position, relations) = match element {
            Element::Room(_) => {
                let room = project.rooms.iter().find(|room| room.id == id);
                let walls = room.map(|room| room.wall_ids.clone()).unwrap_or_default();
                let openings: Vec<Value> = project
                    .openings
                    .iter()
                    .filter(|opening| walls.contains(&opening.wall_id))
                    .map(|opening| element_ref(Element::Opening(opening.id)))
                    .collect();
                let neighbours: Vec<Value> = project
                    .rooms
                    .iter()
                    .filter(|other| {
                        other.id != id && other.wall_ids.iter().any(|wall| walls.contains(wall))
                    })
                    .map(|other| room_ref(project, other))
                    .collect();
                (
                    room.map(|room| room.display_name().to_owned()),
                    json!({ "centro": room.and_then(|room| project.room_centroid(room)).map(xy) }),
                    json!({ "paredes": walls, "aberturas": openings, "vizinhos": neighbours }),
                )
            }
            Element::Wall(_) => {
                let wall = project.walls.iter().find(|wall| wall.id == id);
                let openings: Vec<Value> = project
                    .openings
                    .iter()
                    .filter(|opening| opening.wall_id == id)
                    .map(|opening| element_ref(Element::Opening(opening.id)))
                    .collect();
                (
                    None,
                    json!({
                        "inicio": wall.map(|wall| xy(wall.start)),
                        "fim": wall.map(|wall| xy(wall.end)),
                    }),
                    json!({ "comodos": rooms, "aberturas": openings }),
                )
            }
            Element::Opening(_) => {
                let opening = project.openings.iter().find(|opening| opening.id == id);
                let wall = opening.and_then(|opening| {
                    project.walls.iter().find(|wall| wall.id == opening.wall_id)
                });
                let center = opening.zip(wall).map(|(opening, wall)| {
                    crate::domain::geometry::Point::new(
                        wall.start.x + (wall.end.x - wall.start.x) * opening.t,
                        wall.start.y + (wall.end.y - wall.start.y) * opening.t,
                    )
                });
                let frames = crate::domain::annotations::frame_types(project);
                let code = opening
                    .and_then(|opening| crate::domain::annotations::frame_of(&frames, opening))
                    .map(|frame| frame.code.clone());
                (
                    code.clone(),
                    json!({ "centro": center.map(xy) }),
                    json!({
                        "parede": wall.map(|wall| element_ref(Element::Wall(wall.id))),
                        "comodos": rooms,
                        "codigo": code,
                    }),
                )
            }
            Element::Fixture(_) => {
                let fixture = project.fixtures.iter().find(|fixture| fixture.id == id);
                (
                    fixture.map(|fixture| fixture.kind.label().to_owned()),
                    json!({ "centro": fixture.map(|fixture| xy(fixture.center)) }),
                    json!({ "comodo": rooms.into_iter().next() }),
                )
            }
            _ => (None, Value::Null, Value::Null),
        };
        json!({
            "tipo": element_type(project, element),
            "guid": project.guid_of(id).map(|guid| guid.to_uuid_string()),
            "id": id,
            "nome": name,
            "pavimento_id": floor.id,
            "pavimento": floor.name,
            "pavimento_ativo": floor.active,
            "selecionado": floor.active && self.is_selected(element),
            "posicao": position,
            "relacoes": relations,
            "propriedades": properties_json(project, element),
            "motivos": candidate.reasons,
        })
    }

    /// A short line naming a candidate: "janela 41 (Térreo; Cozinha)".
    pub(super) fn candidate_line(floors: &[FloorView], candidate: &Candidate) -> String {
        let floor = &floors[candidate.floor];
        let project = floor.project.as_ref();
        let rooms: Vec<&str> = rooms_of(project, candidate.element)
            .into_iter()
            .map(Room::display_name)
            .collect();
        let mut line = format!(
            "{} {} ({}",
            element_type(project, candidate.element),
            candidate.element.id(),
            floor.name
        );
        if let Element::Room(id) = candidate.element
            && let Some(room) = project.rooms.iter().find(|room| room.id == id)
        {
            line.push_str(&format!("; \"{}\"", room.display_name()));
        } else if !rooms.is_empty() {
            line.push_str(&format!("; {}", rooms.join(", ")));
        }
        line.push(')');
        line
    }

    /// The selection as the assistant reads it, with who made it.
    pub(super) fn selection_json(&self) -> Value {
        let selected = self.selected();
        json!({
            "ids": selected.iter().map(|item| item.id()).collect::<Vec<_>>(),
            "guids": selected
                .iter()
                .map(|item| self.project.guid_of(item.id()).map(|guid| guid.to_uuid_string()))
                .collect::<Vec<_>>(),
            "origem": (!selected.is_empty()).then(|| self.selection_origin.key()),
            "pavimento_id": self.project.floors.active_floor_id,
        })
    }

    pub(super) fn tool_query_elements(&self, args: &Value) -> Result<ToolOutput, String> {
        Ok(match self.query_elements(args) {
            Ok(output) => output,
            Err(error) => self.edit_error_output(error),
        })
    }

    fn query_elements(&self, args: &Value) -> Result<ToolOutput, EditError> {
        let empty = Map::new();
        let map = args.as_object().unwrap_or(&empty);
        check_fields(map, &QUERY_FIELDS, "")?;
        let kind = match strict_text(map, "tipo", "", 40)? {
            Some(raw) => KindFilter::parse(&raw).map_err(|()| {
                EditError::refused(
                    "valor_invalido",
                    format!("'tipo' desconhecido: '{raw}'."),
                    Some("tipo"),
                    json!({ "aceitos": KIND_NAMES }),
                )
            })?,
            None => None,
        };
        let guid = match strict_text(map, "guid", "", 64)? {
            Some(raw) => Some(Guid::parse(&raw).ok_or_else(|| {
                EditError::refused(
                    "valor_invalido",
                    format!("'guid' não é um UUID nem um IFC GlobalId: '{raw}'."),
                    Some("guid"),
                    json!({ "formato": "UUID (8-4-4-4-12) ou IFC GlobalId de 22 caracteres" }),
                )
            })?),
            None => None,
        };
        let rooms = match map.get("comodos") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(name)) => vec![fold(name)],
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| item.as_str().map(fold))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    EditError::refused(
                        "valor_invalido",
                        "'comodos' deve ser uma lista de nomes de cômodos.".to_owned(),
                        Some("comodos"),
                        json!({ "exemplo": ["Sala", "Corredor"] }),
                    )
                })?,
            Some(_) => {
                return Err(EditError::refused(
                    "valor_invalido",
                    "'comodos' deve ser uma lista de nomes de cômodos.".to_owned(),
                    Some("comodos"),
                    json!({ "exemplo": ["Sala", "Corredor"] }),
                ));
            }
        };
        let filters = Filters {
            kind,
            guid,
            id: strict_count(map, "id", "")?,
            name: strict_text(map, "nome", "", 200)?.map(|name| fold(&name)),
            rooms: rooms.into_iter().filter(|room| !room.is_empty()).collect(),
            selection: strict_bool(map, "selecao", "")?.unwrap_or(false),
        };
        let limit = strict_count(map, "limite", "")?.unwrap_or(DEFAULT_LIMIT);
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err(EditError::refused(
                "valor_invalido",
                format!("'limite' deve ficar entre 1 e {MAX_LIMIT}."),
                Some("limite"),
                json!({ "faixa": { "min": 1, "max": MAX_LIMIT } }),
            ));
        }
        let floors = self.query_floors(strict_count(map, "pavimento_id", "")?)?;
        let found = self.query_candidates(&floors, &filters);
        let shown: Vec<Value> = found
            .iter()
            .take(limit as usize)
            .map(|candidate| self.candidate_json(&floors, candidate))
            .collect();
        let lines: Vec<String> = found
            .iter()
            .take(5)
            .map(|candidate| Self::candidate_line(&floors, candidate))
            .collect();
        let text = match found.len() {
            0 => "Nenhum elemento corresponde aos filtros. Afrouxe 'nome' ou 'comodos', ou consulte sem 'pavimento_id' para ver todos os pavimentos.".to_owned(),
            1 => format!("1 elemento: {}.", lines[0]),
            count => format!(
                "{count} candidatos; a referência é ambígua: {}{}. Diferencie pelo pavimento, pelos cômodos ou pelo GUID.",
                lines.join("; "),
                if count > lines.len() { "; ..." } else { "" }
            ),
        };
        let data = json!({
            "contexto": self.edit_context(),
            "total": found.len(),
            "mostrados": shown.len(),
            "ambiguo": found.len() > 1,
            "resultados": shown,
            "selecao": self.selection_json(),
            "pavimentos": self.floors_json(),
        });
        Ok(ToolOutput::ok(text).with_structured(data))
    }
}
