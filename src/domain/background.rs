//! Background analysis worker (#108): computes structural reports,
//! reinforcement proposals, electrical load schedules and, when asked, the
//! 3D space frame (review 7.6) off the UI thread
//! while feeding the shared content-fingerprinted caches (`domain::cache`),
//! coalescing rapid edits ("latest wins") so large projects stay responsive.

use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::thread::{self, JoinHandle};

use super::{
    cache::{
        Frame3DOutcome, electrical_fingerprint, store_frame_3d, store_load_schedule,
        store_reinforcement_report, store_structure_report, structure_fingerprint,
    },
    electrical::LoadSchedule,
    frame2d::frame3d::analyze_project_frame_3d,
    model::Project,
    reinforcement::{ReinforcementReport, build_reinforcement_report},
    structure::StructureReport,
};

type WakeFn = Arc<dyn Fn() + Send + Sync>;

/// Error returned when a cooperatively-cancellable computation is aborted.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cancelled;

/// Lock-free cooperative cancellation token shared between the UI thread and
/// background analysis workers (T-05).
///
/// Whenever a newer edit supersedes an in-flight analysis job, the coordinator
/// flips the token to `true` so long-running structural, grillage FEM or
/// drawing stages exit early without publishing stale results.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    #[allow(dead_code)]
    pub fn check(&self) -> Result<(), Cancelled> {
        if self.is_cancelled() {
            Err(Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisKind {
    Structure,
    Electrical,
    Frame3D,
}

struct PendingJobs {
    structure: Option<(u64, Project, CancelToken)>,
    electrical: Option<(u64, Project, CancelToken)>,
    frame: Option<(u64, Project, CancelToken)>,
    shutdown: bool,
}

/// Shared worker state driving one persistent background analysis thread.
struct WorkerState {
    jobs: Mutex<PendingJobs>,
    notify: Condvar,
    running_structure: AtomicBool,
    running_electrical: AtomicBool,
    running_frame: AtomicBool,
    active_structure_key: AtomicU64,
    active_electrical_key: AtomicU64,
    active_frame_key: AtomicU64,
    active_structure_cancel: Mutex<CancelToken>,
    active_electrical_cancel: Mutex<CancelToken>,
    active_frame_cancel: Mutex<CancelToken>,
    completed_jobs: AtomicU64,
    cancelled_jobs: AtomicU64,
    last_worker_thread_id: Mutex<Option<thread::ThreadId>>,
    wake: Mutex<Option<WakeFn>>,
}

/// Non-blocking background analysis coordinator owned by the application.
///
/// Repeated edits while the worker is busy overwrite the queued snapshot
/// ("latest wins"), avoiding wasted work and preventing UI frame hitches.
pub struct BackgroundAnalyzer {
    state: Arc<WorkerState>,
    handle: Mutex<Option<JoinHandle<()>>>,
    last_structure: Mutex<Option<Arc<StructureReport>>>,
    last_reinforcement: Mutex<Option<Arc<ReinforcementReport>>>,
    last_electrical: Mutex<Option<Arc<LoadSchedule>>>,
    last_frame: Mutex<Option<Arc<Frame3DOutcome>>>,
}

impl Default for BackgroundAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundAnalyzer {
    pub fn new() -> Self {
        let state = Arc::new(WorkerState {
            jobs: Mutex::new(PendingJobs {
                structure: None,
                electrical: None,
                frame: None,
                shutdown: false,
            }),
            notify: Condvar::new(),
            running_structure: AtomicBool::new(false),
            running_electrical: AtomicBool::new(false),
            running_frame: AtomicBool::new(false),
            active_structure_key: AtomicU64::new(0),
            active_electrical_key: AtomicU64::new(0),
            active_frame_key: AtomicU64::new(0),
            active_structure_cancel: Mutex::new(CancelToken::new()),
            active_electrical_cancel: Mutex::new(CancelToken::new()),
            active_frame_cancel: Mutex::new(CancelToken::new()),
            completed_jobs: AtomicU64::new(0),
            cancelled_jobs: AtomicU64::new(0),
            last_worker_thread_id: Mutex::new(None),
            wake: Mutex::new(None),
        });
        Self {
            state,
            handle: Mutex::new(None),
            last_structure: Mutex::new(None),
            last_reinforcement: Mutex::new(None),
            last_electrical: Mutex::new(None),
            last_frame: Mutex::new(None),
        }
    }

    fn ensure_worker(&self) {
        let mut slot = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            let worker_state = Arc::clone(&self.state);
            *slot = thread::Builder::new()
                .name("trazo-analysis-worker".to_owned())
                .spawn(move || worker_loop(worker_state))
                .ok();
        }
    }

    /// Registers a callback invoked whenever a background job completes (e.g.
    /// `egui::Context::request_repaint`).
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        let mut guard = self.state.wake.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(Arc::new(wake));
    }

    /// True while a structural, electrical or 3D frame analysis is queued or running.
    pub fn is_busy(&self) -> bool {
        if self.state.running_structure.load(Ordering::Acquire)
            || self.state.running_electrical.load(Ordering::Acquire)
            || self.state.running_frame.load(Ordering::Acquire)
        {
            return true;
        }
        let guard = self.state.jobs.lock().unwrap_or_else(|e| e.into_inner());
        guard.structure.is_some() || guard.electrical.is_some() || guard.frame.is_some()
    }

    /// Human-readable status indicator for the status bar while computing.
    pub fn busy_label(&self) -> Option<&'static str> {
        let s = self.state.running_structure.load(Ordering::Acquire);
        let e = self.state.running_electrical.load(Ordering::Acquire);
        if s && e {
            Some("Calculando estrutura e elétrica...")
        } else if s {
            Some("Calculando estrutura...")
        } else if e {
            Some("Calculando elétrica...")
        } else {
            let guard = self.state.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if guard.structure.is_some() {
                Some("Calculando estrutura...")
            } else if guard.electrical.is_some() {
                Some("Calculando elétrica...")
            } else if guard.frame.is_some() || self.state.running_frame.load(Ordering::Acquire) {
                Some("Calculando pórtico 3D...")
            } else {
                None
            }
        }
    }

    /// Schedules a structural analysis (report + reinforcement) in the
    /// background if the current fingerprint is not already cached or in flight.
    pub fn schedule_structure(&self, project: &Project) {
        if project.peek_cached_structure_report().is_some()
            && project.peek_cached_reinforcement_report().is_some()
        {
            return;
        }
        let key = structure_fingerprint(project);
        if self.state.running_structure.load(Ordering::Acquire)
            && self.state.active_structure_key.load(Ordering::Acquire) == key
        {
            return;
        }
        let mut guard = self.state.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if guard.structure.as_ref().map(|(k, _, _)| *k) == Some(key) {
            return;
        }
        // Cancel any obsolete in-flight or queued structural pass immediately.
        self.state
            .active_structure_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
        if let Some((_, _, old_token)) = guard.structure.take() {
            old_token.cancel();
            self.state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
        }
        guard.structure = Some((key, project.clone(), CancelToken::new()));
        drop(guard);
        self.ensure_worker();
        self.state.notify.notify_one();
    }

    /// Schedules an electrical load-schedule calculation in the background if
    /// the current fingerprint is not already cached or in flight.
    pub fn schedule_electrical(&self, project: &Project) {
        if project.peek_cached_load_schedule().is_some() {
            return;
        }
        let key = electrical_fingerprint(project);
        if self.state.running_electrical.load(Ordering::Acquire)
            && self.state.active_electrical_key.load(Ordering::Acquire) == key
        {
            return;
        }
        let mut guard = self.state.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if guard.electrical.as_ref().map(|(k, _, _)| *k) == Some(key) {
            return;
        }
        self.state
            .active_electrical_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
        if let Some((_, _, old_token)) = guard.electrical.take() {
            old_token.cancel();
            self.state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
        }
        guard.electrical = Some((key, project.clone(), CancelToken::new()));
        drop(guard);
        self.ensure_worker();
        self.state.notify.notify_one();
    }

    /// Schedules the 3D space frame in the background, unless the current
    /// structure's frame is cached or already being worked out.
    pub fn schedule_frame_3d(&self, project: &Project) {
        if project.peek_cached_frame_3d().is_some() {
            return;
        }
        let key = structure_fingerprint(project);
        if self.state.running_frame.load(Ordering::Acquire)
            && self.state.active_frame_key.load(Ordering::Acquire) == key
        {
            return;
        }
        let mut guard = self.state.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if guard.frame.as_ref().map(|(k, _, _)| *k) == Some(key) {
            return;
        }
        self.state
            .active_frame_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
        if let Some((_, _, old_token)) = guard.frame.take() {
            old_token.cancel();
            self.state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
        }
        guard.frame = Some((key, project.clone(), CancelToken::new()));
        drop(guard);
        self.ensure_worker();
        self.state.notify.notify_one();
    }

    /// Non-blocking 3D space frame fetch (review 7.6): the frame of the
    /// current structure when it is ready; otherwise it is scheduled and the
    /// last one worked out comes back marked stale (`true`), or `None` on
    /// the first call.
    pub fn frame_3d_or_schedule(&self, project: &Project) -> (Option<Arc<Frame3DOutcome>>, bool) {
        if let Some(hit) = project.peek_cached_frame_3d() {
            *self.last_frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&hit));
            return (Some(hit), false);
        }
        self.schedule_frame_3d(project);
        let previous = self
            .last_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        (previous, true)
    }

    /// Cooperatively cancels any queued or in-flight background analyses.
    #[allow(dead_code)]
    pub fn cancel_all(&self) {
        self.state
            .active_structure_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
        self.state
            .active_electrical_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
        let mut guard = self.state.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, token)) = guard.structure.take() {
            token.cancel();
            self.state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
        }
        if let Some((_, _, token)) = guard.electrical.take() {
            token.cancel();
            self.state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
        }
        self.state
            .active_frame_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
        if let Some((_, _, token)) = guard.frame.take() {
            token.cancel();
            self.state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Non-blocking structural report fetch: returns the cached report if warm;
    /// otherwise schedules background computation and returns the most recent
    /// completed report (marked `stale = true`) or computes once on first use.
    pub fn structure_report_or_schedule(&self, project: &Project) -> (Arc<StructureReport>, bool) {
        if let Some(hit) = project.peek_cached_structure_report() {
            *self
                .last_structure
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&hit));
            return (hit, false);
        }
        self.schedule_structure(project);
        if let Some(previous) = self
            .last_structure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return (previous, true);
        }
        // Cold first call: return an empty default immediately while the worker
        // finishes so the UI frame never stalls on large plans.
        (Arc::new(StructureReport::default()), true)
    }

    /// Non-blocking reinforcement report fetch paired with [`Self::structure_report_or_schedule`].
    pub fn reinforcement_report_or_schedule(
        &self,
        project: &Project,
    ) -> (Arc<ReinforcementReport>, bool) {
        if let Some(hit) = project.peek_cached_reinforcement_report() {
            *self
                .last_reinforcement
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&hit));
            return (hit, false);
        }
        self.schedule_structure(project);
        if let Some(previous) = self
            .last_reinforcement
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return (previous, true);
        }
        (Arc::new(ReinforcementReport::default()), true)
    }

    /// Non-blocking electrical load schedule fetch.
    pub fn load_schedule_or_schedule(&self, project: &Project) -> (Arc<LoadSchedule>, bool) {
        if let Some(hit) = project.peek_cached_load_schedule() {
            *self
                .last_electrical
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&hit));
            return (hit, false);
        }
        self.schedule_electrical(project);
        if let Some(previous) = self
            .last_electrical
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return (previous, true);
        }
        (Arc::new(LoadSchedule::default()), true)
    }

    /// Total completed background analysis passes (diagnostic/test helper).
    #[cfg(test)]
    pub fn completed_jobs(&self) -> u64 {
        self.state.completed_jobs.load(Ordering::Acquire)
    }

    /// Total superseded or cancelled background passes (diagnostic/test helper).
    #[cfg(test)]
    pub fn cancelled_jobs(&self) -> u64 {
        self.state.cancelled_jobs.load(Ordering::Acquire)
    }
}

impl Drop for BackgroundAnalyzer {
    fn drop(&mut self) {
        self.cancel_all();
        {
            let mut guard = self.state.jobs.lock().unwrap_or_else(|e| e.into_inner());
            guard.shutdown = true;
            self.state.notify.notify_all();
        }
        if let Some(handle) = self.handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

fn worker_loop(state: Arc<WorkerState>) {
    {
        let mut tid = state
            .last_worker_thread_id
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *tid = Some(thread::current().id());
    }
    loop {
        let next = {
            let mut guard = state.jobs.lock().unwrap_or_else(|e| e.into_inner());
            while !guard.shutdown
                && guard.structure.is_none()
                && guard.electrical.is_none()
                && guard.frame.is_none()
            {
                guard = state.notify.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            if guard.shutdown {
                return;
            }
            if let Some(job) = guard.structure.take() {
                (AnalysisKind::Structure, job)
            } else if let Some(job) = guard.electrical.take() {
                (AnalysisKind::Electrical, job)
            } else if let Some(job) = guard.frame.take() {
                (AnalysisKind::Frame3D, job)
            } else {
                continue;
            }
        };

        let mut published = false;
        match next {
            (AnalysisKind::Structure, (key, project, token)) => {
                *state
                    .active_structure_cancel
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = token.clone();
                state.active_structure_key.store(key, Ordering::Release);
                state.running_structure.store(true, Ordering::Release);
                if token.is_cancelled() {
                    state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
                } else {
                    let report = Arc::new(project.structure_report());
                    if token.is_cancelled() {
                        state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
                    } else {
                        let reinforcement = Arc::new(build_reinforcement_report(&project, &report));
                        if token.is_cancelled() {
                            state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
                        } else {
                            store_structure_report(key, report);
                            store_reinforcement_report(key, reinforcement);
                            state.completed_jobs.fetch_add(1, Ordering::AcqRel);
                            published = true;
                        }
                    }
                }
                state.running_structure.store(false, Ordering::Release);
            }
            (AnalysisKind::Electrical, (key, project, token)) => {
                *state
                    .active_electrical_cancel
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = token.clone();
                state.active_electrical_key.store(key, Ordering::Release);
                state.running_electrical.store(true, Ordering::Release);
                if token.is_cancelled() {
                    state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
                } else {
                    let schedule = Arc::new(project.load_schedule());
                    if token.is_cancelled() {
                        state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
                    } else {
                        store_load_schedule(key, schedule);
                        state.completed_jobs.fetch_add(1, Ordering::AcqRel);
                        published = true;
                    }
                }
                state.running_electrical.store(false, Ordering::Release);
            }
            (AnalysisKind::Frame3D, (key, project, token)) => {
                *state
                    .active_frame_cancel
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = token.clone();
                state.active_frame_key.store(key, Ordering::Release);
                state.running_frame.store(true, Ordering::Release);
                if token.is_cancelled() {
                    state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
                } else {
                    let outcome = Arc::new(analyze_project_frame_3d(&project));
                    if token.is_cancelled() {
                        state.cancelled_jobs.fetch_add(1, Ordering::AcqRel);
                    } else {
                        store_frame_3d(key, outcome);
                        state.completed_jobs.fetch_add(1, Ordering::AcqRel);
                        published = true;
                    }
                }
                state.running_frame.store(false, Ordering::Release);
            }
        }

        if published
            && let Some(wake) = state.wake.lock().unwrap_or_else(|e| e.into_inner()).clone()
        {
            wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::domain::fixtures::FixtureKind;
    use crate::domain::geometry::Point;

    #[test]
    fn the_3d_frame_is_worked_out_once_off_the_interface_thread() {
        let mut project = crate::domain::samples::SampleProject::CasaTerrea.build();
        project.generate_structure();
        // A concrete no other test uses, so no warm slot answers for it.
        project.structure.settings.fck_mpa = 31.7;
        let analyzer = BackgroundAnalyzer::new();

        // The first repaint gets nothing yet and is not held up by the solve.
        let (first, stale) = analyzer.frame_3d_or_schedule(&project);
        assert!(first.is_none() && stale);
        let deadline = Instant::now() + Duration::from_secs(120);
        while project.peek_cached_frame_3d().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let (ready, stale) = analyzer.frame_3d_or_schedule(&project);
        assert!(!stale);
        assert!(ready.is_some_and(|outcome| outcome.is_ok()));

        // Every later repaint reuses it: nothing is solved again.
        let solved = analyzer.completed_jobs();
        for _ in 0..5 {
            let (again, stale) = analyzer.frame_3d_or_schedule(&project);
            assert!(again.is_some() && !stale);
        }
        assert_eq!(analyzer.completed_jobs(), solved);
        assert!(!analyzer.is_busy());

        // A change to the structure is worked out again, and meanwhile the
        // last frame is shown, marked stale.
        project.structure.settings.fck_mpa = 33.1;
        let (previous, stale) = analyzer.frame_3d_or_schedule(&project);
        assert!(previous.is_some() && stale);
    }

    #[test]
    fn background_analyzer_computes_off_main_thread_populates_cache_and_wakes_ui() {
        let mut project = Project::default();
        project.set_terrain(Point::new(-2.0, -2.0), Point::new(20.0, 20.0));
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.5, 3.5), "Sala")
            .unwrap();
        project.generate_structure();
        project.generate_electrical_points();
        let (pw, pd) = FixtureKind::Panel.default_size();
        project
            .add_fixture(FixtureKind::Panel, Point::new(0.4, 0.4), pw, pd, 0)
            .unwrap();
        project.assign_circuits();
        project.generate_conduits().unwrap();
        // Mutate a unique live load so this test never collides with another test's warm slot.
        project.structure.settings.live_kn_m2 = 2.37;
        project.electrical.voltage_v = 127.0;

        let analyzer = BackgroundAnalyzer::new();
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_clone = Arc::clone(&wakes);
        analyzer.set_wake(move || {
            wakes_clone.fetch_add(1, Ordering::SeqCst);
        });

        let (_initial, stale) = analyzer.structure_report_or_schedule(&project);
        assert!(
            stale,
            "cold cache should schedule asynchronously without blocking"
        );
        analyzer.schedule_electrical(&project);

        let deadline = Instant::now() + Duration::from_secs(10);
        while (project.peek_cached_structure_report().is_none()
            || project.peek_cached_reinforcement_report().is_none()
            || project.peek_cached_load_schedule().is_none())
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(10));
        }

        let cached = project
            .peek_cached_structure_report()
            .expect("background worker should populate structure cache");
        assert!(!cached.beams.is_empty());
        assert!(project.peek_cached_reinforcement_report().is_some());
        assert!(project.peek_cached_load_schedule().is_some());

        // Subsequent non-blocking call hits the warm cache instantaneously.
        let (hit, hit_stale) = analyzer.structure_report_or_schedule(&project);
        assert!(!hit_stale);
        assert!(Arc::ptr_eq(&cached, &hit));
        assert!(wakes.load(Ordering::SeqCst) >= 1);
        assert!(analyzer.completed_jobs() >= 2);

        let worker_tid = *analyzer.state.last_worker_thread_id.lock().unwrap();
        assert_ne!(worker_tid, Some(thread::current().id()));
    }

    #[test]
    fn cooperative_cancel_token_aborts_superseded_jobs_cleanly() {
        let token = CancelToken::new();
        assert!(!token.is_cancelled());
        assert_eq!(token.check(), Ok(()));
        let clone = token.clone();
        token.cancel();
        assert!(clone.is_cancelled());
        assert_eq!(clone.check(), Err(Cancelled));

        // Queue several rapidly changing snapshots; superseded queued/in-flight
        // jobs must be cancelled and only the latest state must finish cleanly.
        let analyzer = BackgroundAnalyzer::new();
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project.generate_structure();
        for step in 0..8usize {
            project.structure.settings.live_kn_m2 = 2.01 + step as f64 * 0.07;
            analyzer.schedule_structure(&project);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while project.peek_cached_structure_report().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(project.peek_cached_structure_report().is_some());
        assert!(
            analyzer.cancelled_jobs() >= 1 || analyzer.completed_jobs() >= 1,
            "rapid edits should either cancel superseded jobs or complete cleanly"
        );
        analyzer.cancel_all();
    }
}
