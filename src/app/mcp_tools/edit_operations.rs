//! The typed operations of targeted edits (plan P0 and P1), each read in
//! three steps: parsed from the call, resolved against the plan as it is
//! (references, directions and sides become concrete positions and
//! distances), and run as domain actions. A resolved operation also says
//! which measurements the result must show, so previews and receipts can
//! verify them.
//!
//! - `ajustar_abertura`: sill, height, width (kept centred or with one
//!   jamb fixed), door and window typology, the room a door swings into and
//!   the hinge jamb, all as absolute values.
//! - `posicionar_abertura`: a jamb or the centre at a distance from a wall
//!   end, from another opening's jamb or from where it is, on its wall or
//!   on another one, optionally with a new width checked together.
//! - `ajustar_acabamentos`: a room's finishes.
//! - `redimensionar_comodo`: one side of a rectangular room moved by a
//!   distance or to a final clear or centreline dimension, keeping the
//!   measurements the request names; without a side, the feasible sides.

use serde_json::{Map, Value, json};

use super::element_query::fold;
use super::receipts::{element_json, value_json};
use super::round;
use super::targeted_edit::{
    EditError, check_fields, object, required, strict_bool, strict_count, strict_number,
    strict_text,
};
use crate::domain::{
    element::Element,
    geometry::Point,
    guid::Guid,
    model::{Interference, OpeningKind, Project, PropertyValue, Room, RoomSide},
    openings::{DoorType, WindowType},
};

pub(super) const OPERATIONS: [&str; 4] = [
    "ajustar_abertura",
    "posicionar_abertura",
    "ajustar_acabamentos",
    "redimensionar_comodo",
];
const OPENING_FIELDS: [&str; 10] = [
    "tipo",
    "peitoril_m",
    "altura_m",
    "largura_m",
    "ancora_largura",
    "tipo_porta",
    "tipo_janela",
    "grafica_aberta",
    "abre_para",
    "dobradica",
];
const PLACE_FIELDS: [&str; 13] = [
    "tipo",
    "referencia",
    "distancia_m",
    "ponto",
    "medida",
    "sentido",
    "em_direcao_a",
    "referencia_guid",
    "referencia_id",
    "parede_guid",
    "parede_id",
    "largura_m",
    "ajuste_permitido",
];
const FINISH_FIELDS: [&str; 8] = [
    "tipo",
    "acabamento_piso",
    "acabamento_parede",
    "acabamento_teto",
    "rodape",
    "rodape_cm",
    "impermeabilizacao",
    "notas_acabamento",
];
const ROOM_FIELDS: [&str; 11] = [
    "tipo",
    "lado",
    "lado_fixo",
    "vizinho",
    "parede_guid",
    "parede_id",
    "variacao_m",
    "dimensao_m",
    "medida",
    "eixo",
    "preservar",
];
const PRESERVE_FIELDS: [&str; 4] = ["comodo", "minimo_m", "area_minima_m2", "medida"];
const REFERENCES: [&str; 4] = ["inicio_parede", "fim_parede", "posicao_atual", "abertura"];
const ANCHORS: [&str; 7] = [
    "centro",
    "batente_inicio",
    "batente_fim",
    "esquerda",
    "direita",
    "superior",
    "inferior",
];
const HINGES: [&str; 6] = [
    "inicio_parede",
    "fim_parede",
    "esquerda",
    "direita",
    "superior",
    "inferior",
];
const SIDES: [&str; 4] = ["esquerda", "direita", "superior", "inferior"];

/// Ranges the domain accepts (`set_opening_heights`, `editar_comodo`).
const SILL_RANGE: (f64, f64) = (0.0, 2.5);
const HEIGHT_RANGE: (f64, f64) = (0.3, 3.5);
const BASEBOARD_RANGE: (f64, f64) = (0.0, 50.0);
/// Below this, two lengths are the same (m).
const SAME: f64 = 1e-6;

/// A property asked for, with the value requested, as the receipt names it.
pub(super) type Requested = (&'static str, Option<&'static str>, PropertyValue);

fn text_value(text: &str) -> PropertyValue {
    if text.trim().is_empty() {
        PropertyValue::None
    } else {
        PropertyValue::Text(text.to_owned())
    }
}

fn refused(
    code: &'static str,
    message: impl Into<String>,
    field: &str,
    details: Value,
) -> EditError {
    EditError::refused(code, message, Some(field), details)
}

fn invalid_choice(field: &str, raw: &str, accepted: &[&str]) -> EditError {
    refused(
        "valor_invalido",
        format!("'{field}' desconhecido: '{raw}'."),
        field,
        json!({ "aceitos": accepted }),
    )
}

/// A choice among `accepted`, folded as people type it.
fn choice(
    map: &Map<String, Value>,
    key: &str,
    accepted: &[&str],
) -> Result<Option<String>, EditError> {
    let field = format!("operacao.{key}");
    match strict_text(map, key, "operacao", 60)? {
        Some(raw) => {
            let value = fold(&raw).replace(['-', ' '], "_");
            if accepted.contains(&value.as_str()) {
                Ok(Some(value))
            } else {
                Err(invalid_choice(&field, &raw, accepted))
            }
        }
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// The operations as called

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct OpeningEdit {
    sill: Option<f64>,
    height: Option<f64>,
    width: Option<f64>,
    width_anchor: Option<String>,
    door_type: Option<DoorType>,
    window_type: Option<WindowType>,
    open_graphic: Option<bool>,
    swings_into: Option<String>,
    hinge: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PlaceEdit {
    reference: String,
    distance: f64,
    point: Option<String>,
    measure: Option<String>,
    direction: Option<String>,
    towards_room: Option<String>,
    reference_guid: Option<String>,
    reference_id: Option<u64>,
    wall_guid: Option<String>,
    wall_id: Option<u64>,
    width: Option<f64>,
    adjust: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct FinishEdit {
    floor: Option<String>,
    wall: Option<String>,
    ceiling: Option<String>,
    baseboard: Option<String>,
    baseboard_cm: Option<f64>,
    waterproofing: Option<bool>,
    notes: Option<String>,
}

/// A measurement the request requires keeping.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Preserve {
    room: String,
    min: Option<f64>,
    min_area: Option<f64>,
    clear: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RoomFaceEdit {
    side: Option<String>,
    fixed_side: Option<String>,
    neighbour: Option<String>,
    wall_guid: Option<String>,
    wall_id: Option<u64>,
    change: Option<f64>,
    dimension: Option<f64>,
    clear: Option<bool>,
    axis: Option<String>,
    preserve: Vec<Preserve>,
}

/// A typed operation as the call gave it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Operation {
    Opening(OpeningEdit),
    Place(PlaceEdit),
    Finishes(FinishEdit),
    RoomFace(RoomFaceEdit),
}

fn insert<T: Into<Value>>(map: &mut Map<String, Value>, key: &str, value: Option<T>) {
    if let Some(value) = value {
        map.insert(key.to_owned(), value.into());
    }
}

impl Operation {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Opening(_) => "ajustar_abertura",
            Self::Place(_) => "posicionar_abertura",
            Self::Finishes(_) => "ajustar_acabamentos",
            Self::RoomFace(_) => "redimensionar_comodo",
        }
    }

    /// The operation as Trazo understood it.
    pub(super) fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("tipo".to_owned(), json!(self.name()));
        match self {
            Self::Opening(edit) => {
                insert(&mut map, "peitoril_m", edit.sill);
                insert(&mut map, "altura_m", edit.height);
                insert(&mut map, "largura_m", edit.width);
                insert(&mut map, "ancora_largura", edit.width_anchor.clone());
                insert(&mut map, "tipo_porta", edit.door_type.map(DoorType::key));
                insert(
                    &mut map,
                    "tipo_janela",
                    edit.window_type.map(WindowType::key),
                );
                insert(&mut map, "grafica_aberta", edit.open_graphic);
                insert(&mut map, "abre_para", edit.swings_into.clone());
                insert(&mut map, "dobradica", edit.hinge.clone());
            }
            Self::Place(edit) => {
                map.insert("referencia".to_owned(), json!(edit.reference));
                map.insert("distancia_m".to_owned(), json!(edit.distance));
                insert(&mut map, "ponto", edit.point.clone());
                insert(&mut map, "medida", edit.measure.clone());
                insert(&mut map, "sentido", edit.direction.clone());
                insert(&mut map, "em_direcao_a", edit.towards_room.clone());
                insert(&mut map, "referencia_guid", edit.reference_guid.clone());
                insert(&mut map, "referencia_id", edit.reference_id);
                insert(&mut map, "parede_guid", edit.wall_guid.clone());
                insert(&mut map, "parede_id", edit.wall_id);
                insert(&mut map, "largura_m", edit.width);
                if edit.adjust {
                    map.insert("ajuste_permitido".to_owned(), json!(true));
                }
            }
            Self::Finishes(edit) => {
                for (key, value) in [
                    ("acabamento_piso", &edit.floor),
                    ("acabamento_parede", &edit.wall),
                    ("acabamento_teto", &edit.ceiling),
                    ("rodape", &edit.baseboard),
                    ("notas_acabamento", &edit.notes),
                ] {
                    insert(&mut map, key, value.clone());
                }
                insert(&mut map, "rodape_cm", edit.baseboard_cm);
                insert(&mut map, "impermeabilizacao", edit.waterproofing);
            }
            Self::RoomFace(edit) => {
                insert(&mut map, "lado", edit.side.clone());
                insert(&mut map, "lado_fixo", edit.fixed_side.clone());
                insert(&mut map, "vizinho", edit.neighbour.clone());
                insert(&mut map, "parede_guid", edit.wall_guid.clone());
                insert(&mut map, "parede_id", edit.wall_id);
                insert(&mut map, "variacao_m", edit.change);
                insert(&mut map, "dimensao_m", edit.dimension);
                insert(
                    &mut map,
                    "medida",
                    edit.clear
                        .map(|clear| if clear { "interna" } else { "eixo" }),
                );
                insert(&mut map, "eixo", edit.axis.clone());
                if !edit.preserve.is_empty() {
                    let list: Vec<Value> = edit
                        .preserve
                        .iter()
                        .map(|keep| {
                            let mut item = Map::new();
                            item.insert("comodo".to_owned(), json!(keep.room));
                            insert(&mut item, "minimo_m", keep.min);
                            insert(&mut item, "area_minima_m2", keep.min_area);
                            item.insert(
                                "medida".to_owned(),
                                json!(if keep.clear { "interna" } else { "eixo" }),
                            );
                            Value::Object(item)
                        })
                        .collect();
                    map.insert("preservar".to_owned(), Value::Array(list));
                }
            }
        }
        Value::Object(map)
    }

    pub(super) fn parse(args: &Value) -> Result<Self, EditError> {
        let map = required(
            object(args, "operacao")?,
            "",
            "operacao",
            json!({ "exemplo": { "tipo": "ajustar_abertura", "peitoril_m": 1.2 } }),
        )?;
        let kind = required(
            strict_text(map, "tipo", "operacao", 40)?,
            "operacao",
            "tipo",
            json!({ "aceitos": OPERATIONS }),
        )?;
        let p = "operacao";
        match kind.as_str() {
            "ajustar_abertura" => {
                check_fields(map, &OPENING_FIELDS, p)?;
                let door_type = match strict_text(map, "tipo_porta", p, 40)? {
                    Some(raw) => Some(
                        DoorType::from_str_loose(&raw.replace(['-', ' '], "_")).ok_or_else(
                            || {
                                invalid_choice(
                                    "operacao.tipo_porta",
                                    &raw,
                                    &DoorType::ALL.map(DoorType::key),
                                )
                            },
                        )?,
                    ),
                    None => None,
                };
                let window_type = match strict_text(map, "tipo_janela", p, 40)? {
                    Some(raw) => Some(
                        WindowType::from_str_loose(&raw.replace(['-', ' '], "_")).ok_or_else(
                            || {
                                invalid_choice(
                                    "operacao.tipo_janela",
                                    &raw,
                                    &WindowType::ALL.map(WindowType::key),
                                )
                            },
                        )?,
                    ),
                    None => None,
                };
                let edit = OpeningEdit {
                    sill: strict_number(map, "peitoril_m", p, "m", SILL_RANGE)?,
                    height: strict_number(map, "altura_m", p, "m", HEIGHT_RANGE)?,
                    // Each kind's own range is checked against the target.
                    width: strict_number(map, "largura_m", p, "m", (0.01, 100.0))?,
                    width_anchor: choice(map, "ancora_largura", &ANCHORS)?,
                    door_type,
                    window_type,
                    open_graphic: strict_bool(map, "grafica_aberta", p)?,
                    swings_into: strict_text(map, "abre_para", p, 200)?
                        .filter(|room| !room.is_empty()),
                    hinge: choice(map, "dobradica", &HINGES)?,
                };
                if edit.width_anchor.is_some() && edit.width.is_none() {
                    return Err(refused(
                        "combinacao_incompativel",
                        "'operacao.ancora_largura' acompanha 'operacao.largura_m'.",
                        "operacao.ancora_largura",
                        json!({ "requer": ["largura_m"] }),
                    ));
                }
                if edit == OpeningEdit::default() {
                    return Err(refused(
                        "campo_obrigatorio",
                        "Informe ao menos uma propriedade da abertura a ajustar.",
                        "operacao",
                        json!({ "aceitos": &OPENING_FIELDS[1..] }),
                    ));
                }
                Ok(Self::Opening(edit))
            }
            "posicionar_abertura" => {
                check_fields(map, &PLACE_FIELDS, p)?;
                let reference = required(
                    choice(map, "referencia", &REFERENCES)?,
                    p,
                    "referencia",
                    json!({ "aceitos": REFERENCES }),
                )?;
                let distance = required(
                    strict_number(map, "distancia_m", p, "m", (0.0, 1000.0))?,
                    p,
                    "distancia_m",
                    json!({ "unidade": "m" }),
                )?;
                Ok(Self::Place(PlaceEdit {
                    reference,
                    distance,
                    point: choice(map, "ponto", &["batente_proximo", "centro"])?,
                    measure: choice(map, "medida", &["eixo", "face_interna"])?,
                    direction: choice(map, "sentido", &["inicio_parede", "fim_parede"])?,
                    towards_room: strict_text(map, "em_direcao_a", p, 200)?
                        .filter(|room| !room.is_empty()),
                    reference_guid: strict_text(map, "referencia_guid", p, 64)?
                        .filter(|guid| !guid.is_empty()),
                    reference_id: strict_count(map, "referencia_id", p)?,
                    wall_guid: strict_text(map, "parede_guid", p, 64)?
                        .filter(|guid| !guid.is_empty()),
                    wall_id: strict_count(map, "parede_id", p)?,
                    width: strict_number(map, "largura_m", p, "m", (0.01, 100.0))?,
                    adjust: strict_bool(map, "ajuste_permitido", p)?.unwrap_or(false),
                }))
            }
            "ajustar_acabamentos" => {
                check_fields(map, &FINISH_FIELDS, p)?;
                let edit = FinishEdit {
                    floor: strict_text(map, "acabamento_piso", p, 200)?,
                    wall: strict_text(map, "acabamento_parede", p, 200)?,
                    ceiling: strict_text(map, "acabamento_teto", p, 200)?,
                    baseboard: strict_text(map, "rodape", p, 200)?,
                    baseboard_cm: strict_number(map, "rodape_cm", p, "cm", BASEBOARD_RANGE)?,
                    waterproofing: strict_bool(map, "impermeabilizacao", p)?,
                    notes: strict_text(map, "notas_acabamento", p, 4000)?,
                };
                if edit == FinishEdit::default() {
                    return Err(refused(
                        "campo_obrigatorio",
                        "Informe ao menos um acabamento a ajustar.",
                        "operacao",
                        json!({ "aceitos": &FINISH_FIELDS[1..] }),
                    ));
                }
                Ok(Self::Finishes(edit))
            }
            "redimensionar_comodo" => {
                check_fields(map, &ROOM_FIELDS, p)?;
                let clear = choice(map, "medida", &["interna", "eixo"])?.map(|m| m == "interna");
                let preserve = match map.get("preservar") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::Array(items)) => items
                        .iter()
                        .enumerate()
                        .map(|(index, item)| {
                            let prefix = format!("operacao.preservar[{index}]");
                            let item = item.as_object().ok_or_else(|| {
                                refused(
                                    "valor_invalido",
                                    format!("'{prefix}' deve ser um objeto."),
                                    &prefix,
                                    json!({ "campos": PRESERVE_FIELDS }),
                                )
                            })?;
                            check_fields(item, &PRESERVE_FIELDS, &prefix)?;
                            let keep = Preserve {
                                room: required(
                                    strict_text(item, "comodo", &prefix, 200)?
                                        .filter(|room| !room.is_empty()),
                                    &prefix,
                                    "comodo",
                                    json!({}),
                                )?,
                                min: strict_number(item, "minimo_m", &prefix, "m", (0.0, 1000.0))?,
                                min_area: strict_number(
                                    item,
                                    "area_minima_m2",
                                    &prefix,
                                    "m²",
                                    (0.0, 100_000.0),
                                )?,
                                clear: match strict_text(item, "medida", &prefix, 20)?.as_deref() {
                                    None | Some("interna") => true,
                                    Some("eixo") => false,
                                    Some(other) => {
                                        return Err(invalid_choice(
                                            &format!("{prefix}.medida"),
                                            other,
                                            &["interna", "eixo"],
                                        ));
                                    }
                                },
                            };
                            if keep.min.is_none() && keep.min_area.is_none() {
                                return Err(refused(
                                    "campo_obrigatorio",
                                    format!(
                                        "Informe '{prefix}.minimo_m' ou '{prefix}.area_minima_m2'."
                                    ),
                                    &format!("{prefix}.minimo_m"),
                                    json!({}),
                                ));
                            }
                            Ok(keep)
                        })
                        .collect::<Result<Vec<_>, EditError>>()?,
                    Some(other) => {
                        return Err(refused(
                            "valor_invalido",
                            "'operacao.preservar' deve ser uma lista.",
                            "operacao.preservar",
                            json!({ "recebido": other }),
                        ));
                    }
                };
                let edit = RoomFaceEdit {
                    side: choice(map, "lado", &SIDES)?,
                    fixed_side: choice(map, "lado_fixo", &SIDES)?,
                    neighbour: strict_text(map, "vizinho", p, 200)?.filter(|n| !n.is_empty()),
                    wall_guid: strict_text(map, "parede_guid", p, 64)?.filter(|g| !g.is_empty()),
                    wall_id: strict_count(map, "parede_id", p)?,
                    change: strict_number(map, "variacao_m", p, "m", (-50.0, 50.0))?,
                    dimension: strict_number(map, "dimensao_m", p, "m", (0.5, 500.0))?,
                    clear,
                    axis: choice(map, "eixo", &["largura", "profundidade"])?,
                    preserve,
                };
                match (edit.change, edit.dimension) {
                    (None, None) => {
                        return Err(refused(
                            "campo_obrigatorio",
                            "Informe 'operacao.variacao_m' ou 'operacao.dimensao_m'.",
                            "operacao.variacao_m",
                            json!({ "aceitos": ["variacao_m", "dimensao_m"] }),
                        ));
                    }
                    (Some(_), Some(_)) => {
                        return Err(refused(
                            "combinacao_incompativel",
                            "Use 'variacao_m' ou 'dimensao_m', não os dois.",
                            "operacao.dimensao_m",
                            json!({}),
                        ));
                    }
                    (Some(change), None) if change.abs() < SAME => {
                        return Err(refused(
                            "valor_invalido",
                            "'operacao.variacao_m' não pode ser zero.",
                            "operacao.variacao_m",
                            json!({ "unidade": "m" }),
                        ));
                    }
                    (None, Some(_)) if edit.clear.is_none() => {
                        return Err(refused(
                            "campo_obrigatorio",
                            "Com 'dimensao_m', diga se é a medida 'interna' (entre faces) ou de 'eixo'.",
                            "operacao.medida",
                            json!({ "aceitos": ["interna", "eixo"] }),
                        ));
                    }
                    _ => {}
                }
                Ok(Self::RoomFace(edit))
            }
            other => Err(invalid_choice("operacao.tipo", other, &OPERATIONS)),
        }
    }
}

// ---------------------------------------------------------------------------
// Resolved against the plan

/// What a position is measured from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PlaceReference {
    WallStart,
    WallEnd,
    /// Where the opening's start jamb was (`from`), moving towards the
    /// wall's end or start.
    Current {
        towards_end: bool,
        from: f64,
    },
    /// Another opening's jambs (`start`, `end` on the wall), with this one
    /// towards the wall's end from it (`after`) or towards its start.
    Opening {
        id: u64,
        after: bool,
        start: f64,
        end: f64,
    },
}

/// How a distance along a wall is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PlaceSpec {
    reference: PlaceReference,
    /// To the centre, rather than the nearer jamb.
    centre: bool,
    /// From the internal face of the wall joined at the end, rather than
    /// the wall's end on its centreline.
    face: bool,
}

/// An opening's wall, width and the faces at its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    length: f64,
    width: f64,
    start_margin: f64,
    end_margin: f64,
}

impl PlaceSpec {
    fn reference_key(&self) -> &'static str {
        match self.reference {
            PlaceReference::WallStart => "inicio_parede",
            PlaceReference::WallEnd => "fim_parede",
            PlaceReference::Current { .. } => "posicao_atual",
            PlaceReference::Opening { .. } => "abertura",
        }
    }

    fn point_key(&self) -> &'static str {
        if self.centre {
            "centro"
        } else {
            "batente_proximo"
        }
    }

    fn measure_key(&self) -> &'static str {
        if self.face { "face_interna" } else { "eixo" }
    }

    /// The start-jamb offset that puts the measured point `distance` away.
    fn offset(&self, frame: Frame, distance: f64) -> f64 {
        let half = frame.width / 2.0;
        let point = if self.centre { half } else { 0.0 };
        match self.reference {
            PlaceReference::WallStart => {
                let face = if self.face { frame.start_margin } else { 0.0 };
                distance + face - point
            }
            PlaceReference::WallEnd => {
                let face = if self.face { frame.end_margin } else { 0.0 };
                frame.length - frame.width - distance - face + point
            }
            PlaceReference::Current { towards_end, from } => {
                if towards_end {
                    from + distance
                } else {
                    from - distance
                }
            }
            PlaceReference::Opening {
                after, start, end, ..
            } => {
                if after {
                    end + distance - point
                } else {
                    start - frame.width - distance + point
                }
            }
        }
    }

    /// The distance of the measured point when the start jamb is at
    /// `offset`: the inverse of [`Self::offset`].
    fn distance(&self, frame: Frame, offset: f64) -> f64 {
        let half = frame.width / 2.0;
        let point = if self.centre { half } else { 0.0 };
        match self.reference {
            PlaceReference::WallStart => {
                let face = if self.face { frame.start_margin } else { 0.0 };
                offset + point - face
            }
            PlaceReference::WallEnd => {
                let face = if self.face { frame.end_margin } else { 0.0 };
                frame.length - frame.width - offset - face + point
            }
            PlaceReference::Current { towards_end, from } => {
                if towards_end {
                    offset - from
                } else {
                    from - offset
                }
            }
            PlaceReference::Opening {
                after, start, end, ..
            } => {
                if after {
                    offset + point - end
                } else {
                    start - frame.width - offset + point
                }
            }
        }
    }
}

/// A step the operation takes on the plan.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// A new width, kept centred (the inspector's and P0's behaviour).
    OpeningWidth(f64),
    /// Wall, width and start-jamb offset, set together.
    OpeningPlace {
        wall: u64,
        width: f64,
        offset: f64,
    },
    OpeningHeights {
        height: Option<f64>,
        sill: Option<f64>,
    },
    DoorType(DoorType),
    WindowType(WindowType),
    OpenGraphic(bool),
    /// Absolute swing side and hinge jamb.
    Orientation {
        flip_side: Option<bool>,
        flip_hinge: Option<bool>,
    },
    Finishes(FinishEdit),
    RoomFace {
        side: RoomSide,
        distance: f64,
    },
}

impl Action {
    /// Runs the step on `project`, for element `id`.
    pub(super) fn run(&self, project: &mut Project, id: u64) -> Result<(), String> {
        match self {
            Self::OpeningWidth(width) => project.update_opening_width(id, *width),
            Self::OpeningPlace {
                wall,
                width,
                offset,
            } => project.place_opening(id, *wall, *width, *offset),
            Self::OpeningHeights { height, sill } => {
                project.set_opening_heights(id, *height, *sill)
            }
            Self::DoorType(door) => project.set_opening_door_type(id, *door),
            Self::WindowType(window) => project.set_opening_window_type(id, *window),
            Self::OpenGraphic(open) => project.set_opening_window_open_graphic(id, *open),
            Self::Orientation {
                flip_side,
                flip_hinge,
            } => {
                let opening = project
                    .openings
                    .iter_mut()
                    .find(|opening| opening.id == id)
                    .ok_or("Abertura não encontrada.")?;
                if let Some(side) = flip_side {
                    opening.flip_side = *side;
                }
                if let Some(hinge) = flip_hinge {
                    opening.flip_hinge = *hinge;
                }
                Ok(())
            }
            Self::Finishes(edit) => {
                let mut finishes = project
                    .rooms
                    .iter()
                    .find(|room| room.id == id)
                    .ok_or("Cômodo não encontrado.")?
                    .finishes
                    .clone()
                    .unwrap_or_else(|| crate::domain::finishes::RoomFinishes {
                        baseboard_height_cm: 10.0,
                        ..Default::default()
                    });
                if let Some(value) = &edit.floor {
                    finishes.floor = value.clone();
                }
                if let Some(value) = &edit.wall {
                    finishes.wall = value.clone();
                }
                if let Some(value) = &edit.ceiling {
                    finishes.ceiling = value.clone();
                }
                if let Some(value) = &edit.baseboard {
                    finishes.baseboard = value.clone();
                }
                if let Some(cm) = edit.baseboard_cm {
                    finishes.baseboard_height_cm = cm;
                }
                if let Some(flag) = edit.waterproofing {
                    finishes.waterproofing = flag;
                }
                if let Some(value) = &edit.notes {
                    finishes.notes = value.clone();
                }
                project.set_room_finishes(id, Some(finishes))
            }
            Self::RoomFace { side, distance } => project.move_room_face(id, *side, *distance),
        }
    }
}

/// A measurement the result must show.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Check {
    /// The opening's jamb or centre at `requested` metres, read by `spec`.
    Placement { spec: PlaceSpec, requested: f64 },
    /// The room's width or depth, clear or between centrelines.
    RoomDimension {
        width: bool,
        clear: bool,
        requested: f64,
    },
    /// A room the request requires keeping at a minimum dimension or area
    /// along the axis that changes.
    Preserve {
        room: u64,
        width: bool,
        clear: bool,
        min: Option<f64>,
        min_area: Option<f64>,
    },
}

/// What the result shows for a check.
pub(super) struct CheckOutcome {
    pub json: Value,
    /// The measurement differs from the one requested (an adjustment).
    pub differs: bool,
    /// A measurement the request required keeping was not kept.
    pub violation: Option<EditError>,
}

fn opening_frame(project: &Project, id: u64) -> Option<(Frame, f64)> {
    let opening = project.openings.iter().find(|opening| opening.id == id)?;
    let wall = project
        .walls
        .iter()
        .find(|wall| wall.id == opening.wall_id)?;
    let frame = Frame {
        length: wall.length(),
        width: opening.width(),
        start_margin: project.wall_end_margin(wall.id, true),
        end_margin: project.wall_end_margin(wall.id, false),
    };
    Some((frame, project.opening_start_offset(id)?))
}

impl Check {
    pub(super) fn evaluate(&self, project: &Project, element: Element) -> CheckOutcome {
        let id = element.id();
        match self {
            Self::Placement { spec, requested } => {
                let effective =
                    opening_frame(project, id).map(|(frame, offset)| spec.distance(frame, offset));
                let differs = effective.is_none_or(|e| (e - requested).abs() > 1e-3);
                CheckOutcome {
                    json: json!({
                        "tipo": "posicao",
                        "referencia": spec.reference_key(),
                        "ponto": spec.point_key(),
                        "medida": spec.measure_key(),
                        "solicitado": round(*requested),
                        "efetivo": effective.map(round),
                        "unidade": "m",
                        "ok": !differs,
                    }),
                    differs,
                    violation: None,
                }
            }
            Self::RoomDimension {
                width,
                clear,
                requested,
            } => {
                let effective = project
                    .room_faces(id)
                    .ok()
                    .map(|faces| faces.dimension(*width, *clear));
                let differs = effective.is_none_or(|e| (e - requested).abs() > 1e-3);
                CheckOutcome {
                    json: json!({
                        "tipo": "dimensao_comodo",
                        "eixo": if *width { "largura" } else { "profundidade" },
                        "medida": if *clear { "interna" } else { "eixo" },
                        "solicitado": round(*requested),
                        "efetivo": effective.map(round),
                        "unidade": "m",
                        "ok": !differs,
                    }),
                    differs,
                    violation: None,
                }
            }
            Self::Preserve {
                room,
                width,
                clear,
                min,
                min_area,
            } => {
                let dimension = project
                    .room_faces(*room)
                    .ok()
                    .map(|faces| faces.dimension(*width, *clear));
                let area = project
                    .rooms
                    .iter()
                    .find(|r| r.id == *room)
                    .and_then(|r| project.room_area(r));
                let short = min.zip(dimension).filter(|(min, got)| got + 1e-3 < *min);
                let small = min_area.zip(area).filter(|(min, got)| got + 1e-3 < *min);
                let ok = short.is_none() && small.is_none();
                let room_json = element_json(project, Element::Room(*room));
                let json = json!({
                    "tipo": "preservar",
                    "comodo": room_json,
                    "eixo": if *width { "largura" } else { "profundidade" },
                    "medida": if *clear { "interna" } else { "eixo" },
                    "minimo_m": min,
                    "efetivo_m": dimension.map(round),
                    "area_minima_m2": min_area,
                    "area_efetiva_m2": area.map(round),
                    "ok": ok,
                });
                let violation = (!ok).then(|| {
                    let name = project
                        .rooms
                        .iter()
                        .find(|r| r.id == *room)
                        .map(|r| r.display_name().to_owned())
                        .unwrap_or_default();
                    EditError::refused(
                        "medida_nao_preservada",
                        match (short, small) {
                            (Some((min, got)), _) => format!(
                                "O cômodo \"{name}\" ficaria com {} m, abaixo do mínimo de {} m pedido. Nada foi alterado.",
                                round(got),
                                round(min)
                            )
                            .replace('.', ","),
                            (None, Some((min, got))) => format!(
                                "O cômodo \"{name}\" ficaria com {} m², abaixo dos {} m² pedidos. Nada foi alterado.",
                                round(got),
                                round(min)
                            )
                            .replace('.', ","),
                            _ => String::new(),
                        },
                        Some("operacao.preservar"),
                        json!({
                            "verificacao": json.clone(),
                            "excesso_m": short.map(|(min, got)| round(min - got)),
                        }),
                    )
                });
                CheckOutcome {
                    json,
                    differs: false,
                    violation,
                }
            }
        }
    }
}

/// An operation resolved against the plan.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Resolved {
    pub actions: Vec<Action>,
    /// Properties asked for, with the values requested.
    pub requested: Vec<Requested>,
    pub checks: Vec<Check>,
    /// How the request was read: references, directions, sides, ranges.
    pub notes: Map<String, Value>,
    /// What was asked is already the plan's state.
    pub in_effect: bool,
}

/// Requested values the plan has a different value for.
pub(super) fn adjustments(
    project: &Project,
    target: Element,
    requested: &[Requested],
) -> Vec<Value> {
    requested
        .iter()
        .filter_map(|(name, unit, requested)| {
            let effective = project
                .element_property(target, name)
                .unwrap_or(PropertyValue::None);
            let same = match (requested, &effective) {
                (PropertyValue::Number(a), PropertyValue::Number(b)) => (a - b).abs() <= 1e-6,
                (a, b) => a == b,
            };
            (!same).then(|| {
                json!({
                    "propriedade": name,
                    "solicitado": value_json(requested, *unit),
                    "efetivo": value_json(&effective, *unit),
                    "unidade": unit,
                })
            })
        })
        .collect()
}

/// The element `guid` or `id` names, if either is given.
fn element_ref(
    project: &Project,
    guid: Option<&str>,
    id: Option<u64>,
    field: &str,
) -> Result<Option<u64>, EditError> {
    if let Some(raw) = guid {
        let parsed = Guid::parse(raw).ok_or_else(|| {
            refused(
                "valor_invalido",
                format!("'{field}' não é um UUID nem um IFC GlobalId: '{raw}'."),
                field,
                json!({}),
            )
        })?;
        return project.id_by_guid(parsed).map(Some).ok_or_else(|| {
            refused(
                "alvo_nao_encontrado",
                format!("Nenhum elemento tem o GUID {raw}."),
                field,
                json!({}),
            )
        });
    }
    Ok(id)
}

/// The rooms on the active floor called `name`: exact names (without
/// accents or case) first, then names containing it.
fn rooms_named<'a>(project: &'a Project, name: &str) -> Vec<&'a Room> {
    let wanted = fold(name);
    let exact: Vec<&Room> = project
        .rooms
        .iter()
        .filter(|room| fold(room.display_name()) == wanted)
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    project
        .rooms
        .iter()
        .filter(|room| fold(room.display_name()).contains(&wanted))
        .collect()
}

fn room_names(rooms: &[&Room]) -> Vec<String> {
    rooms
        .iter()
        .map(|room| room.display_name().to_owned())
        .collect()
}

/// The room on each side of an opening's wall: along the wall's left
/// normal and opposite it.
pub(super) fn rooms_beside(project: &Project, opening_id: u64) -> (Option<u64>, Option<u64>) {
    let Some(opening) = project.openings.iter().find(|o| o.id == opening_id) else {
        return (None, None);
    };
    let Some(wall) = project.walls.iter().find(|w| w.id == opening.wall_id) else {
        return (None, None);
    };
    let Some(direction) = wall.end.minus(wall.start).normalized() else {
        return (None, None);
    };
    let normal = Point::new(-direction.y, direction.x);
    let reach = wall.thickness() / 2.0 + 0.25;
    let centre = wall.point_at(opening.t);
    (
        project.room_at(centre.translated(normal.scaled(reach))),
        project.room_at(centre.translated(normal.scaled(-reach))),
    )
}

fn room_label(project: &Project, room: Option<u64>) -> String {
    room.and_then(|id| project.rooms.iter().find(|r| r.id == id))
        .map_or_else(
            || "exterior".to_owned(),
            |room| room.display_name().to_owned(),
        )
}

/// Whether the jamb at the wall's end (rather than its start) is the one
/// `side` names in plan terms (Y up): esquerda, direita, superior, inferior.
fn end_jamb_is(
    project: &Project,
    opening_id: u64,
    side: &str,
    field: &str,
) -> Result<bool, EditError> {
    let opening = project
        .openings
        .iter()
        .find(|o| o.id == opening_id)
        .ok_or_else(|| {
            refused(
                "alvo_nao_encontrado",
                "Abertura não encontrada.",
                field,
                json!({}),
            )
        })?;
    let wall = project
        .walls
        .iter()
        .find(|w| w.id == opening.wall_id)
        .ok_or_else(|| {
            refused(
                "alvo_nao_encontrado",
                "Parede não encontrada.",
                field,
                json!({}),
            )
        })?;
    // Along the wall, start to end, in plan terms (Y up).
    let (dx, dy) = (wall.end.x - wall.start.x, -(wall.end.y - wall.start.y));
    let along = match side {
        "esquerda" => -dx,
        "direita" => dx,
        "superior" => dy,
        "inferior" => -dy,
        _ => 0.0,
    };
    if along.abs() < 1e-6 * wall.length().max(1.0) {
        return Err(refused(
            "valor_invalido",
            format!(
                "A parede é perpendicular a esse sentido: '{side}' não distingue os batentes. Use {}, ou batente_inicio/batente_fim.",
                if dx.abs() < dy.abs() {
                    "superior ou inferior"
                } else {
                    "esquerda ou direita"
                }
            ),
            field,
            json!({ "aceitos": if dx.abs() < dy.abs() { ["superior", "inferior"] } else { ["esquerda", "direita"] } }),
        ));
    }
    Ok(along > 0.0)
}

/// The free stretches of `limits` read as distances by `spec`, sorted.
fn ranges_json(spec: &PlaceSpec, frame: Frame, free: &[(f64, f64)]) -> Value {
    let mut ranges: Vec<(f64, f64)> = free
        .iter()
        .map(|(a, b)| {
            let (x, y) = (spec.distance(frame, *a), spec.distance(frame, *b));
            (x.min(y), x.max(y))
        })
        .collect();
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    json!(
        ranges
            .into_iter()
            .map(|(a, b)| json!({ "min": round(a), "max": round(b) }))
            .collect::<Vec<_>>()
    )
}

fn interference_json(project: &Project, interference: Interference) -> Value {
    match interference {
        Interference::Opening(id) => {
            let mut value = element_json(project, Element::Opening(id));
            if let Value::Object(map) = &mut value {
                map.insert(
                    "motivo".to_owned(),
                    json!("abertura vizinha (10 cm entre aberturas)"),
                );
            }
            value
        }
        Interference::WallEnd { at_start } => json!({
            "tipo": "extremidade_parede",
            "extremidade": if at_start { "inicio" } else { "fim" },
            "motivo": "fim da parede ou face da parede que chega nela",
        }),
    }
}

impl Operation {
    /// Resolves the operation against `project` for `element`: refuses
    /// what the element cannot take and turns references, directions and
    /// sides into concrete steps.
    pub(super) fn resolve(
        &self,
        project: &Project,
        element: Element,
    ) -> Result<Resolved, EditError> {
        let found = super::receipts::element_type(project, element);
        let incompatible_target = |applies: Value| {
            refused(
                "tipo_incompativel",
                format!("A operação '{}' não se aplica a {found}.", self.name()),
                "operacao.tipo",
                json!({ "tipo_alvo": found, "aplica_se_a": applies }),
            )
        };
        let openings = json!(["janela", "porta", "porta_vai_e_vem", "vao_livre", "portao"]);
        match (self, element) {
            (Self::Opening(edit), Element::Opening(id)) => resolve_opening(project, id, edit),
            (Self::Place(edit), Element::Opening(id)) => resolve_place(project, id, edit),
            (Self::Finishes(edit), Element::Room(_)) => {
                let mut requested: Vec<Requested> = Vec::new();
                for (name, value) in [
                    ("acabamento_piso", &edit.floor),
                    ("acabamento_parede", &edit.wall),
                    ("acabamento_teto", &edit.ceiling),
                    ("rodape", &edit.baseboard),
                    ("notas_acabamento", &edit.notes),
                ] {
                    if let Some(value) = value {
                        requested.push((name, None, text_value(value)));
                    }
                }
                if let Some(cm) = edit.baseboard_cm {
                    requested.push(("rodape_cm", Some("cm"), PropertyValue::Number(cm)));
                }
                if let Some(flag) = edit.waterproofing {
                    requested.push(("impermeabilizacao", None, PropertyValue::Flag(flag)));
                }
                let in_effect = adjustments(project, element, &requested).is_empty();
                Ok(Resolved {
                    actions: vec![Action::Finishes(edit.clone())],
                    requested,
                    checks: Vec::new(),
                    notes: Map::new(),
                    in_effect,
                })
            }
            (Self::RoomFace(edit), Element::Room(id)) => resolve_room_face(project, id, edit, self),
            (Self::Opening(_) | Self::Place(_), _) => Err(incompatible_target(openings)),
            (Self::Finishes(_) | Self::RoomFace(_), _) => {
                Err(incompatible_target(json!(["comodo"])))
            }
        }
    }
}

fn resolve_opening(project: &Project, id: u64, edit: &OpeningEdit) -> Result<Resolved, EditError> {
    let element = Element::Opening(id);
    let found = super::receipts::element_type(project, element);
    let opening = project
        .openings
        .iter()
        .find(|opening| opening.id == id)
        .ok_or_else(|| {
            refused(
                "alvo_nao_encontrado",
                "Abertura não encontrada.",
                "alvo",
                json!({}),
            )
        })?;
    let kind = opening.kind;
    let incompatible = |field: &str, applies: &[&str]| {
        let field = format!("operacao.{field}");
        refused(
            "combinacao_incompativel",
            format!("'{field}' não se aplica a {found}."),
            &field,
            json!({ "tipo_alvo": found, "aplica_se_a": applies }),
        )
    };
    let window = kind == OpeningKind::Window;
    if edit.sill.is_some() && !window {
        return Err(incompatible("peitoril_m", &["janela"]));
    }
    if edit.window_type.is_some() && !window {
        return Err(incompatible("tipo_janela", &["janela"]));
    }
    if edit.open_graphic.is_some() && !window {
        return Err(incompatible("grafica_aberta", &["janela"]));
    }
    if edit.door_type.is_some() && !matches!(kind, OpeningKind::Door | OpeningKind::Gate) {
        return Err(incompatible("tipo_porta", &["porta", "portao"]));
    }
    if (edit.swings_into.is_some() || edit.hinge.is_some()) && !kind.is_door() {
        let field = if edit.swings_into.is_some() {
            "abre_para"
        } else {
            "dobradica"
        };
        return Err(incompatible(field, &["porta", "porta_vai_e_vem", "portao"]));
    }
    let mut requested: Vec<Requested> = Vec::new();
    let mut actions = Vec::new();
    let mut checks = Vec::new();
    let mut notes = Map::new();
    if let Some(width) = edit.width {
        if !(kind.min_width()..=kind.max_width()).contains(&width) {
            return Err(refused(
                "valor_invalido",
                format!(
                    "A largura de {found} deve ficar entre {} e {} m; recebido {width}.",
                    kind.min_width(),
                    kind.max_width()
                )
                .replace('.', ","),
                "operacao.largura_m",
                json!({
                    "unidade": "m",
                    "faixa": { "min": kind.min_width(), "max": kind.max_width() },
                    "recebido": width,
                }),
            ));
        }
        requested.push(("largura_m", Some("m"), PropertyValue::Number(width)));
        let anchor = edit.width_anchor.as_deref().unwrap_or("centro");
        if anchor == "centro" {
            actions.push(Action::OpeningWidth(width));
        } else {
            let (frame, offset) = opening_frame(project, id).ok_or_else(|| {
                refused(
                    "alvo_nao_encontrado",
                    "Parede da abertura não encontrada.",
                    "alvo",
                    json!({}),
                )
            })?;
            let end_fixed = match anchor {
                "batente_inicio" => false,
                "batente_fim" => true,
                side => end_jamb_is(project, id, side, "operacao.ancora_largura")?,
            };
            let spec = PlaceSpec {
                reference: if end_fixed {
                    PlaceReference::WallEnd
                } else {
                    PlaceReference::WallStart
                },
                centre: false,
                face: false,
            };
            let kept = spec.distance(frame, offset);
            let new_frame = Frame { width, ..frame };
            let new_offset = spec.offset(new_frame, kept);
            let limits = project
                .opening_placement_limits(id, opening.wall_id, width)
                .map_err(|message| {
                    refused("recusado_pelo_modelo", message, "operacao", json!({}))
                })?;
            if !limits.allows(new_offset) {
                let interference = limits.interference_at(new_offset);
                return Err(refused(
                    "posicao_inviavel",
                    format!(
                        "Com o batente {} fixo, a largura de {} m não cabe: a abertura encontraria {}.",
                        if end_fixed { "do fim" } else { "do início" },
                        round(width),
                        match interference {
                            Some(Interference::Opening(other)) => format!("a abertura {other}"),
                            _ => "o fim da parede".to_owned(),
                        }
                    )
                    .replace('.', ","),
                    "operacao.largura_m",
                    json!({
                        "interferencia": interference.map(|i| interference_json(project, i)),
                        "batente_fixo": if end_fixed { "fim" } else { "inicio" },
                        "largura_maxima_m": max_width_kept(project, id, opening.wall_id, spec, frame, kept, kind),
                    }),
                ));
            }
            actions.push(Action::OpeningPlace {
                wall: opening.wall_id,
                width,
                offset: new_offset,
            });
            checks.push(Check::Placement {
                spec,
                requested: kept,
            });
            notes.insert(
                "ancora_largura".to_owned(),
                json!({ "batente_fixo": if end_fixed { "batente_fim" } else { "batente_inicio" }, "pedido": anchor }),
            );
        }
    }
    if edit.height.is_some() || edit.sill.is_some() {
        if let Some(height) = edit.height {
            requested.push(("altura_m", Some("m"), PropertyValue::Number(height)));
        }
        if let Some(sill) = edit.sill {
            requested.push(("peitoril_m", Some("m"), PropertyValue::Number(sill)));
        }
        actions.push(Action::OpeningHeights {
            height: edit.height,
            sill: edit.sill,
        });
    }
    if let Some(door) = edit.door_type {
        requested.push((
            "tipo_porta",
            None,
            PropertyValue::Text(door.key().to_owned()),
        ));
        actions.push(Action::DoorType(door));
    }
    if let Some(window_type) = edit.window_type {
        requested.push((
            "tipo_janela",
            None,
            PropertyValue::Text(window_type.key().to_owned()),
        ));
        actions.push(Action::WindowType(window_type));
    }
    if let Some(open) = edit.open_graphic {
        requested.push(("grafica_aberta", None, PropertyValue::Flag(open)));
        actions.push(Action::OpenGraphic(open));
    }
    let mut flip_side = None;
    if let Some(wanted) = &edit.swings_into {
        let (left, right) = rooms_beside(project, id);
        let matches = |room: Option<u64>| {
            if fold(wanted) == "exterior" || fold(wanted) == "fora" {
                room.is_none()
            } else {
                room.and_then(|r| project.rooms.iter().find(|x| x.id == r))
                    .is_some_and(|room| fold(room.display_name()).contains(&fold(wanted)))
            }
        };
        let flip = match (matches(left), matches(right)) {
            (true, false) => false,
            (false, true) => true,
            (true, true) => {
                return Err(refused(
                    "valor_invalido",
                    format!(
                        "Os dois lados da parede correspondem a \"{wanted}\"; use o nome completo."
                    ),
                    "operacao.abre_para",
                    json!({ "lados": [room_label(project, left), room_label(project, right)] }),
                ));
            }
            (false, false) => {
                return Err(refused(
                    "valor_invalido",
                    format!("Nenhum lado da parede desta porta é \"{wanted}\"."),
                    "operacao.abre_para",
                    json!({ "aceitos": [room_label(project, left), room_label(project, right)] }),
                ));
            }
        };
        let label = room_label(project, if flip { right } else { left });
        requested.push(("abre_para", None, PropertyValue::Text(label.clone())));
        notes.insert(
            "abre_para".to_owned(),
            json!({
                "comodo": label,
                "outro_lado": room_label(project, if flip { left } else { right }),
            }),
        );
        flip_side = Some(flip);
    }
    let mut flip_hinge = None;
    if let Some(hinge) = &edit.hinge {
        let at_end = match hinge.as_str() {
            "inicio_parede" => false,
            "fim_parede" => true,
            side => end_jamb_is(project, id, side, "operacao.dobradica")?,
        };
        requested.push(("dobradica_no_fim", None, PropertyValue::Flag(at_end)));
        notes.insert(
            "dobradica".to_owned(),
            json!({ "batente": if at_end { "fim_parede" } else { "inicio_parede" }, "pedido": hinge }),
        );
        flip_hinge = Some(at_end);
    }
    if flip_side.is_some() || flip_hinge.is_some() {
        actions.push(Action::Orientation {
            flip_side,
            flip_hinge,
        });
    }
    let element_requested = adjustments(project, element, &requested);
    let checks_hold = checks
        .iter()
        .all(|check: &Check| !check.evaluate(project, element).differs);
    Ok(Resolved {
        in_effect: element_requested.is_empty() && checks_hold,
        actions,
        requested,
        checks,
        notes,
    })
}

/// The widest opening that keeps the measured jamb where it is, within the
/// kind's widths, in centimetre steps.
fn max_width_kept(
    project: &Project,
    id: u64,
    wall: u64,
    spec: PlaceSpec,
    frame: Frame,
    kept: f64,
    kind: OpeningKind,
) -> Option<f64> {
    let steps = ((kind.max_width() - kind.min_width()) / 0.01).round() as i64;
    (0..=steps).rev().find_map(|step| {
        let width = kind.min_width() + step as f64 * 0.01;
        let offset = spec.offset(Frame { width, ..frame }, kept);
        project
            .opening_placement_limits(id, wall, width)
            .ok()
            .filter(|limits| limits.allows(offset))
            .map(|_| round(width))
    })
}

fn resolve_place(project: &Project, id: u64, edit: &PlaceEdit) -> Result<Resolved, EditError> {
    let opening = project
        .openings
        .iter()
        .find(|opening| opening.id == id)
        .ok_or_else(|| {
            refused(
                "alvo_nao_encontrado",
                "Abertura não encontrada.",
                "alvo",
                json!({}),
            )
        })?;
    let kind = opening.kind;
    let wall_id = match element_ref(
        project,
        edit.wall_guid.as_deref(),
        edit.wall_id,
        "operacao.parede_guid",
    )? {
        Some(wall) => {
            if !project.walls.iter().any(|w| w.id == wall) {
                return Err(refused(
                    "alvo_nao_encontrado",
                    format!("O elemento {wall} não é uma parede do pavimento ativo."),
                    "operacao.parede_guid",
                    json!({}),
                ));
            }
            wall
        }
        None => opening.wall_id,
    };
    let moving_wall = wall_id != opening.wall_id;
    let width = edit.width.unwrap_or_else(|| opening.width());
    if !(kind.min_width()..=kind.max_width()).contains(&width) {
        return Err(refused(
            "valor_invalido",
            format!(
                "A largura deve ficar entre {} e {} m.",
                kind.min_width(),
                kind.max_width()
            )
            .replace('.', ","),
            "operacao.largura_m",
            json!({ "unidade": "m", "faixa": { "min": kind.min_width(), "max": kind.max_width() } }),
        ));
    }
    let limits = project
        .opening_placement_limits(id, wall_id, width)
        .map_err(|message| refused("recusado_pelo_modelo", message, "operacao", json!({})))?;
    let frame = Frame {
        length: limits.wall_length,
        width,
        start_margin: limits.start_margin,
        end_margin: limits.end_margin,
    };
    let current = project.opening_start_offset(id).unwrap_or_default();
    let face = edit.measure.as_deref() == Some("face_interna");
    let centre = edit.point.as_deref() == Some("centro");
    let mut notes = Map::new();
    let reference = match edit.reference.as_str() {
        "inicio_parede" => PlaceReference::WallStart,
        "fim_parede" => PlaceReference::WallEnd,
        "posicao_atual" => {
            if moving_wall {
                return Err(refused(
                    "combinacao_incompativel",
                    "Para outra parede, meça a partir de inicio_parede, fim_parede ou de uma abertura dela.",
                    "operacao.referencia",
                    json!({ "aceitos": ["inicio_parede", "fim_parede", "abertura"] }),
                ));
            }
            let towards_end = match (&edit.direction, &edit.towards_room) {
                (Some(direction), None) => direction == "fim_parede",
                (None, Some(room)) => {
                    let rooms = rooms_named(project, room);
                    let [room_ref] = rooms.as_slice() else {
                        return Err(refused(
                            if rooms.is_empty() {
                                "alvo_nao_encontrado"
                            } else {
                                "alvo_ambiguo"
                            },
                            format!(
                                "'em_direcao_a': {} cômodo(s) chamados \"{room}\" no pavimento ativo.",
                                rooms.len()
                            ),
                            "operacao.em_direcao_a",
                            json!({ "candidatos": room_names(&rooms) }),
                        ));
                    };
                    let wall = project
                        .walls
                        .iter()
                        .find(|w| w.id == wall_id)
                        .ok_or_else(|| {
                            refused(
                                "alvo_nao_encontrado",
                                "Parede não encontrada.",
                                "alvo",
                                json!({}),
                            )
                        })?;
                    let target = project.room_centroid(room_ref).ok_or_else(|| {
                        refused(
                            "valor_invalido",
                            "O cômodo não tem centro.",
                            "operacao.em_direcao_a",
                            json!({}),
                        )
                    })?;
                    let (_, t) = crate::domain::geometry::nearest_point_on_segment(
                        target, wall.start, wall.end,
                    );
                    let along = t * frame.length - (current + opening.width() / 2.0);
                    if along.abs() < 0.05 {
                        return Err(refused(
                            "valor_invalido",
                            format!(
                                "\"{}\" fica de frente para a abertura: diga o sentido com 'sentido'.",
                                room_ref.display_name()
                            ),
                            "operacao.em_direcao_a",
                            json!({ "aceitos": ["inicio_parede", "fim_parede"] }),
                        ));
                    }
                    notes.insert(
                        "em_direcao_a".to_owned(),
                        json!({ "comodo": room_ref.display_name(), "sentido": if along > 0.0 { "fim_parede" } else { "inicio_parede" } }),
                    );
                    along > 0.0
                }
                (Some(_), Some(_)) => {
                    return Err(refused(
                        "combinacao_incompativel",
                        "Use 'sentido' ou 'em_direcao_a', não os dois.",
                        "operacao.em_direcao_a",
                        json!({}),
                    ));
                }
                (None, None) => {
                    return Err(refused(
                        "campo_obrigatorio",
                        "Com referencia 'posicao_atual', diga o sentido: 'sentido' (inicio_parede ou fim_parede) ou 'em_direcao_a' (um cômodo).",
                        "operacao.sentido",
                        json!({ "aceitos": ["inicio_parede", "fim_parede"] }),
                    ));
                }
            };
            PlaceReference::Current {
                towards_end,
                from: current,
            }
        }
        _ => {
            let other = element_ref(
                project,
                edit.reference_guid.as_deref(),
                edit.reference_id,
                "operacao.referencia_guid",
            )?
            .ok_or_else(|| {
                refused(
                    "campo_obrigatorio",
                    "Com referencia 'abertura', informe 'referencia_guid' da outra abertura.",
                    "operacao.referencia_guid",
                    json!({}),
                )
            })?;
            let reference = project
                .openings
                .iter()
                .find(|o| o.id == other && o.wall_id == wall_id && o.id != id)
                .ok_or_else(|| {
                    refused(
                        "valor_invalido",
                        "A abertura de referência precisa estar na mesma parede.",
                        "operacao.referencia_guid",
                        json!({}),
                    )
                })?;
            let start = reference.t * frame.length - reference.width() / 2.0;
            let end = start + reference.width();
            let after = match &edit.direction {
                Some(direction) => direction == "fim_parede",
                None if !moving_wall => {
                    current + opening.width() / 2.0 > reference.t * frame.length
                }
                None => {
                    return Err(refused(
                        "campo_obrigatorio",
                        "Diga de que lado da abertura de referência: 'sentido' inicio_parede ou fim_parede.",
                        "operacao.sentido",
                        json!({ "aceitos": ["inicio_parede", "fim_parede"] }),
                    ));
                }
            };
            notes.insert(
                "referencia_abertura".to_owned(),
                element_json(project, Element::Opening(other)),
            );
            PlaceReference::Opening {
                id: other,
                after,
                start,
                end,
            }
        }
    };
    if face
        && !matches!(
            reference,
            PlaceReference::WallStart | PlaceReference::WallEnd
        )
    {
        return Err(refused(
            "combinacao_incompativel",
            "'medida' face_interna vale só para inicio_parede ou fim_parede.",
            "operacao.medida",
            json!({ "aceitos": ["eixo"] }),
        ));
    }
    let spec = PlaceSpec {
        reference,
        centre,
        face,
    };
    let wanted = spec.offset(frame, edit.distance);
    let mut offset = wanted;
    let mut adjusted = false;
    if !limits.allows(wanted) {
        let interference = limits.interference_at(wanted);
        let nearest = limits.nearest(wanted);
        let details = json!({
            "unidade": "m",
            "solicitado": round(edit.distance),
            "distancia_viavel": nearest.map(|n| round(spec.distance(frame, n))),
            "faixa_valida_m": ranges_json(&spec, frame, &limits.free),
            "interferencia": interference.map(|i| interference_json(project, i)),
        });
        match nearest {
            Some(nearest) if edit.adjust => {
                offset = nearest;
                adjusted = true;
                notes.insert("ajuste".to_owned(), details);
            }
            _ => {
                return Err(refused(
                    "posicao_inviavel",
                    format!(
                        "A {} não cabe a {} m {}: {}.",
                        super::receipts::element_type(project, Element::Opening(id)),
                        round(edit.distance),
                        spec.reference_key(),
                        match (nearest, interference) {
                            (None, _) => "não há trecho livre nesta parede para essa largura".to_owned(),
                            (Some(n), Some(Interference::Opening(other))) => format!(
                                "encontra a abertura {other}; a distância viável mais próxima é {} m",
                                round(spec.distance(frame, n))
                            ),
                            (Some(n), _) => format!(
                                "passa da extremidade da parede; a distância viável mais próxima é {} m",
                                round(spec.distance(frame, n))
                            ),
                        }
                    )
                    .replace('.', ","),
                    "operacao.distancia_m",
                    details,
                ));
            }
        }
    }
    let wall_json = element_json(project, Element::Wall(wall_id));
    notes.insert("parede".to_owned(), wall_json);
    notes.insert("referencia".to_owned(), json!(spec.reference_key()));
    notes.insert("ponto".to_owned(), json!(spec.point_key()));
    notes.insert("medida".to_owned(), json!(spec.measure_key()));
    if let PlaceReference::Current { towards_end, .. } = reference {
        notes.insert(
            "sentido".to_owned(),
            json!(if towards_end {
                "fim_parede"
            } else {
                "inicio_parede"
            }),
        );
    }
    notes.insert(
        "faixa_valida_m".to_owned(),
        ranges_json(&spec, frame, &limits.free),
    );
    if moving_wall {
        notes.insert(
            "troca_de_parede".to_owned(),
            json!({
                "de": element_json(project, Element::Wall(opening.wall_id)),
                "para": element_json(project, Element::Wall(wall_id)),
                // Associative dimensions follow the opening to its new wall.
                "cotas_associadas": project.dimensions_of(&[Element::Opening(id)]).len(),
            }),
        );
    }
    let mut requested: Vec<Requested> = Vec::new();
    if edit.width.is_some() {
        requested.push(("largura_m", Some("m"), PropertyValue::Number(width)));
    }
    let in_effect =
        !moving_wall && (offset - current).abs() < SAME && (width - opening.width()).abs() < SAME;
    notes.insert("ajustado".to_owned(), json!(adjusted));
    Ok(Resolved {
        actions: vec![Action::OpeningPlace {
            wall: wall_id,
            width,
            offset,
        }],
        requested,
        checks: vec![Check::Placement {
            spec,
            requested: edit.distance,
        }],
        notes,
        in_effect,
    })
}

/// A room's sides, as the assistant reads them.
pub(super) fn faces_json(project: &Project, id: u64) -> Value {
    let Ok(faces) = project.room_faces(id) else {
        return Value::Null;
    };
    let mut sides = Map::new();
    for face in &faces.faces {
        // Model Y is down: the assistant's Y is its opposite.
        let (axis, inner) = if face.side.bounds_width() {
            (face.axis, face.inner)
        } else {
            (-face.axis, -face.inner)
        };
        sides.insert(
            face.side.key().to_owned(),
            json!({
                "paredes": face
                    .walls
                    .iter()
                    .map(|w| element_json(project, Element::Wall(*w)))
                    .collect::<Vec<_>>(),
                "coordenada": if face.side.bounds_width() { "x" } else { "y" },
                "eixo_m": round(axis + 0.0),
                "face_interna_m": round(inner + 0.0),
                "espessura_m": round(face.thickness),
                "vizinhos": face
                    .neighbours
                    .iter()
                    .filter_map(|r| project.rooms.iter().find(|room| room.id == *r))
                    .map(|room| json!({
                        "guid": project.guid_of(room.id).map(|g| g.to_uuid_string()),
                        "id": room.id,
                        "nome": room.display_name(),
                    }))
                    .collect::<Vec<_>>(),
            }),
        );
    }
    json!({
        "faces": sides,
        "largura_eixo_m": round(faces.width_axis),
        "largura_interna_m": round(faces.width_clear),
        "profundidade_eixo_m": round(faces.depth_axis),
        "profundidade_interna_m": round(faces.depth_clear),
    })
}

fn resolve_room_face(
    project: &Project,
    id: u64,
    edit: &RoomFaceEdit,
    operation: &Operation,
) -> Result<Resolved, EditError> {
    let faces = project
        .room_faces(id)
        .map_err(|message| refused("recusado_pelo_modelo", message, "alvo", json!({})))?;
    let parse_side = |raw: &Option<String>| raw.as_deref().and_then(RoomSide::from_key);
    let mut side = parse_side(&edit.side);
    if let Some(fixed) = parse_side(&edit.fixed_side) {
        match side {
            Some(side) if side != fixed.opposite() => {
                return Err(refused(
                    "combinacao_incompativel",
                    "'lado' e 'lado_fixo' devem ser opostos.",
                    "operacao.lado_fixo",
                    json!({ "lado": side.key(), "lado_fixo": fixed.key() }),
                ));
            }
            _ => side = Some(fixed.opposite()),
        }
    }
    if let Some(name) = &edit.neighbour {
        let wanted = fold(name);
        let sides: Vec<RoomSide> = faces
            .faces
            .iter()
            .filter(|face| {
                face.neighbours.iter().any(|r| {
                    project
                        .rooms
                        .iter()
                        .find(|room| room.id == *r)
                        .is_some_and(|room| fold(room.display_name()).contains(&wanted))
                })
            })
            .map(|face| face.side)
            .collect();
        let across: Value = faces
            .faces
            .iter()
            .map(|face| {
                (
                    face.side.key().to_owned(),
                    json!(
                        face.neighbours
                            .iter()
                            .filter_map(|r| project.rooms.iter().find(|room| room.id == *r))
                            .map(|room| room.display_name())
                            .collect::<Vec<_>>()
                    ),
                )
            })
            .collect::<Map<_, _>>()
            .into();
        let found = match sides.as_slice() {
            [one] => *one,
            [] => {
                return Err(refused(
                    "valor_invalido",
                    format!("Nenhum lado do cômodo encosta em \"{name}\"."),
                    "operacao.vizinho",
                    json!({ "vizinhos_por_lado": across }),
                ));
            }
            _ => {
                return Err(refused(
                    "alvo_ambiguo",
                    format!("\"{name}\" encosta em mais de um lado do cômodo; diga o 'lado'."),
                    "operacao.vizinho",
                    json!({ "vizinhos_por_lado": across }),
                ));
            }
        };
        if side.is_some_and(|s| s != found) {
            return Err(refused(
                "combinacao_incompativel",
                format!(
                    "\"{name}\" fica no lado {}, não no lado pedido.",
                    found.key()
                ),
                "operacao.vizinho",
                json!({ "lado_do_vizinho": found.key() }),
            ));
        }
        side = Some(found);
    }
    if let Some(wall) = element_ref(
        project,
        edit.wall_guid.as_deref(),
        edit.wall_id,
        "operacao.parede_guid",
    )? {
        let found = faces
            .faces
            .iter()
            .find(|face| face.walls.contains(&wall))
            .map(|face| face.side)
            .ok_or_else(|| {
                refused(
                    "valor_invalido",
                    "Essa parede não é um lado do cômodo.",
                    "operacao.parede_guid",
                    json!({}),
                )
            })?;
        if side.is_some_and(|s| s != found) {
            return Err(refused(
                "combinacao_incompativel",
                format!("A parede fica no lado {}, não no lado pedido.", found.key()),
                "operacao.parede_guid",
                json!({ "lado_da_parede": found.key() }),
            ));
        }
        side = Some(found);
    }
    let distance_for = |side: RoomSide| -> f64 {
        match (edit.change, edit.dimension) {
            (Some(change), _) => change,
            (None, Some(target)) => {
                target - faces.dimension(side.bounds_width(), edit.clear.unwrap_or(true))
            }
            _ => 0.0,
        }
    };
    let side = match side {
        Some(side) => side,
        None => {
            let candidates: Vec<RoomSide> = RoomSide::ALL
                .into_iter()
                .filter(|s| match edit.axis.as_deref() {
                    Some("largura") => s.bounds_width(),
                    Some("profundidade") => !s.bounds_width(),
                    _ => true,
                })
                .collect();
            if edit.dimension.is_some() && edit.axis.is_none() {
                return Err(refused(
                    "campo_obrigatorio",
                    "Com 'dimensao_m' e sem 'lado', diga o 'eixo': largura ou profundidade.",
                    "operacao.eixo",
                    json!({ "aceitos": ["largura", "profundidade"] }),
                ));
            }
            let alternatives: Vec<(RoomSide, Result<Value, String>)> = candidates
                .iter()
                .map(|&candidate| {
                    (
                        candidate,
                        alternative(project, id, candidate, distance_for(candidate), operation),
                    )
                })
                .collect();
            let feasible: Vec<RoomSide> = alternatives
                .iter()
                .filter(|(_, result)| result.is_ok())
                .map(|(side, _)| *side)
                .collect();
            let listed: Vec<Value> = alternatives
                .iter()
                .map(|(side, result)| match result {
                    Ok(value) => value.clone(),
                    Err(reason) => json!({ "lado": side.key(), "viavel": false, "motivo": reason }),
                })
                .collect();
            match feasible.as_slice() {
                [one] => *one,
                [] => {
                    return Err(refused(
                        "sem_lado_viavel",
                        "O cômodo não pode mudar por nenhum dos lados possíveis.",
                        "operacao.lado",
                        json!({ "alternativas": listed }),
                    ));
                }
                _ => {
                    return Err(refused(
                        "escolha_necessaria",
                        format!(
                            "O cômodo pode mudar por {} lados: escolha um ('lado', 'lado_fixo', 'vizinho' ou 'parede_guid'). Veja as alternativas.",
                            feasible.len()
                        ),
                        "operacao.lado",
                        json!({ "alternativas": listed }),
                    ));
                }
            }
        }
    };
    let distance = distance_for(side);
    let width = side.bounds_width();
    let clear = edit.clear.unwrap_or(true);
    let requested_dimension = match edit.dimension {
        Some(target) => target,
        None => faces.dimension(width, clear) + distance,
    };
    let mut checks = vec![Check::RoomDimension {
        width,
        clear,
        requested: requested_dimension,
    }];
    for keep in &edit.preserve {
        let rooms = rooms_named(project, &keep.room);
        let [room] = rooms.as_slice() else {
            return Err(refused(
                if rooms.is_empty() {
                    "alvo_nao_encontrado"
                } else {
                    "alvo_ambiguo"
                },
                format!(
                    "'preservar': {} cômodo(s) chamados \"{}\" no pavimento ativo.",
                    rooms.len(),
                    keep.room
                ),
                "operacao.preservar",
                json!({ "candidatos": room_names(&rooms) }),
            ));
        };
        checks.push(Check::Preserve {
            room: room.id,
            width,
            clear: keep.clear,
            min: keep.min,
            min_area: keep.min_area,
        });
    }
    let face = faces.face(side);
    let mut notes = Map::new();
    notes.insert("lado".to_owned(), json!(side.key()));
    notes.insert("lado_fixo".to_owned(), json!(side.opposite().key()));
    notes.insert(
        "eixo".to_owned(),
        json!(if width { "largura" } else { "profundidade" }),
    );
    notes.insert("variacao_m".to_owned(), json!(round(distance)));
    notes.insert(
        "paredes_movidas".to_owned(),
        json!(
            face.walls
                .iter()
                .map(|w| element_json(project, Element::Wall(*w)))
                .collect::<Vec<_>>()
        ),
    );
    notes.insert("medidas_antes".to_owned(), faces_json(project, id));
    Ok(Resolved {
        actions: vec![Action::RoomFace { side, distance }],
        requested: Vec::new(),
        checks,
        notes,
        in_effect: distance.abs() < 1e-4,
    })
}

/// What moving `side` by `distance` would do, simulated on a copy: the
/// room's new dimensions, the rooms that change area and how many walls
/// and openings move.
fn alternative(
    project: &Project,
    id: u64,
    side: RoomSide,
    distance: f64,
    operation: &Operation,
) -> Result<Value, String> {
    let mut copy = project.clone();
    copy.move_room_face(id, side, distance)?;
    let faces = copy.room_faces(id)?;
    let changes = copy.changes_since(project);
    let diff = copy.property_changes_since(project, &changes.changed);
    let rooms: Vec<Value> = diff
        .changes
        .iter()
        .filter(|change| change.property == "area_m2" && change.element != Element::Room(id))
        .map(|change| {
            let mut value = super::receipts::property_change_json(&copy, change);
            if let (Value::Object(map), Some(room)) = (
                &mut value,
                copy.rooms.iter().find(|r| r.id == change.element.id()),
            ) {
                map.insert("nome".to_owned(), json!(room.display_name()));
            }
            value
        })
        .collect();
    let walls = changes
        .changed
        .iter()
        .filter(|e| matches!(e, Element::Wall(_)))
        .count();
    let openings = changes
        .changed
        .iter()
        .filter(|e| matches!(e, Element::Opening(_)))
        .count();
    let mut resend = operation.to_json();
    if let Value::Object(map) = &mut resend {
        map.insert("lado".to_owned(), json!(side.key()));
    }
    Ok(json!({
        "lado": side.key(),
        "viavel": true,
        "variacao_m": round(distance),
        "largura_eixo_m": round(faces.width_axis),
        "largura_interna_m": round(faces.width_clear),
        "profundidade_eixo_m": round(faces.depth_axis),
        "profundidade_interna_m": round(faces.depth_clear),
        "comodos_afetados": rooms,
        "paredes_alteradas": walls,
        "aberturas_alteradas": openings,
        "operacao": resend,
    }))
}
