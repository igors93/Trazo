//! Targeted edits, from lookup to verification (plan P0).
//!
//! `preparar_edicao` simulates one typed operation on one element, named
//! by type and GUID, and returns a reference bound to the project, floor
//! and revision it was based on, with the receipt the edit would produce.
//! `aplicar_edicao` applies that reference, or a direct operation with
//! explicit context, through the editor's own path (`apply_change` and
//! `record_change`: validation, constraints, dependencies, one revision and
//! one undo step). Context, target and revision are checked in the same
//! call that commits the edit, before the model changes, and a prepared
//! edit is simulated again and compared with its preview first.
//!
//! Answers carry `estado` (`previa`, `aplicado`, `simulado`, `sem_efeito`,
//! `conflito` or `recusado`); errors carry `codigo`, `campo` and
//! `detalhes` an assistant can act on.

use std::collections::VecDeque;

use serde_json::{Map, Value, json};

use super::edit_operations::{Action, Operation, Resolved, adjustments};
use super::element_query::{Filters, KindFilter, fold};
use super::receipts::{
    coverage_json, element_json, element_type, elements_json, property_change_json, value_json,
};
use crate::app::FloorPlanApp;
use crate::domain::{
    dependencies::DependencySyncReport,
    element::Element,
    guid::Guid,
    model::{Project, PropertyChange, PropertyValue},
};
use crate::mcp::ToolOutput;

/// How many prepared edits wait for `aplicar_edicao`; older ones expire.
const MAX_PREPARED: usize = 32;

/// What `contexto` takes: the context `consultar_elementos` and the other
/// targeted tools return can be passed back as it is (`revisao` then
/// stands for `revisao_esperada`; `pavimento` and `aba_ativa` are only
/// informative).
const CONTEXT_FIELDS: [&str; 7] = [
    "projeto_id",
    "projeto_guid",
    "pavimento_id",
    "revisao_esperada",
    "revisao",
    "pavimento",
    "aba_ativa",
];
const TARGET_FIELDS: [&str; 4] = ["tipo", "guid", "id", "comodo"];
const TARGET_KINDS: [&str; 7] = [
    "janela",
    "porta",
    "porta_vai_e_vem",
    "vao_livre",
    "portao",
    "abertura",
    "comodo",
];
// ---------------------------------------------------------------------------
// Errors

/// An error the assistant can act on.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EditError {
    /// `recusado` (the call is wrong) or `conflito` (the plan moved on).
    state: &'static str,
    code: &'static str,
    message: String,
    field: Option<String>,
    details: Value,
}

impl EditError {
    pub(super) fn refused(
        code: &'static str,
        message: impl Into<String>,
        field: Option<&str>,
        details: Value,
    ) -> Self {
        Self {
            state: "recusado",
            code,
            message: message.into(),
            field: field.map(str::to_owned),
            details,
        }
    }

    fn conflict(code: &'static str, message: impl Into<String>, details: Value) -> Self {
        Self {
            state: "conflito",
            code,
            message: message.into(),
            field: None,
            details,
        }
    }
}

/// `prefix.key`, or `key` at the top level.
fn path(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

/// Refuses keys of `map` outside `accepted`, naming the first one.
pub(super) fn check_fields(
    map: &Map<String, Value>,
    accepted: &[&str],
    prefix: &str,
) -> Result<(), EditError> {
    if let Some(unknown) = map.keys().find(|key| !accepted.contains(&key.as_str())) {
        let field = path(prefix, unknown);
        return Err(EditError::refused(
            "campo_desconhecido",
            format!("Campo desconhecido: '{field}'."),
            Some(&field),
            json!({ "aceitos": accepted }),
        ));
    }
    Ok(())
}

fn wrong_type(prefix: &str, key: &str, expected: &str, got: &Value) -> EditError {
    let field = path(prefix, key);
    EditError::refused(
        "valor_invalido",
        format!("'{field}' deve ser {expected}."),
        Some(&field),
        json!({ "esperado": expected, "recebido": got }),
    )
}

/// A whole number from 0 up (or such a number written as text).
pub(super) fn strict_count(
    map: &Map<String, Value>,
    key: &str,
    prefix: &str,
) -> Result<Option<u64>, EditError> {
    let value = match map.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(value) => value,
    };
    let parsed = match value {
        Value::Number(number) => number.as_u64().or_else(|| {
            number
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0 && v.fract() == 0.0 && *v <= 9.0e15)
                .map(|v| v as u64)
        }),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    };
    parsed
        .map(Some)
        .ok_or_else(|| wrong_type(prefix, key, "um número inteiro de 0 em diante", value))
}

/// A number within `range`, in `unit` (a number written as text, with a
/// decimal comma or point, is read too).
pub(super) fn strict_number(
    map: &Map<String, Value>,
    key: &str,
    prefix: &str,
    unit: &str,
    range: (f64, f64),
) -> Result<Option<f64>, EditError> {
    let value = match map.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(value) => value,
    };
    let parsed = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().replace(',', ".").parse::<f64>().ok(),
        _ => None,
    }
    .filter(|number| number.is_finite());
    let field = path(prefix, key);
    let Some(number) = parsed else {
        return Err(EditError::refused(
            "valor_invalido",
            format!("'{field}' deve ser um número em {unit}."),
            Some(&field),
            json!({ "unidade": unit, "faixa": { "min": range.0, "max": range.1 }, "recebido": value }),
        ));
    };
    if !(range.0..=range.1).contains(&number) {
        return Err(EditError::refused(
            "valor_invalido",
            format!(
                "'{field}' deve ficar entre {} e {} {unit}; recebido {}.",
                range.0, range.1, number
            )
            .replace('.', ","),
            Some(&field),
            json!({ "unidade": unit, "faixa": { "min": range.0, "max": range.1 }, "recebido": number }),
        ));
    }
    Ok(Some(number))
}

/// `true` or `false`, and nothing else.
pub(super) fn strict_bool(
    map: &Map<String, Value>,
    key: &str,
    prefix: &str,
) -> Result<Option<bool>, EditError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(flag)) => Ok(Some(*flag)),
        Some(other) => Err(wrong_type(prefix, key, "true ou false", other)),
    }
}

/// Text of at most `max` characters, trimmed; empty text is kept (it
/// clears a finish).
pub(super) fn strict_text(
    map: &Map<String, Value>,
    key: &str,
    prefix: &str,
    max: usize,
) -> Result<Option<String>, EditError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.chars().count() <= max => {
            Ok(Some(text.trim().to_owned()))
        }
        Some(Value::String(_)) => {
            let field = path(prefix, key);
            Err(EditError::refused(
                "valor_invalido",
                format!("'{field}' aceita até {max} caracteres."),
                Some(&field),
                json!({ "max_caracteres": max }),
            ))
        }
        Some(other) => Err(wrong_type(prefix, key, "um texto", other)),
    }
}

pub(super) fn required<T>(
    value: Option<T>,
    prefix: &str,
    key: &str,
    details: Value,
) -> Result<T, EditError> {
    value.ok_or_else(|| {
        let field = path(prefix, key);
        EditError::refused(
            "campo_obrigatorio",
            format!("Informe '{field}'."),
            Some(&field),
            details,
        )
    })
}

pub(super) fn object<'a>(
    args: &'a Value,
    key: &str,
) -> Result<Option<&'a Map<String, Value>>, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        Some(other) => Err(wrong_type("", key, "um objeto", other)),
    }
}

// ---------------------------------------------------------------------------
// The request

/// The context an edit was based on.
#[derive(Clone, Debug, PartialEq)]
struct EditContext {
    project_id: u64,
    project_guid: Option<String>,
    floor_id: Option<u64>,
    revision: u64,
}

/// The target as the call names it.
#[derive(Clone, Debug, PartialEq)]
struct TargetRequest {
    kind: String,
    guid: Option<String>,
    id: Option<u64>,
    room: Option<String>,
}

/// The element an edit acts on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Target {
    element: Element,
    guid: Option<Guid>,
}

fn parse_context(args: &Value) -> Result<EditContext, EditError> {
    let example = json!({ "campos": CONTEXT_FIELDS, "veja": "consultar_elementos ou obter_planta devolvem o contexto atual" });
    let map = required(object(args, "contexto")?, "", "contexto", example.clone())?;
    check_fields(map, &CONTEXT_FIELDS, "contexto")?;
    let expected = strict_count(map, "revisao_esperada", "contexto")?;
    let returned = strict_count(map, "revisao", "contexto")?;
    if let (Some(expected), Some(returned)) = (expected, returned)
        && expected != returned
    {
        return Err(EditError::refused(
            "combinacao_incompativel",
            format!(
                "'contexto.revisao' ({returned}) e 'contexto.revisao_esperada' ({expected}) divergem; informe só revisao_esperada."
            ),
            Some("contexto.revisao_esperada"),
            json!({ "revisao": returned, "revisao_esperada": expected }),
        ));
    }
    Ok(EditContext {
        project_id: required(
            strict_count(map, "projeto_id", "contexto")?,
            "contexto",
            "projeto_id",
            example.clone(),
        )?,
        project_guid: strict_text(map, "projeto_guid", "contexto", 64)?
            .filter(|guid| !guid.is_empty()),
        floor_id: strict_count(map, "pavimento_id", "contexto")?,
        revision: required(
            expected.or(returned),
            "contexto",
            "revisao_esperada",
            example,
        )?,
    })
}

fn parse_target(args: &Value) -> Result<TargetRequest, EditError> {
    let example = json!({ "exemplo": { "tipo": "janela", "guid": "UUID de consultar_elementos" } });
    let map = required(object(args, "alvo")?, "", "alvo", example.clone())?;
    check_fields(map, &TARGET_FIELDS, "alvo")?;
    let kind = required(
        strict_text(map, "tipo", "alvo", 40)?,
        "alvo",
        "tipo",
        json!({ "aceitos": TARGET_KINDS }),
    )?;
    let kind = fold(&kind).replace(['-', ' '], "_");
    if !TARGET_KINDS.contains(&kind.as_str()) {
        return Err(EditError::refused(
            "valor_invalido",
            format!("'alvo.tipo' desconhecido: '{kind}'."),
            Some("alvo.tipo"),
            json!({ "aceitos": TARGET_KINDS }),
        ));
    }
    let request = TargetRequest {
        kind,
        guid: strict_text(map, "guid", "alvo", 64)?.filter(|guid| !guid.is_empty()),
        id: strict_count(map, "id", "alvo")?,
        room: strict_text(map, "comodo", "alvo", 200)?.filter(|room| !room.is_empty()),
    };
    if request.guid.is_none() && request.id.is_none() && request.room.is_none() {
        return Err(EditError::refused(
            "campo_obrigatorio",
            "Informe 'alvo.guid' (de consultar_elementos), 'alvo.id' ou 'alvo.comodo'.",
            Some("alvo.guid"),
            example,
        ));
    }
    Ok(request)
}

// ---------------------------------------------------------------------------
// Prepared edits

/// An edit `preparar_edicao` simulated, waiting for `aplicar_edicao`.
#[derive(Clone, Debug)]
struct PreparedEdit {
    reference: String,
    context: EditContext,
    target: Target,
    operation: Operation,
    /// The operation as resolved against the plan of the preview.
    resolved: Resolved,
    /// What the preview showed, to verify the applied edit against.
    changes: Vec<PropertyChange>,
}

/// The edits waiting to be applied, the newest last.
#[derive(Debug, Default)]
pub(in crate::app) struct PreparedEdits {
    issued: u64,
    items: VecDeque<PreparedEdit>,
}

impl PreparedEdits {
    fn insert(&mut self, mut edit: PreparedEdit) -> String {
        self.issued += 1;
        edit.reference = format!("ed-{}-{}", edit.context.project_id, self.issued);
        let reference = edit.reference.clone();
        self.items.push_back(edit);
        while self.items.len() > MAX_PREPARED {
            self.items.pop_front();
        }
        reference
    }

    fn get(&self, reference: &str) -> Option<&PreparedEdit> {
        self.items.iter().find(|edit| edit.reference == reference)
    }

    fn remove(&mut self, reference: &str) {
        self.items.retain(|edit| edit.reference != reference);
    }
}

// ---------------------------------------------------------------------------
// The edit's effects

/// What an edit changed, by element identity and property by property.
struct Effects {
    changes: Vec<PropertyChange>,
    undetailed: Vec<Element>,
    added: Vec<Element>,
    removed: Vec<Element>,
}

impl Effects {
    fn between(before: &Project, after: &Project) -> Self {
        let identity = after.changes_since(before);
        let diff = after.property_changes_since(before, &identity.changed);
        Self {
            changes: diff.changes,
            undetailed: diff.undetailed,
            added: identity.added,
            removed: identity.removed,
        }
    }

    fn is_empty(&self) -> bool {
        self.changes.is_empty()
            && self.undetailed.is_empty()
            && self.added.is_empty()
            && self.removed.is_empty()
    }
}

/// How `other` came to change when the edit was on `target`, and why.
fn relation(
    before: &Project,
    target: Element,
    other: Element,
    sync: &DependencySyncReport,
) -> (&'static str, Option<String>) {
    if other == target {
        return ("ajuste_do_dominio", None);
    }
    if let Some(update) = sync
        .auto_updated
        .iter()
        .find(|update| update.element_id == other.id())
    {
        return ("dependencia_propagada", Some(update.description.clone()));
    }
    let wall_of = |id: u64| {
        before
            .openings
            .iter()
            .find(|opening| opening.id == id)
            .map(|opening| opening.wall_id)
    };
    let relation = match target {
        Element::Opening(id) => {
            let wall = wall_of(id);
            match other {
                Element::Wall(w) if Some(w) == wall => "parede_hospedeira",
                Element::Opening(o) if wall.is_some() && wall_of(o) == wall => "mesma_parede",
                Element::Room(r)
                    if before.rooms.iter().any(|room| {
                        room.id == r && wall.is_some_and(|w| room.wall_ids.contains(&w))
                    }) =>
                {
                    "comodo_da_parede"
                }
                _ => "efeito_indireto",
            }
        }
        Element::Room(id) => {
            let walls = before
                .rooms
                .iter()
                .find(|room| room.id == id)
                .map(|room| room.wall_ids.clone())
                .unwrap_or_default();
            let joined = |w: u64| {
                let ends = |id: u64| {
                    before
                        .walls
                        .iter()
                        .find(|wall| wall.id == id)
                        .map(|wall| [wall.start, wall.end])
                };
                ends(w).is_some_and(|mine| {
                    walls.iter().filter_map(|id| ends(*id)).any(|theirs| {
                        mine.iter().any(|a| {
                            theirs
                                .iter()
                                .any(|b| a.distance(*b) <= crate::domain::geometry::JOIN_TOLERANCE)
                        })
                    })
                })
            };
            match other {
                Element::Wall(w) if walls.contains(&w) => "parede_do_comodo",
                Element::Wall(w) if joined(w) => "parede_ligada",
                Element::Opening(o) if wall_of(o).is_some_and(|w| walls.contains(&w)) => {
                    "abertura_do_comodo"
                }
                Element::Room(r)
                    if before.rooms.iter().any(|room| {
                        room.id == r && room.wall_ids.iter().any(|w| walls.contains(w))
                    }) =>
                {
                    "comodo_vizinho"
                }
                _ => "efeito_indireto",
            }
        }
        _ => "efeito_indireto",
    };
    (relation, None)
}

/// A value for the person, with decimal commas and its unit.
fn value_text(value: &PropertyValue, unit: Option<&str>) -> String {
    match value_json(value, unit) {
        Value::Null => "—".to_owned(),
        Value::Bool(flag) => if flag { "sim" } else { "não" }.to_owned(),
        Value::String(text) => format!("\"{text}\""),
        Value::Number(number) => match unit {
            Some("fração") | None => number.to_string().replace('.', ","),
            Some(unit) => format!("{} {unit}", number.to_string().replace('.', ",")),
        },
        other => other.to_string(),
    }
}

impl FloorPlanApp {
    /// The context an edit is bound to: project, floor and revision, with
    /// the project's GUID and the active tab.
    pub(in crate::app) fn edit_context(&self) -> Value {
        json!({
            "projeto_id": self.active_project_id(),
            "projeto_guid": self.project.project_guid().to_uuid_string(),
            "pavimento_id": self.project.floors.active_floor_id,
            "pavimento": self.project.active_floor().map(|floor| floor.name.clone()),
            "revisao": self.plan_log.revision,
            "aba_ativa": self.active_tab() + 1,
        })
    }

    /// `error` as a tool answer, with the current context to recover from.
    pub(super) fn edit_error_output(&self, error: EditError) -> ToolOutput {
        ToolOutput::error(error.message.clone()).with_structured(json!({
            "estado": error.state,
            "aplicado": false,
            "erro": {
                "codigo": error.code,
                "mensagem": error.message,
                "campo": error.field,
                "detalhes": error.details,
            },
            "contexto": self.edit_context(),
        }))
    }

    /// Checks the edit's context against the plan as it is now.
    fn check_edit_context(&self, context: &EditContext) -> Result<(), EditError> {
        let project_id = self.active_project_id();
        if context.project_id != project_id {
            return Err(EditError::conflict(
                "projeto_diferente",
                format!(
                    "O projeto ativo é {project_id} (aba {}), mas a edição é para o projeto {}. Troque com abas(acao='trocar', projeto_id={}) e consulte o alvo de novo.",
                    self.active_tab() + 1,
                    context.project_id,
                    context.project_id
                ),
                json!({ "projeto_id_esperado": context.project_id, "projeto_id_atual": project_id }),
            ));
        }
        let project_guid = self.project.project_guid();
        if let Some(raw) = &context.project_guid
            && Guid::parse(raw) != Some(project_guid)
        {
            return Err(EditError::conflict(
                "projeto_diferente",
                format!(
                    "O projeto ativo (GUID {}) não é o do contexto (GUID {raw}). Consulte o alvo de novo.",
                    project_guid.to_uuid_string()
                ),
                json!({ "projeto_guid_esperado": raw, "projeto_guid_atual": project_guid.to_uuid_string() }),
            ));
        }
        let floor = self.project.floors.active_floor_id;
        if context.floor_id.is_some() && context.floor_id != floor {
            return Err(EditError::conflict(
                "pavimento_diferente",
                format!(
                    "O pavimento ativo é {}, mas a edição é para o pavimento {}. Troque com pavimentos(acao='trocar') ou consulte o alvo de novo.",
                    floor.map_or_else(|| "nenhum".to_owned(), |id| id.to_string()),
                    context.floor_id.unwrap_or_default()
                ),
                json!({
                    "pavimento_id_esperado": context.floor_id,
                    "pavimento_id_atual": floor,
                    "pavimentos": self.floors_json(),
                }),
            ));
        }
        let current = self.plan_log.revision;
        if context.revision > current {
            return Err(EditError::refused(
                "valor_invalido",
                format!(
                    "A revisão {} ainda não existe: a atual é {current}.",
                    context.revision
                ),
                Some("contexto.revisao_esperada"),
                json!({ "revisao_atual": current }),
            ));
        }
        if context.revision != current {
            let since = self
                .plan_changes_since(&json!({ "revisao": context.revision }))
                .unwrap_or_else(|_| json!({}));
            let mut changes = since["mudancas"].as_array().cloned().unwrap_or_default();
            let total = changes.len();
            if total > 20 {
                changes.drain(..total - 20);
            }
            return Err(EditError::conflict(
                "revisao_desatualizada",
                format!(
                    "A planta mudou desde a revisão {} (atual {current}: {total} mudança(s), {} do usuário). Nada foi alterado. Veja mudancas_desde(revisao={}), consulte o alvo de novo e prepare outra edição.",
                    context.revision, since["mudancas_do_usuario"], context.revision
                ),
                json!({
                    "revisao_esperada": context.revision,
                    "revisao_atual": current,
                    "mudancas_do_usuario": since["mudancas_do_usuario"],
                    "mudancas": changes,
                    "completo": since["completo"],
                    "como_recuperar": format!(
                        "mudancas_desde(revisao={}); consultar_elementos; preparar_edicao com revisao_esperada={current}",
                        context.revision
                    ),
                }),
            ));
        }
        if !self.project.floors.levels.is_empty() && context.floor_id.is_none() {
            return Err(EditError::refused(
                "campo_obrigatorio",
                "O projeto tem pavimentos: informe 'contexto.pavimento_id'.",
                Some("contexto.pavimento_id"),
                json!({ "pavimentos": self.floors_json() }),
            ));
        }
        Ok(())
    }

    /// The inactive floor holding element `id`, if any.
    fn floor_holding(&self, id: u64) -> Option<(u64, String)> {
        self.project
            .floors
            .levels
            .iter()
            .filter(|level| Some(level.id) != self.project.floors.active_floor_id)
            .find(|level| {
                let data = &level.data;
                data.walls.iter().any(|w| w.id == id)
                    || data.rooms.iter().any(|r| r.id == id)
                    || data.openings.iter().any(|o| o.id == id)
                    || data.fixtures.iter().any(|f| f.id == id)
            })
            .map(|level| (level.id, level.name.clone()))
    }

    /// The element the call names, on the active floor.
    fn resolve_target(&self, request: &TargetRequest) -> Result<Target, EditError> {
        let id = if let Some(raw) = &request.guid {
            let guid = Guid::parse(raw).ok_or_else(|| {
                EditError::refused(
                    "valor_invalido",
                    format!("'alvo.guid' não é um UUID nem um IFC GlobalId: '{raw}'."),
                    Some("alvo.guid"),
                    json!({ "formato": "UUID (8-4-4-4-12) ou IFC GlobalId de 22 caracteres" }),
                )
            })?;
            let id = self.project.id_by_guid(guid).ok_or_else(|| {
                EditError::refused(
                    "alvo_nao_encontrado",
                    format!("Nenhum elemento tem o GUID {raw}. Consulte com consultar_elementos."),
                    Some("alvo.guid"),
                    json!({}),
                )
            })?;
            if let Some(given) = request.id
                && given != id
            {
                return Err(EditError::refused(
                    "combinacao_incompativel",
                    format!("'alvo.id' {given} não é o elemento do GUID informado (id {id})."),
                    Some("alvo.id"),
                    json!({ "id_do_guid": id, "id_informado": given }),
                ));
            }
            id
        } else if let Some(id) = request.id {
            id
        } else {
            self.target_by_room(request)?
        };
        let element = match self.find_element(id) {
            Ok(element) => element,
            Err(_) => {
                return Err(match self.floor_holding(id) {
                    Some((floor, name)) => EditError::conflict(
                        "alvo_em_outro_pavimento",
                        format!(
                            "O elemento {id} fica no pavimento \"{name}\" (id {floor}), que não está ativo. Ative-o com pavimentos(acao='trocar', pavimento_id={floor}) e prepare a edição de novo."
                        ),
                        json!({ "pavimento_id": floor, "pavimento": name }),
                    ),
                    None => EditError::refused(
                        "alvo_nao_encontrado",
                        format!(
                            "Não existe elemento com id {id}. Consulte com consultar_elementos."
                        ),
                        Some("alvo.id"),
                        json!({}),
                    ),
                });
            }
        };
        let accepted = KindFilter::parse(&request.kind)
            .ok()
            .flatten()
            .is_some_and(|kind| kind.accepts(&self.project, element));
        if !accepted {
            let found = element_type(&self.project, element);
            return Err(EditError::refused(
                "tipo_incompativel",
                format!("O elemento {id} é {found}, não {}.", request.kind),
                Some("alvo.tipo"),
                json!({ "esperado": request.kind, "encontrado": found }),
            ));
        }
        let guid = self.project.guid_of(id);
        if self.collab.is_active()
            && let Some(guid) = guid
            && let Some(lock) = self.collab.is_locked_by_other(&guid.to_string())
        {
            return Err(EditError::conflict(
                "bloqueado",
                format!(
                    "O elemento {id} está bloqueado por {} (checkout LAN).",
                    lock.owner_name
                ),
                json!({ "dono": lock.owner_name }),
            ));
        }
        Ok(Target { element, guid })
    }

    /// The one element of `request.kind` adjoining room `request.room` on
    /// the active floor; candidates from every floor when there are more.
    fn target_by_room(&self, request: &TargetRequest) -> Result<u64, EditError> {
        let room = request.room.clone().unwrap_or_default();
        let filters = Filters {
            kind: KindFilter::parse(&request.kind).ok().flatten(),
            rooms: vec![fold(&room)],
            ..Filters::default()
        };
        let floors = self.query_floors(None)?;
        let found = self.query_candidates(&floors, &filters);
        let here: Vec<_> = found.iter().filter(|c| floors[c.floor].active).collect();
        match here.as_slice() {
            [one] => Ok(one.element.id()),
            [] => Err(EditError::refused(
                "alvo_nao_encontrado",
                format!(
                    "Nenhum(a) {} junto ao cômodo \"{room}\" no pavimento ativo.",
                    request.kind
                ),
                Some("alvo.comodo"),
                json!({
                    "candidatos": found
                        .iter()
                        .take(20)
                        .map(|c| self.candidate_json(&floors, c))
                        .collect::<Vec<_>>(),
                }),
            )),
            many => Err(EditError::refused(
                "alvo_ambiguo",
                format!(
                    "{} elementos correspondem a {} junto ao cômodo \"{room}\": {}. Escolha um pelo GUID.",
                    many.len(),
                    request.kind,
                    many.iter()
                        .take(5)
                        .map(|c| Self::candidate_line(&floors, c))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                Some("alvo"),
                json!({
                    "candidatos": found
                        .iter()
                        .take(20)
                        .map(|c| self.candidate_json(&floors, c))
                        .collect::<Vec<_>>(),
                }),
            )),
        }
    }

    /// Runs `actions` on `target` through the editor's path: one undo step
    /// and one revision, with the plan's constraints and dependencies.
    fn execute_edit(&mut self, target: &Target, actions: &[Action]) -> Result<(), String> {
        let id = target.element.id();
        let actions = actions.to_vec();
        self.apply_change(None, move |project| {
            for action in &actions {
                action.run(project, id)?;
            }
            Ok(super::Change::new(format!("Elemento {id} ajustado.")))
        })
        .map(|_| ())
    }

    /// The plan `actions` would leave, and the dependencies they would
    /// carry along, without changing anything.
    fn simulate_edit(
        &mut self,
        target: &Target,
        actions: &[Action],
    ) -> Result<(Project, DependencySyncReport), EditError> {
        let (outcome, simulated) = self.simulate_on_plan(|app| {
            app.sync_report = DependencySyncReport::default();
            let result = app.execute_edit(target, actions);
            (result, app.sync_report.clone())
        });
        match outcome {
            Ok((Ok(()), sync)) => Ok((simulated, sync)),
            Ok((Err(message), _)) => Err(EditError::refused(
                "recusado_pelo_modelo",
                message,
                Some("operacao"),
                json!({}),
            )),
            Err(_) => Err(EditError::refused(
                "erro_interno",
                "Erro interno do Trazo ao simular a edição; a planta foi mantida como estava.",
                None,
                json!({}),
            )),
        }
    }

    /// The measurements `result` shows for the operation's checks, and
    /// whether one differs from what was asked; a measurement the request
    /// required keeping that is not kept refuses the edit.
    fn verify(
        result: &Project,
        target: &Target,
        resolved: &Resolved,
    ) -> Result<(Vec<Value>, bool), EditError> {
        let mut list = Vec::new();
        let mut differs = false;
        for check in &resolved.checks {
            let outcome = check.evaluate(result, target.element);
            if let Some(violation) = outcome.violation {
                return Err(violation);
            }
            differs |= outcome.differs;
            list.push(outcome.json);
        }
        Ok((list, differs))
    }

    /// The answer when the edit changes nothing: `sem_efeito` with the
    /// values in effect when they already are what was asked, or the
    /// refusal when Trazo kept another value.
    fn no_effect(
        &self,
        target: &Target,
        operation: &Operation,
        resolved: &Resolved,
    ) -> Result<ToolOutput, EditError> {
        let adjusted = adjustments(&self.project, target.element, &resolved.requested);
        if !adjusted.is_empty() {
            return Err(EditError::refused(
                "valor_nao_aplicado",
                "O modelo manteve o valor atual: o valor pedido não foi aplicado.",
                Some("operacao"),
                json!({ "ajustes": adjusted }),
            ));
        }
        let effective: Map<String, Value> = resolved
            .requested
            .iter()
            .map(|(name, unit, _)| {
                let value = self
                    .project
                    .element_property(target.element, name)
                    .unwrap_or(PropertyValue::None);
                ((*name).to_owned(), value_json(&value, *unit))
            })
            .collect();
        let checks: Vec<Value> = resolved
            .checks
            .iter()
            .map(|check| check.evaluate(&self.project, target.element).json)
            .collect();
        let element = element_json(&self.project, target.element);
        let mut said: Vec<String> = resolved
            .requested
            .iter()
            .map(|(name, unit, value)| format!("{name} = {}", value_text(value, *unit)))
            .collect();
        said.extend(checks.iter().filter_map(|check| {
            Some(format!(
                "{} {} m",
                check["tipo"].as_str()?,
                check["efetivo"].as_f64()?.to_string().replace('.', ",")
            ))
        }));
        Ok(ToolOutput::ok(format!(
            "Sem efeito: {} {} já está como pedido ({}). Nada foi alterado.",
            element["tipo"].as_str().unwrap_or_default(),
            target.element.id(),
            said.join(", ")
        ))
        .with_structured(json!({
            "estado": "sem_efeito",
            "aplicado": false,
            "alvo": self.target_json(target),
            "operacao": operation.to_json(),
            "efetivo": effective,
            "verificacoes": checks,
            "resolucao": resolved.notes,
            "contexto": self.edit_context(),
        })))
    }

    fn target_json(&self, target: &Target) -> Value {
        let mut value = element_json(&self.project, target.element);
        if let Value::Object(map) = &mut value {
            map.insert(
                "pavimento_id".to_owned(),
                json!(self.project.floors.active_floor_id),
            );
            map.insert(
                "pavimento".to_owned(),
                json!(self.project.active_floor().map(|floor| floor.name.clone())),
            );
        }
        value
    }

    /// The receipt of an edit from `before` to `after`.
    #[allow(clippy::too_many_arguments)]
    fn receipt(
        &self,
        state: &str,
        before: &Project,
        after: &Project,
        effects: &Effects,
        target: &Target,
        operation: &Operation,
        resolved: &Resolved,
        sync: &DependencySyncReport,
        base_revision: u64,
        checks: (Vec<Value>, bool),
    ) -> (String, Value) {
        let requested: Vec<&str> = resolved
            .requested
            .iter()
            .map(|(name, _, _)| *name)
            .collect();
        let changes: Vec<Value> = effects
            .changes
            .iter()
            .map(|change| {
                let mut value = property_change_json(after, change);
                if let Value::Object(map) = &mut value {
                    let asked =
                        change.element == target.element && requested.contains(&change.property);
                    map.insert(
                        "origem".to_owned(),
                        json!(if asked { "solicitada" } else { "efeito" }),
                    );
                    if !asked {
                        let (relation, reason) =
                            relation(before, target.element, change.element, sync);
                        map.insert("relacao".to_owned(), json!(relation));
                        if let Some(reason) = reason {
                            map.insert("motivo".to_owned(), json!(reason));
                        }
                    }
                }
                value
            })
            .collect();
        let undetailed: Vec<Value> = effects
            .undetailed
            .iter()
            .map(|element| {
                let mut value = element_json(after, *element);
                if let Value::Object(map) = &mut value {
                    let (relation, reason) = relation(before, target.element, *element, sync);
                    map.insert("relacao".to_owned(), json!(relation));
                    if let Some(reason) = reason {
                        map.insert("motivo".to_owned(), json!(reason));
                    }
                }
                value
            })
            .collect();
        // The rooms whose area the edit changes, the target's included.
        let rooms: Vec<Value> = effects
            .changes
            .iter()
            .filter(|change| change.property == "area_m2")
            .map(|change| {
                let room = after.rooms.iter().find(|r| r.id == change.element.id());
                json!({
                    "guid": after.guid_of(change.element.id()).map(|g| g.to_uuid_string()),
                    "id": change.element.id(),
                    "nome": room.map(|r| r.display_name()),
                    "area_antes_m2": value_json(&change.before, change.unit),
                    "area_depois_m2": value_json(&change.after, change.unit),
                    "relacao": if change.element == target.element {
                        "alvo"
                    } else {
                        relation(before, target.element, change.element, sync).0
                    },
                })
            })
            .collect();
        let adjusted = adjustments(after, target.element, &resolved.requested);
        let warnings = super::protection::worsened_report(before, after);
        let applied = state == "aplicado";
        let (checks, checks_differ) = checks;
        let data = json!({
            "estado": state,
            "aplicado": applied,
            "operacao": operation.to_json(),
            "alvo": self.target_json(target),
            "revisao_base": base_revision,
            "revisao_resultante": applied.then_some(self.plan_log.revision),
            "alteracoes": changes,
            "ajustes": adjusted,
            "verificacoes": checks,
            "resolucao": resolved.notes,
            "comodos_afetados": rooms,
            "alterados_sem_detalhe": undetailed,
            "adicionados": elements_json(before, &effects.added),
            "removidos": elements_json(before, &effects.removed),
            "avisos": warnings.as_ref().map(|(_, data)| data.clone()),
            "cobertura": coverage_json(),
            "contexto": self.edit_context(),
        });
        let element = element_json(after, target.element);
        let said: Vec<String> = effects
            .changes
            .iter()
            .take(6)
            .map(|change| {
                let what = if change.element == target.element {
                    change.property.to_owned()
                } else {
                    format!(
                        "{} {} · {}",
                        element_type(after, change.element),
                        change.element.id(),
                        change.property
                    )
                };
                format!(
                    "{what} {} → {}",
                    value_text(&change.before, change.unit),
                    value_text(&change.after, change.unit)
                )
            })
            .collect();
        let mut text = format!(
            "{} {}{}: {}",
            element["tipo"].as_str().unwrap_or_default(),
            target.element.id(),
            self.project
                .active_floor()
                .map(|floor| format!(" ({})", floor.name))
                .unwrap_or_default(),
            if said.is_empty() {
                "alterado(a) sem detalhe por propriedade".to_owned()
            } else {
                said.join("; ")
            }
        );
        if effects.changes.len() > said.len() {
            text.push_str(&format!(
                "; e mais {} alteração(ões)",
                effects.changes.len() - said.len()
            ));
        }
        if !effects.undetailed.is_empty() {
            text.push_str(&format!(
                "; {} elemento(s) alterado(s) fora da cobertura por propriedade",
                effects.undetailed.len()
            ));
        }
        text.push('.');
        if !adjusted.is_empty() || checks_differ || resolved.notes.contains_key("ajuste") {
            text.push_str(" Trazo ajustou valores pedidos; veja 'ajustes' e 'verificacoes'.");
        }
        if let Some((summary, _)) = warnings {
            text.push(' ');
            text.push_str(&summary);
        }
        (text, data)
    }

    pub(super) fn tool_prepare_edit(&mut self, args: &Value) -> Result<ToolOutput, String> {
        Ok(match self.prepare_edit(args) {
            Ok(output) => output,
            Err(error) => self.edit_error_output(error),
        })
    }

    pub(super) fn tool_apply_edit(&mut self, args: &Value) -> Result<ToolOutput, String> {
        Ok(match self.apply_edit(args) {
            Ok(output) => output,
            Err(error) => self.edit_error_output(error),
        })
    }

    /// Parses and checks a direct request: context, target and operation,
    /// resolved against the plan as it is.
    fn direct_request(
        &self,
        args: &Value,
    ) -> Result<(EditContext, Target, Operation, Resolved), EditError> {
        let empty = Map::new();
        let map = args.as_object().unwrap_or(&empty);
        check_fields(
            map,
            &["contexto", "alvo", "operacao", "projeto_id", "dry_run"],
            "",
        )?;
        let context = parse_context(args)?;
        let target = parse_target(args)?;
        let operation = Operation::parse(args)?;
        self.check_edit_context(&context)?;
        let target = self.resolve_target(&target)?;
        let resolved = operation.resolve(&self.project, target.element)?;
        Ok((context, target, operation, resolved))
    }

    fn prepare_edit(&mut self, args: &Value) -> Result<ToolOutput, EditError> {
        let (mut context, target, operation, resolved) = self.direct_request(args)?;
        if resolved.in_effect {
            return self.no_effect(&target, &operation, &resolved);
        }
        let (after, sync) = self.simulate_edit(&target, &resolved.actions)?;
        let checks = Self::verify(&after, &target, &resolved)?;
        let effects = Effects::between(&self.project, &after);
        if effects.is_empty() {
            return self.no_effect(&target, &operation, &resolved);
        }
        context.project_guid = Some(self.project.project_guid().to_uuid_string());
        let reference = self.prepared_edits.insert(PreparedEdit {
            reference: String::new(),
            context: context.clone(),
            target,
            operation: operation.clone(),
            resolved: resolved.clone(),
            changes: effects.changes.clone(),
        });
        let project = self.project.clone();
        let (text, mut data) = self.receipt(
            "previa",
            &project,
            &after,
            &effects,
            &target,
            &operation,
            &resolved,
            &sync,
            context.revision,
            checks,
        );
        if let Value::Object(map) = &mut data {
            map.insert("referencia".to_owned(), json!(reference));
        }
        Ok(ToolOutput::ok(format!(
            "Prévia, nada foi alterado. {text} Para aplicar: aplicar_edicao(referencia='{reference}')."
        ))
        .with_structured(data))
    }

    fn apply_edit(&mut self, args: &Value) -> Result<ToolOutput, EditError> {
        let (context, target, operation, resolved, prepared) = match args.get("referencia") {
            None | Some(Value::Null) => {
                let (context, target, operation, resolved) = self.direct_request(args)?;
                (context, target, operation, resolved, None)
            }
            Some(_) => {
                let empty = Map::new();
                let map = args.as_object().unwrap_or(&empty);
                if let Some(extra) = ["contexto", "alvo", "operacao"]
                    .into_iter()
                    .find(|key| map.contains_key(*key))
                {
                    return Err(EditError::refused(
                        "combinacao_incompativel",
                        format!(
                            "Use 'referencia' sozinha ou 'contexto' + 'alvo' + 'operacao', não os dois ('{extra}')."
                        ),
                        Some(extra),
                        json!({ "aceitos": [["referencia"], ["contexto", "alvo", "operacao"]] }),
                    ));
                }
                check_fields(map, &["referencia", "projeto_id", "dry_run"], "")?;
                let reference = required(
                    strict_text(map, "referencia", "", 64)?,
                    "",
                    "referencia",
                    json!({}),
                )?;
                let prepared = self.prepared_edits.get(&reference).cloned().ok_or_else(|| {
                    EditError::refused(
                        "referencia_desconhecida",
                        format!(
                            "A referência '{reference}' não existe, expirou ou já foi aplicada. Prepare a edição de novo com preparar_edicao."
                        ),
                        Some("referencia"),
                        json!({}),
                    )
                })?;
                self.check_edit_context(&prepared.context)?;
                let id = prepared.target.element.id();
                if self.find_element(id) != Ok(prepared.target.element)
                    || self.project.guid_of(id) != prepared.target.guid
                {
                    return Err(EditError::conflict(
                        "alvo_alterado",
                        format!(
                            "O alvo {id} da prévia não existe mais como era. Consulte e prepare de novo."
                        ),
                        json!({ "alvo": element_json(&self.project, prepared.target.element) }),
                    ));
                }
                (
                    prepared.context.clone(),
                    prepared.target,
                    prepared.operation.clone(),
                    prepared.resolved.clone(),
                    Some(prepared),
                )
            }
        };
        let base_revision = context.revision;
        if prepared.is_none() && resolved.in_effect {
            return self.no_effect(&target, &operation, &resolved);
        }
        // Simulated first: a measurement the request required keeping is
        // checked, and a prepared edit must still do exactly what its
        // preview showed, before the model changes.
        let (simulated_plan, _) = self.simulate_edit(&target, &resolved.actions)?;
        Self::verify(&simulated_plan, &target, &resolved)?;
        if let Some(prepared) = &prepared {
            let now = Effects::between(&self.project, &simulated_plan);
            if now.changes != prepared.changes {
                let listed = |changes: &[PropertyChange], project: &Project| {
                    changes
                        .iter()
                        .map(|change| property_change_json(project, change))
                        .collect::<Vec<_>>()
                };
                return Err(EditError::conflict(
                    "resultado_divergente",
                    "A edição agora daria um resultado diferente da prévia; nada foi alterado. Prepare de novo.",
                    json!({
                        "previa": listed(&prepared.changes, &self.project),
                        "agora": listed(&now.changes, &simulated_plan),
                    }),
                ));
            }
        }
        let before = self.project.clone();
        self.sync_report = DependencySyncReport::default();
        self.execute_edit(&target, &resolved.actions)
            .map_err(|message| {
                EditError::refused("recusado_pelo_modelo", message, Some("operacao"), json!({}))
            })?;
        let effects = Effects::between(&before, &self.project);
        if effects.is_empty() {
            return self.no_effect(&target, &operation, &resolved);
        }
        let simulated = self.mcp_simulating;
        if let Some(prepared) = &prepared
            && !simulated
        {
            self.prepared_edits.remove(&prepared.reference);
        }
        let after = self.project.clone();
        let sync = self.sync_report.clone();
        let checks = Self::verify(&after, &target, &resolved).unwrap_or_default();
        let state = if simulated { "simulado" } else { "aplicado" };
        let (text, mut data) = self.receipt(
            state,
            &before,
            &after,
            &effects,
            &target,
            &operation,
            &resolved,
            &sync,
            base_revision,
            checks,
        );
        if let Value::Object(map) = &mut data {
            map.insert(
                "confere_com_previa".to_owned(),
                json!(prepared.as_ref().map(|p| p.changes == effects.changes)),
            );
            map.insert(
                "referencia".to_owned(),
                json!(prepared.as_ref().map(|p| p.reference.clone())),
            );
        }
        let text = if simulated {
            format!("Simulado, nada foi alterado. {text}")
        } else {
            format!(
                "Aplicado. {text} Revisão {}; desfazer com desfazer(passos=1).",
                self.plan_log.revision
            )
        };
        Ok(ToolOutput::ok(text).with_structured(data))
    }
}
