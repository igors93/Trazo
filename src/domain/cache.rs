//! Content-fingerprinted caches for derived electrical and structural views so
//! panning, zooming and redrawing reuse the last computation instead of
//! recomputing marks, schedules and tags on every frame (B04).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use super::conduits::PlanMark;
use super::electrical::LoadSchedule;
use super::fixtures::Fixture;
use super::frame2d::frame3d::Frame3DResult;
use super::geometry::Point;
use super::grid_analysis::GridAnalysisReport;
use super::model::{Project, Room, Wall};
use super::reinforcement::{ReinforcementReport, build_reinforcement_report};
use super::steel_profiles::SteelMemberSpec;
use super::structure::{Beam, Slab, StructureReport};

const CACHE_SLOTS: usize = 8;

struct RingCache<T> {
    entries: Vec<(u64, Arc<T>)>,
}

impl<T> RingCache<T> {
    fn new() -> Self {
        Self {
            entries: Vec::with_capacity(CACHE_SLOTS),
        }
    }

    fn peek(&mut self, key: u64) -> Option<Arc<T>> {
        let pos = self.entries.iter().position(|(k, _)| *k == key)?;
        let entry = self.entries.remove(pos);
        let value = Arc::clone(&entry.1);
        self.entries.push(entry);
        Some(value)
    }

    fn insert(&mut self, key: u64, value: Arc<T>) {
        if let Some(pos) = self.entries.iter().position(|(k, _)| *k == key) {
            self.entries.remove(pos);
        } else if self.entries.len() >= CACHE_SLOTS {
            self.entries.remove(0);
        }
        self.entries.push((key, value));
    }

    fn get_or_insert(&mut self, key: u64, compute: impl FnOnce() -> T) -> Arc<T> {
        if let Some(existing) = self.peek(key) {
            return existing;
        }
        let value = Arc::new(compute());
        self.insert(key, Arc::clone(&value));
        value
    }
}

fn hash_f64(h: &mut DefaultHasher, v: f64) {
    let bits = if v == 0.0 { 0u64 } else { v.to_bits() };
    bits.hash(h);
}

fn hash_point(h: &mut DefaultHasher, p: Point) {
    hash_f64(h, p.x);
    hash_f64(h, p.y);
}

fn hash_wall(h: &mut DefaultHasher, wall: &Wall) {
    wall.id.hash(h);
    hash_point(h, wall.start);
    hash_point(h, wall.end);
    hash_f64(h, wall.thickness());
    hash_f64(h, wall.height_m.unwrap_or(-1.0));
    hash_f64(h, wall.height_end_m.unwrap_or(-1.0));
    if let Some(masonry) = &wall.masonry {
        true.hash(h);
        masonry.name.hash(h);
        for value in [
            masonry.block_width,
            masonry.block_length,
            masonry.block_height,
            masonry.joint,
            masonry.plaster,
        ] {
            hash_f64(h, value);
        }
    } else {
        false.hash(h);
    }
}

fn hash_room(h: &mut DefaultHasher, room: &Room) {
    room.id.hash(h);
    room.name.hash(h);
    room.wall_ids.hash(h);
}

fn hash_fixture(h: &mut DefaultHasher, f: &Fixture) {
    f.id.hash(h);
    f.kind.hash(h);
    hash_point(h, f.center);
    hash_f64(h, f.width);
    hash_f64(h, f.depth);
    f.quarter_turns.hash(h);
    hash_f64(h, f.angle_rad);
    if let Some(e) = &f.electrical {
        true.hash(h);
        e.circuit.hash(h);
        hash_f64(h, e.power_va);
        hash_f64(h, e.height_m);
        if let Some(lm) = e.lumens {
            true.hash(h);
            hash_f64(h, lm);
        } else {
            false.hash(h);
        }
    } else {
        false.hash(h);
    }
    if let Some(load) = f.structural_load_kn {
        true.hash(h);
        hash_f64(h, load);
    } else {
        false.hash(h);
    }
    // A pile cap's piles change its capacity and its hold against uplift.
    if let Some(pile) = f.pile {
        true.hash(h);
        hash_f64(h, pile.diameter_m);
        hash_f64(h, pile.depth_m);
        pile.count.hash(h);
        hash_f64(h, pile.anchor_depth_m);
    } else {
        false.hash(h);
    }
}

fn hash_beam(h: &mut DefaultHasher, b: &Beam) {
    b.id.hash(h);
    b.from.hash(h);
    b.to.hash(h);
    if let Some(s) = b.from_support {
        true.hash(h);
        match s {
            super::structure::BeamSupport::Column { id } => {
                0u8.hash(h);
                id.hash(h);
            }
            super::structure::BeamSupport::Beam { beam_id, t } => {
                1u8.hash(h);
                beam_id.hash(h);
                hash_f64(h, t);
            }
        }
    } else {
        false.hash(h);
    }
    if let Some(s) = b.to_support {
        true.hash(h);
        match s {
            super::structure::BeamSupport::Column { id } => {
                0u8.hash(h);
                id.hash(h);
            }
            super::structure::BeamSupport::Beam { beam_id, t } => {
                1u8.hash(h);
                beam_id.hash(h);
                hash_f64(h, t);
            }
        }
    } else {
        false.hash(h);
    }
    hash_f64(h, b.width_m);
    hash_f64(h, b.height_m);
}

fn hash_slab(h: &mut DefaultHasher, s: &Slab) {
    s.id.hash(h);
    s.room_id.hash(h);
    (s.kind as u8).hash(h);
    hash_f64(h, s.thickness_m);
}

fn hash_opening(h: &mut DefaultHasher, opening: &super::model::Opening) {
    opening.id.hash(h);
    opening.wall_id.hash(h);
    (opening.kind as u8).hash(h);
    hash_f64(h, opening.t);
    hash_f64(h, opening.width());
    hash_f64(h, opening.height().unwrap_or(-1.0));
    hash_f64(h, opening.sill());
}

fn hash_roof(h: &mut DefaultHasher, roof: &super::roof::Roof) {
    roof.id.hash(h);
    hash_point(h, roof.min);
    hash_point(h, roof.max);
    (roof.style as u8).hash(h);
    (roof.high_side as u8).hash(h);
    (roof.tile as u8).hash(h);
    (roof.timber as u8).hash(h);
    roof.exposed.hash(h);
    roof.use_trusses.hash(h);
    for v in [
        roof.high_m,
        roof.low_m,
        roof.overhang_m,
        roof.beam_spacing_m,
        roof.purlin_spacing_m,
        roof.rafter_spacing_m,
        roof.lateral_bracing_kn.unwrap_or(-1.0),
    ] {
        hash_f64(h, v);
    }
    roof.beam_section_cm.is_some().hash(h);
    if let Some((width, height)) = roof.beam_section_cm {
        hash_f64(h, width);
        hash_f64(h, height);
    }
    roof.extra_beam_positions_m.len().hash(h);
    for position in &roof.extra_beam_positions_m {
        hash_f64(h, *position);
    }
}

pub fn electrical_fingerprint(project: &Project) -> u64 {
    let mut h = DefaultHasher::new();
    hash_f64(&mut h, project.wall_height);
    hash_f64(&mut h, project.electrical.voltage_v);
    hash_f64(&mut h, project.electrical.specific_voltage_v);
    (project.electrical.supply as u8).hash(&mut h);
    (project.electrical.utility as u8).hash(&mut h);
    project.codes.electrical.code.hash(&mut h);
    project.codes.electrical.amendments.hash(&mut h);
    project.codes.own.len().hash(&mut h);
    for pack in &project.codes.own {
        if pack.discipline == super::codes::CodeDiscipline::Electrical {
            pack.code.hash(&mut h);
            pack.edition.hash(&mut h);
            if let Some(val) = pack.sections.get("utility_profile")
                && let Ok(s) = serde_json::to_string(val)
            {
                s.hash(&mut h);
            }
        }
    }
    if let Some(o) = project.electrical.custom_rules {
        true.hash(&mut h);
        for opt in [
            o.single_phase_max_kva,
            o.two_phase_max_kva,
            o.max_bt_kva,
            o.min_breaker_a,
            o.min_wire_mm2,
            o.general_demand_scale,
            o.specific_demand_scale,
        ] {
            opt.is_some().hash(&mut h);
            if let Some(v) = opt {
                hash_f64(&mut h, v);
            }
        }
    } else {
        false.hash(&mut h);
    }
    project.walls.len().hash(&mut h);
    for wall in &project.walls {
        hash_wall(&mut h, wall);
    }
    project.rooms.len().hash(&mut h);
    for room in &project.rooms {
        hash_room(&mut h, room);
    }
    project.fixtures.len().hash(&mut h);
    for fixture in &project.fixtures {
        if fixture.kind.is_electrical() {
            hash_fixture(&mut h, fixture);
        }
    }
    project.conduits.len().hash(&mut h);
    for conduit in &project.conduits {
        conduit.id.hash(&mut h);
        conduit.from.hash(&mut h);
        conduit.to.hash(&mut h);
        (conduit.run as u8).hash(&mut h);
    }
    // T-40: the edited boards, the power trays and the connections; a pump
    // whose power comes from its sized motor follows the plumbing model.
    if let Ok(text) = serde_json::to_string(&project.electrical_design) {
        text.hash(&mut h);
    }
    for run in project
        .runs
        .iter()
        .filter(|r| r.kind == super::runs::RunKind::CableTray)
    {
        if let Ok(text) = serde_json::to_string(run) {
            text.hash(&mut h);
        }
    }
    let motor_from_plumbing =
        project.electrical_design.links.iter().any(|l| {
            l.power_va.is_none() && project.plumbing.equipment.iter().any(|e| e.id == l.to)
        });
    if motor_from_plumbing {
        if let Ok(text) = serde_json::to_string(&project.plumbing) {
            text.hash(&mut h);
        }
        for fixture in project.fixtures.iter().filter(|f| f.kind.is_plumbing()) {
            hash_fixture(&mut h, fixture);
        }
        for run in project
            .runs
            .iter()
            .filter(|r| r.kind == super::runs::RunKind::Pipe)
        {
            if let Ok(text) = serde_json::to_string(run) {
                text.hash(&mut h);
            }
        }
    }
    h.finish()
}

pub fn structure_fingerprint(project: &Project) -> u64 {
    structural_fingerprint(project, true)
}

/// Identifies the model for which manually checked member actions were provided.
/// Verification inputs and their own signature are excluded from this hash.
pub(crate) fn steel_column_basis(project: &Project) -> String {
    format!("v1:{:016x}", structural_fingerprint(project, false))
}

fn hash_steel_member(h: &mut DefaultHasher, id: u64, s: &SteelMemberSpec, include_actions: bool) {
    id.hash(h);
    s.profile_name.hash(h);
    (s.grade as u8).hash(h);
    s.pinned_ends.hash(h);
    hash_f64(h, s.buckling_k);
    hash_f64(h, s.unbraced_fraction);
    if include_actions {
        s.verified_column_basis.hash(h);
        s.verified_column_note.hash(h);
        s.verified_column_demands.len().hash(h);
        for demand in &s.verified_column_demands {
            demand.combination.hash(h);
            for value in [demand.nsd_kn, demand.mx_sd_knm, demand.my_sd_knm] {
                hash_f64(h, value);
            }
        }
    }
}

fn structural_fingerprint(project: &Project, include_actions: bool) -> u64 {
    let mut h = DefaultHasher::new();
    // Foundation positions/checks depend on the lot outline, and legacy walls
    // without their own masonry use the project's default material.
    project.terrain.is_some().hash(&mut h);
    if let Some(terrain) = &project.terrain {
        hash_point(&mut h, terrain.min);
        hash_point(&mut h, terrain.max);
        terrain.vertices.len().hash(&mut h);
        for point in &terrain.vertices {
            hash_point(&mut h, *point);
        }
    }
    project.masonry.name.hash(&mut h);
    for value in [
        project.masonry.block_width,
        project.masonry.block_length,
        project.masonry.block_height,
        project.masonry.joint,
        project.masonry.plaster,
    ] {
        hash_f64(&mut h, value);
    }
    hash_f64(&mut h, project.wall_height);
    let s = project.structure.settings;
    hash_f64(&mut h, s.fck_mpa);
    hash_f64(&mut h, s.soil_kpa);
    s.floors.hash(&mut h);
    hash_f64(&mut h, s.live_kn_m2);
    hash_f64(&mut h, s.finish_kn_m2);
    hash_f64(&mut h, s.masonry_kn_m3);
    s.per_room_live_loads.hash(&mut h);
    (s.occupancy as u8).hash(&mut h);
    s.frame_rigid_joints.hash(&mut h);
    s.frame_fixed_bases.hash(&mut h);
    project.walls.len().hash(&mut h);
    for wall in &project.walls {
        hash_wall(&mut h, wall);
    }
    project.rooms.len().hash(&mut h);
    for room in &project.rooms {
        hash_room(&mut h, room);
    }
    project.fixtures.len().hash(&mut h);
    for fixture in &project.fixtures {
        if fixture.kind.is_structural() || fixture.structural_load_kn.is_some() {
            hash_fixture(&mut h, fixture);
        }
    }
    project.structure.beams.len().hash(&mut h);
    for beam in &project.structure.beams {
        hash_beam(&mut h, beam);
    }
    project.structure.steel_members.len().hash(&mut h);
    for (&id, spec) in &project.structure.steel_members {
        hash_steel_member(&mut h, id, spec, include_actions);
    }
    project.structure.slabs.len().hash(&mut h);
    for slab in &project.structure.slabs {
        hash_slab(&mut h, slab);
    }
    project.structure.wall_foundations.len().hash(&mut h);
    for f in &project.structure.wall_foundations {
        f.id.hash(&mut h);
        f.wall_id.hash(&mut h);
        (f.kind as u8).hash(&mut h);
        hash_f64(&mut h, f.width_m.unwrap_or(-1.0));
    }
    for opening in &project.openings {
        hash_opening(&mut h, opening);
    }
    if let Some(survey) = &project.structure.soil_survey {
        survey.readings.len().hash(&mut h);
        for r in &survey.readings {
            hash_f64(&mut h, r.depth_m);
            r.n.hash(&mut h);
            (r.soil as u8).hash(&mut h);
        }
        hash_f64(&mut h, survey.water_table_m.unwrap_or(-1.0));
        hash_f64(&mut h, survey.footing_depth_m);
        survey.name.hash(&mut h);
        survey.extra_boreholes.len().hash(&mut h);
        for borehole in &survey.extra_boreholes {
            borehole.name.hash(&mut h);
            hash_f64(&mut h, borehole.water_table_m.unwrap_or(-1.0));
            borehole.readings.len().hash(&mut h);
            for reading in &borehole.readings {
                hash_f64(&mut h, reading.depth_m);
                reading.n.hash(&mut h);
                (reading.soil as u8).hash(&mut h);
            }
        }
    }
    (project.structure.post_species as u8).hash(&mut h);
    project.structure.post_treated.hash(&mut h);
    let wind = project.structure.wind;
    hash_f64(&mut h, wind.v0_ms);
    wind.category.hash(&mut h);
    hash_f64(&mut h, wind.s1);
    hash_f64(&mut h, wind.s3);
    project.structure.roofs.len().hash(&mut h);
    for roof in &project.structure.roofs {
        hash_roof(&mut h, roof);
    }
    project.structure.balance_beams.len().hash(&mut h);
    for beam in &project.structure.balance_beams {
        beam.id.hash(&mut h);
        beam.column.hash(&mut h);
        beam.anchor.hash(&mut h);
        hash_f64(&mut h, beam.width_m);
    }
    project.structure.cantilevers.len().hash(&mut h);
    for c in &project.structure.cantilevers {
        c.id().hash(&mut h);
        match c {
            super::cantilevers::CantileverSpec::Slab {
                span_m,
                width_m,
                thickness_m,
                back_span_m,
                tip_load_kn_m,
                ..
            } => {
                0u8.hash(&mut h);
                for v in [span_m, width_m, thickness_m, back_span_m, tip_load_kn_m] {
                    hash_f64(&mut h, *v);
                }
            }
            super::cantilevers::CantileverSpec::Beam {
                span_m,
                width_m,
                height_m,
                distributed_kn_m,
                tip_point_load_kn,
                back_span_m,
                ..
            } => {
                1u8.hash(&mut h);
                for v in [
                    span_m,
                    width_m,
                    height_m,
                    distributed_kn_m,
                    tip_point_load_kn,
                    back_span_m,
                ] {
                    hash_f64(&mut h, *v);
                }
            }
        }
    }
    // Pools take their walls out of the masonry and wall-foundation checks.
    project.structure.pools.len().hash(&mut h);
    for pool in &project.structure.pools {
        pool.room_id.hash(&mut h);
    }
    project.circulations.len().hash(&mut h);
    for circ in &project.circulations {
        circ.id.hash(&mut h);
        if let super::circulation::CirculationKind::Stair {
            shape,
            width_m,
            total_rise_m,
            tread_m,
            landing_depth_m,
        } = circ.kind
        {
            (shape as u8).hash(&mut h);
            for v in [width_m, total_rise_m, tread_m, landing_depth_m] {
                hash_f64(&mut h, v);
            }
            circ.stair_details.risers.hash(&mut h);
        }
    }
    if let Some(v0) = project.codes.site.wind_v0_ms {
        hash_f64(&mut h, v0);
    }
    // Include upper floors in the fingerprint so multi-storey load-path
    // caches invalidate when an upper storey changes.
    project.floors.active_floor_id.hash(&mut h);
    project.floors.levels.len().hash(&mut h);
    for level in &project.floors.levels {
        level.id.hash(&mut h);
        level.name.hash(&mut h);
        hash_f64(&mut h, level.elevation_m);
        hash_f64(&mut h, level.ceiling_height_m);
        if Some(level.id) != project.floors.active_floor_id {
            level.data.walls.len().hash(&mut h);
            for wall in &level.data.walls {
                hash_wall(&mut h, wall);
            }
            level.data.rooms.len().hash(&mut h);
            for room in &level.data.rooms {
                hash_room(&mut h, room);
            }
            level.data.openings.len().hash(&mut h);
            for opening in &level.data.openings {
                hash_opening(&mut h, opening);
            }
            for fixture in &level.data.fixtures {
                if fixture.kind.is_structural() || fixture.structural_load_kn.is_some() {
                    hash_fixture(&mut h, fixture);
                }
            }
            for beam in &level.data.beams {
                hash_beam(&mut h, beam);
            }
            level.data.steel_members.len().hash(&mut h);
            for (&id, spec) in &level.data.steel_members {
                hash_steel_member(&mut h, id, spec, include_actions);
            }
            for slab in &level.data.slabs {
                hash_slab(&mut h, slab);
            }
            level.data.roofs.len().hash(&mut h);
            for roof in &level.data.roofs {
                hash_roof(&mut h, roof);
            }
        }
    }
    h.finish()
}

type CacheSlot<T> = OnceLock<Mutex<RingCache<T>>>;
type ElectricalTag = (Point, String);

static LOAD_SCHEDULE_CACHE: CacheSlot<LoadSchedule> = OnceLock::new();
static STRUCTURE_REPORT_CACHE: CacheSlot<StructureReport> = OnceLock::new();
static REINFORCEMENT_CACHE: CacheSlot<ReinforcementReport> = OnceLock::new();
static GRID_ANALYSIS_CACHE: CacheSlot<GridAnalysisReport> = OnceLock::new();
static FRAME_3D_CACHE: CacheSlot<Frame3DOutcome> = OnceLock::new();

/// The 3D space frame of a project, or why it could not be built.
pub type Frame3DOutcome = Result<Frame3DResult, String>;

pub(crate) fn store_load_schedule(key: u64, schedule: Arc<LoadSchedule>) {
    let cache = LOAD_SCHEDULE_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(key, schedule);
}

pub(crate) fn store_structure_report(key: u64, report: Arc<StructureReport>) {
    let cache = STRUCTURE_REPORT_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(key, report);
}

pub(crate) fn store_reinforcement_report(key: u64, report: Arc<ReinforcementReport>) {
    let cache = REINFORCEMENT_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(key, report);
}

pub(crate) fn store_frame_3d(key: u64, outcome: Arc<Frame3DOutcome>) {
    let cache = FRAME_3D_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(key, outcome);
}

impl Project {
    /// Non-blocking lookup of the 3D space frame worked out for the current
    /// structure (review 7.6): its inputs are the structure's.
    pub fn peek_cached_frame_3d(&self) -> Option<Arc<Frame3DOutcome>> {
        let key = structure_fingerprint(self);
        let cache = FRAME_3D_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.peek(key)
    }

    /// Non-blocking cache lookup for [`Project::load_schedule`].
    pub fn peek_cached_load_schedule(&self) -> Option<Arc<LoadSchedule>> {
        let key = electrical_fingerprint(self);
        let cache = LOAD_SCHEDULE_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.peek(key)
    }

    /// Cached [`Project::load_schedule`], reused across frames until electrical
    /// inputs change.
    pub fn cached_load_schedule(&self) -> Arc<LoadSchedule> {
        let key = electrical_fingerprint(self);
        let cache = LOAD_SCHEDULE_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.load_schedule())
    }

    /// Cached [`Project::conduit_marks`], reused across frames until electrical
    /// inputs change.
    pub fn cached_conduit_marks(&self) -> Arc<Vec<PlanMark>> {
        static CACHE: CacheSlot<Vec<PlanMark>> = OnceLock::new();
        let key = electrical_fingerprint(self);
        let cache = CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.conduit_marks())
    }

    /// Cached [`Project::electrical_tags`], reused across frames until
    /// electrical inputs change.
    pub fn cached_electrical_tags(&self) -> Arc<Vec<ElectricalTag>> {
        static CACHE: CacheSlot<Vec<ElectricalTag>> = OnceLock::new();
        let key = electrical_fingerprint(self);
        let cache = CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.electrical_tags())
    }

    /// Cached [`Project::structure_marks`], reused across frames until
    /// structural inputs change.
    pub fn cached_structure_marks(&self) -> Arc<Vec<PlanMark>> {
        static CACHE: CacheSlot<Vec<PlanMark>> = OnceLock::new();
        let key = structure_fingerprint(self);
        let cache = CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.structure_marks())
    }

    /// Cached [`Project::superstructure_marks`] for the **Estrutura** tab
    /// (`Planta de Forma`: columns, upper beams, slabs, loads, roofs, timber).
    pub fn cached_superstructure_marks(&self) -> Arc<Vec<PlanMark>> {
        static CACHE: CacheSlot<Vec<PlanMark>> = OnceLock::new();
        let key = structure_fingerprint(self);
        let cache = CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.superstructure_marks())
    }

    /// Cached [`Project::foundation_marks`] for the **Fundações** tab
    /// (`Planta de Fundações`: columns, footings, balance beams, baldrames,
    /// strip footings and timber post bases).
    pub fn cached_foundation_marks(&self) -> Arc<Vec<PlanMark>> {
        static CACHE: CacheSlot<Vec<PlanMark>> = OnceLock::new();
        let key = structure_fingerprint(self);
        let cache = CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.foundation_marks())
    }

    /// Non-blocking cache lookup for [`Project::structure_report`].
    pub fn peek_cached_structure_report(&self) -> Option<Arc<StructureReport>> {
        let key = structure_fingerprint(self);
        let cache = STRUCTURE_REPORT_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.peek(key)
    }

    /// Cached [`Project::structure_report`], reused across frames until
    /// structural inputs change.
    pub fn cached_structure_report(&self) -> Arc<StructureReport> {
        let key = structure_fingerprint(self);
        let cache = STRUCTURE_REPORT_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.structure_report())
    }

    /// Non-blocking cache lookup for [`Project::cached_reinforcement_report`].
    pub fn peek_cached_reinforcement_report(&self) -> Option<Arc<ReinforcementReport>> {
        let key = structure_fingerprint(self);
        let cache = REINFORCEMENT_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.peek(key)
    }

    /// Cached reinforcement proposal and steel schedule, derived from the
    /// same structural fingerprint as the analysis report.
    pub fn cached_reinforcement_report(&self) -> Arc<ReinforcementReport> {
        let key = structure_fingerprint(self);
        let cache = REINFORCEMENT_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || {
            let structure = self.cached_structure_report();
            build_reinforcement_report(self, &structure)
        })
    }

    /// Cached coupled slab + beam grillage analysis (#109), invalidated
    /// automatically whenever structural inputs change.
    pub fn cached_grid_analysis(&self) -> Arc<GridAnalysisReport> {
        let key = structure_fingerprint(self);
        let cache = GRID_ANALYSIS_CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.grid_analysis())
    }

    /// Cached [`super::spatial::SpatialIndex`] keyed by geometry fingerprint so
    /// picking, OSNAP and incremental validation reuse the XY grid across frames.
    pub fn cached_spatial_index(&self) -> Arc<super::spatial::SpatialIndex> {
        static CACHE: CacheSlot<super::spatial::SpatialIndex> = OnceLock::new();
        let mut h = DefaultHasher::new();
        self.walls.len().hash(&mut h);
        for w in &self.walls {
            w.id.hash(&mut h);
            hash_point(&mut h, w.start);
            hash_point(&mut h, w.end);
            hash_f64(&mut h, w.thickness());
            hash_f64(&mut h, w.shape.sagitta_m);
        }
        self.openings.len().hash(&mut h);
        for o in &self.openings {
            o.id.hash(&mut h);
            o.wall_id.hash(&mut h);
        }
        self.fixtures.len().hash(&mut h);
        for f in &self.fixtures {
            f.id.hash(&mut h);
            hash_point(&mut h, f.center);
            hash_f64(&mut h, f.width);
            hash_f64(&mut h, f.depth);
            f.quarter_turns.hash(&mut h);
            hash_f64(&mut h, f.angle_rad);
        }
        self.drawings.len().hash(&mut h);
        for d in &self.drawings {
            d.id.hash(&mut h);
            let (min, max) = d.shape.bounds();
            hash_point(&mut h, min);
            hash_point(&mut h, max);
        }
        self.rooms.len().hash(&mut h);
        for r in &self.rooms {
            r.id.hash(&mut h);
            r.wall_ids.hash(&mut h);
        }
        let key = h.finish();
        let cache = CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || super::spatial::SpatialIndex::build(self))
    }

    /// Cached [`Project::audit_dependencies`], reused across frames until
    /// geometry, openings, electrical or structural inputs change.
    pub fn cached_dependency_audit(&self) -> Arc<super::dependencies::DependencyAudit> {
        static CACHE: CacheSlot<super::dependencies::DependencyAudit> = OnceLock::new();
        let mut h = DefaultHasher::new();
        electrical_fingerprint(self).hash(&mut h);
        structure_fingerprint(self).hash(&mut h);
        self.openings.len().hash(&mut h);
        for op in &self.openings {
            op.id.hash(&mut h);
            op.wall_id.hash(&mut h);
            hash_f64(&mut h, op.t);
            hash_f64(&mut h, op.width());
        }
        self.fixtures.len().hash(&mut h);
        for f in &self.fixtures {
            if f.kind.is_plumbing() {
                hash_fixture(&mut h, f);
            }
        }
        let key = h.finish();
        let cache = CACHE.get_or_init(|| Mutex::new(RingCache::new()));
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert(key, || self.audit_dependencies())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixtures::FixtureKind;

    #[test]
    fn structural_cache_refreshes_after_lot_and_default_masonry_changes() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project.generate_structure();
        let before = project.cached_structure_report();
        project.set_terrain(Point::new(-1.0, -1.0), Point::new(10.0, 10.0));
        let with_lot = project.cached_structure_report();
        assert!(!Arc::ptr_eq(&before, &with_lot));
        project.masonry.block_width += 0.05;
        assert!(!Arc::ptr_eq(&with_lot, &project.cached_structure_report()));
    }

    #[test]
    fn structural_cache_refreshes_after_additional_borehole_changes() {
        use super::super::soil::{Borehole, SoilKind, SoilSurvey, SptReading};
        let mut project = Project::default();
        let reading = SptReading {
            depth_m: 1.0,
            n: 15,
            soil: SoilKind::Sand,
        };
        project.structure.soil_survey =
            Some(SoilSurvey::new("SP-01".to_owned(), vec![reading], None, 1.0).unwrap());
        let before = project.cached_structure_report();
        project
            .structure
            .soil_survey
            .as_mut()
            .unwrap()
            .extra_boreholes
            .push(Borehole::new("SP-02".to_owned(), vec![reading], None).unwrap());
        let additional = project.cached_structure_report();
        assert!(!Arc::ptr_eq(&before, &additional));
        project
            .structure
            .soil_survey
            .as_mut()
            .unwrap()
            .extra_boreholes[0]
            .readings[0]
            .n = 3;
        assert!(!Arc::ptr_eq(
            &additional,
            &project.cached_structure_report()
        ));
    }

    #[test]
    fn structural_cache_refreshes_after_upper_floor_opening_and_roof_edits() {
        let mut project = Project::default();
        let ground = project.ensure_default_floor();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project.generate_structure();
        let upper = project.add_floor("Superior", true, true);
        let wall = project.walls[0].id;
        project
            .add_opening(wall, super::super::model::OpeningKind::Door, 0.5)
            .unwrap();
        project.structure.roofs.push(super::super::roof::Roof::new(
            Point::new(0.0, 0.0),
            Point::new(4.0, 3.0),
            super::super::roof::RoofSide::West,
            3.2,
            2.8,
        ));
        project.switch_floor(ground).unwrap();
        let before = project.cached_structure_report();
        project
            .floors
            .levels
            .iter_mut()
            .find(|floor| floor.id == upper)
            .unwrap()
            .data
            .openings[0]
            .width = Some(1.2);
        let changed_opening = project.cached_structure_report();
        assert!(!Arc::ptr_eq(&before, &changed_opening));
        project
            .floors
            .levels
            .iter_mut()
            .find(|floor| floor.id == upper)
            .unwrap()
            .data
            .roofs[0]
            .high_m += 0.2;
        assert!(!Arc::ptr_eq(
            &changed_opening,
            &project.cached_structure_report()
        ));
    }

    #[test]
    fn derived_caches_reuse_results_across_frames_and_invalidate_on_edit() {
        let mut project = Project::default();
        project.set_terrain(Point::new(-2.0, -2.0), Point::new(20.0, 20.0));
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project.generate_structure();
        project.generate_electrical_points();
        let (pw, pd) = FixtureKind::Panel.default_size();
        project
            .add_fixture(FixtureKind::Panel, Point::new(0.4, 0.4), pw, pd, 0)
            .unwrap();
        project.assign_circuits();
        project.generate_conduits().unwrap();

        // Repeated calls across frames return the exact cached Arc without recomputing.
        let s1 = project.cached_load_schedule();
        let s2 = project.cached_load_schedule();
        assert!(Arc::ptr_eq(&s1, &s2));

        let c1 = project.cached_conduit_marks();
        let c2 = project.cached_conduit_marks();
        assert!(Arc::ptr_eq(&c1, &c2));

        let t1 = project.cached_electrical_tags();
        let t2 = project.cached_electrical_tags();
        assert!(Arc::ptr_eq(&t1, &t2));

        let m1 = project.cached_structure_marks();
        let m2 = project.cached_structure_marks();
        assert!(Arc::ptr_eq(&m1, &m2));

        let r1 = project.cached_structure_report();
        let r2 = project.cached_structure_report();
        assert!(Arc::ptr_eq(&r1, &r2));

        let a1 = project.cached_reinforcement_report();
        let a2 = project.cached_reinforcement_report();
        assert!(Arc::ptr_eq(&a1, &a2));

        // Mutating an electrical setting invalidates electrical caches while
        // leaving structural caches warm.
        project.electrical.voltage_v = 220.0;
        let s3 = project.cached_load_schedule();
        assert!(!Arc::ptr_eq(&s1, &s3));
        let m3 = project.cached_structure_marks();
        assert!(Arc::ptr_eq(&m1, &m3));

        let tank = project
            .add_fixture(FixtureKind::WaterTank, Point::new(2.0, 1.5), 1.20, 1.20, 0)
            .unwrap();
        let loaded = project.cached_structure_report();
        assert!(!Arc::ptr_eq(&r1, &loaded));
        project
            .fixtures
            .iter_mut()
            .find(|fixture| fixture.id == tank)
            .unwrap()
            .structural_load_kn = Some(15.0);
        let changed_load = project.cached_structure_report();
        assert!(!Arc::ptr_eq(&loaded, &changed_load));

        // Mutating a structural parameter invalidates structural caches.
        project.structure.settings.live_kn_m2 = 3.0;
        let r3 = project.cached_structure_report();
        assert!(!Arc::ptr_eq(&r1, &r3));
        let a3 = project.cached_reinforcement_report();
        assert!(!Arc::ptr_eq(&a1, &a3));
    }
}
