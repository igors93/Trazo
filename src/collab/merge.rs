//! Element-level merging for LAN collaboration (review 5.1). A project is
//! seen as its plan elements, each keyed by its collection and GUID, plus
//! the rest of its fields; two such views give a [`ProjectDelta`], which
//! another peer applies to its own project without touching what that peer
//! changed elsewhere. Both sides look at the project with every floor
//! stored alike, so the floor each person has open does not matter.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::domain::model::Project;

/// The plan collections, by their name in a floor's stored data, and where
/// each lives on a project without floors.
const COLLECTIONS: [(&str, &[&str]); 20] = [
    ("walls", &["walls"]),
    ("rooms", &["rooms"]),
    ("openings", &["openings"]),
    ("fixtures", &["fixtures"]),
    ("drawings", &["drawings"]),
    ("dimensions", &["dimensions"]),
    ("notes", &["notes"]),
    ("markups", &["markups"]),
    ("circulations", &["circulations"]),
    ("conduits", &["conduits"]),
    ("runs", &["runs"]),
    ("beams", &["structure", "beams"]),
    ("balance_beams", &["structure", "balance_beams"]),
    ("wall_foundations", &["structure", "wall_foundations"]),
    ("roofs", &["structure", "roofs"]),
    ("slabs", &["structure", "slabs"]),
    ("room_separators", &["room_separators"]),
    ("family_instances", &["family_instances"]),
    ("steel_members", &["structure", "steel_members"]),
    ("slab_framing", &["structure", "slab_framing"]),
];

/// Collections stored as a map from element id to value instead of a list.
fn is_map(collection: &str) -> bool {
    matches!(collection, "steel_members" | "slab_framing")
}

/// An empty `collection`: a list, or a map for the map collections.
fn empty_container(collection: &str) -> Value {
    if is_map(collection) {
        Value::Object(Map::new())
    } else {
        Value::Array(Vec::new())
    }
}

fn top_level_path(collection: &str) -> Option<&'static [&'static str]> {
    COLLECTIONS
        .iter()
        .find(|(name, _)| *name == collection)
        .map(|(_, path)| *path)
}

/// Fields that differ between peers without being a change: each peer's
/// id counter (it has a range of its own), the floor it has open, and the
/// live ceiling height, which only mirrors the open floor's.
fn ignored(path: &[String], has_floors: bool) -> bool {
    match path {
        [field] => field == "next_id" || (has_floors && field == "wall_height"),
        [group, field] => group == "floors" && field == "active_floor_id",
        _ => false,
    }
}

/// One plan element where it lives.
#[derive(Clone, Debug, PartialEq)]
struct Placed {
    floor: Option<u64>,
    collection: String,
    id: u64,
    value: Value,
    order: u64,
}

/// A project seen as its plan elements and the rest of its fields.
pub struct Snapshot {
    elements: BTreeMap<String, Placed>,
    rest: Value,
}

/// An element put where it lives, inserted or replaced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ElementPut {
    /// `collection/GUID`, or `collection/id:N` for an element without one.
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<u64>,
    pub collection: String,
    pub id: u64,
    pub value: Value,
}

/// A field set by its path of object keys, or removed without a value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldPut {
    pub path: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

/// What one edit changed, element by element and field by field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectDelta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upserts: Vec<ElementPut>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removals: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldPut>,
}

impl ProjectDelta {
    pub fn is_empty(&self) -> bool {
        self.upserts.is_empty() && self.removals.is_empty() && self.fields.is_empty()
    }

    /// The keys of the elements the edit touched.
    pub fn element_keys(&self) -> impl Iterator<Item = &str> {
        self.upserts
            .iter()
            .map(|put| put.key.as_str())
            .chain(self.removals.iter().map(String::as_str))
    }
}

/// The GUID in an element key, when the element has one.
pub fn key_guid(key: &str) -> Option<&str> {
    let (_, identity) = key.split_once('/')?;
    (!identity.starts_with("id:")).then_some(identity)
}

/// `project` with every floor stored alike, as peers compare it.
pub fn canonical(project: &Project) -> Project {
    let mut canonical = project.clone();
    canonical.ensure_all_guids();
    canonical.store_active_floor();
    canonical
}

pub fn snapshot(project: &Project) -> Result<Snapshot, String> {
    let mut rest = serde_json::to_value(canonical(project))
        .map_err(|e| format!("Falha ao ler o projeto para a sessão LAN: {e}"))?;
    let guids: BTreeMap<u64, String> = rest
        .pointer("/guids/elements")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(id, guid)| Some((id.parse().ok()?, guid.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let mut elements = BTreeMap::new();
    // A project without floors keeps its plan at the top.
    for (collection, path) in COLLECTIONS {
        if let Some(taken) = take_at(&mut rest, path) {
            collect(&mut elements, &guids, None, collection, taken);
        }
    }
    if let Some(levels) = rest
        .pointer_mut("/floors/levels")
        .and_then(Value::as_array_mut)
    {
        for level in levels {
            let floor = level.get("id").and_then(Value::as_u64);
            let Some(data) = level.get_mut("data").and_then(Value::as_object_mut) else {
                continue;
            };
            for (collection, _) in COLLECTIONS {
                if let Some(taken) = data.remove(collection) {
                    collect(&mut elements, &guids, floor, collection, taken);
                }
            }
        }
    }
    Ok(Snapshot { elements, rest })
}

fn take_at(value: &mut Value, path: &[&str]) -> Option<Value> {
    let (last, parents) = path.split_last()?;
    let mut node = value;
    for key in parents {
        node = node.get_mut(*key)?;
    }
    node.as_object_mut()?.remove(*last)
}

fn collect(
    elements: &mut BTreeMap<String, Placed>,
    guids: &BTreeMap<u64, String>,
    floor: Option<u64>,
    collection: &str,
    taken: Value,
) {
    let items: Vec<(u64, Value)> = match taken {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| Some((item.get("id")?.as_u64()?, item)))
            .collect(),
        Value::Object(map) => map
            .into_iter()
            .filter_map(|(id, value)| Some((id.parse().ok()?, value)))
            .collect(),
        _ => Vec::new(),
    };
    for (order, (id, value)) in items.into_iter().enumerate() {
        let identity = guids
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("id:{id}"));
        elements.insert(
            format!("{collection}/{identity}"),
            Placed {
                floor,
                collection: collection.to_owned(),
                id,
                value,
                order: order as u64,
            },
        );
    }
}

fn has_floors(rest: &Value) -> bool {
    rest.pointer("/floors/levels")
        .and_then(Value::as_array)
        .is_some_and(|levels| !levels.is_empty())
}

/// What turned `before` into `after`.
pub fn delta(before: &Snapshot, after: &Snapshot) -> ProjectDelta {
    let mut out = ProjectDelta::default();
    for (key, placed) in &after.elements {
        let unchanged = before
            .elements
            .get(key)
            .is_some_and(|old| old.floor == placed.floor && old.value == placed.value);
        if !unchanged {
            out.upserts.push(ElementPut {
                key: key.clone(),
                floor: placed.floor,
                collection: placed.collection.clone(),
                id: placed.id,
                value: placed.value.clone(),
            });
        }
    }
    for key in before.elements.keys() {
        if !after.elements.contains_key(key) {
            out.removals.push(key.clone());
        }
    }
    let floors = has_floors(&before.rest) || has_floors(&after.rest);
    diff(
        &before.rest,
        &after.rest,
        &mut Vec::new(),
        floors,
        &mut out.fields,
    );
    out
}

/// What an edit from `before` to `after` changed.
pub fn delta_between(before: &Project, after: &Project) -> Result<ProjectDelta, String> {
    Ok(delta(&snapshot(before)?, &snapshot(after)?))
}

fn diff(a: &Value, b: &Value, path: &mut Vec<String>, floors: bool, out: &mut Vec<FieldPut>) {
    if ignored(path, floors) {
        return;
    }
    match (a, b) {
        (Value::Object(before), Value::Object(after)) => {
            for (key, value) in after {
                path.push(key.clone());
                match before.get(key) {
                    Some(old) => diff(old, value, path, floors, out),
                    None if !ignored(path, floors) => out.push(FieldPut {
                        path: path.clone(),
                        value: Some(value.clone()),
                    }),
                    None => {}
                }
                path.pop();
            }
            for key in before.keys() {
                if !after.contains_key(key) {
                    path.push(key.clone());
                    if !ignored(path, floors) {
                        out.push(FieldPut {
                            path: path.clone(),
                            value: None,
                        });
                    }
                    path.pop();
                }
            }
        }
        _ if a != b => out.push(FieldPut {
            path: path.clone(),
            value: Some(b.clone()),
        }),
        _ => {}
    }
}

/// Refuses a field put that would place plan elements outside their
/// collections, and strips elements a floor list carries: a peer changes
/// elements only through element puts.
fn checked_field(put: &FieldPut) -> Result<FieldPut, String> {
    let path: Vec<&str> = put.path.iter().map(String::as_str).collect();
    if COLLECTIONS
        .iter()
        .any(|(_, collection)| path.starts_with(collection) || collection.starts_with(&path))
        && !matches!(path.as_slice(), ["structure"])
    {
        return Err(format!(
            "Alteração recebida inválida: o campo {} guarda elementos.",
            put.path.join(".")
        ));
    }
    let mut value = put.value.clone();
    let levels = match (path.as_slice(), value.as_mut()) {
        (["floors"], Some(floors)) => floors.get_mut("levels"),
        (["floors", "levels"], Some(levels)) => Some(levels),
        _ => None,
    };
    if let Some(levels) = levels.and_then(Value::as_array_mut) {
        for level in levels {
            if let Some(data) = level.get_mut("data").and_then(Value::as_object_mut) {
                for (collection, _) in COLLECTIONS {
                    data.remove(collection);
                }
            }
        }
    }
    if let (["structure"], Some(structure)) = (path.as_slice(), value.as_mut())
        && let Some(map) = structure.as_object_mut()
    {
        for (collection, path) in COLLECTIONS {
            if path.first() == Some(&"structure") {
                map.remove(collection);
            }
        }
    }
    Ok(FieldPut {
        path: put.path.clone(),
        value,
    })
}

fn set_at(rest: &mut Value, path: &[String], value: Option<Value>) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut node = rest;
    for key in parents {
        let Some(map) = node.as_object_mut() else {
            return;
        };
        node = map
            .entry(key.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    let Some(map) = node.as_object_mut() else {
        return;
    };
    match value {
        Some(value) => {
            map.insert(last.clone(), value);
        }
        None => {
            map.remove(last);
        }
    }
}

/// The list (or map) holding `collection` on `floor`, made when missing;
/// `None` when the floor is gone.
fn container<'a>(
    rest: &'a mut Value,
    floor: Option<u64>,
    collection: &str,
) -> Option<&'a mut Value> {
    let empty = || empty_container(collection);
    match floor {
        None => {
            let (last, parents) = top_level_path(collection)?.split_last()?;
            let mut node = rest;
            for key in parents {
                node = node
                    .as_object_mut()?
                    .entry((*key).to_owned())
                    .or_insert_with(|| Value::Object(Map::new()));
            }
            Some(
                node.as_object_mut()?
                    .entry((*last).to_owned())
                    .or_insert_with(empty),
            )
        }
        Some(id) => {
            let level = rest
                .pointer_mut("/floors/levels")?
                .as_array_mut()?
                .iter_mut()
                .find(|level| level.get("id").and_then(Value::as_u64) == Some(id))?;
            let data = level
                .as_object_mut()?
                .entry("data")
                .or_insert_with(|| Value::Object(Map::new()));
            Some(
                data.as_object_mut()?
                    .entry(collection.to_owned())
                    .or_insert_with(empty),
            )
        }
    }
}

fn assemble(snapshot: Snapshot) -> Value {
    let Snapshot { elements, mut rest } = snapshot;
    let mut placed: Vec<Placed> = elements.into_values().collect();
    placed.sort_by_key(|item| item.order);
    for item in placed {
        let Some(holder) = container(&mut rest, item.floor, &item.collection) else {
            continue;
        };
        if let Some(map) = holder.as_object_mut() {
            map.insert(item.id.to_string(), item.value);
        } else if let Some(list) = holder.as_array_mut() {
            list.push(item.value);
        }
    }
    // A project must carry some lists even when they are empty (walls,
    // rooms, openings): put back, empty, every top-level collection the
    // snapshot took out and no element filled again.
    for (collection, path) in COLLECTIONS {
        let Some((last, parents)) = path.split_last() else {
            continue;
        };
        let mut node = Some(&mut rest);
        for key in parents {
            node = node.and_then(|node| node.get_mut(*key));
        }
        if let Some(map) = node.and_then(Value::as_object_mut) {
            map.entry((*last).to_owned())
                .or_insert_with(|| empty_container(collection));
        }
    }
    rest
}

/// `project` with `delta` applied: the elements it names replaced, added or
/// removed and the fields it names set, everything else as it was. The
/// receiver keeps the floor it has open and its own id counter.
pub fn apply(project: &Project, delta: &ProjectDelta) -> Result<Project, String> {
    if let Some(put) = delta
        .upserts
        .iter()
        .find(|put| top_level_path(&put.collection).is_none())
    {
        return Err(format!(
            "Alteração recebida inválida: coleção desconhecida {}.",
            put.collection
        ));
    }
    let open = project.floors.active_floor_id;
    let mut snapshot = snapshot(project)?;
    for put in &delta.fields {
        let put = checked_field(put)?;
        set_at(&mut snapshot.rest, &put.path, put.value);
    }
    for key in &delta.removals {
        snapshot.elements.remove(key);
    }
    let mut next_order = snapshot
        .elements
        .values()
        .map(|item| item.order + 1)
        .max()
        .unwrap_or(0);
    for put in &delta.upserts {
        let order = match snapshot.elements.get(&put.key) {
            Some(existing) => existing.order,
            None => {
                next_order += 1;
                next_order
            }
        };
        snapshot.elements.insert(
            put.key.clone(),
            Placed {
                floor: put.floor,
                collection: put.collection.clone(),
                id: put.id,
                value: put.value.clone(),
                order,
            },
        );
    }
    let mut merged: Project = serde_json::from_value(assemble(snapshot))
        .map_err(|e| format!("A alteração recebida não forma um projeto válido: {e}"))?;
    let reopen = open.or_else(|| merged.floors.levels.first().map(|level| level.id));
    if let Some(id) = reopen {
        merged.restore_active_floor(id);
    }
    Ok(merged)
}

/// A whole project as sent to a peer joining or catching up.
pub fn snapshot_text(project: &Project) -> Result<String, String> {
    serde_json::to_string(&canonical(project))
        .map_err(|e| format!("Falha ao enviar o projeto: {e}"))
}

/// A project received whole, opened on `open` (or its first floor) and
/// taking new ids from `id_base` on.
pub fn adopt(text: &str, open: Option<u64>, id_base: Option<u64>) -> Result<Project, String> {
    let mut project: Project = serde_json::from_str(text)
        .map_err(|e| format!("O projeto recebido do host é inválido: {e}"))?;
    let reopen = open
        .filter(|id| project.floors.levels.iter().any(|level| level.id == *id))
        .or(project.floors.active_floor_id)
        .or_else(|| project.floors.levels.first().map(|level| level.id));
    if let Some(id) = reopen {
        project.restore_active_floor(id);
    }
    if let Some(base) = id_base {
        project.reserve_ids_from(base);
    }
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    fn room_names(project: &Project) -> Vec<String> {
        let mut names: Vec<String> = project.rooms.iter().map(|r| r.name.clone()).collect();
        names.sort();
        names
    }

    #[test]
    fn concurrent_edits_of_different_elements_both_survive() {
        let mut base = Project::default();
        base.add_room(Point::new(0.0, 0.0), Point::new(3.0, 3.0), "Sala")
            .unwrap();
        base.ensure_all_guids();
        // Each peer works in an id range of its own.
        let mut host = base.clone();
        let mut peer = base.clone();
        peer.reserve_ids_from(1 << 40);

        let before_host = host.clone();
        host.add_room(Point::new(4.0, 0.0), Point::new(7.0, 3.0), "Cozinha")
            .unwrap();
        let host_delta = delta_between(&before_host, &host).unwrap();
        let before_peer = peer.clone();
        peer.add_room(Point::new(0.0, 4.0), Point::new(3.0, 7.0), "Quarto")
            .unwrap();
        let peer_delta = delta_between(&before_peer, &peer).unwrap();
        assert!(!host_delta.is_empty() && !peer_delta.is_empty());
        assert!(host_delta.fields.iter().all(|f| f.path != ["next_id"]));

        // Each applies the other's change on top of its own: nothing is
        // overwritten, as replacing the whole project used to do.
        let host_after = apply(&host, &peer_delta).unwrap();
        let peer_after = apply(&peer, &host_delta).unwrap();
        assert_eq!(room_names(&host_after), ["Cozinha", "Quarto", "Sala"]);
        assert_eq!(room_names(&peer_after), ["Cozinha", "Quarto", "Sala"]);
        assert_eq!(host_after.walls.len(), peer_after.walls.len());
        // Each keeps its own id counter.
        assert!(apply(&host, &peer_delta).is_ok());
        let mut fresh = host_after.clone();
        let next = fresh
            .add_room(Point::new(8.0, 0.0), Point::new(9.0, 1.0), "X")
            .unwrap();
        assert!(next < 1 << 40, "{next}");
    }

    #[test]
    fn removals_and_fields_travel_and_the_open_floor_does_not_matter() {
        let mut base = Project::default();
        base.add_room(Point::new(0.0, 0.0), Point::new(3.0, 3.0), "Sala")
            .unwrap();
        let ground = base.ensure_default_floor();
        let upper = base.add_floor("Superior", true, false);
        base.switch_floor(ground).unwrap();
        base.ensure_all_guids();
        // The host has the ground floor open, the peer the upper one.
        let host = base.clone();
        let mut peer = base.clone();
        peer.switch_floor(upper).unwrap();

        // The host removes the room and renames the project.
        let mut edited = host.clone();
        let room = edited.rooms[0].id;
        assert!(edited.delete_room(room));
        edited.name = "Casa da Ana".to_owned();
        let change = delta_between(&host, &edited).unwrap();
        assert!(change.removals.iter().any(|k| k.starts_with("rooms/")));

        let merged = apply(&peer, &change).unwrap();
        // The peer still has the upper floor open, and the ground floor it
        // stores lost the room.
        assert_eq!(merged.floors.active_floor_id, Some(upper));
        assert_eq!(merged.name, "Casa da Ana");
        let stored = merged
            .floors
            .levels
            .iter()
            .find(|l| l.id == ground)
            .unwrap();
        assert!(stored.data.rooms.is_empty());
        assert!(merged.rooms.is_empty(), "the upper floor had no rooms");
    }

    #[test]
    fn a_delta_cannot_slip_elements_in_through_a_field() {
        let project = Project::default();
        let forged = ProjectDelta {
            fields: vec![FieldPut {
                path: vec!["walls".to_owned()],
                value: Some(serde_json::json!([])),
            }],
            ..ProjectDelta::default()
        };
        assert!(apply(&project, &forged).is_err());
        let unknown = ProjectDelta {
            upserts: vec![ElementPut {
                key: "secrets/x".to_owned(),
                floor: None,
                collection: "secrets".to_owned(),
                id: 1,
                value: serde_json::json!({ "id": 1 }),
            }],
            ..ProjectDelta::default()
        };
        assert!(apply(&project, &unknown).is_err());
        assert_eq!(key_guid("walls/id:7"), None);
        assert_eq!(key_guid("walls/abc"), Some("abc"));
    }
}
