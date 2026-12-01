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
}

/// Interactive state and background worker for the open section/elevation viewer.
#[derive(Default)]
pub(crate) struct SectionViewState {
    pub active: Option<SectionTarget>,
    pub zoom_px_per_m: f32,
    pub pan: egui::Vec2,
    pub hovered: Option<Element>,
    pub edit_mode: SectionEditTool,
    pub draft_start: Option<[f64; 2]>,
    worker: Option<Latest<SectionJob, Arc<SectionWork>>>,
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
                    Some(Arc::new(work))
                },
                move || wake_ctx.request_repaint(),
            ));
        }

        if let Some(worker) = &self.worker
            && let Some(fresh) = worker.take()
        {
            self.current = Some(fresh);
        }

        let fp = section_fingerprint(project, target);
        if self.last_key != Some((target, fp)) {
            self.last_key = Some((target, fp));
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
                });
                let _ = worker.start();
            }
        }
        self.current.as_deref()
    }

    /// Shareable snapshot handle for sheets / exports.
    #[cfg(test)]
    pub(crate) fn share_arc(&self) -> Option<Arc<SectionWork>> {
        self.current.as_ref().map(Arc::clone)
    }
}

fn section_fingerprint(project: &Project, target: SectionTarget) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    target.hash(&mut h);
    project.floors.levels.len().hash(&mut h);
    project.floors.active_floor_id.hash(&mut h);
    project.wall_height.to_bits().hash(&mut h);
    project.walls.len().hash(&mut h);
    for w in &project.walls {
        w.id.hash(&mut h);
        w.start.x.to_bits().hash(&mut h);
        w.start.y.to_bits().hash(&mut h);
        w.end.x.to_bits().hash(&mut h);
        w.end.y.to_bits().hash(&mut h);
    }
    for o in &project.openings {
        o.id.hash(&mut h);
        o.t.to_bits().hash(&mut h);
        o.width().to_bits().hash(&mut h);
        o.sill().to_bits().hash(&mut h);
        o.height().map(f64::to_bits).hash(&mut h);
    }
    match target {
        SectionTarget::Section(id) => {
            if let Some(s) = project.views.sections.iter().find(|s| s.id == id) {
                s.look_left.hash(&mut h);
                s.show_hidden_lines.hash(&mut h);
                s.far_clip_m.map(f64::to_bits).hash(&mut h);
                s.annotations.len().hash(&mut h);
            }
        }
        SectionTarget::Elevation(id) => {
            if let Some(e) = project.views.elevations.iter().find(|e| e.id == id) {
                e.show_hidden_lines.hash(&mut h);
                e.far_clip_m.map(f64::to_bits).hash(&mut h);
                e.annotations.len().hash(&mut h);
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
}
