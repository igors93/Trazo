//! Structurally-shared, memory-bounded undo/redo history (T-04, #84).
//!
//! Instead of deep-cloning every flat vector and metadata blob on each edit,
//! every [`ProjectSnapshot`] stores primary plan collections in persistent
//! 1024-ID [`ChunkedStore`]s (`Arc<Vec<(u64, T)>>`) and secondary project
//! metadata in copy-on-write [`Shared`] handles, sharing unchanged chunks and
//! metadata across snapshots with O(1) `Arc` clones and per-element
//! [`RevisionSnapshot`] tracking.

use std::collections::BTreeSet;

use super::{
    circulation::CirculationElement,
    conduits::Conduit,
    dimensions::DimensionEntity,
    drawing::Drawing,
    fixtures::Fixture,
    markups::Markup,
    model::{Opening, Project, Room, Wall},
    notes::AnnotationNote,
    storage::{ChunkedStore, Shared, approximate_value_bytes},
};

/// Maximum number of undo steps retained.
const MAX_HISTORY_STEPS: usize = 100;
/// Soft incremental heap budget for retained undo snapshots (128 MiB).
const MAX_HISTORY_BYTES: usize = 128 << 20;

/// Undo memory budget in light mode, for modest computers (#164).
pub const LIGHT_HISTORY_BYTES: usize = 32 << 20;

/// The undo memory budget every history respects, lowered in light mode.
static HISTORY_BUDGET: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(MAX_HISTORY_BYTES);

/// Sets the undo memory budget for every history (light mode, #164).
pub fn set_history_budget(bytes: usize) {
    HISTORY_BUDGET.store(bytes.max(1), std::sync::atomic::Ordering::Relaxed);
}

fn history_budget() -> usize {
    HISTORY_BUDGET.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
struct ProjectMetadata {
    /// The project without its chunked collections.
    base: Project,
}

impl ProjectMetadata {
    fn from_project(project: &Project) -> Self {
        Self {
            base: project.history_metadata(),
        }
    }

    fn matches_project(&self, project: &Project) -> bool {
        self.base.same_history_metadata(project)
    }

    fn approx_bytes(&self) -> usize {
        // Count nested floor data, embedded images and resources without
        // allocating a second serialized copy of potentially large metadata.
        // The multiplier allows for container and allocation overhead.
        std::mem::size_of::<Self>().saturating_add(approximate_value_bytes(self))
    }
}

/// Structurally-shared snapshot of a [`Project`].
#[derive(Clone, Debug)]
pub struct ProjectSnapshot {
    walls: ChunkedStore<Wall>,
    rooms: ChunkedStore<Room>,
    openings: ChunkedStore<Opening>,
    fixtures: ChunkedStore<Fixture>,
    drawings: ChunkedStore<Drawing>,
    dimensions: ChunkedStore<DimensionEntity>,
    notes: ChunkedStore<AnnotationNote>,
    markups: ChunkedStore<Markup>,
    circulations: ChunkedStore<CirculationElement>,
    conduits: ChunkedStore<Conduit>,
    metadata: Shared<ProjectMetadata>,
    incremental_bytes: usize,
    label: String,
}

/// Automatically derives a concise human-readable action label describing what
/// changed between `before` and `after`.
pub fn describe_change(before: &Project, after: &Project) -> String {
    let diff_count = |a: usize, b: usize, singular: &str, plural: &str| -> Option<String> {
        if b > a {
            let n = b - a;
            Some(if n == 1 {
                format!("Adicionar {singular}")
            } else {
                format!("Adicionar {n} {plural}")
            })
        } else if a > b {
            let n = a - b;
            Some(if n == 1 {
                format!("Remover {singular}")
            } else {
                format!("Remover {n} {plural}")
            })
        } else {
            None
        }
    };

    if let Some(s) = diff_count(before.rooms.len(), after.rooms.len(), "cômodo", "cômodos") {
        return s;
    }
    if let Some(s) = diff_count(before.walls.len(), after.walls.len(), "parede", "paredes") {
        return s;
    }
    if let Some(s) = diff_count(
        before.openings.len(),
        after.openings.len(),
        "abertura",
        "aberturas",
    ) {
        return s;
    }
    if let Some(s) = diff_count(
        before.fixtures.len(),
        after.fixtures.len(),
        "objeto",
        "objetos",
    ) {
        return s;
    }
    if let Some(s) = diff_count(
        before.drawings.len(),
        after.drawings.len(),
        "desenho 2D",
        "desenhos 2D",
    ) {
        return s;
    }
    if let Some(s) = diff_count(
        before.dimensions.len(),
        after.dimensions.len(),
        "cota",
        "cotas",
    ) {
        return s;
    }
    if let Some(s) = diff_count(
        before.notes.len(),
        after.notes.len(),
        "anotação",
        "anotações",
    ) {
        return s;
    }
    if let Some(s) = diff_count(
        before.circulations.len(),
        after.circulations.len(),
        "escada/rampa",
        "escadas/rampas",
    ) {
        return s;
    }
    if let Some(s) = diff_count(
        before.guide_lines.len(),
        after.guide_lines.len(),
        "linha-guia",
        "linhas-guia",
    ) {
        return s;
    }
    if before.walls != after.walls {
        return "Editar paredes".to_owned();
    }
    if before.openings != after.openings {
        return "Editar aberturas".to_owned();
    }
    if before.rooms != after.rooms {
        return "Editar cômodos".to_owned();
    }
    if before.fixtures != after.fixtures {
        return "Editar mobiliário/objetos".to_owned();
    }
    if before.drawings != after.drawings {
        return "Editar desenhos 2D".to_owned();
    }
    if before.dimensions != after.dimensions {
        return "Editar cotas".to_owned();
    }
    if before.terrain != after.terrain || before.setbacks != after.setbacks {
        return "Editar terreno/recuos".to_owned();
    }
    if before.units != after.units || before.graphics.grid != after.graphics.grid {
        return "Alterar unidades/grade".to_owned();
    }
    if before.layers != after.layers {
        return "Alterar camadas".to_owned();
    }
    if before.constraints != after.constraints {
        return "Alterar restrições".to_owned();
    }
    if before.groups != after.groups {
        return "Alterar grupos".to_owned();
    }
    "Editar projeto".to_owned()
}

impl ProjectSnapshot {
    fn retained_bytes(&self) -> usize {
        self.walls.incremental_bytes_over(None)
            + self.rooms.incremental_bytes_over(None)
            + self.openings.incremental_bytes_over(None)
            + self.fixtures.incremental_bytes_over(None)
            + self.drawings.incremental_bytes_over(None)
            + self.dimensions.incremental_bytes_over(None)
            + self.notes.incremental_bytes_over(None)
            + self.markups.incremental_bytes_over(None)
            + self.circulations.incremental_bytes_over(None)
            + self.conduits.incremental_bytes_over(None)
            + self.metadata.approx_bytes()
    }

    /// Captures `project`, sharing every unchanged 1024-ID chunk and unchanged
    /// metadata block with `base` via O(1) `Arc::clone`.
    pub fn from_project_sharing(project: &Project, base: Option<&Self>) -> Self {
        let walls =
            ChunkedStore::from_slice_sharing(&project.walls, |w| w.id, base.map(|b| &b.walls));
        let rooms =
            ChunkedStore::from_slice_sharing(&project.rooms, |r| r.id, base.map(|b| &b.rooms));
        let openings = ChunkedStore::from_slice_sharing(
            &project.openings,
            |o| o.id,
            base.map(|b| &b.openings),
        );
        let fixtures = ChunkedStore::from_slice_sharing(
            &project.fixtures,
            |f| f.id,
            base.map(|b| &b.fixtures),
        );
        let drawings = ChunkedStore::from_slice_sharing(
            &project.drawings,
            |d| d.id,
            base.map(|b| &b.drawings),
        );
        let dimensions = ChunkedStore::from_slice_sharing(
            &project.dimensions,
            |d| d.id,
            base.map(|b| &b.dimensions),
        );
        let notes =
            ChunkedStore::from_slice_sharing(&project.notes, |n| n.id, base.map(|b| &b.notes));
        let markups =
            ChunkedStore::from_slice_sharing(&project.markups, |m| m.id, base.map(|b| &b.markups));
        let circulations = ChunkedStore::from_slice_sharing(
            &project.circulations,
            |c| c.id,
            base.map(|b| &b.circulations),
        );
        let conduits = ChunkedStore::from_slice_sharing(
            &project.conduits,
            |c| c.id,
            base.map(|b| &b.conduits),
        );

        let (metadata, meta_bytes) = match base {
            Some(b) if b.metadata.matches_project(project) => (b.metadata.clone(), 0),
            _ => {
                let meta = ProjectMetadata::from_project(project);
                let bytes = meta.approx_bytes();
                (Shared::new(meta), bytes)
            }
        };

        let incremental_bytes = walls.incremental_bytes_over(base.map(|b| &b.walls))
            + rooms.incremental_bytes_over(base.map(|b| &b.rooms))
            + openings.incremental_bytes_over(base.map(|b| &b.openings))
            + fixtures.incremental_bytes_over(base.map(|b| &b.fixtures))
            + drawings.incremental_bytes_over(base.map(|b| &b.drawings))
            + dimensions.incremental_bytes_over(base.map(|b| &b.dimensions))
            + notes.incremental_bytes_over(base.map(|b| &b.notes))
            + markups.incremental_bytes_over(base.map(|b| &b.markups))
            + circulations.incremental_bytes_over(base.map(|b| &b.circulations))
            + conduits.incremental_bytes_over(base.map(|b| &b.conduits))
            + meta_bytes;

        Self {
            walls,
            rooms,
            openings,
            fixtures,
            drawings,
            dimensions,
            notes,
            markups,
            circulations,
            conduits,
            metadata,
            incremental_bytes,
            label: String::new(),
        }
    }

    /// Reconstructs the exact [`Project`] state from this snapshot.
    pub fn to_project(&self) -> Project {
        let mut project = self.metadata.base.clone();
        project.walls = self.walls.to_vec();
        project.rooms = self.rooms.to_vec();
        project.openings = self.openings.to_vec();
        project.fixtures = self.fixtures.to_vec();
        project.drawings = self.drawings.to_vec();
        project.dimensions = self.dimensions.to_vec();
        project.notes = self.notes.to_vec();
        project.markups = self.markups.to_vec();
        project.circulations = self.circulations.to_vec();
        project.conduits = self.conduits.to_vec();
        project
    }

    /// Returns all element IDs that changed between `before` and `self` across
    /// every chunked collection in O(changed chunks).
    #[allow(dead_code)]
    pub fn changed_ids_since(&self, before: &Self) -> BTreeSet<u64> {
        let mut out = BTreeSet::new();
        out.extend(
            self.walls
                .revisions()
                .changed_since(before.walls.revisions()),
        );
        out.extend(
            self.rooms
                .revisions()
                .changed_since(before.rooms.revisions()),
        );
        out.extend(
            self.openings
                .revisions()
                .changed_since(before.openings.revisions()),
        );
        out.extend(
            self.fixtures
                .revisions()
                .changed_since(before.fixtures.revisions()),
        );
        out.extend(
            self.drawings
                .revisions()
                .changed_since(before.drawings.revisions()),
        );
        out.extend(
            self.dimensions
                .revisions()
                .changed_since(before.dimensions.revisions()),
        );
        out.extend(
            self.notes
                .revisions()
                .changed_since(before.notes.revisions()),
        );
        out.extend(
            self.markups
                .revisions()
                .changed_since(before.markups.revisions()),
        );
        out.extend(
            self.circulations
                .revisions()
                .changed_since(before.circulations.revisions()),
        );
        out.extend(
            self.conduits
                .revisions()
                .changed_since(before.conduits.revisions()),
        );
        out
    }

    /// Number of 1024-ID chunks physically shared (`Arc::ptr_eq`) with `other`.
    #[allow(dead_code)]
    pub fn shared_chunks_with(&self, other: &Self) -> usize {
        self.walls.shared_chunks_with(&other.walls)
            + self.rooms.shared_chunks_with(&other.rooms)
            + self.openings.shared_chunks_with(&other.openings)
            + self.fixtures.shared_chunks_with(&other.fixtures)
            + self.drawings.shared_chunks_with(&other.drawings)
            + self.dimensions.shared_chunks_with(&other.dimensions)
            + self.notes.shared_chunks_with(&other.notes)
            + self.markups.shared_chunks_with(&other.markups)
            + self.circulations.shared_chunks_with(&other.circulations)
            + self.conduits.shared_chunks_with(&other.conduits)
    }

    #[allow(dead_code)]
    pub fn shares_metadata_with(&self, other: &Self) -> bool {
        self.metadata.same_allocation(&other.metadata)
    }
}

pub struct History {
    undo: Vec<ProjectSnapshot>,
    redo: Vec<ProjectSnapshot>,
    max_steps: usize,
    max_bytes: usize,
    undo_bytes: usize,
}

impl History {
    pub fn new() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            max_steps: MAX_HISTORY_STEPS,
            max_bytes: MAX_HISTORY_BYTES,
            undo_bytes: 0,
        }
    }

    pub fn record(&mut self, previous: Project) {
        self.record_labeled(previous, "Edição");
    }

    /// Records `previous` with a human-readable `label` describing the action.
    pub fn record_labeled(&mut self, previous: Project, label: impl Into<String>) {
        let mut snap = ProjectSnapshot::from_project_sharing(&previous, self.undo.last());
        snap.label = label.into();
        self.undo_bytes = self.undo_bytes.saturating_add(snap.incremental_bytes);
        self.undo.push(snap);
        while self.undo.len() > self.max_steps
            || (self.undo.len() > 1 && self.undo_bytes > self.max_bytes.min(history_budget()))
        {
            let removed = self.undo.remove(0);
            self.undo_bytes = self.undo_bytes.saturating_sub(removed.incremental_bytes);
            // Chunks shared with the evicted base are still retained by the new
            // first snapshot. Charge that base in full before testing the budget.
            if let Some(first) = self.undo.first_mut() {
                self.undo_bytes = self.undo_bytes.saturating_sub(first.incremental_bytes);
                first.incremental_bytes = first.retained_bytes();
                self.undo_bytes = self.undo_bytes.saturating_add(first.incremental_bytes);
            }
        }
        self.redo.clear();
    }

    pub fn next_undo_label(&self) -> Option<&str> {
        self.undo
            .last()
            .map(|s| s.label.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn next_redo_label(&self) -> Option<&str> {
        self.redo
            .last()
            .map(|s| s.label.as_str())
            .filter(|s| !s.is_empty())
    }

    /// Labels of undoable actions, newest first.
    pub fn undo_labels(&self) -> Vec<&str> {
        self.undo
            .iter()
            .rev()
            .map(|s| {
                if s.label.is_empty() {
                    "Edição"
                } else {
                    s.label.as_str()
                }
            })
            .collect()
    }

    /// Labels of redoable actions, newest first.
    pub fn redo_labels(&self) -> Vec<&str> {
        self.redo
            .iter()
            .rev()
            .map(|s| {
                if s.label.is_empty() {
                    "Edição"
                } else {
                    s.label.as_str()
                }
            })
            .collect()
    }

    pub fn undo(&mut self, current: &mut Project) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.undo_bytes = self.undo_bytes.saturating_sub(previous.incremental_bytes);
        let mut current_snap = ProjectSnapshot::from_project_sharing(current, Some(&previous));
        current_snap.label = previous.label.clone();
        self.redo.push(current_snap);
        *current = previous.to_project();
        true
    }

    pub fn redo(&mut self, current: &mut Project) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let mut current_snap = ProjectSnapshot::from_project_sharing(current, self.undo.last());
        current_snap.label = next.label.clone();
        self.undo_bytes = self
            .undo_bytes
            .saturating_add(current_snap.incremental_bytes);
        self.undo.push(current_snap);
        *current = next.to_project();
        true
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes = 0;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    #[allow(dead_code)]
    pub fn estimated_bytes(&self) -> usize {
        self.undo_bytes
    }

    #[allow(dead_code)]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::underlay::ImageUnderlay;
    use std::time::Instant;

    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn evicting_a_snapshot_keeps_shared_base_memory_charged() {
        let mut project = Project::default();
        project.name = "Project metadata".repeat(1000);
        project.add_wall(Point::new(0.0, 0.0), Point::new(2.0, 0.0));
        let retained = ProjectSnapshot::from_project_sharing(&project, None).retained_bytes();
        let mut history = History::new();
        history.max_steps = 2;
        for _ in 0..6 {
            history.record(project.clone());
        }
        assert_eq!(history.undo_len(), 2);
        assert_eq!(history.estimated_bytes(), retained);
        history.max_bytes = retained - 1;
        history.record(project.clone());
        assert_eq!(history.undo_len(), 1);
        assert_eq!(history.estimated_bytes(), retained);
        assert!(history.undo(&mut project));
        assert!(history.redo(&mut project));
    }

    #[test]
    fn undo_and_redo_keep_every_project_field() {
        use crate::domain::geometry::Point;
        let mut project = Project::default();
        project
            .skeleton_roofs
            .push(crate::domain::roof::SkeletonRoof::new(vec![
                Point::new(0.0, 0.0),
                Point::new(6.0, 0.0),
                Point::new(6.0, 4.0),
                Point::new(0.0, 4.0),
            ]));
        project
            .slab_falls
            .push(crate::domain::falls::SlabFalls::new(
                vec![
                    Point::new(0.0, 0.0),
                    Point::new(3.0, 0.0),
                    Point::new(3.0, 3.0),
                    Point::new(0.0, 3.0),
                ],
                vec![Point::new(1.5, 1.5)],
            ));
        project.info.client = "Cliente".to_owned();
        let before = project.clone();
        let mut history = History::new();
        history.record(project.clone());
        project.name = "Depois".to_owned();
        project.skeleton_roofs.clear();
        assert!(history.undo(&mut project));
        assert_eq!(project, before);
        assert!(history.redo(&mut project));
        assert!(project.skeleton_roofs.is_empty());
        assert_eq!(project.slab_falls.len(), 1);
        assert_eq!(project.info.client, "Cliente");
    }

    #[test]
    fn history_accounts_for_embedded_image_payloads_in_metadata() {
        let mut project = Project::default();
        let payload = "a".repeat(65_536);
        project.underlays.push(ImageUnderlay {
            id: 1,
            name: "Fundo".to_owned(),
            source_path: String::new(),
            page: 1,
            pixel_width: 1,
            pixel_height: 1,
            origin: Point::new(0.0, 0.0),
            width_m: 1.0,
            rotation_deg: 0.0,
            opacity: 0.5,
            visible: true,
            locked: false,
            embedded_png_base64: Some(payload),
            vector_segments: Vec::new(),
        });
        let mut history = History::new();
        history.max_bytes = 200_000;
        for i in 0..4 {
            project.name = format!("Revision {i}");
            history.record(project.clone());
        }
        assert_eq!(history.undo_len(), 1);
        assert!(history.estimated_bytes() >= 65_536);
    }

    #[test]
    fn history_structurally_shares_chunks_and_undoes_large_project_fast() {
        // Build a 1,500-wall project spanning 2 full 1024-ID chunks.
        let mut project = Project::default();
        for i in 0..1500usize {
            let row = (i / 50) as f64;
            let col = (i % 50) as f64;
            project.add_wall(
                Point::new(col * 3.0, row * 3.0),
                Point::new(col * 3.0 + 2.5, row * 3.0),
            );
        }
        assert_eq!(project.walls.len(), 1500);

        let mut history = History::new();
        // Record 10 incremental edits touching only the last wall (in chunk 1).
        for step in 1..=10u64 {
            let before = project.clone();
            history.record(before);
            if let Some(last) = project.walls.last_mut() {
                last.end.x += 0.1 * step as f64;
            }
        }

        // Consecutive snapshots must physically share chunk 0 (1024 walls) AND metadata!
        let s0 = &history.undo[0];
        let s1 = &history.undo[1];
        assert!(
            s1.shared_chunks_with(s0) >= 1,
            "unchanged 1024-ID wall chunk must be Arc-shared across undo steps"
        );
        assert!(
            s1.shares_metadata_with(s0),
            "unchanged project metadata must be Arc-shared across undo steps"
        );
        let changed = s1.changed_ids_since(s0);
        assert_eq!(changed.len(), 1);
        assert_eq!(
            changed.iter().next().copied(),
            project.walls.last().map(|w| w.id)
        );

        // Undo and redo round-trip on 1,500 walls must preserve exact equality and stay fast.
        let tip = project.clone();
        let start = Instant::now();
        assert!(history.undo(&mut project));
        assert!(history.redo(&mut project));
        let elapsed = start.elapsed();
        assert_eq!(project, tip);
        assert!(
            elapsed.as_millis() < 50,
            "undo+redo on 1500 walls took {elapsed:?}"
        );
    }

    #[test]
    fn history_respects_memory_budget_eviction() {
        let mut history = History::new();
        history.max_bytes = 2_000;
        let mut project = Project::default();
        for i in 0..20 {
            let x = i as f64 * 2.0;
            project.add_wall(Point::new(x, 0.0), Point::new(x + 1.0, 0.0));
            history.record(project.clone());
        }
        assert!(history.can_undo());
        assert!(
            history.undo_len() < 20,
            "memory budget should evict oldest snapshots"
        );
    }

    #[test]
    fn labeled_history_tracks_and_preserves_action_names() {
        let mut history = History::new();
        let mut project = Project::default();
        let before = project.clone();
        project.add_wall(Point::new(0.0, 0.0), Point::new(4.0, 0.0));
        let label = describe_change(&before, &project);
        assert_eq!(label, "Adicionar parede");
        history.record_labeled(before, label);
        assert_eq!(history.next_undo_label(), Some("Adicionar parede"));
        assert_eq!(history.undo_labels(), vec!["Adicionar parede"]);
        assert!(history.undo(&mut project));
        assert_eq!(history.next_redo_label(), Some("Adicionar parede"));
        assert_eq!(history.redo_labels(), vec!["Adicionar parede"]);
        assert!(history.redo(&mut project));
        assert_eq!(history.next_undo_label(), Some("Adicionar parede"));
    }
}
