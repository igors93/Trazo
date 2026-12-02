//! Cancellable background worker for scalable section and elevation views (T-32).
//!
//! Keeps the last completed [`SectionWork`] available so pan, zoom, hover and
//! selection reproject smoothly on every frame while updated multi-storey
//! geometry is computed off the UI thread.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use eframe::egui;

use crate::app::canvas::view_worker::{Cancel, Latest};
use crate::domain::{
    element::Element,
    model::Project,
    section_engine::{SectionTarget, SectionWork},
};

struct SectionJob {
    project: Project,
    target: SectionTarget,
    key: (SectionTarget, u64),
}

type SectionResult = ((SectionTarget, u64), Arc<SectionWork>);

/// Interactive state and background worker for the open section/elevation viewer.
#[derive(Default)]
pub(crate) struct SectionViewState {
    pub active: Option<SectionTarget>,
    pub zoom_px_per_m: f32,
    pub pan: egui::Vec2,
    pub hovered: Option<Element>,
    pub edit_mode: SectionEditTool,
    pub draft_start: Option<[f64; 2]>,
    worker: Option<Latest<SectionJob, SectionResult>>,
    last_key: Option<(SectionTarget, u64)>,
    current: Option<Arc<SectionWork>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SectionEditTool {
    #[default]
    Select,
    DetailLine,
    LevelDim,
}

impl SectionViewState {
    pub(crate) fn open(&mut self, target: SectionTarget) {
        if self.active != Some(target) {
            if let Some(worker) = &self.worker {
                worker.cancel_all();
            }
            self.active = Some(target);
            self.zoom_px_per_m = 68.0;
            self.pan = egui::Vec2::ZERO;
            self.hovered = None;
            self.draft_start = None;
            self.last_key = None;
            self.current = None;
        }
    }

    pub(crate) fn close(&mut self) {
        self.active = None;
        self.draft_start = None;
        self.last_key = None;
        self.current = None;
        if let Some(worker) = &self.worker {
            worker.cancel_all();
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.worker.as_ref().is_some_and(Latest::busy)
    }

    pub(crate) fn current(&self) -> Option<&SectionWork> {
        self.current.as_deref()
    }

    pub(crate) fn current_mut(&mut self) -> Option<&mut SectionWork> {
        self.current.as_mut().map(Arc::make_mut)
    }

    /// Ensures the worker is running and returns the latest available [`SectionWork`],
    /// keeping the previous completed frame live while a newer build runs in background.
    pub(crate) fn sync(&mut self, project: &Project, ctx: &egui::Context) -> Option<&SectionWork> {
        let target = self.active?;
        let target_exists = match target {
            SectionTarget::Section(id) => project.views.sections.iter().any(|s| s.id == id),
            SectionTarget::Elevation(id) => project.views.elevations.iter().any(|e| e.id == id),
        };
        if !target_exists {
            self.close();
            return None;
        }

        if self.worker.is_none() {
            let wake_ctx = ctx.clone();
            self.worker = Some(Latest::new(
                |job: SectionJob, cancel: &Cancel| {
                    let check = || cancel.cancelled();
                    let work = match job.target {
                        SectionTarget::Section(id) => {
                            let sec = job.project.views.sections.iter().find(|s| s.id == id)?;
                            SectionWork::build_section(&job.project, sec, Some(&check))
                        }
                        SectionTarget::Elevation(id) => {
                            let elev = job.project.views.elevations.iter().find(|e| e.id == id)?;
                            SectionWork::build_elevation(&job.project, elev, Some(&check))
                        }
                    }?;
                    Some((job.key, Arc::new(work)))
                },
                move || wake_ctx.request_repaint(),
            ));
        }

        // Only adopt worker results belonging to the currently active target so
        // an in-flight job from a previously opened section can never overwrite it.
        if let Some(worker) = &self.worker
            && let Some((done_key, fresh)) = worker.take()
            && done_key.0 == target
        {
            self.current = Some(fresh);
        }

        let fp = section_fingerprint(project, target);
        let key = (target, fp);
        if self.last_key != Some(key) {
            self.last_key = Some(key);
            if self.current.is_none() {
                // First open builds synchronously once to avoid an empty initial frame.
                self.current = match target {
                    SectionTarget::Section(id) => project
                        .views
                        .sections
                        .iter()
                        .find(|s| s.id == id)
                        .and_then(|s| SectionWork::build_section(project, s, None)),
                    SectionTarget::Elevation(id) => project
                        .views
                        .elevations
                        .iter()
                        .find(|e| e.id == id)
                        .and_then(|e| SectionWork::build_elevation(project, e, None)),
                }
                .map(Arc::new);
            } else if let Some(worker) = &self.worker {
                worker.request(SectionJob {
                    project: project.clone(),
                    target,
                    key,
                });
                if matches!(worker.start(), Ok(false)) {
                    ctx.request_repaint();
                }
            }
        } else if let Some(worker) = &self.worker
            && matches!(worker.start(), Ok(false))
        {
            ctx.request_repaint();
        }
        self.current.as_deref()
    }

    /// Shareable snapshot handle for sheets / exports.
    #[cfg(test)]
    pub(crate) fn share_arc(&self) -> Option<Arc<SectionWork>> {
        self.current.as_ref().map(Arc::clone)
    }
}

fn hash_walls(walls: &[crate::domain::model::Wall], h: &mut impl Hasher) {
    walls.len().hash(h);
    for w in walls {
        w.id.hash(h);
        w.start.x.to_bits().hash(h);
        w.start.y.to_bits().hash(h);
        w.end.x.to_bits().hash(h);
        w.end.y.to_bits().hash(h);
        w.thickness().to_bits().hash(h);
        w.height_m.map(f64::to_bits).hash(h);
        w.height_end_m.map(f64::to_bits).hash(h);
        if let Some(prof) = &w.shape.profile {
            true.hash(h);
            prof.outline.len().hash(h);
            for &[dist, height] in &prof.outline {
                dist.to_bits().hash(h);
                height.to_bits().hash(h);
            }
            prof.holes.len().hash(h);
            for hole in &prof.holes {
                hole.len().hash(h);
                for &[dist, height] in hole {
                    dist.to_bits().hash(h);
                    height.to_bits().hash(h);
                }
            }
        } else {
            false.hash(h);
        }
    }
}

fn hash_openings(openings: &[crate::domain::model::Opening], h: &mut impl Hasher) {
    openings.len().hash(h);
    for o in openings {
        o.id.hash(h);
        o.wall_id.hash(h);
        std::mem::discriminant(&o.kind).hash(h);
        o.t.to_bits().hash(h);
        o.width().to_bits().hash(h);
        o.sill().to_bits().hash(h);
        o.height().map(f64::to_bits).hash(h);
    }
}

fn hash_roofs(roofs: &[crate::domain::roof::Roof], h: &mut impl Hasher) {
    roofs.len().hash(h);
    for r in roofs {
        r.id.hash(h);
        r.min.x.to_bits().hash(h);
        r.min.y.to_bits().hash(h);
        r.max.x.to_bits().hash(h);
        r.max.y.to_bits().hash(h);
        std::mem::discriminant(&r.style).hash(h);
        r.high_m.to_bits().hash(h);
        r.low_m.to_bits().hash(h);
    }
}

fn hash_annotations(
    annotations: &[crate::domain::section_engine::SectionAnnotation],
    h: &mut impl Hasher,
) {
    use crate::domain::section_engine::SectionAnnotation;
    annotations.len().hash(h);
    for ann in annotations {
        match ann {
            SectionAnnotation::DetailLine {
                id,
                u1,
                z1,
                u2,
                z2,
                color,
            } => {
                0u8.hash(h);
                id.hash(h);
                u1.to_bits().hash(h);
                z1.to_bits().hash(h);
                u2.to_bits().hash(h);
                z2.to_bits().hash(h);
                color.hash(h);
            }
            SectionAnnotation::LevelDimension {
                id,
                u,
                z_start,
                z_end,
                label,
            } => {
                1u8.hash(h);
                id.hash(h);
                u.to_bits().hash(h);
                z_start.to_bits().hash(h);
                z_end.to_bits().hash(h);
                label.hash(h);
            }
        }
    }
}

fn hash_crop(crop: Option<crate::domain::section_engine::SectionCrop>, h: &mut impl Hasher) {
    crop.is_some().hash(h);
    if let Some(c) = crop {
        c.u_min_m.to_bits().hash(h);
        c.u_max_m.to_bits().hash(h);
        c.z_min_m.to_bits().hash(h);
        c.z_max_m.to_bits().hash(h);
    }
}

fn section_fingerprint(project: &Project, target: SectionTarget) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    target.hash(&mut h);
    let active_id = project.floors.active_floor_id;
    active_id.hash(&mut h);
    project.wall_height.to_bits().hash(&mut h);

    project.floors.levels.len().hash(&mut h);
    for lvl in &project.floors.levels {
        lvl.id.hash(&mut h);
        lvl.name.hash(&mut h);
        lvl.elevation_m.to_bits().hash(&mut h);
        lvl.ceiling_height_m.to_bits().hash(&mut h);
        lvl.slab_thickness_m.to_bits().hash(&mut h);
        if Some(lvl.id) != active_id {
            hash_walls(&lvl.data.walls, &mut h);
            hash_openings(&lvl.data.openings, &mut h);
            hash_roofs(&lvl.data.roofs, &mut h);
        }
    }

    hash_walls(&project.walls, &mut h);
    hash_openings(&project.openings, &mut h);
    hash_roofs(&project.structure.roofs, &mut h);

    if let Some(topo) = &project.toposolid {
        true.hash(&mut h);
        topo.reference_m.to_bits().hash(&mut h);
        topo.points.len().hash(&mut h);
        for pt in &topo.points {
            pt.at.x.to_bits().hash(&mut h);
            pt.at.y.to_bits().hash(&mut h);
            pt.z.to_bits().hash(&mut h);
        }
    } else {
        false.hash(&mut h);
    }

    match target {
        SectionTarget::Section(id) => {
            if let Some(s) = project.views.sections.iter().find(|s| s.id == id) {
                s.label.hash(&mut h);
                s.start.x.to_bits().hash(&mut h);
                s.start.y.to_bits().hash(&mut h);
                s.end.x.to_bits().hash(&mut h);
                s.end.y.to_bits().hash(&mut h);
                s.look_left.hash(&mut h);
                s.show_hidden_lines.hash(&mut h);
                s.far_clip_m.map(f64::to_bits).hash(&mut h);
                s.target_sheet.hash(&mut h);
                hash_crop(s.crop, &mut h);
                hash_annotations(&s.annotations, &mut h);
            }
        }
        SectionTarget::Elevation(id) => {
            if let Some(e) = project.views.elevations.iter().find(|e| e.id == id) {
                e.label.hash(&mut h);
                std::mem::discriminant(&e.side).hash(&mut h);
                e.show_hidden_lines.hash(&mut h);
                e.far_clip_m.map(f64::to_bits).hash(&mut h);
                e.target_sheet.hash(&mut h);
                hash_crop(e.crop, &mut h);
                hash_annotations(&e.annotations, &mut h);
            }
        }
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn section_worker_builds_and_shares_arc_snapshot() {
        let mut project = Project::default();
        let _ = project.add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala");
        let sec_id = project.add_default_section(true).unwrap();
        let ctx = egui::Context::default();
        let mut state = SectionViewState::default();
        state.open(SectionTarget::Section(sec_id));
        let work = state.sync(&project, &ctx).expect("syncs section work");
        assert!(!work.primitives.is_empty());
        assert!(state.share_arc().is_some());
        state.close();
        assert!(state.active.is_none());
    }

    #[test]
    fn section_worker_clears_deleted_target_and_fingerprint_tracks_all_inputs() {
        let mut project = Project::default();
        let _ = project.add_room(Point::new(0.0, 0.0), Point::new(5.0, 4.0), "Sala");
        let sec_id = project.add_default_section(true).unwrap();
        let target = SectionTarget::Section(sec_id);

        let fp0 = section_fingerprint(&project, target);
        // Moving section start must change fingerprint.
        project.views.sections[0].start.x += 0.5;
        let fp1 = section_fingerprint(&project, target);
        assert_ne!(fp0, fp1);

        // Changing wall height must change fingerprint.
        project.walls[0].height_m = Some(3.4);
        let fp2 = section_fingerprint(&project, target);
        assert_ne!(fp1, fp2);

        // Adding a roof must change fingerprint.
        project.structure.roofs.push(crate::domain::roof::Roof::new(
            Point::new(0.0, 0.0),
            Point::new(5.0, 4.0),
            crate::domain::roof::RoofSide::North,
            4.0,
            2.8,
        ));
        let fp3 = section_fingerprint(&project, target);
        assert_ne!(fp2, fp3);

        // Deleting the active section clears current snapshot and closes target.
        let ctx = egui::Context::default();
        let mut state = SectionViewState::default();
        state.open(target);
        assert!(state.sync(&project, &ctx).is_some());
        project.views.sections.clear();
        assert!(state.sync(&project, &ctx).is_none());
        assert!(state.active.is_none());
        assert!(state.current().is_none());
    }
}
